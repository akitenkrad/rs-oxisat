//! Edge cases for the `Solver` API and the reference DPLL.

mod common;

use common::{bool_model, load};
use minisat_rs::dimacs::parse_str;
use minisat_rs::{Cnf, LBool, Lit, SolveResult, Solver, check_model, reference};

fn l(d: i32) -> Lit {
    Lit::from_dimacs(d).unwrap()
}

#[test]
fn empty_cnf_is_sat() {
    let mut s = Solver::new();
    assert_eq!(s.solve(), SolveResult::Sat);
    assert!(s.model().is_empty());
    assert_eq!(reference::solve(&Cnf::default()), Some(vec![]));

    // Variables but no clauses: still SAT, every variable gets a value.
    let mut s = Solver::new();
    s.new_var();
    s.new_var();
    assert_eq!(s.solve(), SolveResult::Sat);
    assert_eq!(s.model(), &[LBool::False, LBool::False]);
}

#[test]
fn empty_clause_is_unsat() {
    let mut s = Solver::new();
    let x = s.new_var();
    assert!(s.add_clause(&[x.pos_lit()]));
    assert!(!s.add_clause(&[]));
    assert!(!s.okay());
    // Further clauses are refused once UNSAT.
    assert!(!s.add_clause(&[x.pos_lit()]));
    assert_eq!(s.solve(), SolveResult::Unsat);
    assert!(s.model().is_empty());

    let cnf = parse_str("p cnf 1 1\n0\n").unwrap();
    assert_eq!(reference::solve(&cnf), None);
}

#[test]
fn x_and_not_x_is_unsat() {
    let mut s = Solver::new();
    let x = s.new_var();
    assert!(s.add_clause(&[x.pos_lit()]));
    // As MiniSat 2.2: `¬x` is false at level 0, so the clause becomes empty and
    // `add_clause` reports UNSAT at once.
    assert!(!s.add_clause(&[x.neg_lit()]));
    assert!(!s.okay());
    assert_eq!(s.solve(), SolveResult::Unsat);
    assert_eq!(s.stats().conflicts, 0);
}

#[test]
fn unit_conflict_through_propagation_in_add_clause() {
    // (¬x1 ∨ x2), (¬x1 ∨ ¬x2): adding the unit x1 implies x2 through the first
    // clause, which falsifies the second. `add_clause` must see this at once.
    let mut s = Solver::new();
    for _ in 0..2 {
        s.new_var();
    }
    assert!(s.add_clause(&[l(-1), l(2)]));
    assert!(s.add_clause(&[l(-1), l(-2)]));
    assert!(!s.add_clause(&[l(1)]));
    assert!(!s.okay());
    assert_eq!(s.solve(), SolveResult::Unsat);
    assert_eq!(s.stats().conflicts, 0, "level-0 conflicts in add_clause are not counted");
}

#[test]
fn solver_is_reusable_after_solve() {
    let mut s = Solver::new();
    for _ in 0..3 {
        s.new_var();
    }
    assert!(s.add_clause(&[l(1), l(2), l(3)]));
    assert!(s.add_clause(&[l(-1), l(2)]));
    assert_eq!(s.solve(), SolveResult::Sat);
    // VSIDS with all activities 0 (phase 4): the order heap yields x1, then x3
    // (`remove_min` moves the last element to the root and equal keys do not
    // percolate), each assigned false; x1 = F, x3 = F forces x2.
    assert_eq!(s.model(), &[LBool::False, LBool::True, LBool::False]);

    // Back at level 0: more clauses can be added, including units, and a new
    // variable can be created.
    assert!(s.add_clause(&[l(-3)]));
    let x4 = s.new_var();
    assert!(s.add_clause(&[x4.neg_lit(), l(1)]));
    assert_eq!(s.solve(), SolveResult::Sat);
    let m: Vec<bool> = s.model().iter().map(|&v| v == LBool::True).collect();
    let cnf = parse_str("p cnf 4 4\n1 2 3 0\n-1 2 0\n-3 0\n-4 1 0\n").unwrap();
    assert_eq!(check_model(&cnf, &m), Ok(()));
    // The branching order depends on the VSIDS heap, so only the forced values are fixed.
    assert_eq!(s.model()[2], LBool::False, "x3 is a unit");

    // Solve twice with nothing new: still a model.
    assert_eq!(s.solve(), SolveResult::Sat);
    let m: Vec<bool> = s.model().iter().map(|&v| v == LBool::True).collect();
    assert_eq!(check_model(&cnf, &m), Ok(()));

    // Now make it UNSAT (no unit clauses): x2 must be true, and (¬x2 ∨ x4),
    // (¬x4 ∨ ¬x2) contradict it. Whether `add_clause` already sees this depends on
    // whether the previous searches learnt the unit x2, which depends on the VSIDS
    // branching order; either way `solve` must report UNSAT.
    let ok = s.add_clause(&[l(-2), l(4)]) && s.add_clause(&[l(-4), l(-2)]);
    assert_eq!(ok, s.okay());
    assert_eq!(s.solve(), SolveResult::Unsat);
    assert!(s.model().is_empty());
    assert!(!s.add_clause(&[l(1), l(2)]), "UNSAT is sticky");
}

#[test]
fn unit_clause_chain() {
    // x1, x1 -> x2, x2 -> x3, ..., x9 -> x10: forces all true by propagation alone.
    let n = 10;
    let mut text = format!("p cnf {n} {n}\n1 0\n");
    for i in 1..n {
        text += &format!("-{} {} 0\n", i, i + 1);
    }
    let cnf = parse_str(&text).unwrap();
    let mut s = load(&cnf);
    assert_eq!(s.solve(), SolveResult::Sat);
    assert_eq!(bool_model(&s), vec![true; n]);
    // No branching literal, but MiniSat (and so `Solver`, since phase 5) counts
    // the final `pickBranchLit` call that finds the model as a decision.
    assert_eq!(s.stats().decisions, 1);
    assert_eq!(s.stats().propagations, n as u64);
    assert_eq!(check_model(&cnf, &bool_model(&s)), Ok(()));

    // Closing the chain with ¬x10 makes it UNSAT.
    let cnf = parse_str(&format!("{text}-{n} 0\n")).unwrap();
    let mut s = load(&cnf);
    assert_eq!(s.solve(), SolveResult::Unsat);
    assert_eq!(s.stats().decisions, 0);
}

#[test]
fn duplicates_and_tautologies_are_normalised() {
    let mut s = Solver::new();
    for _ in 0..3 {
        s.new_var();
    }
    assert!(s.add_clause(&[l(1), l(1), l(1)]));
    assert!(s.add_clause(&[l(2), l(-2), l(3)])); // tautology, dropped
    assert!(s.add_clause(&[l(-1), l(-3), l(-3)]));
    // As MiniSat's nClauses(): `x1` is a level-0 unit, and `¬x1 ∨ ¬x3` loses the
    // literal ¬x1 (false at level 0) and becomes the unit ¬x3. Nothing is stored.
    assert_eq!(s.num_clauses(), 0);
    assert_eq!(s.solve(), SolveResult::Sat);
    assert_eq!(s.model(), &[LBool::True, LBool::False, LBool::False]);
}

#[test]
fn branches_false_first_on_lowest_variable() {
    // (x1 ∨ x2) ∨ x3: false-first on x1 then x2 leaves x3 forced true.
    let cnf = parse_str("p cnf 3 1\n1 2 3 0\n").unwrap();
    assert_eq!(reference::solve(&cnf), Some(vec![false, false, true]));
}

#[test]
#[should_panic(expected = "undeclared variable")]
fn literal_of_undeclared_variable_panics() {
    let mut s = Solver::new();
    s.add_clause(&[l(1)]);
}
