//! The solver API, shaped like MiniSat 2.2's `Solver` so that later phases can
//! replace the internals without changing callers.
//!
//! In phase 1, [`Solver::solve`] delegates to the naive DPLL in [`crate::reference`].

use crate::dimacs::Cnf;
use crate::reference;
use crate::types::{LBool, Lit, Var};

/// The outcome of [`Solver::solve`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolveResult {
    Sat,
    Unsat,
}

/// Search statistics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Number of branching decisions.
    pub decisions: u64,
    /// Number of literals assigned by unit propagation.
    pub propagations: u64,
    /// Number of conflicts (falsified clauses) encountered.
    pub conflicts: u64,
}

/// A SAT solver with MiniSat's incremental-construction interface.
#[derive(Clone, Debug)]
pub struct Solver {
    num_vars: usize,
    clauses: Vec<Vec<Lit>>,
    /// `false` once the clause set is known to be UNSAT (an empty clause was added).
    ok: bool,
    model: Vec<LBool>,
    stats: Stats,
}

impl Default for Solver {
    fn default() -> Self {
        Self::new()
    }
}

impl Solver {
    pub fn new() -> Solver {
        Solver {
            num_vars: 0,
            clauses: Vec::new(),
            ok: true,
            model: Vec::new(),
            stats: Stats::default(),
        }
    }

    /// Creates a fresh variable.
    pub fn new_var(&mut self) -> Var {
        let v = Var(u32::try_from(self.num_vars).expect("too many variables"));
        self.num_vars += 1;
        v
    }

    pub fn num_vars(&self) -> usize {
        self.num_vars
    }

    /// Number of clauses stored after normalisation (tautologies are not stored).
    pub fn num_clauses(&self) -> usize {
        self.clauses.len()
    }

    /// `false` once the solver is known to be in an UNSAT state.
    pub fn okay(&self) -> bool {
        self.ok
    }

    /// Adds a clause. Duplicate literals are removed and tautologies are dropped.
    /// Returns `false` if the clause set is now trivially UNSAT (an empty clause).
    ///
    /// # Panics
    /// If a literal refers to a variable not created with [`Solver::new_var`].
    pub fn add_clause(&mut self, lits: &[Lit]) -> bool {
        if !self.ok {
            return false;
        }
        for l in lits {
            assert!(l.var().index() < self.num_vars, "literal {l} uses an undeclared variable");
        }
        let Some(clause) = normalise_clause(lits) else {
            return true; // tautology: always satisfied
        };
        if clause.is_empty() {
            self.ok = false;
            return false;
        }
        self.clauses.push(clause);
        true
    }

    /// Solves the clause set added so far.
    pub fn solve(&mut self) -> SolveResult {
        self.model.clear();
        if !self.ok {
            return SolveResult::Unsat;
        }
        let cnf = Cnf {
            num_vars: self.num_vars,
            clauses: self.clauses.clone(),
        };
        match reference::solve_with_stats(&cnf, &mut self.stats) {
            Some(assignment) => {
                self.model = assignment.into_iter().map(LBool::from_bool).collect();
                SolveResult::Sat
            }
            None => SolveResult::Unsat,
        }
    }

    /// The satisfying assignment from the last successful [`Solver::solve`],
    /// indexed by variable. Empty if the last call was UNSAT.
    pub fn model(&self) -> &[LBool] {
        &self.model
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }
}

/// Sorts and deduplicates a clause. Returns `None` for a tautology
/// (a clause containing both `x` and `¬x`).
pub fn normalise_clause(lits: &[Lit]) -> Option<Vec<Lit>> {
    let mut c = lits.to_vec();
    c.sort_unstable();
    c.dedup();
    // After sorting, `x` (2v) and `¬x` (2v+1) are adjacent.
    if c.windows(2).any(|w| w[1] == !w[0]) {
        return None;
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(d: i32) -> Lit {
        Lit::from_dimacs(d).unwrap()
    }

    #[test]
    fn normalise() {
        assert_eq!(normalise_clause(&[l(2), l(1), l(2)]), Some(vec![l(1), l(2)]));
        assert_eq!(normalise_clause(&[l(1), l(3), l(-1)]), None);
        assert_eq!(normalise_clause(&[]), Some(vec![]));
    }

    #[test]
    fn tautology_is_dropped() {
        let mut s = Solver::new();
        let x = s.new_var();
        assert!(s.add_clause(&[x.pos_lit(), x.neg_lit()]));
        assert_eq!(s.num_clauses(), 0);
        assert_eq!(s.solve(), SolveResult::Sat);
    }
}
