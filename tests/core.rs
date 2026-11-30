//! Minimal UNSAT cores of the assumptions (`Solver::minimize_core`,
//! `Solver::minimize_core_limited`).
//!
//! - The core is a subset of the assumptions, UNSAT with the clause set, and
//!   minimal: without any one of its literals the clause set is satisfiable
//!   (both checked with the reference solver).
//! - `None` exactly when the clause set is satisfiable under the assumptions;
//!   an empty core when it is UNSAT by itself.
//! - Under budgets, a stopped check keeps its literal and reports `minimal: false`.

mod common;

use common::{SplitMix64, random_3sat};
use oxisat::{Cnf, CoreResult, Lit, SolveResult, Solver, Var, reference};

fn sat_under(cnf: &Cnf, assumptions: &[Lit]) -> bool {
    let mut c = cnf.clone();
    c.clauses.extend(assumptions.iter().map(|&l| vec![l]));
    reference::solve(&c).is_some()
}

fn check_core(cnf: &Cnf, assumptions: &[Lit], core: &[Lit], ctx: &str) {
    for l in core {
        assert!(assumptions.contains(l), "{ctx}: {l} is not an assumption");
    }
    let mut sorted = core.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), core.len(), "{ctx}: repeated literal");
    assert!(!sat_under(cnf, core), "{ctx}: the core is satisfiable");
    for i in 0..core.len() {
        let mut rest = core.to_vec();
        rest.remove(i);
        assert!(sat_under(cnf, &rest), "{ctx}: not minimal, {} can go", core[i]);
    }
}

#[test]
fn cores_are_unsat_and_minimal() {
    let mut rng = SplitMix64::new(0xC0DE_2026);
    let (mut unsat, mut sat, mut shrunk) = (0, 0, 0);
    for round in 0..300 {
        let n = 20 + rng.below(16) as usize;
        let cnf = random_3sat(n, (n as f64 * (2.5 + rng.below(15) as f64 / 10.0)) as usize, rng.next_u64());
        if reference::solve(&cnf).is_none() {
            continue;
        }
        let k = 4 + rng.below(12) as usize;
        let mut assumptions: Vec<Lit> = (0..k).map(|_| Lit::new(Var(rng.below(n as u64) as u32), rng.coin())).collect();
        assumptions.dedup();
        let mut s = common::load(&cnf);
        let ctx = format!("round {round}");
        match s.minimize_core(&assumptions) {
            None => {
                assert!(sat_under(&cnf, &assumptions), "{ctx}: None but UNSAT");
                sat += 1;
            }
            Some(core) => {
                check_core(&cnf, &assumptions, &core, &ctx);
                assert!(s.okay(), "{ctx}");
                // The first conflict, for comparison.
                assert_eq!(s.solve_with(&assumptions), SolveResult::Unsat);
                if core.len() < s.conflict().len() {
                    shrunk += 1;
                }
                unsat += 1;
                // The clause set is unchanged: the same answers as a new solver.
                let mut fresh = common::load(&cnf);
                for l in &assumptions {
                    assert_eq!(s.solve_with(&[*l]), fresh.solve_with(&[*l]), "{ctx}");
                }
                // Under the budgets, without a limit: minimal too.
                match s.minimize_core_limited(&assumptions) {
                    CoreResult::Unsat { core, minimal } => {
                        assert!(minimal, "{ctx}");
                        check_core(&cnf, &assumptions, &core, &ctx);
                    }
                    other => panic!("{ctx}: {other:?}"),
                }
            }
        }
    }
    eprintln!("{unsat} UNSAT (core smaller than the conflict in {shrunk}), {sat} SAT");
    assert!(unsat > 50 && sat > 20 && shrunk > 5);
}

#[test]
fn unsat_clause_set_gives_an_empty_core() {
    let mut s = Solver::new();
    let (a, b) = (s.new_var(), s.new_var());
    s.add_clause(&[a.pos_lit(), b.pos_lit()]);
    s.add_clause(&[a.pos_lit(), b.neg_lit()]);
    s.add_clause(&[a.neg_lit(), b.pos_lit()]);
    s.add_clause(&[a.neg_lit(), b.neg_lit()]);
    assert_eq!(s.minimize_core(&[a.pos_lit()]), Some(vec![]));
    assert!(!s.okay());
    assert_eq!(s.minimize_core_limited(&[a.pos_lit()]), CoreResult::Unsat { core: vec![], minimal: true });
}

#[test]
fn repeated_and_unneeded_assumptions() {
    let mut s = Solver::new();
    let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
    s.add_clause(&[a.neg_lit(), b.neg_lit()]);
    let core = s
        .minimize_core(&[c.pos_lit(), a.pos_lit(), c.pos_lit(), b.pos_lit(), a.pos_lit()])
        .unwrap();
    assert_eq!(core, vec![a.pos_lit(), b.pos_lit()]);
    assert_eq!(s.minimize_core(&[]), None);
    // A literal and its negation.
    assert_eq!(
        s.minimize_core(&[b.pos_lit(), c.pos_lit(), c.neg_lit()]),
        Some(vec![c.pos_lit(), c.neg_lit()])
    );
}

/// PHP(p, h) with every clause guarded by `s`: UNSAT under `s`, and hard enough
/// that 10 conflicts do not decide it.
#[allow(clippy::needless_range_loop)]
fn guarded_pigeonhole(s: &mut Solver, sel: Lit, p: usize, h: usize) {
    let x: Vec<Vec<Var>> = (0..p).map(|_| (0..h).map(|_| s.new_var()).collect()).collect();
    for row in &x {
        s.add_clause_with_selector(sel, &row.iter().map(|v| v.pos_lit()).collect::<Vec<_>>());
    }
    for j in 0..h {
        for i in 0..p {
            for k in i + 1..p {
                s.add_clause_with_selector(sel, &[x[i][j].neg_lit(), x[k][j].neg_lit()]);
            }
        }
    }
}

#[test]
fn a_stopped_check_keeps_its_literal() {
    // Assumptions [s, t] with ¬s ∨ ¬t: the first conflict is {¬s, ¬t}. The only
    // minimal core is [s] (PHP(7, 6) under s), but proving that [s] alone is
    // UNSAT takes more than 10 conflicts.
    let build = || {
        let mut s = Solver::new();
        let sel = s.new_selector();
        let t = s.new_var().pos_lit();
        s.add_clause(&[!sel, !t]);
        guarded_pigeonhole(&mut s, sel, 7, 6);
        (s, sel, t)
    };
    let (mut s, sel, t) = build();
    s.set_conflict_budget(Some(10));
    assert_eq!(
        s.minimize_core_limited(&[sel, t]),
        CoreResult::Unsat {
            core: vec![sel, t],
            minimal: false
        }
    );
    s.set_conflict_budget(None);
    assert_eq!(
        s.minimize_core_limited(&[sel, t]),
        CoreResult::Unsat {
            core: vec![sel],
            minimal: true
        }
    );

    let (mut s, sel, t) = build();
    assert_eq!(s.minimize_core(&[sel, t]), Some(vec![sel]));
    // A budget of 0 stops the first call.
    s.set_conflict_budget(Some(0));
    assert_eq!(s.minimize_core_limited(&[sel, t]), CoreResult::Unknown);
    // The interrupt flag too.
    s.set_conflict_budget(None);
    s.interrupt_handle().interrupt();
    assert_eq!(s.minimize_core_limited(&[t]), CoreResult::Unknown);
    s.clear_interrupt();
    assert_eq!(s.minimize_core_limited(&[t]), CoreResult::Sat);
}
