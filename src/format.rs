//! Physical page zero describes the file. Node links are zero-based indexes
//! into the data pages following it. Each page ends with a CRC32C seeded
//! with its physical page number so exchanged pages fail verification.
use crate::page::{PAGE_SIZE, invalid};
use std::io;

pub const MAGIC: &[u8; 8] = b"RUSQLDB\0";
pub const MAJOR: u32 = 3;
const CHECKSUM: usize = PAGE_SIZE - 4;

#[derive(Default, Debug, Clone, Copy)]
pub struct Header {
    pub changes: u32,
    pub user_version: u32,
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("fixed header field"),
    )
}

fn checksum(id: u32, page: &[u8]) -> u32 {
    crc32c::crc32c_append(crc32c::crc32c(&id.to_le_bytes()), &page[..CHECKSUM])
}

pub fn seal(id: u32, page: &mut [u8; PAGE_SIZE]) {
    let crc = checksum(id, page);
    page[CHECKSUM..].copy_from_slice(&crc.to_le_bytes());
}

pub fn verify(id: u32, page: &[u8]) -> io::Result<()> {
    if page.len() != PAGE_SIZE || word(page, CHECKSUM) != checksum(id, page) {
        return Err(invalid(&format!("checksum mismatch on page {id}")));
    }
    Ok(())
}

impl Header {
    pub fn encode(self, pages: u32) -> [u8; PAGE_SIZE] {
        let mut page = [0; PAGE_SIZE];
        page[..8].copy_from_slice(MAGIC);
        // major, minor, page size, total pages, physical root, free-list
        // head, UTF-8 encoding, schema version, user version, change counter.
        let fields = [
            MAJOR,
            0,
            PAGE_SIZE as u32,
            pages,
            1,
            0,
            1,
            1,
            self.user_version,
            self.changes,
        ];
        for (slot, value) in page[8..].chunks_exact_mut(4).zip(fields) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
        seal(0, &mut page);
        page
    }

    pub fn decode(page: &[u8], pages: u32) -> io::Result<Self> {
        verify(0, page)?;
        if &page[..8] != MAGIC || word(page, 8) != MAJOR || word(page, 12) != 0 {
            return Err(invalid("unsupported database format"));
        }
        if word(page, 16) != PAGE_SIZE as u32
            || word(page, 20) != pages
            || pages < 2
            || word(page, 24) != 1
            || word(page, 28) != 0
            || word(page, 32) != 1
            || word(page, 36) != 1
        {
            return Err(invalid("invalid database header"));
        }
        Ok(Self {
            changes: word(page, 44),
            user_version: word(page, 40),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn rejects_any_single_bit_change(offset in 0..PAGE_SIZE, bit in 0..8u8, changes in any::<u32>()) {
            let mut page = Header {changes, user_version: 7}.encode(2);
            prop_assert_eq!(Header::decode(&page,2).unwrap().changes, changes);
            page[offset] ^= 1 << bit;
            prop_assert!(Header::decode(&page,2).is_err());
        }
    }
}
