//! Durable counter checkpoint, per FIRMWARE.md "Counter and power loss".
//!
//! Two flash sectors take turns, so a write torn by power loss leaves the other sector's
//! older, valid checkpoint in place.

use esp_hal::{
    Blocking,
    flash::{Config, Flash},
    peripherals::FLASH,
};
use sha2::{Digest, Sha256};

/// Two sectors of espflash's default `nvs` partition (0x9000, 0x6000 bytes). Nothing else here uses it.
const SLOTS: [u32; 2] = [0x9000, 0xA000];
const MAGIC: u32 = u32::from_be_bytes(*b"HSck");

#[derive(Debug)]
#[allow(dead_code)] // fields are read through Debug
pub enum Error {
    UnknownChip,
    Flash(esp_hal::flash::Error),
    Readback,
}

impl From<esp_hal::flash::Error> for Error {
    fn from(e: esp_hal::flash::Error) -> Self {
        Error::Flash(e)
    }
}

pub struct Checkpoint<'d> {
    flash: Flash<'d, Blocking>,
    key_id: u32,
    /// The slot that does not hold the newest checkpoint, so the next commit overwrites the older one.
    next: usize,
}

impl<'d> Checkpoint<'d> {
    /// Load returns the storage and the saved checkpoint for this key.
    ///
    /// shortcut: a missing checkpoint means a new key and starts at 0, because this bench has no
    /// separate provisioning step. Erasing the whole flash therefore resets the counter: rekey after that.
    pub fn load(flash: FLASH<'d>, key: &[u8; 16]) -> Result<(Self, u32), Error> {
        let mut flash = Flash::new(flash, Config::default()).map_err(|_| Error::UnknownChip)?;
        let key_id = key_id(key);
        let mut records = [None; 2];
        for (record, &slot) in records.iter_mut().zip(&SLOTS) {
            let mut words = [0u32; 4];
            flash.read(slot, &mut words)?;
            *record = decode(words, key_id);
        }
        let (saved, next) = newest(records);
        Ok((Self { flash, key_id, next }, saved.unwrap_or(0)))
    }

    /// Commit saves the checkpoint and reads it back.
    pub fn commit(&mut self, value: u32) -> Result<(), Error> {
        let slot = SLOTS[self.next];
        let words = encode(self.key_id, value);
        // SAFETY: the slots lie in the nvs data partition, outside the running program.
        unsafe {
            self.flash.erase(slot, slot + Flash::SECTOR_SIZE)?;
            self.flash.write(slot, &words)?;
        }
        let mut check = [0u32; 4];
        self.flash.read(slot, &mut check)?;
        if check != words {
            return Err(Error::Readback);
        }
        self.next = 1 - self.next;
        Ok(())
    }
}

/// Key id tells checkpoints of different keys apart without storing the key.
fn key_id(key: &[u8; 16]) -> u32 {
    let digest = Sha256::new().chain_update(b"HSck").chain_update(key).finalize();
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
}

fn encode(key_id: u32, value: u32) -> [u32; 4] {
    [MAGIC, key_id, value, !(key_id ^ value)]
}

/// Decode returns the checkpoint if the record is complete and belongs to this key.
fn decode(words: [u32; 4], key_id: u32) -> Option<u32> {
    (words == encode(key_id, words[2])).then_some(words[2])
}

/// Newest returns the highest saved checkpoint and the slot to overwrite next.
fn newest(records: [Option<u32>; 2]) -> (Option<u32>, usize) {
    match records {
        [Some(a), Some(b)] if b > a => (Some(b), 0),
        [Some(a), _] => (Some(a), 1),
        [None, b] => (b, 0),
    }
}

pub fn self_check() {
    let id = key_id(&[0; 16]);
    assert_eq!(decode(encode(id, 64), id), Some(64));
    assert_eq!(decode(encode(id, 64), id ^ 1), None, "another key's checkpoint");
    let mut torn = encode(id, 128);
    torn[3] = u32::MAX;
    assert_eq!(decode(torn, id), None, "torn write");
    assert_eq!(decode([u32::MAX; 4], id), None, "erased flash");
    assert_eq!(newest([None, None]), (None, 0));
    assert_eq!(newest([Some(64), None]), (Some(64), 1));
    assert_eq!(newest([None, Some(64)]), (Some(64), 0));
    assert_eq!(newest([Some(64), Some(128)]), (Some(128), 0));
    assert_eq!(newest([Some(128), Some(64)]), (Some(128), 1));
}
