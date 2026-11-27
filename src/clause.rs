//! Clause storage: a port of MiniSat 2.2's `ClauseAllocator`.
//!
//! Every clause lives in one flat `Vec<u32>` arena. A clause is a header word
//! followed by its literals, and is referred to by a [`CRef`], the offset of its
//! header in the arena. There is no per-clause heap allocation and no `Rc`/`RefCell`.
//!
//! # Header layout
//!
//! ```text
//!  31                                   4   3   2   1   0
//! +---------------------------------------+-------+---+---+
//! |                 size (28 bits)        | mark  | D | L |
//! +---------------------------------------+-------+---+---+
//! ```
//!
//! - bit 0 `L`: learnt clause (set by `alloc(.., true)`; used from phase 3).
//! - bit 1 `D`: deleted (reserved for clause-database reduction, phase 5).
//! - bits 2–3 `mark`: reserved, as MiniSat's 2-bit `mark` field.
//! - bits 4–31: number of literals.
//!
//! MiniSat also has `has_extra` (activity / abstraction word) and `reloced` bits;
//! those are added when garbage collection and learnt-clause activity arrive.

use crate::types::Lit;

/// A reference to a clause: the offset of its header word in the arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CRef(pub u32);

const LEARNT_BIT: u32 = 1 << 0;
const DELETED_BIT: u32 = 1 << 1;
const SIZE_SHIFT: u32 = 4;
/// Largest clause the header can describe.
pub const MAX_CLAUSE_SIZE: usize = (u32::MAX >> SIZE_SHIFT) as usize;

/// The clause arena.
#[derive(Clone, Debug, Default)]
pub struct ClauseAllocator {
    mem: Vec<u32>,
}

impl ClauseAllocator {
    pub fn new() -> ClauseAllocator {
        ClauseAllocator::default()
    }

    /// Stores a clause and returns its reference.
    ///
    /// # Panics
    /// If the clause is longer than [`MAX_CLAUSE_SIZE`] or the arena would exceed `u32` words.
    pub fn alloc(&mut self, lits: &[Lit], learnt: bool) -> CRef {
        assert!(lits.len() <= MAX_CLAUSE_SIZE, "clause too long for the header");
        let offset = u32::try_from(self.mem.len()).expect("clause arena exceeds u32 words");
        u32::try_from(self.mem.len() + 1 + lits.len()).expect("clause arena exceeds u32 words");
        let header = ((lits.len() as u32) << SIZE_SHIFT) | if learnt { LEARNT_BIT } else { 0 };
        self.mem.push(header);
        self.mem.extend(lits.iter().map(|l| l.0));
        CRef(offset)
    }

    #[inline]
    fn header(&self, cr: CRef) -> u32 {
        self.mem[cr.0 as usize]
    }

    /// Number of literals in the clause.
    #[inline]
    pub fn size(&self, cr: CRef) -> usize {
        (self.header(cr) >> SIZE_SHIFT) as usize
    }

    pub fn learnt(&self, cr: CRef) -> bool {
        self.header(cr) & LEARNT_BIT != 0
    }

    pub fn deleted(&self, cr: CRef) -> bool {
        self.header(cr) & DELETED_BIT != 0
    }

    /// Marks the clause deleted. Its words stay in the arena until compaction (a later phase).
    pub fn set_deleted(&mut self, cr: CRef) {
        self.mem[cr.0 as usize] |= DELETED_BIT;
    }

    /// The clause's literals.
    #[inline]
    pub fn lits(&self, cr: CRef) -> &[Lit] {
        let start = cr.0 as usize + 1;
        let words = &self.mem[start..start + self.size(cr)];
        // SAFETY: `Lit` is `#[repr(transparent)]` over `u32`, so a `[u32]` has the
        // same layout and alignment as a `[Lit]` of the same length, and every `u32`
        // is a valid `Lit`.
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<Lit>(), words.len()) }
    }

    /// The clause's literals, mutably (propagation reorders them).
    #[inline]
    pub fn lits_mut(&mut self, cr: CRef) -> &mut [Lit] {
        let start = cr.0 as usize + 1;
        let size = self.size(cr);
        let words = &mut self.mem[start..start + size];
        // SAFETY: as in `lits`; the exclusive borrow of `self.mem` is carried over.
        unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<Lit>(), words.len()) }
    }

    /// Arena size in `u32` words (headers included).
    pub fn len_words(&self) -> usize {
        self.mem.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(d: i32) -> Lit {
        Lit::from_dimacs(d).unwrap()
    }

    #[test]
    fn alloc_and_access() {
        let mut ca = ClauseAllocator::new();
        let a = ca.alloc(&[l(1), l(-2), l(3)], false);
        let b = ca.alloc(&[l(-4), l(5)], true);
        assert_eq!(a, CRef(0));
        assert_eq!(b, CRef(4));
        assert_eq!(ca.len_words(), 7);
        assert_eq!(ca.size(a), 3);
        assert_eq!(ca.lits(a), &[l(1), l(-2), l(3)]);
        assert_eq!(ca.lits(b), &[l(-4), l(5)]);
        assert!(!ca.learnt(a));
        assert!(ca.learnt(b));
        assert!(!ca.deleted(a));

        ca.lits_mut(a).swap(0, 2);
        assert_eq!(ca.lits(a), &[l(3), l(-2), l(1)]);
        assert_eq!(ca.lits(b), &[l(-4), l(5)], "neighbour untouched");

        ca.set_deleted(b);
        assert!(ca.deleted(b));
        assert!(ca.learnt(b));
        assert_eq!(ca.size(b), 2, "flags do not disturb the size");
    }
}
