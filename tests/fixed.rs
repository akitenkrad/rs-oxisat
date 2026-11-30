//! Values fixed at decision level 0 (`Solver::fixed_value`, `Solver::fixed_literals`).
//!
//! - After every `add_clause`, the fixed literals are exactly the closure of the
//!   clauses added so far under unit propagation (a naive propagator here), and
//!   the solver is UNSAT exactly when that propagation meets a conflict.
//! - `solve`, `solve_with` and `solve_limited` only add to them, every fixed
//!   literal is implied by the clause set (checked with the reference solver),
//!   assumptions are never fixed, and `simplify` fixes nothing new.

mod common;

use std::collections::BTreeSet;

use common::{SplitMix64, random_3sat};
use oxisat::{Cnf, Lit, SolveResult, Solver, Var, reference};

/// Unit propagation to a fixpoint over `clauses`, naively: repeats a pass over
/// every clause until nothing changes. `None` on a conflict.
fn unit_closure(num_vars: usize, clauses: &[Vec<Lit>]) -> Option<BTreeSet<Lit>> {
    let mut val: Vec<Option<bool>> = vec![None; num_vars];
    let lit_val = |val: &[Option<bool>], l: Lit| val[l.var().index()].map(|b| b != l.sign());
    loop {
        let mut changed = false;
        for c in clauses {
            if c.iter().any(|&l| lit_val(&val, l) == Some(true)) {
                continue;
            }
            let mut open: Vec<Lit> = c.iter().copied().filter(|&l| lit_val(&val, l).is_none()).collect();
            open.sort_unstable();
            open.dedup();
            match open.as_slice() {
                [] => return None,
                [l] => {
                    val[l.var().index()] = Some(!l.sign());
                    changed = true;
                }
                _ => {}
            }
        }
        if !changed {
            break;
        }
    }
    Some(
        val.iter()
            .enumerate()
            .filter_map(|(i, v)| v.map(|b| Lit::new(Var(i as u32), !b)))
            .collect(),
    )
}

/// A random formula with units, binary and ternary clauses, so that unit
/// propagation has work to do.
fn random_mixed(num_vars: usize, num_clauses: usize, rng: &mut SplitMix64) -> Vec<Vec<Lit>> {
    (0..num_clauses)
        .map(|_| {
            let len = match rng.below(10) {
                0 => 1,
                1..=5 => 2,
                _ => 3,
            };
            (0..len).map(|_| Lit::new(Var(rng.below(num_vars as u64) as u32), rng.coin())).collect()
        })
        .collect()
}

fn fixed_set(s: &Solver) -> BTreeSet<Lit> {
    s.fixed_literals().iter().copied().collect()
}

/// `cnf` implies `l` (`cnf` together with the unit clause `¬l` is UNSAT).
fn implies(cnf: &Cnf, l: Lit) -> bool {
    let mut c = cnf.clone();
    c.clauses.push(vec![!l]);
    reference::solve(&c).is_none()
}

#[test]
fn add_clause_propagates_to_the_unit_closure() {
    let mut rng = SplitMix64::new(0xF1ED_0001);
    let mut checked = 0;
    let mut conflicts = 0;
    for round in 0..400 {
        let n = 8 + rng.below(25) as usize;
        let clauses = random_mixed(n, 2 * n, &mut rng);
        let mut s = Solver::new();
        for _ in 0..n {
            s.new_var();
        }
        for (k, c) in clauses.iter().enumerate() {
            let ok = s.add_clause(c);
            let expected = unit_closure(n, &clauses[..=k]);
            match expected {
                None => {
                    assert!(!ok && !s.okay(), "round {round}, clause {k}: propagation conflict not detected");
                    conflicts += 1;
                    break;
                }
                Some(set) => {
                    assert!(ok && s.okay(), "round {round}, clause {k}: UNSAT without a propagation conflict");
                    assert_eq!(fixed_set(&s), set, "round {round}, clause {k}");
                    assert_eq!(s.fixed_literals().len(), set.len(), "round {round}: repeated literal");
                    for v in 0..n {
                        let p = Var(v as u32).pos_lit();
                        let want = if set.contains(&p) {
                            Some(true)
                        } else if set.contains(&!p) {
                            Some(false)
                        } else {
                            None
                        };
                        assert_eq!(s.fixed_value(p), want);
                        assert_eq!(s.fixed_value(!p), want.map(|b| !b));
                    }
                    checked += 1;
                }
            }
        }
    }
    eprintln!("{checked} states checked, {conflicts} propagation conflicts");
    assert!(checked > 1000 && conflicts > 50);
}

#[test]
fn solving_only_adds_implied_literals() {
    let mut rng = SplitMix64::new(0xF1ED_0002);
    let mut grew = 0;
    for round in 0..120 {
        let n = 20 + rng.below(20) as usize;
        let cnf = random_3sat(n, (n as f64 * 4.3) as usize, rng.next_u64());
        let mut s = common::load(&cnf);
        assert!(s.okay());
        let before = fixed_set(&s);
        assert!(s.simplify());
        assert_eq!(fixed_set(&s), before, "round {round}: simplify fixed something");

        // Assumptions are not fixed, whatever the answer.
        let a = Var(rng.below(n as u64) as u32).pos_lit();
        let r = s.solve_with(&[a]);
        if s.okay() {
            match s.fixed_value(a) {
                None => {}
                Some(b) => assert!(implies(&cnf, if b { a } else { !a }), "round {round}: the assumption was fixed ({r:?})"),
            }
        }
        // Stopped calls and complete calls only add implied literals.
        s.set_conflict_budget(Some(5));
        let _ = s.solve_limited(&[]);
        let r = s.solve();
        if r == SolveResult::Unsat {
            assert!(reference::solve(&cnf).is_none(), "round {round}");
            continue;
        }
        let after = fixed_set(&s);
        assert!(after.is_superset(&before), "round {round}: a fixed literal disappeared");
        if after.len() > before.len() {
            grew += 1;
        }
        for &l in &after {
            assert!(implies(&cnf, l), "round {round}: {l} is fixed but not implied");
        }
        // The fixed literals agree with the model.
        let model = s.model();
        for &l in &after {
            assert!(model[l.var().index()].is_true_for(l), "round {round}: model contradicts {l}");
        }
    }
    eprintln!("{grew} SAT rounds where solving fixed new literals");
    assert!(grew > 0);
}

#[test]
fn learnt_units_appear_in_order_after_the_input_units() {
    // a ∨ b, a ∨ ¬b: the solver learns the unit a.
    let mut s = Solver::new();
    let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
    s.add_clause(&[c.neg_lit()]);
    s.add_clause(&[a.pos_lit(), b.pos_lit()]);
    s.add_clause(&[a.pos_lit(), b.neg_lit()]);
    assert_eq!(s.fixed_literals(), &[c.neg_lit()]);
    assert_eq!(s.solve(), SolveResult::Sat);
    assert_eq!(s.fixed_literals(), &[c.neg_lit(), a.pos_lit()]);
    assert_eq!(s.fixed_value(a.neg_lit()), Some(false));
    assert_eq!(s.fixed_value(b.pos_lit()), None);
}
