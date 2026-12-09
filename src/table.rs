use crate::{page::*, pager::Pager, statement::Row};
use std::io::{self, Write};

pub struct Table {
    nodes: Vec<Node>,
    // Write-side page budget, consulted before every split cascade. Readers
    // ignore it: a tree built under a larger budget still scans back fully.
    cap: usize,
}

enum Sibling {
    Left(usize),
    Right(usize),
}

impl Default for Table {
    fn default() -> Self {
        Self {
            nodes: vec![Node::default()],
            cap: PAGE_LIMIT,
        }
    }
}

impl Table {
    // The write path keeps the whole tree hot: the current balancer needs
    // every node resident to reserve split cascades.
    pub fn load_from(pager: &Pager) -> io::Result<Self> {
        let count = pager.data_pages() as usize;
        if count == 0 {
            return Ok(Self::default());
        }
        let mut nodes = Vec::with_capacity(count);
        for id in 0..count {
            let page = pager.page(id as u32)?;
            if page[1] != u8::from(id == 0) {
                return Err(invalid("invalid root flag"));
            }
            nodes.push(Node::decode(&page)?);
        }
        // The original single-page format stored rows in insertion order.
        if pager.legacy
            && let [Node::Leaf(leaf)] = &mut nodes[..]
        {
            leaf.rows.sort_by_key(|r| r.id);
        }
        let table = Self {
            nodes,
            cap: PAGE_LIMIT,
        };
        let mut check = TreeCheck::new(table.nodes.len());
        check.visit(&table, pager, 0, 0, 0)?;
        if check.seen.contains(&false) || check.next_leaf != 0 {
            return Err(invalid("unreachable page or invalid final leaf link"));
        }
        Ok(table)
    }

    pub fn set_page_cap(&mut self, cap: usize) {
        self.cap = cap;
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
            if self.nodes.len() + 1 + full_parents + new_root > self.cap {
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

// Read-only view over a pager: pages are CRC-verified on first touch and
// leaves are decoded as the scan reaches them, never up front. Corruption in
// an untraversed page surfaces when the scan reaches it; run
// `structural_check` first when a corrupt file must fail before any output.
pub struct TableReader<'a> {
    pager: &'a Pager,
    root: u32,
}

impl<'a> TableReader<'a> {
    pub fn new(pager: &'a Pager) -> Self {
        Self { pager, root: 0 }
    }

    pub fn page_count(&self) -> u32 {
        self.pager.data_pages()
    }

    // Full validation for callers that need a corrupt file rejected before
    // any output (the CLI does this so a damaged file fails before the
    // prompt). Walks every page through the pager cache.
    pub fn structural_check(&self) -> io::Result<()> {
        Table::load_from(self.pager).map(|_| ())
    }

    fn leftmost_leaf(&self) -> io::Result<u32> {
        let mut id = self.root;
        loop {
            let node = {
                let page = self.pager.page(id)?;
                Node::decode(&page)?
            };
            match node {
                Node::Leaf(_) => return Ok(id),
                Node::Branch(b) => id = b.children[0] as u32,
            }
        }
    }

    pub fn scan(&self) -> Scan<'a> {
        let leaf = if self.pager.data_pages() == 0 {
            None
        } else {
            Some(
                self.leftmost_leaf()
                    .unwrap_or_else(|error| panic!("{error}")),
            )
        };
        Scan {
            pager: self.pager,
            legacy: self.pager.legacy,
            leaf,
            rows: Vec::new().into_iter(),
        }
    }

    pub fn print_tree(&self, out: &mut impl Write) -> io::Result<()> {
        if self.pager.data_pages() == 0 {
            return writeln!(out, "- leaf (size 0)");
        }
        self.print_node(self.root, 0, out)
    }

    fn print_node(&self, id: u32, depth: usize, out: &mut impl Write) -> io::Result<()> {
        // Decode before recursing so the page borrow is released: a cache
        // miss below needs a mutable borrow of the pager cache.
        let node = {
            let page = self.pager.page(id)?;
            Node::decode(&page)?
        };
        let pad = "  ".repeat(depth);
        match node {
            Node::Leaf(l) => {
                writeln!(out, "{pad}- leaf (size {})", l.rows.len())?;
                for r in &l.rows {
                    writeln!(out, "{pad}  - {}", r.id)?;
                }
            }
            Node::Branch(b) => {
                writeln!(out, "{pad}- internal (size {})", b.keys.len())?;
                for (slot, &child) in b.children.iter().enumerate() {
                    self.print_node(child as u32, depth + 1, out)?;
                    if let Some(key) = b.keys.get(slot) {
                        writeln!(out, "{pad}  - key {key}")?;
                    }
                }
            }
        }
        Ok(())
    }
}

pub struct Scan<'a> {
    pager: &'a Pager,
    legacy: bool,
    leaf: Option<u32>,
    rows: std::vec::IntoIter<Row>,
}

impl Iterator for Scan<'_> {
    type Item = Row;
    fn next(&mut self) -> Option<Row> {
        loop {
            if let Some(row) = self.rows.next() {
                return Some(row);
            }
            let id = self.leaf?;
            let (rows, next) = {
                let page = self
                    .pager
                    .page(id)
                    .unwrap_or_else(|error| panic!("{error}"));
                let mut leaf = Leaf::decode(&page).unwrap_or_else(|error| panic!("{error}"));
                // Legacy single-page files stored rows in insertion order.
                if self.legacy {
                    leaf.rows.sort_by_key(|r| r.id);
                }
                (leaf.rows, leaf.next)
            };
            self.rows = rows.into_iter();
            self.leaf = (next != 0).then_some(next);
        }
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
        pager: &Pager,
        id: usize,
        parent: usize,
        depth: usize,
    ) -> io::Result<()> {
        if id >= self.seen.len() || self.seen[id] {
            return Err(invalid("invalid child reference"));
        }
        self.seen[id] = true;
        if Node::parent(&pager.page(id as u32)?) != parent {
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
                    self.visit(table, pager, child, id, depth + 1)?;
                    if slot < b.keys.len() && Some(b.keys[slot]) != self.previous_key {
                        return Err(invalid("incorrect separator key"));
                    }
                }
            }
        }
        Ok(())
    }
}
