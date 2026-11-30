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
//! - bit 3 `M`: MiniSat's `mark() == 2`, the temporary mark of the preprocessor's
//!   `gatherTouchedClauses` (MiniSat's 2-bit `mark` field, of which `D` is the
//!   value 1 and `B` took no bit of its own).
//! - bit 4 `X`: `has_extra`. The clause carries one extra word after its literals.
//!   As in MiniSat's core solver (`extra_clause_field == false`), exactly the learnt
//!   clauses have it, and it holds the activity as an `f32` (bit pattern). With
//!   [`ClauseAllocator::extra_clause_field`] set (the preprocessor, as MiniSat's
//!   `SimpSolver`), problem clauses have it too, holding their abstraction
//!   ([`ClauseAllocator::abstraction`]).
//! - bit 5 `R`: `reloced`. Set on the *old* copy by garbage collection; the first
//!   literal word then holds the forwarding [`CRef`] into the new arena.
//! - bits 6–31: number of literals.
//!
//! # Clause IDs (LRAT)
//!
//! With [`ClauseAllocator::clause_ids`] set (only while the solver writes an
//! LRAT proof), every clause is preceded by two words holding its LRAT clause ID
//! (a `u64`, low word first), so the [`CRef`] still points at the header and
//! nothing else in the layout moves. Without it no clause has them. The ID
//! words are left out of the word counts ([`ClauseAllocator::words`],
//! [`ClauseAllocator::wasted`], [`ClauseAllocator::len_words`]), so that garbage
//! collection happens at the same points with and without IDs.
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
    /// Words left behind by [`ClauseAllocator::strengthen`], which MiniSat does not
    /// count as wasted either; kept only for the invariant check.
    lost: usize,
    /// MiniSat's `extra_clause_field`: problem clauses get an extra word holding
    /// their abstraction (set while the preprocessor is on).
    pub extra_clause_field: bool,
    /// Every clause carries its LRAT clause ID in two words before its header
    /// (set while the solver writes an LRAT proof; see the module documentation).
    pub clause_ids: bool,
    /// The ID words in `mem` (left out of [`ClauseAllocator::len_words`]).
    id_words: usize,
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
            lost: 0,
            extra_clause_field: false,
            clause_ids: false,
            id_words: 0,
        }
    }

    /// Stores a clause and returns its reference. A learnt clause gets the extra
    /// activity word, initialised to `0.0` (MiniSat's `Clause` constructor); with
    /// [`ClauseAllocator::extra_clause_field`], a problem clause gets the extra
    /// word too, holding its abstraction.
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
        let abstraction = !learnt && self.extra_clause_field;
        let extra = learnt as usize + lbd.is_some() as usize + abstraction as usize;
        if self.clause_ids {
            self.mem.extend_from_slice(&[0, 0]);
            self.id_words += 2;
        }
        let offset = u32::try_from(self.mem.len()).expect("clause arena exceeds u32 words");
        u32::try_from(self.mem.len() + 1 + lits.len() + extra).expect("clause arena exceeds u32 words");
        let mut header = (lits.len() as u32) << SIZE_SHIFT;
        if learnt || abstraction {
            header |= HAS_EXTRA_BIT;
        }
        if learnt {
            header |= LEARNT_BIT;
        }
        if lbd.is_some() {
            header |= LBD_BIT;
        }
        self.mem.push(header);
        self.mem.extend(lits.iter().map(|l| l.0));
        if learnt {
            self.mem.push(0.0f32.to_bits());
        } else if abstraction {
            self.mem.push(calc_abstraction(lits));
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

    /// MiniSat's `c.mark() != 0`: deleted, or carrying the temporary mark.
    #[inline]
    pub fn marked(&self, cr: CRef) -> bool {
        self.header(cr) & (DELETED_BIT | MARK_BITS) != 0
    }

    /// MiniSat's `c.mark() == 2`: the temporary mark is set.
    #[inline]
    pub fn has_mark(&self, cr: CRef) -> bool {
        self.header(cr) & MARK_BITS != 0
    }

    /// Sets (MiniSat's `c.mark(2)`) or clears (`c.mark(0)`) the temporary mark of
    /// a clause that is not deleted.
    #[inline]
    pub fn set_mark(&mut self, cr: CRef, on: bool) {
        if on {
            self.mem[cr.0 as usize] |= MARK_BITS;
        } else {
            self.mem[cr.0 as usize] &= !MARK_BITS;
        }
    }

    /// The abstraction of a problem clause stored with
    /// [`ClauseAllocator::extra_clause_field`] (MiniSat's `abstraction`): bit
    /// `var % 32` set for every variable of the clause.
    #[inline]
    pub fn abstraction(&self, cr: CRef) -> u32 {
        debug_assert!(self.has_extra(cr) && !self.learnt(cr));
        self.mem[self.extra_index(cr)]
    }

    /// MiniSat's `Clause::strengthen(p)`: removes `p` from the clause, keeping
    /// the order of the other literals, moves the extra words down one place
    /// (`shrink`) and recomputes the abstraction. The word freed at the end is
    /// not counted as wasted, as in MiniSat.
    ///
    /// # Panics
    /// If `p` is not in the clause.
    pub fn strengthen(&mut self, cr: CRef, p: Lit) {
        let start = cr.0 as usize + 1;
        let size = self.size(cr);
        let j = self.lits(cr).iter().position(|&q| q == p).expect("strengthen: literal not in the clause");
        let extras = self.has_extra(cr) as usize + self.has_lbd(cr) as usize;
        self.mem.copy_within(start + j + 1..start + size + extras, start + j);
        self.mem[cr.0 as usize] -= 1 << SIZE_SHIFT;
        self.lost += 1;
        if self.has_extra(cr) && !self.learnt(cr) {
            let i = self.extra_index(cr);
            self.mem[i] = calc_abstraction(self.lits(cr));
        }
    }

    /// Words left behind by [`ClauseAllocator::strengthen`] (neither live nor wasted).
    pub fn lost(&self) -> usize {
        self.lost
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

    /// Number of words the clause occupies (MiniSat's `clauseWord32Size`; the ID
    /// words of [`ClauseAllocator::clause_ids`] are not counted).
    #[inline]
    pub fn words(&self, cr: CRef) -> usize {
        1 + self.size(cr) + self.has_extra(cr) as usize + self.has_lbd(cr) as usize
    }

    /// The LRAT clause ID of a clause stored with [`ClauseAllocator::clause_ids`]
    /// (0 until [`ClauseAllocator::set_id`] is called).
    #[inline]
    pub fn id(&self, cr: CRef) -> u64 {
        debug_assert!(self.clause_ids, "clause IDs are off");
        let i = cr.0 as usize;
        self.mem[i - 2] as u64 | (self.mem[i - 1] as u64) << 32
    }

    /// Sets the LRAT clause ID of a clause stored with [`ClauseAllocator::clause_ids`].
    #[inline]
    pub fn set_id(&mut self, cr: CRef, id: u64) {
        debug_assert!(self.clause_ids, "clause IDs are off");
        let i = cr.0 as usize;
        self.mem[i - 2] = id as u32;
        self.mem[i - 1] = (id >> 32) as u32;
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

    /// Arena size in `u32` words (headers, literals and extra words; freed clauses
    /// included; the ID words of [`ClauseAllocator::clause_ids`] are not counted).
    pub fn len_words(&self) -> usize {
        self.mem.len() - self.id_words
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
        // `to.alloc` recomputes the abstraction of a problem clause (MiniSat's
        // `calcAbstraction` in `reloc`) if `to` has `extra_clause_field`.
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
        if self.clause_ids && to.clause_ids {
            to.set_id(new, self.id(old));
        }
        // Leave the forwarding pointer.
        self.mem[old.0 as usize] |= RELOCED_BIT;
        self.mem[old.0 as usize + 1] = new.0;
        *cr = new;
    }
}

/// MiniSat's `calcAbstraction`: bit `var % 32` for every variable of `lits`.
#[inline]
pub fn calc_abstraction(lits: &[Lit]) -> u32 {
    lits.iter().fold(0, |a, l| a | 1 << (l.var().0 & 31))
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

    #[test]
    fn clause_ids_precede_the_header() {
        let mut ca = ClauseAllocator::new();
        ca.clause_ids = true;
        let a = ca.alloc(&[l(1), l(-2), l(3)], false);
        let b = ca.alloc_with_lbd(&[l(-4), l(5)], 2);
        assert_eq!(a, CRef(2), "two ID words come first");
        assert_eq!(b, CRef(2 + 4 + 2));
        assert_eq!(ca.words(a), 4, "the ID words are not counted");
        assert_eq!(ca.words(b), 1 + 2 + 2);
        assert_eq!(ca.len_words(), 4 + 5);
        ca.set_id(a, 7);
        ca.set_id(b, (5u64 << 32) | 9);
        assert_eq!((ca.id(a), ca.id(b)), (7, (5u64 << 32) | 9));
        assert_eq!(ca.lits(a), &[l(1), l(-2), l(3)]);
        assert_eq!((ca.lits(b), ca.lbd(b)), (&[l(-4), l(5)][..], 2));
        ca.strengthen(a, l(-2));
        assert_eq!((ca.lits(a), ca.id(a)), (&[l(1), l(3)][..], 7), "strengthening keeps the ID");

        let mut to = ClauseAllocator::new();
        to.clause_ids = true;
        let (mut rb, mut ra) = (b, a);
        ca.reloc(&mut rb, &mut to);
        ca.reloc(&mut ra, &mut to);
        assert_eq!((rb, to.id(rb), to.lbd(rb)), (CRef(2), (5u64 << 32) | 9, 2));
        assert_eq!((to.id(ra), to.lits(ra)), (7, &[l(1), l(3)][..]));
        ca.free(a);
        assert_eq!(ca.wasted(), 3, "the freed size is the strengthened one, without the ID words");
    }

    #[test]
    fn abstraction_word_and_strengthen() {
        let mut ca = ClauseAllocator::new();
        ca.extra_clause_field = true;
        let a = ca.alloc(&[l(1), l(-2), l(33)], false);
        let b = ca.alloc(&[l(4), l(5)], true);
        assert_eq!(b, CRef(5), "a problem clause takes 1 + 3 + 1 words");
        assert!(ca.has_extra(a) && !ca.learnt(a));
        assert_eq!(ca.abstraction(a), 0b11, "variables 0, 1 and 32 map to bits 0, 1, 0");
        ca.set_mark(a, true);
        assert!(ca.marked(a) && !ca.deleted(a));
        ca.set_mark(a, false);
        assert!(!ca.marked(a));
        ca.strengthen(a, l(1));
        assert_eq!(ca.lits(a), &[l(-2), l(33)]);
        assert_eq!(ca.abstraction(a), 0b11);
        ca.strengthen(a, l(33));
        assert_eq!(ca.lits(a), &[l(-2)]);
        assert_eq!(ca.abstraction(a), 0b10);
        assert_eq!(ca.lost(), 2);
        assert_eq!(ca.lits(b), &[l(4), l(5)], "neighbour untouched");
        ca.free(a);
        assert_eq!(ca.wasted(), 3, "the freed size is the strengthened one, as in MiniSat");

        let mut to = ClauseAllocator::new();
        let mut ra = b;
        ca.reloc(&mut ra, &mut to);
        assert!(!to.has_extra(CRef(0)) || to.learnt(CRef(0)));
    }
}
