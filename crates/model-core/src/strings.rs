use std::hash::BuildHasher;

use crate::hash::FastState;

/// Index of a string in a [`StrTable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct StrId(pub(crate) u32);

/// All strings of a model in one buffer: one allocation, 8 bytes of
/// overhead per distinct string.
#[derive(Debug, Clone)]
pub(crate) struct StrTable {
    bytes: String,
    /// `offsets[i]..offsets[i + 1]` is string `i`.
    offsets: Vec<usize>,
}

impl Default for StrTable {
    fn default() -> Self {
        StrTable {
            bytes: String::new(),
            offsets: vec![0],
        }
    }
}

impl StrTable {
    /// `id` must come from this table.
    pub(crate) fn get(&self, id: StrId) -> &str {
        let i = id.0 as usize;
        &self.bytes[self.offsets[i]..self.offsets[i + 1]]
    }

    fn push(&mut self, s: &str) -> StrId {
        let id = StrId((self.offsets.len() - 1) as u32);
        self.bytes.push_str(s);
        self.offsets.push(self.bytes.len());
        id
    }

    /// Table read back from a saved model; `None` unless `offsets` start at
    /// 0, never decrease, end at `bytes.len()` and fall on char boundaries.
    pub(crate) fn from_parts(bytes: String, offsets: Vec<usize>) -> Option<StrTable> {
        let ok = offsets.first() == Some(&0)
            && offsets.last() == Some(&bytes.len())
            && offsets.windows(2).all(|w| w[0] <= w[1])
            && offsets.iter().all(|&o| bytes.is_char_boundary(o));
        ok.then_some(StrTable { bytes, offsets })
    }

    pub(crate) fn bytes(&self) -> &str {
        &self.bytes
    }

    pub(crate) fn offsets(&self) -> &[usize] {
        &self.offsets
    }

    pub(crate) fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.bytes.capacity() + self.offsets.capacity() * size_of::<usize>()
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.bytes.shrink_to_fit();
        self.offsets.shrink_to_fit();
    }
}

/// Deduplicating [`StrTable`] writer, used while building. Each string is
/// stored once, in the table: the index holds ids only (open addressing,
/// linear probing), so interning a new string allocates nothing of its own.
#[derive(Debug, Default)]
pub(crate) struct Interner {
    table: StrTable,
    /// `id + 1` per slot, 0 = free; a power of two, at most half full.
    slots: Vec<u32>,
    /// Hash of each string, by id: compared before the bytes, reused when
    /// the slots grow.
    hashes: Vec<u64>,
    state: FastState,
}

impl Interner {
    pub(crate) fn intern(&mut self, s: &str) -> StrId {
        let h = self.state.hash_one(s);
        if let Some(id) = self.find(s, h) {
            return id;
        }
        if (self.hashes.len() + 1) * 2 > self.slots.len() {
            self.grow();
        }
        let id = self.table.push(s);
        self.hashes.push(h);
        let slot = self.free_slot(h);
        self.slots[slot] = id.0 + 1;
        id
    }

    pub(crate) fn get(&self, s: &str) -> Option<StrId> {
        self.find(s, self.state.hash_one(s))
    }

    fn find(&self, s: &str, h: u64) -> Option<StrId> {
        let mask = self.slots.len().checked_sub(1)?;
        let mut i = h as usize & mask;
        loop {
            match self.slots[i] {
                0 => return None,
                n => {
                    let id = StrId(n - 1);
                    if self.hashes[id.0 as usize] == h && self.table.get(id) == s {
                        return Some(id);
                    }
                }
            }
            i = (i + 1) & mask;
        }
    }

    /// First free slot for hash `h`; the slots must not be full.
    fn free_slot(&self, h: u64) -> usize {
        let mask = self.slots.len() - 1;
        let mut i = h as usize & mask;
        while self.slots[i] != 0 {
            i = (i + 1) & mask;
        }
        i
    }

    fn grow(&mut self) {
        self.slots = vec![0; (self.slots.len() * 2).max(64)];
        for (id, &h) in self.hashes.iter().enumerate() {
            let slot = self.free_slot(h);
            self.slots[slot] = id as u32 + 1;
        }
    }

    pub(crate) fn str(&self, id: StrId) -> &str {
        self.table.get(id)
    }

    pub(crate) fn into_table(self) -> StrTable {
        let mut t = self.table;
        t.shrink_to_fit();
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interns_once() {
        let mut i = Interner::default();
        let a = i.intern("a");
        let empty = i.intern("");
        assert_eq!(i.intern("a"), a);
        assert_eq!(i.get("b"), None);
        let t = i.into_table();
        assert_eq!(t.len(), 2);
        assert_eq!(t.get(a), "a");
        assert_eq!(t.get(empty), "");
    }
}
