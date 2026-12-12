# festival-smart-bracelet

Firmware for the festival smart bracelet: an ESP32-C6 that advertises a
rotating, keyed BLE tag. Organizers' beacons read the tag to count and locate
bracelets without the bracelet ever broadcasting a stable identifier.

- **Payload:** Hackstage v2, 19 bytes of legacy advertising data, see [FIRMWARE.md](FIRMWARE.md).
- **Rotation:** new tag and new random BLE address every 15 minutes.
- **Durability:** a counter checkpoint in flash survives power loss; a bracelet
  that cannot keep its counter safe goes out of service instead of reusing tags.

## Hardware

ESP32-C6 with an MPU-6500 accelerometer on I²C (SDA GPIO6, SCL GPIO7). The
accelerometer drives the energy byte in the advert; see [FIRMWARE.md](FIRMWARE.md).

## Build

Requires a stable Rust toolchain with the `riscv32imac-unknown-none-elf`
target (pinned in `rust-toolchain.toml`) and the key, passed at compile time as
32 hex characters:

```sh
export BRACELET_KEY=000102030405060708090a0b0c0d0e0f
cargo build --release
```

The key is baked into the firmware image; it is never written to the repo.
Firmware refuses to build without it.

## Flash

With [espflash](https://github.com/esp-rs/espflash) installed:

```sh
cargo run --release
```

`.cargo/config.toml` sets espflash as the runner with `--monitor`.

## Layout

| File | What it does |
|------|--------------|
| `src/main.rs` | BLE advertising, key derivation, rotation loop |
| `src/motion.rs` | MPU-6500 sampling and the energy average |
| `src/checkpoint.rs` | Two-slot flash checkpoint for the counter |

Both files run assert-based self-checks against the known answers in
[FIRMWARE.md](FIRMWARE.md) at every boot.

## License

No license yet: all rights reserved.
