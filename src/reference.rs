//! A deliberately naive DPLL solver, kept permanently as the reference that
//! later, faster phases are diffed against.
//!
//! - Unit propagation rescans every clause until nothing changes.
//! - Branching picks the lowest-numbered unassigned variable and tries `false` first.
//! - Search stops as soon as every clause is satisfied; variables that are still
//!   unassigned at that point are set to `false`.
//!
//! Input clauses are normalised first (duplicates removed, tautologies dropped),
//! so a raw [`Cnf`] straight from the parser is fine.

use crate::dimacs::Cnf;
use crate::solver::{Stats, normalise_clause};
use crate::types::{LBool, Lit, Var};

/// Solves `cnf`. Returns a model indexed by variable if SAT, `None` if UNSAT.
pub fn solve(cnf: &Cnf) -> Option<Vec<bool>> {
    solve_with_stats(cnf, &mut Stats::default())
}

/// As [`solve`], accumulating search statistics into `stats`.
pub fn solve_with_stats(cnf: &Cnf, stats: &mut Stats) -> Option<Vec<bool>> {
    let mut num_vars = cnf.num_vars;
    let mut clauses = Vec::with_capacity(cnf.clauses.len());
    for c in &cnf.clauses {
        if let Some(c) = normalise_clause(c) {
            if c.is_empty() {
                return None;
            }
            if let Some(max) = c.iter().map(|l| l.var().index() + 1).max() {
                num_vars = num_vars.max(max);
            }
            clauses.push(c);
        }
    }
    Dpll::new(num_vars, clauses, stats).run()
}

enum Propagation {
    Conflict,
    AllSatisfied,
    Undecided,
}

struct Decision {
    /// Trail length before the decision literal was pushed.
    trail_len: usize,
    lit: Lit,
    /// Whether this is already the second (flipped) branch.
    flipped: bool,
}

struct Dpll<'a> {
    clauses: Vec<Vec<Lit>>,
    assigns: Vec<LBool>,
    trail: Vec<Lit>,
    decisions: Vec<Decision>,
    stats: &'a mut Stats,
}

impl<'a> Dpll<'a> {
    fn new(num_vars: usize, clauses: Vec<Vec<Lit>>, stats: &'a mut Stats) -> Self {
        Dpll {
            clauses,
            assigns: vec![LBool::Undef; num_vars],
            trail: Vec::new(),
            decisions: Vec::new(),
            stats,
        }
    }

    fn value(&self, l: Lit) -> LBool {
        let v = self.assigns[l.var().index()];
        if l.sign() { !v } else { v }
    }

    fn assign(&mut self, l: Lit) {
        debug_assert!(self.assigns[l.var().index()].is_undef());
        self.assigns[l.var().index()] = LBool::from_bool(!l.sign());
        self.trail.push(l);
    }

    fn undo_to(&mut self, len: usize) {
        for l in self.trail.drain(len..) {
            self.assigns[l.var().index()] = LBool::Undef;
        }
    }

    /// Rescans all clauses until a fixpoint, a conflict, or all clauses satisfied.
    fn propagate(&mut self) -> Propagation {
        loop {
            let mut changed = false;
            let mut all_satisfied = true;
            for ci in 0..self.clauses.len() {
                let mut satisfied = false;
                let mut unassigned = 0usize;
                let mut last_unassigned = None;
                for &l in &self.clauses[ci] {
                    match self.value(l) {
                        LBool::True => {
                            satisfied = true;
                            break;
                        }
                        LBool::Undef => {
                            unassigned += 1;
                            last_unassigned = Some(l);
                        }
                        LBool::False => {}
                    }
                }
                if satisfied {
                    continue;
                }
                all_satisfied = false;
                match unassigned {
                    0 => {
                        self.stats.conflicts += 1;
                        return Propagation::Conflict;
                    }
                    1 => {
                        self.assign(last_unassigned.expect("one unassigned literal"));
                        self.stats.propagations += 1;
                        changed = true;
                    }
                    _ => {}
                }
            }
            if all_satisfied {
                return Propagation::AllSatisfied;
            }
            if !changed {
                return Propagation::Undecided;
            }
        }
    }

    fn run(mut self) -> Option<Vec<bool>> {
        loop {
            match self.propagate() {
                Propagation::Conflict => {
                    // Backtrack to the most recent decision whose other branch is untried.
                    loop {
                        let d = self.decisions.pop()?;
                        self.undo_to(d.trail_len);
                        if !d.flipped {
                            let lit = !d.lit;
                            self.decisions.push(Decision {
                                trail_len: d.trail_len,
                                lit,
                                flipped: true,
                            });
                            self.assign(lit);
                            break;
                        }
                    }
                }
                Propagation::AllSatisfied => return Some(self.model()),
                Propagation::Undecided => {
                    let v = self
                        .assigns
                        .iter()
                        .position(|a| a.is_undef())
                        .expect("an unsatisfied clause has an unassigned variable");
                    let lit = Var(v as u32).neg_lit(); // try `false` first
                    self.stats.decisions += 1;
                    self.decisions.push(Decision {
                        trail_len: self.trail.len(),
                        lit,
                        flipped: false,
                    });
                    self.assign(lit);
                }
            }
        }
    }

    fn model(&self) -> Vec<bool> {
        self.assigns.iter().map(|a| a.to_bool().unwrap_or(false)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::check_model;
    use crate::dimacs::parse_str;

    #[test]
    fn small_cases() {
        assert_eq!(solve(&Cnf::default()), Some(vec![]));
        assert_eq!(solve(&parse_str("p cnf 1 1\n0\n").unwrap()), None);
        assert_eq!(solve(&parse_str("p cnf 1 2\n1 0\n-1 0\n").unwrap()), None);
        // Duplicate literal `-1 -1` acts as the unit clause ¬x1.
        let cnf = parse_str("p cnf 2 3\n-1 -1 0\n1 2 0\n1 -1 0\n").unwrap();
        let m = solve(&cnf).unwrap();
        assert_eq!(m, vec![false, true]);
        assert_eq!(check_model(&cnf, &m), Ok(()));
    }

    #[test]
    fn pigeonhole_3_into_2_is_unsat() {
        // p_{i,j}: pigeon i in hole j, var = 2*i + j + 1.
        let mut text = String::from("p cnf 6 9\n");
        for i in 0..3 {
            text += &format!("{} {} 0\n", 2 * i + 1, 2 * i + 2);
        }
        for j in 0..2 {
            for a in 0..3 {
                for b in a + 1..3 {
                    text += &format!("-{} -{} 0\n", 2 * a + j + 1, 2 * b + j + 1);
                }
            }
        }
        assert_eq!(solve(&parse_str(&text).unwrap()), None);
    }
}
