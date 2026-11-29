//! Solving under assumptions (MiniSat's `solve(assumps)` and `conflict`):
//! [`Solver::solve_with`] and [`Solver::conflict`].
//!
//! - hand-made cases: a SAT model satisfies every clause and every assumption;
//!   an UNSAT answer caused by the assumptions gives a conflict made of negated
//!   assumptions, leaves the solver `okay()` and lets it solve again (with other
//!   assumptions, without any, after adding clauses); a clause set that is UNSAT
//!   by itself gives an empty conflict and `okay() == false`;
//! - `solve_with(&[])` is `solve()`: same answer, model and statistics;
//! - differential: random CNFs with random assumptions (duplicated and
//!   contradictory ones included), several calls on the same solver with clauses
//!   added in between, compared with the reference DPLL on the CNF plus the
//!   assumptions as unit clauses; every conflict is checked for soundness (the
//!   CNF plus the assumptions it names, as units, is UNSAT). For all eight
//!   component combinations.
//!
//! The DRAT side (no empty clause for an UNSAT answer under assumptions) is in
//! `tests/drat.rs`.

mod common;

use common::{SplitMix64, random_3sat};
use oxisat::{
    ActivityReduction, BranchHeuristic, Cnf, Glucose, LBool, LbdReduction, Lit, Luby, ReductionPolicy, RestartPolicy, SolveResult, Solver,
    SolverOptions, Var, Vmtf, Vsids, check_model, dimacs, reference,
};

const BASE_SEED: u64 = 0xA55E_2026_1129_0000;

fn load<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(cnf: &Cnf) -> Solver<B, R, D> {
    load_with(cnf, SolverOptions::default())
}

fn load_with<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(cnf: &Cnf, opts: SolverOptions) -> Solver<B, R, D> {
    let mut s = Solver::<B, R, D>::with_components(opts);
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        if !s.add_clause(c) {
            break;
        }
    }
    s
}

fn model<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(s: &Solver<B, R, D>) -> Vec<bool> {
    s.model().iter().map(|&v| v == LBool::True).collect()
}

fn lits(ds: &[i32]) -> Vec<Lit> {
    ds.iter().map(|&d| Lit::from_dimacs(d).unwrap()).collect()
}

/// `cnf` plus one unit clause per literal of `units`.
fn with_units(cnf: &Cnf, units: &[Lit]) -> Cnf {
    let mut c = cnf.clone();
    c.clauses.extend(units.iter().map(|&l| vec![l]));
    c
}

/// Checks the answer of `s.solve_with(assumptions)` against the reference DPLL
/// and the contract of `model` / `conflict` / `okay`. Returns whether the answer
/// was UNSAT because of the assumptions (non-empty conflict).
fn check_call<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(s: &mut Solver<B, R, D>, cnf: &Cnf, assumptions: &[Lit], ctx: &str) -> bool {
    let res = s.solve_with(assumptions);
    let expected_sat = reference::solve(&with_units(cnf, assumptions)).is_some();
    assert_eq!(
        res == SolveResult::Sat,
        expected_sat,
        "{ctx}: Solver vs reference (CNF + assumptions as units)"
    );
    match res {
        SolveResult::Sat => {
            assert!(s.okay(), "{ctx}");
            assert!(s.conflict().is_empty(), "{ctx}: conflict after SAT");
            let m = model(s);
            assert_eq!(m.len(), cnf.num_vars, "{ctx}: model length");
            assert_eq!(
                check_model(&with_units(cnf, assumptions), &m),
                Ok(()),
                "{ctx}: model vs clauses and assumptions"
            );
            false
        }
        SolveResult::Unsat => {
            assert!(s.model().is_empty(), "{ctx}: UNSAT must leave no model");
            let conflict = s.conflict().to_vec();
            if conflict.is_empty() {
                assert!(!s.okay(), "{ctx}: empty conflict but okay()");
                assert!(reference::solve(cnf).is_none(), "{ctx}: empty conflict but the CNF is SAT");
                false
            } else {
                assert!(s.okay(), "{ctx}: UNSAT under assumptions must leave the solver okay");
                for &l in &conflict {
                    assert!(
                        assumptions.contains(&!l),
                        "{ctx}: conflict literal {l} is not a negated assumption {assumptions:?}"
                    );
                }
                let core: Vec<Lit> = conflict.iter().map(|&l| !l).collect();
                assert!(
                    reference::solve(&with_units(cnf, &core)).is_none(),
                    "{ctx}: CNF + the assumptions named by the conflict {conflict:?} is SAT"
                );
                true
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Hand-made cases

fn cnf(text: &str) -> Cnf {
    dimacs::parse_str(text).expect("parse")
}

#[test]
fn sat_under_assumptions_satisfies_them() {
    // (1 ∨ 2) ∧ (¬1 ∨ 3) ∧ (¬2 ∨ ¬3)
    let c = cnf("p cnf 3 3\n1 2 0\n-1 3 0\n-2 -3 0\n");
    for a in [vec![1], vec![-1], vec![2], vec![-3], vec![1, 3], vec![-1, 2, -3], vec![], vec![1, 1]] {
        let mut s: Solver = load(&c);
        let assumptions = lits(&a);
        assert_eq!(s.solve_with(&assumptions), SolveResult::Sat, "{a:?}");
        let m = model(&s);
        assert_eq!(check_model(&with_units(&c, &assumptions), &m), Ok(()), "{a:?}");
        assert!(s.conflict().is_empty());
    }
}

#[test]
fn unsat_under_assumptions_gives_a_conflict_and_stays_okay() {
    // 1 → 2, 2 → 3.
    let c = cnf("p cnf 4 2\n-1 2 0\n-2 3 0\n");
    let mut s: Solver = load(&c);
    // Assumption 4 is irrelevant and must not be in the conflict.
    assert_eq!(s.solve_with(&lits(&[4, 1, -3])), SolveResult::Unsat);
    let mut conflict: Vec<i32> = s.conflict().iter().map(|l| l.to_dimacs()).collect();
    conflict.sort_unstable();
    assert_eq!(conflict, vec![-1, 3]);
    assert!(s.okay());

    // Solve again: other assumptions, none, then after adding a clause.
    assert_eq!(s.solve_with(&lits(&[1])), SolveResult::Sat);
    assert!(s.conflict().is_empty());
    assert_eq!(s.solve(), SolveResult::Sat);
    assert!(s.add_clause(&lits(&[1])));
    assert_eq!(s.solve_with(&lits(&[-3])), SolveResult::Unsat);
    // Now ¬3 is false at level 0: the conflict is the unit [3].
    assert_eq!(s.conflict(), &lits(&[3])[..]);
    assert!(s.okay());
    assert_eq!(s.solve(), SolveResult::Sat);
    assert_eq!(model(&s), vec![true, true, true, s.model()[3] == LBool::True]);
}

#[test]
fn contradictory_and_level_zero_assumptions() {
    let c = cnf("p cnf 2 1\n1 0\n");
    let mut s: Solver = load(&c);
    // x2 ∧ ¬x2.
    assert_eq!(s.solve_with(&lits(&[2, -2])), SolveResult::Unsat);
    let mut conflict: Vec<i32> = s.conflict().iter().map(|l| l.to_dimacs()).collect();
    conflict.sort_unstable();
    assert_eq!(conflict, vec![-2, 2]);
    assert!(s.okay());
    // ¬x1 is false at level 0.
    assert_eq!(s.solve_with(&lits(&[2, -1])), SolveResult::Unsat);
    assert_eq!(s.conflict(), &lits(&[1])[..]);
    // x1 is true at level 0: a dummy level, then SAT.
    assert_eq!(s.solve_with(&lits(&[1, -2])), SolveResult::Sat);
    assert_eq!(model(&s), vec![true, false]);
}

#[test]
fn clause_set_unsat_gives_an_empty_conflict() {
    // Pigeonhole 3 pigeons, 2 holes: UNSAT by itself, needs search.
    let c = cnf("p cnf 6 9\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n");
    let mut s: Solver = load(&c);
    assert!(s.okay());
    // Assumptions that do not decide anything themselves.
    let res = s.solve_with(&lits(&[1]));
    assert_eq!(res, SolveResult::Unsat);
    if s.conflict().is_empty() {
        assert!(!s.okay());
    } else {
        // The search may first refute the assumption; the clause set is still
        // refuted afterwards.
        assert!(s.okay());
        assert_eq!(s.solve(), SolveResult::Unsat);
        assert!(s.conflict().is_empty());
        assert!(!s.okay());
    }
    // Once not okay, every call is UNSAT with an empty conflict.
    assert_eq!(s.solve_with(&lits(&[2])), SolveResult::Unsat);
    assert!(s.conflict().is_empty());
    assert!(!s.okay());

    // UNSAT already at level 0.
    let mut s: Solver = load(&cnf("p cnf 2 2\n1 0\n-1 0\n"));
    assert_eq!(s.solve_with(&lits(&[2])), SolveResult::Unsat);
    assert!(s.conflict().is_empty());
    assert!(!s.okay());
}

#[test]
#[should_panic(expected = "undeclared variable")]
fn assumption_on_an_undeclared_variable_panics() {
    let mut s = Solver::new();
    s.new_var();
    s.solve_with(&[Var(1).pos_lit()]);
}

// ---------------------------------------------------------------------------
// `solve_with(&[])` is `solve()`

fn empty_assumptions_are_solve<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(label: &str) {
    for i in 0..60u64 {
        let seed = BASE_SEED + 0x1000 + i;
        let n = 40 + SplitMix64::new(seed).below(41) as usize;
        let c = random_3sat(n, (4.26 * n as f64).round() as usize, seed);
        let mut a: Solver<B, R, D> = load(&c);
        let mut b: Solver<B, R, D> = load(&c);
        let ra = a.solve();
        let rb = b.solve_with(&[]);
        assert_eq!(ra, rb, "{label} instance {i}");
        assert_eq!(a.stats(), b.stats(), "{label} instance {i}: statistics");
        assert_eq!(a.model(), b.model(), "{label} instance {i}: model");
    }
}

// ---------------------------------------------------------------------------
// Differential

/// As `tests/components.rs`: restarts after 1, 1, 2, ... conflicts (Luby) or
/// a short LBD queue (Glucose), a tiny learnt limit or frequent LBD
/// reductions, and garbage collection on any waste.
fn stress_options() -> SolverOptions {
    SolverOptions {
        garbage_frac: 0.0,
        restart_first: 1,
        learntsize_factor: 0.01,
        glucose_k: 1.5,
        glucose_lbd_queue: 5,
        glucose_trail_queue: 20,
        glucose_blocking_min: 0,
        reduce_first: 10,
        reduce_inc: 2,
        ..SolverOptions::default()
    }
}

fn differential<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(label: &str, opts: SolverOptions) {
    let (mut calls, mut sat, mut unsat_assumptions, mut unsat_cnf) = (0, 0, 0, 0);
    for i in 0..150u64 {
        let seed = BASE_SEED + i;
        let mut rng = SplitMix64::new(seed ^ 0x5A5A_5A5A);
        let n = 10 + rng.below(21) as usize;
        // Ratios from 3.0 to 4.4: mostly SAT, so that assumptions decide the answer.
        let ratio = 3.0 + rng.below(15) as f64 / 10.0;
        let mut c = random_3sat(n, (ratio * n as f64).round() as usize, seed);
        let mut s: Solver<B, R, D> = load_with(&c, opts);
        for round in 0..6 {
            let ctx = format!("{label}: instance {i} (seed {seed:#x}, {n} vars), round {round}");
            let k = if round == 5 { 0 } else { rng.below(7) as usize };
            let assumptions: Vec<Lit> = (0..k).map(|_| Lit::new(Var(rng.below(n as u64) as u32), rng.coin())).collect();
            calls += 1;
            if check_call(&mut s, &c, &assumptions, &ctx) {
                unsat_assumptions += 1;
            } else if s.okay() {
                sat += 1;
            } else {
                unsat_cnf += 1;
            }
            if round == 2 {
                // Add a random clause between calls.
                let cl: Vec<Lit> = (0..3).map(|_| Lit::new(Var(rng.below(n as u64) as u32), rng.coin())).collect();
                s.add_clause(&cl);
                c.clauses.push(cl);
            }
        }
    }
    println!("{label}: {calls} calls: {sat} SAT, {unsat_assumptions} UNSAT under assumptions, {unsat_cnf} UNSAT clause set");
    assert!(sat > 0 && unsat_assumptions > 50 && unsat_cnf > 0, "{label}: degenerate split");
}

macro_rules! combos {
    ($($name:ident: $b:ty, $r:ty, $d:ty;)*) => {
        $(
            mod $name {
                use super::*;

                #[test]
                fn differential_with_assumptions() {
                    differential::<$b, $r, $d>(stringify!($name), SolverOptions::default());
                }

                /// Restarts, reductions and garbage collection on almost every
                /// conflict, so the assumptions are decided again many times.
                #[test]
                fn differential_with_assumptions_stress() {
                    differential::<$b, $r, $d>(concat!(stringify!($name), " (stress)"), stress_options());
                }

                #[test]
                fn empty_assumptions_equal_solve() {
                    empty_assumptions_are_solve::<$b, $r, $d>(stringify!($name));
                }
            }
        )*
    };
}

combos! {
    vsids_luby_activity: Vsids, Luby, ActivityReduction;
    vsids_luby_lbd: Vsids, Luby, LbdReduction;
    vsids_glucose_activity: Vsids, Glucose, ActivityReduction;
    vsids_glucose_lbd: Vsids, Glucose, LbdReduction;
    vmtf_luby_activity: Vmtf, Luby, ActivityReduction;
    vmtf_luby_lbd: Vmtf, Luby, LbdReduction;
    vmtf_glucose_activity: Vmtf, Glucose, ActivityReduction;
    vmtf_glucose_lbd: Vmtf, Glucose, LbdReduction;
}
