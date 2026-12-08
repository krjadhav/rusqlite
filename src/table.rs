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
        let mut leaf = Leaf::decode(bytes)?;
        leaf.rows.sort_by_key(|r| r.id);
        if leaf.rows.windows(2).any(|w| w[0].id == w[1].id) {
            return Err(invalid("duplicate key in database"));
        }
        if leaf.next != 0 {
            return Err(invalid("invalid leaf link"));
        }
        Ok(Self { leaf })
    }

    pub fn pages(&self) -> impl Iterator<Item = [u8; PAGE_SIZE]> + '_ {
        std::iter::once_with(|| self.leaf.encode(true, 0))
    }

    pub fn insert(&mut self, row: Row) -> Result<(), &'static str> {
        let pos = match self.leaf.rows.binary_search_by_key(&row.id, |r| r.id) {
            Ok(_) => return Err("Error: Duplicate key."),
            Err(pos) => pos,
        };
        if self.leaf.rows.len() == LEAF_LIMIT {
            return Err("Error: Table full.");
        }
        self.leaf.rows.insert(pos, row);
        Ok(())
    }

    pub fn print_tree(&self, out: &mut impl io::Write) -> io::Result<()> {
        writeln!(out, "- leaf (size {})", self.leaf.rows.len())?;
        for row in &self.leaf.rows {
            writeln!(out, "  - {}", row.id)?;
        }
        Ok(())
    }

    pub fn scan(&self) -> impl Iterator<Item = &Row> {
        self.leaf.rows.iter()
    }
}
