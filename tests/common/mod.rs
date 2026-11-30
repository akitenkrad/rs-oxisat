//! Shared test helpers: a deterministic PRNG and a random 3-SAT generator.
#![allow(dead_code)]

pub mod lrat;
pub mod rup;

use oxisat::{Cnf, Lit, Solver, SolverOptions, Var, check_model};
use splr::{Certificate, SolverError};

/// SplitMix64 (Steele, Lea, Flood 2014). Deterministic across platforms.
pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        SplitMix64(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (Lemire's multiply-shift; the tiny bias is irrelevant here).
    pub fn below(&mut self, n: u64) -> u64 {
        ((self.next_u64() as u128 * n as u128) >> 64) as u64
    }

    pub fn coin(&mut self) -> bool {
        self.next_u64() >> 63 == 1
    }
}

/// A uniform random 3-SAT formula: each clause has three distinct variables,
/// each negated with probability 1/2.
pub fn random_3sat(num_vars: usize, num_clauses: usize, seed: u64) -> Cnf {
    assert!(num_vars >= 3, "3-SAT needs at least three variables");
    let mut rng = SplitMix64::new(seed);
    let mut clauses = Vec::with_capacity(num_clauses);
    while clauses.len() < num_clauses {
        let mut vars = [0u32; 3];
        let mut k = 0;
        while k < 3 {
            let v = rng.below(num_vars as u64) as u32;
            if !vars[..k].contains(&v) {
                vars[k] = v;
                k += 1;
            }
        }
        clauses.push(vars.iter().map(|&v| Lit::new(Var(v), rng.coin())).collect());
    }
    Cnf { num_vars, clauses }
}

/// Loads a `Cnf` into a fresh `Solver`.
pub fn load(cnf: &Cnf) -> Solver {
    load_with(cnf, SolverOptions::default())
}

/// Loads a `Cnf` into a fresh `Solver` with the given options.
pub fn load_with(cnf: &Cnf, opts: SolverOptions) -> Solver {
    let mut s = Solver::with_options(opts);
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

/// Solver model as plain booleans (`Undef` -> false).
pub fn bool_model(s: &Solver) -> Vec<bool> {
    s.model().iter().map(|&v| v == oxisat::LBool::True).collect()
}

/// Options that make restarts, `reduce_db` and garbage collection happen
/// constantly, to exercise those code paths on small instances.
pub fn aggressive_options() -> SolverOptions {
    SolverOptions {
        garbage_frac: 0.0,
        restart_first: 1,
        learntsize_factor: 0.01,
        ..SolverOptions::default()
    }
}

/// SAT/UNSAT according to splr. Trivially-UNSAT inputs may surface as errors.
pub fn splr_is_sat(cnf: &Cnf) -> bool {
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
