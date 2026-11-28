//! Soundness of clause learning: every learnt clause must be implied by the input.
//!
//! For 300 random 3-SAT instances (20–40 variables, clauses = round(4.26 × vars),
//! fixed seeds), solve with `Solver`, then for each learnt clause `C` still known
//! to the solver (the first [`MAX_CHECKED_PER_INSTANCE`] of them, units included)
//! check with the reference DPLL that `CNF ∧ ¬C` is UNSAT. `¬C` is added as one
//! unit clause per literal.
//!
//! Since phase 4 learnt clauses are deleted by `reduce_db` and `simplify`, so
//! `learnt_clauses()` returns only the clauses still stored plus every learnt
//! unit. The test checks that the bookkeeping adds up (stored + units + removed =
//! learnt), and runs twice: with the default options, and with options that make
//! restarts, reduction and garbage collection happen constantly, so that the
//! stored clauses checked have been through relocation.
//!
//! Since phase 5 it also runs with each learnt-clause minimisation mode
//! (`ccmin_mode` 0, 1, 2) and with random decisions (`random_var_freq = 0.1`).

mod common;

use common::{SplitMix64, aggressive_options, load_with, random_3sat};
use minisat_rs::{Cnf, Lit, SolverOptions, reference};

const BASE_SEED: u64 = 0x1EA2_2026_1127_0000;
const INSTANCES: u64 = 300;
/// Cap on the learnt clauses checked per instance, to bound the runtime.
const MAX_CHECKED_PER_INSTANCE: usize = 50;

fn check_learnt_clauses(opts: SolverOptions, label: &str) {
    let mut checked = 0usize;
    let mut learnt_total = 0u64;
    let mut removed_total = 0u64;
    let mut gcs_total = 0u64;
    let mut units_checked = 0usize;
    let mut instances_with_learnts = 0usize;
    for index in 0..INSTANCES {
        let seed = BASE_SEED + index;
        let num_vars = 20 + SplitMix64::new(seed ^ 0x5A5A_5A5A).below(21) as usize; // 20..=40
        let num_clauses = (4.26 * num_vars as f64).round() as usize;
        let cnf = random_3sat(num_vars, num_clauses, seed);

        let mut solver = load_with(&cnf, opts);
        solver.solve();
        let learnts: Vec<Vec<Lit>> = solver.learnt_clauses().map(<[Lit]>::to_vec).collect();
        let stats = *solver.stats();
        let units: Vec<&Vec<Lit>> = learnts.iter().filter(|c| c.len() == 1).collect();
        let long: Vec<&Vec<Lit>> = learnts.iter().filter(|c| c.len() > 1).collect();
        assert_eq!(long.len(), solver.num_learnts(), "instance {index}: stored learnts");
        assert_eq!(
            learnts.len() as u64 + stats.removed_learnts,
            stats.learnts,
            "instance {index}: stored + units + removed vs learnt"
        );
        learnt_total += stats.learnts;
        removed_total += stats.removed_learnts;
        gcs_total += stats.gcs;
        if !learnts.is_empty() {
            instances_with_learnts += 1;
        }

        // Take from both groups so units are always covered.
        let n_units = units.len().min(MAX_CHECKED_PER_INSTANCE / 2);
        let n_long = long.len().min(MAX_CHECKED_PER_INSTANCE - n_units);
        for c in long[..n_long].iter().chain(&units[..n_units]) {
            let mut negated = Cnf {
                num_vars: cnf.num_vars,
                clauses: cnf.clauses.clone(),
            };
            negated.clauses.extend(c.iter().map(|&l| vec![!l]));
            assert!(
                reference::solve(&negated).is_none(),
                "{label} instance {index} (seed {seed:#x}): learnt clause {:?} is not implied by the input",
                c.iter().map(|l| l.to_dimacs()).collect::<Vec<_>>()
            );
            checked += 1;
        }
        units_checked += n_units;
    }
    println!(
        "{label}: {INSTANCES} instances ({instances_with_learnts} with learnt clauses), {learnt_total} learnt clauses, \
         {removed_total} removed, {gcs_total} GCs, {checked} checked ({units_checked} units)"
    );
    assert!(checked > 0);
}

#[test]
fn every_learnt_clause_is_implied_by_the_input() {
    check_learnt_clauses(SolverOptions::default(), "default options");
}

#[test]
fn every_learnt_clause_is_implied_by_the_input_with_aggressive_reduction() {
    check_learnt_clauses(aggressive_options(), "aggressive options");
}

#[test]
fn every_learnt_clause_is_implied_by_the_input_ccmin_0() {
    check_learnt_clauses(
        SolverOptions {
            ccmin_mode: 0,
            ..SolverOptions::default()
        },
        "ccmin_mode 0",
    );
}

#[test]
fn every_learnt_clause_is_implied_by_the_input_ccmin_1() {
    check_learnt_clauses(
        SolverOptions {
            ccmin_mode: 1,
            ..SolverOptions::default()
        },
        "ccmin_mode 1",
    );
}

#[test]
fn every_learnt_clause_is_implied_by_the_input_ccmin_2() {
    check_learnt_clauses(
        SolverOptions {
            ccmin_mode: 2,
            ..SolverOptions::default()
        },
        "ccmin_mode 2",
    );
}

#[test]
fn every_learnt_clause_is_implied_by_the_input_with_random_decisions() {
    let opts = SolverOptions {
        random_var_freq: 0.1,
        ..SolverOptions::default()
    };
    check_learnt_clauses(opts, "random_var_freq 0.1");
    check_learnt_clauses(SolverOptions { ccmin_mode: 1, ..opts }, "random_var_freq 0.1, ccmin_mode 1");
}
