# AGENTS.md

Guide for contributors and AI agents working on `festival-smart-bracelet` (`hackstage-bracelet`).

## System Role

This firmware runs on an **ESP32-C6** bracelet. It broadcasts a rotating 19-byte BLE legacy advertisement every 250 ms. It has no Wi-Fi, no GATT services, no scan response, and no two-way communication with gateways or the server.

The full ecosystem consists of three repositories:
1. `bracelet` (this repo) — BLE transmitter (ESP32-C6, Rust).
2. `gateway` — BLE passive scanner and HTTP batch forwarder (ESP-WROOM-32, Rust).
3. `hackstage-web` — Go ConnectRPC server, PostgreSQL storage, and React dashboard.

Authoritative cross-repo contract: `FIRMWARE.md` (mirrored in `hackstage-web/docs/FIRMWARE.md`) and `hackstage-web/proto/hackstage/v1/ingest.proto`.

## Non-Negotiable Interoperability Invariants

Do **not** change any of the following without coordinating updates across `bracelet`, `gateway`, and `hackstage-web`:

1. **19-byte legacy advert layout** (`src/main.rs`):
   * Bytes `0..3`: `02 01 06` (LE General Discoverable, BR/EDR Not Supported).
   * Bytes `3..5`: `0F FF` (length 15, Manufacturer Specific Data).
   * Bytes `5..7`: `FF FF` (Company ID `0xFFFF`, little-endian).
   * Bytes `7..10`: `48 53 02` (`"HS"`, protocol version `0x02`).
   * Bytes `10..18`: `HMAC-SHA256(key, "HSv2" || counter_be32)[0..8]`.
   * Byte `18`: `energy ^ mac[8]` where `energy` is `0..=100`.
2. **BLE advertising mode:** Legacy, non-connectable, non-scannable undirected (`ADV_NONCONN_IND`). Gateways run BLE 4.2 scanners; do not switch to BLE 5 extended advertising. Do not add device names, serial numbers, or scan responses.
3. **Address and tag rotation order:** Always stop advertising (`LeSetAdvEnable(false)`) before updating the random address (`LeSetRandomAddr`) and starting the next counter's advert. An old BLE address must never transmit a new tag.
4. **Counter monotonicity & server lookahead:**
   * Boot advances `saved + 64` and commits to flash *before* starting the radio.
   * Runtime commits every multiple of `64`.
   * The server lookahead window is `[last_seen - 1, last_seen + 1024]`. Increasing `CHECKPOINT_STEP` reduces surviving offline reboots before the bracelet falls out of the server's window.
5. **Energy byte bounds:** `energy` must stay in `0..=100` (values `> 100` after unsealing are ignored as invalid by `hackstage-web/internal/ingest/service.go`). Note that the gateway and protobuf contract still call this wire byte `sealedBattery` / `sealed_battery`.
6. **Known-answer vectors:** `self_check()` must keep passing the exact vectors in `FIRMWARE.md` (counter 0 and counter 64 for key `000102030405060708090a0b0c0d0e0f`, energy `87`).

## Codebase Map

* `src/lib.rs` — Pure `no_std` library target for host unit tests (`advert`, `checkpoint_codec`, `motion_math`).
* `src/advert.rs` — Compile-time `parse_key`, cached HMAC-SHA256 `AdvertTemplate`, strict Bluetooth NRPA validator.
* `src/checkpoint_codec.rs` — `HSc2` CRC-32 + legacy `HSck` record codec, `key_id`, slot selection.
* `src/motion_math.rs` — ±8 g (`4096 LSB/g`) magnitude, burst-centered deviation, and `EnergyAccumulator`.
* `src/main.rs` — `#[esp_hal::main]` entry point, USB serial log init, heap allocator, `self_check()`, checkpoint boot jump, async I²C + IMU setup, BLE stack (`trouble-host`), 1-minute energy refresh loop, 15-minute tag/NRPA rotation loop, `out_of_service()`.
* `src/checkpoint.rs` — Two-sector NVS flash storage (`0x9000`, `0xA000`) with read-after-write verification.
* `src/motion.rs` — Async I²C driver for MPU-6500 (`0x68`, `WHO_AM_I = 0x70`, ±8 g, 50 ms software timeout), gyro shutdown, sleep/wake bursts.

## Build and Verification

* Toolchain is pinned in `rust-toolchain.toml` (`stable`, target `riscv32imac-unknown-none-elf`).
* Run host unit tests for pure logic:
  ```sh
  cargo test --lib --target x86_64-unknown-linux-gnu
  ```
* Always supply a valid 32-char hex `BRACELET_KEY` when checking target compilation (validated at compile time):
  ```sh
  BRACELET_KEY=000102030405060708090a0b0c0d0e0f cargo check --release
  BRACELET_KEY=000102030405060708090a0b0c0d0e0f cargo check --release --features imu-log,bench-log
  ```
* Self-checks also execute on target at every boot.
* Keep `unsafe` confined strictly to flash erase/write in `src/checkpoint.rs` with explicit `// SAFETY:` comments.

## Security and Privacy Rules

* Never commit real bracelet keys or `.env` files.
* Never log the raw `BRACELET_KEY`.
* Never reset a counter under the same key; if persistence fails or counter overflows, halt in `out_of_service()` rather than panicking/rebooting.
* Do not store attendee IDs, claim codes, or dashboard metadata on the bracelet.

## Comments

Follow the project-wide style from `hackstage-web/AGENTS.md`:

* Default: no comments. Clear names replace them.
* Write a comment only when the code cannot show the reason: a non-obvious decision/trade-off, a workaround with an issue link, or an external hardware/spec constraint.
* Never write changelog comments ("now uses X", "fixed Y").
* Use Simplified Technical English: one idea per sentence (max 20 words), active voice, present tense, say why not what, no filler ("basically", "simply", "note that").

## Git

* Commits: Conventional Commits, imperative, max 72 characters.
* Scope is the module or area (e.g., `feat(motion): ...`, `fix(checkpoint): ...`, `docs: ...`).
