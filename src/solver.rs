//! The solver API, shaped like MiniSat 2.2's `Solver` so that later phases can
//! replace the internals without changing callers.
//!
//! Phase 2 engine:
//! - clauses live in a flat arena ([`ClauseAllocator`]);
//! - unit propagation uses two watched literals with blockers, a faithful port of
//!   MiniSat 2.2's `Solver::propagate`;
//! - assignments are kept on a trail split into decision levels (`trail_lim`);
//! - search is still plain DPLL: lowest-index unassigned variable, `false` first,
//!   chronological backtracking that flips the most recent unflipped decision.
//!   No learning, no backjumping, no VSIDS yet.
//!
//! Because branching is the same as [`crate::reference`] and unit propagation
//! reaches the same fixpoint in any order, the two explore the same search tree:
//! `stats.conflicts` agree on every instance, and `stats.decisions` agree on UNSAT
//! instances (`tests/differential.rs` checks this).

use crate::clause::{CRef, ClauseAllocator};
use crate::types::{LBool, Lit, Var};

/// The outcome of [`Solver::solve`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolveResult {
    Sat,
    Unsat,
}

/// Search statistics. [`Solver`] accumulates them across `solve` calls.
///
/// The fields are shared with [`crate::reference`], which counts slightly differently;
/// the differences are noted per field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Number of branching decisions. A flipped (second) branch is not a decision,
    /// in both solvers.
    pub decisions: u64,
    /// Unit-propagation work.
    ///
    /// - [`Solver`]: as MiniSat, the number of literals dequeued from the trail by
    ///   `propagate`. This includes decision and flipped literals and level-0 units,
    ///   and excludes literals still queued when a conflict stops propagation.
    /// - [`crate::reference`]: the number of literals assigned by unit propagation
    ///   (implied literals only, counted when assigned).
    ///
    /// The two are not comparable one to one.
    pub propagations: u64,
    /// Number of conflicts (falsified clauses) found during search.
    ///
    /// [`Solver`] does not count a conflict found by the level-0 propagation inside
    /// [`Solver::add_clause`] (MiniSat does not either); [`crate::reference`], which
    /// has no `add_clause`, counts it when it meets it in search.
    pub conflicts: u64,
}

/// An entry of a watch list: the clause, plus a "blocker" literal of that clause.
/// If the blocker is true the clause is satisfied and need not be inspected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watcher {
    pub cref: CRef,
    pub blocker: Lit,
}

/// A SAT solver with MiniSat's incremental-construction interface.
///
/// # Watch-list convention (MiniSat 2.2)
///
/// `watches[p.index()]` holds the clauses that must be visited when `p` becomes
/// TRUE, i.e. the clauses that watch `¬p` — the literal that `p` falsifies.
/// A clause `c` (size ≥ 2) watches `c[0]` and `c[1]`:
///
/// ```text
/// watches[(!c[0]).index()].push(Watcher { cref, blocker: c[1] });
/// watches[(!c[1]).index()].push(Watcher { cref, blocker: c[0] });
/// ```
///
/// When `p` is dequeued from the trail, `propagate` walks `watches[p]`; for each
/// clause the false literal `¬p` is moved to position 1 and either a new non-false
/// watch is found among `c[2..]` (the watcher moves to `watches[!c[1]]`), or the
/// clause is unit (`c[0]` is enqueued) or conflicting. Watch lists are never
/// touched on backtracking: a watch on a literal that becomes unassigned again is
/// still a valid watch.
#[derive(Clone, Debug)]
pub struct Solver {
    /// `false` once the clause set is known to be UNSAT.
    ok: bool,
    model: Vec<LBool>,
    stats: Stats,

    // Clause database.
    ca: ClauseAllocator,
    /// Problem clauses (size ≥ 2) attached to the watch lists.
    clauses: Vec<CRef>,
    /// Indexed by `Lit::index()`; see the convention above.
    watches: Vec<Vec<Watcher>>,

    // Assignment state.
    /// Current value of each variable.
    assigns: Vec<LBool>,
    /// Decision level at which each assigned variable was assigned.
    level: Vec<u32>,
    /// The clause that implied each variable (`None` for decisions, flips and
    /// level-0 units). Unused by the DPLL search; phase 3's conflict analysis needs it.
    reason: Vec<Option<CRef>>,
    /// Assigned literals in assignment order.
    trail: Vec<Lit>,
    /// `trail_lim[d]` is the trail length when decision level `d + 1` began.
    trail_lim: Vec<usize>,
    /// `flipped[d]`: whether decision level `d + 1` is already the second branch.
    flipped: Vec<bool>,
    /// Head of the propagation queue: `trail[qhead..]` are not yet propagated.
    qhead: usize,
}

impl Default for Solver {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn lit_value(assigns: &[LBool], l: Lit) -> LBool {
    let v = assigns[l.var().index()];
    if l.sign() { !v } else { v }
}

impl Solver {
    pub fn new() -> Solver {
        Solver {
            ok: true,
            model: Vec::new(),
            stats: Stats::default(),
            ca: ClauseAllocator::new(),
            clauses: Vec::new(),
            watches: Vec::new(),
            assigns: Vec::new(),
            level: Vec::new(),
            reason: Vec::new(),
            trail: Vec::new(),
            trail_lim: Vec::new(),
            flipped: Vec::new(),
            qhead: 0,
        }
    }

    /// Creates a fresh variable.
    pub fn new_var(&mut self) -> Var {
        let v = Var(u32::try_from(self.assigns.len()).expect("too many variables"));
        assert!(v.0 < u32::MAX / 2, "too many variables");
        self.assigns.push(LBool::Undef);
        self.level.push(0);
        self.reason.push(None);
        self.watches.push(Vec::new()); // positive literal
        self.watches.push(Vec::new()); // negative literal
        v
    }

    pub fn num_vars(&self) -> usize {
        self.assigns.len()
    }

    /// Number of stored problem clauses, as MiniSat's `nClauses()`. After
    /// normalisation, tautologies and clauses satisfied at level 0 are dropped and
    /// unit clauses become level-0 assignments, so none of those are counted.
    pub fn num_clauses(&self) -> usize {
        self.clauses.len()
    }

    /// `false` once the solver is known to be in an UNSAT state.
    pub fn okay(&self) -> bool {
        self.ok
    }

    /// Adds a clause, with MiniSat 2.2's top-level semantics: the clause is sorted
    /// and deduplicated; tautologies and clauses already satisfied at level 0 are
    /// dropped; literals false at level 0 are removed. An empty result makes the
    /// solver UNSAT; a unit is assigned at level 0 and propagated at once.
    ///
    /// Returns `false` if the clause set is now known to be UNSAT.
    ///
    /// # Panics
    /// If a literal refers to a variable not created with [`Solver::new_var`].
    pub fn add_clause(&mut self, lits: &[Lit]) -> bool {
        assert_eq!(self.decision_level(), 0, "add_clause must be called at decision level 0");
        if !self.ok {
            return false;
        }
        for l in lits {
            assert!(l.var().index() < self.num_vars(), "literal {l} uses an undeclared variable");
        }
        let mut ps = lits.to_vec();
        ps.sort_unstable();
        // As MiniSat: `p` is the last kept literal; sorting puts `x`, `¬x` side by side.
        let mut p: Option<Lit> = None;
        let mut j = 0;
        for i in 0..ps.len() {
            let li = ps[i];
            let v = self.value(li);
            if v == LBool::True || p == Some(!li) {
                return true; // satisfied at level 0, or a tautology
            }
            if v != LBool::False && p != Some(li) {
                ps[j] = li;
                p = Some(li);
                j += 1;
            }
        }
        ps.truncate(j);

        match ps.len() {
            0 => {
                self.ok = false;
                false
            }
            1 => {
                self.unchecked_enqueue(ps[0], None);
                self.ok = self.propagate().is_none();
                self.ok
            }
            _ => {
                let cr = self.ca.alloc(&ps, false);
                self.clauses.push(cr);
                self.attach_clause(cr);
                true
            }
        }
    }

    /// Solves the clause set added so far. Returns at decision level 0, so more
    /// clauses can be added and `solve` called again.
    pub fn solve(&mut self) -> SolveResult {
        self.model.clear();
        if !self.ok {
            return SolveResult::Unsat;
        }
        let result = self.search();
        self.cancel_until(0);
        if result == SolveResult::Unsat {
            self.ok = false;
        }
        result
    }

    /// The satisfying assignment from the last successful [`Solver::solve`],
    /// indexed by variable. Empty if the last call was UNSAT.
    pub fn model(&self) -> &[LBool] {
        &self.model
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    // ---------------------------------------------------------------------
    // Internals

    #[inline]
    fn value(&self, l: Lit) -> LBool {
        lit_value(&self.assigns, l)
    }

    #[inline]
    fn decision_level(&self) -> usize {
        self.trail_lim.len()
    }

    fn new_decision_level(&mut self, flipped: bool) {
        self.trail_lim.push(self.trail.len());
        self.flipped.push(flipped);
    }

    #[inline]
    fn unchecked_enqueue(&mut self, p: Lit, from: Option<CRef>) {
        let v = p.var().index();
        debug_assert!(self.assigns[v].is_undef());
        self.assigns[v] = LBool::from_bool(!p.sign());
        self.level[v] = self.decision_level() as u32;
        self.reason[v] = from;
        self.trail.push(p);
    }

    /// MiniSat's `attachClause`; see the watch-list convention on [`Solver`].
    fn attach_clause(&mut self, cr: CRef) {
        let c = self.ca.lits(cr);
        debug_assert!(c.len() >= 2);
        let (c0, c1) = (c[0], c[1]);
        self.watches[(!c0).index()].push(Watcher { cref: cr, blocker: c1 });
        self.watches[(!c1).index()].push(Watcher { cref: cr, blocker: c0 });
    }

    /// Undoes every assignment above decision level `level`. Watch lists are left as they are.
    fn cancel_until(&mut self, level: usize) {
        if self.decision_level() <= level {
            return;
        }
        let lim = self.trail_lim[level];
        for &l in &self.trail[lim..] {
            let v = l.var().index();
            self.assigns[v] = LBool::Undef;
            self.reason[v] = None;
        }
        self.trail.truncate(lim);
        self.qhead = lim;
        self.trail_lim.truncate(level);
        self.flipped.truncate(level);
    }

    /// Propagates all enqueued facts. Returns the conflicting clause, if any.
    /// On a conflict the queue is emptied (`qhead = trail.len()`).
    ///
    /// A port of MiniSat 2.2's `Solver::propagate`; `i` and `j` are its read and
    /// write cursors over the watch list.
    pub(crate) fn propagate(&mut self) -> Option<CRef> {
        let mut confl = None;
        let mut num_props = 0u64;
        while self.qhead < self.trail.len() {
            let p = self.trail[self.qhead]; // `p` is the enqueued fact to propagate
            self.qhead += 1;
            num_props += 1;
            // Taken out so that clauses can be read while other lists are pushed to.
            // No watcher is pushed back into `watches[p]` during the loop: a new watch
            // is never false, while `¬p` is.
            let mut ws = std::mem::take(&mut self.watches[p.index()]);
            let false_lit = !p;
            let end = ws.len();
            let mut i = 0;
            let mut j = 0;
            'next_clause: while i < end {
                // Try to avoid inspecting the clause.
                let blocker = ws[i].blocker;
                if lit_value(&self.assigns, blocker) == LBool::True {
                    ws[j] = ws[i];
                    j += 1;
                    i += 1;
                    continue;
                }

                // Make sure the false literal is c[1].
                let cr = ws[i].cref;
                let c = self.ca.lits_mut(cr);
                if c[0] == false_lit {
                    c[0] = c[1];
                    c[1] = false_lit;
                }
                debug_assert_eq!(c[1], false_lit);
                i += 1;

                // If the 0th watch is true, the clause is already satisfied.
                let first = c[0];
                let w = Watcher { cref: cr, blocker: first };
                if first != blocker && lit_value(&self.assigns, first) == LBool::True {
                    ws[j] = w;
                    j += 1;
                    continue;
                }

                // Look for a new watch.
                for k in 2..c.len() {
                    if lit_value(&self.assigns, c[k]) != LBool::False {
                        c[1] = c[k];
                        c[k] = false_lit;
                        debug_assert_ne!((!c[1]).index(), p.index());
                        self.watches[(!c[1]).index()].push(w);
                        continue 'next_clause;
                    }
                }

                // No new watch: the clause is unit under the assignment, or conflicting.
                ws[j] = w;
                j += 1;
                if lit_value(&self.assigns, first) == LBool::False {
                    confl = Some(cr);
                    self.qhead = self.trail.len();
                    // Copy the remaining watches.
                    while i < end {
                        ws[j] = ws[i];
                        j += 1;
                        i += 1;
                    }
                } else {
                    self.unchecked_enqueue(first, Some(cr));
                }
            }
            ws.truncate(j);
            debug_assert!(self.watches[p.index()].is_empty());
            self.watches[p.index()] = ws;
        }
        self.stats.propagations += num_props;
        confl
    }

    /// Iterative DPLL with chronological backtracking. Leaves the trail in place
    /// (the caller cancels to level 0); fills `model` on SAT.
    fn search(&mut self) -> SolveResult {
        debug_assert_eq!(self.decision_level(), 0);
        loop {
            if self.propagate().is_some() {
                self.stats.conflicts += 1;
                // Undo levels until one whose other branch is untried, then flip it.
                loop {
                    let lvl = self.decision_level();
                    if lvl == 0 {
                        return SolveResult::Unsat;
                    }
                    let decision = self.trail[self.trail_lim[lvl - 1]];
                    let was_flipped = self.flipped[lvl - 1];
                    self.cancel_until(lvl - 1);
                    if !was_flipped {
                        self.new_decision_level(true);
                        self.unchecked_enqueue(!decision, None);
                        break;
                    }
                }
            } else {
                // Same heuristic as the reference: lowest-index unassigned variable, `false` first.
                match self.assigns.iter().position(|a| a.is_undef()) {
                    None => {
                        self.model.clone_from(&self.assigns);
                        return SolveResult::Sat;
                    }
                    Some(v) => {
                        self.stats.decisions += 1;
                        self.new_decision_level(false);
                        self.unchecked_enqueue(Var(v as u32).neg_lit(), None);
                    }
                }
            }
        }
    }
}

/// Sorts and deduplicates a clause. Returns `None` for a tautology
/// (a clause containing both `x` and `¬x`). Used by [`crate::reference`].
pub fn normalise_clause(lits: &[Lit]) -> Option<Vec<Lit>> {
    let mut c = lits.to_vec();
    c.sort_unstable();
    c.dedup();
    // After sorting, `x` (2v) and `¬x` (2v+1) are adjacent.
    if c.windows(2).any(|w| w[1] == !w[0]) {
        return None;
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(d: i32) -> Lit {
        Lit::from_dimacs(d).unwrap()
    }

    fn solver_with_vars(n: usize) -> Solver {
        let mut s = Solver::new();
        for _ in 0..n {
            s.new_var();
        }
        s
    }

    /// Every attached clause has exactly its two first literals watched, in the
    /// lists of their negations, and nothing else is in the watch lists.
    fn assert_watch_invariant(s: &Solver) {
        let mut expected: Vec<(usize, CRef)> = Vec::new();
        for &cr in &s.clauses {
            let c = s.ca.lits(cr);
            expected.push(((!c[0]).index(), cr));
            expected.push(((!c[1]).index(), cr));
        }
        let mut actual: Vec<(usize, CRef)> = s
            .watches
            .iter()
            .enumerate()
            .flat_map(|(li, ws)| ws.iter().map(move |w| (li, w.cref)))
            .collect();
        expected.sort();
        actual.sort();
        assert_eq!(actual, expected);
    }

    #[test]
    fn normalise() {
        assert_eq!(normalise_clause(&[l(2), l(1), l(2)]), Some(vec![l(1), l(2)]));
        assert_eq!(normalise_clause(&[l(1), l(3), l(-1)]), None);
        assert_eq!(normalise_clause(&[]), Some(vec![]));
    }

    #[test]
    fn tautology_is_dropped() {
        let mut s = Solver::new();
        let x = s.new_var();
        assert!(s.add_clause(&[x.pos_lit(), x.neg_lit()]));
        assert_eq!(s.num_clauses(), 0);
        assert_eq!(s.solve(), SolveResult::Sat);
    }

    #[test]
    fn attach_follows_minisat_convention() {
        let mut s = solver_with_vars(3);
        assert!(s.add_clause(&[l(3), l(-1), l(2)]));
        let cr = s.clauses[0];
        // Sorted: x1'=¬x1 (index 1), x2 (2), x3 (4).
        assert_eq!(s.ca.lits(cr), &[l(-1), l(2), l(3)]);
        assert_eq!(s.watches[l(1).index()], vec![Watcher { cref: cr, blocker: l(2) }]);
        assert_eq!(s.watches[l(-2).index()], vec![Watcher { cref: cr, blocker: l(-1) }]);
        assert_watch_invariant(&s);
    }

    #[test]
    fn propagate_moves_watch_then_implies_then_conflicts() {
        let mut s = solver_with_vars(4);
        assert!(s.add_clause(&[l(1), l(2), l(3)]));
        assert!(s.add_clause(&[l(1), l(2), l(-3)]));
        let (a, b) = (s.clauses[0], s.clauses[1]);

        // ¬x1: both clauses move their watch from x1 to x3 / ¬x3.
        s.new_decision_level(false);
        s.unchecked_enqueue(l(-1), None);
        assert_eq!(s.propagate(), None);
        assert_eq!(s.ca.lits(a)[..2], [l(2), l(3)]);
        assert_eq!(s.ca.lits(b)[..2], [l(2), l(-3)]);
        assert_watch_invariant(&s);

        // ¬x2: clause a implies x3, which falsifies clause b.
        s.new_decision_level(false);
        s.unchecked_enqueue(l(-2), None);
        assert_eq!(s.propagate(), Some(b));
        assert_eq!(s.value(l(3)), LBool::True);
        assert_eq!(s.reason[2], Some(a));
        assert_eq!(s.level[2], 2);
        assert_eq!(s.qhead, s.trail.len());
        assert_watch_invariant(&s);

        // Backtracking leaves the watches alone and they stay valid.
        s.cancel_until(0);
        assert!(s.trail.is_empty());
        assert_eq!(s.qhead, 0);
        assert!(s.assigns.iter().all(|a| a.is_undef()));
        assert_watch_invariant(&s);
        assert_eq!(s.solve(), SolveResult::Sat);
    }

    #[test]
    fn add_clause_simplifies_at_level_0() {
        let mut s = solver_with_vars(3);
        assert!(s.add_clause(&[l(1)]));
        assert!(s.add_clause(&[l(1), l(2)])); // satisfied at level 0
        assert_eq!(s.num_clauses(), 0);
        assert!(s.add_clause(&[l(-1), l(2), l(3)])); // ¬x1 is false at level 0
        assert_eq!(s.num_clauses(), 1);
        assert_eq!(s.ca.lits(s.clauses[0]), &[l(2), l(3)]);
        assert!(s.add_clause(&[l(-1), l(-2)])); // becomes the unit ¬x2, which implies x3
        assert_eq!(s.value(l(3)), LBool::True);
        assert!(!s.add_clause(&[l(-1), l(-3)]));
        assert!(!s.okay());
        assert_eq!(s.stats().conflicts, 0, "level-0 conflicts in add_clause are not counted");
    }
}
