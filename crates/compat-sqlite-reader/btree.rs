//! Walks table and index b-trees.

use std::collections::HashSet;

use crate::pager::Pager;
use crate::record::{self, read_varint, Value};
use crate::Error;

/// SQLite has the same limit.
const MAX_DEPTH: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tree {
    Table,
    Index,
}

/// A position in a b-tree. It holds only the pages on the path to the position.
pub(crate) struct Cursor<'a> {
    pager: &'a Pager,
    tree: Tree,
    /// The root page before the first step.
    root: Option<u32>,
    path: Vec<Node>,
    /// A page that occurs twice makes a cycle, or a walk that takes exponential time.
    visited: HashSet<u32>,
}

struct Node {
    number: u32,
    data: Vec<u8>,
    leaf: bool,
    cells: usize,
    /// The offset of the cell pointer array.
    pointers: usize,
    /// The offset of the right-most child pointer of an interior page.
    right_child: usize,
    /// A leaf counts cells. An interior page counts children at even steps and
    /// cells at odd steps.
    step: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(pager: &'a Pager, tree: Tree, root: u32) -> Self {
        // An empty file has no pages, but it has an empty schema.
        let empty_schema = root == 1 && pager.header().page_count == 0;
        Self {
            pager,
            tree,
            root: (!empty_schema).then_some(root),
            path: Vec::new(),
            visited: HashSet::new(),
        }
    }

    pub(crate) fn stop(&mut self) {
        self.root = None;
        self.path.clear();
    }

    /// Returns the next record. The rowid is 0 in an index b-tree.
    // shortcut: one row is held in memory in full, add a streaming value reader when
    // rows are too large for the migration tool.
    pub(crate) fn next_record(&mut self) -> Result<Option<(i64, Vec<Value>)>, Error> {
        let record = self.advance();
        if record.is_err() {
            self.stop();
        }
        record
    }

    fn advance(&mut self) -> Result<Option<(i64, Vec<Value>)>, Error> {
        if let Some(root) = self.root.take() {
            self.descend(root)?;
        }
        loop {
            let Some(node) = self.path.last_mut() else {
                return Ok(None);
            };
            let step = node.step;
            node.step += 1;
            let cell = if node.leaf {
                (step < node.cells).then_some(step)
            } else if step > 2 * node.cells {
                None
            } else if step % 2 == 0 {
                let child = node.child(step / 2)?;
                self.descend(child)?;
                continue;
            } else if self.tree == Tree::Index {
                Some(step / 2)
            } else {
                // The cells of an interior table page hold no rows.
                continue;
            };
            match cell {
                Some(cell) => return self.read_record(cell).map(Some),
                None => {
                    self.path.pop();
                }
            }
        }
    }

    fn descend(&mut self, number: u32) -> Result<(), Error> {
        if self.path.len() >= MAX_DEPTH {
            return Err(Error::corrupt(number, "the b-tree is too deep"));
        }
        if !self.visited.insert(number) {
            return Err(Error::corrupt(number, "the b-tree has a cycle"));
        }
        let data = self.pager.read_page(number)?;
        // Page 1 starts with the database header.
        let start = if number == 1 { 100 } else { 0 };
        let leaf = match (self.tree, data[start]) {
            (Tree::Table, 0x0d) | (Tree::Index, 0x0a) => true,
            (Tree::Table, 0x05) | (Tree::Index, 0x02) => false,
            _ => return Err(Error::corrupt(number, "unexpected b-tree page type")),
        };
        let cells = usize::from(u16::from_be_bytes([data[start + 3], data[start + 4]]));
        let pointers = start + if leaf { 8 } else { 12 };
        if pointers + 2 * cells > data.len() {
            return Err(Error::corrupt(number, "too many cells"));
        }
        self.path.push(Node {
            number,
            data,
            leaf,
            cells,
            pointers,
            right_child: start + 8,
            step: 0,
        });
        Ok(())
    }

    /// Reads a cell of the last page of the path.
    fn read_record(&self, cell: usize) -> Result<(i64, Vec<Value>), Error> {
        let Some(node) = self.path.last() else {
            return Err(Error::corrupt(0, "no current page"));
        };
        let invalid = || Error::corrupt(node.number, "invalid cell");
        let mut bytes = node.cell(cell)?;
        if !node.leaf && self.tree == Tree::Index {
            bytes = bytes.get(4..).ok_or_else(invalid)?;
        }
        let (length, size) = read_varint(bytes).ok_or_else(invalid)?;
        bytes = &bytes[size..];
        let mut rowid = 0;
        if self.tree == Tree::Table {
            let (value, size) = read_varint(bytes).ok_or_else(invalid)?;
            rowid = value as i64;
            bytes = &bytes[size..];
        }
        let payload = self.read_payload(node.number, length, bytes)?;
        let values = record::decode(&payload, self.pager.header().encoding)
            .ok_or_else(|| Error::corrupt(node.number, "invalid record"))?;
        Ok((rowid, values))
    }

    /// Joins the part of a payload that is in the cell with its overflow pages.
    fn read_payload(&self, number: u32, length: u64, cell: &[u8]) -> Result<Vec<u8>, Error> {
        let usable = self.pager.usable_size();
        // This check limits the allocation and the length of the overflow chain.
        if length > self.pager.max_payload() {
            return Err(Error::corrupt(number, "the payload is too long"));
        }
        let length = length as usize;
        let max_local = match self.tree {
            Tree::Table => usable - 35,
            Tree::Index => (usable - 12) * 64 / 255 - 23,
        };
        let local = if length <= max_local {
            length
        } else {
            let min_local = (usable - 12) * 32 / 255 - 23;
            let fit = min_local + (length - min_local) % (usable - 4);
            if fit <= max_local {
                fit
            } else {
                min_local
            }
        };
        let truncated = || Error::corrupt(number, "the cell is truncated");
        let mut payload = cell.get(..local).ok_or_else(truncated)?.to_vec();
        if local == length {
            return Ok(payload);
        }
        let pointer = cell.get(local..local + 4).ok_or_else(truncated)?;
        let mut next = u32::from_be_bytes([pointer[0], pointer[1], pointer[2], pointer[3]]);
        while payload.len() < length {
            let page = self.pager.read_page(next)?;
            let take = (length - payload.len()).min(usable - 4);
            payload.extend_from_slice(&page[4..4 + take]);
            next = u32::from_be_bytes([page[0], page[1], page[2], page[3]]);
        }
        // A chain with a cycle never ends.
        if next != 0 {
            return Err(Error::corrupt(number, "the overflow chain is too long"));
        }
        Ok(payload)
    }
}

impl Node {
    fn child(&self, index: usize) -> Result<u32, Error> {
        let bytes = if index == self.cells {
            &self.data[self.right_child..]
        } else {
            self.cell(index)?
        };
        match bytes {
            [a, b, c, d, ..] => Ok(u32::from_be_bytes([*a, *b, *c, *d])),
            _ => Err(Error::corrupt(self.number, "invalid child pointer")),
        }
    }

    /// The bytes from the start of a cell to the end of the page.
    fn cell(&self, index: usize) -> Result<&[u8], Error> {
        let at = self.pointers + 2 * index;
        let offset = usize::from(u16::from_be_bytes([self.data[at], self.data[at + 1]]));
        self.data
            .get(offset..)
            .ok_or_else(|| Error::corrupt(self.number, "cell pointer out of range"))
    }
}
