# rs-minisat

A learning and research reimplementation of [MiniSat 2.2](http://minisat.se/) in pure Rust.
The goal is a faithful reproduction of MiniSat's algorithms and behaviour, built up in
small, verifiable phases. No C/C++ code or bindings are involved.

The library crate is `minisat_rs`; the binary is `rs-minisat`.

## Build and run

```bash
cargo build --release
./target/release/rs-minisat problem.cnf     # or: ... < problem.cnf
```

The input is DIMACS CNF (SATLIB's `%` trailer is accepted). Output follows the SAT
competition format: statistics as `c` lines, then `s SATISFIABLE` with `v ... 0` model
lines, or `s UNSATISFIABLE`. Exit codes are 10 (SAT), 20 (UNSAT) and 1 (error).
Every model is checked against the input before it is printed.

The decision heuristic, the restart policy and the learnt-clause reduction can be
swapped: `-branch=vsids|vmtf`, `-restart=luby|glucose`, `-reduce=activity|lbd` (the
defaults are MiniSat 2.2's, and search exactly as the C++ solver). In the library they
are the type parameters of `Solver<B, R, D>`; see [docs/components.md](docs/components.md).

## Tests

```bash
cargo test                              # unit, edge-case, CLI and differential tests
cargo test --release -- --include-ignored
cargo clippy --all-targets -- -D warnings
```

`tests/differential.rs` solves 1,000 random 3-SAT instances (20–50 variables,
clauses = round(4.26 × vars), fixed seeds) with this solver, the built-in reference DPLL
(`minisat_rs::reference`) and [splr](https://crates.io/crates/splr), and requires all
three to agree; every SAT model is checked clause by clause.
It also solves 300 instances with 60–100 variables and compares them with splr only.
`tests/learning.rs` checks, with the reference DPLL, that the clauses the solver learns
are implied by the input (300 instances with 20–40 variables, up to 50 learnt clauses each).

## SATLIB check

```bash
scripts/fetch-satlib.sh uf20-91 uf50-218 uuf50-218   # into bench/satlib/<set>/ (gitignored)
scripts/check-satlib.sh bench/satlib/uf20-91 sat
scripts/check-satlib.sh bench/satlib/uuf50-218 unsat
```

`fetch-satlib.sh` takes any set name from the
[SATLIB RND3SAT page](https://www.cs.ubc.ca/~hoos/SATLIB/benchm.html), e.g. `uf100-430` or
`uf250-1065`. SATLIB has no `uuf20-91`; the smallest unsatisfiable set is `uuf50-218`.

## Roadmap

1. Reference solver: core types, DIMACS parser, naive DPLL, model checker, CLI and the differential/SATLIB harness.
2. Two-watched-literal propagation with a trail and decision levels.
3. Conflict analysis: first-UIP clause learning and non-chronological backjumping.
4. VSIDS branching with a binary heap, phase saving, and Luby restarts.
5. Learnt-clause database reduction, conflict-clause minimisation, and top-level simplification.
6. MiniSat 2.2 fidelity: matching defaults and statistics, assumptions, and benchmarking against the C++ original.
7. Replaceable components: decision heuristic (VSIDS, VMTF), restarts (Luby, Glucose) and learnt-clause reduction (activity, LBD) as type parameters ([docs/components.md](docs/components.md)).
