# 0001: Rotating HMAC-SHA256 tags and non-resolvable private addresses

Status: accepted, 2026-12-12

## Context

Festival bracelets broadcast BLE advertisements that any nearby smartphone can capture without pairing. A static identifier or static BLE MAC address lets any third party track an attendee across the venue or replay spoofed sightings. Bracelets have no real-time clock, no network link, and may sit powered off for days before an event.

## Decision

- Provision each bracelet with a unique 16-byte secret key at compile time via `BRACELET_KEY` (`env!()`).
- Derive an 8-byte tag and 1-byte mask from a monotonic 32-bit counter:
  `mac = HMAC-SHA256(key, "HSv2" || counter_be32)`, `tag = mac[0..8]`, `sealed_energy = energy ^ mac[8]`.
- Broadcast a 19-byte legacy, non-connectable, non-scannable advertisement every 250 ms at 0 dBm, with no device name or scan response.
- Rotate the counter and generate a fresh 6-byte non-resolvable private address (`address[5] &= 0x3F`) from the ESP32-C6 hardware RNG every 15 minutes.
- Stop advertising (`LeSetAdvEnable(false)`) before updating the random address (`LeSetRandomAddr`), so the old address never carries the new tag.
- Allow byte 18 (`sealed_energy`) to refresh every minute in place via `LeSetAdvData` without rotating the tag or address.

## Alternatives

- **Static bracelet IDs:** Simpler, but allows trivial third-party tracking and spoofing.
- **Time-based rotation (e.g. Eddystone-EID):** Requires an accurate RTC across days of power-off; crystal drift breaks synchronization.
- **BLE 5 Extended Advertising:** Larger payload, but gateways use ESP32 (BLE 4.2) and cannot scan extended adverts.
- **Runtime NVS key provisioning:** Avoids rebuilding per unit, but adds a provisioning protocol/tool for the bench phase.

## Consequences

- Third-party observers cannot link adverts across 15-minute boundaries without the server's key database.
- Masking byte 18 with `mac[8]` prevents a steady energy value from correlating tags across rotations.
- Each bracelet requires its own build/flash with its unique `BRACELET_KEY`, and flashed images must be handled as secrets.
- Mirrors `hackstage-web/docs/adr/0008-rotating-bracelet-tags.md`.
