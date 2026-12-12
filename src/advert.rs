//! Hackstage v2 BLE advertisement construction and key/address validation.

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// Precomputed Hackstage v2 advertisement for one counter value.
/// Caches the HMAC-SHA256 tag and mask so per-minute energy refreshes avoid rehashing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvertTemplate {
    payload: [u8; 19],
    mask: u8,
}

impl AdvertTemplate {
    pub fn new(key: &[u8; 16], counter: u32) -> Self {
        let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
        mac.update(b"HSv2");
        mac.update(&counter.to_be_bytes());
        let mac = mac.finalize().into_bytes();

        let mut payload = [
            0x02, 0x01, 0x06, 0x0F, 0xFF, 0xFF, 0xFF, b'H', b'S', 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        payload[10..18].copy_from_slice(&mac[..8]);
        Self { payload, mask: mac[8] }
    }

    /// Returns the 19-byte legacy advertising payload with energy clamped to 0..=100 and sealed.
    pub fn with_energy(&self, energy: u8) -> [u8; 19] {
        let mut adv = self.payload;
        adv[18] = energy.min(100) ^ self.mask;
        adv
    }

    pub fn tag(&self) -> &[u8] {
        &self.payload[10..18]
    }
}

/// Returns the 19 bytes of legacy advertising data for one counter value and energy percent.
pub fn advert(key: &[u8; 16], counter: u32, energy: u8) -> [u8; 19] {
    AdvertTemplate::new(key, counter).with_energy(energy)
}

/// Parses a 32-character hex string into a 16-byte key at compile time.
pub const fn parse_key(hex: &str) -> [u8; 16] {
    let bytes = hex.as_bytes();
    assert!(bytes.len() == 32, "BRACELET_KEY must be 32 hex characters");
    let mut key = [0u8; 16];
    let mut i = 0;
    while i < 16 {
        let hi = hex_nibble(bytes[2 * i]);
        let lo = hex_nibble(bytes[2 * i + 1]);
        key[i] = (hi << 4) | lo;
        i += 1;
    }
    key
}

const fn hex_nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => panic!("BRACELET_KEY must contain only hex characters"),
    }
}

/// Bluetooth Core Spec Vol 6, Part B, §1.3.2.2 forbids all-0 or all-1 random bits in an NRPA.
pub const fn is_valid_nrpa(address: [u8; 6]) -> bool {
    if address[5] & 0xC0 != 0 {
        return false;
    }
    let all_zero = address[0] == 0
        && address[1] == 0
        && address[2] == 0
        && address[3] == 0
        && address[4] == 0
        && address[5] == 0;
    let all_one = address[0] == 0xFF
        && address[1] == 0xFF
        && address[2] == 0xFF
        && address[3] == 0xFF
        && address[4] == 0xFF
        && address[5] == 0x3F;
    !all_zero && !all_one
}

pub fn self_check() {
    let test_key = parse_key("000102030405060708090a0b0c0d0e0f");
    let expected = [
        0x02, 0x01, 0x06, 0x0F, 0xFF, 0xFF, 0xFF, 0x48, 0x53, 0x02, 0x8F, 0x1E, 0x5C, 0xA5, 0xEF,
        0x4F, 0x23, 0x11, 0x66,
    ];
    assert_eq!(advert(&test_key, 0, 87), expected, "advert differs from the spec example");

    let first_boot = [
        0x02, 0x01, 0x06, 0x0F, 0xFF, 0xFF, 0xFF, 0x48, 0x53, 0x02, 0xE5, 0xDE, 0xA7, 0x94, 0x51,
        0xBF, 0x89, 0xCB, 0x68,
    ];
    assert_eq!(advert(&test_key, 64, 87), first_boot, "advert differs from the first-boot example");

    let rotation = [
        0x02, 0x01, 0x06, 0x0F, 0xFF, 0xFF, 0xFF, 0x48, 0x53, 0x02, 0xB2, 0x4D, 0xCA, 0xA3, 0x97,
        0x8F, 0x21, 0xCC, 0x1A,
    ];
    assert_eq!(advert(&test_key, 65, 87), rotation, "advert differs from counter 65 vector");

    let reboot = [
        0x02, 0x01, 0x06, 0x0F, 0xFF, 0xFF, 0xFF, 0x48, 0x53, 0x02, 0x58, 0x96, 0x20, 0x54, 0xE1,
        0xEC, 0x44, 0x47, 0x56,
    ];
    assert_eq!(advert(&test_key, 128, 87), reboot, "advert differs from counter 128 vector");

    assert!(!is_valid_nrpa([0; 6]));
    assert!(!is_valid_nrpa([0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x3F]));
    assert!(!is_valid_nrpa([1, 2, 3, 4, 5, 0x40]));
    assert!(is_valid_nrpa([1, 2, 3, 4, 5, 0x3F]));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_answer_vectors_pass() {
        self_check();
    }

    #[test]
    fn template_clamps_energy_above_100() {
        let key = parse_key("000102030405060708090a0b0c0d0e0f");
        let tpl = AdvertTemplate::new(&key, 64);
        assert_eq!(tpl.with_energy(100), tpl.with_energy(255));
    }

    #[test]
    fn parse_key_accepts_uppercase_hex() {
        assert_eq!(
            parse_key("000102030405060708090A0B0C0D0E0F"),
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
        );
    }

    #[test]
    #[should_panic(expected = "32 hex characters")]
    fn parse_key_rejects_short_key() {
        let _ = parse_key("001122");
    }

    #[test]
    #[should_panic(expected = "only hex characters")]
    fn parse_key_rejects_non_hex() {
        let _ = parse_key("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz");
    }
}
