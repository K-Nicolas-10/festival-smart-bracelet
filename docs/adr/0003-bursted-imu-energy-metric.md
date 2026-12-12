# 0003: Bursted MPU-6500 sampling and burst-centered energy score

Status: accepted, 2026-12-12

## Context

The Hackstage "Festival Wrapped" experience highlights each attendee's most energetic 30-minute window. The bracelet has only a single 1-byte telemetry slot (byte 18, shared with the legacy `sealedBattery` field name) and runs on a small battery with no backchannel for streaming raw IMU data. Real MPU-6500 units also exhibit static per-chip accelerometer gain/offset errors (observed ~1.07 g at rest).

## Decision

- Connect an MPU-6500 accelerometer over async `I2C0` (`GPIO6` SDA, `GPIO7` SCL, address `0x68`, 50 ms transaction timeout) configured at ±8 g (`1 g = 4096 LSB`) to avoid clipping during vigorous arm swings, with all three gyroscope axes disabled (`PWR_MGMT_2 = 0x07`).
- Sample in bursts: every 5 s, wake the sensor, wait 30 ms for startup, capture 10 acceleration magnitude readings at 10 Hz (sleeping between samples only, ~0.93 s active), discard partial bursts with `< 2` samples, then immediately put the chip back into sleep mode (`PWR_MGMT_1 = 0x40`) even on I²C error.
- Score movement using mean absolute deviation from each burst's *own* mean magnitude rather than subtracting a fixed `1.0 g` constant.
- Average deviations across 12 bursts (120 samples / 1 minute), scale linearly to `0..=100` saturating at `0.5 g` (`2048 LSB`), and update byte 18 of the active BLE advert every minute (skipping the final minute right before rotation teardown).
- If the IMU is absent or fails at boot, log the error and advertise `energy = 0` so counting and zone tracking continue unimpeded.

## Alternatives

- **Continuous IMU sampling with gyro enabled:** Draws several times more current with no benefit for a 1-minute scalar summary.
- **Subtracting fixed `1.0 g` (`16384 LSB`):** Boards with ~1.07 g resting bias report fake baseline energy (~14%) even while motionless on a table.
- **Per-unit factory IMU calibration:** Requires calibrating and storing per-board offsets during provisioning.
- **Failing boot if IMU is missing:** Breaks crowd counting and zone localization when a bracelet has a loose I²C wire or no IMU installed.

## Consequences

- A stationary bracelet scores `0` regardless of resting DC offset or orientation.
- The IMU sleeps ~79% of the time (~1.03 s awake every 5 s) with the gyro powered down.
- Very slow motion changes slower than 1 s are filtered out by per-burst mean centering, which is desirable for detecting rhythmic dancing/clapping.
- Byte 18 remains `0..=100` before XOR sealing, preserving full wire compatibility with gateways and the server's `sealedBattery` field.
