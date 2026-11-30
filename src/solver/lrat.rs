//! LRAT proof output ([`Solver::set_lrat`]; the format is described in
//! [`crate::proof`]).
//!
//! The state lives in an [`Lrat`] behind an `Option<Box<_>>` in the solver, so
//! that a solver without LRAT pays one branch per `propagate`, conflict, added
//! clause and removed clause, and nothing in the clause arena. With LRAT on, the
//! arena stores the ID of every clause in two words before its header
//! ([`ClauseAllocator::clause_ids`](crate::clause::ClauseAllocator::clause_ids)),
//! and the ID of the unit clause of every literal assigned at level 0 is kept
//! per variable.
//!
//! The hints of a clause derived by unit propagation (a learnt clause, a
//! clause strengthened by asymmetric branching) are found from the trail, not
//! from the steps of conflict analysis: starting from the conflict clause, every
//! false literal that is neither in the derived clause nor assigned at level 0
//! is resolved away through its reason, walking the trail backwards. Because the
//! derived clause cuts every path from the conflict back to the decisions
//! (minimisation keeps that property), the walk ends on the clause's literals
//! and on level-0 literals; the hints are then the units of those level-0
//! literals, the reasons in trail order, and the conflict clause, so each hint
//! is unit (or conflicting) when the checker reaches it. This is independent of
//! `ccmin_mode`: the literals minimisation removed are resolved away like the
//! others.

use std::io;

use super::{BranchHeuristic, CRef, LBool, Lit, ReductionPolicy, RestartPolicy, Solver, Var};
use crate::proof::LratSink;

/// `Lrat::mark` values.
const UNMARKED: u8 = 0;
/// The literal is in the derived clause: assumed false by the checker.
const IN_CLAUSE: u8 = 1;
/// The literal must be resolved away through its reason.
const NEEDED: u8 = 2;
/// Handled (resolved, or a level-0 literal whose unit is among the hints).
const DONE: u8 = 3;

/// The LRAT proof state of a solver.
pub(super) struct Lrat {
    pub(super) sink: Box<dyn LratSink + Send>,
    /// IDs `1..=reserved` belong to the input clauses.
    reserved: u64,
    /// The ID of the last input clause numbered so far.
    last_input: u64,
    /// The next ID of a derived clause (from `reserved + 1`).
    next_id: u64,
    /// `unit_id[v]`: the ID of the unit clause of `v`'s level-0 literal (0: none).
    unit_id: Vec<u64>,
    /// The level-0 trail entries before this index have their unit clause.
    trail_done: usize,
    /// The empty clause has been written.
    pub(super) empty_written: bool,
    // Scratch space for the hints.
    hints: Vec<u64>,
    reasons: Vec<u64>,
    mark: Vec<u8>,
    touched: Vec<u32>,
}

impl Lrat {
    fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn last_id(&self) -> u64 {
        self.next_id - 1
    }

    #[inline]
    fn unit(&self, v: Var) -> u64 {
        let id = self.unit_id.get(v.index()).copied().unwrap_or(0);
        debug_assert_ne!(id, 0, "LRAT: level-0 literal of {v} without a unit clause");
        id
    }

    fn set_unit(&mut self, v: Var, id: u64) {
        if self.unit_id.len() <= v.index() {
            self.unit_id.resize(v.index() + 1, 0);
        }
        self.unit_id[v.index()] = id;
    }

    /// Writes `lits` with the hints in `self.hints` under a new ID.
    fn add_with_hints(&mut self, lits: &[Lit]) -> u64 {
        let id = self.new_id();
        self.sink.add(id, lits, &self.hints);
        if lits.is_empty() {
            self.empty_written = true;
        }
        id
    }
}

impl<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy> Solver<B, R, D> {
    /// Writes an LRAT proof of this solver's work to `sink` (see
    /// [`crate::proof`]) instead of a DRAT proof. Not in MiniSat.
    ///
    /// The input clauses — those given to [`Solver::add_clause`] — are numbered
    /// 1, 2, … in the order of the calls (every call takes a number, also when
    /// the clause is dropped as satisfied or tautological, or comes after the
    /// solver became UNSAT), so that a proof written while loading a DIMACS
    /// file in order refers to the file's clauses. The clauses the solver
    /// derives are numbered from `num_input_clauses + 1`; give the number of
    /// clauses that will be added in all (more is allowed: the IDs only have to
    /// be distinct).
    ///
    /// The proof covers everything the solver does afterwards, as the DRAT
    /// proof does: an UNSAT answer of [`Solver::solve`] (or of a call whose
    /// assumptions did not matter) ends it with the empty clause; an UNSAT
    /// answer caused by the assumptions writes no empty clause. The selector
    /// clauses of [`Solver::add_clause_with_selector`] and
    /// [`Solver::release_selector`] (and so [`Solver::models`]) are written as
    /// RAT steps without hints, which `lrat-check` accepts because no clause
    /// contains the selector positively.
    ///
    /// The search is identical with and without LRAT (same answers and
    /// statistics). The clauses carry their ID in two extra arena words while
    /// LRAT is on.
    ///
    /// # Panics
    /// If a clause has been added already, or a DRAT sink is set
    /// ([`Solver::set_proof`]): a solver writes one proof. Later, if more than
    /// `num_input_clauses` clauses are added, and wherever a DRAT proof panics
    /// too (an eliminated variable used again, see [`Solver::is_eliminated`]).
    ///
    /// ```
    /// use oxisat::{LratFormat, LratWriter, SolveResult, Solver};
    /// let mut s = Solver::new();
    /// let (a, b) = (s.new_var(), s.new_var());
    /// let clauses = [[a.pos_lit(), b.pos_lit()], [a.pos_lit(), b.neg_lit()], [a.neg_lit(), b.pos_lit()], [a.neg_lit(), b.neg_lit()]];
    /// s.set_lrat(Box::new(LratWriter::new(std::io::sink(), LratFormat::Text)), clauses.len() as u64);
    /// for c in &clauses {
    ///     s.add_clause(c);
    /// }
    /// assert_eq!(s.solve(), SolveResult::Unsat);
    /// s.flush_lrat().unwrap();
    /// ```
    pub fn set_lrat(&mut self, sink: Box<dyn LratSink + Send>, num_input_clauses: u64) {
        assert!(
            self.proof.0.is_none(),
            "set_lrat: a DRAT proof is set already (DRAT and LRAT cannot be combined)"
        );
        assert!(
            self.added_clauses == 0 && self.ca.len_words() == 0 && self.trail.is_empty() && self.ok,
            "set_lrat must be called before the first clause is added"
        );
        self.ca.clause_ids = true;
        self.lrat.0 = Some(Box::new(Lrat {
            sink,
            reserved: num_input_clauses,
            last_input: 0,
            next_id: num_input_clauses + 1,
            unit_id: vec![0; self.num_vars()],
            trail_done: 0,
            empty_written: false,
            hints: Vec::new(),
            reasons: Vec::new(),
            mark: Vec::new(),
            touched: Vec::new(),
        }));
    }

    /// Whether an LRAT sink is set.
    pub fn has_lrat(&self) -> bool {
        self.lrat.0.is_some()
    }

    /// Flushes the LRAT sink and reports the first write error since it was
    /// set. `Ok(())` without a sink. [`Solver::solve`] flushes on return too,
    /// but ignores the result, which is kept for this call.
    pub fn flush_lrat(&mut self) -> io::Result<()> {
        match self.lrat.0.as_mut() {
            Some(l) => l.sink.flush(),
            None => Ok(()),
        }
    }

    /// Removes and returns the LRAT sink (not flushed). The solver writes no
    /// proof afterwards.
    pub fn take_lrat(&mut self) -> Option<Box<dyn LratSink + Send>> {
        self.lrat.0.take().map(|l| l.sink)
    }

    // -----------------------------------------------------------------
    // Hooks called from the solver (only with LRAT on)

    #[inline]
    fn lrat_ref(&self) -> &Lrat {
        self.lrat.0.as_deref().expect("LRAT state")
    }

    #[inline]
    fn lrat_mut(&mut self) -> &mut Lrat {
        self.lrat.0.as_deref_mut().expect("LRAT state")
    }

    /// The ID of the next input clause.
    pub(super) fn lrat_input_id(&mut self) -> u64 {
        let l = self.lrat_mut();
        l.last_input += 1;
        assert!(
            l.last_input <= l.reserved,
            "LRAT: more input clauses than the {} given to set_lrat",
            l.reserved
        );
        l.last_input
    }

    /// The ID of the unit clause of `v`'s level-0 literal.
    pub(super) fn lrat_unit(&self, v: Var) -> u64 {
        self.lrat_ref().unit(v)
    }

    /// Records `id` as the unit clause of `v` (assigned at level 0).
    pub(super) fn lrat_set_unit(&mut self, v: Var, id: u64) {
        self.lrat_mut().set_unit(v, id);
    }

    /// Writes the clause `lits` with `hints` under a new ID and returns it.
    pub(super) fn lrat_add_lemma(&mut self, lits: &[Lit], hints: &[u64]) -> u64 {
        let l = self.lrat_mut();
        l.hints.clear();
        l.hints.extend_from_slice(hints);
        l.add_with_hints(lits)
    }

    /// Deletes the clause `id`.
    pub(super) fn lrat_delete(&mut self, id: u64) {
        let l = self.lrat_mut();
        let last = l.last_id();
        l.sink.delete(last, &[id]);
    }

    /// The LRAT part of `add_clause_core`: `lits` as given, `ps` as it will be
    /// stored (sorted, without repeats and level-0 false literals). Returns the
    /// ID of the stored form: a given clause kept as it is keeps its ID
    /// (`hints[0]`); otherwise the stored form is written as a new clause, with
    /// the units of the removed false literals and then `hints`, and a given
    /// original is deleted (unless the stored form is empty).
    pub(super) fn lrat_add_clause(&mut self, lits: &[Lit], ps: &[Lit], derived: bool, dropped_false: bool, hints: &[u64]) -> u64 {
        if !derived && !dropped_false && ps.len() == lits.len() && !ps.is_empty() {
            return hints[0];
        }
        let mut l = self.lrat.0.take().expect("LRAT state");
        l.hints.clear();
        if dropped_false {
            for &q in lits {
                if self.value(q) == LBool::False {
                    let u = l.unit(q.var());
                    if !l.hints.contains(&u) {
                        l.hints.push(u);
                    }
                }
            }
        }
        l.hints.extend_from_slice(hints);
        let id = l.add_with_hints(ps);
        if !derived && !ps.is_empty() {
            let last = l.last_id();
            l.sink.delete(last, &hints[..1]);
        }
        self.lrat.0 = Some(l);
        id
    }

    /// After a `propagate` at decision level 0: writes the unit clause of every
    /// new level-0 literal implied by a clause (the units of the reason's other
    /// literals, then the reason), and, on a conflict, the empty clause (the
    /// units of the conflict clause's literals, then the clause).
    #[cold]
    #[inline(never)]
    pub(super) fn lrat_level0(&mut self, confl: Option<CRef>) {
        let mut l = self.lrat.0.take().expect("LRAT state");
        while l.trail_done < self.trail.len() {
            let p = self.trail[l.trail_done];
            debug_assert_eq!(self.level[p.var().index()], 0);
            if let Some(r) = self.reason[p.var().index()].get() {
                l.hints.clear();
                let c = self.ca.lits(r);
                debug_assert_eq!(c[0], p);
                for &q in &c[1..] {
                    let u = l.unit(q.var());
                    l.hints.push(u);
                }
                l.hints.push(self.ca.id(r));
                let id = l.add_with_hints(&[p]);
                l.set_unit(p.var(), id);
            } else {
                debug_assert_ne!(
                    l.unit_id.get(p.var().index()).copied().unwrap_or(0),
                    0,
                    "LRAT: level-0 unit {p} without an ID"
                );
            }
            l.trail_done += 1;
        }
        if let Some(c) = confl
            && !l.empty_written
        {
            l.hints.clear();
            for &q in self.ca.lits(c) {
                let u = l.unit(q.var());
                l.hints.push(u);
            }
            l.hints.push(self.ca.id(c));
            l.add_with_hints(&[]);
        }
        self.lrat.0 = Some(l);
    }

    /// The learnt clause `learnt` (from the conflict `confl`, before
    /// backjumping) with its hints; returns its ID.
    #[cold]
    #[inline(never)]
    pub(super) fn lrat_learnt(&mut self, confl: CRef, learnt: &[Lit]) -> u64 {
        let mut l = self.lrat.0.take().expect("LRAT state");
        self.lrat_chain(&mut l, confl, learnt);
        let id = l.add_with_hints(learnt);
        self.lrat.0 = Some(l);
        id
    }

    /// The hints showing, by unit propagation, that the literals of `clause`
    /// (all false now) cannot all be false: the conflict `confl` is reached
    /// from them (see the module documentation).
    pub(super) fn lrat_hints_for(&mut self, confl: CRef, clause: &[Lit]) -> Vec<u64> {
        let mut l = self.lrat.0.take().expect("LRAT state");
        self.lrat_chain(&mut l, confl, clause);
        let hints = l.hints.clone();
        self.lrat.0 = Some(l);
        hints
    }

    /// Fills `l.hints` with the chain for `clause` and `confl` (see
    /// [`Solver::lrat_hints_for`]).
    fn lrat_chain(&self, l: &mut Lrat, confl: CRef, clause: &[Lit]) {
        if l.mark.len() < self.num_vars() {
            l.mark.resize(self.num_vars(), UNMARKED);
        }
        l.hints.clear();
        l.reasons.clear();
        l.touched.clear();
        for &q in clause {
            let v = q.var().index();
            debug_assert_eq!(self.value(q), LBool::False);
            if l.mark[v] == UNMARKED {
                l.mark[v] = IN_CLAUSE;
                l.touched.push(v as u32);
            }
        }
        let mut pending = 0usize;
        let visit = |l: &mut Lrat, q: Lit, pending: &mut usize| {
            let v = q.var().index();
            if l.mark[v] != UNMARKED {
                return;
            }
            l.touched.push(v as u32);
            if self.level[v] == 0 {
                l.mark[v] = DONE;
                let u = l.unit(q.var());
                l.hints.push(u);
            } else {
                l.mark[v] = NEEDED;
                *pending += 1;
            }
        };
        for &q in self.ca.lits(confl) {
            visit(l, q, &mut pending);
        }
        let mut i = self.trail.len();
        while pending > 0 {
            i -= 1;
            let p = self.trail[i];
            let v = p.var().index();
            if l.mark[v] != NEEDED {
                continue;
            }
            l.mark[v] = DONE;
            pending -= 1;
            let r = self.reason[v]
                .get()
                .expect("LRAT: a literal outside the derived clause was assumed (a decision)");
            l.reasons.push(self.ca.id(r));
            for &q in &self.ca.lits(r)[1..] {
                visit(l, q, &mut pending);
            }
        }
        // Units first (any order), then the reasons in trail order, then the conflict.
        let Lrat { hints, reasons, .. } = l;
        hints.extend(reasons.iter().rev());
        hints.push(self.ca.id(confl));
        for &v in &l.touched {
            l.mark[v as usize] = UNMARKED;
        }
    }
}
