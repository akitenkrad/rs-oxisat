//! A pure-Rust reimplementation of MiniSat 2.2, written for learning and research.
//!
//! Phase 1 provides the core types, a DIMACS parser, a naive DPLL kept as the
//! oracle ([`reference`]), and a model checker ([`check`]).
//! Phase 2 gives the MiniSat-shaped [`Solver`] its own engine: a clause arena
//! ([`clause`]), two-watched-literal unit propagation, a trail with decision levels,
//! and chronological-backtracking DPLL.
//! Phase 3 makes the search CDCL: first-UIP clause learning and non-chronological
//! backjumping, ported from MiniSat 2.2's `analyze` and `search`.

pub mod check;
pub mod clause;
pub mod dimacs;
pub mod reference;
pub mod solver;
pub mod types;

pub use check::check_model;
pub use dimacs::{Cnf, ParseError, ParseErrorKind, ParseWarning};
pub use solver::{SolveResult, Solver, Stats};
pub use types::{LBool, Lit, Var};
