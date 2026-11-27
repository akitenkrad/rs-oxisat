//! The solver API, shaped like MiniSat 2.2's `Solver` so that later phases can
//! replace the internals without changing callers.
//!
//! Phase 3 engine:
//! - clauses live in a flat arena ([`ClauseAllocator`]);
//! - unit propagation uses two watched literals with blockers, a faithful port of
//!   MiniSat 2.2's `Solver::propagate`;
//! - assignments are kept on a trail split into decision levels (`trail_lim`);
//! - search is CDCL: every conflict is analysed into a first-UIP learnt clause
//!   (a port of MiniSat 2.2's `Solver::analyze` without clause minimisation), the
//!   solver backjumps non-chronologically to the clause's asserting level, and the
//!   learnt clause is stored and asserts its UIP literal.
//!
//! Not yet: VSIDS (branching is still the lowest-index unassigned variable, `false`
//! first, MiniSat's default polarity), restarts, phase saving, learnt-clause
//! minimisation and learnt-clause deletion. Learnt clauses are kept forever.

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
    /// Number of branching decisions. In [`crate::reference`] a flipped (second)
    /// branch is not a decision; [`Solver`] has no flipped branches (a literal
    /// asserted by a learnt clause is an implication, not a decision).
    pub decisions: u64,
    /// Unit-propagation work.
    ///
    /// - [`Solver`]: as MiniSat, the number of literals dequeued from the trail by
    ///   `propagate`. This includes decision literals, literals asserted by learnt
    ///   clauses and level-0 units,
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
    /// [`Solver`] only: number of learnt clauses produced by conflict analysis,
    /// **including** learnt units (which are not stored in the clause database but
    /// assigned at level 0). Learnt clauses are never deleted in this phase, so this
    /// is also the number of learnt clauses kept. Always 0 for [`crate::reference`].
    pub learnts: u64,
    /// [`Solver`] only: total number of literals over all learnt clauses, units
    /// included (MiniSat's `tot_literals`; without minimisation, MiniSat's
    /// `max_literals` would be the same). Always 0 for [`crate::reference`].
    pub learnt_literals: u64,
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
    /// Learnt clauses (size ≥ 2) attached to the watch lists. Never deleted in this phase.
    learnts: Vec<CRef>,
    /// Learnt unit clauses, in the order they were learnt. They are assigned at
    /// level 0 and not stored in the arena; kept so that [`Solver::learnt_clauses`]
    /// can report them.
    learnt_units: Vec<Lit>,
    /// Indexed by `Lit::index()`; see the convention above.
    watches: Vec<Vec<Watcher>>,

    // Assignment state.
    /// Current value of each variable.
    assigns: Vec<LBool>,
    /// Decision level at which each assigned variable was assigned.
    level: Vec<u32>,
    /// The clause that implied each variable (`None` for decisions and level-0 units).
    ///
    /// Invariant used by [`Solver::analyze`]: if `reason[v] == Some(cr)` then
    /// `ca.lits(cr)[0]` is the literal of `v` that was implied. `propagate` enqueues
    /// `c[0]` only, and `search` enqueues `learnt[0]` with the learnt clause as reason.
    /// While `v` stays assigned nothing moves that literal: `propagate` only swaps
    /// `c[0]` and `c[1]` when `c[0]` is the literal just made false, which cannot be
    /// the (true) implied literal.
    reason: Vec<Option<CRef>>,
    /// Assigned literals in assignment order.
    trail: Vec<Lit>,
    /// `trail_lim[d]` is the trail length when decision level `d + 1` began.
    trail_lim: Vec<usize>,
    /// Head of the propagation queue: `trail[qhead..]` are not yet propagated.
    qhead: usize,

    // Conflict analysis.
    /// Per-variable mark used by `analyze`; all `false` between calls.
    seen: Vec<bool>,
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
            learnts: Vec::new(),
            learnt_units: Vec::new(),
            watches: Vec::new(),
            assigns: Vec::new(),
            level: Vec::new(),
            reason: Vec::new(),
            trail: Vec::new(),
            trail_lim: Vec::new(),
            qhead: 0,
            seen: Vec::new(),
        }
    }

    /// Creates a fresh variable.
    pub fn new_var(&mut self) -> Var {
        let v = Var(u32::try_from(self.assigns.len()).expect("too many variables"));
        assert!(v.0 < u32::MAX / 2, "too many variables");
        self.assigns.push(LBool::Undef);
        self.level.push(0);
        self.reason.push(None);
        self.seen.push(false);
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

    /// Number of stored learnt clauses of size ≥ 2 (MiniSat's `nLearnts()`).
    /// Learnt units are not stored as clauses; see [`Solver::learnt_clauses`].
    pub fn num_learnts(&self) -> usize {
        self.learnts.len()
    }

    /// Every clause learnt so far, read-only: first the stored learnt clauses
    /// (size ≥ 2, in learning order), then the learnt units (as one-literal slices,
    /// in learning order). The literal order inside a stored clause is whatever
    /// propagation has left it in.
    pub fn learnt_clauses(&self) -> impl Iterator<Item = &[Lit]> + '_ {
        self.learnts
            .iter()
            .map(|&cr| self.ca.lits(cr))
            .chain(self.learnt_units.iter().map(std::slice::from_ref))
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

    fn new_decision_level(&mut self) {
        self.trail_lim.push(self.trail.len());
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

    /// First-UIP conflict analysis: a line-by-line port of MiniSat 2.2's
    /// `Solver::analyze` without the clause-minimisation (`ccmin`) step.
    ///
    /// Returns the learnt clause and the backjump level. `learnt[0]` is the
    /// asserting literal (the negation of the first UIP), the only literal at the
    /// current decision level. If the clause has two or more literals, `learnt[1]`
    /// has the highest decision level among `learnt[1..]` and that level is the
    /// backjump level, so that after `cancel_until` the clause can be watched on
    /// `learnt[0]` (unassigned) and `learnt[1]` (the last literal to become
    /// unassigned on a later backjump). A unit clause backjumps to level 0.
    ///
    /// Relies on the invariant documented on `reason`: the implied literal of a
    /// reason clause is at position 0, so it is skipped (`j` starts at 1) once `p`
    /// is defined.
    fn analyze(&mut self, confl: CRef) -> (Vec<Lit>, usize) {
        let current = self.decision_level();
        debug_assert!(current > 0);
        let mut path_c = 0usize;
        let mut p: Option<Lit> = None;
        let mut out_learnt: Vec<Lit> = vec![Lit(0)]; // (leave room for the asserting literal)
        let mut index = self.trail.len();
        let mut confl = Some(confl);

        loop {
            let cr = confl.expect("analyze: a literal at the current level other than the UIP has no reason");
            let c = self.ca.lits(cr);
            debug_assert!(p.is_none_or(|p| c[0] == p), "reason clause must have its implied literal at c[0]");
            let start = if p.is_none() { 0 } else { 1 };
            for &q in &c[start..] {
                let v = q.var().index();
                if !self.seen[v] && self.level[v] > 0 {
                    self.seen[v] = true;
                    if self.level[v] as usize >= current {
                        path_c += 1;
                    } else {
                        out_learnt.push(q);
                    }
                }
            }

            // Select the next literal to look at.
            loop {
                index -= 1;
                if self.seen[self.trail[index].var().index()] {
                    break;
                }
            }
            let lit = self.trail[index];
            p = Some(lit);
            confl = self.reason[lit.var().index()];
            self.seen[lit.var().index()] = false;
            path_c -= 1;
            if path_c == 0 {
                break;
            }
        }
        out_learnt[0] = !p.expect("analyze visits at least one literal");

        // Find the correct backtrack level.
        let bt_level = if out_learnt.len() == 1 {
            0
        } else {
            let mut max_i = 1;
            for i in 2..out_learnt.len() {
                if self.level[out_learnt[i].var().index()] > self.level[out_learnt[max_i].var().index()] {
                    max_i = i;
                }
            }
            // Swap-in this literal at index 1.
            out_learnt.swap(1, max_i);
            self.level[out_learnt[1].var().index()] as usize
        };

        // `analyze_toclear`: without minimisation it is `out_learnt` itself.
        for l in &out_learnt {
            self.seen[l.var().index()] = false;
        }
        debug_assert!(self.seen.iter().all(|&b| !b));

        debug_assert!(
            out_learnt.iter().all(|&l| self.value(l) == LBool::False),
            "learnt clause must be falsified"
        );
        debug_assert_eq!(
            out_learnt.iter().filter(|l| self.level[l.var().index()] as usize == current).count(),
            1,
            "exactly one literal at the current level"
        );
        debug_assert_eq!(self.level[out_learnt[0].var().index()] as usize, current);
        debug_assert!(bt_level < current);

        (out_learnt, bt_level)
    }

    /// CDCL search: MiniSat 2.2's `Solver::search` loop without restarts,
    /// learnt-clause reduction or top-level simplification. Leaves the trail in
    /// place (the caller cancels to level 0); fills `model` on SAT.
    fn search(&mut self) -> SolveResult {
        debug_assert_eq!(self.decision_level(), 0);
        loop {
            if let Some(confl) = self.propagate() {
                // CONFLICT
                self.stats.conflicts += 1;
                if self.decision_level() == 0 {
                    return SolveResult::Unsat;
                }
                let (learnt, bt_level) = self.analyze(confl);
                self.cancel_until(bt_level);
                self.stats.learnts += 1;
                self.stats.learnt_literals += learnt.len() as u64;
                if learnt.len() == 1 {
                    self.learnt_units.push(learnt[0]);
                    self.unchecked_enqueue(learnt[0], None);
                } else {
                    let cr = self.ca.alloc(&learnt, true);
                    self.learnts.push(cr);
                    self.attach_clause(cr);
                    self.unchecked_enqueue(learnt[0], Some(cr));
                }
            } else {
                // NO CONFLICT: lowest-index unassigned variable, `false` first.
                match self.assigns.iter().position(|a| a.is_undef()) {
                    None => {
                        // Model found.
                        self.model.clone_from(&self.assigns);
                        return SolveResult::Sat;
                    }
                    Some(v) => {
                        self.stats.decisions += 1;
                        self.new_decision_level();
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
        for &cr in s.clauses.iter().chain(&s.learnts) {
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
        s.new_decision_level();
        s.unchecked_enqueue(l(-1), None);
        assert_eq!(s.propagate(), None);
        assert_eq!(s.ca.lits(a)[..2], [l(2), l(3)]);
        assert_eq!(s.ca.lits(b)[..2], [l(2), l(-3)]);
        assert_watch_invariant(&s);

        // ¬x2: clause a implies x3, which falsifies clause b.
        s.new_decision_level();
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

    /// A hand-built implication graph with a known first UIP.
    ///
    /// Level 1: decide ¬x1. Level 2: decide ¬x2; then
    /// (x1 ∨ x2 ∨ x3) implies x3, (¬x3 ∨ x4) implies x4, (¬x3 ∨ x5) implies x5,
    /// and (¬x4 ∨ ¬x5 ∨ x1) is falsified. x3 dominates the conflict at level 2,
    /// so the 1UIP clause is (¬x3 ∨ x1), asserting ¬x3 after a backjump to level 1.
    #[test]
    fn analyze_finds_first_uip_and_swaps_highest_level_to_position_1() {
        let mut s = solver_with_vars(6);
        assert!(s.add_clause(&[l(1), l(2), l(3)]));
        assert!(s.add_clause(&[l(-3), l(4)]));
        assert!(s.add_clause(&[l(-3), l(5)]));
        assert!(s.add_clause(&[l(-4), l(-5), l(1)]));
        s.new_decision_level();
        s.unchecked_enqueue(l(-1), None);
        assert_eq!(s.propagate(), None);
        s.new_decision_level();
        s.unchecked_enqueue(l(-2), None);
        let confl = s.propagate().expect("conflict");
        let (learnt, bt) = s.analyze(confl);
        assert_eq!(learnt, vec![l(-3), l(1)]);
        assert_eq!(bt, 1);
        assert!(s.seen.iter().all(|&b| !b), "seen is cleared");

        // Literals from two lower levels: the highest one (level 2) must end up at
        // position 1 and give the backjump level. Level 1: ¬x2, level 2: ¬x3,
        // level 3: ¬x1, which implies x5 and falsifies (x1 ∨ x2 ∨ x3 ∨ ¬x5). The
        // decision ¬x1 is the UIP, so the learnt clause is (x1 ∨ x2 ∨ x3).
        let mut s = solver_with_vars(6);
        assert!(s.add_clause(&[l(1), l(2), l(3), l(5)]));
        assert!(s.add_clause(&[l(1), l(2), l(3), l(-5)]));
        for d in [-2, -3, -1] {
            assert_eq!(s.propagate(), None);
            s.new_decision_level();
            s.unchecked_enqueue(l(d), None);
        }
        let confl = s.propagate().expect("conflict");
        let (learnt, bt) = s.analyze(confl);
        assert_eq!(learnt.len(), 3);
        assert_eq!(learnt[0], l(1));
        assert_eq!(learnt[1], l(3), "the level-2 literal is at position 1");
        assert_eq!(learnt[2], l(2));
        assert_eq!(bt, 2);
    }

    #[test]
    fn learnt_clauses_are_attached_and_reported() {
        // Pigeonhole 3 -> 2 is UNSAT and needs learning to finish.
        let mut s = solver_with_vars(6);
        let p = |i: i32, h: i32| i * 2 + h + 1; // pigeon i in hole h
        for i in 0..3 {
            assert!(s.add_clause(&[l(p(i, 0)), l(p(i, 1))]));
        }
        for h in 0..2 {
            for i in 0..3 {
                for k in i + 1..3 {
                    assert!(s.add_clause(&[l(-p(i, h)), l(-p(k, h))]));
                }
            }
        }
        assert_eq!(s.solve(), SolveResult::Unsat);
        assert!(s.stats().learnts > 0);
        assert_eq!(s.learnt_clauses().count() as u64, s.stats().learnts);
        assert_eq!(s.learnt_clauses().map(|c| c.len() as u64).sum::<u64>(), s.stats().learnt_literals);
        assert!(s.learnt_clauses().all(|c| !c.is_empty()));
        assert!(s.learnts.iter().all(|&cr| s.ca.learnt(cr)));
        assert_watch_invariant(&s);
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
