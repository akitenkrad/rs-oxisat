//! The preprocessor: a port of MiniSat 2.2's `simp/SimpSolver.cc` (variable
//! elimination by clause distribution, backward subsumption and self-subsuming
//! resolution, the SatELite algorithm), switched on per solver with
//! [`Solver::enable_preprocessing`].
//!
//! The state lives in a [`Simp`] behind an `Option<Box<_>>` in the solver, so a
//! solver without the preprocessor carries one pointer and searches exactly as
//! before. Each function below names the MiniSat function it ports; the order
//! of every loop, queue and heap operation is MiniSat's, so that `oxisat -pre`
//! eliminates the same variables and then searches as the C++ `simp` binary.
//!
//! One extension is not in MiniSat: an eliminated variable that is used again
//! (in a clause, an assumption, a projection, [`Solver::freeze`]) is brought
//! back ("revived"), with the clauses removed when it was eliminated; MiniSat
//! asserts instead.

use std::collections::VecDeque;

use super::{BranchHeuristic, CRef, ClauseAllocator, LBool, Lit, ReductionPolicy, RestartPolicy, SolveResult, Solver, Var, lit_value};
use crate::clause::calc_abstraction;

/// The options of the preprocessor, with MiniSat 2.2's `SimpSolver` defaults
/// (and the same command-line names, in parentheses).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimpOptions {
    /// Perform variable elimination (`-elim`, default true).
    pub use_elim: bool,
    /// Shrink clauses by asymmetric branching (`-asymm`, default false).
    pub use_asymm: bool,
    /// Check whether a clause is already implied before adding it (`-rcheck`,
    /// default false; costly). Applies to every clause added afterwards.
    pub use_rcheck: bool,
    /// Allow an elimination step to grow the clause count by this many clauses
    /// (`-grow`, default 0).
    pub grow: i32,
    /// Do not eliminate a variable if a resolvent would be longer than this;
    /// -1 means no limit (`-cl-lim`, default 20).
    pub clause_lim: i32,
    /// Do not check subsumption against a clause larger than this; -1 means no
    /// limit (`-sub-lim`, default 1000).
    pub subsumption_lim: i32,
    /// The fraction of wasted arena words that triggers a garbage collection
    /// during preprocessing (`-simp-gc-frac`, default 0.5).
    pub simp_garbage_frac: f64,
}

impl Default for SimpOptions {
    fn default() -> Self {
        SimpOptions {
            use_elim: true,
            use_asymm: false,
            use_rcheck: false,
            grow: 0,
            clause_lim: 20,
            subsumption_lim: 1000,
            simp_garbage_frac: 0.5,
        }
    }
}

/// Statistics of the preprocessor ([`Solver::simp_stats`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimpStats {
    /// Variables eliminated (MiniSat's `eliminated_vars`; a variable eliminated,
    /// revived and eliminated again counts twice).
    pub eliminated_vars: u64,
    /// Eliminated variables brought back (not in MiniSat).
    pub revived_vars: u64,
    /// Variables currently eliminated.
    pub eliminated_now: u64,
    /// Resolvents computed or sized (MiniSat's `merges`).
    pub merges: u64,
    /// Literals removed by asymmetric branching (MiniSat's `asymm_lits`).
    pub asymm_lits: u64,
    /// Size of MiniSat's `elimclauses` (the clauses kept to extend models), in
    /// 32-bit words. MiniSat prints it in megabytes as "Eliminated clauses".
    pub elimclauses_words: u64,
}

impl SimpStats {
    /// The statistics as a JSON object, one member per field, in declaration
    /// order (as [`Stats::to_json`](crate::Stats::to_json)).
    ///
    /// ```
    /// let json = oxisat::SimpStats::default().to_json();
    /// assert!(json.starts_with("{\"eliminated_vars\":0,") && json.ends_with("\"elimclauses_words\":0}"));
    /// ```
    pub fn to_json(&self) -> String {
        let SimpStats {
            eliminated_vars,
            revived_vars,
            eliminated_now,
            merges,
            asymm_lits,
            elimclauses_words,
        } = *self;
        let fields: [(&str, u64); 6] = [
            ("eliminated_vars", eliminated_vars),
            ("revived_vars", revived_vars),
            ("eliminated_now", eliminated_now),
            ("merges", merges),
            ("asymm_lits", asymm_lits),
            ("elimclauses_words", elimclauses_words),
        ];
        let members: Vec<String> = fields.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
        format!("{{{}}}", members.join(","))
    }
}

/// MiniSat's `bwdsub_tmpunit`: the one-literal clause through which backward
/// subsumption treats a level-0 assignment. Kept out of the arena (MiniSat
/// allocates it there); this reference stands for it in the subsumption queue.
const TMPUNIT: CRef = CRef(u32::MAX - 1);

/// When the preprocessor stops early (MiniSat checks `asynch_interrupt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StopCheck {
    /// Never ([`Solver::solve`] and [`Solver::solve_with`] ignore the limits).
    Never,
    /// When the interrupt flag is raised ([`Solver::eliminate`]).
    Interrupt,
    /// When a limit of [`Solver::solve_limited`] is reached.
    Budget,
}

/// The result of MiniSat's `Clause::subsumes`.
enum Subsumes {
    /// `c` subsumes `d` (`lit_Undef`).
    Yes,
    /// `c` subsumes `d` but for one literal `l` of `c` whose negation is in `d`:
    /// `¬l` can be removed from `d` (self-subsuming resolution).
    Strengthen(Lit),
    /// Neither (`lit_Error`).
    No,
}

/// MiniSat's `Heap<ElimLt>`: a binary min-heap of variables ordered by the
/// elimination cost `n_occ[x] * n_occ[¬x]`, with the index arithmetic and the
/// percolation loops of `mtl/Heap.h` (so that ties break as in C++).
#[derive(Clone, Debug, Default)]
struct ElimHeap {
    heap: Vec<u32>,
    /// Position of each variable in `heap`, `u32::MAX` if absent.
    indices: Vec<u32>,
}

#[inline]
fn elim_cost(n_occ: &[i32], v: u32) -> u64 {
    n_occ[2 * v as usize] as u64 * n_occ[2 * v as usize + 1] as u64
}

#[inline]
fn elim_lt(n_occ: &[i32], x: u32, y: u32) -> bool {
    elim_cost(n_occ, x) < elim_cost(n_occ, y)
}

impl ElimHeap {
    fn percolate_up(&mut self, n_occ: &[i32], mut i: usize) {
        let x = self.heap[i];
        while i != 0 {
            let p = (i - 1) >> 1;
            if !elim_lt(n_occ, x, self.heap[p]) {
                break;
            }
            self.heap[i] = self.heap[p];
            self.indices[self.heap[p] as usize] = i as u32;
            i = p;
        }
        self.heap[i] = x;
        self.indices[x as usize] = i as u32;
    }

    fn percolate_down(&mut self, n_occ: &[i32], mut i: usize) {
        let x = self.heap[i];
        let n = self.heap.len();
        while i * 2 + 1 < n {
            let (l, r) = (i * 2 + 1, (i + 1) * 2);
            let child = if r < n && elim_lt(n_occ, self.heap[r], self.heap[l]) { r } else { l };
            if !elim_lt(n_occ, self.heap[child], x) {
                break;
            }
            self.heap[i] = self.heap[child];
            self.indices[self.heap[i] as usize] = i as u32;
            i = child;
        }
        self.heap[i] = x;
        self.indices[x as usize] = i as u32;
    }

    fn len(&self) -> usize {
        self.heap.len()
    }

    fn in_heap(&self, v: u32) -> bool {
        self.indices.get(v as usize).is_some_and(|&i| i != u32::MAX)
    }

    fn insert(&mut self, n_occ: &[i32], v: u32) {
        if self.indices.len() < v as usize + 1 {
            self.indices.resize(v as usize + 1, u32::MAX);
        }
        debug_assert!(!self.in_heap(v));
        self.indices[v as usize] = self.heap.len() as u32;
        self.heap.push(v);
        self.percolate_up(n_occ, self.heap.len() - 1);
    }

    /// MiniSat's `increase`: the cost of `v` grew.
    fn increase(&mut self, n_occ: &[i32], v: u32) {
        let i = self.indices[v as usize] as usize;
        self.percolate_down(n_occ, i);
    }

    /// MiniSat's `update`: insert, or restore the order after any change.
    fn update(&mut self, n_occ: &[i32], v: u32) {
        if !self.in_heap(v) {
            self.insert(n_occ, v);
        } else {
            let i = self.indices[v as usize] as usize;
            self.percolate_up(n_occ, i);
            let i = self.indices[v as usize] as usize;
            self.percolate_down(n_occ, i);
        }
    }

    fn remove_min(&mut self, n_occ: &[i32]) -> u32 {
        let x = self.heap[0];
        let last = *self.heap.last().expect("remove_min on an empty heap");
        self.heap[0] = last;
        self.indices[last as usize] = 0;
        self.indices[x as usize] = u32::MAX;
        self.heap.pop();
        if self.heap.len() > 1 {
            self.percolate_down(n_occ, 0);
        }
        x
    }

    fn clear(&mut self) {
        for &x in &self.heap {
            self.indices[x as usize] = u32::MAX;
        }
        self.heap.clear();
    }
}

/// The preprocessor's state (MiniSat's `SimpSolver` members).
#[derive(Clone, Debug)]
pub(super) struct Simp {
    opts: SimpOptions,
    stats: SimpStats,
    /// MiniSat's `use_simplification`: off after `eliminate(true)`, which frees
    /// the occurrence lists; `frozen`, `eliminated` and `elimclauses` stay.
    pub(super) use_simplification: bool,
    /// MiniSat's `elimclauses`: for each eliminated variable, in elimination
    /// order, the clauses of its smaller side (its literal first, then the
    /// length) followed by the unit of its default value.
    elimclauses: Vec<u32>,
    /// The eliminated variables in elimination order, and the number of words
    /// each one's group takes in `elimclauses` (for revival).
    elim_order: Vec<Var>,
    group_len: Vec<u32>,
    /// All the clauses removed when each variable was eliminated (both sides;
    /// not in MiniSat, which cannot revive a variable).
    saved: Vec<Vec<Vec<Lit>>>,
    touched: Vec<bool>,
    /// MiniSat's `occurs`: the problem clauses of each variable, with lazy
    /// deletion as in `OccLists` (`occ_dirty`, `occ_dirties`).
    occurs: Vec<Vec<CRef>>,
    occ_dirty: Vec<bool>,
    occ_dirties: Vec<Var>,
    /// Occurrences of each literal (by `Lit::index`).
    n_occ: Vec<i32>,
    elim_heap: ElimHeap,
    subsumption_queue: VecDeque<CRef>,
    frozen: Vec<bool>,
    eliminated: Vec<bool>,
    bwdsub_assigns: usize,
    n_touched: usize,
    /// The literal of [`TMPUNIT`].
    tmpunit: Lit,
    /// MiniSat's `do_simp` / `turn_off_simp` arguments of `solve`.
    pub(super) do_simp: bool,
    pub(super) turn_off_simp: bool,
    stop: StopCheck,
}

impl Simp {
    /// MiniSat's `updateElimHeap`.
    fn update_elim_heap(&mut self, assigns: &[LBool], v: Var) {
        debug_assert!(self.use_simplification);
        let x = v.0;
        if self.elim_heap.in_heap(x) || (!self.frozen[v.index()] && !self.eliminated[v.index()] && assigns[v.index()].is_undef()) {
            self.elim_heap.update(&self.n_occ, x);
        }
    }

    /// `OccLists::smudge`.
    fn occ_smudge(&mut self, v: Var) {
        if !self.occ_dirty[v.index()] {
            self.occ_dirty[v.index()] = true;
            self.occ_dirties.push(v);
        }
    }

    /// `OccLists::clean` (drops the deleted clauses, keeping the order).
    fn occ_clean(&mut self, ca: &ClauseAllocator, v: Var) {
        self.occurs[v.index()].retain(|&cr| !ca.deleted(cr));
        self.occ_dirty[v.index()] = false;
    }

    /// `OccLists::lookup`: cleans the list if dirty.
    fn occ_lookup(&mut self, ca: &ClauseAllocator, v: Var) {
        if self.occ_dirty[v.index()] {
            self.occ_clean(ca, v);
        }
    }

    /// `OccLists::cleanAll`.
    fn occ_clean_all(&mut self, ca: &ClauseAllocator) {
        for i in 0..self.occ_dirties.len() {
            let v = self.occ_dirties[i];
            if self.occ_dirty[v.index()] {
                self.occ_clean(ca, v);
            }
        }
        self.occ_dirties.clear();
    }

    fn eliminated_now(&self) -> u64 {
        self.elim_order.len() as u64
    }
}

/// MiniSat's `merge(_ps, _qs, v, out_clause)`: the resolvent of two clauses on
/// `v` into `out`, or `false` if it is a tautology.
fn merge_into(ps0: &[Lit], qs0: &[Lit], v: Var, out: &mut Vec<Lit>) -> bool {
    out.clear();
    let ps_smallest = ps0.len() < qs0.len();
    let (ps, qs) = if ps_smallest { (qs0, ps0) } else { (ps0, qs0) };
    'next: for &q in qs {
        if q.var() != v {
            for &p in ps {
                if p.var() == q.var() {
                    if p == !q {
                        return false;
                    }
                    continue 'next;
                }
            }
            out.push(q);
        }
    }
    for &p in ps {
        if p.var() != v {
            out.push(p);
        }
    }
    true
}

/// MiniSat's `merge(_ps, _qs, v, size)`: the size of the resolvent, or `None`
/// if it is a tautology.
fn merge_size(ps0: &[Lit], qs0: &[Lit], v: Var) -> Option<usize> {
    let ps_smallest = ps0.len() < qs0.len();
    let (ps, qs) = if ps_smallest { (qs0, ps0) } else { (ps0, qs0) };
    let mut size = ps.len() - 1;
    'next: for &q in qs {
        if q.var() != v {
            for &p in ps {
                if p.var() == q.var() {
                    if p == !q {
                        return None;
                    }
                    continue 'next;
                }
            }
            size += 1;
        }
    }
    Some(size)
}

/// MiniSat's `Clause::subsumes`: whether `c` (with abstraction `c_abs`)
/// subsumes `d`, or does after removing one literal of `d`.
fn subsumes(c: &[Lit], c_abs: u32, d: &[Lit], d_abs: u32) -> Subsumes {
    if d.len() < c.len() || (c_abs & !d_abs) != 0 {
        return Subsumes::No;
    }
    let mut ret: Option<Lit> = None;
    'ok: for &ci in c {
        for &dj in d {
            if ci == dj {
                continue 'ok;
            } else if ret.is_none() && ci == !dj {
                ret = Some(ci);
                continue 'ok;
            }
        }
        return Subsumes::No;
    }
    match ret {
        None => Subsumes::Yes,
        Some(l) => Subsumes::Strengthen(l),
    }
}

/// The panic message of a revival under a proof sink.
const REVIVE_WITH_PROOF: &str = "an eliminated variable is used again while a proof sink (DRAT or LRAT) is set: \
     reviving it cannot be justified in the proof; freeze the variables you will use (Solver::freeze) before eliminating";

impl<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy> Solver<B, R, D> {
    // -----------------------------------------------------------------
    // Public interface

    /// Switches the preprocessor on (MiniSat 2.2's `SimpSolver`), with the given
    /// options. Not on by default: a solver without it searches exactly as
    /// MiniSat's core solver.
    ///
    /// With the preprocessor on, [`Solver::eliminate`] (and every
    /// [`Solver::solve`] / [`Solver::solve_with`] / [`Solver::solve_limited`]
    /// call, see [`Solver::set_simp_on_solve`]) eliminates variables by clause
    /// distribution, removes subsumed clauses and strengthens clauses by
    /// self-subsuming resolution, as MiniSat's `SimpSolver::eliminate`. The
    /// variables of the assumptions of a call are frozen for that call;
    /// [`Solver::freeze`] keeps other variables from being eliminated.
    ///
    /// Must be called before the first clause is added (the clauses then carry
    /// the extra abstraction word MiniSat's `SimpSolver` gives them); variables
    /// may exist already. Calling it again only replaces the options.
    ///
    /// # Panics
    /// If a clause has been stored already.
    ///
    /// ```
    /// use oxisat::{SimpOptions, SolveResult, Solver, check_model, dimacs::Cnf};
    /// let mut s = Solver::new();
    /// s.enable_preprocessing(SimpOptions::default());
    /// let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
    /// let clauses = vec![vec![a.pos_lit(), b.pos_lit()], vec![a.neg_lit(), c.pos_lit()], vec![b.neg_lit(), c.neg_lit()]];
    /// for cl in &clauses {
    ///     s.add_clause(cl);
    /// }
    /// assert!(s.eliminate(false));
    /// assert!(s.simp_stats().unwrap().eliminated_vars > 0);
    /// assert_eq!(s.solve(), SolveResult::Sat);
    /// // The model covers the eliminated variables too.
    /// let model: Vec<bool> = s.model().iter().map(|v| *v == oxisat::LBool::True).collect();
    /// assert!(check_model(&Cnf { num_vars: 3, clauses }, &model).is_ok());
    /// ```
    pub fn enable_preprocessing(&mut self, opts: SimpOptions) {
        if let Some(simp) = self.simp.as_deref_mut() {
            simp.opts = opts;
            return;
        }
        assert!(
            self.clauses.is_empty() && self.learnts.is_empty() && self.ca.len_words() == 0,
            "enable_preprocessing must be called before the first clause is added"
        );
        self.ca.extra_clause_field = true;
        self.simp = Some(Box::new(Simp {
            opts,
            stats: SimpStats::default(),
            use_simplification: true,
            elimclauses: Vec::new(),
            elim_order: Vec::new(),
            group_len: Vec::new(),
            saved: Vec::new(),
            touched: Vec::new(),
            occurs: Vec::new(),
            occ_dirty: Vec::new(),
            occ_dirties: Vec::new(),
            n_occ: Vec::new(),
            elim_heap: ElimHeap::default(),
            subsumption_queue: VecDeque::new(),
            frozen: Vec::new(),
            eliminated: Vec::new(),
            bwdsub_assigns: 0,
            n_touched: 0,
            tmpunit: Lit(0),
            do_simp: true,
            turn_off_simp: false,
            stop: StopCheck::Never,
        }));
        for v in 0..self.num_vars() as u32 {
            self.simp_new_var(Var(v));
        }
    }

    /// The preprocessor's options, or `None` if it is not on.
    pub fn simp_options(&self) -> Option<&SimpOptions> {
        self.simp.as_ref().map(|s| &s.opts)
    }

    /// The preprocessor's statistics, or `None` if it is not on.
    pub fn simp_stats(&self) -> Option<SimpStats> {
        self.simp.as_ref().map(|s| SimpStats {
            eliminated_now: s.eliminated_now(),
            elimclauses_words: s.elimclauses.len() as u64,
            ..s.stats
        })
    }

    /// Sets what each later [`Solver::solve`], [`Solver::solve_with`] and
    /// [`Solver::solve_limited`] call does before searching, as MiniSat's
    /// `solve(assumps, do_simp, turn_off_simp)` arguments: with `do_simp`
    /// (default `true`) it runs [`Solver::eliminate`]`(turn_off_simp)` (default
    /// `false`), with the assumptions frozen for the call. Without the
    /// preprocessor this does nothing.
    pub fn set_simp_on_solve(&mut self, do_simp: bool, turn_off_simp: bool) {
        if let Some(simp) = self.simp.as_deref_mut() {
            simp.do_simp = do_simp;
            simp.turn_off_simp = turn_off_simp;
        }
    }

    /// MiniSat's `SimpSolver::eliminate(turn_off_elim)`: at decision level 0,
    /// runs [`Solver::simplify`], then backward subsumption, self-subsuming
    /// resolution and variable elimination until nothing changes. Returns
    /// `false` if the clause set is now known to be UNSAT.
    ///
    /// A variable is eliminated if it is not frozen ([`Solver::freeze`]), not
    /// assigned, and replacing its clauses by their resolvents adds at most
    /// [`SimpOptions::grow`] clauses with none longer than
    /// [`SimpOptions::clause_lim`]. The variables are tried cheapest first (the
    /// product of the occurrence counts of its two literals), as MiniSat does.
    /// The removed clauses are kept to extend the model ([`Solver::model`]).
    ///
    /// With `turn_off` the preprocessor's occurrence lists are freed for good:
    /// later calls only run `simplify`, the clauses lose their abstraction word,
    /// and the satisfied problem clauses are removed by `simplify` again (MiniSat
    /// keeps them while preprocessing). The eliminated variables stay eliminated.
    ///
    /// The interrupt flag ([`Solver::interrupt_handle`]) stops the work early, as
    /// MiniSat's `asynch_interrupt` does; the clause set is then consistent but
    /// less simplified. Without the preprocessor this is [`Solver::simplify`].
    ///
    /// With a proof sink (DRAT or LRAT), resolvents and strengthened clauses are written as
    /// lemmas and the removed clauses as deletions (resolvents first).
    ///
    /// # Panics
    /// If called above decision level 0 (never the case between calls).
    pub fn eliminate(&mut self, turn_off: bool) -> bool {
        assert_eq!(self.decision_level(), 0, "eliminate must be called at decision level 0");
        if self.simp.is_none() {
            return self.simplify();
        }
        self.simp_mut().stop = StopCheck::Interrupt;
        let ok = self.eliminate_inner(turn_off);
        self.simp_mut().stop = StopCheck::Never;
        ok
    }

    /// Freezes `v`: [`Solver::eliminate`] will not eliminate it (MiniSat's
    /// `setFrozen(v, true)`). If `v` is eliminated already, it is revived first
    /// (see [`Solver::is_eliminated`]). Without the preprocessor this does
    /// nothing.
    ///
    /// Freeze every variable that will appear in clauses added later, in
    /// assumptions or in a projection, before eliminating: this keeps those
    /// variables, and avoids revivals (which panic under a proof sink).
    ///
    /// # Panics
    /// If `v` was not created with [`Solver::new_var`]; if `v` must be revived
    /// while a proof sink is set.
    pub fn freeze(&mut self, v: Var) {
        assert!(v.index() < self.num_vars(), "variable {v} was not created");
        if self.simp.is_none() {
            return;
        }
        if self.simp_ref().eliminated[v.index()] {
            self.revive(&[v]);
        }
        self.set_frozen(v, true);
    }

    /// Unfreezes `v` (MiniSat's `setFrozen(v, false)`): the next
    /// [`Solver::eliminate`] may eliminate it. Without the preprocessor this
    /// does nothing.
    ///
    /// # Panics
    /// If `v` was not created with [`Solver::new_var`].
    pub fn thaw(&mut self, v: Var) {
        assert!(v.index() < self.num_vars(), "variable {v} was not created");
        if self.simp.is_some() {
            self.set_frozen(v, false);
        }
    }

    /// Whether `v` is frozen ([`Solver::freeze`]).
    pub fn is_frozen(&self, v: Var) -> bool {
        self.simp.as_ref().is_some_and(|s| s.frozen[v.index()])
    }

    /// Whether `v` is eliminated (MiniSat's `isEliminated`): it occurs in no
    /// clause, is not a decision variable, and its value in [`Solver::model`] is
    /// computed from the clauses removed with it. [`Solver::fixed_value`] is
    /// `None` for it.
    ///
    /// Using an eliminated variable again revives it, which MiniSat does not do
    /// (it asserts): a clause ([`Solver::add_clause`],
    /// [`Solver::add_clause_with_selector`]), an assumption, a projected variable
    /// of [`Solver::models`] or [`Solver::freeze`]. The clauses removed when it
    /// was eliminated are added back, reviving in turn the eliminated variables
    /// they contain, and the variable becomes a decision variable again. A
    /// revived variable is not frozen (the next elimination may remove it
    /// again), except that assumptions are frozen for their call, and
    /// projected and selector variables while they are in use. Reviving panics
    /// if a proof sink (DRAT or LRAT) is set, since the restored clauses cannot
    /// be justified in the proof: freeze the variables first.
    pub fn is_eliminated(&self, v: Var) -> bool {
        self.simp.as_ref().is_some_and(|s| s.eliminated[v.index()])
    }

    // -----------------------------------------------------------------
    // Hooks called from the core solver

    #[inline]
    fn simp_ref(&self) -> &Simp {
        self.simp.as_deref().expect("preprocessor state")
    }

    #[inline]
    fn simp_mut(&mut self) -> &mut Simp {
        self.simp.as_deref_mut().expect("preprocessor state")
    }

    /// MiniSat's `SimpSolver::newVar` (the part after `Solver::newVar`).
    pub(super) fn simp_new_var(&mut self, v: Var) {
        let simp = self.simp_mut();
        simp.frozen.push(false);
        simp.eliminated.push(false);
        simp.saved.push(Vec::new());
        simp.group_len.push(0);
        if simp.use_simplification {
            simp.n_occ.push(0);
            simp.n_occ.push(0);
            simp.occurs.push(Vec::new());
            simp.occ_dirty.push(false);
            simp.touched.push(false);
            let Simp { elim_heap, n_occ, .. } = simp;
            elim_heap.insert(n_occ, v.0);
        }
    }

    /// Freezes the variables in `vars` that are not frozen (reviving the
    /// eliminated ones first) and returns them, to thaw after the call that
    /// uses them. Nothing without the preprocessor.
    pub(super) fn freeze_for_call(&mut self, vars: impl Iterator<Item = Var>) -> Vec<Var> {
        if self.simp.is_none() {
            return Vec::new();
        }
        let vars: Vec<Var> = vars.collect();
        let dead: Vec<Var> = vars.iter().copied().filter(|&v| self.simp_ref().eliminated[v.index()]).collect();
        if !dead.is_empty() {
            self.revive(&dead);
        }
        let mut out = Vec::new();
        for v in vars {
            if !self.simp_ref().frozen[v.index()] {
                self.set_frozen(v, true);
                out.push(v);
            }
        }
        out
    }

    /// Revives the eliminated variables among those of `lits`.
    pub(super) fn revive_lits(&mut self, lits: &[Lit]) {
        let simp = self.simp_ref();
        if simp.elim_order.is_empty() {
            return;
        }
        let dead: Vec<Var> = lits.iter().map(|l| l.var()).filter(|v| simp.eliminated[v.index()]).collect();
        if !dead.is_empty() {
            self.revive(&dead);
        }
    }

    /// MiniSat's `setFrozen`.
    fn set_frozen(&mut self, v: Var, b: bool) {
        let Solver { simp, assigns, .. } = self;
        let simp = simp.as_deref_mut().expect("preprocessor state");
        simp.frozen[v.index()] = b;
        if simp.use_simplification && !b {
            simp.update_elim_heap(assigns, v);
        }
    }

    /// Brings back the eliminated variables `roots`, and every eliminated
    /// variable their removed clauses contain (recursively): their groups leave
    /// `elimclauses`, they become decision variables, and their removed clauses
    /// are added again. Not in MiniSat.
    fn revive(&mut self, roots: &[Var]) {
        assert!(self.proof.0.is_none() && self.lrat.0.is_none(), "{REVIVE_WITH_PROOF}");
        // The closure.
        let mut set: Vec<Var> = Vec::new();
        let mut in_set = vec![false; self.num_vars()];
        let mut stack: Vec<Var> = roots.to_vec();
        {
            let simp = self.simp_ref();
            while let Some(v) = stack.pop() {
                if !simp.eliminated[v.index()] || in_set[v.index()] {
                    continue;
                }
                in_set[v.index()] = true;
                set.push(v);
                for c in &simp.saved[v.index()] {
                    for l in c {
                        let u = l.var();
                        if simp.eliminated[u.index()] && !in_set[u.index()] {
                            stack.push(u);
                        }
                    }
                }
            }
        }
        // Take the groups out of `elimclauses`.
        {
            let simp = self.simp_mut();
            let mut ec = Vec::with_capacity(simp.elimclauses.len());
            let mut order = Vec::with_capacity(simp.elim_order.len());
            let mut pos = 0usize;
            for &v in &simp.elim_order {
                let len = simp.group_len[v.index()] as usize;
                if !in_set[v.index()] {
                    ec.extend_from_slice(&simp.elimclauses[pos..pos + len]);
                    order.push(v);
                }
                pos += len;
            }
            simp.elimclauses = ec;
            simp.elim_order = order;
            for &v in &set {
                simp.eliminated[v.index()] = false;
                simp.group_len[v.index()] = 0;
                simp.stats.revived_vars += 1;
            }
        }
        // Decision variables again (MiniSat's `setDecisionVar(v, true)`).
        for &v in &set {
            self.decision[v.index()] = true;
            self.branch.unassign(v, &self.decision);
        }
        // The removed clauses.
        for &v in &set {
            let clauses = std::mem::take(&mut self.simp_mut().saved[v.index()]);
            for c in &clauses {
                if !self.ok {
                    break;
                }
                self.simp_add_clause(c, false, &[0]);
            }
        }
        if self.simp_ref().use_simplification {
            for &v in &set {
                let Solver { simp, assigns, .. } = self;
                simp.as_deref_mut().expect("preprocessor state").update_elim_heap(assigns, v);
            }
        }
    }

    /// MiniSat's `SimpSolver::addClause_`. `derived` and `hints` as in `add_clause_core`.
    pub(super) fn simp_add_clause(&mut self, lits: &[Lit], derived: bool, hints: &[u64]) -> bool {
        if self.simp_ref().opts.use_rcheck && self.implied(lits) {
            return true;
        }
        if !self.ok {
            return false;
        }
        let nclauses = self.clauses.len();
        if !self.add_clause_core(lits, derived, hints) {
            return false;
        }
        let Solver { simp, ca, clauses, .. } = self;
        let simp = simp.as_deref_mut().expect("preprocessor state");
        if simp.use_simplification && clauses.len() == nclauses + 1 {
            let cr = *clauses.last().expect("just added");
            // NOTE (MiniSat): the clause is added to the queue immediately and then
            // again during `gatherTouchedClauses()`.
            simp.subsumption_queue.push_back(cr);
            for &l in ca.lits(cr) {
                let v = l.var();
                simp.occurs[v.index()].push(cr);
                simp.n_occ[l.index()] += 1;
                simp.touched[v.index()] = true;
                simp.n_touched += 1;
                if simp.elim_heap.in_heap(v.0) {
                    simp.elim_heap.increase(&simp.n_occ, v.0);
                }
            }
        }
        true
    }

    /// MiniSat's `SimpSolver::removeClause`.
    fn simp_remove_clause(&mut self, cr: CRef, write_proof: bool) {
        let Solver { simp, ca, assigns, .. } = self;
        let simp = simp.as_deref_mut().expect("preprocessor state");
        if simp.use_simplification {
            for &l in ca.lits(cr) {
                simp.n_occ[l.index()] -= 1;
                simp.update_elim_heap(assigns, l.var());
                simp.occ_smudge(l.var());
            }
        }
        self.remove_clause_impl(cr, write_proof);
    }

    /// MiniSat's `detachClause(cr, true)`: removes the two watchers at once,
    /// keeping the order of the others.
    fn detach_clause_strict(&mut self, cr: CRef) {
        let c = self.ca.lits(cr);
        let (c0, c1, len) = (c[0], c[1], c.len() as u64);
        for p in [!c0, !c1] {
            let ws = &mut self.watches[p.index()];
            let i = ws.iter().position(|w| w.cref == cr).expect("watcher of an attached clause");
            ws.remove(i);
        }
        if self.ca.learnt(cr) {
            self.learnts_literals -= len;
        } else {
            self.clauses_literals -= len;
        }
    }

    /// MiniSat's `enqueue`: `false` if `p` is false, otherwise assigns it if needed.
    fn enqueue(&mut self, p: Lit) -> bool {
        match self.value(p) {
            LBool::Undef => {
                self.unchecked_enqueue(p, None);
                true
            }
            v => v != LBool::False,
        }
    }

    /// MiniSat's `strengthenClause`: removes `l` from the problem clause `cr`.
    ///
    /// `hints` (LRAT only): the IDs that show the strengthened clause by unit
    /// propagation. It gets a new ID, and the old one is deleted.
    fn strengthen_clause(&mut self, cr: CRef, l: Lit, hints: &[u64]) -> bool {
        debug_assert_eq!(self.decision_level(), 0);
        self.simp_mut().subsumption_queue.push_back(cr);
        if let Some(p) = self.proof.0.as_mut() {
            let short: Vec<Lit> = self.ca.lits(cr).iter().copied().filter(|&q| q != l).collect();
            p.add(&short);
        }
        let lrat_id = if self.lrat.0.is_some() {
            let short: Vec<Lit> = self.ca.lits(cr).iter().copied().filter(|&q| q != l).collect();
            self.lrat_add_lemma(&short, hints)
        } else {
            0
        };
        if self.ca.size(cr) == 2 {
            self.simp_remove_clause(cr, true);
            self.ca.strengthen(cr, l);
        } else {
            if let Some(p) = self.proof.0.as_mut() {
                p.delete(self.ca.lits(cr));
            } else if lrat_id != 0 {
                self.lrat_delete(self.ca.id(cr));
                self.ca.set_id(cr, lrat_id);
            }
            self.detach_clause_strict(cr);
            self.ca.strengthen(cr, l);
            self.attach_clause(cr);
            let Solver { simp, assigns, .. } = self;
            let simp = simp.as_deref_mut().expect("preprocessor state");
            let occ = &mut simp.occurs[l.var().index()];
            let i = occ.iter().position(|&x| x == cr).expect("clause in its occurrence list");
            occ.remove(i);
            simp.n_occ[l.index()] -= 1;
            simp.update_elim_heap(assigns, l.var());
        }
        if self.ca.size(cr) == 1 {
            let u = self.ca.lits(cr)[0];
            if lrat_id != 0 {
                match self.value(u) {
                    LBool::Undef => self.lrat_set_unit(u.var(), lrat_id),
                    // The unit contradicts a level-0 literal: the empty clause.
                    LBool::False => {
                        let unit = self.lrat_unit(u.var());
                        self.lrat_add_lemma(&[], &[unit, lrat_id]);
                    }
                    LBool::True => {}
                }
            }
            self.enqueue(u) && self.propagate().is_none()
        } else {
            true
        }
    }

    /// Whether the preprocessor should stop (MiniSat's `asynch_interrupt`).
    fn simp_stop(&self) -> bool {
        match self.simp_ref().stop {
            StopCheck::Never => false,
            StopCheck::Interrupt => self.interrupt.0.load(std::sync::atomic::Ordering::Relaxed),
            StopCheck::Budget => !self.within_budget(),
        }
    }

    /// MiniSat's `gatherTouchedClauses`.
    fn gather_touched_clauses(&mut self) {
        let Solver { simp, ca, .. } = self;
        let simp = simp.as_deref_mut().expect("preprocessor state");
        if simp.n_touched == 0 {
            return;
        }
        for &cr in &simp.subsumption_queue {
            if cr != TMPUNIT && !ca.marked(cr) {
                ca.set_mark(cr, true);
            }
        }
        for i in 0..simp.touched.len() {
            if simp.touched[i] {
                let v = Var(i as u32);
                simp.occ_lookup(ca, v);
                for j in 0..simp.occurs[i].len() {
                    let cr = simp.occurs[i][j];
                    if !ca.marked(cr) {
                        simp.subsumption_queue.push_back(cr);
                        ca.set_mark(cr, true);
                    }
                }
                simp.touched[i] = false;
            }
        }
        for &cr in &simp.subsumption_queue {
            if cr != TMPUNIT && ca.has_mark(cr) {
                ca.set_mark(cr, false);
            }
        }
        simp.n_touched = 0;
    }

    /// MiniSat's `implied`: whether unit propagation shows that the clause `c` is
    /// implied by the clauses (at a temporary decision level 1).
    fn implied(&mut self, c: &[Lit]) -> bool {
        debug_assert_eq!(self.decision_level(), 0);
        self.new_decision_level();
        for &l in c {
            match self.value(l) {
                LBool::True => {
                    self.cancel_until(0);
                    return false;
                }
                LBool::False => {}
                LBool::Undef => self.unchecked_enqueue(!l, None),
            }
        }
        let result = self.propagate().is_some();
        self.cancel_until(0);
        result
    }

    /// MiniSat's `backwardSubsumptionCheck`: backward subsumption and
    /// self-subsuming resolution with the clauses of the queue and the level-0
    /// assignments not yet processed.
    fn backward_subsumption_check(&mut self) -> bool {
        debug_assert_eq!(self.decision_level(), 0);
        let mut c: Vec<Lit> = Vec::new();
        loop {
            {
                let simp = self.simp_ref();
                if simp.subsumption_queue.is_empty() && simp.bwdsub_assigns >= self.trail.len() {
                    break;
                }
            }
            // Empty the subsumption queue and return immediately on a stop.
            if self.simp_stop() {
                let n = self.trail.len();
                let simp = self.simp_mut();
                simp.subsumption_queue.clear();
                simp.bwdsub_assigns = n;
                break;
            }
            // Check the top-level assignments with a one-literal clause.
            {
                let Solver { simp, trail, .. } = self;
                let simp = simp.as_deref_mut().expect("preprocessor state");
                if simp.subsumption_queue.is_empty() && simp.bwdsub_assigns < trail.len() {
                    simp.tmpunit = trail[simp.bwdsub_assigns];
                    simp.bwdsub_assigns += 1;
                    simp.subsumption_queue.push_back(TMPUNIT);
                }
            }
            let cr = self.simp_mut().subsumption_queue.pop_front().expect("non-empty queue");
            let c_abs = if cr == TMPUNIT {
                c.clear();
                c.push(self.simp_ref().tmpunit);
                calc_abstraction(&c)
            } else {
                if self.ca.marked(cr) {
                    continue;
                }
                c.clear();
                c.extend_from_slice(self.ca.lits(cr));
                self.ca.abstraction(cr)
            };
            debug_assert!(c.len() > 1 || self.value(c[0]) == LBool::True);

            // Find the best variable to scan.
            let best = {
                let simp = self.simp_ref();
                let mut best = c[0].var();
                for l in &c[1..] {
                    if simp.occurs[l.var().index()].len() < simp.occurs[best.index()].len() {
                        best = l.var();
                    }
                }
                best
            };
            {
                let Solver { simp, ca, .. } = self;
                simp.as_deref_mut().expect("preprocessor state").occ_lookup(ca, best);
            }
            let sub_lim = self.simp_ref().opts.subsumption_lim;
            // Search all candidates.
            let mut j = 0;
            while j < self.simp_ref().occurs[best.index()].len() {
                if cr != TMPUNIT && self.ca.marked(cr) {
                    break;
                }
                let d = self.simp_ref().occurs[best.index()][j];
                if !self.ca.marked(d) && d != cr && (sub_lim == -1 || (self.ca.size(d) as i64) < sub_lim as i64) {
                    match subsumes(&c, c_abs, self.ca.lits(d), self.ca.abstraction(d)) {
                        Subsumes::Yes => self.simp_remove_clause(d, true),
                        Subsumes::Strengthen(l) => {
                            // LRAT: `c` makes `l` true, then `d` without `¬l` conflicts.
                            let hints = if self.lrat.0.is_some() {
                                let c_id = if cr == TMPUNIT { self.lrat_unit(c[0].var()) } else { self.ca.id(cr) };
                                vec![c_id, self.ca.id(d)]
                            } else {
                                Vec::new()
                            };
                            if !self.strengthen_clause(d, !l, &hints) {
                                return false;
                            }
                            // Did the candidate leave the list? Then check index j again.
                            if l.var() == best {
                                continue;
                            }
                        }
                        Subsumes::No => {}
                    }
                }
                j += 1;
            }
        }
        true
    }

    /// MiniSat's `asymm`.
    fn asymm(&mut self, v: Var, cr: CRef) -> bool {
        debug_assert_eq!(self.decision_level(), 0);
        if self.ca.marked(cr) || self.satisfied(cr) {
            return true;
        }
        self.new_decision_level();
        let mut l: Option<Lit> = None;
        let lits: Vec<Lit> = self.ca.lits(cr).to_vec();
        for &q in &lits {
            if q.var() != v && self.value(q) != LBool::False {
                self.unchecked_enqueue(!q, None);
            } else {
                l = Some(q);
            }
        }
        if let Some(confl) = self.propagate() {
            // LRAT: the propagation chain from the literals of the strengthened
            // clause that are false now (the assumed ones, those false at level
            // 0, and `v`'s if propagation made it false).
            let hints = if self.lrat.0.is_some() {
                let assumed: Vec<Lit> = lits.iter().copied().filter(|&q| Some(q) != l && self.value(q) == LBool::False).collect();
                self.lrat_hints_for(confl, &assumed)
            } else {
                Vec::new()
            };
            self.cancel_until(0);
            self.simp_mut().stats.asymm_lits += 1;
            if !self.strengthen_clause(cr, l.expect("the clause contains v"), &hints) {
                return false;
            }
        } else {
            self.cancel_until(0);
        }
        true
    }

    /// MiniSat's `asymmVar`.
    fn asymm_var(&mut self, v: Var) -> bool {
        {
            let Solver { simp, ca, .. } = self;
            simp.as_deref_mut().expect("preprocessor state").occ_lookup(ca, v);
        }
        if !self.assigns[v.index()].is_undef() || self.simp_ref().occurs[v.index()].is_empty() {
            return true;
        }
        let mut i = 0;
        while i < self.simp_ref().occurs[v.index()].len() {
            let cr = self.simp_ref().occurs[v.index()][i];
            if !self.asymm(v, cr) {
                return false;
            }
            i += 1;
        }
        self.backward_subsumption_check()
    }

    /// MiniSat's `eliminateVar`.
    fn eliminate_var(&mut self, v: Var) -> bool {
        debug_assert!(!self.simp_ref().frozen[v.index()] && !self.simp_ref().eliminated[v.index()]);
        debug_assert!(self.assigns[v.index()].is_undef());

        // Split the occurrences into positive and negative.
        let cls: Vec<CRef> = {
            let Solver { simp, ca, .. } = self;
            let simp = simp.as_deref_mut().expect("preprocessor state");
            simp.occ_lookup(ca, v);
            simp.occurs[v.index()].clone()
        };
        let (mut pos, mut neg) = (Vec::new(), Vec::new());
        for &cr in &cls {
            if self.ca.lits(cr).contains(&v.pos_lit()) {
                pos.push(cr);
            } else {
                neg.push(cr);
            }
        }

        // Check whether the increase in the number of clauses stays within the
        // allowed `grow`, and no resolvent exceeds `clause_lim`.
        let (grow, clause_lim) = {
            let o = &self.simp_ref().opts;
            (o.grow as i64, o.clause_lim as i64)
        };
        let mut cnt: i64 = 0;
        let mut merges = 0u64;
        for &p in &pos {
            for &n in &neg {
                merges += 1;
                if let Some(size) = merge_size(self.ca.lits(p), self.ca.lits(n), v) {
                    cnt += 1;
                    if cnt > cls.len() as i64 + grow || (clause_lim != -1 && size as i64 > clause_lim) {
                        self.simp_mut().stats.merges += merges;
                        return true;
                    }
                }
            }
        }
        self.simp_mut().stats.merges += merges;

        // Delete and store the old clauses.
        {
            let Solver { simp, ca, decision, .. } = self;
            let simp = simp.as_deref_mut().expect("preprocessor state");
            simp.eliminated[v.index()] = true;
            decision[v.index()] = false;
            simp.stats.eliminated_vars += 1;
            let start = simp.elimclauses.len();
            let (side, unit) = if pos.len() > neg.len() {
                (&neg, v.pos_lit())
            } else {
                (&pos, v.neg_lit())
            };
            for &cr in side {
                // MiniSat's `mkElimClause(elimclauses, v, c)`.
                let first = simp.elimclauses.len();
                let mut v_pos = None;
                for (i, &l) in ca.lits(cr).iter().enumerate() {
                    simp.elimclauses.push(l.0);
                    if l.var() == v {
                        v_pos = Some(i + first);
                    }
                }
                simp.elimclauses.swap(v_pos.expect("v occurs in its clause"), first);
                simp.elimclauses.push(ca.size(cr) as u32);
            }
            simp.elimclauses.push(unit.0);
            simp.elimclauses.push(1);
            simp.group_len[v.index()] = (simp.elimclauses.len() - start) as u32;
            simp.elim_order.push(v);
            simp.saved[v.index()] = cls.iter().map(|&cr| ca.lits(cr).to_vec()).collect();
        }
        let has_proof = self.proof.0.is_some();
        // LRAT: the IDs of the removed clauses (deleted after the resolvents too).
        let ids: Vec<u64> = if self.lrat.0.is_some() {
            cls.iter().map(|&cr| self.ca.id(cr)).collect()
        } else {
            Vec::new()
        };
        for &cr in &cls {
            // The proof deletions come after the resolvents.
            self.simp_remove_clause(cr, false);
        }

        // Produce the clauses in the cross product.
        let mut resolvent = Vec::new();
        let mut merges = 0u64;
        for &p in &pos {
            for &n in &neg {
                merges += 1;
                let ok = merge_into(self.ca.lits(p), self.ca.lits(n), v, &mut resolvent);
                // LRAT: the positive clause makes `v` true, the negative one conflicts.
                let hints = if ids.is_empty() { [0, 0] } else { [self.ca.id(p), self.ca.id(n)] };
                if ok && !self.simp_add_clause(&resolvent, true, &hints) {
                    self.simp_mut().stats.merges += merges;
                    return false;
                }
            }
        }
        self.simp_mut().stats.merges += merges;
        if has_proof {
            for &cr in &cls {
                if let Some(p) = self.proof.0.as_mut() {
                    p.delete(self.ca.lits(cr));
                }
            }
        }
        for &id in &ids {
            self.lrat_delete(id);
        }

        // Free the occurrence list of this variable.
        self.simp_mut().occurs[v.index()] = Vec::new();
        for p in [v.pos_lit(), v.neg_lit()] {
            if self.watches[p.index()].is_empty() {
                self.watches[p.index()] = Vec::new();
            }
        }
        self.backward_subsumption_check()
    }

    /// MiniSat's `extendModel`: the values of the eliminated variables, from the
    /// clauses kept in `elimclauses`, last eliminated first.
    fn extend_model(&mut self) {
        let Solver { simp, model, .. } = self;
        let ec = &simp.as_deref().expect("preprocessor state").elimclauses;
        let mut i = ec.len() as isize - 1;
        while i > 0 {
            let mut j = ec[i as usize] as isize;
            i -= 1;
            let mut satisfied = false;
            while j > 1 {
                if lit_value(model, Lit(ec[i as usize])) != LBool::False {
                    satisfied = true;
                    break;
                }
                j -= 1;
                i -= 1;
            }
            if !satisfied {
                let x = Lit(ec[i as usize]);
                model[x.var().index()] = LBool::from_bool(!x.sign());
            }
            i -= j;
        }
    }

    /// MiniSat's `SimpSolver::eliminate` (without the level check).
    pub(super) fn eliminate_inner(&mut self, turn_off_elim: bool) -> bool {
        if !self.simplify() {
            return false;
        } else if !self.simp_ref().use_simplification {
            return true;
        }
        let (use_asymm, use_elim, gc_frac) = {
            let o = &self.simp_ref().opts;
            (o.use_asymm, o.use_elim, o.simp_garbage_frac)
        };

        // Main simplification loop.
        'main: loop {
            {
                let simp = self.simp_ref();
                if !(simp.n_touched > 0 || simp.bwdsub_assigns < self.trail.len() || simp.elim_heap.len() > 0) {
                    break;
                }
            }
            self.gather_touched_clauses();
            let pending = {
                let simp = self.simp_ref();
                !simp.subsumption_queue.is_empty() || simp.bwdsub_assigns < self.trail.len()
            };
            if pending && !self.backward_subsumption_check() {
                self.ok = false;
                break 'main;
            }

            // Empty the elimination heap and return immediately on a stop.
            if self.simp_stop() {
                self.simp_mut().elim_heap.clear();
                break 'main;
            }

            while self.simp_ref().elim_heap.len() > 0 {
                let elim = {
                    let simp = self.simp_mut();
                    let Simp { elim_heap, n_occ, .. } = simp;
                    Var(elim_heap.remove_min(n_occ))
                };
                if self.simp_stop() {
                    break;
                }
                if self.simp_ref().eliminated[elim.index()] || !self.assigns[elim.index()].is_undef() {
                    continue;
                }
                if use_asymm {
                    // Temporarily freeze the variable, so that it does not end up
                    // on the queue again at once.
                    let was_frozen = self.simp_ref().frozen[elim.index()];
                    self.simp_mut().frozen[elim.index()] = true;
                    if !self.asymm_var(elim) {
                        self.ok = false;
                        break 'main;
                    }
                    self.simp_mut().frozen[elim.index()] = was_frozen;
                }
                // The variable may have been set by asymmetric branching; and
                // frozen variables are not eliminated.
                if use_elim && self.assigns[elim.index()].is_undef() && !self.simp_ref().frozen[elim.index()] && !self.eliminate_var(elim) {
                    self.ok = false;
                    break 'main;
                }
                self.check_garbage_frac(gc_frac);
            }
            debug_assert!(self.simp_ref().subsumption_queue.is_empty());
        }

        // cleanup:
        if !self.ok {
            self.proof_empty_clause();
        }
        if turn_off_elim {
            // No more simplification: free the simplification structures.
            let simp = self.simp_mut();
            simp.touched = Vec::new();
            simp.occurs = Vec::new();
            simp.occ_dirty = Vec::new();
            simp.occ_dirties = Vec::new();
            simp.n_occ = Vec::new();
            simp.elim_heap = ElimHeap::default();
            simp.subsumption_queue = VecDeque::new();
            simp.use_simplification = false;
            self.ca.extra_clause_field = false;
            // Force a full cleanup (safe, since it only happens once).
            self.rebuild_order_heap();
            self.garbage_collect();
        } else {
            // Cheaper cleanup.
            self.clean_up_clauses();
            self.check_garbage();
        }
        self.ok
    }

    /// MiniSat's `cleanUpClauses`: drops the removed clauses from `clauses`.
    pub(super) fn clean_up_clauses(&mut self) {
        let Solver { simp, ca, clauses, .. } = self;
        simp.as_deref_mut().expect("preprocessor state").occ_clean_all(ca);
        clauses.retain(|&cr| !ca.marked(cr));
    }

    /// MiniSat's `SimpSolver::relocAll`: the occurrence lists and the queue.
    pub(super) fn simp_reloc(&mut self, to: &mut ClauseAllocator) {
        let Solver { simp, ca, .. } = self;
        let simp = simp.as_deref_mut().expect("preprocessor state");
        if !simp.use_simplification {
            return;
        }
        for cs in simp.occurs.iter_mut() {
            for cr in cs.iter_mut() {
                ca.reloc(cr, to);
            }
        }
        // A removed clause left in the queue would be skipped; drop it rather
        // than copy it.
        simp.subsumption_queue.retain(|&cr| cr == TMPUNIT || !ca.deleted(cr));
        for cr in simp.subsumption_queue.iter_mut() {
            if *cr != TMPUNIT {
                ca.reloc(cr, to);
            }
        }
    }

    /// MiniSat's `SimpSolver::solve_`.
    pub(super) fn simp_solve<const LIMITED: bool>(&mut self, assumptions: &[Lit]) -> Option<SolveResult> {
        self.model.clear();
        self.conflict.clear();
        if !self.ok {
            return Some(SolveResult::Unsat);
        }
        for l in assumptions {
            assert!(l.var().index() < self.num_vars(), "assumption {l} uses an undeclared variable");
        }
        self.revive_lits(assumptions);
        let (do_simp, turn_off) = {
            let simp = self.simp_ref();
            (simp.do_simp && simp.use_simplification, simp.turn_off_simp)
        };
        let mut extra_frozen = Vec::new();
        let mut ok = true;
        if do_simp {
            // Assumptions must be temporarily frozen to run variable elimination.
            for a in assumptions {
                let v = a.var();
                if !self.simp_ref().frozen[v.index()] {
                    self.set_frozen(v, true);
                    extra_frozen.push(v);
                }
            }
            self.simp_mut().stop = if LIMITED { StopCheck::Budget } else { StopCheck::Never };
            ok = self.eliminate_inner(turn_off);
            self.simp_mut().stop = StopCheck::Never;
        }
        let result = if ok {
            self.solve_core::<LIMITED>(assumptions)
        } else {
            Some(SolveResult::Unsat)
        };
        if result == Some(SolveResult::Sat) {
            self.extend_model();
        }
        if do_simp {
            // Unfreeze the assumptions that were frozen.
            for v in extra_frozen {
                self.set_frozen(v, false);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(d: i32) -> Lit {
        Lit::from_dimacs(d).unwrap()
    }

    #[test]
    fn merge_and_subsumes_follow_minisat() {
        let v = l(1).var();
        let mut out = Vec::new();
        assert!(merge_into(&[l(1), l(2), l(3)], &[l(-1), l(4)], v, &mut out));
        // The shorter clause's literals first, then the longer one's.
        assert_eq!(out, vec![l(4), l(2), l(3)]);
        assert_eq!(merge_size(&[l(1), l(2), l(3)], &[l(-1), l(4)], v), Some(3));
        assert!(!merge_into(&[l(1), l(2)], &[l(-1), l(-2)], v, &mut out));
        assert_eq!(merge_size(&[l(1), l(2)], &[l(-1), l(-2)], v), None);
        assert_eq!(merge_size(&[l(1), l(2)], &[l(-1), l(2)], v), Some(1));

        let a = |c: &[Lit]| calc_abstraction(c);
        let c = [l(1), l(2)];
        assert!(matches!(subsumes(&c, a(&c), &[l(1), l(2), l(3)], a(&[l(1), l(2), l(3)])), Subsumes::Yes));
        let d = [l(-1), l(2), l(3)];
        assert!(matches!(subsumes(&c, a(&c), &d, a(&d)), Subsumes::Strengthen(x) if x == l(1)));
        let d = [l(-1), l(-2), l(3)];
        assert!(matches!(subsumes(&c, a(&c), &d, a(&d)), Subsumes::No));
        let d = [l(2)];
        assert!(matches!(subsumes(&c, a(&c), &d, a(&d)), Subsumes::No));
    }

    #[test]
    fn elim_heap_orders_by_cost() {
        let mut h = ElimHeap::default();
        // Costs: v0 = 2*3 = 6, v1 = 1*1 = 1, v2 = 0, v3 = 4*1 = 4.
        let n_occ = vec![2, 3, 1, 1, 0, 5, 4, 1];
        for v in 0..4 {
            h.insert(&n_occ, v);
        }
        let order: Vec<u32> = (0..4).map(|_| h.remove_min(&n_occ)).collect();
        assert_eq!(order, vec![2, 1, 3, 0]);
    }

    #[test]
    fn eliminates_and_extends_the_model() {
        let mut s = Solver::new();
        s.enable_preprocessing(SimpOptions::default());
        for _ in 0..4 {
            s.new_var();
        }
        let cnf: Vec<Vec<Lit>> = vec![vec![l(1), l(2)], vec![l(-1), l(3)], vec![l(-2), l(-3)], vec![l(3), l(4)]];
        for c in &cnf {
            s.add_clause(c);
        }
        assert!(s.eliminate(false));
        assert!(s.simp_stats().unwrap().eliminated_vars > 0);
        assert_eq!(s.solve(), SolveResult::Sat);
        let m = s.model();
        for c in &cnf {
            assert!(c.iter().any(|&q| lit_value(m, q) == LBool::True), "clause {c:?} falsified");
        }
    }
}
