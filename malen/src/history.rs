//! Undo history. Each step is a full `DocState` snapshot, but layer pixels
//! are shared through `Arc`, so a step only costs memory for the layers it
//! actually changed.

use std::collections::HashSet;
use std::sync::Arc;

use crate::document::DocState;

/// Undo history stops growing past this many bytes of unique pixel data by
/// dropping the oldest steps. Generous, but keeps a long session at 4096²
/// from eating all the RAM.
const MEMORY_BUDGET: usize = 3 * 1024 * 1024 * 1024;

pub struct History {
    entries: Vec<(String, DocState)>,
    /// A unique id per entry, so "is this the saved state?" survives trimming.
    ids: Vec<u64>,
    next_id: u64,
    index: usize,
}

impl History {
    pub fn new(name: &str, state: DocState) -> Self {
        History {
            entries: vec![(name.to_string(), state)],
            ids: vec![0],
            next_id: 1,
            index: 0,
        }
    }

    pub fn current(&self) -> &DocState {
        &self.entries[self.index].1
    }

    pub fn current_id(&self) -> u64 {
        self.ids[self.index]
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(n, _)| n.as_str())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn push(&mut self, name: &str, state: DocState) {
        self.entries.truncate(self.index + 1);
        self.ids.truncate(self.index + 1);
        self.entries.push((name.to_string(), state));
        self.ids.push(self.next_id);
        self.next_id += 1;
        self.index = self.entries.len() - 1;
        self.trim();
    }

    pub fn can_undo(&self) -> bool {
        self.index > 0
    }

    pub fn can_redo(&self) -> bool {
        self.index + 1 < self.entries.len()
    }

    /// Move to step `i` and return its state.
    pub fn jump(&mut self, i: usize) -> Option<DocState> {
        (i < self.entries.len()).then(|| {
            self.index = i;
            self.entries[i].1.clone()
        })
    }

    fn unique_bytes(&self) -> usize {
        let mut seen = HashSet::new();
        let mut total = 0;
        for (_, st) in &self.entries {
            for l in &st.layers {
                if seen.insert(Arc::as_ptr(&l.pixels) as usize) {
                    total += l.pixels.as_raw().len();
                }
            }
            for (at, bytes) in st.lift.iter().flat_map(|l| l.parts()) {
                if seen.insert(at) {
                    total += bytes;
                }
            }
            if let Some(sel) = &st.selection {
                if seen.insert(Arc::as_ptr(sel) as usize) {
                    total += sel.data.len();
                }
            }
        }
        total
    }

    fn trim(&mut self) {
        while self.entries.len() > 2 && self.index > 0 && self.unique_bytes() > MEMORY_BUDGET {
            self.entries.remove(0);
            self.ids.remove(0);
            self.index -= 1;
        }
    }
}
