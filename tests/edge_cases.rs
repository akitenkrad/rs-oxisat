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
    // MiniSat 2.2 would return false here via top-level propagation; phase 1
    // only detects the conflict in `solve`.
    s.add_clause(&[x.neg_lit()]);
    assert_eq!(s.solve(), SolveResult::Unsat);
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
    assert_eq!(s.stats().decisions, 0);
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
    assert_eq!(s.num_clauses(), 2);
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
