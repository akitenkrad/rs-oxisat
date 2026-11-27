//! Differential testing on random 3-SAT near the phase transition
//! (clauses = round(4.26 * vars)): our `Solver`, `reference::solve` and splr
//! must agree on SAT/UNSAT, and every SAT model must pass `check_model`.
//!
//! Since phase 3 `Solver` learns clauses and backjumps, so its search tree no
//! longer matches the reference DPLL; only the answers are compared.
//!
//! - 1,000 instances with 20–50 variables: `Solver` vs `reference` vs splr.
//! - 300 instances with 60–100 variables: `Solver` vs splr only (the reference
//!   DPLL is too slow there).

mod common;

use common::{SplitMix64, bool_model, load, random_3sat};
use minisat_rs::{Cnf, SolveResult, check_model, reference};
use splr::{Certificate, SolverError};

/// Base seed; instance `i` uses seed `BASE_SEED + i`, so every instance is
/// reproducible on its own.
const BASE_SEED: u64 = 0x5EED_2026_1127_0000;

/// SAT/UNSAT according to splr. Trivially-UNSAT inputs may surface as errors.
fn splr_is_sat(cnf: &Cnf) -> bool {
    match Certificate::try_from(cnf.to_dimacs_vecs()) {
        Ok(Certificate::SAT(lits)) => {
            let mut model = vec![false; cnf.num_vars];
            for d in lits {
                let v = d.unsigned_abs() as usize - 1;
                if v < model.len() {
                    model[v] = d > 0;
                }
            }
            assert_eq!(check_model(cnf, &model), Ok(()), "splr returned a bad model");
            true
        }
        Ok(Certificate::UNSAT) => false,
        Err(SolverError::EmptyClause) | Err(SolverError::RootLevelConflict(_)) | Err(SolverError::Inconsistent) => false,
        Err(e) => panic!("splr failed: {e:?}"),
    }
}

/// Seeds of the 60–100-variable set start here, disjoint from the small set.
const LARGE_BASE_SEED: u64 = 0x5EED_2026_1127_8000;

/// Runs one instance with `min_vars..=max_vars` variables; returns whether it was SAT.
fn check_instance(base_seed: u64, index: u64, min_vars: usize, max_vars: usize, with_reference: bool) -> bool {
    let seed = base_seed + index;
    let span = (max_vars - min_vars + 1) as u64;
    let num_vars = min_vars + SplitMix64::new(seed ^ 0xA5A5_A5A5).below(span) as usize;
    let num_clauses = (4.26 * num_vars as f64).round() as usize;
    let cnf = random_3sat(num_vars, num_clauses, seed);
    let ctx = format!("instance {index} (seed {seed:#x}, {num_vars} vars, {num_clauses} clauses)");

    let mut solver = load(&cnf);
    let ours = solver.solve();
    let ours_sat = ours == SolveResult::Sat;
    if ours_sat {
        let model = bool_model(&solver);
        assert_eq!(model.len(), num_vars, "{ctx}: model length");
        assert_eq!(check_model(&cnf, &model), Ok(()), "{ctx}: our model");
    } else {
        assert!(solver.model().is_empty(), "{ctx}: UNSAT must leave no model");
    }

    if with_reference {
        let reference_model = reference::solve(&cnf);
        if let Some(m) = &reference_model {
            assert_eq!(check_model(&cnf, m), Ok(()), "{ctx}: reference model");
        }
        assert_eq!(ours_sat, reference_model.is_some(), "{ctx}: Solver vs reference");
    }

    assert_eq!(ours_sat, splr_is_sat(&cnf), "{ctx}: Solver vs splr");
    ours_sat
}

fn run(base_seed: u64, n: u64, min_vars: usize, max_vars: usize, with_reference: bool) {
    let sat = (0..n)
        .filter(|&i| check_instance(base_seed, i, min_vars, max_vars, with_reference))
        .count();
    println!("{n} instances ({min_vars}-{max_vars} vars): {sat} SAT, {} UNSAT", n as usize - sat);
    // Near the threshold both outcomes must occur; otherwise the generator is broken.
    assert!(sat > 0 && sat < n as usize, "degenerate SAT/UNSAT split");
}

#[test]
fn differential_100_random_3sat() {
    run(BASE_SEED, 100, 20, 50, true);
}

#[test]
fn differential_1000_random_3sat() {
    run(BASE_SEED, 1000, 20, 50, true);
}

/// 60–100 variables, checked against splr only.
#[test]
fn differential_300_random_3sat_60_to_100_vars_vs_splr() {
    run(LARGE_BASE_SEED, 300, 60, 100, false);
}
