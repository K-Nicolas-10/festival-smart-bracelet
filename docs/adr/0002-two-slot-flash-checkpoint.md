# 0002: Two-slot flash counter checkpoint and halt-on-failure

Status: accepted, 2026-12-12

## Context

Tag privacy depends on never reusing a `(key, counter)` pair. A bracelet can lose power at any moment (dead battery, loose power wire, brownout). Writing to flash on every boot or rotation risks a torn write if power fails mid-erase or mid-program, and writing too often wears out flash sectors.

## Decision

- Store checkpoints in two alternating 4 KB sectors (`0x9000` and `0xA000`) inside `espflash`'s default `nvs` partition.
- Format each record as four big-endian `u32` words: `[MAGIC ("HSc2"), key_id, value, CRC32(MAGIC || key_id || value)]`, where `key_id` is the first 4 bytes of `SHA-256("HSck" || key)`. Legacy `"HSck"` (`!(key_id ^ value)`) records remain readable so upgrades preserve existing counters while closing the `key_id == value` torn-write edge case.
- On boot, load the newest valid record matching `key_id` (defaulting to `0` if none exists), advance `counter = saved + 64`, and commit it to the *other* slot with readback verification before starting BLE.
- During runtime, commit again whenever `counter % 64 == 0` (every 16 hours of continuous operation).
- On any flash read/write/readback error or `u32` counter overflow, stop advertising, log `out of service, needs a rekey`, and await `core::future::pending()` forever instead of panicking or rebooting.

## Alternatives

- **Single flash sector:** Power loss between erase and write wipes the counter, resetting it to `0` and causing tag reuse.
- **Write every rotation (every 15 min):** Saves smaller boot jumps, but multiplies flash erase cycles by 64×.
- **Panic / reboot on flash failure:** A reboot loop would repeatedly attempt `+64` jumps and risk exhausting the server's 1024-counter lookahead or broadcasting unsafe counters.
- **Full ESP-IDF NVS driver:** Adds significant dependency and code complexity for storing a single `u32`.

## Consequences

- A torn write leaves the alternate sector's previous valid checkpoint intact; the next boot jumps `+64` ahead of it and never reuses a counter.
- Scoping records by `key_id` prevents a newly flashed key from inheriting an old key's checkpoint.
- A bracelet can survive up to 16 offline reboots (`16 * 64 = 1024`) before exceeding the server's lookahead window.
- Because a missing checkpoint defaults to `0`, erasing the entire flash resets the counter; operators must always rekey after a full flash erase.
