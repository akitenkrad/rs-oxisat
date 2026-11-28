//! A pure-Rust reimplementation of MiniSat 2.2, written for learning and research.
//!
//! Phase 1 provides the core types, a DIMACS parser, a naive DPLL kept as the
//! oracle ([`reference`]), and a model checker ([`check`]).
//! Phase 2 gives the MiniSat-shaped [`Solver`] its own engine: a clause arena
//! ([`clause`]), two-watched-literal unit propagation, a trail with decision levels,
//! and chronological-backtracking DPLL.
//! Phase 3 makes the search CDCL: first-UIP clause learning and non-chronological
//! backjumping, ported from MiniSat 2.2's `analyze` and `search`.
//! Phase 4 adds VSIDS branching over a binary heap ([`heap`]), Luby restarts,
//! learnt-clause database reduction, top-level simplification and arena garbage
//! collection, ported from MiniSat 2.2's `core/Solver.cc` ([`SolverOptions`]).
//! Phase 5 completes the MiniSat 2.2 core: learnt-clause minimisation
//! (`ccmin_mode`), phase saving and random decisions, with decision counting and
//! a command-line path that follow `core/Main.cc`. On the SATLIB sets checked, the
//! conflict, decision and propagation counts equal those of the C++ MiniSat 2.2.0
//! core solver on every instance (see `docs/benchmarks.md`).

pub mod check;
pub mod clause;
pub mod dimacs;
pub mod heap;
pub mod reference;
pub mod solver;
mod sort;
pub mod types;

pub use check::check_model;
pub use dimacs::{Cnf, ParseError, ParseErrorKind, ParseWarning};
pub use solver::{SolveResult, Solver, SolverOptions, Stats};
pub use types::{LBool, Lit, Var};
