//! oxisat: an unofficial pure-Rust reimplementation of MiniSat 2.2, written for
//! learning and research. It is not affiliated with the MiniSat authors.
//!
//! The crate provides the core types ([`Var`], [`Lit`], [`LBool`]), a DIMACS
//! parser ([`dimacs`]), a naive DPLL kept as the oracle
//! ([`reference`](mod@reference)) and a model checker ([`check`]). The
//! MiniSat-shaped [`Solver`] is a CDCL solver ported from MiniSat 2.2's
//! `core/Solver.cc`: a clause arena ([`clause`]), two-watched-literal unit
//! propagation, first-UIP clause learning with non-chronological backjumping,
//! learnt-clause minimisation (`ccmin_mode`), VSIDS branching over a binary heap
//! ([`heap`]), phase saving and random decisions, Luby restarts, learnt-clause
//! database reduction, top-level simplification and arena garbage collection
//! ([`SolverOptions`]). On the SATLIB sets checked, the conflict, decision and
//! propagation counts equal those of the C++ MiniSat 2.2.0 core solver on every
//! instance (see `docs/benchmarks.md`).
//!
//! Incremental use follows MiniSat: [`Solver::solve_with`] solves under
//! assumptions, and [`Solver::solve_limited`] under a conflict or propagation
//! budget or an interrupt flag ([`InterruptHandle`]). Two extensions not in
//! MiniSat, [`Solver::reset_heuristic`] and [`Solver::reset_phases`], return the
//! branching state to that of a new solver between independent queries.
//!
//! DRAT proofs of unsatisfiability ([`proof`]): with [`Solver::set_proof`] the
//! solver writes every learnt clause, every clause deletion, every clause
//! shortened at level 0 and the final empty clause, in the textual or binary
//! DRAT format that `drat-trim` checks. The proof sink only observes, so the
//! search (and its statistics) is the same with or without it.
//!
//! The solver is also a platform for comparing components: the decision
//! heuristic ([`BranchHeuristic`]: [`Vsids`], [`Vmtf`]), the restart policy
//! ([`RestartPolicy`]: [`Luby`], [`Glucose`]) and the learnt-clause reduction
//! policy ([`ReductionPolicy`]: [`ActivityReduction`], [`LbdReduction`]) are type
//! parameters of [`Solver`], statically dispatched. The defaults are MiniSat's
//! components, so `Solver::new()` searches exactly as C++ MiniSat 2.2.0;
//! other combinations are built with [`Solver::with_components`]:
//!
//! ```
//! use oxisat::{Glucose, LbdReduction, SolveResult, Solver, SolverOptions, Vmtf};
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
pub use solver::{InterruptHandle, SolveResult, Solver, SolverOptions, Stats};
pub use types::{LBool, Lit, Var};
