//! Hackstage test bracelet for the ESP32-C6.
//!
//! Advertises the Hackstage v2 payload from the firmware handoff (FIRMWARE.md):
//! a tag that rotates every 15 minutes, derived with HMAC-SHA256 from the bracelet key,
//! with a new random address at boot and at every rotation.

#![no_std]
#![no_main]

mod checkpoint;
mod motion;

use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_time::{Duration, Ticker, Timer};
use esp_alloc as _;
use esp_backtrace as _;
use esp_hal::{rng::Rng, timer::timg::TimerGroup};
use esp_radio::ble::controller::BleConnector;
use hmac::{Hmac, Mac};
use log::{error, info};
use sha2::Sha256;
use trouble_host::prelude::*;
use bt_hci::cmd::le::{LeSetAdvData, LeSetAdvEnable, LeSetRandomAddr};

esp_bootloader_esp_idf::esp_app_desc!();

/// The 16-byte key imported with `bracelets import`, as 32 hex characters.
const KEY_HEX: &str = env!("BRACELET_KEY");
/// Every boot skips ahead by this much, so counters used before a power loss are never reused.
const CHECKPOINT_STEP: u32 = 64;

const ROTATION_MINUTES: u32 = 15;
/// One accelerometer burst every 5 s gives 120 readings per one-minute energy average.
const BURST_PERIOD: Duration = Duration::from_secs(5);
const BURSTS_PER_MINUTE: u32 = 12;

/// Advert returns the 19 bytes of legacy advertising data for one counter value.
fn advert(key: &[u8; 16], counter: u32, energy: u8) -> [u8; 19] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
    mac.update(b"HSv2");
    mac.update(&counter.to_be_bytes());
    let mac = mac.finalize().into_bytes();

    let mut adv = [0x02, 0x01, 0x06, 0x0F, 0xFF, 0xFF, 0xFF, b'H', b'S', 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    adv[10..18].copy_from_slice(&mac[..8]);
    adv[18] = energy ^ mac[8];
    adv
}

fn parse_key(hex: &str) -> [u8; 16] {
    assert_eq!(hex.len(), 32, "BRACELET_KEY must be 32 hex characters");
    let mut key = [0; 16];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("BRACELET_KEY must be hex");
    }
    key
}

fn self_check() {
    let test_key = parse_key("000102030405060708090a0b0c0d0e0f");
    let expected = [
        0x02, 0x01, 0x06, 0x0F, 0xFF, 0xFF, 0xFF, 0x48, 0x53, 0x02, 0x8F, 0x1E, 0x5C, 0xA5, 0xEF,
        0x4F, 0x23, 0x11, 0x66,
    ];
    assert_eq!(advert(&test_key, 0, 87), expected, "advert differs from the spec example");
    // The first-boot packet from FIRMWARE.md "Known answers".
    let first_boot = [
        0x02, 0x01, 0x06, 0x0F, 0xFF, 0xFF, 0xFF, 0x48, 0x53, 0x02, 0xE5, 0xDE, 0xA7, 0x94, 0x51,
        0xBF, 0x89, 0xCB, 0x68,
    ];
    assert_eq!(advert(&test_key, 64, 87), first_boot, "advert differs from the first-boot example");
    checkpoint::self_check();
    motion::self_check();
}

/// Random address returns a new non-resolvable private address: random bytes, top two bits clear.
fn random_address(rng: &Rng) -> [u8; 6] {
    let mut address = [0u8; 6];
    for b in address.iter_mut() {
        *b = rng.random() as u8;
    }
    address[5] &= 0x3F;
    address
}

/// Out of service stops the bracelet for good, as FIRMWARE.md asks when the counter can't be kept safe.
/// It waits forever instead of panicking, because a reboot would skip ahead another 64 counters.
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
    let key = parse_key(KEY_HEX);
    info!("self-check passed");

    // Commit the boot counter before it goes on air.
    let (mut store, saved) = match checkpoint::Checkpoint::load(peripherals.FLASH, &key) {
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

    let i2c = esp_hal::i2c::master::I2c::new(peripherals.I2C0, esp_hal::i2c::master::Config::default())
        .expect("i2c config")
        .with_sda(peripherals.GPIO6)
        .with_scl(peripherals.GPIO7);
    // A dead IMU must not stop counting and locating, so it only zeroes the energy byte.
    let mut motion = match motion::Motion::new(i2c) {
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
            let adv = advert(&key, counter, energy);
            let advertiser = peripheral
                .advertise(&params, Advertisement::NonconnectableNonscannableUndirected { adv_data: &adv })
                .await
                .unwrap();
            info!("counter {}, tag {:02X?}, energy {}", counter, &adv[10..18], energy);

            for _ in 0..ROTATION_MINUTES {
                match motion.as_mut() {
                    Some(m) => {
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
                    }
                    None => Timer::after(Duration::from_secs(60)).await,
                }
                // FIRMWARE.md lets only the last byte change within one counter, so tag and address stay.
                let adv = advert(&key, counter, energy);
                let mut data = [0u8; 31];
                data[..adv.len()].copy_from_slice(&adv);
                stack.command(LeSetAdvData::new(adv.len() as u8, data)).await.unwrap();
                info!("energy {}", energy);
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
