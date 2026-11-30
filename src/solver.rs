//! The solver API, shaped like MiniSat 2.2's `Solver` so that later phases can
//! replace the internals without changing callers.
//!
//! Engine (phase 4):
//! - clauses live in a flat arena ([`ClauseAllocator`]), compacted by garbage
//!   collection with clause relocation (MiniSat's `garbageCollect` / `relocAll`);
//! - unit propagation uses two watched literals with blockers, a faithful port of
//!   MiniSat 2.2's `Solver::propagate`; removed clauses are detached lazily, as
//!   MiniSat's `OccLists` do (the watch lists are "smudged" and cleaned later);
//! - search is CDCL with first-UIP learning and learnt-clause minimisation
//!   (MiniSat's `analyze` with `ccmin_mode` 0/1/2, `litRedundant`, `abstractLevel`),
//!   non-chronological backjumping, VSIDS branching over a binary heap
//!   ([`crate::heap`]) with phase saving and optional random decisions
//!   (`pickBranchLit`, `drand`, `irand`), Luby restarts, learnt-clause database
//!   reduction (`reduceDB`) and top-level simplification (`simplify`), all ported
//!   from MiniSat 2.2's `core/Solver.cc` (phase 5 completed the core).
//!
//! Phase 6 adds DRAT proof output ([`Solver::set_proof`], [`crate::proof`]): the
//! solver reports learnt clauses, clause deletions, clauses shortened at level 0
//! and the final empty clause to a [`ProofSink`] that the search never reads.
//!
//! Phase 7 tunes the hot paths without changing the search (docs/benchmarks.md,
//! "Phase 7"): branch-free literal tests ([`LBool::is_true_for`]), `propagate` on
//! disjoint field borrows, 4-byte reasons ([`CRef::UNDEF`]) and heap indices, a
//! reused learnt-clause buffer, and three bounds-check-free accesses in
//! `propagate` (`ClauseAllocator::lits_mut_unchecked`, `put_watcher`, `var_value`).
//!
//! Phase 8 makes the decision heuristic, the restart policy and the learnt-clause
//! reduction policy replaceable: [`Solver`] takes them as type parameters
//! `Solver<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>`, with
//! MiniSat's VSIDS ([`Vsids`]), Luby restarts ([`Luby`]) and activity-based
//! reduction ([`ActivityReduction`]) as defaults, so `Solver` alone is the MiniSat
//! 2.2 solver. Alternatives: [`Vmtf`](crate::branch::Vmtf),
//! [`Glucose`](crate::restart::Glucose) restarts and
//! [`LbdReduction`](crate::reduction::LbdReduction)
//! (see [`crate::branch`], [`crate::restart`], [`crate::reduction`]). The
//! components are statically dispatched; the default solver searches exactly as
//! before.
//!
//! LRAT proofs ([`Solver::set_lrat`], [`crate::proof`]) are written instead of
//! DRAT when an [`LratSink`](crate::proof::LratSink) is set: clauses then carry
//! IDs (two arena words each, only while LRAT is on), and each derived clause
//! comes with the IDs of the clauses it follows from (`solver/lrat.rs`).
//!
//! Setting the environment variable `OXISAT_TRACE=1` when a solver is created
//! makes it print every decision, conflict and learnt clause to stderr (see
//! [`Solver::with_options`]).

use crate::branch::{BranchHeuristic, PickContext, Vsids};
use crate::clause::{CRef, ClauseAllocator};
use crate::progress::{Progress, ProgressSink};
use crate::proof::ProofSink;
use crate::reduction::{ActivityReduction, ReductionPolicy};
use crate::restart::{Luby, RestartPolicy};
use crate::sort::sort_by_lt;
use crate::types::{LBool, Lit, Var};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod lrat;
mod simp;

pub use simp::{SimpOptions, SimpStats};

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
    ///
    /// Since phase 5 [`Solver`] counts exactly where MiniSat's `search` does: it
    /// increments `decisions` *before* calling `pickBranchLit`, so the final call
    /// that finds no unassigned variable (and reports a model) is counted too. A
    /// SAT answer therefore has one more decision than branching literals assigned.
    pub decisions: u64,
    /// [`Solver`] only: decisions on a variable picked at random (MiniSat's
    /// `rnd_decisions`: incremented when the random pick is an unassigned decision
    /// variable, even though it is a subset of `decisions`).
    pub rnd_decisions: u64,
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
    /// [`Solver::add_clause`] or [`Solver::simplify`] (MiniSat does not either);
    /// [`crate::reference`], which has no `add_clause`, counts it when it meets it in search.
    pub conflicts: u64,
    /// [`Solver`] only: number of learnt clauses produced by conflict analysis,
    /// **including** learnt units (which are not stored in the clause database but
    /// assigned at level 0). Since phase 4 learnt clauses can be removed again, so
    /// this is `num_learnts() + learnt units + removed_learnts`. Always 0 for
    /// [`crate::reference`].
    pub learnts: u64,
    /// [`Solver`] only: total number of literals over all learnt clauses, units
    /// included, after minimisation. Equal to `tot_literals`; kept for
    /// compatibility. Always 0 for [`crate::reference`].
    pub learnt_literals: u64,
    /// [`Solver`] only: MiniSat's `max_literals`, the total length of the learnt
    /// clauses *before* minimisation (the first-UIP clauses).
    pub max_literals: u64,
    /// [`Solver`] only: MiniSat's `tot_literals`, the total length of the learnt
    /// clauses *after* minimisation.
    pub tot_literals: u64,
    /// [`Solver`] only: number of restarts, i.e. calls to `search` that hit their
    /// conflict budget and returned undecided. (MiniSat's `starts` counts calls to
    /// `search`, which is `restarts + 1` per decided `solve`.)
    /// A search stopped by a limit of [`Solver::solve_limited`] is not a restart.
    pub restarts: u64,
    /// [`Solver`] only: number of `reduce_db` calls.
    pub reduce_dbs: u64,
    /// [`Solver`] only: learnt clauses removed, by `reduce_db` or because
    /// `simplify` found them satisfied at level 0.
    pub removed_learnts: u64,
    /// [`Solver`] only: number of arena garbage collections.
    pub gcs: u64,
}

impl Stats {
    /// The statistics as a JSON object, one member per field, named as the field,
    /// in declaration order: `{"decisions":12,"rnd_decisions":0,...,"gcs":1}`.
    /// (Written by hand: the crate has no dependencies.)
    ///
    /// ```
    /// let json = oxisat::Stats::default().to_json();
    /// assert!(json.starts_with("{\"decisions\":0,") && json.ends_with("\"gcs\":0}"));
    /// ```
    pub fn to_json(&self) -> String {
        // Destructured, so that a new field cannot be forgotten here.
        let Stats {
            decisions,
            rnd_decisions,
            propagations,
            conflicts,
            learnts,
            learnt_literals,
            max_literals,
            tot_literals,
            restarts,
            reduce_dbs,
            removed_learnts,
            gcs,
        } = *self;
        let fields: [(&str, u64); 12] = [
            ("decisions", decisions),
            ("rnd_decisions", rnd_decisions),
            ("propagations", propagations),
            ("conflicts", conflicts),
            ("learnts", learnts),
            ("learnt_literals", learnt_literals),
            ("max_literals", max_literals),
            ("tot_literals", tot_literals),
            ("restarts", restarts),
            ("reduce_dbs", reduce_dbs),
            ("removed_learnts", removed_learnts),
            ("gcs", gcs),
        ];
        let members: Vec<String> = fields.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
        format!("{{{}}}", members.join(","))
    }
}

/// Tuning parameters, with MiniSat 2.2's defaults (see [`SolverOptions::default`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolverOptions {
    /// Variable activity decay factor (`-var-decay`, default 0.95).
    pub var_decay: f64,
    /// Clause activity decay factor (`-cla-decay`, default 0.999).
    pub clause_decay: f64,
    /// Frequency with which the decision heuristic tries a random variable
    /// (`-rnd-freq`, default 0).
    pub random_var_freq: f64,
    /// Initial seed of MiniSat's pseudo-random generator ([`drand`]; `-rnd-seed`,
    /// default 91648253). Must be a positive integer value below 2147483647 for
    /// the generator to behave as MiniSat's.
    pub random_seed: f64,
    /// Learnt-clause minimisation (`-ccmin-mode`): 0 = none, 1 = basic (local),
    /// 2 = deep (recursive, `litRedundant`). Default 2.
    pub ccmin_mode: i32,
    /// Phase saving (`-phase-saving`): 0 = none, 1 = limited (only literals of the
    /// last decision level, after its decision), 2 = full. Default 2.
    pub phase_saving: i32,
    /// Pick decision polarities at random (MiniSat's `rnd_pol`, default false; no
    /// command-line option in MiniSat).
    pub rnd_pol: bool,
    /// Initialise variable activities with a small random value (`-rnd-init`,
    /// default false).
    pub rnd_init_act: bool,
    /// Use the Luby restart sequence (`-luby`, default true); otherwise geometric.
    pub luby_restart: bool,
    /// The base restart interval in conflicts (`-rfirst`, default 100).
    pub restart_first: i32,
    /// Restart interval increase factor (`-rinc`, default 2.0).
    pub restart_inc: f64,
    /// Initial limit on learnt clauses as a fraction of the problem clauses (default 1/3).
    pub learntsize_factor: f64,
    /// Growth factor of the learnt-clause limit (default 1.1).
    pub learntsize_inc: f64,
    /// Conflicts before the first learnt-limit adjustment (default 100).
    pub learntsize_adjust_start_confl: i32,
    /// Growth factor of the adjustment interval (default 1.5).
    pub learntsize_adjust_inc: f64,
    /// Fraction of wasted arena words that triggers garbage collection (`-gc-frac`, default 0.20).
    pub garbage_frac: f64,
    /// Remove satisfied problem clauses in `simplify` (default true).
    pub remove_satisfied: bool,

    // Phase 8: constants of the non-default components. The default components
    // ([`Vsids`], [`Luby`], [`ActivityReduction`]) do not read them.
    /// [`Glucose`](crate::restart::Glucose) restarts: restart when the mean of the recent LBDs times `K`
    /// exceeds the mean of all LBDs (`-glucose-k`, default 0.8).
    pub glucose_k: f64,
    /// [`Glucose`](crate::restart::Glucose) restarts: block a restart when the trail is longer than `R`
    /// times the mean of the recent trail lengths (`-glucose-r`, default 1.4).
    pub glucose_r: f64,
    /// [`Glucose`](crate::restart::Glucose) restarts: number of recent LBDs averaged (default 50).
    pub glucose_lbd_queue: usize,
    /// [`Glucose`](crate::restart::Glucose) restarts: number of recent trail lengths averaged (default 5000).
    pub glucose_trail_queue: usize,
    /// [`Glucose`](crate::restart::Glucose) restarts: blocking applies after more than this many conflicts
    /// (default 10000).
    pub glucose_blocking_min: u64,
    /// [`LbdReduction`](crate::reduction::LbdReduction): conflicts before the first reduction (`-reduce-first`, default 2000).
    pub reduce_first: u64,
    /// [`LbdReduction`](crate::reduction::LbdReduction): growth of the interval between reductions, in conflicts
    /// (`-reduce-inc`, default 300).
    pub reduce_inc: u64,
}

impl Default for SolverOptions {
    fn default() -> Self {
        SolverOptions {
            var_decay: 0.95,
            clause_decay: 0.999,
            random_var_freq: 0.0,
            random_seed: 91648253.0,
            ccmin_mode: 2,
            phase_saving: 2,
            rnd_pol: false,
            rnd_init_act: false,
            luby_restart: true,
            restart_first: 100,
            restart_inc: 2.0,
            learntsize_factor: 1.0 / 3.0,
            learntsize_inc: 1.1,
            learntsize_adjust_start_confl: 100,
            learntsize_adjust_inc: 1.5,
            garbage_frac: 0.20,
            remove_satisfied: true,
            glucose_k: 0.8,
            glucose_r: 1.4,
            glucose_lbd_queue: 50,
            glucose_trail_queue: 5000,
            glucose_blocking_min: 10000,
            reduce_first: 2000,
            reduce_inc: 300,
        }
    }
}

/// An entry of a watch list: the clause, plus a "blocker" literal of that clause.
/// If the blocker is true the clause is satisfied and need not be inspected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watcher {
    pub cref: CRef,
    pub blocker: Lit,
}

/// MiniSat's `Solver::drand`: a Park–Miller style multiplicative congruential
/// generator kept in a `double`. Advances `seed` and returns a value in `[0, 1)`.
///
/// For an integer-valued seed in `(0, 2147483647)` every step is exact in `f64`
/// (`seed * 1389796 < 2^52`), so the sequence is bit-identical to the C++ one,
/// with or without fused multiply-add.
#[inline]
pub fn drand(seed: &mut f64) -> f64 {
    *seed *= 1389796.0;
    // C++ `(int)` truncates towards zero; the quotient is below 1389796 here.
    let q = (*seed / 2147483647.0) as i32;
    *seed -= q as f64 * 2147483647.0;
    *seed / 2147483647.0
}

/// MiniSat's `Solver::irand`: a random integer in `[0, size)`.
#[inline]
pub fn irand(seed: &mut f64, size: i32) -> i32 {
    (drand(seed) * size as f64) as i32
}

/// MiniSat's `abstractLevel`: one bit out of 32 standing for decision level `level`.
#[inline]
pub fn abstract_level(level: u32) -> u32 {
    1u32 << (level & 31)
}

/// MiniSat's `luby(y, x)`: the `x`-th element (0-based) of the Luby sequence
/// scaled by powers of `y`. For `y = 2`: 1, 1, 2, 1, 1, 2, 4, 1, 1, 2, ...
pub fn luby(y: f64, mut x: i32) -> f64 {
    // Find the finite subsequence that contains index `x`, and the size of that subsequence.
    let mut size: i32 = 1;
    let mut seq: i32 = 0;
    while size < x + 1 {
        seq += 1;
        size = 2 * size + 1;
    }
    while size - 1 != x {
        size = (size - 1) >> 1;
        seq -= 1;
        x %= size;
    }
    // C's `pow(double, double)`.
    y.powf(seq as f64)
}

/// A handle that stops a running [`Solver::solve_limited`] from another thread
/// (MiniSat's `interrupt()` / `clearInterrupt()` on `asynch_interrupt`).
///
/// Obtained with [`Solver::interrupt_handle`]; cheap to clone, `Send` and `Sync`.
/// All handles of one solver share one flag. Once raised, the flag stays raised —
/// every later [`Solver::solve_limited`] returns `None` at once — until it is
/// cleared with [`InterruptHandle::clear`] or [`Solver::clear_interrupt`], as in
/// MiniSat. [`Solver::solve`] and [`Solver::solve_with`] never look at it.
#[derive(Clone, Debug)]
pub struct InterruptHandle(Arc<AtomicBool>);

impl InterruptHandle {
    /// Asks the solver to stop: the running (or next) [`Solver::solve_limited`]
    /// returns `None` at its next check, which comes after at most one round of
    /// unit propagation.
    pub fn interrupt(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Lowers the flag, so that [`Solver::solve_limited`] searches again.
    pub fn clear(&self) {
        self.0.store(false, Ordering::Relaxed);
    }

    /// Whether the flag is raised.
    pub fn is_interrupted(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// The interrupt flag of a [`Solver`]. A clone of a solver gets its own flag
/// (with the same value), so that interrupting one does not stop the other.
#[derive(Debug, Default)]
struct InterruptSlot(Arc<AtomicBool>);

impl Clone for InterruptSlot {
    fn clone(&self) -> Self {
        InterruptSlot(Arc::new(AtomicBool::new(self.0.load(Ordering::Relaxed))))
    }
}

/// The optional proof sink of a [`Solver`]. A clone of a solver has none (a
/// sink is an output channel, not state to duplicate).
#[derive(Default)]
struct ProofSlot(Option<Box<dyn ProofSink + Send>>);

impl Clone for ProofSlot {
    fn clone(&self) -> Self {
        ProofSlot(None)
    }
}

impl std::fmt::Debug for ProofSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Some(<proof sink>)" } else { "None" })
    }
}

/// The optional LRAT state of a [`Solver`] ([`Solver::set_lrat`]). A clone of a
/// solver has none, like the proof sink.
#[derive(Default)]
struct LratSlot(Option<Box<lrat::Lrat>>);

impl Clone for LratSlot {
    fn clone(&self) -> Self {
        LratSlot(None)
    }
}

impl std::fmt::Debug for LratSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Some(<LRAT sink>)" } else { "None" })
    }
}

/// The optional progress sink of a [`Solver`]. A clone of a solver has none,
/// like the proof sink.
#[derive(Default)]
struct ProgressSlot(Option<Box<dyn ProgressSink + Send>>);

impl Clone for ProgressSlot {
    fn clone(&self) -> Self {
        ProgressSlot(None)
    }
}

impl std::fmt::Debug for ProgressSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Some(<progress sink>)" } else { "None" })
    }
}

/// The outcome of [`Solver::minimize_core_limited`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreResult {
    /// The clause set is satisfiable under the assumptions.
    Sat,
    /// A limit stopped the first call, before the answer was known.
    Unknown,
    /// The clause set is UNSAT under the assumptions; `core` is a subset of them
    /// that is UNSAT too. With `minimal`, removing any one literal of `core` makes
    /// it satisfiable; without, a limit stopped some of the checks, and the
    /// literals whose check was stopped were kept.
    Unsat { core: Vec<Lit>, minimal: bool },
}

/// The iterator of [`Solver::models`]: one model per step, as one literal per
/// enumerated variable. Dropping it disables the blocking clauses (see
/// [`Solver::models`]).
#[derive(Debug)]
pub struct Models<'a, B: BranchHeuristic = Vsids, R: RestartPolicy = Luby, D: ReductionPolicy = ActivityReduction> {
    solver: &'a mut Solver<B, R, D>,
    assumptions: Vec<Lit>,
    vars: Vec<Var>,
    selector: Lit,
    done: bool,
    /// Variables this enumeration froze (see [`Solver::models`]); thawed on drop.
    thaw: Vec<Var>,
}

impl<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy> Iterator for Models<'_, B, R, D> {
    type Item = Vec<Lit>;

    fn next(&mut self) -> Option<Vec<Lit>> {
        if self.done {
            return None;
        }
        if self.solver.solve_with(&self.assumptions) == SolveResult::Unsat {
            self.done = true;
            return None;
        }
        let model = self.solver.model();
        let lits: Vec<Lit> = self.vars.iter().map(|&v| Lit::new(v, model[v.index()] != LBool::True)).collect();
        let block: Vec<Lit> = lits.iter().map(|&l| !l).collect();
        self.solver.add_clause_with_selector(self.selector, &block);
        Some(lits)
    }
}

impl<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy> Drop for Models<'_, B, R, D> {
    fn drop(&mut self) {
        self.solver.release_selector(self.selector);
        for &v in &self.thaw {
            self.solver.thaw(v);
        }
    }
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
///
/// # Lazy detaching (MiniSat's `OccLists`)
///
/// Removing a clause does not search the two watch lists for its watchers. The
/// clause is marked deleted and both lists are marked *dirty* (`smudge`); a dirty
/// list still holds watchers of deleted clauses until it is *cleaned*, which drops
/// them while keeping the order of the rest. All dirty lists are cleaned at the
/// start of every `propagate` (MiniSat 2.2's `watches.cleanAll()`) and before
/// garbage collection, so neither ever meets a watcher of a deleted clause.
///
/// # Components (phase 8)
///
/// The type parameters choose the decision heuristic `B`, the restart policy `R`
/// and the learnt-clause reduction policy `D`. The defaults make `Solver` (with no
/// parameters) the MiniSat 2.2 solver, built with [`Solver::new`] or
/// [`Solver::with_options`]; any other combination is built with
/// [`Solver::with_components`]:
///
/// ```
/// use oxisat::{Glucose, LbdReduction, Solver, SolverOptions, Vsids};
/// let mut s = Solver::<Vsids, Glucose, LbdReduction>::with_components(SolverOptions::default());
/// let x = s.new_var();
/// assert!(s.add_clause(&[x.pos_lit()]));
/// assert_eq!(s.solve(), oxisat::SolveResult::Sat);
/// ```
///
/// The component calls are statically dispatched (no `dyn`), so each combination is
/// compiled on its own.
#[derive(Clone, Debug)]
pub struct Solver<B: BranchHeuristic = Vsids, R: RestartPolicy = Luby, D: ReductionPolicy = ActivityReduction> {
    opts: SolverOptions,
    /// `false` once the clause set is known to be UNSAT.
    ok: bool,
    model: Vec<LBool>,
    /// The assumptions of the current [`Solver::solve_with`] call (MiniSat's
    /// `assumptions`); empty outside it and for [`Solver::solve`].
    assumptions: Vec<Lit>,
    /// MiniSat's `conflict`: after a [`Solver::solve_with`] that was UNSAT because
    /// of the assumptions, a clause of negated assumptions implied by the clauses.
    conflict: Vec<Lit>,
    stats: Stats,

    // Clause database.
    ca: ClauseAllocator,
    /// Problem clauses (size ≥ 2) attached to the watch lists.
    clauses: Vec<CRef>,
    /// Learnt clauses (size ≥ 2) attached to the watch lists.
    learnts: Vec<CRef>,
    /// Learnt unit clauses, in the order they were learnt. They are assigned at
    /// level 0 and not stored in the arena; kept so that [`Solver::learnt_clauses`]
    /// can report them.
    learnt_units: Vec<Lit>,
    /// Indexed by `Lit::index()`; see the convention above.
    watches: Vec<Vec<Watcher>>,
    /// `dirty[p.index()]`: `watches[p]` may hold watchers of deleted clauses.
    dirty: Vec<bool>,
    /// The dirty lists, possibly with duplicates (MiniSat's `dirties`).
    dirties: Vec<Lit>,
    /// Total literals of the attached problem clauses (MiniSat's `clauses_literals`).
    clauses_literals: u64,
    /// Total literals of the attached learnt clauses (MiniSat's `learnts_literals`).
    learnts_literals: u64,

    // Assignment state.
    /// Current value of each variable.
    assigns: Vec<LBool>,
    /// Decision level at which each assigned variable was assigned.
    level: Vec<u32>,
    /// The clause that implied each variable ([`CRef::UNDEF`] for decisions and
    /// level-0 units; MiniSat's `CRef_Undef`, which keeps the entry at 4 bytes where
    /// an `Option<CRef>` takes 8).
    ///
    /// Invariant used by [`Solver::analyze`]: if `reason[v] == cr` (not `UNDEF`) then
    /// `ca.lits(cr)[0]` is the literal of `v` that was implied. `propagate` enqueues
    /// `c[0]` only, and `search` enqueues `learnt[0]` with the learnt clause as reason.
    /// While `v` stays assigned nothing moves that literal: `propagate` only swaps
    /// `c[0]` and `c[1]` when `c[0]` is the literal just made false, which cannot be
    /// the (true) implied literal. A reason clause is never removed: `reduce_db`
    /// keeps locked clauses, and `remove_clause` clears the reason of a locked
    /// clause removed by `simplify` (at level 0, where reasons are not used).
    reason: Vec<CRef>,
    /// Assigned literals in assignment order.
    trail: Vec<Lit>,
    /// `trail_lim[d]` is the trail length when decision level `d + 1` began.
    trail_lim: Vec<usize>,
    /// Head of the propagation queue: `trail[qhead..]` are not yet propagated.
    qhead: usize,

    // Components.
    /// The decision heuristic (VSIDS by default: activities and the order heap).
    branch: B,
    /// The restart policy.
    restart: R,
    /// The learnt-clause reduction policy (with the clause activities).
    reduction: D,

    // Heuristics.
    /// Preferred sign of each variable when branching (`true` = negative literal).
    /// Starts `true` (MiniSat's default); phase saving updates it in `cancel_until`.
    polarity: Vec<bool>,
    /// Whether each variable may be branched on. Always `true` in this phase.
    decision: Vec<bool>,

    // Database management.
    /// Number of top-level assignments at the last `simplify` (−1 initially).
    simp_db_assigns: i64,
    /// Remaining propagations before `simplify` does work again.
    simp_db_props: i64,

    /// The state of MiniSat's random generator ([`drand`]), seeded from
    /// `SolverOptions::random_seed`.
    random_seed: f64,

    // Conflict analysis.
    /// Per-variable mark used by `analyze`; all `false` between calls.
    seen: Vec<bool>,
    /// MiniSat's `analyze_stack` (work list of `lit_redundant`).
    analyze_stack: Vec<Lit>,
    /// MiniSat's `analyze_toclear`: the variables whose `seen` mark `analyze` must clear.
    analyze_toclear: Vec<Lit>,
    /// The buffer `analyze` builds the learnt clause in; `search` hands it back after
    /// each conflict, so that no conflict allocates (MiniSat's `learnt_clause`).
    learnt_buf: Vec<Lit>,
    /// LBD computation (only used when a component needs LBDs): `lbd_stamp[level]
    /// == lbd_counter` marks the levels already counted (Glucose's `permDiff`).
    lbd_stamp: Vec<u64>,
    lbd_counter: u64,

    /// Print decisions, conflicts and learnt clauses to stderr (`OXISAT_TRACE=1`).
    trace: bool,

    /// Where the DRAT proof goes, if anywhere ([`Solver::set_proof`]).
    proof: ProofSlot,
    /// The empty clause has been written to the proof.
    proof_empty_written: bool,
    /// The LRAT proof state, if one is written ([`Solver::set_lrat`]). `None`
    /// costs the default solver one branch per `propagate`, conflict, added or
    /// removed clause.
    lrat: LratSlot,
    /// Number of [`Solver::add_clause`] calls so far (the LRAT ID of the next
    /// input clause is this plus one).
    added_clauses: u64,

    // Resource limits of `solve_limited` (MiniSat's `conflict_budget`,
    // `propagation_budget`, `asynch_interrupt`).
    /// Conflicts one [`Solver::solve_limited`] call may spend; `None` = no limit.
    conflict_budget: Option<u64>,
    /// Propagations one [`Solver::solve_limited`] call may spend; `None` = no limit.
    propagation_budget: Option<u64>,
    /// `stats.conflicts` at which the running `solve_limited` stops (`u64::MAX`: never).
    conflict_limit: u64,
    /// `stats.propagations` at which the running `solve_limited` stops (`u64::MAX`: never).
    propagation_limit: u64,
    /// Raised by an [`InterruptHandle`].
    interrupt: InterruptSlot,
    /// Wall-clock time one [`Solver::solve_limited`] call may spend; `None` = no limit.
    time_budget: Option<Duration>,
    /// When the running `solve_limited` stops (`None`: never).
    deadline: Option<Instant>,

    /// Where progress reports go, if anywhere ([`Solver::set_progress`]).
    progress: ProgressSlot,
    /// The progress schedule (MiniSat's `learntsize_adjust_confl` and
    /// `learntsize_adjust_cnt`, kept apart from the reduction policy's).
    progress_confl: f64,
    progress_cnt: i32,

    /// The preprocessor (MiniSat's `SimpSolver` state), if enabled with
    /// [`Solver::enable_preprocessing`]. `None` costs the default solver one
    /// branch in `new_var`, `add_clause`, `solve`, `simplify` and garbage collection.
    simp: Option<Box<simp::Simp>>,
}

impl<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy> Default for Solver<B, R, D> {
    fn default() -> Self {
        Self::with_components(SolverOptions::default())
    }
}

#[inline]
fn lit_value(assigns: &[LBool], l: Lit) -> LBool {
    let v = assigns[l.var().index()];
    if l.sign() { !v } else { v }
}

/// The value of `l`'s variable, `assigns[l.var()]`, without a bounds check.
///
/// # Safety
/// `l.var().index() < assigns.len()`.
#[inline(always)]
unsafe fn var_value(assigns: &[LBool], l: Lit) -> LBool {
    debug_assert!(l.var().index() < assigns.len());
    // SAFETY: in bounds (caller's contract).
    unsafe { *assigns.get_unchecked(l.var().index()) }
}

/// `ws[j] = w` without a bounds check: the write cursor of `Solver::propagate`.
///
/// # Safety
/// `j < ws.len()`.
#[inline(always)]
unsafe fn put_watcher(ws: &mut [Watcher], j: usize, w: Watcher) {
    debug_assert!(j < ws.len());
    // SAFETY: `j < ws.len()` (caller's contract).
    unsafe { *ws.get_unchecked_mut(j) = w };
}

/// The LBD of `lits` (the number of distinct decision levels among them), as
/// Glucose's `computeLBD`: level 0 counts as a level too.
#[inline]
fn compute_lbd(stamp: &mut [u64], counter: &mut u64, level: &[u32], lits: &[Lit]) -> u32 {
    *counter += 1;
    let mut n = 0;
    for l in lits {
        let lv = level[l.var().index()] as usize;
        if stamp[lv] != *counter {
            stamp[lv] = *counter;
            n += 1;
        }
    }
    n
}

/// The MiniSat 2.2 solver: [`Solver`] with its default components.
impl Solver {
    /// A MiniSat 2.2 solver with the default options.
    pub fn new() -> Solver {
        Solver::with_options(SolverOptions::default())
    }

    /// A MiniSat 2.2 solver (VSIDS, Luby restarts, activity-based reduction) with
    /// the given options; see [`Solver::with_components`].
    pub fn with_options(opts: SolverOptions) -> Solver {
        Solver::with_components(opts)
    }
}

impl<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy> Solver<B, R, D> {
    /// Whether some component needs the LBD of learnt clauses.
    const NEEDS_LBD: bool = R::NEEDS_LBD || D::STORES_LBD;

    /// A solver with the given options.
    ///
    /// If the environment variable `OXISAT_TRACE` is `1` at this point, the
    /// solver prints one line to stderr per event, for comparing runs:
    ///
    /// - `d <decisions> <level> <lit>`: a decision (DIMACS literal), with the value
    ///   of `stats.decisions` and the new decision level;
    /// - `c <conflicts> <level>`: a conflict at that decision level;
    /// - `l <bt_level> <lits...>`: the learnt clause (after minimisation, asserting
    ///   literal first) and the backjump level;
    /// - `r <restarts>`: a restart;
    /// - `a <level> <lit>`: an assumption made a decision by [`Solver::solve_with`]
    ///   (not counted in `stats.decisions`), with the new decision level.
    ///
    /// The components are created from `opts` ([`BranchHeuristic::from_options`]
    /// and its counterparts). For the default components use [`Solver::new`] or
    /// [`Solver::with_options`], which call this.
    pub fn with_components(opts: SolverOptions) -> Self {
        let trace = std::env::var_os("OXISAT_TRACE").is_some_and(|v| v == "1");
        Solver {
            opts,
            ok: true,
            model: Vec::new(),
            assumptions: Vec::new(),
            conflict: Vec::new(),
            stats: Stats::default(),
            ca: ClauseAllocator::new(),
            clauses: Vec::new(),
            learnts: Vec::new(),
            learnt_units: Vec::new(),
            watches: Vec::new(),
            dirty: Vec::new(),
            dirties: Vec::new(),
            clauses_literals: 0,
            learnts_literals: 0,
            assigns: Vec::new(),
            level: Vec::new(),
            reason: Vec::new(),
            trail: Vec::new(),
            trail_lim: Vec::new(),
            qhead: 0,
            branch: B::from_options(&opts),
            restart: R::from_options(&opts),
            reduction: D::from_options(&opts),
            polarity: Vec::new(),
            decision: Vec::new(),
            simp_db_assigns: -1,
            simp_db_props: 0,
            random_seed: opts.random_seed,
            seen: Vec::new(),
            analyze_stack: Vec::new(),
            analyze_toclear: Vec::new(),
            learnt_buf: Vec::new(),
            lbd_stamp: if Self::NEEDS_LBD { vec![0] } else { Vec::new() },
            lbd_counter: 0,
            trace,
            proof: ProofSlot(None),
            proof_empty_written: false,
            lrat: LratSlot(None),
            added_clauses: 0,
            conflict_budget: None,
            propagation_budget: None,
            conflict_limit: u64::MAX,
            propagation_limit: u64::MAX,
            interrupt: InterruptSlot::default(),
            time_budget: None,
            deadline: None,
            progress: ProgressSlot(None),
            progress_confl: 0.0,
            progress_cnt: 0,
            simp: None,
        }
    }

    /// The options this solver was created with.
    pub fn options(&self) -> &SolverOptions {
        &self.opts
    }

    /// The decision heuristic.
    pub fn branch_heuristic(&self) -> &B {
        &self.branch
    }

    /// The restart policy.
    pub fn restart_policy(&self) -> &R {
        &self.restart
    }

    /// The learnt-clause reduction policy.
    pub fn reduction_policy(&self) -> &D {
        &self.reduction
    }

    /// Sends the DRAT proof of this solver's work to `sink` (see [`crate::proof`]),
    /// replacing any previous sink. Set it before the first [`Solver::add_clause`]:
    /// the proof only covers what happens afterwards, and it is relative to the
    /// clauses added (the input CNF).
    ///
    /// The sink only observes; the search is identical with and without one.
    /// Without a sink the cost is one branch per learnt or removed clause.
    ///
    /// # Panics
    /// If an LRAT sink is set ([`Solver::set_lrat`]): a solver writes one proof.
    pub fn set_proof(&mut self, sink: Box<dyn ProofSink + Send>) {
        assert!(
            self.lrat.0.is_none(),
            "set_proof: an LRAT proof is set already (DRAT and LRAT cannot be combined)"
        );
        self.proof.0 = Some(sink);
    }

    /// Whether a proof sink is set.
    pub fn has_proof(&self) -> bool {
        self.proof.0.is_some()
    }

    /// Flushes the proof sink and reports the first write error since it was
    /// set. `Ok(())` without a sink. [`Solver::solve`] flushes on return too, but
    /// ignores the result, which is kept for this call.
    pub fn flush_proof(&mut self) -> std::io::Result<()> {
        match self.proof.0.as_mut() {
            Some(p) => p.flush(),
            None => Ok(()),
        }
    }

    /// Removes and returns the proof sink (not flushed).
    pub fn take_proof(&mut self) -> Option<Box<dyn ProofSink + Send>> {
        self.proof.0.take()
    }

    /// Sends progress reports to `sink` (MiniSat's table at `verbosity >= 1`; see
    /// [`crate::progress`]), replacing any previous sink. Not called for a
    /// solver without one; the search is the same with or without a sink.
    ///
    /// ```
    /// use oxisat::{ProgressTable, Solver};
    /// let mut s = Solver::new();
    /// s.set_progress(Box::new(ProgressTable::new(std::io::stderr(), "")));
    /// ```
    pub fn set_progress(&mut self, sink: Box<dyn ProgressSink + Send>) {
        self.progress.0 = Some(sink);
    }

    /// Removes and returns the progress sink.
    pub fn take_progress(&mut self) -> Option<Box<dyn ProgressSink + Send>> {
        self.progress.0.take()
    }

    /// Advances the progress schedule after a conflict; reports a row when it
    /// runs out (MiniSat's `if (--learntsize_adjust_cnt == 0) { ...; printf(...) }`).
    #[cold]
    #[inline(never)]
    fn progress_tick(&mut self) {
        self.progress_cnt -= 1;
        if self.progress_cnt != 0 {
            return;
        }
        self.progress_confl *= self.opts.learntsize_adjust_inc;
        self.progress_cnt = self.progress_confl as i32;
        let row = Progress {
            conflicts: self.stats.conflicts,
            vars: self.decision.iter().filter(|&&d| d).count() - self.trail_lim.first().copied().unwrap_or(self.trail.len()),
            clauses: self.clauses.len(),
            clause_literals: self.clauses_literals,
            learnt_limit: self.reduction.learnt_limit(),
            learnts: self.learnts.len(),
            learnt_literals: self.learnts_literals,
            estimate: self.progress_estimate(),
        };
        if let Some(p) = self.progress.0.as_mut() {
            p.progress(&row);
        }
    }

    /// MiniSat's `progressEstimate()`.
    fn progress_estimate(&self) -> f64 {
        let n = self.num_vars() as f64;
        let f = 1.0 / n;
        let mut progress = 0.0;
        let dl = self.decision_level();
        for i in 0..=dl {
            let beg = if i == 0 { 0 } else { self.trail_lim[i - 1] };
            let end = if i == dl { self.trail.len() } else { self.trail_lim[i] };
            progress += f.powi(i as i32) * (end - beg) as f64;
        }
        progress / n
    }

    /// Writes the empty clause to the proof, once. (An LRAT proof gets it where
    /// the contradiction is found, with its hints.)
    fn proof_empty_clause(&mut self) {
        debug_assert!(
            self.lrat.0.as_ref().is_none_or(|l| l.empty_written),
            "LRAT: UNSAT without an empty clause"
        );
        if let Some(p) = self.proof.0.as_mut()
            && !self.proof_empty_written
        {
            p.add(&[]);
            self.proof_empty_written = true;
        }
    }

    /// Creates a fresh variable (MiniSat's `newVar()` with the default sign and
    /// `dvar = true`): polarity `true`, a decision variable, announced to the
    /// decision heuristic (with VSIDS: activity 0, or `drand(seed) * 0.00001` with
    /// `rnd_init_act`, and inserted into the order heap).
    pub fn new_var(&mut self) -> Var {
        let v = Var(u32::try_from(self.assigns.len()).expect("too many variables"));
        assert!(v.0 < u32::MAX / 2, "too many variables");
        self.watches.push(Vec::new()); // positive literal
        self.watches.push(Vec::new()); // negative literal
        self.dirty.push(false);
        self.dirty.push(false);
        self.assigns.push(LBool::Undef);
        self.level.push(0);
        self.reason.push(CRef::UNDEF);
        self.seen.push(false);
        self.polarity.push(true);
        self.decision.push(true);
        if Self::NEEDS_LBD {
            // Levels go up to the number of variables.
            self.lbd_stamp.push(0);
        }
        self.branch.new_var(v, true, &mut self.random_seed);
        if self.simp.is_some() {
            self.simp_new_var(v);
        }
        v
    }

    pub fn num_vars(&self) -> usize {
        self.assigns.len()
    }

    /// Number of stored problem clauses, as MiniSat's `nClauses()`. After
    /// normalisation, tautologies and clauses satisfied at level 0 are dropped and
    /// unit clauses become level-0 assignments, so none of those are counted;
    /// `simplify` also removes problem clauses satisfied at level 0.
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
    /// With the preprocessor on ([`Solver::enable_preprocessing`]), a clause
    /// that contains an eliminated variable first brings the variable back (see
    /// [`Solver::is_eliminated`]).
    ///
    /// # Panics
    /// If a literal refers to a variable not created with [`Solver::new_var`];
    /// if a literal's variable is eliminated while a proof sink is set (see
    /// [`Solver::is_eliminated`]).
    pub fn add_clause(&mut self, lits: &[Lit]) -> bool {
        assert_eq!(self.decision_level(), 0, "add_clause must be called at decision level 0");
        self.added_clauses += 1;
        let id = if self.lrat.0.is_some() { self.lrat_input_id() } else { 0 };
        if !self.ok {
            return false;
        }
        for l in lits {
            assert!(l.var().index() < self.num_vars(), "literal {l} uses an undeclared variable");
        }
        self.add_given_clause(lits, id)
    }

    /// [`Solver::add_clause`] after the checks: an input clause, or a selector
    /// lemma already written to the proof. `id` is its LRAT ID (0 without LRAT).
    fn add_given_clause(&mut self, lits: &[Lit], id: u64) -> bool {
        if self.simp.is_some() {
            self.revive_lits(lits);
            return self.simp_add_clause(lits, false, &[id]);
        }
        self.add_clause_core(lits, false, &[id])
    }

    /// MiniSat's `Solver::addClause_` (the caller has checked `ok` and the
    /// variables). `derived`: the clause is not an input clause but one the
    /// preprocessor derived (a resolvent), so the proof gets the clause as
    /// stored (after level-0 simplification) as a lemma, and no deletion.
    ///
    /// `hints` (LRAT only): for a given clause, its ID alone; for a derived
    /// clause, the IDs of the clauses it follows from (after the units of its
    /// literals false at level 0, which are added here).
    fn add_clause_core(&mut self, lits: &[Lit], derived: bool, hints: &[u64]) -> bool {
        let mut ps = lits.to_vec();
        ps.sort_unstable();
        // As MiniSat: `p` is the last kept literal; sorting puts `x`, `¬x` side by side.
        let mut p: Option<Lit> = None;
        let mut j = 0;
        let mut dropped_false = false;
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
            } else if v == LBool::False {
                dropped_false = true;
            }
        }
        ps.truncate(j);

        let lrat_id = if self.lrat.0.is_some() {
            self.lrat_add_clause(lits, &ps, derived, dropped_false, hints)
        } else {
            0
        };

        // Proof (as MiniSat's DRUP patch): a clause shortened by level-0 false
        // literals is added in its short form and the original is deleted. If
        // nothing is left, the short form is the empty clause and the proof ends
        // there (the deletion is left out).
        if derived {
            if let Some(proof) = self.proof.0.as_mut() {
                proof.add(&ps);
                if ps.is_empty() {
                    self.proof_empty_written = true;
                }
            }
        } else if dropped_false && let Some(proof) = self.proof.0.as_mut() {
            proof.add(&ps);
            if ps.is_empty() {
                self.proof_empty_written = true;
            } else {
                let mut orig = lits.to_vec();
                orig.sort_unstable();
                orig.dedup();
                proof.delete(&orig);
            }
        }

        match ps.len() {
            0 => {
                self.ok = false;
                self.proof_empty_clause();
                false
            }
            1 => {
                if lrat_id != 0 {
                    self.lrat_set_unit(ps[0].var(), lrat_id);
                }
                self.unchecked_enqueue(ps[0], None);
                self.ok = self.propagate().is_none();
                if !self.ok {
                    self.proof_empty_clause();
                }
                self.ok
            }
            _ => {
                let cr = self.ca.alloc(&ps, false);
                if lrat_id != 0 {
                    self.ca.set_id(cr, lrat_id);
                }
                self.clauses.push(cr);
                self.attach_clause(cr);
                true
            }
        }
    }

    /// Solves the clause set added so far (MiniSat's `solve()`, without
    /// assumptions); the same as `solve_with(&[])`. Returns at decision level 0, so
    /// more clauses can be added and `solve` called again.
    pub fn solve(&mut self) -> SolveResult {
        self.solve_with(&[])
    }

    /// Solves the clause set under `assumptions`, literals that must all be true
    /// in the model (MiniSat's `solve(const vec<Lit>& assumps)` and `solve_()`).
    ///
    /// The assumptions are decided first, in the given order, one decision level
    /// each, before the decision heuristic is asked; they are not added to the
    /// clause set and hold for this call only. Returns at decision level 0.
    ///
    /// - `Sat`: [`Solver::model`] satisfies the clauses and every assumption.
    /// - `Unsat` because of the assumptions: [`Solver::conflict`] is a non-empty
    ///   clause of negated assumptions, implied by the clauses; the solver stays
    ///   [`okay`](Solver::okay), so it can be called again (with other
    ///   assumptions, or after adding clauses). No empty clause goes to the proof.
    /// - `Unsat` without the assumptions mattering (the clause set itself is
    ///   UNSAT): `conflict` is empty, `okay()` becomes `false` and the empty clause
    ///   is written to the proof, as with [`Solver::solve`].
    ///
    /// This call always decides: it ignores the budgets and the interrupt flag of
    /// [`Solver::solve_limited`] (and leaves them as they are; MiniSat's `solve`
    /// clears the budgets with `budgetOff()` instead).
    ///
    /// # State carried across calls
    ///
    /// As in MiniSat, one solver keeps what it learnt from one call to the next:
    /// the learnt clauses, the decision heuristic's scores (VSIDS activities and
    /// their increment), the saved phases, the clause activities and the random
    /// generator. That usually helps a sequence of related queries. A sequence of
    /// *independent* queries can suffer instead: the activities of the previous
    /// queries steer the search of the next one, and a query whose answer is
    /// `Unsat` can then take orders of magnitude more conflicts than on a new
    /// solver. In that case call [`Solver::reset_heuristic`] (and, if wanted,
    /// [`Solver::reset_phases`]) before each query, which keeps the learnt clauses
    /// but forgets the scores, or build a new solver per query. Even a new solver
    /// has a heavy tail on hard queries; [`Solver::solve_limited`] stops a call
    /// after a budget, so that it can be retried (for example after a reset) or
    /// given up.
    ///
    /// # Preprocessing
    ///
    /// With the preprocessor on ([`Solver::enable_preprocessing`]), the call
    /// first runs [`Solver::eliminate`] (see [`Solver::set_simp_on_solve`]) with
    /// the variables of the assumptions frozen for the call, as MiniSat's
    /// `SimpSolver::solve`; an assumption on an eliminated variable revives it
    /// (see [`Solver::is_eliminated`]). On SAT the model is extended to the
    /// eliminated variables.
    ///
    /// # Panics
    /// If an assumption refers to a variable not created with [`Solver::new_var`];
    /// if an assumption's variable must be revived while a proof sink is set.
    ///
    /// ```
    /// use oxisat::{SolveResult, Solver};
    /// let mut s = Solver::new();
    /// let (a, b) = (s.new_var(), s.new_var());
    /// s.add_clause(&[a.neg_lit(), b.pos_lit()]); // a → b
    /// assert_eq!(s.solve_with(&[a.pos_lit(), b.neg_lit()]), SolveResult::Unsat);
    /// assert!(s.conflict().contains(&a.neg_lit()) && s.okay());
    /// assert_eq!(s.solve_with(&[a.pos_lit()]), SolveResult::Sat);
    /// ```
    pub fn solve_with(&mut self, assumptions: &[Lit]) -> SolveResult {
        self.solve_internal::<false>(assumptions).expect("a search without limits always decides")
    }

    /// [`Solver::solve_with`] under the resource limits: the conflict budget
    /// ([`Solver::set_conflict_budget`]), the propagation budget
    /// ([`Solver::set_propagation_budget`]) and the interrupt flag
    /// ([`Solver::interrupt_handle`]). MiniSat's `solveLimited`.
    ///
    /// Returns `Some(result)` exactly as `solve_with` would, or `None` if a limit
    /// stopped the search first (MiniSat's `l_Undef`). After `None`:
    ///
    /// - the solver is back at decision level 0 and still [`okay`](Solver::okay);
    ///   nothing is written to the proof besides the learnt clauses;
    /// - [`Solver::model`] and [`Solver::conflict`] are empty;
    /// - the learnt clauses, activities and saved phases are kept, so calling
    ///   `solve_limited` (or `solve_with`) again goes on from that state — with a
    ///   fresh budget, a new restart sequence and a new learnt-clause limit, as any
    ///   call does;
    /// - [`Solver::stats`] includes the work done before stopping.
    ///
    /// The limits are checked where MiniSat checks them: before each decision
    /// (after unit propagation found no conflict) and after each restart. A
    /// search can therefore overshoot the conflict budget by the few conflicts it
    /// meets in a row, and an interrupt takes effect after at most one round of
    /// propagation. With no budget set and the flag lowered, `solve_limited`
    /// searches exactly as `solve_with` (same answer, same statistics).
    ///
    /// # Panics
    /// As [`Solver::solve_with`].
    ///
    /// ```
    /// use oxisat::{SolveResult, Solver};
    /// // The pigeonhole formula PHP(7, 6): UNSAT, and hard enough not to finish in 10 conflicts.
    /// let (p, h) = (7, 6);
    /// let mut s = Solver::new();
    /// let x: Vec<Vec<_>> = (0..p).map(|_| (0..h).map(|_| s.new_var()).collect()).collect();
    /// for i in 0..p {
    ///     s.add_clause(&x[i].iter().map(|v| v.pos_lit()).collect::<Vec<_>>());
    /// }
    /// for j in 0..h {
    ///     for i in 0..p {
    ///         for k in i + 1..p {
    ///             s.add_clause(&[x[i][j].neg_lit(), x[k][j].neg_lit()]);
    ///         }
    ///     }
    /// }
    /// s.set_conflict_budget(Some(10));
    /// assert_eq!(s.solve_limited(&[]), None); // stopped after about 10 conflicts
    /// assert!(s.okay());
    /// s.set_conflict_budget(None);
    /// assert_eq!(s.solve_limited(&[]), Some(SolveResult::Unsat)); // goes on to the end
    /// ```
    ///
    /// A time limit is a thread that raises the interrupt flag:
    ///
    /// ```
    /// use std::time::Duration;
    /// use oxisat::Solver;
    /// let mut s = Solver::new();
    /// // ... add clauses ...
    /// let handle = s.interrupt_handle();
    /// let timer = std::thread::spawn(move || {
    ///     std::thread::sleep(Duration::from_secs(10));
    ///     handle.interrupt();
    /// });
    /// match s.solve_limited(&[]) {
    ///     Some(result) => println!("{result:?}"),
    ///     None => println!("timed out"),
    /// }
    /// // The flag stays raised once set: lower it before the next limited call.
    /// // (A real program would also stop the timer instead of waiting for it.)
    /// # drop(timer);
    /// s.clear_interrupt();
    /// ```
    pub fn solve_limited(&mut self, assumptions: &[Lit]) -> Option<SolveResult> {
        self.conflict_limit = self.conflict_budget.map_or(u64::MAX, |b| self.stats.conflicts.saturating_add(b));
        self.propagation_limit = self.propagation_budget.map_or(u64::MAX, |b| self.stats.propagations.saturating_add(b));
        self.deadline = self.time_budget.and_then(|t| Instant::now().checked_add(t));
        let r = self.solve_internal::<true>(assumptions);
        self.deadline = None;
        r
    }

    /// Sets the number of conflicts that each later [`Solver::solve_limited`] call
    /// may spend, counted from the start of that call; `None` removes the limit.
    ///
    /// MiniSat's `setConfBudget(x)` stores `conflicts + x` at the time it is
    /// called, so its budget is shared by the `solveLimited` calls that follow
    /// until it is set again. Here every call gets the whole budget, which is the
    /// same as MiniSat when the budget is set right before each call (the usual
    /// pattern), and lets a stopped search be resumed by simply calling again.
    pub fn set_conflict_budget(&mut self, budget: Option<u64>) {
        self.conflict_budget = budget;
    }

    /// Sets the number of propagations (as counted by
    /// [`Stats::propagations`]) that each later [`Solver::solve_limited`] call may
    /// spend, counted from the start of that call; `None` removes the limit.
    /// MiniSat's `setPropBudget`, with the per-call meaning of
    /// [`Solver::set_conflict_budget`].
    pub fn set_propagation_budget(&mut self, budget: Option<u64>) {
        self.propagation_budget = budget;
    }

    /// Sets the wall-clock time that each later [`Solver::solve_limited`] call may
    /// spend, measured from the start of that call; `None` removes the limit. Not
    /// in MiniSat (whose `main` limits CPU time with `setrlimit` instead).
    ///
    /// The clock ([`Instant`]) is read where the other limits are checked: before
    /// each decision and after each restart. A long run of conflicts, or one long
    /// unit propagation, can therefore overshoot the time by that much, and a time
    /// spent in [`Solver::add_clause`] or [`Solver::simplify`] is not limited.
    /// [`Solver::solve`] and [`Solver::solve_with`] ignore it.
    ///
    /// ```
    /// use std::time::Duration;
    /// use oxisat::Solver;
    /// let mut s = Solver::new();
    /// // ... add clauses ...
    /// s.set_time_budget(Some(Duration::from_secs(10)));
    /// match s.solve_limited(&[]) {
    ///     Some(result) => println!("{result:?}"),
    ///     None => println!("timed out"), // call again to go on, with a fresh 10 s
    /// }
    /// ```
    pub fn set_time_budget(&mut self, budget: Option<Duration>) {
        self.time_budget = budget;
    }

    /// The time budget per [`Solver::solve_limited`] call.
    pub fn time_budget(&self) -> Option<Duration> {
        self.time_budget
    }

    /// Removes the three budgets: conflicts, propagations and time (MiniSat's
    /// `budgetOff()`, which has no time budget). The interrupt flag is not
    /// touched.
    pub fn budget_off(&mut self) {
        self.conflict_budget = None;
        self.propagation_budget = None;
        self.time_budget = None;
    }

    /// The conflict budget per [`Solver::solve_limited`] call.
    pub fn conflict_budget(&self) -> Option<u64> {
        self.conflict_budget
    }

    /// The propagation budget per [`Solver::solve_limited`] call.
    pub fn propagation_budget(&self) -> Option<u64> {
        self.propagation_budget
    }

    /// A handle to this solver's interrupt flag, for stopping
    /// [`Solver::solve_limited`] from another thread (MiniSat's `interrupt()`).
    /// See [`InterruptHandle`].
    pub fn interrupt_handle(&self) -> InterruptHandle {
        InterruptHandle(Arc::clone(&self.interrupt.0))
    }

    /// Lowers the interrupt flag (MiniSat's `clearInterrupt()`).
    pub fn clear_interrupt(&self) {
        self.interrupt.0.store(false, Ordering::Relaxed);
    }

    /// MiniSat's `withinBudget()`.
    #[inline]
    fn within_budget(&self) -> bool {
        !self.interrupt.0.load(Ordering::Relaxed)
            && self.stats.conflicts < self.conflict_limit
            && self.stats.propagations < self.propagation_limit
            && self.deadline.is_none_or(|d| Instant::now() < d)
    }

    /// MiniSat's `solve_()`. With `LIMITED`, stops (returning `None`) when
    /// [`Solver::within_budget`] fails; without, never returns `None`, and the
    /// search does not test the limits at all.
    fn solve_internal<const LIMITED: bool>(&mut self, assumptions: &[Lit]) -> Option<SolveResult> {
        if self.simp.is_some() {
            return self.simp_solve::<LIMITED>(assumptions);
        }
        self.solve_core::<LIMITED>(assumptions)
    }

    /// MiniSat's `Solver::solve_()`: the search, without the preprocessor's part.
    fn solve_core<const LIMITED: bool>(&mut self, assumptions: &[Lit]) -> Option<SolveResult> {
        self.model.clear();
        self.conflict.clear();
        if !self.ok {
            return Some(SolveResult::Unsat);
        }
        for l in assumptions {
            assert!(l.var().index() < self.num_vars(), "assumption {l} uses an undeclared variable");
        }
        self.assumptions.clear();
        self.assumptions.extend_from_slice(assumptions);

        self.reduction.solve_start(self.num_clauses());
        self.restart.solve_start();
        if let Some(p) = self.progress.0.as_mut() {
            self.progress_confl = self.opts.learntsize_adjust_start_confl as f64;
            self.progress_cnt = self.progress_confl as i32;
            p.solve_start();
        }
        let status = loop {
            self.restart.search_start();
            match self.search::<LIMITED>() {
                Some(s) => break Some(s),
                None => {
                    // MiniSat: `if (!withinBudget()) break;` before counting the restart.
                    if LIMITED && !self.within_budget() {
                        break None;
                    }
                    self.restart.on_restart();
                    self.stats.restarts += 1;
                    if self.trace {
                        eprintln!("r {}", self.stats.restarts);
                    }
                }
            }
        };

        if let Some(p) = self.progress.0.as_mut() {
            p.solve_end();
        }
        self.cancel_until(0);
        self.assumptions.clear();
        // MiniSat: `if (status == l_False && conflict.size() == 0) ok = false;` An
        // UNSAT answer that depends on the assumptions leaves the solver usable,
        // and is not a refutation of the clause set, so no empty clause is written.
        // A stopped search (`None`) changes neither.
        if status == Some(SolveResult::Unsat) && self.conflict.is_empty() {
            self.ok = false;
            self.proof_empty_clause();
        }
        if let Some(p) = self.proof.0.as_mut() {
            // A failure stays in the sink and is reported by `flush_proof`.
            let _ = p.flush();
        }
        if let Some(l) = self.lrat.0.as_mut() {
            // Likewise, reported by `flush_lrat`.
            let _ = l.sink.flush();
        }
        status
    }

    /// Forgets the decision heuristic's scores, so that the next search branches
    /// as a new solver with the same clauses would. Not in MiniSat.
    ///
    /// The heuristic is put back into the state it has in a new solver
    /// ([`BranchHeuristic::reset`]; with [`Vsids`]: every activity 0, or the same
    /// random initial value as a new solver with
    /// [`rnd_init_act`](SolverOptions::rnd_init_act), and the increment back to 1;
    /// with [`Vmtf`](crate::Vmtf): the creation order), and the random generator is
    /// reseeded with [`SolverOptions::random_seed`] before that, so that the
    /// random initial activities and the random decisions that follow are those of
    /// a new solver too.
    ///
    /// The learnt clauses, the clause activities, the saved phases (see
    /// [`Solver::reset_phases`]) and the statistics are kept. With the saved phases
    /// also reset and no learnt clauses, the next search makes the same decisions
    /// and conflicts as a new solver, provided the clauses are in the same state —
    /// earlier propagation reorders literals and watches, which can change the
    /// order in which implications are found. See [`Solver::solve_with`] for when
    /// this helps.
    ///
    /// # Panics
    /// If called above decision level 0 (never the case between calls).
    pub fn reset_heuristic(&mut self) {
        assert_eq!(self.decision_level(), 0, "reset_heuristic must be called at decision level 0");
        self.random_seed = self.opts.random_seed;
        self.branch.reset(&self.assigns, &self.decision, &mut self.random_seed);
    }

    /// Sets every saved phase back to its initial value (`true`, i.e. branch on the
    /// negative literal first, MiniSat's default), as in a new solver. Not in
    /// MiniSat. See [`Solver::reset_heuristic`].
    pub fn reset_phases(&mut self) {
        self.polarity.fill(true);
    }

    /// After a [`Solver::solve_with`] that returned `Unsat` because of the
    /// assumptions, MiniSat's `conflict`: a clause made of negations of
    /// assumptions such that the clause set implies it — so the clause set is
    /// UNSAT together with the assumptions whose negation appears in it (a subset
    /// of all the assumptions, not necessarily minimal). Empty otherwise, in
    /// particular when the clause set itself is UNSAT.
    pub fn conflict(&self) -> &[Lit] {
        &self.conflict
    }

    /// The satisfying assignment from the last successful [`Solver::solve`] or
    /// [`Solver::solve_with`], indexed by variable. Empty if the last call was UNSAT.
    ///
    /// With the preprocessor ([`Solver::enable_preprocessing`]), the values of
    /// the eliminated variables are computed from the clauses removed with them
    /// (MiniSat's `extendModel`), so the model satisfies the clauses as added.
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

    /// The learnt clauses currently known, read-only: first the stored learnt
    /// clauses (size ≥ 2; those not yet removed by `reduce_db` or `simplify`, in
    /// database order, which `reduce_db` permutes), then every learnt unit (as
    /// one-literal slices, in learning order). The literal order inside a stored
    /// clause is whatever propagation has left it in.
    pub fn learnt_clauses(&self) -> impl Iterator<Item = &[Lit]> + '_ {
        self.learnts
            .iter()
            .map(|&cr| self.ca.lits(cr))
            .chain(self.learnt_units.iter().map(std::slice::from_ref))
    }

    /// The value `lit` is fixed to at decision level 0: `Some(true)` or
    /// `Some(false)` if the clause set implies `lit` or `¬lit` by what the solver
    /// has assigned at level 0, `None` otherwise. Not in MiniSat (where
    /// `value(lit)` between calls gives the same). See [`Solver::fixed_literals`].
    ///
    /// `None` for a variable eliminated by the preprocessor
    /// ([`Solver::is_eliminated`]).
    ///
    /// # Panics
    /// If `lit` refers to a variable not created with [`Solver::new_var`].
    pub fn fixed_value(&self, lit: Lit) -> Option<bool> {
        assert!(lit.var().index() < self.num_vars(), "literal {lit} uses an undeclared variable");
        debug_assert_eq!(self.decision_level(), 0);
        if self.is_eliminated(lit.var()) {
            return None;
        }
        self.value(lit).to_bool()
    }

    /// The literals assigned at decision level 0, in the order they were assigned
    /// (the level-0 part of MiniSat's trail). Each one is implied by the clause
    /// set. Not in MiniSat.
    ///
    /// Between calls the solver is always at level 0, and the level-0 assignment
    /// is closed under unit propagation: [`Solver::add_clause`] assigns a unit
    /// clause (or a clause that level-0 values shorten to one literal) at once
    /// and propagates it before returning, and a clause of two or more unassigned
    /// literals cannot become unit without a later assignment, which is
    /// propagated in turn. So a unit just added, and everything unit propagation
    /// derives from it, is visible here at once; there is nothing to propagate
    /// first.
    ///
    /// The set grows, and never shrinks:
    ///
    /// - [`Solver::add_clause`]: units and their consequences, as above;
    /// - [`Solver::solve`], [`Solver::solve_with`], [`Solver::solve_limited`]:
    ///   learnt unit clauses and their consequences (also when the call was
    ///   stopped, or UNSAT because of the assumptions). Assumptions and what they
    ///   imply are never fixed;
    /// - [`Solver::simplify`] assigns nothing new (it removes clauses satisfied at
    ///   level 0).
    ///
    /// Once [`okay`](Solver::okay) is `false` the clause set is UNSAT, so every
    /// literal is implied; the list is then only what was assigned before the
    /// contradiction was found, and should not be relied on.
    ///
    /// With the preprocessor, [`Solver::fixed_value`] is `None` for an eliminated
    /// variable. Learnt clauses that contain a variable are kept when it is
    /// eliminated (as in MiniSat), so in an incremental run such a clause can
    /// still fix it at level 0; this list (a slice of the trail) then shows that
    /// literal, which is implied by the clause set all the same.
    ///
    /// ```
    /// use oxisat::Solver;
    /// let mut s = Solver::new();
    /// let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
    /// s.add_clause(&[a.neg_lit(), b.pos_lit()]); // a → b
    /// s.add_clause(&[b.neg_lit(), c.neg_lit()]); // b → ¬c
    /// assert_eq!(s.fixed_value(c.pos_lit()), None);
    /// s.add_clause(&[a.pos_lit()]); // propagated at once
    /// assert_eq!(s.fixed_literals(), &[a.pos_lit(), b.pos_lit(), c.neg_lit()]);
    /// assert_eq!(s.fixed_value(c.pos_lit()), Some(false));
    /// ```
    pub fn fixed_literals(&self) -> &[Lit] {
        let end = self.trail_lim.first().copied().unwrap_or(self.trail.len());
        &self.trail[..end]
    }

    /// Creates a selector: a new variable whose positive literal `s` switches the
    /// clauses added with [`Solver::add_clause_with_selector`] (an activation
    /// literal). Not in MiniSat; it is the usual MiniSat idiom of a fresh variable
    /// added negated to the clauses it guards.
    ///
    /// - `s` among the assumptions of a call: the guarded clauses hold in that call;
    /// - `s` not among them: the guarded clauses are free (the solver can satisfy
    ///   them by setting `s` false), so the call behaves as without them, apart
    ///   from what the search learns on the way;
    /// - [`Solver::release_selector`]: adds the unit clause `¬s`, which disables the
    ///   guarded clauses for good (`simplify` then removes them as satisfied).
    ///
    /// With the preprocessor the selector's variable is frozen
    /// ([`Solver::freeze`]), so that it is never eliminated.
    ///
    /// A selector must appear only through these methods (negated in clauses,
    /// positive in assumptions). Then every guarded clause and the final `¬s`
    /// are RAT on `¬s` (no clause contains `s`), and the methods write them to
    /// the DRAT or LRAT proof with `¬s` first (in LRAT without hints), so a
    /// proof written by a solver that uses selectors still checks against the
    /// original CNF.
    ///
    /// ```
    /// use oxisat::{SolveResult, Solver};
    /// let mut s = Solver::new();
    /// let x = s.new_var();
    /// let sel = s.new_selector();
    /// s.add_clause_with_selector(sel, &[x.pos_lit()]); // x, while sel is assumed
    /// assert_eq!(s.solve_with(&[sel, x.neg_lit()]), SolveResult::Unsat);
    /// assert_eq!(s.solve_with(&[x.neg_lit()]), SolveResult::Sat); // not assumed: free
    /// s.release_selector(sel); // gone for good
    /// assert_eq!(s.solve_with(&[x.neg_lit()]), SolveResult::Sat);
    /// ```
    pub fn new_selector(&mut self) -> Lit {
        let v = self.new_var();
        self.freeze(v);
        v.pos_lit()
    }

    /// Adds the clause `¬selector ∨ lits`: `lits` holds only while `selector` is
    /// assumed (see [`Solver::new_selector`]). With a proof sink (DRAT or LRAT), the clause is
    /// first written to the proof as a lemma, with `¬selector` first (the RAT
    /// pivot). Returns as [`Solver::add_clause`].
    ///
    /// # Panics
    /// As [`Solver::add_clause`].
    pub fn add_clause_with_selector(&mut self, selector: Lit, lits: &[Lit]) -> bool {
        let mut c = Vec::with_capacity(lits.len() + 1);
        c.push(!selector);
        c.extend_from_slice(lits);
        self.add_lemma(&c)
    }

    /// Adds the unit clause `¬selector`, disabling for good the clauses guarded
    /// by `selector` (see [`Solver::new_selector`]); written to the proof first,
    /// as a RAT lemma. Returns as [`Solver::add_clause`].
    pub fn release_selector(&mut self, selector: Lit) -> bool {
        self.add_lemma(&[!selector])
    }

    /// Adds a clause that the original CNF does not contain but that is RAT on
    /// its first literal: written to the proof as an addition, then added as by
    /// [`Solver::add_clause`].
    ///
    /// With LRAT, the lemma takes the next derived-clause ID and is written
    /// without hints (a RAT step that no clause contradicts); it does not take
    /// an input-clause ID.
    fn add_lemma(&mut self, c: &[Lit]) -> bool {
        assert_eq!(self.decision_level(), 0, "add_clause must be called at decision level 0");
        for l in c {
            assert!(l.var().index() < self.num_vars(), "literal {l} uses an undeclared variable");
        }
        if !self.ok {
            return false;
        }
        if self.simp.is_some() {
            // Before the lemma goes to the proof (which makes revival panic).
            self.revive_lits(c);
        }
        if let Some(p) = self.proof.0.as_mut() {
            p.add(c);
        }
        let id = if self.lrat.0.is_some() { self.lrat_add_lemma(c, &[]) } else { 0 };
        self.add_given_clause(c, id)
    }

    /// Shrinks the assumptions of an UNSAT call to a minimal UNSAT subset: one
    /// from which no literal can be removed without the clause set becoming
    /// satisfiable under the rest (a minimal core — irreducible, not necessarily
    /// the smallest). Returns `None` if the clause set is satisfiable under
    /// `assumptions`, and `Some(vec![])` if it is UNSAT without them. Not in
    /// MiniSat.
    ///
    /// The method solves under `assumptions`, takes the assumptions named in
    /// [`Solver::conflict`] and then removes them one at a time (the deletion
    /// method): a literal whose removal leaves the rest UNSAT is dropped, and the
    /// candidates are cut down to the new conflict; one whose removal makes the
    /// rest SAT is kept, and stays necessary since the core only shrinks. This
    /// takes at most one [`Solver::solve_with`] call per literal of the first
    /// conflict, plus one. The literals come back in the order of `assumptions`.
    ///
    /// The clause set is not changed (the calls only add learnt clauses);
    /// afterwards [`Solver::model`] and [`Solver::conflict`] are those of the last
    /// internal call. With the preprocessor, the variables of `assumptions` are
    /// frozen for all the calls (eliminated ones are revived first; see
    /// [`Solver::is_eliminated`]) and thawed afterwards, unless they were frozen
    /// before. [`Solver::minimize_core_limited`] is the version under the
    /// budgets.
    ///
    /// ```
    /// use oxisat::Solver;
    /// let mut s = Solver::new();
    /// let (a, b, c, d) = (s.new_var(), s.new_var(), s.new_var(), s.new_var());
    /// s.add_clause(&[a.neg_lit(), b.neg_lit()]); // ¬(a ∧ b)
    /// s.add_clause(&[c.neg_lit(), d.neg_lit()]); // ¬(c ∧ d)
    /// let core = s.minimize_core(&[a.pos_lit(), b.pos_lit(), c.pos_lit(), d.pos_lit()]).unwrap();
    /// assert!(core == [a.pos_lit(), b.pos_lit()] || core == [c.pos_lit(), d.pos_lit()]);
    /// assert_eq!(s.minimize_core(&[a.pos_lit(), c.pos_lit()]), None); // SAT
    /// ```
    ///
    /// # Panics
    /// As [`Solver::solve_with`].
    pub fn minimize_core(&mut self, assumptions: &[Lit]) -> Option<Vec<Lit>> {
        match self.minimize_core_internal::<false>(assumptions) {
            CoreResult::Sat => None,
            CoreResult::Unsat { core, minimal } => {
                debug_assert!(minimal);
                Some(core)
            }
            CoreResult::Unknown => unreachable!("a search without limits always decides"),
        }
    }

    /// [`Solver::minimize_core`] with every call made by
    /// [`Solver::solve_limited`], so that each one is under the budgets and the
    /// interrupt flag (each call gets the whole budget). Not in MiniSat.
    ///
    /// - [`CoreResult::Unknown`]: the first call was stopped;
    /// - [`CoreResult::Sat`]: satisfiable under `assumptions`;
    /// - [`CoreResult::Unsat`]: `core` is UNSAT. A literal whose check was stopped
    ///   is kept, and `minimal` is then `false`; with `minimal` true every check
    ///   was decided and the core is minimal as with `minimize_core`.
    pub fn minimize_core_limited(&mut self, assumptions: &[Lit]) -> CoreResult {
        self.minimize_core_internal::<true>(assumptions)
    }

    fn minimize_core_internal<const LIMITED: bool>(&mut self, assumptions: &[Lit]) -> CoreResult {
        // With the preprocessor, the assumptions stay frozen for all the calls, so
        // that none of them is eliminated between two calls.
        let thaw = self.freeze_for_call(assumptions.iter().map(|l| l.var()));
        let r = self.minimize_core_calls::<LIMITED>(assumptions);
        for v in thaw {
            self.thaw(v);
        }
        r
    }

    fn minimize_core_calls<const LIMITED: bool>(&mut self, assumptions: &[Lit]) -> CoreResult {
        let solve = |s: &mut Self, a: &[Lit]| if LIMITED { s.solve_limited(a) } else { Some(s.solve_with(a)) };
        match solve(self, assumptions) {
            None => return CoreResult::Unknown,
            Some(SolveResult::Sat) => return CoreResult::Sat,
            Some(SolveResult::Unsat) => {}
        }
        // The assumptions named by the conflict clause, in the order given (the
        // conflict holds their negations), without repeats.
        let in_conflict = |s: &Self, cand: &[Lit]| -> Vec<Lit> {
            let mut out: Vec<Lit> = Vec::new();
            for &l in cand {
                if s.conflict.contains(&!l) && !out.contains(&l) {
                    out.push(l);
                }
            }
            out
        };
        let mut unknown = in_conflict(self, assumptions);
        let mut necessary: Vec<Lit> = Vec::new();
        let mut minimal = true;
        let mut trial = Vec::with_capacity(unknown.len());
        // Test the candidates from the last; `necessary` are kept.
        while let Some(x) = unknown.pop() {
            trial.clear();
            trial.extend_from_slice(&necessary);
            trial.extend_from_slice(&unknown);
            match solve(self, &trial) {
                Some(SolveResult::Sat) => necessary.push(x),
                None => {
                    necessary.push(x);
                    minimal = false;
                }
                Some(SolveResult::Unsat) => {
                    if self.conflict.is_empty() {
                        // The clause set itself is UNSAT.
                        necessary.clear();
                        unknown.clear();
                        break;
                    }
                    // Every necessary literal is in the new conflict (otherwise
                    // the core without it would be UNSAT); keep only the
                    // candidates it names.
                    let c = &self.conflict;
                    unknown.retain(|&l| c.contains(&!l));
                }
            }
        }
        let core = assumptions
            .iter()
            .copied()
            .filter(|l| necessary.contains(l))
            .fold(Vec::new(), |mut v, l| {
                if !v.contains(&l) {
                    v.push(l);
                }
                v
            });
        CoreResult::Unsat { core, minimal }
    }

    /// Enumerates the models of the clause set under `assumptions`, distinct on
    /// the variables of `projection` (`None`: every variable that exists when the
    /// enumeration starts), up to `limit` of them (`None`: all). Each model is
    /// returned as one literal per variable, true in the model: the literals of
    /// `projection` in its order, or of every variable in index order. Not in
    /// MiniSat. See [`Solver::models`] for the iterator this collects and for how
    /// the solver is left.
    ///
    /// ```
    /// use oxisat::Solver;
    /// let mut s = Solver::new();
    /// let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
    /// s.add_clause(&[a.pos_lit(), b.pos_lit()]); // a ∨ b
    /// assert_eq!(s.enumerate_models(&[], Some(&[a, b]), None).len(), 3);
    /// assert_eq!(s.enumerate_models(&[], None, None).len(), 6); // c is free
    /// assert_eq!(s.enumerate_models(&[c.pos_lit()], None, Some(2)).len(), 2);
    /// assert_eq!(s.enumerate_models(&[], Some(&[a, b]), None).len(), 3); // as before
    /// ```
    pub fn enumerate_models(&mut self, assumptions: &[Lit], projection: Option<&[Var]>, limit: Option<usize>) -> Vec<Vec<Lit>> {
        let it = self.models(assumptions, projection);
        match limit {
            Some(n) => it.take(n).collect(),
            None => it.collect(),
        }
    }

    /// An iterator over the models of the clause set under `assumptions`,
    /// distinct on the variables of `projection` (see
    /// [`Solver::enumerate_models`] for the shape of each item). Not in MiniSat.
    ///
    /// Each step is a [`Solver::solve_with`] call; after a model, a blocking
    /// clause — the negation of the model on the projected variables — is added,
    /// guarded by a selector `a` created for this enumeration
    /// ([`Solver::new_selector`]): the clause is `¬a ∨ block`, and every call
    /// assumes `a` after `assumptions`. The iterator ends when the call is UNSAT.
    /// When it is dropped (exhausted or not), `¬a` is added
    /// ([`Solver::release_selector`]), which disables every blocking clause: the
    /// solver again has the solutions it had before, on the original variables,
    /// and keeps the clauses it learnt. With a proof sink, the blocking clauses
    /// and `¬a` are written as RAT lemmas (`¬a` first), so an UNSAT answer found
    /// afterwards still has a proof that checks against the original CNF.
    ///
    /// The enumeration creates one variable (`a`), fixed false at the end; the
    /// variables created later, and the models of a later enumeration without a
    /// projection, include it. If the clause set itself is UNSAT, the iterator
    /// is empty and the solver stays not [`okay`](Solver::okay).
    ///
    /// With the preprocessor, the enumerated variables are frozen while the
    /// iterator lives and thawed when it is dropped (unless they were frozen
    /// before); eliminated ones are revived first (see
    /// [`Solver::is_eliminated`]). Without a projection every variable is
    /// enumerated, so every eliminated variable is revived.
    ///
    /// # Panics
    /// If an assumption or a projected variable was not created with
    /// [`Solver::new_var`]; if a projected variable must be revived while a
    /// proof sink is set.
    pub fn models<'a>(&'a mut self, assumptions: &[Lit], projection: Option<&[Var]>) -> Models<'a, B, R, D> {
        for v in projection.unwrap_or(&[]) {
            assert!(v.index() < self.num_vars(), "projected variable {v} was not created");
        }
        let vars: Vec<Var> = match projection {
            Some(p) => p.to_vec(),
            None => (0..self.num_vars() as u32).map(Var).collect(),
        };
        let thaw = self.freeze_for_call(vars.iter().copied());
        let selector = self.new_selector();
        let mut assumptions = assumptions.to_vec();
        assumptions.push(selector);
        Models {
            solver: self,
            assumptions,
            vars,
            selector,
            done: false,
            thaw,
        }
    }

    /// MiniSat's `simplify()`: at decision level 0, propagates, then (unless
    /// nothing changed since the last call, or the propagation budget since then is
    /// not used up) removes the learnt clauses — and, with `remove_satisfied`, the
    /// problem clauses — that are satisfied at level 0, and rebuilds the order heap.
    ///
    /// Returns `false` if the clause set is now known to be UNSAT.
    ///
    /// # Panics
    /// If called above decision level 0 (never the case between `solve` calls).
    pub fn simplify(&mut self) -> bool {
        assert_eq!(self.decision_level(), 0, "simplify must be called at decision level 0");

        if !self.ok || self.propagate().is_some() {
            self.ok = false;
            self.proof_empty_clause();
            return false;
        }

        if self.n_assigns() as i64 == self.simp_db_assigns || self.simp_db_props > 0 {
            return true;
        }

        // Remove satisfied clauses.
        self.remove_satisfied(true);
        // MiniSat's `SimpSolver` turns `remove_satisfied` off while it simplifies.
        if self.opts.remove_satisfied && self.simp.as_ref().is_none_or(|s| !s.use_simplification) {
            self.remove_satisfied(false);
        }
        self.check_garbage();
        self.rebuild_order_heap();

        self.simp_db_assigns = self.n_assigns() as i64;
        // (MiniSat: "shouldn't depend on stats really, but it will do for now")
        self.simp_db_props = (self.clauses_literals + self.learnts_literals) as i64;
        true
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

    #[inline]
    fn n_assigns(&self) -> usize {
        self.trail.len()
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
        self.reason[v] = from.unwrap_or(CRef::UNDEF);
        self.trail.push(p);
    }

    /// MiniSat's `attachClause`; see the watch-list convention on [`Solver`].
    fn attach_clause(&mut self, cr: CRef) {
        let c = self.ca.lits(cr);
        debug_assert!(c.len() >= 2);
        let (c0, c1) = (c[0], c[1]);
        self.watches[(!c0).index()].push(Watcher { cref: cr, blocker: c1 });
        self.watches[(!c1).index()].push(Watcher { cref: cr, blocker: c0 });
        if self.ca.learnt(cr) {
            self.learnts_literals += c.len() as u64;
        } else {
            self.clauses_literals += c.len() as u64;
        }
    }

    /// MiniSat's `OccLists::smudge`.
    #[inline]
    fn smudge(&mut self, p: Lit) {
        if !self.dirty[p.index()] {
            self.dirty[p.index()] = true;
            self.dirties.push(p);
        }
    }

    /// MiniSat's `OccLists::clean`: drops the watchers of deleted clauses, keeping
    /// the order of the others.
    fn clean_watches(&mut self, p: Lit) {
        let ca = &self.ca;
        self.watches[p.index()].retain(|w| !ca.deleted(w.cref));
        self.dirty[p.index()] = false;
    }

    /// MiniSat's `OccLists::cleanAll`.
    fn clean_all_watches(&mut self) {
        for i in 0..self.dirties.len() {
            // `dirties` may contain duplicates, so check whether it is already cleaned.
            let p = self.dirties[i];
            if self.dirty[p.index()] {
                self.clean_watches(p);
            }
        }
        self.dirties.clear();
    }

    /// MiniSat's `detachClause(cr, strict = false)`: lazy detaching. The watchers
    /// stay in place; both lists are smudged and cleaned before their next use.
    fn detach_clause_lazy(&mut self, cr: CRef) {
        let c = self.ca.lits(cr);
        debug_assert!(c.len() >= 2);
        let (c0, c1, len) = (c[0], c[1], c.len() as u64);
        self.smudge(!c0);
        self.smudge(!c1);
        if self.ca.learnt(cr) {
            self.learnts_literals -= len;
        } else {
            self.clauses_literals -= len;
        }
    }

    /// MiniSat's `locked`: the clause is the reason of its first literal.
    #[inline]
    fn locked(&self, cr: CRef) -> bool {
        let c0 = self.ca.lits(cr)[0];
        self.value(c0) == LBool::True && self.reason[c0.var().index()] == cr
    }

    /// MiniSat's `removeClause`: detach lazily, clear a reason pointing at the
    /// clause, mark it deleted and free its words.
    ///
    /// The proof deletion is written first, while the clause's literals are still
    /// readable: they are its literals at the time of removal.
    ///
    /// A locked clause (the reason of an assigned literal) is only ever removed at
    /// level 0, by `simplify`: `reduce_db` skips locked clauses. A DRAT checker
    /// sees that deletion as the deletion of a (pseudo) unit clause, which
    /// `drat-trim` ignores by default.
    fn remove_clause(&mut self, cr: CRef) {
        self.remove_clause_impl(cr, true);
    }

    /// [`Solver::remove_clause`]; the deletion goes to the proof if `write_proof`.
    fn remove_clause_impl(&mut self, cr: CRef, write_proof: bool) {
        debug_assert!(self.decision_level() == 0 || !self.locked(cr), "a locked clause removed above level 0");
        if write_proof {
            if let Some(p) = self.proof.0.as_mut() {
                p.delete(self.ca.lits(cr));
            } else if self.lrat.0.is_some() {
                self.lrat_delete(self.ca.id(cr));
            }
        }
        self.detach_clause_lazy(cr);
        // Don't leave pointers to freed memory.
        if self.locked(cr) {
            let v = self.ca.lits(cr)[0].var().index();
            self.reason[v] = CRef::UNDEF;
        }
        self.ca.set_deleted(cr);
        self.ca.free(cr);
    }

    /// MiniSat's `satisfied`.
    fn satisfied(&self, cr: CRef) -> bool {
        self.ca.lits(cr).iter().any(|&l| self.value(l) == LBool::True)
    }

    /// MiniSat's `removeSatisfied`, on `learnts` or `clauses`.
    fn remove_satisfied(&mut self, learnt: bool) {
        let mut cs = std::mem::take(if learnt { &mut self.learnts } else { &mut self.clauses });
        let mut j = 0;
        for i in 0..cs.len() {
            let cr = cs[i];
            if self.satisfied(cr) {
                self.remove_clause(cr);
                if learnt {
                    self.stats.removed_learnts += 1;
                }
            } else {
                cs[j] = cr;
                j += 1;
            }
        }
        cs.truncate(j);
        if learnt {
            self.learnts = cs;
        } else {
            self.clauses = cs;
        }
    }

    /// MiniSat's `rebuildOrderHeap`, delegated to the decision heuristic.
    fn rebuild_order_heap(&mut self) {
        self.branch.rebuild(&self.assigns, &self.decision);
    }

    /// Undoes every assignment above decision level `level` and puts the
    /// unassigned variables back to the decision heuristic (VSIDS: into the order
    /// heap), walking the trail from the
    /// end as MiniSat's `cancelUntil` does. Watch lists are left as they are.
    ///
    /// Phase saving, as MiniSat: with `phase_saving == 2` every unassigned
    /// variable remembers the sign it had; with `phase_saving == 1` only those
    /// assigned strictly after the decision of the current (highest) level, i.e.
    /// at trail positions `c > trail_lim.last()`.
    fn cancel_until(&mut self, level: usize) {
        if self.decision_level() <= level {
            return;
        }
        let lim = self.trail_lim[level];
        let last_lim = *self.trail_lim.last().expect("decision level > 0");
        let phase_saving = self.opts.phase_saving;
        for c in (lim..self.trail.len()).rev() {
            let p = self.trail[c];
            let x = p.var();
            self.assigns[x.index()] = LBool::Undef;
            self.reason[x.index()] = CRef::UNDEF;
            if phase_saving > 1 || (phase_saving == 1 && c > last_lim) {
                self.polarity[x.index()] = p.sign();
            }
            self.branch.unassign(x, &self.decision);
        }
        self.qhead = lim;
        self.trail.truncate(lim);
        self.trail_lim.truncate(level);
    }

    /// MiniSat's `pickBranchLit`: with probability `random_var_freq` a random
    /// element of the order heap (left in the heap), otherwise — or if that one is
    /// assigned or not a decision variable — the unassigned decision variable of
    /// highest activity; then its saved polarity (`true` = negative literal), or a
    /// random one with `rnd_pol`.
    ///
    /// The calls to [`drand`] are made in MiniSat's order: one on every call
    /// (whatever `random_var_freq` is), one more inside [`irand`] when the random
    /// pick is tried, and one for the polarity with `rnd_pol` when a variable is
    /// returned.
    ///
    /// The variable is chosen by the decision heuristic ([`BranchHeuristic::pick`]);
    /// the above describes [`Vsids`].
    fn pick_branch_lit(&mut self) -> Option<Lit> {
        let v = self.branch.pick(PickContext {
            assigns: &self.assigns,
            decision: &self.decision,
            seed: &mut self.random_seed,
            random_var_freq: self.opts.random_var_freq,
            rnd_decisions: &mut self.stats.rnd_decisions,
        })?;
        debug_assert!(self.assigns[v.index()].is_undef() && self.decision[v.index()]);
        let sign = if self.opts.rnd_pol {
            drand(&mut self.random_seed) < 0.5
        } else {
            self.polarity[v.index()]
        };
        Some(Lit::new(v, sign))
    }

    /// Propagates all enqueued facts. Returns the conflicting clause, if any.
    /// On a conflict the queue is emptied (`qhead = trail.len()`).
    ///
    /// A port of MiniSat 2.2's `Solver::propagate`; `i` and `j` are its read and
    /// write cursors over the watch list. As there, all dirty watch lists are
    /// cleaned first, so no watcher of a deleted clause is ever visited.
    #[inline]
    pub(crate) fn propagate(&mut self) -> Option<CRef> {
        let confl = self.propagate_core();
        if self.lrat.0.is_some() && self.trail_lim.is_empty() {
            self.lrat_level0(confl);
        }
        confl
    }

    /// [`Solver::propagate`] without the LRAT bookkeeping (MiniSat's `propagate`).
    fn propagate_core(&mut self) -> Option<CRef> {
        let mut confl = None;
        let mut num_props = 0u64;
        self.clean_all_watches();
        // `unchecked_enqueue`'s level; propagation does not open decision levels.
        let current_level = self.decision_level() as u32;
        // Disjoint borrows of the fields the loop touches: the compiler then knows
        // that pushing to a watch list cannot move `assigns`, the arena or the trail,
        // and keeps their pointers in registers.
        // SAFETY (every `var_value` below): each literal read here comes from a clause
        // or a watcher, and `add_clause` only stores literals of declared variables
        // (learnt clauses are made of literals already on the trail), so its variable
        // indexes `assigns`, which has one entry per variable.
        let Solver {
            ca,
            watches,
            assigns,
            level,
            reason,
            trail,
            qhead,
            ..
        } = self;
        // As slices: their lengths and data pointers stay in registers.
        let (assigns, level, reason) = (assigns.as_mut_slice(), level.as_mut_slice(), reason.as_mut_slice());
        while *qhead < trail.len() {
            let p = trail[*qhead]; // `p` is the enqueued fact to propagate
            *qhead += 1;
            num_props += 1;
            // Taken out so that clauses can be read while other lists are pushed to.
            // No watcher is pushed back into `watches[p]` during the loop: a new watch
            // is never false, while `¬p` is.
            let mut ws = std::mem::take(&mut watches[p.index()]);
            let false_lit = !p;
            let end = ws.len();
            let mut i = 0;
            let mut j = 0;
            'next_clause: while i < end {
                // SAFETY (this and every `put_watcher` below): `j <= i < end == ws.len()`
                // holds throughout the loop, and `j` only advances together with `i`
                // or after `i` has passed the watcher being written back.
                let wi = unsafe { *ws.get_unchecked(i) };
                // Try to avoid inspecting the clause.
                let blocker = wi.blocker;
                if unsafe { var_value(assigns, blocker) }.is_true_for(blocker) {
                    unsafe { put_watcher(&mut ws, j, wi) };
                    j += 1;
                    i += 1;
                    continue;
                }

                // Make sure the false literal is c[1].
                let cr = wi.cref;
                debug_assert!(!ca.deleted(cr), "watcher of a deleted clause in a clean list");
                // SAFETY: `cr` comes from a watcher in a clean list, so it refers to a live
                // clause of `ca`: `clean_all_watches` above dropped the watchers of deleted
                // clauses, and garbage collection relocates every watcher it keeps.
                let c = unsafe { ca.lits_mut_unchecked(cr) };
                // `c01` is `c[0..2]`, `rest` is `c[2..]`; one length check for the clause.
                let (c01, rest) = c.split_at_mut(2);
                if c01[0] == false_lit {
                    c01[0] = c01[1];
                    c01[1] = false_lit;
                }
                debug_assert_eq!(c01[1], false_lit);
                i += 1;

                // If the 0th watch is true, the clause is already satisfied.
                let first = c01[0];
                let w = Watcher { cref: cr, blocker: first };
                if first != blocker && unsafe { var_value(assigns, first) }.is_true_for(first) {
                    // SAFETY: `j < i <= end` (`i` was advanced past this watcher).
                    unsafe { put_watcher(&mut ws, j, w) };
                    j += 1;
                    continue;
                }

                // Look for a new watch.
                for q in rest.iter_mut() {
                    if !unsafe { var_value(assigns, *q) }.is_false_for(*q) {
                        c01[1] = *q;
                        *q = false_lit;
                        debug_assert_ne!((!c01[1]).index(), p.index());
                        watches[(!c01[1]).index()].push(w);
                        continue 'next_clause;
                    }
                }

                // No new watch: the clause is unit under the assignment, or conflicting.
                // SAFETY: `j < i <= end`, as above.
                unsafe { put_watcher(&mut ws, j, w) };
                j += 1;
                if unsafe { var_value(assigns, first) }.is_false_for(first) {
                    confl = Some(cr);
                    *qhead = trail.len();
                    // Copy the remaining watches.
                    ws.copy_within(i..end, j);
                    j += end - i;
                    i = end;
                } else {
                    // `unchecked_enqueue(first, Some(cr))`, on the borrowed fields.
                    let v = first.var().index();
                    debug_assert!(assigns[v].is_undef());
                    assigns[v] = LBool::from_bool(!first.sign());
                    level[v] = current_level;
                    reason[v] = cr;
                    trail.push(first);
                }
            }
            ws.truncate(j);
            debug_assert!(watches[p.index()].is_empty());
            watches[p.index()] = ws;
        }
        self.stats.propagations += num_props;
        self.simp_db_props -= num_props as i64;
        confl
    }

    /// First-UIP conflict analysis with learnt-clause minimisation: a
    /// line-by-line port of MiniSat 2.2's `Solver::analyze`.
    ///
    /// Returns the learnt clause and the backjump level. `learnt[0]` is the
    /// asserting literal (the negation of the first UIP), the only literal at the
    /// current decision level. If the clause has two or more literals, `learnt[1]`
    /// has the highest decision level among `learnt[1..]` and that level is the
    /// backjump level, so that after `cancel_until` the clause can be watched on
    /// `learnt[0]` (unassigned) and `learnt[1]` (the last literal to become
    /// unassigned on a later backjump). A unit clause backjumps to level 0.
    ///
    /// As MiniSat: every learnt clause met (the conflict clause and the reasons) is
    /// reported to the reduction policy (MiniSat's `claBumpActivity`) before its
    /// literals are scanned, and every variable newly marked `seen` (above level 0)
    /// is bumped in the decision heuristic (MiniSat's `varBumpActivity`) before
    /// being classified. Minimisation does not bump. With an LBD-storing reduction
    /// policy, the LBD of each learnt clause met (if above 2) is recomputed and
    /// lowered if it shrank.
    ///
    /// Minimisation (`ccmin_mode`), on `learnt[1..]`:
    /// - 2 (deep): a literal is dropped if [`Solver::lit_redundant`] shows it is
    ///   implied by the other literals of the clause;
    /// - 1 (basic): a literal is dropped if every literal of its reason clause
    ///   (other than itself) is `seen` or at level 0;
    /// - 0: no minimisation.
    ///
    /// Updates `max_literals` (length before minimisation) and `tot_literals`
    /// (after).
    ///
    /// Relies on the invariant documented on `reason`: the implied literal of a
    /// reason clause is at position 0, so it is skipped (`j` starts at 1) once `p`
    /// is defined.
    fn analyze(&mut self, confl: CRef) -> (Vec<Lit>, usize) {
        let current = self.decision_level();
        debug_assert!(current > 0);
        let mut path_c = 0usize;
        let mut p: Option<Lit> = None;
        let mut out_learnt = std::mem::take(&mut self.learnt_buf);
        out_learnt.clear();
        out_learnt.push(Lit(0)); // (leave room for the asserting literal)
        let mut index = self.trail.len();
        let mut confl = Some(confl);

        loop {
            let cr = confl.expect("analyze: a literal at the current level other than the UIP has no reason");
            if self.ca.learnt(cr) {
                self.reduction.on_clause_used(&mut self.ca, &self.learnts, cr);
                if D::STORES_LBD {
                    // Glucose: recompute the LBD of a used learnt clause; keep it if smaller.
                    let old = self.ca.lbd(cr);
                    if old > 2 {
                        let lbd = compute_lbd(&mut self.lbd_stamp, &mut self.lbd_counter, &self.level, self.ca.lits(cr));
                        if lbd < old {
                            self.ca.set_lbd(cr, lbd);
                        }
                    }
                }
            }
            let c = self.ca.lits(cr);
            debug_assert!(p.is_none_or(|p| c[0] == p), "reason clause must have its implied literal at c[0]");
            let start = if p.is_none() { 0 } else { 1 };
            for &q in &c[start..] {
                let v = q.var().index();
                if !self.seen[v] && self.level[v] > 0 {
                    self.branch.bump(q.var());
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
            confl = self.reason[lit.var().index()].get();
            self.seen[lit.var().index()] = false;
            path_c -= 1;
            if path_c == 0 {
                break;
            }
        }
        out_learnt[0] = !p.expect("analyze visits at least one literal");

        // Simplify the conflict clause.
        self.analyze_toclear.clear();
        self.analyze_toclear.extend_from_slice(&out_learnt);
        let n = out_learnt.len();
        let mut j;
        match self.opts.ccmin_mode {
            2 => {
                // Maintain an abstraction of the levels involved in the conflict.
                let mut abstract_levels = 0u32;
                for &l in &out_learnt[1..] {
                    abstract_levels |= abstract_level(self.level[l.var().index()]);
                }
                j = 1;
                for i in 1..n {
                    let l = out_learnt[i];
                    if self.reason[l.var().index()] == CRef::UNDEF || !self.lit_redundant(l, abstract_levels) {
                        out_learnt[j] = l;
                        j += 1;
                    }
                }
            }
            1 => {
                j = 1;
                for i in 1..n {
                    let l = out_learnt[i];
                    match self.reason[l.var().index()].get() {
                        None => {
                            out_learnt[j] = l;
                            j += 1;
                        }
                        Some(r) => {
                            let c = self.ca.lits(r);
                            for &q in &c[1..] {
                                let v = q.var().index();
                                if !self.seen[v] && self.level[v] > 0 {
                                    out_learnt[j] = l;
                                    j += 1;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            _ => j = n,
        }
        self.stats.max_literals += n as u64;
        out_learnt.truncate(j);
        self.stats.tot_literals += out_learnt.len() as u64;

        // Find the correct backtrack level.
        let bt_level = if out_learnt.len() == 1 {
            0
        } else {
            // Find the first literal assigned at the next-highest level.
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

        // ('seen' is now cleared.)
        for l in &self.analyze_toclear {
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

    /// MiniSat's `analyzeFinal(p, out_conflict)`. `¬p` is an assumption found
    /// false, i.e. `p` is true under the current assignment. Fills `conflict` with
    /// `p` and the negations of the decisions that `p` depends on, found by walking
    /// the trail back through the reasons; these decisions are all assumptions,
    /// since the heuristic is not asked before every assumption is decided.
    /// Level-0 literals are skipped (they follow from the clauses alone), so with
    /// `p` true at level 0 the conflict is the unit `[p]`.
    fn analyze_final(&mut self, p: Lit) {
        self.conflict.clear();
        self.conflict.push(p);
        if self.decision_level() == 0 {
            return;
        }
        self.seen[p.var().index()] = true;
        for i in (self.trail_lim[0]..self.trail.len()).rev() {
            let x = self.trail[i].var().index();
            if self.seen[x] {
                match self.reason[x].get() {
                    None => {
                        debug_assert!(self.level[x] > 0);
                        self.conflict.push(!self.trail[i]);
                    }
                    Some(cr) => {
                        for &q in &self.ca.lits(cr)[1..] {
                            if self.level[q.var().index()] > 0 {
                                self.seen[q.var().index()] = true;
                            }
                        }
                    }
                }
                self.seen[x] = false;
            }
        }
        self.seen[p.var().index()] = false;
    }

    /// MiniSat's `litRedundant`: checks whether `p` (a literal of the learnt
    /// clause, with a reason) is implied by the other `seen` literals, by a
    /// depth-first walk over reason clauses. `abstract_levels` (the union of
    /// [`abstract_level`] over the clause) lets the walk give up early on a
    /// literal whose level cannot occur in the clause.
    ///
    /// On success every literal visited stays `seen` and is appended to
    /// `analyze_toclear` (so later calls can use them as known-redundant); on
    /// failure the marks made by this call are undone.
    fn lit_redundant(&mut self, p: Lit, abstract_levels: u32) -> bool {
        self.analyze_stack.clear();
        self.analyze_stack.push(p);
        let top = self.analyze_toclear.len();
        while let Some(&last) = self.analyze_stack.last() {
            let r = self.reason[last.var().index()].get().expect("lit_redundant: literal without a reason");
            self.analyze_stack.pop();
            let c = self.ca.lits(r);
            for &q in &c[1..] {
                let v = q.var().index();
                if !self.seen[v] && self.level[v] > 0 {
                    if self.reason[v] != CRef::UNDEF && (abstract_level(self.level[v]) & abstract_levels) != 0 {
                        self.seen[v] = true;
                        self.analyze_stack.push(q);
                        self.analyze_toclear.push(q);
                    } else {
                        for l in &self.analyze_toclear[top..] {
                            self.seen[l.var().index()] = false;
                        }
                        self.analyze_toclear.truncate(top);
                        return false;
                    }
                }
            }
        }
        true
    }

    /// MiniSat's `reduceDB`, with the order and the choice made by the reduction
    /// policy (see [`crate::reduction`]). With [`ActivityReduction`]: sorts the
    /// learnt clauses with `reduceDB_lt` (binary clauses last, the rest by
    /// increasing activity) and removes, among the clauses that are neither binary
    /// nor locked, those in the first half and those whose activity is below
    /// `cla_inc / learnts.len()`.
    fn reduce_db(&mut self) {
        self.reduction.begin_reduce(self.learnts.len(), self.stats.conflicts);

        let mut learnts = std::mem::take(&mut self.learnts);
        {
            let (ca, reduction) = (&self.ca, &self.reduction);
            sort_by_lt(&mut learnts, &mut |x: CRef, y: CRef| reduction.lt(ca, x, y));
        }
        // Don't delete locked clauses; the policy decides on the rest.
        let n = learnts.len();
        let mut j = 0;
        for i in 0..n {
            let cr = learnts[i];
            if self.reduction.removable(&self.ca, cr, i, n) && !self.locked(cr) {
                self.remove_clause(cr);
                self.stats.removed_learnts += 1;
            } else {
                learnts[j] = cr;
                j += 1;
            }
        }
        learnts.truncate(j);
        self.learnts = learnts;
        self.stats.reduce_dbs += 1;
        self.check_garbage();
    }

    /// MiniSat's `checkGarbage()`.
    fn check_garbage(&mut self) {
        self.check_garbage_frac(self.opts.garbage_frac);
    }

    /// MiniSat's `checkGarbage(gf)`.
    fn check_garbage_frac(&mut self, gf: f64) {
        if self.ca.wasted() as f64 > self.ca.len_words() as f64 * gf {
            self.garbage_collect();
        }
    }

    /// MiniSat's `garbageCollect`: copies every live clause into a new arena sized
    /// for the live words, then swaps it in.
    fn garbage_collect(&mut self) {
        let mut to = ClauseAllocator::with_capacity(self.ca.len_words() - self.ca.wasted());
        to.clause_ids = self.ca.clause_ids;
        if self.simp.is_some() {
            // MiniSat's `SimpSolver::garbageCollect`.
            self.clean_up_clauses();
            to.extra_clause_field = self.ca.extra_clause_field;
            self.simp_reloc(&mut to);
        }
        self.reloc_all(&mut to);
        self.ca = to;
        self.stats.gcs += 1;
        if cfg!(debug_assertions) {
            self.check_invariants();
        }
    }

    /// MiniSat's `relocAll`: relocates, in this order, every watcher, the reason of
    /// every assigned variable, the learnt clauses and the problem clauses.
    fn reloc_all(&mut self, to: &mut ClauseAllocator) {
        // All watchers. Cleaning first drops every watcher of a deleted clause.
        self.clean_all_watches();
        for ws in self.watches.iter_mut() {
            for w in ws.iter_mut() {
                self.ca.reloc(&mut w.cref, to);
            }
        }

        // All reasons. A reason not yet relocated through a watcher must still be
        // locked (the clause is the reason of its first literal) to be kept; MiniSat
        // leaves any other reason as is, here it is cleared so that no dangling
        // reference survives.
        for i in 0..self.trail.len() {
            let v = self.trail[i].var().index();
            if let Some(r) = self.reason[v].get() {
                if self.ca.reloced(r) || (!self.ca.deleted(r) && self.locked(r)) {
                    let mut r = r;
                    self.ca.reloc(&mut r, to);
                    self.reason[v] = r;
                } else {
                    self.reason[v] = CRef::UNDEF;
                }
            }
        }

        // All learnt.
        for cr in self.learnts.iter_mut() {
            self.ca.reloc(cr, to);
        }

        // All original.
        for cr in self.clauses.iter_mut() {
            self.ca.reloc(cr, to);
        }
    }

    /// Checks the clause-database invariants, panicking on a violation. Called
    /// after every garbage collection in debug builds.
    ///
    /// - every watcher in a clean list points to a live clause (in a dirty list it
    ///   may also point to a deleted one, not yet cleaned);
    /// - the live clauses are exactly `clauses ∪ learnts`, each watched by its
    ///   first two literals, once each, and nothing else is watched;
    /// - every reason clause is live and has its implied literal at `c[0]`;
    /// - `clauses_literals`, `learnts_literals` and the arena accounting add up.
    pub(crate) fn check_invariants(&self) {
        let mut expected: Vec<(usize, CRef)> = Vec::new();
        let mut words = 0usize;
        let (mut clause_lits, mut learnt_lits) = (0u64, 0u64);
        for (&cr, learnt) in self.clauses.iter().map(|c| (c, false)).chain(self.learnts.iter().map(|c| (c, true))) {
            assert!(!self.ca.deleted(cr), "clause {cr:?} in the database is deleted");
            assert!(!self.ca.reloced(cr), "clause {cr:?} in the database is a forwarding stub");
            assert_eq!(self.ca.learnt(cr), learnt, "clause {cr:?} is in the wrong list");
            let c = self.ca.lits(cr);
            assert!(c.len() >= 2);
            expected.push(((!c[0]).index(), cr));
            expected.push(((!c[1]).index(), cr));
            words += self.ca.words(cr);
            assert_eq!(self.ca.has_lbd(cr), learnt && D::STORES_LBD, "clause {cr:?}: LBD word");
            if learnt {
                learnt_lits += c.len() as u64;
            } else {
                clause_lits += c.len() as u64;
            }
        }
        assert_eq!(clause_lits, self.clauses_literals, "clauses_literals");
        assert_eq!(learnt_lits, self.learnts_literals, "learnts_literals");
        assert_eq!(
            words,
            self.ca.len_words() - self.ca.wasted() - self.ca.lost(),
            "live words vs arena accounting"
        );

        let mut actual: Vec<(usize, CRef)> = Vec::new();
        for (li, ws) in self.watches.iter().enumerate() {
            for w in ws {
                assert!(!self.ca.reloced(w.cref), "watcher of a relocated clause");
                if self.ca.deleted(w.cref) {
                    assert!(self.dirty[li], "watcher of a deleted clause in a clean list");
                    continue;
                }
                actual.push((li, w.cref));
            }
        }
        expected.sort_unstable();
        actual.sort_unstable();
        assert_eq!(actual, expected, "watch lists vs clause database");

        for &p in &self.trail {
            // The preprocessor strengthens clauses in place, also reasons of
            // level-0 literals (as MiniSat), which are never read.
            if self.simp.is_some() && self.level[p.var().index()] == 0 {
                continue;
            }
            if let Some(r) = self.reason[p.var().index()].get() {
                assert!(!self.ca.deleted(r) && !self.ca.reloced(r), "reason of {p} is not live");
                assert_eq!(self.ca.lits(r)[0], p, "reason of {p} does not have it at c[0]");
            }
        }
    }

    /// MiniSat 2.2's `Solver::search(nof_conflicts)`: CDCL until a model is found
    /// (`Some(Sat)`), the clause set is refuted (`Some(Unsat)`), or the restart
    /// policy asks for a restart (`None`; with [`Luby`], when `nof_conflicts`
    /// conflicts have happened in this call). Fills `model` on SAT; on a restart
    /// returns at level 0.
    ///
    /// With `LIMITED` (from [`Solver::solve_limited`]) it also returns `None`, at
    /// level 0, when [`Solver::within_budget`] fails at the same point (MiniSat's
    /// `nof_conflicts >= 0 && conflictC >= nof_conflicts || !withinBudget()`).
    fn search<const LIMITED: bool>(&mut self) -> Option<SolveResult> {
        debug_assert!(self.ok);
        loop {
            if let Some(confl) = self.propagate() {
                // CONFLICT
                self.stats.conflicts += 1;
                if self.trace {
                    eprintln!("c {} {}", self.stats.conflicts, self.decision_level());
                }
                if self.decision_level() == 0 {
                    return Some(SolveResult::Unsat);
                }
                let trail_len = self.trail.len();
                let (learnt, bt_level) = self.analyze(confl);
                // The LBD, while the levels of the learnt literals are still those
                // of the conflict.
                let lbd = if Self::NEEDS_LBD {
                    compute_lbd(&mut self.lbd_stamp, &mut self.lbd_counter, &self.level, &learnt)
                } else {
                    0
                };
                if self.trace {
                    let lits: Vec<String> = learnt.iter().map(|l| l.to_dimacs().to_string()).collect();
                    eprintln!("l {bt_level} {}", lits.join(" "));
                }
                if let Some(p) = self.proof.0.as_mut() {
                    p.add(&learnt);
                }
                // LRAT: the hints follow the reasons, so before backjumping.
                let lrat_id = if self.lrat.0.is_some() { self.lrat_learnt(confl, &learnt) } else { 0 };
                self.cancel_until(bt_level);
                self.stats.learnts += 1;
                self.stats.learnt_literals += learnt.len() as u64;
                if learnt.len() == 1 {
                    self.learnt_units.push(learnt[0]);
                    if lrat_id != 0 {
                        self.lrat_set_unit(learnt[0].var(), lrat_id);
                    }
                    self.unchecked_enqueue(learnt[0], None);
                } else {
                    let cr = if D::STORES_LBD {
                        self.ca.alloc_with_lbd(&learnt, lbd)
                    } else {
                        self.ca.alloc(&learnt, true)
                    };
                    if lrat_id != 0 {
                        self.ca.set_id(cr, lrat_id);
                    }
                    self.learnts.push(cr);
                    self.attach_clause(cr);
                    self.reduction.on_learnt(&mut self.ca, &self.learnts, cr);
                    self.unchecked_enqueue(learnt[0], Some(cr));
                }
                self.learnt_buf = learnt;

                // MiniSat: varDecayActivity, claDecayActivity, then the learnt-limit adjustment.
                self.branch.conflict_done(&self.assigns);
                self.reduction.conflict_done();
                self.restart.on_conflict(lbd, trail_len, self.stats.conflicts);
                if self.progress.0.is_some() {
                    self.progress_tick();
                }
            } else {
                // NO CONFLICT
                if self.restart.should_restart() || (LIMITED && !self.within_budget()) {
                    // The restart policy asks for a restart (Luby: the conflict budget is
                    // used up), or a limit of `solve_limited` is reached.
                    self.cancel_until(0);
                    return None;
                }

                // Simplify the set of problem clauses.
                if self.decision_level() == 0 && !self.simplify() {
                    return Some(SolveResult::Unsat);
                }

                if self.reduction.should_reduce(self.learnts.len(), self.n_assigns(), self.stats.conflicts) {
                    // Reduce the set of learnt clauses.
                    self.reduce_db();
                }

                // Perform the user-provided assumptions first (MiniSat's
                // `while (decisionLevel() < assumptions.size())`): decision level
                // `i + 1` belongs to `assumptions[i]`. An assumption already true
                // gets an empty (dummy) level; a false one ends the search with the
                // final conflict. Without assumptions the loop test is the only work.
                let mut assumed = None;
                while self.decision_level() < self.assumptions.len() {
                    let p = self.assumptions[self.decision_level()];
                    match self.value(p) {
                        LBool::True => self.new_decision_level(),
                        LBool::False => {
                            self.analyze_final(!p);
                            return Some(SolveResult::Unsat);
                        }
                        LBool::Undef => {
                            assumed = Some(p);
                            break;
                        }
                    }
                }

                let next = if let Some(p) = assumed {
                    self.new_decision_level();
                    if self.trace {
                        eprintln!("a {} {}", self.decision_level(), p.to_dimacs());
                    }
                    p
                } else {
                    // New variable decision. As MiniSat, `decisions` is incremented
                    // before `pickBranchLit`, so the call that finds a model is
                    // counted too; assumptions are not counted.
                    self.stats.decisions += 1;
                    match self.pick_branch_lit() {
                        None => {
                            // Model found.
                            self.model.clone_from(&self.assigns);
                            return Some(SolveResult::Sat);
                        }
                        Some(next) => {
                            self.new_decision_level();
                            if self.trace {
                                eprintln!("d {} {} {}", self.stats.decisions, self.decision_level(), next.to_dimacs());
                            }
                            next
                        }
                    }
                };
                self.unchecked_enqueue(next, None);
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
    /// lists of their negations, and nothing else is in the watch lists (other
    /// than watchers of deleted clauses in dirty lists), plus the other
    /// clause-database invariants.
    fn assert_watch_invariant(s: &Solver) {
        s.check_invariants();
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
            .flat_map(|(li, ws)| ws.iter().filter(|w| !s.ca.deleted(w.cref)).map(move |w| (li, w.cref)))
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
        assert_eq!(s.reason[2], a);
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
        // Since phase 4 learnt clauses can be removed (by `reduce_db`, or by
        // `simplify` once satisfied at level 0); every learnt clause is either
        // still stored, a unit, or counted as removed.
        assert_eq!(s.learnt_clauses().count(), s.num_learnts() + s.learnt_units.len());
        assert_eq!(
            (s.num_learnts() + s.learnt_units.len()) as u64 + s.stats().removed_learnts,
            s.stats().learnts
        );
        assert!(s.learnt_clauses().map(|c| c.len() as u64).sum::<u64>() <= s.stats().learnt_literals);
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

    #[test]
    fn luby_prefix() {
        let expected = [1, 1, 2, 1, 1, 2, 4, 1, 1, 2, 1, 1, 2, 4, 8];
        let got: Vec<i64> = (0..expected.len() as i32).map(|i| luby(2.0, i) as i64).collect();
        assert_eq!(got, expected);
        // Next block: 1,1,2,1,1,2,4,1,1,2,1,1,2,4,8,16 ends at index 30.
        assert_eq!(luby(2.0, 30), 16.0);
        assert_eq!(luby(2.0, 15), 1.0);
        assert_eq!(luby(3.0, 6), 9.0);
    }

    #[test]
    fn default_options_are_minisat_defaults() {
        let o = SolverOptions::default();
        assert_eq!(o.var_decay, 0.95);
        assert_eq!(o.clause_decay, 0.999);
        assert!(o.luby_restart);
        assert_eq!(o.restart_first, 100);
        assert_eq!(o.restart_inc, 2.0);
        assert_eq!(o.learntsize_factor, 1.0 / 3.0);
        assert_eq!(o.learntsize_inc, 1.1);
        assert_eq!(o.learntsize_adjust_start_confl, 100);
        assert_eq!(o.learntsize_adjust_inc, 1.5);
        assert_eq!(o.garbage_frac, 0.20);
        assert!(o.remove_satisfied);
        assert_eq!(o.random_var_freq, 0.0);
        assert_eq!(o.random_seed, 91648253.0);
        assert_eq!(o.ccmin_mode, 2);
        assert_eq!(o.phase_saving, 2);
        assert!(!o.rnd_pol);
        assert!(!o.rnd_init_act);
        assert_eq!(Solver::new().options(), &o);
    }

    #[test]
    fn vsids_bumps_and_branches_on_most_active() {
        let mut s = solver_with_vars(4);
        // Equal activity: the heap gives variable 0 first, negative literal.
        assert_eq!(s.pick_branch_lit(), Some(l(-1)));
        s.cancel_until(0);
        s.branch.bump(Var(2));
        assert_eq!(s.pick_branch_lit(), Some(l(-3)), "the bumped variable is picked first");
        // Decay makes the next bump larger.
        s.branch.conflict_done(&[]);
        assert!((s.branch.var_inc - 1.0 / 0.95).abs() < 1e-12);
        // Rescaling keeps the order and scales var_inc.
        s.branch.activity[1] = 2e100; // (1e100 + 1 == 1e100 in f64, which would not exceed the limit)
        s.branch.bump(Var(1));
        assert!(s.branch.activity[1] > 1.9 && s.branch.activity[1] < 2.1);
        assert!(s.branch.var_inc < 1e-90);
    }

    /// Hand-built learnt clauses; sets each activity.
    fn add_learnt(s: &mut Solver, lits: &[i32], act: f32) -> CRef {
        let ls: Vec<Lit> = lits.iter().map(|&d| l(d)).collect();
        let cr = s.ca.alloc(&ls, true);
        s.learnts.push(cr);
        s.attach_clause(cr);
        s.ca.set_activity(cr, act);
        cr
    }

    fn learnt_set(s: &Solver) -> Vec<Vec<i32>> {
        let mut v: Vec<Vec<i32>> = s
            .learnts
            .iter()
            .map(|&cr| {
                let mut c: Vec<i32> = s.ca.lits(cr).iter().map(|l| l.to_dimacs()).collect();
                c.sort();
                c
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn reduce_db_keeps_locked_and_binary_clauses() {
        let mut s = Solver::with_options(SolverOptions {
            garbage_frac: 1.0, // no GC here, so the CRefs stay valid
            ..SolverOptions::default()
        });
        for _ in 0..12 {
            s.new_var();
        }
        let binary = add_learnt(&mut s, &[1, 2], 0.0);
        let locked = add_learnt(&mut s, &[3, 4, 5], 0.0);
        let low = add_learnt(&mut s, &[6, 7, 8], 0.0);
        let high = add_learnt(&mut s, &[6, 9, 10], 100.0);
        let mid = add_learnt(&mut s, &[7, 11, 12], 50.0);
        // Make `locked` the reason of x3: decide ¬x4, ¬x5, then propagate.
        s.new_decision_level();
        s.unchecked_enqueue(l(-4), None);
        s.new_decision_level();
        s.unchecked_enqueue(l(-5), None);
        assert_eq!(s.propagate(), None);
        assert_eq!(s.reason[2], locked);
        assert!(s.locked(locked));

        // 5 learnts, cla_inc = 1: extra_lim = 0.2. Sorted: the two activity-0
        // ternaries, then 50, 100, then the binary. The first half (2) are the
        // activity-0 ternaries: `low` goes, `locked` stays; the rest have activity
        // above extra_lim.
        s.reduce_db();
        assert_eq!(s.stats().reduce_dbs, 1);
        assert_eq!(s.stats().removed_learnts, 1);
        assert!(s.ca.deleted(low));
        for cr in [binary, locked, high, mid] {
            assert!(!s.ca.deleted(cr));
            assert!(s.learnts.contains(&cr));
        }
        assert_eq!(*s.learnts.last().unwrap(), binary, "binary clauses sort last");
        assert_eq!(s.reason[2], locked, "reason untouched");
        assert_watch_invariant(&s);

        // A second round with everything at low activity: only binary and locked survive.
        for &cr in &s.learnts.clone() {
            s.ca.set_activity(cr, 0.0);
        }
        s.reduction.cla.inc = 1e6; // extra_lim far above every activity
        s.reduce_db();
        assert_eq!(learnt_set(&s), vec![vec![1, 2], vec![3, 4, 5]]);
        assert_eq!(s.stats().removed_learnts, 3);
        assert_watch_invariant(&s);
    }

    #[test]
    fn reloc_keeps_reasons_valid() {
        let mut s = Solver::with_options(SolverOptions {
            garbage_frac: 0.0, // collect on any waste
            ..SolverOptions::default()
        });
        for _ in 0..10 {
            s.new_var();
        }
        // Allocated first, so that removing them shifts everything after them.
        let doomed = add_learnt(&mut s, &[6, 7, 8], 0.0);
        let doomed2 = add_learnt(&mut s, &[8, 9, 10], 0.0);
        assert!(s.add_clause(&[-1, 2].map(l)));
        assert!(s.add_clause(&[-2, 3].map(l)));
        assert!(s.add_clause(&[-3, -1, 4].map(l)));
        assert!(s.add_clause(&[5, 6, 7].map(l)));
        let kept = add_learnt(&mut s, &[-4, 5, 9], 3.0);

        s.new_decision_level();
        s.unchecked_enqueue(l(1), None);
        s.new_decision_level();
        s.unchecked_enqueue(l(-5), None);
        assert_eq!(s.propagate(), None);
        // x2, x3, x4 at level 1; ¬x5 decided, then `kept` implies x9 at level 2.
        let before: Vec<(Lit, Vec<Lit>)> = s
            .trail
            .iter()
            .filter_map(|&p| s.reason[p.var().index()].get().map(|r| (p, s.ca.lits(r).to_vec())))
            .collect();
        assert_eq!(before.len(), 4);
        assert!(s.locked(kept));

        s.reduce_db();
        assert_eq!(s.stats().gcs, 1, "the waste triggers a collection");
        assert_eq!(s.ca.wasted(), 0);
        assert_eq!(learnt_set(&s), vec![vec![-4, 5, 9]]);
        let _ = (doomed, doomed2);
        let after: Vec<(Lit, Vec<Lit>)> = s
            .trail
            .iter()
            .filter_map(|&p| s.reason[p.var().index()].get().map(|r| (p, s.ca.lits(r).to_vec())))
            .collect();
        assert_eq!(after, before, "every reason survives with the same literals");
        assert_ne!(s.learnts[0], kept, "the clause moved");
        assert!(s.locked(s.learnts[0]));
        assert_watch_invariant(&s);

        // The solver still works on the compacted arena.
        s.cancel_until(0);
        assert_eq!(s.solve(), SolveResult::Sat);
    }

    /// MiniSat's generator from its default seed. Expected values computed
    /// independently (Python floats, same integer-exact steps).
    #[test]
    fn drand_and_irand_follow_minisat() {
        let mut seed = 91648253.0;
        let expected = [
            (825355524.0, 0.38433611597136413),
            (1710755348.0, 0.7966325379892404),
            (1534951076.0, 0.7147672943373989),
            (1560363636.0, 0.7266009397462946),
            (171059187.0, 0.07965564126132785),
        ];
        for (state, value) in expected {
            assert_eq!(drand(&mut seed), value);
            assert_eq!(seed, state);
        }
        let mut seed = 91648253.0;
        let picks: Vec<i32> = (0..5).map(|_| irand(&mut seed, 10)).collect();
        assert_eq!(picks, vec![3, 7, 7, 7, 0]);
        // Range over a long run.
        let mut seed = 12345.0;
        for _ in 0..100_000 {
            let x = drand(&mut seed);
            assert!((0.0..1.0).contains(&x));
            assert_eq!(seed.fract(), 0.0, "the state stays integer-valued");
            assert!((0..7).contains(&irand(&mut seed, 7)));
        }
    }

    #[test]
    fn abstract_level_is_one_bit_mod_32() {
        assert_eq!(abstract_level(0), 1);
        assert_eq!(abstract_level(5), 1 << 5);
        assert_eq!(abstract_level(31), 1 << 31);
        assert_eq!(abstract_level(32), 1);
        assert_eq!(abstract_level(37), 1 << 5);
    }

    /// A hand-built implication graph for `lit_redundant`.
    ///
    /// Level 1: decide ¬x1; (x1 ∨ x2) implies x2. Level 2: decide ¬x3;
    /// (¬x2 ∨ x3 ∨ x4) implies x4, stored as [x4, x3, ¬x2] after propagation.
    #[test]
    fn lit_redundant_hand_built() {
        let mut s = solver_with_vars(5);
        assert!(s.add_clause(&[l(1), l(2)]));
        assert!(s.add_clause(&[l(-2), l(3), l(4)]));
        s.new_decision_level();
        s.unchecked_enqueue(l(-1), None);
        assert_eq!(s.propagate(), None);
        s.new_decision_level();
        s.unchecked_enqueue(l(-3), None);
        assert_eq!(s.propagate(), None);
        let c2 = s.reason[3].get().expect("x4 is implied");
        assert_eq!(s.ca.lits(c2), &[l(4), l(3), l(-2)]);

        let mark = |s: &mut Solver, lits: &[Lit]| {
            s.seen.iter_mut().for_each(|b| *b = false);
            s.analyze_toclear.clear();
            for &q in lits {
                s.seen[q.var().index()] = true;
                s.analyze_toclear.push(q);
            }
        };

        // Clause {x1, ¬x2}: ¬x2 is implied by x1 alone (reason (x2 ∨ x1)).
        mark(&mut s, &[l(1), l(-2)]);
        assert!(s.lit_redundant(l(-2), abstract_level(1)));
        assert_eq!(s.analyze_toclear, vec![l(1), l(-2)], "nothing new visited");

        // Clause {x1, x3, ¬x4}: ¬x4 is redundant through x3 (seen) and ¬x2, whose
        // reason only needs x1. The walk marks x2 and keeps it for clearing.
        mark(&mut s, &[l(1), l(3), l(-4)]);
        let abs = abstract_level(1) | abstract_level(2);
        assert!(s.lit_redundant(l(-4), abs));
        assert_eq!(s.analyze_toclear, vec![l(1), l(3), l(-4), l(-2)]);
        assert!(s.seen[1], "x2 stays marked on success");

        // Clause {x1, ¬x4} without x3: x3 is a decision, so ¬x4 is not redundant;
        // every mark made by the failed walk is undone.
        mark(&mut s, &[l(1), l(-4)]);
        assert!(!s.lit_redundant(l(-4), abs));
        assert_eq!(s.analyze_toclear, vec![l(1), l(-4)]);
        assert_eq!(s.seen.iter().filter(|&&b| b).count(), 2);

        // The abstraction cuts the walk short: with only level 2 in the clause,
        // x2 (level 1) cannot be removed, so the walk fails at it.
        mark(&mut s, &[l(3), l(-4)]);
        assert!(!s.lit_redundant(l(-4), abstract_level(2)));
        assert_eq!(s.analyze_toclear, vec![l(3), l(-4)]);
    }

    /// `ccmin_mode` changes only the learnt clause, never its soundness: on the
    /// first-UIP example, modes 0, 1 and 2 learn subsets of the mode-0 clause and
    /// count `max_literals` / `tot_literals` as MiniSat.
    #[test]
    fn analyze_minimises_with_each_ccmin_mode() {
        // Level 1: ¬x1 implies x2 via (x1 ∨ x2). Level 2: ¬x3; (x3 ∨ ¬x2 ∨ x4)
        // gives x4, (x3 ∨ x5) gives x5, and (¬x4 ∨ ¬x5 ∨ x1 ∨ ¬x2) conflicts.
        // The decision ¬x3 is the first UIP, so the 1UIP clause is {x3, x1, ¬x2};
        // ¬x2 is implied by x1, so minimisation (both modes) removes it.
        for mode in 0..=2 {
            let mut s = Solver::with_options(SolverOptions {
                ccmin_mode: mode,
                ..SolverOptions::default()
            });
            for _ in 0..5 {
                s.new_var();
            }
            assert!(s.add_clause(&[l(1), l(2)]));
            assert!(s.add_clause(&[l(3), l(-2), l(4)]));
            assert!(s.add_clause(&[l(3), l(5)]));
            assert!(s.add_clause(&[l(-4), l(-5), l(1), l(-2)]));
            s.new_decision_level();
            s.unchecked_enqueue(l(-1), None);
            assert_eq!(s.propagate(), None);
            s.new_decision_level();
            s.unchecked_enqueue(l(-3), None);
            let confl = s.propagate().expect("conflict");
            let (learnt, bt) = s.analyze(confl);
            assert_eq!(learnt[0], l(3), "mode {mode}");
            assert_eq!(bt, 1);
            let mut rest: Vec<i32> = learnt[1..].iter().map(|l| l.to_dimacs()).collect();
            rest.sort();
            if mode == 0 {
                assert_eq!(rest, vec![-2, 1], "mode 0 keeps the 1UIP clause");
            } else {
                assert_eq!(rest, vec![1], "mode {mode} drops ¬x2");
            }
            assert_eq!(s.stats().max_literals, 3);
            assert_eq!(s.stats().tot_literals, learnt.len() as u64);
            assert!(s.seen.iter().all(|&b| !b));
        }
    }

    #[test]
    fn phase_saving_modes_in_cancel_until() {
        for mode in 0..=2 {
            let mut s = Solver::with_options(SolverOptions {
                phase_saving: mode,
                ..SolverOptions::default()
            });
            for _ in 0..4 {
                s.new_var();
            }
            assert!(s.add_clause(&[l(-3), l(4)]));
            // Level 1: x1 (positive). Level 2: x3 (positive), which implies x4.
            s.new_decision_level();
            s.unchecked_enqueue(l(1), None);
            assert_eq!(s.propagate(), None);
            s.new_decision_level();
            s.unchecked_enqueue(l(3), None);
            assert_eq!(s.propagate(), None);
            s.cancel_until(0);
            let saved: Vec<bool> = s.polarity.clone();
            match mode {
                // Nothing saved: all stay `true` (negative).
                0 => assert_eq!(saved, vec![true; 4]),
                // Limited: only after the decision of the last level (x4).
                1 => assert_eq!(saved, vec![true, true, true, false]),
                // Full: every unassigned variable.
                _ => assert_eq!(saved, vec![false, true, false, false]),
            }
        }
    }

    /// The LBD of a learnt clause is the number of distinct levels in it, stored
    /// in the arena by an LBD-storing reduction policy, and only lowered later.
    #[test]
    fn lbd_is_computed_stored_and_lowered() {
        use crate::reduction::LbdReduction;
        // The first-UIP example of `analyze_finds_first_uip...`: (¬x3 ∨ x1), levels 2 and 1.
        let mut s = Solver::<Vsids, Luby, LbdReduction>::with_components(SolverOptions::default());
        for _ in 0..6 {
            s.new_var();
        }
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
        let (learnt, _) = s.analyze(confl);
        assert_eq!(compute_lbd(&mut s.lbd_stamp, &mut s.lbd_counter, &s.level, &learnt), 2);
        assert_eq!(compute_lbd(&mut s.lbd_stamp, &mut s.lbd_counter, &s.level, &[l(1), l(-1), l(4)]), 2);

        // After a real search every stored learnt clause has 1 <= LBD <= size.
        let p = |i: i32, h: i32| i * 3 + h + 1; // 4 pigeons, 3 holes
        let mut s = Solver::<Vsids, Luby, LbdReduction>::with_components(SolverOptions::default());
        for _ in 0..12 {
            s.new_var();
        }
        for i in 0..4 {
            assert!(s.add_clause(&[l(p(i, 0)), l(p(i, 1)), l(p(i, 2))]));
        }
        for h in 0..3 {
            for i in 0..4 {
                for k in i + 1..4 {
                    assert!(s.add_clause(&[l(-p(i, h)), l(-p(k, h))]));
                }
            }
        }
        assert_eq!(s.solve(), SolveResult::Unsat);
        assert!(s.stats().learnts > 0);
        for &cr in &s.learnts {
            assert!(s.ca.has_lbd(cr));
            assert!((1..=s.ca.size(cr) as u32).contains(&s.ca.lbd(cr)));
        }
        s.check_invariants();
    }

    #[test]
    fn rnd_init_act_draws_from_the_seed() {
        let mut s = Solver::with_options(SolverOptions {
            rnd_init_act: true,
            ..SolverOptions::default()
        });
        s.new_var();
        s.new_var();
        assert_eq!(s.branch.activity[0], 0.38433611597136413 * 0.00001);
        assert_eq!(s.branch.activity[1], 0.7966325379892404 * 0.00001);
        assert_eq!(s.pick_branch_lit().map(|l| l.var()), Some(Var(1)), "the higher random activity first");
    }
}
