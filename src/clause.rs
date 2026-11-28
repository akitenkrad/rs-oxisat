//! Clause storage: a port of MiniSat 2.2's `ClauseAllocator`.
//!
//! Every clause lives in one flat `Vec<u32>` arena. A clause is a header word
//! followed by its literals and, for learnt clauses, one extra word holding the
//! clause activity (and, when the solver tracks LBDs, a second one holding the LBD). It is referred to by a [`CRef`], the offset of its header in
//! the arena. There is no per-clause heap allocation and no `Rc`/`RefCell`.
//!
//! # Header layout
//!
//! ```text
//!  31                               6   5   4   3   2   1   0
//! +-----------------------------------+---+---+---+---+---+---+
//! |             size (26 bits)        | R | X | M | B | D | L |
//! +-----------------------------------+---+---+---+---+---+---+
//! ```
//!
//! - bit 0 `L`: learnt clause.
//! - bit 1 `D`: deleted. MiniSat uses `mark() == 1` for this; here it has its own bit.
//! - bit 2 `B`: `has_lbd`. The clause carries a second extra word, after the
//!   activity, holding its LBD as a `u32` (phase 8; only learnt clauses of a solver
//!   whose reduction policy stores LBDs, see [`crate::reduction`]).
//! - bit 3 `mark`: reserved (MiniSat's 2-bit `mark` field, of which `B` took one bit).
//! - bit 4 `X`: `has_extra`. The clause carries one extra word after its literals.
//!   As in MiniSat's core solver (`extra_clause_field == false`), exactly the learnt
//!   clauses have it, and it holds the activity as an `f32` (bit pattern).
//! - bit 5 `R`: `reloced`. Set on the *old* copy by garbage collection; the first
//!   literal word then holds the forwarding [`CRef`] into the new arena.
//! - bits 6–31: number of literals.
//!
//! # Freeing and garbage collection
//!
//! [`ClauseAllocator::free`] does not reclaim anything; as MiniSat's
//! `RegionAllocator::free` it only adds the clause's words to [`ClauseAllocator::wasted`].
//! The solver compacts the arena by copying every live clause into a fresh
//! allocator with [`ClauseAllocator::reloc`] and swapping the two (see
//! `Solver::garbage_collect`).

use crate::types::Lit;

/// A reference to a clause: the offset of its header word in the arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CRef(pub u32);

impl CRef {
    /// MiniSat's `CRef_Undef`: refers to no clause. It is never the offset of a
    /// clause, because [`ClauseAllocator::alloc`] keeps the arena below `u32::MAX` words.
    pub const UNDEF: CRef = CRef(u32::MAX);

    /// `None` for [`CRef::UNDEF`], `Some(self)` otherwise.
    #[inline]
    pub fn get(self) -> Option<CRef> {
        if self == CRef::UNDEF { None } else { Some(self) }
    }
}

const LEARNT_BIT: u32 = 1 << 0;
const DELETED_BIT: u32 = 1 << 1;
const LBD_BIT: u32 = 1 << 2;
const MARK_BITS: u32 = 1 << 3;
const HAS_EXTRA_BIT: u32 = 1 << 4;
const RELOCED_BIT: u32 = 1 << 5;
const SIZE_SHIFT: u32 = 6;
/// Largest clause the header can describe.
pub const MAX_CLAUSE_SIZE: usize = (u32::MAX >> SIZE_SHIFT) as usize;

/// The clause arena.
#[derive(Clone, Debug, Default)]
pub struct ClauseAllocator {
    mem: Vec<u32>,
    /// Words of freed clauses still in `mem` (MiniSat's `wasted_`).
    wasted: usize,
}

impl ClauseAllocator {
    pub fn new() -> ClauseAllocator {
        ClauseAllocator::default()
    }

    /// An empty arena with room for `words` words.
    pub fn with_capacity(words: usize) -> ClauseAllocator {
        ClauseAllocator {
            mem: Vec::with_capacity(words),
            wasted: 0,
        }
    }

    /// Stores a clause and returns its reference. A learnt clause gets the extra
    /// activity word, initialised to `0.0` (MiniSat's `Clause` constructor).
    ///
    /// # Panics
    /// If the clause is longer than [`MAX_CLAUSE_SIZE`] or the arena would exceed `u32` words.
    pub fn alloc(&mut self, lits: &[Lit], learnt: bool) -> CRef {
        self.alloc_inner(lits, learnt, None)
    }

    /// Stores a learnt clause with an LBD word after its activity word (see the
    /// header layout). The activity starts at `0.0`.
    ///
    /// # Panics
    /// As [`ClauseAllocator::alloc`].
    pub fn alloc_with_lbd(&mut self, lits: &[Lit], lbd: u32) -> CRef {
        self.alloc_inner(lits, true, Some(lbd))
    }

    #[inline]
    fn alloc_inner(&mut self, lits: &[Lit], learnt: bool, lbd: Option<u32>) -> CRef {
        assert!(lits.len() <= MAX_CLAUSE_SIZE, "clause too long for the header");
        debug_assert!(learnt || lbd.is_none());
        let extra = learnt as usize + lbd.is_some() as usize;
        let offset = u32::try_from(self.mem.len()).expect("clause arena exceeds u32 words");
        u32::try_from(self.mem.len() + 1 + lits.len() + extra).expect("clause arena exceeds u32 words");
        let mut header = (lits.len() as u32) << SIZE_SHIFT;
        if learnt {
            header |= LEARNT_BIT | HAS_EXTRA_BIT;
        }
        if lbd.is_some() {
            header |= LBD_BIT;
        }
        self.mem.push(header);
        self.mem.extend(lits.iter().map(|l| l.0));
        if learnt {
            self.mem.push(0.0f32.to_bits());
        }
        if let Some(lbd) = lbd {
            self.mem.push(lbd);
        }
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

    pub fn has_extra(&self, cr: CRef) -> bool {
        self.header(cr) & HAS_EXTRA_BIT != 0
    }

    /// Whether the clause carries an LBD word ([`ClauseAllocator::alloc_with_lbd`]).
    pub fn has_lbd(&self, cr: CRef) -> bool {
        self.header(cr) & LBD_BIT != 0
    }

    #[inline]
    pub fn deleted(&self, cr: CRef) -> bool {
        self.header(cr) & DELETED_BIT != 0
    }

    /// Marks the clause deleted (MiniSat's `c.mark(1)`).
    pub fn set_deleted(&mut self, cr: CRef) {
        self.mem[cr.0 as usize] |= DELETED_BIT;
    }

    /// `true` once garbage collection has copied this clause to a new arena.
    pub fn reloced(&self, cr: CRef) -> bool {
        self.header(cr) & RELOCED_BIT != 0
    }

    /// The forwarding reference of a relocated clause.
    pub fn relocation(&self, cr: CRef) -> CRef {
        debug_assert!(self.reloced(cr));
        CRef(self.mem[cr.0 as usize + 1])
    }

    /// Number of words the clause occupies (MiniSat's `clauseWord32Size`).
    #[inline]
    pub fn words(&self, cr: CRef) -> usize {
        1 + self.size(cr) + self.has_extra(cr) as usize + self.has_lbd(cr) as usize
    }

    #[inline]
    fn extra_index(&self, cr: CRef) -> usize {
        debug_assert!(self.has_extra(cr));
        cr.0 as usize + 1 + self.size(cr)
    }

    /// The activity of a learnt clause.
    #[inline]
    pub fn activity(&self, cr: CRef) -> f32 {
        f32::from_bits(self.mem[self.extra_index(cr)])
    }

    /// Sets the activity of a learnt clause.
    #[inline]
    pub fn set_activity(&mut self, cr: CRef, act: f32) {
        let i = self.extra_index(cr);
        self.mem[i] = act.to_bits();
    }

    /// The LBD of a clause allocated with [`ClauseAllocator::alloc_with_lbd`].
    #[inline]
    pub fn lbd(&self, cr: CRef) -> u32 {
        debug_assert!(self.has_lbd(cr), "clause without an LBD word");
        self.mem[self.extra_index(cr) + 1]
    }

    /// Sets the LBD of a clause allocated with [`ClauseAllocator::alloc_with_lbd`].
    #[inline]
    pub fn set_lbd(&mut self, cr: CRef, lbd: u32) {
        debug_assert!(self.has_lbd(cr), "clause without an LBD word");
        let i = self.extra_index(cr) + 1;
        self.mem[i] = lbd;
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

    /// [`ClauseAllocator::lits_mut`] without bounds checks, for `Solver::propagate`.
    ///
    /// # Safety
    /// `cr` must be the reference of a clause stored in this arena (returned by
    /// [`ClauseAllocator::alloc`] and not invalidated by a compaction), so that
    /// `mem[cr]` is its header and the `size` words after it are its literals.
    #[inline]
    pub unsafe fn lits_mut_unchecked(&mut self, cr: CRef) -> &mut [Lit] {
        let start = cr.0 as usize;
        debug_assert!(start < self.mem.len());
        // SAFETY: `start` is a header offset in `mem` (caller's contract).
        let size = (unsafe { *self.mem.get_unchecked(start) } >> SIZE_SHIFT) as usize;
        debug_assert!(start + 1 + size <= self.mem.len());
        // SAFETY: the clause's `size` literals follow its header inside `mem`
        // (caller's contract), and `Lit` is `#[repr(transparent)]` over `u32` (see `lits`).
        unsafe { std::slice::from_raw_parts_mut(self.mem.as_mut_ptr().add(start + 1).cast::<Lit>(), size) }
    }

    /// Frees a clause: its words are counted as wasted until the next compaction.
    pub fn free(&mut self, cr: CRef) {
        self.wasted += self.words(cr);
    }

    /// Words held by freed clauses.
    pub fn wasted(&self) -> usize {
        self.wasted
    }

    /// Arena size in `u32` words (headers, literals and extra words; freed clauses included).
    pub fn len_words(&self) -> usize {
        self.mem.len()
    }

    /// MiniSat's `ClauseAllocator::reloc`: copies the clause `*cr` into `to` the
    /// first time it is met, leaving a forwarding pointer in the old copy, and
    /// updates `*cr` to the new reference. Later calls with the same old reference
    /// only follow the forwarding pointer.
    ///
    /// The flags (learnt, deleted, mark, has-LBD), the activity and the LBD are copied.
    pub fn reloc(&mut self, cr: &mut CRef, to: &mut ClauseAllocator) {
        let old = *cr;
        if self.reloced(old) {
            *cr = self.relocation(old);
            return;
        }
        assert!(self.size(old) >= 1, "a relocated clause needs a word for the forwarding pointer");
        let new = if self.has_lbd(old) {
            to.alloc_with_lbd(self.lits(old), self.lbd(old))
        } else {
            to.alloc(self.lits(old), self.learnt(old))
        };
        // Copy the remaining header flags (MiniSat copies `mark`).
        to.mem[new.0 as usize] |= self.header(old) & (DELETED_BIT | MARK_BITS);
        if self.learnt(old) {
            to.set_activity(new, self.activity(old));
        }
        // Leave the forwarding pointer.
        self.mem[old.0 as usize] |= RELOCED_BIT;
        self.mem[old.0 as usize + 1] = new.0;
        *cr = new;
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
        assert_eq!(ca.len_words(), 8, "the learnt clause has an extra activity word");
        assert_eq!(ca.size(a), 3);
        assert_eq!(ca.lits(a), &[l(1), l(-2), l(3)]);
        assert_eq!(ca.lits(b), &[l(-4), l(5)]);
        assert!(!ca.learnt(a));
        assert!(!ca.has_extra(a));
        assert!(ca.learnt(b));
        assert!(ca.has_extra(b));
        assert!(!ca.deleted(a));
        assert_eq!(ca.activity(b), 0.0);

        ca.lits_mut(a).swap(0, 2);
        assert_eq!(ca.lits(a), &[l(3), l(-2), l(1)]);
        assert_eq!(ca.lits(b), &[l(-4), l(5)], "neighbour untouched");

        ca.set_activity(b, 2.5);
        assert_eq!(ca.activity(b), 2.5);
        assert_eq!(ca.lits(b), &[l(-4), l(5)], "activity word does not overlap the literals");

        ca.set_deleted(b);
        assert!(ca.deleted(b));
        assert!(ca.learnt(b));
        assert_eq!(ca.size(b), 2, "flags do not disturb the size");

        ca.free(b);
        assert_eq!(ca.wasted(), 4);
        ca.free(a);
        assert_eq!(ca.wasted(), 8);
    }

    #[test]
    fn lbd_word_follows_the_activity() {
        let mut ca = ClauseAllocator::new();
        let a = ca.alloc(&[l(1), l(2), l(3)], true);
        let b = ca.alloc_with_lbd(&[l(-1), l(4), l(5)], 3);
        assert_eq!(b, CRef(5), "a plain learnt clause takes 1 + 3 + 1 words");
        assert_eq!(ca.len_words(), 11, "the LBD clause takes one more word");
        assert!(!ca.has_lbd(a));
        assert!(ca.has_lbd(b) && ca.learnt(b) && ca.has_extra(b));
        assert_eq!(ca.lbd(b), 3);
        ca.set_activity(b, 1.5);
        ca.set_lbd(b, 2);
        assert_eq!((ca.activity(b), ca.lbd(b)), (1.5, 2));
        assert_eq!(ca.lits(b), &[l(-1), l(4), l(5)]);
        assert_eq!(ca.size(b), 3);

        let mut to = ClauseAllocator::new();
        let mut rb = b;
        ca.reloc(&mut rb, &mut to);
        assert!(to.has_lbd(rb));
        assert_eq!((to.activity(rb), to.lbd(rb)), (1.5, 2));
        ca.free(b);
        assert_eq!(ca.wasted(), 6);
    }

    #[test]
    fn reloc_copies_once_and_forwards() {
        let mut ca = ClauseAllocator::new();
        let a = ca.alloc(&[l(1), l(2)], false);
        let b = ca.alloc(&[l(-1), l(3), l(4)], true);
        ca.set_activity(b, 7.0);

        let mut to = ClauseAllocator::with_capacity(ca.len_words());
        let mut rb = b;
        ca.reloc(&mut rb, &mut to);
        assert_eq!(rb, CRef(0), "first clause copied goes first");
        assert!(ca.reloced(b));
        assert_eq!(ca.relocation(b), rb);
        let mut ra = a;
        ca.reloc(&mut ra, &mut to);
        assert_eq!(ra, CRef(5));
        let mut rb2 = b;
        ca.reloc(&mut rb2, &mut to);
        assert_eq!(rb2, rb, "a second reloc follows the forwarding pointer");
        assert_eq!(to.len_words(), ca.len_words(), "nothing copied twice");

        assert_eq!(to.lits(rb), &[l(-1), l(3), l(4)]);
        assert!(to.learnt(rb));
        assert_eq!(to.activity(rb), 7.0);
        assert!(!to.reloced(rb));
        assert_eq!(to.lits(ra), &[l(1), l(2)]);
        assert!(!to.learnt(ra));
        assert_eq!(to.wasted(), 0);
    }
}
