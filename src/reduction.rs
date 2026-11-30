//! Learnt-clause reduction policies: when [`Solver`](crate::Solver) shrinks its
//! learnt-clause database, and which clauses go.
//!
//! The solver calls the policy at these points:
//!
//! | method | called from | when |
//! |---|---|---|
//! | [`ReductionPolicy::solve_start`] | `Solver::solve` | at the start of every `solve` call |
//! | [`ReductionPolicy::on_learnt`] | `Solver::search` | a learnt clause (size ≥ 2) was stored and attached |
//! | [`ReductionPolicy::on_clause_used`] | `Solver::analyze` | a learnt clause took part in conflict analysis (the conflict clause or a reason walked), before its literals are scanned |
//! | [`ReductionPolicy::conflict_done`] | `Solver::search` | once per conflict, after the learnt clause is stored |
//! | [`ReductionPolicy::should_reduce`] | `Solver::search` | before every decision (after the restart check and `simplify`) |
//! | [`ReductionPolicy::begin_reduce`], [`ReductionPolicy::lt`], [`ReductionPolicy::removable`] | `Solver::reduce_db` | during a reduction |
//!
//! `reduce_db` works the same for every policy: it calls `begin_reduce`, sorts the
//! learnt clauses with MiniSat's `sort` and the policy's `lt`, then walks the
//! sorted list and removes (through `remove_clause`, so that a DRAT proof records
//! the deletion) each clause `i` of `n` for which `removable(ca, cr, i, n)` holds
//! and that is not locked (the reason of an assigned literal). Then it checks
//! whether to collect garbage.
//!
//! With [`ReductionPolicy::STORES_LBD`] the solver stores the LBD of every learnt
//! clause in the arena when it is learnt ([`ClauseAllocator::lbd`]), and, when a
//! learnt clause with LBD > 2 takes part in conflict analysis, recomputes it and
//! keeps the new value if it is smaller (Glucose).

use std::fmt::Debug;

use crate::clause::{CRef, ClauseAllocator};
use crate::solver::SolverOptions;

/// A learnt-clause reduction policy. See the module documentation.
pub trait ReductionPolicy: Clone + Debug {
    /// Learnt clauses carry their LBD (see the module documentation).
    const STORES_LBD: bool;

    /// A policy for a solver with these options.
    fn from_options(opts: &SolverOptions) -> Self;

    /// A `solve` call starts; `num_clauses` problem clauses are stored.
    fn solve_start(&mut self, num_clauses: usize);

    /// The learnt clause `cr` was stored (it is the last element of `learnts`).
    fn on_learnt(&mut self, ca: &mut ClauseAllocator, learnts: &[CRef], cr: CRef);

    /// The learnt clause `cr` takes part in conflict analysis.
    fn on_clause_used(&mut self, ca: &mut ClauseAllocator, learnts: &[CRef], cr: CRef);

    /// A conflict is fully handled.
    fn conflict_done(&mut self);

    /// Whether to reduce now, with `num_learnts` stored learnt clauses, `n_assigns`
    /// assigned literals and `conflicts` conflicts so far.
    fn should_reduce(&self, num_learnts: usize, n_assigns: usize, conflicts: u64) -> bool;

    /// A reduction of `num_learnts` clauses starts after `conflicts` conflicts.
    fn begin_reduce(&mut self, num_learnts: usize, conflicts: u64);

    /// The sort order: clauses that sort first are removed first.
    fn lt(&self, ca: &ClauseAllocator, x: CRef, y: CRef) -> bool;

    /// Whether the clause at position `i` of the `n` sorted learnt clauses is to
    /// be removed, if it is not locked.
    fn removable(&self, ca: &ClauseAllocator, cr: CRef, i: usize, n: usize) -> bool;

    /// The current limit on stored learnt clauses, if the policy has one
    /// (MiniSat's `max_learnts`). Only read for progress reports
    /// ([`crate::progress`]); the default is `None`.
    fn learnt_limit(&self) -> Option<f64> {
        None
    }
}

/// MiniSat's clause activity: `cla_inc` is added to a learnt clause's activity
/// when it is learnt and whenever it takes part in conflict analysis, and grows by
/// `1 / clause_decay` per conflict (`claBumpActivity`, `claDecayActivity`).
#[derive(Clone, Debug)]
pub struct ClauseActivity {
    /// Amount to bump a learnt clause's activity with. An `f64`, as in MiniSat,
    /// although the stored clause activity is an `f32`.
    pub(crate) inc: f64,
    decay: f64,
}

impl ClauseActivity {
    fn new(opts: &SolverOptions) -> Self {
        ClauseActivity {
            inc: 1.0,
            decay: opts.clause_decay,
        }
    }

    /// MiniSat's `claBumpActivity`. As in C++, `float += double` is computed in
    /// `double` and rounded.
    #[inline]
    pub fn bump(&mut self, ca: &mut ClauseAllocator, learnts: &[CRef], cr: CRef) {
        let a = (ca.activity(cr) as f64 + self.inc) as f32;
        ca.set_activity(cr, a);
        if a as f64 > 1e20 {
            // Rescale.
            for &l in learnts {
                let scaled = (ca.activity(l) as f64 * 1e-20) as f32;
                ca.set_activity(l, scaled);
            }
            self.inc *= 1e-20;
        }
    }

    /// MiniSat's `claDecayActivity`.
    #[inline]
    pub fn decay(&mut self) {
        self.inc *= 1.0 / self.decay;
    }

    /// The current bump amount (`cla_inc`).
    pub fn inc(&self) -> f64 {
        self.inc
    }
}

/// MiniSat 2.2's `reduceDB`, the default policy.
///
/// - **When**: before a decision, if `learnts − assigned literals ≥ max_learnts`.
///   `max_learnts` starts at `problem clauses × learntsize_factor` in every `solve`
///   and grows by `learntsize_inc` each time the adjustment counter (which starts
///   at `learntsize_adjust_start_confl` conflicts and whose period grows by
///   `learntsize_adjust_inc`) runs out.
/// - **Order** (`reduceDB_lt`): binary clauses last, the rest by increasing activity.
/// - **Removed**: clauses of size > 2 in the first half of that order, and those
///   whose activity is below `extra_lim = cla_inc / learnts`.
#[derive(Clone, Debug)]
pub struct ActivityReduction {
    pub(crate) cla: ClauseActivity,
    learntsize_factor: f64,
    learntsize_inc: f64,
    learntsize_adjust_start_confl: i32,
    learntsize_adjust_inc: f64,
    /// Limit on the number of learnt clauses before `reduce_db`.
    max_learnts: f64,
    learntsize_adjust_confl: f64,
    learntsize_adjust_cnt: i32,
    /// `cla_inc / learnts` of the reduction in progress.
    extra_lim: f64,
}

impl ActivityReduction {
    /// The current limit on learnt clauses (MiniSat's `max_learnts`).
    pub fn max_learnts(&self) -> f64 {
        self.max_learnts
    }
}

impl ReductionPolicy for ActivityReduction {
    const STORES_LBD: bool = false;

    fn from_options(opts: &SolverOptions) -> Self {
        ActivityReduction {
            cla: ClauseActivity::new(opts),
            learntsize_factor: opts.learntsize_factor,
            learntsize_inc: opts.learntsize_inc,
            learntsize_adjust_start_confl: opts.learntsize_adjust_start_confl,
            learntsize_adjust_inc: opts.learntsize_adjust_inc,
            max_learnts: 0.0,
            learntsize_adjust_confl: 0.0,
            learntsize_adjust_cnt: 0,
            extra_lim: 0.0,
        }
    }

    fn solve_start(&mut self, num_clauses: usize) {
        self.max_learnts = num_clauses as f64 * self.learntsize_factor;
        self.learntsize_adjust_confl = self.learntsize_adjust_start_confl as f64;
        self.learntsize_adjust_cnt = self.learntsize_adjust_confl as i32;
    }

    #[inline]
    fn on_learnt(&mut self, ca: &mut ClauseAllocator, learnts: &[CRef], cr: CRef) {
        self.cla.bump(ca, learnts, cr);
    }

    #[inline]
    fn on_clause_used(&mut self, ca: &mut ClauseAllocator, learnts: &[CRef], cr: CRef) {
        self.cla.bump(ca, learnts, cr);
    }

    #[inline]
    fn conflict_done(&mut self) {
        self.cla.decay();
        self.learntsize_adjust_cnt -= 1;
        if self.learntsize_adjust_cnt == 0 {
            self.learntsize_adjust_confl *= self.learntsize_adjust_inc;
            self.learntsize_adjust_cnt = self.learntsize_adjust_confl as i32;
            self.max_learnts *= self.learntsize_inc;
        }
    }

    #[inline]
    fn should_reduce(&self, num_learnts: usize, n_assigns: usize, _conflicts: u64) -> bool {
        num_learnts as f64 - n_assigns as f64 >= self.max_learnts
    }

    fn begin_reduce(&mut self, num_learnts: usize, _conflicts: u64) {
        self.extra_lim = self.cla.inc / num_learnts as f64; // Remove any clause below this activity
    }

    /// `reduceDB_lt`: `x < y` iff `x.size() > 2 && (y.size() == 2 || x.activity() < y.activity())`.
    #[inline]
    fn lt(&self, ca: &ClauseAllocator, x: CRef, y: CRef) -> bool {
        ca.size(x) > 2 && (ca.size(y) == 2 || ca.activity(x) < ca.activity(y))
    }

    #[inline]
    fn removable(&self, ca: &ClauseAllocator, cr: CRef, i: usize, n: usize) -> bool {
        ca.size(cr) > 2 && (i < n / 2 || (ca.activity(cr) as f64) < self.extra_lim)
    }

    fn learnt_limit(&self) -> Option<f64> {
        Some(self.max_learnts)
    }
}

/// Glucose's LBD-based reduction (Audemard and Simon, IJCAI 2009).
///
/// - **When**: after [`SolverOptions::reduce_first`] conflicts (default 2000) for
///   the first time; each later interval is [`SolverOptions::reduce_inc`] (default
///   300) conflicts longer than the previous one (2000, 2300, 2600, ...). The
///   check is made before a decision, so a reduction happens at the first decision
///   at or after the scheduled conflict count.
/// - **Order**: binary clauses last; the rest by decreasing LBD, ties by
///   increasing activity (Glucose's `reduceDB_lt`). Equivalently, ascending LBD
///   from the back.
/// - **Removed**: the clauses in the first half of that order with LBD > 2. Glue
///   clauses (LBD ≤ 2, which includes every binary clause) and locked clauses are
///   kept.
///
/// LBDs are computed when a clause is learnt and lowered when the clause takes
/// part in a later conflict analysis with a smaller LBD (Glucose lowers it only if
/// it drops by at least 2; here any decrease is kept). Clause activities are kept
/// as in MiniSat ([`ClauseActivity`]) for the tie break. Glucose's extra rules
/// (protecting clauses whose LBD just dropped, `specialIncReduceDB`) are not part
/// of this policy.
#[derive(Clone, Debug)]
pub struct LbdReduction {
    pub(crate) cla: ClauseActivity,
    interval: u64,
    inc: u64,
    /// Conflict count at which the next reduction is due.
    next: u64,
}

impl LbdReduction {
    /// The conflict count at which the next reduction is due.
    pub fn next_reduction(&self) -> u64 {
        self.next
    }
}

impl ReductionPolicy for LbdReduction {
    const STORES_LBD: bool = true;

    fn from_options(opts: &SolverOptions) -> Self {
        LbdReduction {
            cla: ClauseActivity::new(opts),
            interval: opts.reduce_first,
            inc: opts.reduce_inc,
            next: opts.reduce_first,
        }
    }

    fn solve_start(&mut self, _num_clauses: usize) {}

    #[inline]
    fn on_learnt(&mut self, ca: &mut ClauseAllocator, learnts: &[CRef], cr: CRef) {
        self.cla.bump(ca, learnts, cr);
    }

    #[inline]
    fn on_clause_used(&mut self, ca: &mut ClauseAllocator, learnts: &[CRef], cr: CRef) {
        self.cla.bump(ca, learnts, cr);
    }

    #[inline]
    fn conflict_done(&mut self) {
        self.cla.decay();
    }

    #[inline]
    fn should_reduce(&self, _num_learnts: usize, _n_assigns: usize, conflicts: u64) -> bool {
        conflicts >= self.next
    }

    fn begin_reduce(&mut self, _num_learnts: usize, conflicts: u64) {
        self.interval += self.inc;
        self.next = conflicts + self.interval;
    }

    #[inline]
    fn lt(&self, ca: &ClauseAllocator, x: CRef, y: CRef) -> bool {
        if ca.size(x) == 2 {
            return false;
        }
        if ca.size(y) == 2 {
            return true;
        }
        let (lx, ly) = (ca.lbd(x), ca.lbd(y));
        if lx != ly {
            return lx > ly;
        }
        ca.activity(x) < ca.activity(y)
    }

    #[inline]
    fn removable(&self, ca: &ClauseAllocator, cr: CRef, i: usize, n: usize) -> bool {
        i < n / 2 && ca.lbd(cr) > 2
    }
}
