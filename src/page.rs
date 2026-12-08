use crate::statement::Row;
use std::io::{self, ErrorKind};

pub const PAGE_SIZE: usize = 4096;
pub const PAGE_LIMIT: usize = 100;
pub const ROW_SIZE: usize = 4 + 33 + 256;
pub const COMMON_HEADER: usize = 6;
pub const LEAF_HEADER: usize = COMMON_HEADER + 8;
pub const CELL_SIZE: usize = 4 + ROW_SIZE;
pub const LEAF_LIMIT: usize = (PAGE_SIZE - LEAF_HEADER) / CELL_SIZE;

pub fn invalid(message: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

// Offsets passed here are bounded by the checked node cell count.
fn word(bytes: &[u8], start: usize) -> u32 {
    u32::from_le_bytes(bytes[start..start + 4].try_into().expect("four-byte field"))
}

fn put(bytes: &mut [u8], start: usize, value: u32) {
    bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
}

fn field(bytes: &[u8]) -> io::Result<String> {
    let end = bytes
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| invalid("unterminated field"))?;
    String::from_utf8(bytes[..end].to_vec()).map_err(|_| invalid("invalid text field"))
}

#[derive(Debug, Default)]
pub struct Leaf {
    pub rows: Vec<Row>,
    pub next: u32,
}

impl Leaf {
    pub fn encode(&self, root: bool, parent: u32) -> [u8; PAGE_SIZE] {
        let mut page = [0; PAGE_SIZE];
        page[0] = 1;
        page[1] = root.into();
        put(&mut page, 2, parent);
        put(&mut page, 6, self.rows.len() as u32);
        put(&mut page, 10, self.next);
        for (index, row) in self.rows.iter().enumerate() {
            let start = LEAF_HEADER + index * CELL_SIZE;
            put(&mut page, start, row.id);
            put(&mut page, start + 4, row.id);
            let name = start + 8;
            page[name..name + row.username.len()].copy_from_slice(row.username.as_bytes());
            let email = name + 33;
            page[email..email + row.email.len()].copy_from_slice(row.email.as_bytes());
        }
        page
    }

    pub fn decode(page: &[u8]) -> io::Result<Self> {
        let count = word(page, 6) as usize;
        if page[0] != 1 || count > LEAF_LIMIT {
            return Err(invalid("invalid leaf header"));
        }
        let mut rows = Vec::with_capacity(count);
        for index in 0..count {
            let start = LEAF_HEADER + index * CELL_SIZE;
            let id = word(page, start);
            if word(page, start + 4) != id {
                return Err(invalid("row key mismatch"));
            }
            rows.push(Row {
                id,
                username: field(&page[start + 8..start + 41])?,
                email: field(&page[start + 41..start + CELL_SIZE])?,
            });
        }
        Ok(Self {
            rows,
            next: word(page, 10),
        })
    }
}

// Each separator is the greatest key in the child at the same index.
// The rightmost child has no separator.
pub const CHILD_LIMIT: usize = 4;

#[derive(Debug)]
pub struct Branch {
    pub children: Vec<usize>,
    pub keys: Vec<u32>,
}

#[derive(Debug)]
pub enum Node {
    Leaf(Leaf),
    Branch(Branch),
}

impl Default for Node {
    fn default() -> Self {
        Self::Leaf(Leaf::default())
    }
}

impl Node {
    pub fn encode(&self, root: bool, parent: usize) -> [u8; PAGE_SIZE] {
        match self {
            Self::Leaf(leaf) => leaf.encode(root, parent as u32),
            Self::Branch(branch) => {
                let mut page = [0; PAGE_SIZE];
                page[1] = root.into();
                put(&mut page, 2, parent as u32);
                put(&mut page, 6, branch.keys.len() as u32);
                put(&mut page, 10, branch.children[branch.keys.len()] as u32);
                for (i, &key) in branch.keys.iter().enumerate() {
                    put(&mut page, 14 + 8 * i, branch.children[i] as u32);
                    put(&mut page, 18 + 8 * i, key);
                }
                page
            }
        }
    }

    pub fn decode(page: &[u8]) -> io::Result<Self> {
        match page[0] {
            1 => Leaf::decode(page).map(Self::Leaf),
            0 => {
                let n = word(page, 6) as usize;
                if n >= CHILD_LIMIT || (page[1] == 1 && n == 0) {
                    return Err(invalid("invalid branch size"));
                }
                let mut children = Vec::new();
                let mut keys = Vec::new();
                for i in 0..n {
                    children.push(word(page, 14 + 8 * i) as usize);
                    keys.push(word(page, 18 + 8 * i));
                }
                children.push(word(page, 10) as usize);
                Ok(Self::Branch(Branch { children, keys }))
            }
            _ => Err(invalid("unknown node type")),
        }
    }

    pub fn parent(page: &[u8]) -> usize {
        word(page, 2) as usize
    }
}
