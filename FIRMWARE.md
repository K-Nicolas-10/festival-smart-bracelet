# Hackstage v2 firmware spec

What the bracelet broadcasts, how the tag rotates, and how the counter survives
power loss. The code in `src/` implements exactly this document; its self-checks
assert the known answers below.

## Advertising payload

19 bytes of legacy advertising data, non-connectable and non-scannable:

| Bytes | Value | Meaning |
|-------|-------|---------|
| 0–2 | `02 01 06` | Flags: LE General Discoverable, BR/EDR not supported |
| 3 | `0F` | Manufacturer Specific Data length: 15 |
| 4 | `FF` | Manufacturer Specific Data type |
| 5–6 | `FF FF` | Company ID `0xFFFF` (placeholder) |
| 7–8 | `48 53` (`"HS"`) | Protocol magic |
| 9 | `02` | Protocol version |
| 10–17 | tag | First 8 bytes of `HMAC-SHA256(key, "HSv2" ‖ counter_be32)` |
| 18 | energy | `energy_percent XOR tag_byte_8`, where `tag_byte_8` is byte 8 of the HMAC and energy is 0 to 100 |

The tag is the only identity in the advert. Without the key, two adverts cannot
be linked to the same bracelet.

## Energy

The bracelet has an MPU-6500 accelerometer on I²C (SDA GPIO6, SCL GPIO7,
address 0x68). The gyro is off and the chip sleeps between bursts. Every 5 s
it wakes for one burst of 10 readings at 10 Hz, 120 readings a minute. Each
reading measures how far the acceleration magnitude strays from the burst's
own mean, so a sensor that reads slightly off 1 g at rest still scores 0 when still.

Every minute, the mean deviation maps to 0–100 (saturating at 0.5 g) and
replaces byte 18 of the current advert. The tag and address stay the same, so
energy lags by at most one minute. The server keeps 5-minute slots and finds
the most energetic 30 minutes of the night.

If the IMU does not answer at boot or a read fails, the bracelet logs the error
and advertises energy 0. Counting and locating keep working.

## Rotation

- The counter starts at `saved + 64` on every boot and increments by one every
  rotation.
- The tag is recomputed from the new counter; the energy byte rides along.
- Rotation interval: 15 minutes.
- A fresh non-resolvable private address (random, top two bits of the last byte
  cleared) is set at boot and at every rotation. The advertiser is stopped
  before the address changes, so the old address never carries the new tag.

## Counter and power loss

Reusing a counter with a new tag would let an observer link two sightings, so
the counter is checkpointed before it is used.

- **Slots:** two sectors of espflash's `nvs` partition, `0x9000` and `0xA000`.
  They take turns, so a write torn by power loss leaves the other sector's
  valid, older checkpoint in place.
- **Record:** four big-endian words `MAGIC "HSc2"`, `key_id`, `value`,
  `CRC32(MAGIC ‖ key_id ‖ value)`. Legacy `"HSck"` records (`!(key_id ^ value)`)
  are still accepted on read so upgrades preserve existing counters. A record is
  valid only if it checks cleanly and its `key_id` matches the current key.
- **Key id:** first 4 bytes of `SHA-256("HSck" ‖ key)`. Checkpoints of different
  keys are never mistaken for each other.
- **When written:** at boot, before advertising starts; then whenever the next
  counter is a multiple of 64. Each boot also jumps 64 ahead, so counters used
  before a power loss are never reused.
- **Missing checkpoint:** treated as 0, i.e. a new key. Erasing the whole flash
  resets the counter, so rekey after erasing.

## Out of service

If the flash cannot be read or written, or the counter would overflow, the
bracelet logs `out of service, needs a rekey` and halts forever. It does not
reboot: a reboot would skip ahead another 64 counters. Recover by erasing the
flash and flashing a new key.

## Known answers

Key `000102030405060708090a0b0c0d0e0f`, energy 87%.

Counter 0:

```
02 01 06 0F FF FF FF 48 53 02 8F 1E 5C A5 EF 4F 23 11 66
```

First boot (counter 64):

```
02 01 06 0F FF FF FF 48 53 02 E5 DE A7 94 51 BF 89 CB 68
```
