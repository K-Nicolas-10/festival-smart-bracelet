//! Hackstage smart bracelet firmware for the ESP32-C6.
//!
//! Advertises the Hackstage v2 payload from FIRMWARE.md: a tag that rotates every 15 minutes,
//! derived with HMAC-SHA256 from the bracelet key, with a new random address at boot and at
//! every rotation.

#![no_std]
#![no_main]

mod checkpoint;
mod motion;

use bt_hci::cmd::le::{LeSetAdvData, LeSetAdvEnable, LeSetRandomAddr};
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_time::{Duration, Ticker, Timer};
use esp_alloc as _;
use esp_backtrace as _;
use esp_hal::{
    i2c::master::{Config as I2cConfig, I2c, SoftwareTimeout},
    rng::Rng,
    time::Duration as HalDuration,
    timer::timg::TimerGroup,
};
use esp_radio::ble::controller::BleConnector;
use hackstage_bracelet::{
    advert::{self, AdvertTemplate},
    checkpoint_codec, motion_math,
};
use log::{error, info};
use trouble_host::prelude::*;

esp_bootloader_esp_idf::esp_app_desc!();

/// The 16-byte key imported with `bracelets import`, validated at compile time.
const KEY: [u8; 16] = advert::parse_key(env!("BRACELET_KEY"));
/// Every boot skips ahead by this much, so counters used before a power loss are never reused.
const CHECKPOINT_STEP: u32 = 64;

const ROTATION_MINUTES: u32 = 15;
/// One accelerometer burst every 5 s gives 120 readings per one-minute energy average.
const BURST_PERIOD: Duration = Duration::from_secs(5);
const BURSTS_PER_MINUTE: u32 = 12;
const I2C_TIMEOUT: HalDuration = HalDuration::from_millis(50);

fn self_check() {
    advert::self_check();
    checkpoint_codec::self_check();
    motion_math::self_check();
}

/// Returns a new Bluetooth-compliant non-resolvable private address.
fn random_address(rng: &Rng) -> [u8; 6] {
    loop {
        let mut address = [0u8; 6];
        for b in address.iter_mut() {
            *b = rng.random() as u8;
        }
        address[5] &= 0x3F;
        if advert::is_valid_nrpa(address) {
            return address;
        }
    }
}

/// Stops the bracelet permanently when the counter cannot be kept safe.
/// Waits forever instead of panicking, because a reboot would skip ahead another 64 counters.
async fn out_of_service(reason: &str) -> ! {
    error!("out of service, needs a rekey: {}", reason);
    core::future::pending().await
}

#[esp_hal::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    esp_log::init_usb!(peripherals);
    esp_alloc::heap_allocator!(size: 72 * 1024);

    self_check();
    info!("self-check passed");

    // Commit the boot counter before it goes on air.
    let (mut store, saved) = match checkpoint::Checkpoint::load(peripherals.FLASH, &KEY) {
        Ok(loaded) => loaded,
        Err(e) => {
            error!("checkpoint read failed: {:?}", e);
            out_of_service("flash").await
        }
    };
    let Some(mut counter) = saved.checked_add(CHECKPOINT_STEP) else {
        out_of_service("counter exhausted").await
    };
    if let Err(e) = store.commit(counter) {
        error!("checkpoint write failed: {:?}", e);
        out_of_service("flash").await
    }
    info!("previous checkpoint {}, saved boot counter {}", saved, counter);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    let connector = BleConnector::new(peripherals.BT, Default::default()).unwrap();
    let controller: ExternalController<_, 1> = ExternalController::new(connector);

    let rng = Rng::new();

    let i2c_config = I2cConfig::default().with_software_timeout(SoftwareTimeout::Transaction(I2C_TIMEOUT));
    let i2c = I2c::new(peripherals.I2C0, i2c_config)
        .expect("i2c config")
        .with_sda(peripherals.GPIO6)
        .with_scl(peripherals.GPIO7)
        .into_async();
    // A dead IMU must not stop counting and locating, so it only zeroes the energy byte.
    let mut motion = match motion::Motion::new(i2c).await {
        Ok(m) => Some(m),
        Err(e) => {
            error!("imu init failed: {:?}, advertising energy 0", e);
            None
        }
    };

    let mut resources: HostResources<DefaultPacketPool, 1, 1> = HostResources::new();
    let stack = trouble_host::new(controller, &mut resources)
        .set_random_address(Address::random(random_address(&rng)))
        .build();
    let mut runner = stack.runner();
    let mut peripheral = stack.peripheral();

    let params = AdvertisementParameters {
        interval_min: Duration::from_millis(250),
        interval_max: Duration::from_millis(250),
        tx_power: TxPower::ZerodBm,
        ..Default::default()
    };

    join(runner.run(), async {
        let mut energy = 0u8;
        let mut bursts = Ticker::every(BURST_PERIOD);
        loop {
            let template = AdvertTemplate::new(&KEY, counter);
            let adv = template.with_energy(energy);
            let advertiser = peripheral
                .advertise(&params, Advertisement::NonconnectableNonscannableUndirected { adv_data: &adv })
                .await
                .unwrap();

            #[cfg(any(debug_assertions, feature = "bench-log"))]
            info!("counter {}, tag {:02X?}, energy {}", counter, template.tag(), energy);
            #[cfg(not(any(debug_assertions, feature = "bench-log")))]
            info!("rotated, energy {}", energy);

            match motion.as_mut() {
                Some(m) => {
                    for minute in 0..ROTATION_MINUTES {
                        let mut failures = 0;
                        for _ in 0..BURSTS_PER_MINUTE {
                            if m.burst().await.is_err() {
                                failures += 1;
                            }
                            bursts.next().await;
                        }
                        if failures > 0 {
                            error!("imu burst failed {} times this minute", failures);
                        }
                        energy = m.energy();
                        // Skip the final in-place update right before rotation tears down advertising.
                        if minute + 1 < ROTATION_MINUTES {
                            let adv = template.with_energy(energy);
                            let mut data = [0u8; 31];
                            data[..adv.len()].copy_from_slice(&adv);
                            stack.command(LeSetAdvData::new(adv.len() as u8, data)).await.unwrap();
                            info!("energy {}", energy);
                        }
                    }
                }
                None => Timer::after(Duration::from_secs(60 * u64::from(ROTATION_MINUTES))).await,
            }

            // Stop advertising before changing the address, so the old address never carries the new tag.
            drop(advertiser);
            stack.command(LeSetAdvEnable::new(false)).await.unwrap();
            stack.command(LeSetRandomAddr::new(BdAddr::new(random_address(&rng)))).await.unwrap();

            let Some(next) = counter.checked_add(1) else {
                out_of_service("counter exhausted").await
            };
            if next % CHECKPOINT_STEP == 0 {
                if let Err(e) = store.commit(next) {
                    error!("checkpoint write failed: {:?}", e);
                    out_of_service("flash").await
                }
            }
            counter = next;
        }
    })
    .await
    .0
    .unwrap();
}
