use crate::{page::*, statement::Row};
use std::io::{self, Write};

pub struct Table {
    nodes: Vec<Node>,
}

enum Sibling {
    Left(usize),
    Right(usize),
}

impl Default for Table {
    fn default() -> Self {
        Self {
            nodes: vec![Node::default()],
        }
    }
}

impl Table {
    pub fn load(bytes: &[u8], legacy: bool) -> io::Result<Self> {
        if bytes.is_empty() {
            return Ok(Self::default());
        }
        let pages = bytes.chunks_exact(PAGE_SIZE);
        if !pages.remainder().is_empty() || pages.len() > PAGE_LIMIT {
            return Err(invalid("invalid page count"));
        }
        let mut nodes = Vec::new();
        for (id, page) in pages.enumerate() {
            if page[1] != u8::from(id == 0) {
                return Err(invalid("invalid root flag"));
            }
            nodes.push(Node::decode(page)?);
        }
        // The original single-page format stored rows in insertion order.
        if legacy && let [Node::Leaf(leaf)] = &mut nodes[..] {
            leaf.rows.sort_by_key(|r| r.id);
        }
        let table = Self { nodes };
        let mut check = TreeCheck::new(table.nodes.len());
        check.visit(&table, bytes, 0, 0, 0)?;
        if check.seen.contains(&false) || check.next_leaf != 0 {
            return Err(invalid("unreachable page or invalid final leaf link"));
        }
        Ok(table)
    }

    pub fn page_count(&self) -> usize {
        self.nodes.len() + 1
    }

    pub fn pages(&self) -> impl ExactSizeIterator<Item = [u8; PAGE_SIZE]> + '_ {
        let mut parents = vec![0; self.nodes.len()];
        for (id, node) in self.nodes.iter().enumerate() {
            if let Node::Branch(b) = node {
                for &child in &b.children {
                    parents[child] = id;
                }
            }
        }
        self.nodes
            .iter()
            .enumerate()
            .map(move |(i, n)| n.encode(i == 0, parents[i]))
    }

    fn maximum(&self, mut id: usize) -> u32 {
        loop {
            match &self.nodes[id] {
                Node::Leaf(l) => return l.rows.last().expect("nonempty child").id,
                Node::Branch(b) => id = *b.children.last().expect("branch has children"),
            }
        }
    }

    fn branch(&self, children: Vec<usize>) -> Node {
        let keys = children[..children.len() - 1]
            .iter()
            .map(|&id| self.maximum(id))
            .collect();
        Node::Branch(Branch { children, keys })
    }

    pub fn insert(&mut self, row: Row) -> Result<(), &'static str> {
        let mut path = Vec::new();
        let mut rightmost = true;
        let mut id = 0;
        while let Node::Branch(b) = &self.nodes[id] {
            let slot = b.keys.partition_point(|&key| key < row.id);
            rightmost &= slot == b.keys.len();
            path.push((id, slot, rightmost));
            id = b.children[slot];
        }
        let Node::Leaf(leaf) = &mut self.nodes[id] else {
            unreachable!()
        };
        let slot = match leaf.rows.binary_search_by_key(&row.id, |r| r.id) {
            Ok(_) => return Err("Error: Duplicate key."),
            Err(slot) => slot,
        };
        if leaf.rows.len() == LEAF_LIMIT {
            // Reserve an entire split cascade before modifying any node.
            let full_parents = path.iter().rev().take_while(|&&(parent, _, _)| {
                matches!(&self.nodes[parent], Node::Branch(b) if b.children.len() == CHILD_LIMIT)
            }).count();
            let new_root = usize::from(full_parents == path.len());
            if self.nodes.len() + 1 + full_parents + new_root > PAGE_LIMIT {
                return Err("Error: Table full.");
            }
        }
        let sibling_id = self.nodes.len();
        let Node::Leaf(leaf) = &mut self.nodes[id] else {
            unreachable!()
        };
        let mut sibling = None;
        if leaf.rows.len() == LEAF_LIMIT && slot == 0 && path.iter().all(|&(_, slot, _)| slot == 0)
        {
            // No predecessor link needs updating at the left edge. A root
            // leaf moves past its new sibling when the root becomes a branch.
            let next = if id == 0 { sibling_id + 1 } else { id };
            self.nodes.push(Node::Leaf(Leaf {
                rows: vec![row],
                next: next as u32,
            }));
            sibling = Some(Sibling::Left(sibling_id));
        } else {
            leaf.rows.insert(slot, row);
            if leaf.rows.len() > LEAF_LIMIT {
                let split_at = if rightmost && slot == LEAF_LIMIT {
                    LEAF_LIMIT
                } else {
                    leaf.rows.len() / 2
                };
                let right = Leaf {
                    rows: leaf.rows.split_off(split_at),
                    next: leaf.next,
                };
                leaf.next = sibling_id as u32;
                self.nodes.push(Node::Leaf(right));
                sibling = Some(Sibling::Right(sibling_id));
            }
        }
        for (parent, slot, rightmost) in path.into_iter().rev() {
            let Node::Branch(b) = &mut self.nodes[parent] else {
                unreachable!()
            };
            let mut children = std::mem::take(&mut b.children);
            match sibling.take() {
                Some(Sibling::Left(left)) if children.len() == CHILD_LIMIT => {
                    // Left siblings only propagate along the global left edge.
                    sibling = Some(Sibling::Left(self.nodes.len()));
                    self.nodes.push(self.branch(vec![left]));
                }
                Some(Sibling::Left(left)) => children.insert(0, left),
                Some(Sibling::Right(right)) => {
                    children.insert(slot + 1, right);
                    if children.len() > CHILD_LIMIT {
                        let middle = CHILD_LIMIT / 2;
                        let split_at = if rightmost {
                            CHILD_LIMIT
                        } else {
                            middle + usize::from(slot < middle)
                        };
                        let right = children.split_off(split_at);
                        sibling = Some(Sibling::Right(self.nodes.len()));
                        self.nodes.push(self.branch(right));
                    }
                }
                None => {}
            }
            self.nodes[parent] = self.branch(children);
        }
        if let Some(sibling) = sibling {
            let relocated = self.nodes.len();
            let old_root = std::mem::take(&mut self.nodes[0]);
            self.nodes.push(old_root);
            let children = match sibling {
                Sibling::Left(left) => vec![left, relocated],
                Sibling::Right(right) => vec![relocated, right],
            };
            self.nodes[0] = self.branch(children);
        }
        Ok(())
    }

    pub fn scan(&self) -> Cursor<'_> {
        let mut id = 0;
        while let Node::Branch(b) = &self.nodes[id] {
            id = b.children[0];
        }
        Cursor {
            table: self,
            page: Some(id),
            slot: 0,
        }
    }

    pub fn print_tree(&self, out: &mut impl Write) -> io::Result<()> {
        self.print_node(0, 0, out)
    }

    fn print_node(&self, id: usize, depth: usize, out: &mut impl Write) -> io::Result<()> {
        let pad = "  ".repeat(depth);
        match &self.nodes[id] {
            Node::Leaf(l) => {
                writeln!(out, "{pad}- leaf (size {})", l.rows.len())?;
                for r in &l.rows {
                    writeln!(out, "{pad}  - {}", r.id)?;
                }
            }
            Node::Branch(b) => {
                writeln!(out, "{pad}- internal (size {})", b.keys.len())?;
                for (slot, &child) in b.children.iter().enumerate() {
                    self.print_node(child, depth + 1, out)?;
                    if let Some(key) = b.keys.get(slot) {
                        writeln!(out, "{pad}  - key {key}")?;
                    }
                }
            }
        }
        Ok(())
    }
}

pub struct Cursor<'a> {
    table: &'a Table,
    page: Option<usize>,
    slot: usize,
}

impl<'a> Iterator for Cursor<'a> {
    type Item = &'a Row;
    fn next(&mut self) -> Option<Self::Item> {
        let Node::Leaf(leaf) = &self.table.nodes[self.page?] else {
            unreachable!()
        };
        let row = leaf.rows.get(self.slot)?;
        self.slot += 1;
        if self.slot == leaf.rows.len() {
            self.page = (leaf.next != 0).then_some(leaf.next as usize);
            self.slot = 0;
        }
        Some(row)
    }
}

// Validate references before any lookup or cursor follows an on-disk page ID.
struct TreeCheck {
    seen: Vec<bool>,
    depth: Option<usize>,
    previous_key: Option<u32>,
    next_leaf: usize,
}

impl TreeCheck {
    fn new(count: usize) -> Self {
        Self {
            seen: vec![false; count],
            depth: None,
            previous_key: None,
            next_leaf: 0,
        }
    }

    fn visit(
        &mut self,
        table: &Table,
        bytes: &[u8],
        id: usize,
        parent: usize,
        depth: usize,
    ) -> io::Result<()> {
        if id >= self.seen.len() || self.seen[id] {
            return Err(invalid("invalid child reference"));
        }
        self.seen[id] = true;
        if Node::parent(&bytes[id * PAGE_SIZE..]) != parent {
            return Err(invalid("incorrect parent reference"));
        }
        match &table.nodes[id] {
            Node::Leaf(l) => {
                if self.depth.is_some() && (self.depth != Some(depth) || self.next_leaf != id) {
                    return Err(invalid("inconsistent leaf depth or link"));
                }
                if id != 0 && l.rows.is_empty() {
                    return Err(invalid("empty child leaf"));
                }
                self.depth = Some(depth);
                self.next_leaf = l.next as usize;
                for row in &l.rows {
                    if self.previous_key.is_some_and(|prev| prev >= row.id) {
                        return Err(invalid("keys out of order or duplicated"));
                    }
                    self.previous_key = Some(row.id);
                }
            }
            Node::Branch(b) => {
                for (slot, &child) in b.children.iter().enumerate() {
                    self.visit(table, bytes, child, id, depth + 1)?;
                    if slot < b.keys.len() && Some(b.keys[slot]) != self.previous_key {
                        return Err(invalid("incorrect separator key"));
                    }
                }
            }
        }
        Ok(())
    }
}
