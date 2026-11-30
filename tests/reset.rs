//! `Solver::reset_heuristic` and `Solver::reset_phases` (not in MiniSat).
//!
//! With no learnt clauses and the clauses in the same state, a solver reset
//! after a query must search exactly as a new solver: same answer, decisions,
//! conflicts and propagations. The first query below solves only the
//! all-negative clauses of a pigeonhole formula: the all-false assignment
//! satisfies them without a conflict, and propagation never visits them (their
//! watches are on positive literals' lists), so the clause database is left as
//! a new solver has it, while the decision heuristic (heap / queue order, random
//! generator) and the saved phases are not.

use oxisat::{
    BranchHeuristic, Glucose, LBool, LbdReduction, Lit, Luby, ReductionPolicy, RestartPolicy, SolveResult, Solver, SolverOptions, Stats, Var, Vmtf,
    Vsids, branch::PickContext,
};

/// PHP(p, h) split into the "at least one hole per pigeon" clauses (positive)
/// and the "at most one pigeon per hole" clauses (negative).
fn pigeonhole(p: usize, h: usize) -> (usize, Vec<Vec<Lit>>, Vec<Vec<Lit>>) {
    let x = |i: usize, j: usize| Var((i * h + j) as u32);
    let pos = (0..p).map(|i| (0..h).map(|j| x(i, j).pos_lit()).collect()).collect();
    let mut neg = Vec::new();
    for j in 0..h {
        for i in 0..p {
            for k in i + 1..p {
                neg.push(vec![x(i, j).neg_lit(), x(k, j).neg_lit()]);
            }
        }
    }
    (p * h, pos, neg)
}

fn diff(after: &Stats, before: &Stats) -> (u64, u64, u64, u64) {
    (
        after.decisions - before.decisions,
        after.conflicts - before.conflicts,
        after.propagations - before.propagations,
        after.rnd_decisions - before.rnd_decisions,
    )
}

/// Returns (fresh, reset, not reset) search counts of the second query.
fn compare<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(
    opts: SolverOptions,
    p: usize,
    h: usize,
    assumptions: &[Lit],
) -> [(SolveResult, (u64, u64, u64, u64)); 3] {
    let (n, pos, neg) = pigeonhole(p, h);

    let mut fresh = Solver::<B, R, D>::with_components(opts);
    for _ in 0..n {
        fresh.new_var();
    }
    for c in neg.iter().chain(&pos) {
        fresh.add_clause(c);
    }
    let r_fresh = fresh.solve_with(assumptions);
    let s_fresh = diff(fresh.stats(), &Stats::default());

    let mut out = Vec::new();
    for reset in [true, false] {
        let mut s = Solver::<B, R, D>::with_components(opts);
        for _ in 0..n {
            s.new_var();
        }
        for c in &neg {
            s.add_clause(c);
        }
        // The last pigeons in the last holes (the variables VMTF picks first),
        // and pigeon 0 in hole 0 (the one VSIDS picks first): changes their saved phases.
        let mut first: Vec<Lit> = (0..h.min(p) / 2).map(|i| Var(((p - 1 - i) * h + (h - 1 - i)) as u32).pos_lit()).collect();
        first.push(Var(0).pos_lit());
        assert_eq!(s.solve_with(&first), SolveResult::Sat);
        assert_eq!(s.stats().conflicts, 0, "the first query must not learn anything");
        for c in &pos {
            s.add_clause(c);
        }
        if reset {
            s.reset_heuristic();
            s.reset_phases();
        }
        let before = *s.stats();
        let r = s.solve_with(assumptions);
        out.push((r, diff(s.stats(), &before)));
    }
    [(r_fresh, s_fresh), out[0], out[1]]
}

fn check<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(label: &str, opts: SolverOptions) {
    let mut differs = 0;
    let cases: [(usize, usize, Vec<Lit>); 4] = [
        (6, 5, vec![]),
        (7, 6, vec![]),
        // SAT, with the search steered by assumptions.
        (6, 6, vec![Var(0).pos_lit()]),
        (7, 7, vec![Var(8).pos_lit(), Var(3).neg_lit()]),
    ];
    for (p, h, a) in &cases {
        let [fresh, reset, kept] = compare::<B, R, D>(opts, *p, *h, a);
        assert_eq!(fresh, reset, "{label} PHP({p}, {h}): reset solver differs from a new one");
        assert!(fresh.1.0 > 0 && (fresh.0 == SolveResult::Sat || fresh.1.1 > 0), "{label}: trivial case");
        if kept != fresh {
            differs += 1;
        }
    }
    // Without the reset the second query searches differently on some case,
    // otherwise the test would show nothing.
    assert!(differs > 0, "{label}: the reset made no difference on any case");
}

fn rnd_init() -> SolverOptions {
    SolverOptions {
        rnd_init_act: true,
        ..SolverOptions::default()
    }
}

fn rnd_freq() -> SolverOptions {
    SolverOptions {
        random_var_freq: 0.05,
        rnd_init_act: true,
        ..SolverOptions::default()
    }
}

#[test]
fn vsids_reset_searches_as_a_new_solver() {
    check::<Vsids, Luby, oxisat::ActivityReduction>("vsids", SolverOptions::default());
}

#[test]
fn vsids_reset_with_random_initial_activity() {
    check::<Vsids, Luby, oxisat::ActivityReduction>("vsids rnd-init", rnd_init());
}

#[test]
fn vsids_reset_with_random_decisions() {
    check::<Vsids, Luby, oxisat::ActivityReduction>("vsids rnd-freq", rnd_freq());
}

#[test]
fn vmtf_reset_searches_as_a_new_solver() {
    check::<Vmtf, Luby, oxisat::ActivityReduction>("vmtf", SolverOptions::default());
}

#[test]
fn vmtf_reset_with_random_initial_activity() {
    check::<Vmtf, Luby, oxisat::ActivityReduction>("vmtf rnd-init", rnd_init());
}

#[test]
fn vmtf_reset_with_random_decisions() {
    check::<Vmtf, Glucose, LbdReduction>("vmtf glucose lbd rnd-freq", rnd_freq());
}

#[test]
fn reset_keeps_learnt_clauses_and_answers_stay_right() {
    let (n, pos, neg) = pigeonhole(7, 6);
    let mut s = Solver::new();
    for _ in 0..n {
        s.new_var();
    }
    for c in neg.iter().chain(&pos) {
        s.add_clause(c);
    }
    // Queries under assumptions that pin pigeon 0 to a hole: all UNSAT, and the
    // solver stays okay because the answer depends on the assumption.
    for j in 0..6 {
        let a = [Var(j).pos_lit()];
        let learnts = s.num_learnts();
        s.reset_heuristic();
        s.reset_phases();
        assert_eq!(s.num_learnts(), learnts, "reset dropped learnt clauses");
        assert_eq!(s.solve_with(&a), SolveResult::Unsat);
        assert!(s.okay() || s.conflict().is_empty());
        if !s.okay() {
            break;
        }
    }
    assert_eq!(s.solve(), SolveResult::Unsat);
}

/// A heuristic that does not override `reset`: the trait's default must keep
/// existing implementations compiling and leave their state alone.
#[derive(Clone, Debug)]
struct NoReset(Vsids);

impl BranchHeuristic for NoReset {
    fn from_options(opts: &SolverOptions) -> Self {
        NoReset(Vsids::from_options(opts))
    }
    fn new_var(&mut self, v: Var, decision: bool, seed: &mut f64) {
        self.0.new_var(v, decision, seed)
    }
    fn bump(&mut self, v: Var) {
        self.0.bump(v)
    }
    fn conflict_done(&mut self, assigns: &[LBool]) {
        self.0.conflict_done(assigns)
    }
    fn unassign(&mut self, v: Var, decision: &[bool]) {
        self.0.unassign(v, decision)
    }
    fn pick(&mut self, ctx: PickContext<'_>) -> Option<Var> {
        self.0.pick(ctx)
    }
    fn rebuild(&mut self, assigns: &[LBool], decision: &[bool]) {
        self.0.rebuild(assigns, decision)
    }
}

#[test]
fn the_default_reset_keeps_the_heuristic_state() {
    let (n, pos, neg) = pigeonhole(6, 5);
    let mut s = Solver::<NoReset, Luby, oxisat::ActivityReduction>::with_components(SolverOptions::default());
    for _ in 0..n {
        s.new_var();
    }
    for c in neg.iter().chain(&pos) {
        s.add_clause(c);
    }
    assert_eq!(s.solve_with(&[Var(0).pos_lit()]), SolveResult::Unsat);
    let before: Vec<f64> = (0..n as u32).map(|v| s.branch_heuristic().0.activity(Var(v))).collect();
    assert!(before.iter().any(|&a| a > 0.0));
    s.reset_heuristic();
    let after: Vec<f64> = (0..n as u32).map(|v| s.branch_heuristic().0.activity(Var(v))).collect();
    assert_eq!(before, after);

    // Vsids overrides it: every activity back to 0.
    let mut t = Solver::new();
    for _ in 0..n {
        t.new_var();
    }
    for c in neg.iter().chain(&pos) {
        t.add_clause(c);
    }
    assert_eq!(t.solve_with(&[Var(0).pos_lit()]), SolveResult::Unsat);
    t.reset_heuristic();
    assert!((0..n as u32).all(|v| t.branch_heuristic().activity(Var(v)) == 0.0));
}
