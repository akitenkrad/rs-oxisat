//! A pure-Rust reimplementation of MiniSat 2.2, written for learning and research.
//!
//! Phase 1 provides the core types, a DIMACS parser, a naive DPLL kept as the
//! oracle ([`reference`](mod@reference)), and a model checker ([`check`]).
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
//! Phase 6 adds DRAT proofs of unsatisfiability ([`proof`]): with
//! [`Solver::set_proof`] the solver writes every learnt clause, every clause
//! deletion, every clause shortened at level 0 and the final empty clause, in the
//! textual or binary DRAT format that `drat-trim` checks. The proof sink only
//! observes, so the search (and its statistics) is the same with or without it.
//! Phase 7 tunes the hot paths to the speed of the C++ solver without changing
//! the search.
//! Phase 8 makes the solver a platform for comparing components: the decision
//! heuristic ([`BranchHeuristic`]: [`Vsids`], [`Vmtf`]), the restart policy
//! ([`RestartPolicy`]: [`Luby`], [`Glucose`]) and the learnt-clause reduction
//! policy ([`ReductionPolicy`]: [`ActivityReduction`], [`LbdReduction`]) are type
//! parameters of [`Solver`], statically dispatched. The defaults are MiniSat's
//! components, so `Solver::new()` still searches exactly as C++ MiniSat 2.2.0;
//! other combinations are built with [`Solver::with_components`]:
//!
//! ```
//! use minisat_rs::{Glucose, LbdReduction, SolveResult, Solver, SolverOptions, Vmtf};
//!
//! let mut s = Solver::<Vmtf, Glucose, LbdReduction>::with_components(SolverOptions::default());
//! let (a, b) = (s.new_var(), s.new_var());
//! s.add_clause(&[a.pos_lit(), b.pos_lit()]);
//! s.add_clause(&[a.neg_lit()]);
//! assert_eq!(s.solve(), SolveResult::Sat);
//! ```
//!
//! See `docs/components.md` for the trait design and a comparison of the
//! combinations on the SATLIB sets.

pub mod branch;
pub mod check;
pub mod clause;
pub mod dimacs;
pub mod heap;
pub mod proof;
pub mod reduction;
pub mod reference;
pub mod restart;
pub mod solver;
mod sort;
pub mod types;

pub use branch::{BranchHeuristic, Vmtf, Vsids};
pub use check::check_model;
pub use dimacs::{Cnf, ParseError, ParseErrorKind, ParseWarning};
pub use proof::{DratFormat, DratWriter, ProofSink};
pub use reduction::{ActivityReduction, LbdReduction, ReductionPolicy};
pub use restart::{Glucose, Luby, RestartPolicy};
pub use solver::{SolveResult, Solver, SolverOptions, Stats};
pub use types::{LBool, Lit, Var};
