# 0004: `no_std` Embassy stack with boot-time self-checks

Status: accepted, 2026-12-12

## Context

The bracelet runs on a single-core RISC-V ESP32-C6 (`riscv32imac-unknown-none-elf`) with strict memory and timing constraints, and needs reliable cryptographic tag derivation, BLE HCI control, flash persistence, and periodic IMU bursts. Because the binary is `#![no_std]` and `#![no_main]` for an embedded target, standard `cargo test` cannot run directly on the host without target splitting.

## Decision

- Build on `no_std` Rust with `esp-hal`, `esp-rtos`, `esp-radio`, `embassy-executor`, and `trouble-host`.
- Keep all pure logic (`advert`, `checkpoint_codec`, `motion_math`) in a `no_std` library target (`src/lib.rs`) covered by both host-runnable `cargo test --lib --target x86_64-unknown-linux-gnu` and boot-time `self_check()` assertions before touching flash or radio.
- Assert directly against all known-answer vectors published in `FIRMWARE.md` (counters `0`, `64`, `65`, `128`).

## Alternatives

- **ESP-IDF / C++ (or `esp-idf-svc` `std` Rust):** Larger firmware footprint, heavier build toolchain, and less explicit control over exact BLE advertising sequences and raw HCI commands.
- **Host-only unit tests:** Faster feedback in CI, but does not verify the compiled target binary running on the RISC-V CPU.

## Consequences

- Any protocol regression in HMAC, byte ordering, checkpoint tear-detection, or energy math causes an immediate, obvious panic on first boot on the bench.
- Single-crate layout stays small (~475 lines across 3 files) and uses the standard `stable` Rust toolchain without `espup`.
- Running automated unit tests in CI without hardware requires extracting pure logic into a host-testable library crate (see future improvements).
