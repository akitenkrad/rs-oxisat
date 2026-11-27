//! A pure-Rust reimplementation of MiniSat 2.2, written for learning and research.
//!
//! Phase 1 provides the core types, a DIMACS parser, a MiniSat-shaped [`Solver`] API
//! backed by a naive DPLL ([`reference`]), and a model checker ([`check`]).

pub mod check;
pub mod dimacs;
pub mod reference;
pub mod solver;
pub mod types;

pub use check::check_model;
pub use dimacs::{Cnf, ParseError, ParseErrorKind, ParseWarning};
pub use solver::{SolveResult, Solver, Stats};
pub use types::{LBool, Lit, Var};
