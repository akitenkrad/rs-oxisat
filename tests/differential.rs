//! Differential testing on random 3-SAT near the phase transition
//! (clauses = round(4.26 * vars)): our `Solver`, `reference::solve` and splr
//! must agree on SAT/UNSAT, and every SAT model must pass `check_model`.
//!
//! `Solver` and `reference` also branch identically (lowest unassigned variable,
//! `false` first, chronological backtracking), so their search trees must match:
//! the same number of conflicts on every instance, the same number of decisions
//! on UNSAT instances, and at least as many decisions for `Solver` on SAT ones
//! (the reference stops once every clause is satisfied, `Solver` once every
//! variable is assigned).

mod common;

use common::{SplitMix64, bool_model, load, random_3sat};
use minisat_rs::{Cnf, SolveResult, Stats, check_model, reference};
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

/// Runs one instance; returns whether it was SAT.
fn check_instance(index: u64) -> bool {
    let seed = BASE_SEED + index;
    let num_vars = 20 + SplitMix64::new(seed ^ 0xA5A5_A5A5).below(31) as usize; // 20..=50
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

    let mut ref_stats = Stats::default();
    let reference_model = reference::solve_with_stats(&cnf, &mut ref_stats);
    if let Some(m) = &reference_model {
        assert_eq!(check_model(&cnf, m), Ok(()), "{ctx}: reference model");
    }
    assert_eq!(ours_sat, reference_model.is_some(), "{ctx}: Solver vs reference");

    // Exactness: identical search trees.
    let stats = solver.stats();
    assert_eq!(stats.conflicts, ref_stats.conflicts, "{ctx}: conflicts, Solver vs reference");
    if ours_sat {
        assert!(
            stats.decisions >= ref_stats.decisions,
            "{ctx}: SAT decisions, Solver {} < reference {}",
            stats.decisions,
            ref_stats.decisions
        );
    } else {
        assert_eq!(stats.decisions, ref_stats.decisions, "{ctx}: UNSAT decisions, Solver vs reference");
    }

    assert_eq!(ours_sat, splr_is_sat(&cnf), "{ctx}: Solver vs splr");
    ours_sat
}

fn run(n: u64) {
    let sat = (0..n).filter(|&i| check_instance(i)).count();
    println!("{n} instances: {sat} SAT, {} UNSAT", n as usize - sat);
    // Near the threshold both outcomes must occur; otherwise the generator is broken.
    assert!(sat > 0 && sat < n as usize, "degenerate SAT/UNSAT split");
}

#[test]
fn differential_100_random_3sat() {
    run(100);
}

#[test]
fn differential_1000_random_3sat() {
    run(1000);
}
