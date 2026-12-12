//! MPU-6500 accelerometer sampling, per FIRMWARE.md "Energy".
//!
//! The bracelet has no radio to send a stream, so it averages how far acceleration
//! strays from its resting value over one minute and advertises that as one byte.
//! The chip sleeps between short bursts to save the battery.

use embassy_time::{Duration, Timer};
use esp_hal::{
    Async,
    i2c::master::{Error as I2cError, I2c},
};
use hackstage_bracelet::motion_math::{EnergyAccumulator, magnitude};

/// AD0 tied low selects 0x68.
const ADDRESS: u8 = 0x68;
const WHO_AM_I: u8 = 0x75;
const PWR_MGMT_1: u8 = 0x6B;
const PWR_MGMT_2: u8 = 0x6C;
const SLEEP: u8 = 0x40;
/// Turns off the three gyro axes. The gyro draws several times the accelerometer's current.
const GYRO_OFF: u8 = 0x07;
const ACCEL_CONFIG: u8 = 0x1C;
/// ±8 g range (AFS_SEL = 2) avoids clipping during vigorous arm swings and clapping.
const ACCEL_RANGE_8G: u8 = 0x10;
const ACCEL_XOUT_H: u8 = 0x3B;
const CHIP_ID: u8 = 0x70;

/// Datasheet accelerometer start-up time from sleep is 20 ms.
const STARTUP: Duration = Duration::from_millis(30);
/// One burst is 10 readings at 10 Hz. Dance moves repeat, so short bursts still catch them.
const BURST_SAMPLES: usize = 10;
const BURST_SAMPLE_INTERVAL: Duration = Duration::from_millis(100);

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
    i2c: I2c<'d, Async>,
    acc: EnergyAccumulator,
}

impl<'d> Motion<'d> {
    /// Selects ±8 g, turns the gyro off, and puts the chip to sleep until the first burst.
    pub async fn new(i2c: I2c<'d, Async>) -> Result<Self, Error> {
        let mut motion = Self { i2c, acc: EnergyAccumulator::new() };
        let mut id = [0u8; 1];
        motion.i2c.write_read_async(ADDRESS, &[WHO_AM_I], &mut id).await?;
        if id[0] != CHIP_ID {
            return Err(Error::WrongChip(id[0]));
        }
        motion.i2c.write_async(ADDRESS, &[PWR_MGMT_1, 0x00]).await?;
        motion.i2c.write_async(ADDRESS, &[PWR_MGMT_2, GYRO_OFF]).await?;
        motion.i2c.write_async(ADDRESS, &[ACCEL_CONFIG, ACCEL_RANGE_8G]).await?;
        motion.i2c.write_async(ADDRESS, &[PWR_MGMT_1, SLEEP]).await?;
        Ok(motion)
    }

    /// Wakes the chip, captures one burst of readings, and puts it back to sleep.
    pub async fn burst(&mut self) -> Result<(), Error> {
        self.i2c.write_async(ADDRESS, &[PWR_MGMT_1, 0x00]).await?;
        Timer::after(STARTUP).await;
        let mut magnitudes = [0i64; BURST_SAMPLES];
        let mut taken = 0;
        let mut result = Ok(());
        for i in 0..BURST_SAMPLES {
            match self.sample().await {
                Ok(v) => magnitudes[i] = v,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
            taken += 1;
            if i + 1 < BURST_SAMPLES {
                Timer::after(BURST_SAMPLE_INTERVAL).await;
            }
        }
        self.acc.record_burst(&magnitudes[..taken]);
        // Sleep even after a failed read, so one glitch does not drain the battery.
        self.i2c.write_async(ADDRESS, &[PWR_MGMT_1, SLEEP]).await?;
        result
    }

    /// Reads one XYZ sample and returns its acceleration magnitude in LSB.
    async fn sample(&mut self) -> Result<i64, Error> {
        let mut raw = [0u8; 6];
        self.i2c.write_read_async(ADDRESS, &[ACCEL_XOUT_H], &mut raw).await?;
        let x = i16::from_be_bytes([raw[0], raw[1]]);
        let y = i16::from_be_bytes([raw[2], raw[3]]);
        let z = i16::from_be_bytes([raw[4], raw[5]]);
        let mag = magnitude(x, y, z);
        #[cfg(feature = "imu-log")]
        {
            use hackstage_bracelet::motion_math::ONE_G;
            log::info!(
                "imu mg x {:5} y {:5} z {:5} |a| {:5}",
                i64::from(x) * 1000 / ONE_G,
                i64::from(y) * 1000 / ONE_G,
                i64::from(z) * 1000 / ONE_G,
                mag * 1000 / ONE_G
            );
        }
        Ok(mag)
    }

    /// Returns the average energy (0..=100) and starts a new window.
    pub fn energy(&mut self) -> u8 {
        self.acc.finish()
    }
}
