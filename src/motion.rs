//! MPU-6500 accelerometer sampling, per FIRMWARE.md "Energy".
//!
//! The bracelet has no radio to send a stream, so it averages how far acceleration
//! strays from gravity over one minute and advertises that as one byte.
//! The chip sleeps between short bursts to save the battery.

use embassy_time::{Duration, Timer};
use esp_hal::{
    Blocking,
    i2c::master::{Error as I2cError, I2c},
};

/// AD0 tied low selects 0x68.
const ADDRESS: u8 = 0x68;
const WHO_AM_I: u8 = 0x75;
const PWR_MGMT_1: u8 = 0x6B;
const PWR_MGMT_2: u8 = 0x6C;
const SLEEP: u8 = 0x40;
/// Turns off the three gyro axes. The gyro draws several times the accelerometer's current.
const GYRO_OFF: u8 = 0x07;
const ACCEL_CONFIG: u8 = 0x1C;
const ACCEL_XOUT_H: u8 = 0x3B;
const CHIP_ID: u8 = 0x70;

/// Datasheet accelerometer start-up time from sleep is 20 ms.
const STARTUP: Duration = Duration::from_millis(30);
/// One burst is 1 s at 10 Hz. Dance moves repeat, so short bursts still catch them.
const BURST_SAMPLES: u32 = 10;
const BURST_SAMPLE_INTERVAL: Duration = Duration::from_millis(100);

/// At ±2 g one g is 16384 LSB.
const ONE_G: i64 = 16384;
/// Mean deviation from gravity that maps to 100% energy. Calibrate on the real board.
const FULL_SCALE: i64 = ONE_G / 2;

#[derive(Debug)]
#[allow(dead_code)] // fields are read through Debug
pub enum Error {
    I2c(I2cError),
    WrongChip(u8),
}

impl From<I2cError> for Error {
    fn from(e: I2cError) -> Self {
        Error::I2c(e)
    }
}

pub struct Motion<'d> {
    i2c: I2c<'d, Blocking>,
    deviation_sum: u64,
    samples: u32,
}

impl<'d> Motion<'d> {
    /// New selects ±2 g, turns the gyro off and puts the chip to sleep until the first burst.
    pub fn new(i2c: I2c<'d, Blocking>) -> Result<Self, Error> {
        let mut motion = Self { i2c, deviation_sum: 0, samples: 0 };
        let mut id = [0u8; 1];
        motion.i2c.write_read(ADDRESS, &[WHO_AM_I], &mut id)?;
        if id[0] != CHIP_ID {
            return Err(Error::WrongChip(id[0]));
        }
        motion.i2c.write(ADDRESS, &[PWR_MGMT_1, 0x00])?;
        motion.i2c.write(ADDRESS, &[PWR_MGMT_2, GYRO_OFF])?;
        motion.i2c.write(ADDRESS, &[ACCEL_CONFIG, 0x00])?;
        motion.i2c.write(ADDRESS, &[PWR_MGMT_1, SLEEP])?;
        Ok(motion)
    }

    /// Burst wakes the chip, adds one second of readings to the average and puts it back to sleep.
    pub async fn burst(&mut self) -> Result<(), Error> {
        self.i2c.write(ADDRESS, &[PWR_MGMT_1, 0x00])?;
        Timer::after(STARTUP).await;
        let mut result = Ok(());
        for _ in 0..BURST_SAMPLES {
            result = self.sample();
            if result.is_err() {
                break;
            }
            Timer::after(BURST_SAMPLE_INTERVAL).await;
        }
        // Sleep even after a failed read, so one glitch does not drain the battery.
        self.i2c.write(ADDRESS, &[PWR_MGMT_1, SLEEP])?;
        result
    }

    fn sample(&mut self) -> Result<(), Error> {
        let mut raw = [0u8; 6];
        self.i2c.write_read(ADDRESS, &[ACCEL_XOUT_H], &mut raw)?;
        let x = i64::from(i16::from_be_bytes([raw[0], raw[1]]));
        let y = i64::from(i16::from_be_bytes([raw[2], raw[3]]));
        let z = i64::from(i16::from_be_bytes([raw[4], raw[5]]));
        let magnitude = (x * x + y * y + z * z).isqrt();
        self.deviation_sum += (magnitude - ONE_G).unsigned_abs();
        self.samples += 1;
        Ok(())
    }

    /// Energy returns the average as 0 to 100 and starts a new window.
    pub fn energy(&mut self) -> u8 {
        let mean = match self.samples {
            0 => 0,
            n => self.deviation_sum / u64::from(n),
        };
        self.deviation_sum = 0;
        self.samples = 0;
        energy_from(mean as i64)
    }
}

/// Energy from maps a mean deviation in LSB to 0 to 100, saturating at FULL_SCALE.
fn energy_from(deviation: i64) -> u8 {
    (deviation * 100 / FULL_SCALE).clamp(0, 100) as u8
}

pub fn self_check() {
    assert_eq!(energy_from(0), 0);
    assert_eq!(energy_from(FULL_SCALE / 2), 50);
    assert_eq!(energy_from(FULL_SCALE), 100);
    assert_eq!(energy_from(FULL_SCALE * 10), 100, "saturates above full scale");
}
