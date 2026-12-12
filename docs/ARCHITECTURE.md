# Architecture — `festival-smart-bracelet`

Technical reference for the ESP32-C6 bracelet firmware (`hackstage-bracelet`).

## 1. System Context

```text
┌────────────────────────────────────────────────────────────────┐
│                  ESP32-C6 (hackstage-bracelet)                 │
│                                                                │
│  [MPU-6500] ──I²C0──▶ motion.rs ──(1-min energy 0..100)──┐     │
│                                                          ▼     │
│  [Flash NVS] ◀──SPI──▶ checkpoint.rs ──(counter)──▶ main.rs    │
│                                                          │     │
│                     HMAC-SHA256("HSv2" || counter) ──────┤     │
│                     NRPA from hardware RNG ──────────────┤     │
│                                                          ▼     │
│                                       trouble-host + BleConnector
│                                            (250 ms, 0 dBm)     │
└──────────────────────────────────────────────┬─────────────────┘
                                               │ BLE 4.2 Legacy ADV
                                               ▼
                                       ESP32 Gateways
```

The bracelet is a unidirectional BLE beacon. It never connects, never responds to scan requests, and never receives data over radio.

## 2. Hardware & Peripheral Map

| Peripheral | Assignment | Purpose |
| --- | --- | --- |
| `USB_DEVICE` | `esp_log::init_usb!` | Serial logging (`info`/`error`) and `espflash` flashing |
| `FLASH` | `0x9000`, `0xA000` | Two 4 KB sectors in espflash's default `nvs` partition for counter checkpoints |
| `TIMG0.timer0` | `esp_rtos::start` | OS/Embassy time base |
| `BT` | `BleConnector` | ESP32-C6 BLE radio controller |
| `RNG` | `esp_hal::rng::Rng` | Hardware entropy for 6-byte non-resolvable private BLE addresses |
| `I2C0` | `GPIO6` (SDA), `GPIO7` (SCL) | Async I²C master (50 ms software timeout) to MPU-6500 at address `0x68` |
| Heap | `esp_alloc` (72 KB) | Dynamic memory required by `esp-radio` / BLE stack |

## 3. Boot Sequence (`src/main.rs`)

1. **HAL, USB log, heap:** Initializes `esp_hal`, USB serial logger, and a 72 KB heap.
2. **Self-checks (`self_check()`):**
   * Verifies `advert()` against the counter `0` and counter `64` vectors from `FIRMWARE.md`.
   * Runs `checkpoint::self_check()` (encode/decode, wrong key, torn write, erased flash, slot selection).
   * Runs `motion::self_check()` (energy scaling, saturation, steady-offset rejection).
   * Any failure panics immediately before flash or BLE is touched.
3. **Key validation:** `KEY` is decoded from `BRACELET_KEY` at compile time via `const fn advert::parse_key`; malformed keys fail the build before flashing.
4. **Counter boot jump:**
   * Loads both flash slots via `Checkpoint::load(peripherals.FLASH, &key)`.
   * Computes `counter = saved.checked_add(64)` (first boot on empty flash: `0 + 64 = 64`).
   * Commits `counter` to the older flash slot and verifies readback **before** starting BLE.
   * On any flash error or `u32` overflow, enters `out_of_service()` forever.
5. **RTOS, BLE, and IMU init:**
   * Starts `esp_rtos` on `TIMG0.timer0` and creates `BleConnector` + `ExternalController<_, 1>`.
   * Initializes `Motion::new(i2c)` on `GPIO6`/`GPIO7`. If the IMU fails `WHO_AM_I` or I²C config, `motion` becomes `None` and the bracelet continues with `energy = 0`.
   * Builds `trouble_host` stack with a fresh hardware-random NRPA (`address[5] &= 0x3F`).

## 4. Runtime Loop (`src/main.rs`)

`main` runs two futures concurrently via `embassy_futures::join`:

1. **`runner.run()`:** Drives the `trouble-host` HCI event/command loop.
2. **Advertising & rotation loop:**
   * Builds `AdvertTemplate::new(&KEY, counter)` once per counter (caching the HMAC tag and mask) and starts `NonconnectableNonscannableUndirected` advertising at `interval_min = interval_max = 250 ms`, `tx_power = 0 dBm`.
   * If `motion` is `Some(m)`: runs `ROTATION_MINUTES` (`15`) one-minute cycles, each executing `BURSTS_PER_MINUTE` (`12`) bursts paced by `Ticker::every(5s)`. Updates the active advert in place via `LeSetAdvData` after minutes 1–14 (skipping the redundant update right before minute-15 teardown; the minute-15 energy carries into the next rotation).
   * If `motion` is `None`: sleeps 15 minutes directly (`energy` remains `0`) without redundant HCI updates.
   * After 15 minutes:
     1. Drops the `advertiser` handle and sends `LeSetAdvEnable(false)`.
     2. Generates a new NRPA and sends `LeSetRandomAddr`.
     3. Increments `counter` with `checked_add(1)` (halts in `out_of_service` on overflow).
     4. If `next % 64 == 0`, commits `next` to flash via `store.commit(next)` (halts on failure).
     5. Loops to start advertising the new counter.

## 5. Module Details

### `src/checkpoint.rs` & `src/checkpoint_codec.rs` — Durable Counter Storage

* **Slots:** Two 4 KB flash sectors at `0x9000` and `0xA000` (inside `espflash`'s default `nvs` partition at `0x9000`, size `0x6000`).
* **Record format (16 bytes / 4 × `u32`):**
  ```text
  [ MAGIC ("HSc2"), key_id, value, CRC32(MAGIC || key_id || value) ]
  ```
  where `key_id = u32::from_be_bytes(SHA-256("HSck" || key)[0..4])`. Legacy `"HSck"` records (`!(key_id ^ value)`) are still decoded on read so firmware upgrades preserve existing counters.
* **Alternating writes:** `load()` reads both slots, discards records that fail validation or belong to another `key_id`, picks the highest valid counter, and sets `next` to the *other* slot.
* **Crash safety:** `commit()` erases `SLOTS[next]`, writes the 4 words, reads them back to verify equality, and flips `next = 1 - next`. Power loss mid-erase or mid-write leaves the previous slot intact.
* **Counter budget:** Boot jump = `64`. Server lookahead = `1024` counters. A bracelet can survive up to 16 reboots without being seen by the server before falling outside the lookahead window.

### `src/motion.rs` & `src/motion_math.rs` — MPU-6500 Movement Energy

* **Configuration (`Motion::new`):**
  * Verifies `WHO_AM_I` (`0x75`) == `0x70` (MPU-6500) over async I²C with a 50 ms per-transaction software timeout.
  * Clears sleep (`PWR_MGMT_1 = 0x00`), disables all 3 gyro axes (`PWR_MGMT_2 = 0x07`), sets accelerometer range to ±8 g (`ACCEL_CONFIG = 0x10`, `1 g = 4096 LSB`) to prevent clipping during energetic arm swings, then immediately puts the chip to sleep (`PWR_MGMT_1 = 0x40`).
* **Burst sampling (`Motion::burst`):**
  * Wakes chip (`PWR_MGMT_1 = 0x00`), waits `STARTUP = 30 ms` (datasheet requires 20 ms).
  * Takes up to `10` readings with `100 ms` intervals *between* samples (~0.9 s active sampling, no wasted trailing delay before sleep). Each reading computes integer Euclidean magnitude:
    $$\lvert a \rvert = \lfloor \sqrt{x^2 + y^2 + z^2} \rfloor$$
  * Discards partial failed bursts with fewer than 2 samples (avoiding a fake zero-deviation sample pulling down the average).
  * Computes mean absolute deviation from the burst's own mean:
    $$\text{burst\_deviation} = \sum_{i=1}^{n} \lvert m_i - \bar{m} \rvert$$
    Using the burst's own mean cancels static DC offsets (e.g., a sensor reading 1.07 g at rest still scores `0`).
  * Puts the chip back to sleep (`PWR_MGMT_1 = 0x40`) even if a mid-burst read fails.
* **Minute aggregation (`Motion::energy`):**
  * Divides accumulated `deviation_sum` by total `samples` (up to 120/min), resets accumulators, and maps linearly to `0..=100` saturating at `FULL_SCALE = 0.5 g` (`2048 LSB`).

## 6. Failure Modes & Behavior

| Failure | Behavior | Recovery |
| --- | --- | --- |
| `self_check()` failure | Panics on boot before flash/BLE init | Fix firmware build |
| Invalid `BRACELET_KEY` length/hex | Panics on boot in `parse_key()` | Rebuild with valid 32-hex-char key |
| Flash read/write/readback failure | Stops advertising, logs `out of service, needs a rekey: flash`, halts forever | Erase flash & provision new key |
| Counter `u32` overflow | Stops advertising, logs `out of service, needs a rekey: counter exhausted`, halts forever | Erase flash & provision new key |
| MPU-6500 missing / wrong `WHO_AM_I` | Logs error, sets `motion = None`, advertises `energy = 0` | Check wiring/sensor; tracking unaffected |
| Transient I²C burst read failure | Sleeps IMU, counts failure, logs per-minute error count, uses partial/remaining samples | Automatic next burst |
