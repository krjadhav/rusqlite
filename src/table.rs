use crate::{
    page::{LEAF_LIMIT, Leaf, PAGE_SIZE, invalid},
    statement::Row,
};
use std::io;

#[derive(Default)]
pub struct Table {
    leaf: Leaf,
}

impl Table {
    pub fn load(bytes: &[u8]) -> io::Result<Self> {
        if bytes.is_empty() {
            return Ok(Self::default());
        }
        if bytes.len() != PAGE_SIZE || bytes[1] != 1 {
            return Err(invalid("invalid root page"));
        }
        let leaf = Leaf::decode(bytes)?;
        if leaf.next != 0 {
            return Err(invalid("invalid leaf link"));
        }
        Ok(Self { leaf })
    }

    pub fn pages(&self) -> impl Iterator<Item = [u8; PAGE_SIZE]> + '_ {
        std::iter::once_with(|| self.leaf.encode(true, 0))
    }

    pub fn insert(&mut self, row: Row) -> Result<(), &'static str> {
        if self.leaf.rows.len() == LEAF_LIMIT {
            return Err("Error: Table full.");
        }
        self.leaf.rows.push(row);
        Ok(())
    }

    pub fn scan(&self) -> impl Iterator<Item = &Row> {
        self.leaf.rows.iter()
    }
}
