//! Decision heuristics: which variable [`Solver`](crate::Solver) branches on next.
//!
//! A [`BranchHeuristic`] owns the per-variable scores and the order structure. The
//! solver keeps the rest of the branching state itself: the saved phases
//! (polarity, phase saving), the `decision` flags, and MiniSat's random generator
//! ([`drand`]), which it lends to the heuristic for the events that draw from it.
//!
//! The solver calls the heuristic at these points:
//!
//! | method | called from | when |
//! |---|---|---|
//! | [`BranchHeuristic::new_var`] | `Solver::new_var` | a variable is created |
//! | [`BranchHeuristic::bump`] | `Solver::analyze` | a variable above level 0 is newly marked `seen` during conflict analysis (the conflict clause and every reason walked; not minimisation) |
//! | [`BranchHeuristic::conflict_done`] | `Solver::search` | once per conflict, after the learnt clause is stored and its asserting literal enqueued |
//! | [`BranchHeuristic::unassign`] | `Solver::cancel_until` | a variable is unassigned by backtracking (trail order, last first) |
//! | [`BranchHeuristic::pick`] | `Solver::pick_branch_lit` | the next decision variable is needed |
//! | [`BranchHeuristic::rebuild`] | `Solver::simplify` | the top-level assignment grew; the order structure may be rebuilt |
//! | [`BranchHeuristic::reset`] | `Solver::reset_heuristic` | the user asks to forget the scores (at level 0; not in MiniSat) |
//!
//! The polarity is chosen by the solver after `pick` returns (saved phase, or a
//! random one with `rnd_pol`), so the calls to [`drand`] happen in MiniSat's order
//! with [`Vsids`]: one per `pick` (whatever the random frequency), one more inside
//! [`irand`] when a random pick is tried, then one for the polarity with `rnd_pol`.

use std::fmt::Debug;

use crate::heap::Heap;
use crate::solver::{SolverOptions, drand, irand};
use crate::types::{LBool, Var};

/// What [`BranchHeuristic::pick`] may read and update.
pub struct PickContext<'a> {
    /// Current value of each variable.
    pub assigns: &'a [LBool],
    /// Whether each variable may be branched on.
    pub decision: &'a [bool],
    /// The state of MiniSat's random generator ([`drand`]).
    pub seed: &'a mut f64,
    /// [`SolverOptions::random_var_freq`].
    pub random_var_freq: f64,
    /// [`Stats::rnd_decisions`](crate::Stats::rnd_decisions), to increment on a random pick.
    pub rnd_decisions: &'a mut u64,
}

/// A variable-selection heuristic. See the module documentation for when each
/// method is called.
pub trait BranchHeuristic: Clone + Debug {
    /// A heuristic for a solver with these options (and no variables yet).
    fn from_options(opts: &SolverOptions) -> Self;

    /// Variable `v` (the next index) was created; `decision` is its decision flag.
    /// `seed` is the solver's random generator (MiniSat's `rnd_init_act` draws from it).
    fn new_var(&mut self, v: Var, decision: bool, seed: &mut f64);

    /// `v` took part in the conflict being analysed (it is assigned, above level 0).
    fn bump(&mut self, v: Var);

    /// The conflict is fully handled: learnt clause stored, backjump done, asserting
    /// literal enqueued. `assigns` is the assignment at that point.
    fn conflict_done(&mut self, assigns: &[LBool]);

    /// `v` was just unassigned by backtracking; `decision` holds the decision flags
    /// of all variables (a slice, so that a heuristic reads `decision[v]` only if
    /// it needs to).
    fn unassign(&mut self, v: Var, decision: &[bool]);

    /// The next decision variable: an unassigned decision variable, or `None` if
    /// there is none (every decision variable is assigned).
    fn pick(&mut self, ctx: PickContext<'_>) -> Option<Var>;

    /// Called by `simplify` at level 0 after satisfied clauses were removed
    /// (MiniSat's `rebuildOrderHeap`). Variables assigned now stay assigned for good.
    fn rebuild(&mut self, assigns: &[LBool], decision: &[bool]);

    /// Called by [`Solver::reset_heuristic`](crate::Solver::reset_heuristic) at
    /// decision level 0: put the heuristic back into the state of a new solver
    /// with the same variables, as if it had been created with `from_options`,
    /// been given `new_var` for every variable in order (drawing from `seed` as
    /// `new_var` does) and then `rebuild(assigns, decision)`. `assigns` is the
    /// level-0 assignment; `seed` has just been reseeded with
    /// [`SolverOptions::random_seed`].
    ///
    /// The default implementation does nothing: a heuristic that does not
    /// override it keeps its state, and `reset_heuristic` only reseeds the random
    /// generator. Added after the trait was published, hence the default.
    fn reset(&mut self, assigns: &[LBool], decision: &[bool], seed: &mut f64) {
        let _ = (assigns, decision, seed);
    }
}

/// MiniSat 2.2's VSIDS: an activity per variable, bumped by `var_inc`, which grows
/// by `1 / var_decay` per conflict, and a binary heap ([`Heap`]) of the unassigned
/// decision variables by activity. The default heuristic; a line-by-line port of
/// `varBumpActivity`, `varDecayActivity`, `insertVarOrder`, `pickBranchLit` (the
/// variable part) and `rebuildOrderHeap`.
#[derive(Clone, Debug)]
pub struct Vsids {
    /// Activity of each variable.
    pub(crate) activity: Vec<f64>,
    /// Amount to bump a variable's activity with.
    pub(crate) var_inc: f64,
    /// Unassigned decision variables ordered by activity (MiniSat's `order_heap`).
    pub(crate) order_heap: Heap,
    var_decay: f64,
    rnd_init_act: bool,
}

impl Vsids {
    /// The activity of `v`.
    pub fn activity(&self, v: Var) -> f64 {
        self.activity[v.index()]
    }

    /// MiniSat's `insertVarOrder`.
    #[inline]
    fn insert_var_order(&mut self, v: Var, decision: bool) {
        if !self.order_heap.in_heap(v) && decision {
            self.order_heap.insert(&self.activity, v);
        }
    }
}

impl BranchHeuristic for Vsids {
    fn from_options(opts: &SolverOptions) -> Self {
        Vsids {
            activity: Vec::new(),
            var_inc: 1.0,
            order_heap: Heap::new(),
            var_decay: opts.var_decay,
            rnd_init_act: opts.rnd_init_act,
        }
    }

    /// Activity 0, or `drand(seed) * 0.00001` with `rnd_init_act`; inserted into the heap.
    fn new_var(&mut self, v: Var, decision: bool, seed: &mut f64) {
        debug_assert_eq!(v.index(), self.activity.len());
        let act = if self.rnd_init_act { drand(seed) * 0.00001 } else { 0.0 };
        self.activity.push(act);
        self.insert_var_order(v, decision);
    }

    /// MiniSat's `varBumpActivity(v, var_inc)`.
    #[inline(always)]
    fn bump(&mut self, v: Var) {
        let a = &mut self.activity[v.index()];
        *a += self.var_inc;
        if *a > 1e100 {
            // Rescale.
            for x in self.activity.iter_mut() {
                *x *= 1e-100;
            }
            self.var_inc *= 1e-100;
        }
        // Update `order_heap` with respect to the new activity.
        if self.order_heap.in_heap(v) {
            self.order_heap.decrease(&self.activity, v);
        }
    }

    /// MiniSat's `varDecayActivity`.
    #[inline]
    fn conflict_done(&mut self, _assigns: &[LBool]) {
        self.var_inc *= 1.0 / self.var_decay;
    }

    /// MiniSat's `insertVarOrder(v)`.
    #[inline]
    fn unassign(&mut self, v: Var, decision: &[bool]) {
        if !self.order_heap.in_heap(v) && decision[v.index()] {
            self.order_heap.insert(&self.activity, v);
        }
    }

    /// The variable part of MiniSat's `pickBranchLit`: with probability
    /// `random_var_freq` a random element of the heap (left in the heap), otherwise
    /// — or if that one is assigned or not a decision variable — the unassigned
    /// decision variable of highest activity.
    #[inline(always)]
    fn pick(&mut self, ctx: PickContext<'_>) -> Option<Var> {
        let mut next: Option<Var> = None;

        // Random decision.
        if drand(ctx.seed) < ctx.random_var_freq && !self.order_heap.is_empty() {
            let i = irand(ctx.seed, self.order_heap.len() as i32);
            let v = self.order_heap.get(i as usize);
            next = Some(v);
            if ctx.assigns[v.index()].is_undef() && ctx.decision[v.index()] {
                *ctx.rnd_decisions += 1;
            }
        }

        // Activity based decision.
        while next.is_none_or(|v| !ctx.assigns[v.index()].is_undef() || !ctx.decision[v.index()]) {
            if self.order_heap.is_empty() {
                return None;
            }
            next = Some(self.order_heap.remove_min(&self.activity));
        }
        next
    }

    /// MiniSat's `rebuildOrderHeap`.
    fn rebuild(&mut self, assigns: &[LBool], decision: &[bool]) {
        let vs: Vec<Var> = (0..assigns.len() as u32)
            .map(Var)
            .filter(|&v| decision[v.index()] && assigns[v.index()].is_undef())
            .collect();
        self.order_heap.build(&self.activity, &vs);
    }

    /// Every activity back to its value in a new solver (0, or `drand(seed) *
    /// 0.00001` per variable in index order with `rnd_init_act`), `var_inc` back
    /// to 1, and the heap rebuilt from the unassigned decision variables.
    fn reset(&mut self, assigns: &[LBool], decision: &[bool], seed: &mut f64) {
        for a in self.activity.iter_mut() {
            *a = if self.rnd_init_act { drand(seed) * 0.00001 } else { 0.0 };
        }
        self.var_inc = 1.0;
        self.rebuild(assigns, decision);
    }
}

/// "No variable" in [`Vmtf`]'s links.
const NONE: u32 = u32::MAX;

/// Variable move-to-front (VMTF), as evaluated by Biere and Fröhlich, "Evaluating
/// CDCL Variable Scoring Schemes" (SAT 2015), and used in their solvers (Splatz,
/// CaDiCaL).
///
/// The variables form one doubly linked queue. Each carries an enqueue time stamp
/// that increases from the front (oldest) to the back (most recent). A bumped
/// variable is moved to the back with a fresh stamp. A `search` cursor caches where
/// the most recent unassigned variable is: every variable behind it (more recent)
/// is assigned, so `pick` walks from the cursor towards the front and stops at the
/// first unassigned decision variable.
///
/// - `bump` only records the variable; `conflict_done` moves the recorded
///   variables to the back in the order of their old stamps (oldest first), so
///   that their relative order is kept, as in CaDiCaL. They are the variables
///   MiniSat's VSIDS bumps (all variables seen in the analysis above level 0).
/// - `unassign(v)` moves the cursor to `v` if `v` is more recent than it.
/// - New variables are enqueued at the back, so with no conflicts yet the
///   variable created last is picked first (CaDiCaL's order; VSIDS picks the
///   first one).
/// - `random_var_freq` picks a uniformly random variable index (not a heap
///   position) with that probability.
/// - `rebuild` (from `simplify`) unlinks the variables assigned at level 0, which
///   are never unassigned again, and resets the cursor to the back.
#[derive(Clone, Debug, Default)]
pub struct Vmtf {
    prev: Vec<u32>,
    next: Vec<u32>,
    stamp: Vec<u64>,
    /// In the queue (variables fixed at level 0 are taken out by `rebuild`).
    linked: Vec<bool>,
    /// Oldest and most recent variable, [`NONE`] if the queue is empty.
    first: u32,
    last: u32,
    /// Every variable more recent than `search` is assigned (or not a decision
    /// variable). [`NONE`] only when that holds for the whole queue.
    search: u32,
    /// The last stamp given out.
    stamps: u64,
    /// Variables bumped in the current conflict.
    bumped: Vec<Var>,
}

impl Vmtf {
    fn unlink(&mut self, v: u32) {
        let (p, n) = (self.prev[v as usize], self.next[v as usize]);
        if p == NONE {
            self.first = n;
        } else {
            self.next[p as usize] = n;
        }
        if n == NONE {
            self.last = p;
        } else {
            self.prev[n as usize] = p;
        }
    }

    /// Appends `v` (not in the queue) at the back with a fresh stamp.
    fn enqueue(&mut self, v: u32) {
        self.prev[v as usize] = self.last;
        self.next[v as usize] = NONE;
        if self.last == NONE {
            self.first = v;
        } else {
            self.next[self.last as usize] = v;
        }
        self.last = v;
        self.stamps += 1;
        self.stamp[v as usize] = self.stamps;
    }

    /// Moves the cursor to `v` if `v` is more recent than the cursor.
    #[inline]
    fn update_search(&mut self, v: u32) {
        if self.search == NONE || self.stamp[v as usize] > self.stamp[self.search as usize] {
            self.search = v;
        }
    }

    /// The stamp of `v` (larger = more recently enqueued or bumped).
    pub fn stamp(&self, v: Var) -> u64 {
        self.stamp[v.index()]
    }

    /// The queue from the most recent variable to the oldest (tests and debugging).
    pub fn queue(&self) -> Vec<Var> {
        let mut out = Vec::new();
        let mut v = self.last;
        while v != NONE {
            out.push(Var(v));
            v = self.prev[v as usize];
        }
        out
    }
}

impl BranchHeuristic for Vmtf {
    fn from_options(_opts: &SolverOptions) -> Self {
        Vmtf {
            first: NONE,
            last: NONE,
            search: NONE,
            ..Vmtf::default()
        }
    }

    fn new_var(&mut self, v: Var, decision: bool, _seed: &mut f64) {
        debug_assert_eq!(v.index(), self.prev.len());
        self.prev.push(NONE);
        self.next.push(NONE);
        self.stamp.push(0);
        self.linked.push(true);
        self.enqueue(v.0);
        if decision {
            self.search = v.0;
        }
    }

    #[inline]
    fn bump(&mut self, v: Var) {
        self.bumped.push(v);
    }

    fn conflict_done(&mut self, assigns: &[LBool]) {
        let mut bumped = std::mem::take(&mut self.bumped);
        bumped.sort_unstable_by_key(|v| self.stamp[v.index()]);
        for &v in &bumped {
            debug_assert!(self.linked[v.index()], "a variable fixed at level 0 was bumped");
            if self.last != v.0 {
                self.unlink(v.0);
                self.enqueue(v.0);
            } else {
                self.stamps += 1;
                self.stamp[v.index()] = self.stamps;
            }
            // `v` is now the most recent variable; a cursor on it stays valid.
            if assigns[v.index()].is_undef() {
                self.search = v.0;
            }
        }
        bumped.clear();
        self.bumped = bumped;
    }

    #[inline]
    fn unassign(&mut self, v: Var, decision: &[bool]) {
        if decision[v.index()] && self.linked[v.index()] {
            self.update_search(v.0);
        }
    }

    fn pick(&mut self, ctx: PickContext<'_>) -> Option<Var> {
        let n = self.prev.len();
        if drand(ctx.seed) < ctx.random_var_freq && n > 0 {
            let v = irand(ctx.seed, n as i32) as usize;
            if ctx.assigns[v].is_undef() && ctx.decision[v] {
                *ctx.rnd_decisions += 1;
                return Some(Var(v as u32));
            }
        }
        let mut v = self.search;
        while v != NONE && (!ctx.assigns[v as usize].is_undef() || !ctx.decision[v as usize]) {
            v = self.prev[v as usize];
        }
        self.search = v;
        (v != NONE).then_some(Var(v))
    }

    fn rebuild(&mut self, assigns: &[LBool], _decision: &[bool]) {
        for (v, a) in assigns.iter().enumerate() {
            if self.linked[v] && !a.is_undef() {
                self.unlink(v as u32);
                self.linked[v] = false;
            }
        }
        self.search = self.last;
    }

    /// The queue back to creation order (the last variable created is the most
    /// recent), with the stamps of a new solver; then the variables assigned at
    /// level 0 are taken out, as `rebuild` does.
    fn reset(&mut self, assigns: &[LBool], decision: &[bool], _seed: &mut f64) {
        let n = self.prev.len();
        self.first = NONE;
        self.last = NONE;
        self.search = NONE;
        self.stamps = 0;
        self.bumped.clear();
        for v in 0..n as u32 {
            self.linked[v as usize] = true;
            self.enqueue(v);
            if decision[v as usize] {
                self.search = v;
            }
        }
        self.rebuild(assigns, decision);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(assigns: &'a [LBool], decision: &'a [bool], seed: &'a mut f64, rnd: &'a mut u64) -> PickContext<'a> {
        PickContext {
            assigns,
            decision,
            seed,
            random_var_freq: 0.0,
            rnd_decisions: rnd,
        }
    }

    #[test]
    fn vmtf_moves_bumped_variables_to_the_back_in_stamp_order() {
        let mut h = Vmtf::from_options(&SolverOptions::default());
        let mut seed = 1.0;
        for i in 0..5 {
            h.new_var(Var(i), true, &mut seed);
        }
        assert_eq!(h.queue(), [4, 3, 2, 1, 0].map(Var));
        let mut assigns = vec![LBool::Undef; 5];
        let decision = vec![true; 5];
        let mut rnd = 0;
        assert_eq!(h.pick(ctx(&assigns, &decision, &mut seed, &mut rnd)), Some(Var(4)));

        // Bump 0 and 2 (recorded in the opposite order): they keep their relative order.
        h.bump(Var(2));
        h.bump(Var(0));
        h.conflict_done(&assigns);
        assert_eq!(h.queue(), [2, 0, 4, 3, 1].map(Var));
        assert_eq!(h.pick(ctx(&assigns, &decision, &mut seed, &mut rnd)), Some(Var(2)));

        // Assigned variables are skipped; unassigning a more recent one moves the cursor back.
        assigns[2] = LBool::True;
        assigns[0] = LBool::False;
        assert_eq!(h.pick(ctx(&assigns, &decision, &mut seed, &mut rnd)), Some(Var(4)));
        assigns[4] = LBool::True;
        assert_eq!(h.pick(ctx(&assigns, &decision, &mut seed, &mut rnd)), Some(Var(3)));
        assigns[0] = LBool::Undef;
        h.unassign(Var(0), &decision);
        assert_eq!(h.pick(ctx(&assigns, &decision, &mut seed, &mut rnd)), Some(Var(0)));

        // Level-0 variables leave the queue on rebuild.
        assigns = vec![LBool::Undef; 5];
        assigns[4] = LBool::True;
        h.rebuild(&assigns, &decision);
        assert_eq!(h.queue(), [2, 0, 3, 1].map(Var));
        assert_eq!(h.pick(ctx(&assigns, &decision, &mut seed, &mut rnd)), Some(Var(2)));
        let all = vec![LBool::True; 5];
        assert_eq!(h.pick(ctx(&all, &decision, &mut seed, &mut rnd)), None);
        assert_eq!(rnd, 0);
    }
}
