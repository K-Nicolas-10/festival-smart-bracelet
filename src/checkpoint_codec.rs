//! Pure encoding, CRC-32 verification, and slot selection for counter checkpoints.

use sha2::{Digest, Sha256};

/// Legacy v1 magic (bitwise inverse XOR check). Still accepted on read for seamless upgrades.
const MAGIC_V1: u32 = u32::from_be_bytes(*b"HSck");
/// Current v2 magic (IEEE CRC-32 over words 0..3).
const MAGIC_V2: u32 = u32::from_be_bytes(*b"HSc2");

/// Tells checkpoints of different keys apart without storing the key.
pub fn key_id(key: &[u8; 16]) -> u32 {
    let digest = Sha256::new().chain_update(b"HSck").chain_update(key).finalize();
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
}

/// Computes IEEE 802.3 CRC-32 over three big-endian words.
pub const fn crc32_words(words: [u32; 3]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    let mut w = 0;
    while w < 3 {
        let bytes = words[w].to_be_bytes();
        let mut i = 0;
        while i < 4 {
            crc ^= bytes[i] as u32;
            let mut bit = 0;
            while bit < 8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                bit += 1;
            }
            i += 1;
        }
        w += 1;
    }
    !crc
}

/// Encodes a v2 checkpoint record protected by CRC-32.
pub const fn encode(key_id: u32, value: u32) -> [u32; 4] {
    let header = [MAGIC_V2, key_id, value];
    [MAGIC_V2, key_id, value, crc32_words(header)]
}

const fn encode_v1(key_id: u32, value: u32) -> [u32; 4] {
    [MAGIC_V1, key_id, value, !(key_id ^ value)]
}

/// Returns the checkpoint if the record is intact and belongs to this key.
/// Accepts both v2 (CRC-32) and legacy v1 records so firmware upgrades preserve counters.
pub const fn decode(words: [u32; 4], key_id: u32) -> Option<u32> {
    if words[0] == MAGIC_V2 && words[1] == key_id {
        let expected = encode(key_id, words[2]);
        if words[3] == expected[3] {
            return Some(words[2]);
        }
        return None;
    }
    if words[0] == MAGIC_V1 && words[1] == key_id {
        let expected = encode_v1(key_id, words[2]);
        if words[3] == expected[3] {
            return Some(words[2]);
        }
    }
    None
}

/// Returns the highest saved checkpoint and the slot to overwrite next.
pub const fn newest(records: [Option<u32>; 2]) -> (Option<u32>, usize) {
    match records {
        [Some(a), Some(b)] if b > a => (Some(b), 0),
        [Some(a), _] => (Some(a), 1),
        [None, b] => (b, 0),
    }
}

pub fn self_check() {
    let id = key_id(&[0; 16]);
    assert_eq!(decode(encode(id, 64), id), Some(64));
    assert_eq!(decode(encode_v1(id, 64), id), Some(64), "legacy v1 compatibility");
    assert_eq!(decode(encode(id, 64), id ^ 1), None, "another key's checkpoint");
    let mut torn = encode(id, 128);
    torn[3] = u32::MAX;
    assert_eq!(decode(torn, id), None, "torn write");
    // Even when value == key_id, erased word 3 (0xFFFF_FFFF) must fail v2 CRC-32.
    let mut equal_torn = encode(id, id);
    equal_torn[3] = u32::MAX;
    assert_eq!(decode(equal_torn, id), None, "torn write when key_id == value");
    assert_eq!(decode([u32::MAX; 4], id), None, "erased flash");
    assert_eq!(newest([None, None]), (None, 0));
    assert_eq!(newest([Some(64), None]), (Some(64), 1));
    assert_eq!(newest([None, Some(64)]), (Some(64), 0));
    assert_eq!(newest([Some(64), Some(128)]), (Some(128), 0));
    assert_eq!(newest([Some(128), Some(64)]), (Some(128), 1));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_check_passes() {
        self_check();
    }

    #[test]
    fn single_bit_flip_detected_in_v2() {
        let id = key_id(&[7; 16]);
        let mut rec = encode(id, 512);
        // Flipping the same bit in both key_id and value would fool XOR, but not CRC-32.
        rec[1] ^= 1;
        rec[2] ^= 1;
        assert_eq!(decode(rec, id ^ 1), None);
    }
}
