//! Durable counter checkpoint, per FIRMWARE.md "Counter and power loss".
//!
//! Two flash sectors take turns, so a write torn by power loss leaves the other sector's
//! older, valid checkpoint in place.

use esp_hal::{
    Blocking,
    flash::{Config, Flash},
    peripherals::FLASH,
};
use hackstage_bracelet::checkpoint_codec::{decode, encode, key_id, newest};

/// Two sectors of espflash's default `nvs` partition (0x9000, 0x6000 bytes). Nothing else here uses it.
const SLOTS: [u32; 2] = [0x9000, 0xA000];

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
