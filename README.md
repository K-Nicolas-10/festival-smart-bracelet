# festival-smart-bracelet

[![CI](https://github.com/K-Nicolas-10/festival-smart-bracelet/actions/workflows/ci.yml/badge.svg)](https://github.com/K-Nicolas-10/festival-smart-bracelet/actions/workflows/ci.yml) [![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

> Part of **BPConnect**, built for Hackstage: [bracelet](https://github.com/K-Nicolas-10/festival-smart-bracelet) (this repo) → [gateway](https://github.com/K-Nicolas-10/gateway) → [dashboard + Wrapped](https://github.com/K-Nicolas-10/hackstage-web)

<p align="center"><img src="docs/images/concept.jpg" alt="Concept render of the festival wristband with the ESP32-C6, accelerometer and CR2032 module" width="640"></p>
<p align="center"><sub>Concept render of the wristband module, not a manufactured product.</sub></p>

BLE beacon firmware for the Hackstage / BPConnect festival tracking system. Runs on an **ESP32-C6**, written in `no_std` Rust with Embassy and trouBLE.

Each bracelet advertises a rotating, HMAC-derived BLE tag and a sealed movement energy score. Gateways scan these adverts passively and forward them to the Hackstage server, which resolves each bracelet without the bracelet ever broadcasting a static identifier.

```text
bracelet (this repo) ──BLE legacy advert (4 Hz)──▶ gateway ──HTTP POST (1 Hz)──▶ Hackstage server
```

What attendees get out of it: the movement energy and zone visits this firmware broadcasts become their personal **Festival Wrapped** story.

<p align="center"><img src="docs/images/wrapped.jpg" alt="Four Festival Wrapped story slides: minutes of live music, time per stage, top stage and top three artists" width="820"></p>

## Key Properties

* **Payload:** 19-byte legacy non-connectable, non-scannable BLE advertisement (Hackstage v2). See [FIRMWARE.md](FIRMWARE.md).
* **Privacy by rotation:** New 8-byte HMAC-SHA256 tag and new non-resolvable private BLE address (NRPA) every 15 minutes. Advertising stops before the address updates so an old address never carries a new tag.
* **Movement energy:** Samples an MPU-6500 accelerometer in 1 s bursts every 5 s (sleeping between bursts), averages motion deviation over 1 minute, and updates byte 18 (`energy XOR mac[8]`) without changing the tag or BLE address.
* **Power-loss durability:** Persists a counter checkpoint in two alternating flash sectors (`0x9000`, `0xA000`) every 64 rotations and advances `+64` on every boot so counters are never reused.
* **Fail-safe halt:** If flash I/O fails or the 32-bit counter would overflow, the bracelet stops advertising, logs `out of service, needs a rekey`, and halts forever instead of rebooting.

## Hardware

![Bracelet and gateway wiring](docs/wiring.png)

Source: [`docs/wiring.svg`](docs/wiring.svg).

* **MCU:** ESP32-C6 (`riscv32imac-unknown-none-elf`), USB Serial/JTAG for flashing and logging.
* **IMU:** MPU-6500 (`WHO_AM_I = 0x70`) connected over `I2C0`:
  * `SDA` → `GPIO6`
  * `SCL` → `GPIO7`
  * `AD0` tied low → I²C address `0x68`
* **Graceful degradation:** If the MPU-6500 is missing or fails to respond, the bracelet logs the error and advertises energy `0`. Counting and zone positioning continue normally.

## Build and Flash

### Prerequisites

* Stable Rust toolchain with the `riscv32imac-unknown-none-elf` target (pinned in [rust-toolchain.toml](rust-toolchain.toml)).
* [`espflash`](https://github.com/esp-rs/espflash) on `PATH` (configured as the Cargo runner in [.cargo/config.toml](.cargo/config.toml)).

### Provisioning Key

Pass the bracelet's 16-byte secret key as 32 hex characters via `BRACELET_KEY` at compile time. Obtain or register keys through the `hackstage-web` CLI (`make -s bracelets ARGS=import` or `make -s bracelets ARGS="create 100"`).

```sh
export BRACELET_KEY=000102030405060708090a0b0c0d0e0f
cargo build --release
```

* The firmware refuses to compile if `BRACELET_KEY` is unset.
* Never commit real event keys to git. The example key above is the public bench test key from [FIRMWARE.md](FIRMWARE.md).
* Treat flashed boards and built binaries as secrets because the key is compiled into the firmware image.

### Flashing and Monitoring

```sh
BRACELET_KEY=000102030405060708090a0b0c0d0e0f cargo run --release
```

To log every raw accelerometer sample in milli-g for wiring and calibration checks, enable the `imu-log` feature. To log raw counter and tag hex bytes during bench verification, enable `bench-log` (release builds omit raw tags from serial logs):

```sh
BRACELET_KEY=000102030405060708090a0b0c0d0e0f cargo run --release --features imu-log,bench-log
```

### Host Unit Tests

Pure protocol, checkpoint codec, and energy math modules live in the library target and can be tested on the host without ESP32 hardware:

```sh
cargo test --lib --target x86_64-unknown-linux-gnu
```

## Serial Log

On boot, all three modules run assert-based self-checks against the known answers in [FIRMWARE.md](FIRMWARE.md). Any mismatch panics immediately before touching flash or radio.

```text
self-check passed
previous checkpoint 0, saved boot counter 64
counter 64, tag [E5, DE, A7, 94, 51, BF, 89, CB], energy 0
energy 12
```

### Recovery from Out-of-Service or Counter Drift

* If a unit logs `out of service, needs a rekey` or reboots more than 16 times without a server counter update (exhausting the server's 1024-counter lookahead window), erase flash completely (`espflash erase-flash`) and flash a **new** key.
* Never erase flash and re-flash the **same** key, as that resets the counter to 64 and causes counter reuse.

## Repository Layout

| Path | Description |
| --- | --- |
| [src/lib.rs](src/lib.rs) | `no_std` library root exposing host-testable pure modules |
| [src/advert.rs](src/advert.rs) | Compile-time key parser, cached HMAC-SHA256 `AdvertTemplate`, NRPA validation |
| [src/checkpoint_codec.rs](src/checkpoint_codec.rs) | CRC-32 (`HSc2`) + legacy (`HSck`) checkpoint codec and slot selection |
| [src/motion_math.rs](src/motion_math.rs) | Pure ±8 g acceleration magnitude, burst deviation, and 0–100 energy accumulator |
| [src/main.rs](src/main.rs) | Boot sequence, async I²C init, BLE advertising & 15-minute rotation loop |
| [src/checkpoint.rs](src/checkpoint.rs) | Two-slot NVS flash counter checkpoint with readback verification |
| [src/motion.rs](src/motion.rs) | Async MPU-6500 I²C driver and sleep/wake burst sampling |
| [FIRMWARE.md](FIRMWARE.md) | Wire-level Hackstage v2 protocol spec and known-answer test vectors |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Detailed module architecture, hardware map, state machines, and failure modes |
| [docs/adr/](docs/adr/README.md) | Architecture Decision Records |
| [AGENTS.md](AGENTS.md) | Coding conventions, interoperability invariants, and contributor/agent guide |

## License

[MIT](LICENSE)
