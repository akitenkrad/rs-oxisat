//! Soundness of clause learning: every learnt clause must be implied by the input.
//!
//! For 300 random 3-SAT instances (20–40 variables, clauses = round(4.26 × vars),
//! fixed seeds), solve with `Solver`, then for each learnt clause `C` (the first
//! [`MAX_CHECKED_PER_INSTANCE`] of them, units included) check with the reference
//! DPLL that `CNF ∧ ¬C` is UNSAT. `¬C` is added as one unit clause per literal.

mod common;

use common::{SplitMix64, load, random_3sat};
use minisat_rs::{Cnf, Lit, reference};

const BASE_SEED: u64 = 0x1EA2_2026_1127_0000;
const INSTANCES: u64 = 300;
/// Cap on the learnt clauses checked per instance, to bound the runtime.
const MAX_CHECKED_PER_INSTANCE: usize = 50;

#[test]
fn every_learnt_clause_is_implied_by_the_input() {
    let mut checked = 0usize;
    let mut learnt_total = 0u64;
    let mut units_checked = 0usize;
    let mut instances_with_learnts = 0usize;
    for index in 0..INSTANCES {
        let seed = BASE_SEED + index;
        let num_vars = 20 + SplitMix64::new(seed ^ 0x5A5A_5A5A).below(21) as usize; // 20..=40
        let num_clauses = (4.26 * num_vars as f64).round() as usize;
        let cnf = random_3sat(num_vars, num_clauses, seed);

        let mut solver = load(&cnf);
        solver.solve();
        let learnts: Vec<Vec<Lit>> = solver.learnt_clauses().map(<[Lit]>::to_vec).collect();
        assert_eq!(
            learnts.len() as u64,
            solver.stats().learnts,
            "instance {index}: learnt_clauses() vs stats"
        );
        learnt_total += learnts.len() as u64;
        if !learnts.is_empty() {
            instances_with_learnts += 1;
        }

        // Stored clauses come first, then units; take from both ends so units are always covered.
        let units: Vec<&Vec<Lit>> = learnts.iter().filter(|c| c.len() == 1).collect();
        let long: Vec<&Vec<Lit>> = learnts.iter().filter(|c| c.len() > 1).collect();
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
                "instance {index} (seed {seed:#x}): learnt clause {:?} is not implied by the input",
                c.iter().map(|l| l.to_dimacs()).collect::<Vec<_>>()
            );
            checked += 1;
        }
        units_checked += n_units;
    }
    println!(
        "{INSTANCES} instances ({instances_with_learnts} with learnt clauses), {learnt_total} learnt clauses, \
         {checked} checked ({units_checked} units)"
    );
    assert!(checked > 0);
}
