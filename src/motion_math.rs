//! Pure accelerometer energy math shared between ESP32-C6 firmware and host tests.

/// At ±8 g full scale (MPU-6500 AFS_SEL = 2), one g is 4096 LSB.
pub const ONE_G: i64 = 4096;
/// Mean deviation from the burst mean that maps to 100% energy (0.5 g).
pub const FULL_SCALE: i64 = ONE_G / 2;

/// Computes integer Euclidean acceleration magnitude in LSB.
pub fn magnitude(x: i16, y: i16, z: i16) -> i64 {
    let (x, y, z) = (i64::from(x), i64::from(y), i64::from(z));
    (x * x + y * y + z * z).isqrt()
}

/// Sums how far each reading strays from the burst's own mean.
/// The mean replaces a fixed 1 g, so a chip that reads 1.07 g at rest still scores 0 when still.
pub fn burst_deviation(magnitudes: &[i64]) -> u64 {
    if magnitudes.len() < 2 {
        return 0;
    }
    let mean = magnitudes.iter().sum::<i64>() / magnitudes.len() as i64;
    magnitudes.iter().map(|m| (m - mean).unsigned_abs()).sum()
}

/// Maps a mean deviation in LSB to 0..=100, saturating at FULL_SCALE.
pub fn energy_from(deviation: i64) -> u8 {
    (deviation * 100 / FULL_SCALE).clamp(0, 100) as u8
}

/// Accumulates bursts over a one-minute window and computes the 0..=100 energy score.
#[derive(Default)]
pub struct EnergyAccumulator {
    deviation_sum: u64,
    samples: u32,
}

impl EnergyAccumulator {
    pub const fn new() -> Self {
        Self { deviation_sum: 0, samples: 0 }
    }

    /// Adds one burst. Bursts with fewer than 2 samples are ignored so glitches do not bias toward 0.
    pub fn record_burst(&mut self, magnitudes: &[i64]) {
        if magnitudes.len() < 2 {
            return;
        }
        self.deviation_sum += burst_deviation(magnitudes);
        self.samples += magnitudes.len() as u32;
    }

    /// Returns the window's energy score (0..=100) and resets the accumulator.
    pub fn finish(&mut self) -> u8 {
        let mean = match self.samples {
            0 => 0,
            n => self.deviation_sum / u64::from(n),
        };
        self.deviation_sum = 0;
        self.samples = 0;
        energy_from(mean as i64)
    }
}

pub fn self_check() {
    assert_eq!(energy_from(0), 0);
    assert_eq!(energy_from(FULL_SCALE / 2), 50);
    assert_eq!(energy_from(FULL_SCALE), 100);
    assert_eq!(energy_from(FULL_SCALE * 10), 100, "saturates above full scale");
    // At rest a board may read ~1.07 g. A steady offset must not count as movement.
    let still = ONE_G * 107 / 100;
    assert_eq!(burst_deviation(&[still; 10]), 0, "a steady offset is not movement");
    assert_eq!(burst_deviation(&[ONE_G, 3 * ONE_G]), 2 * ONE_G as u64);
    assert_eq!(burst_deviation(&[]), 0);
    assert_eq!(burst_deviation(&[ONE_G]), 0);

    let mut acc = EnergyAccumulator::new();
    acc.record_burst(&[ONE_G, ONE_G + 2 * FULL_SCALE]);
    // A single-sample failed burst must not pull down the average.
    acc.record_burst(&[ONE_G]);
    assert_eq!(acc.finish(), 100);
    assert_eq!(acc.finish(), 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_check_passes() {
        self_check();
    }

    #[test]
    fn high_g_values_do_not_overflow() {
        let m = magnitude(i16::MAX, i16::MAX, i16::MAX);
        assert!(m > 13 * ONE_G);
    }
}
