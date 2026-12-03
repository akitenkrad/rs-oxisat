<p align="center"><img src="docs/assets/hero.svg" width="100%"></p>

**English** | [日本語](README.ja.md)

oxisat is a pure-Rust CDCL SAT solver written for learning and research. Its default
configuration is an unofficial port of [MiniSat 2.2](http://minisat.se/), and from there the
solver can be extended: components can be swapped and opt-in features added. It is not
affiliated with the MiniSat authors.
With its default configuration it searches exactly as C++ MiniSat 2.2.0: on every
instance of the SATLIB sets checked, the conflict, decision and propagation counts are
identical. It writes DRAT proofs of unsatisfiability that drat-trim verifies, or LRAT
proofs (with the hints of every derived clause) that lrat-check verifies, and its
decision heuristic (VSIDS / VMTF), restart policy (Luby / Glucose) and learnt-clause
reduction (activity / LBD) are swappable type parameters. Variable elimination, MiniSat's
`simp` preprocessor, is opt-in (`-pre`); with it the counts equal those of C++ MiniSat's
`simp` binary. No C/C++ code or bindings are involved, and the library has no dependencies.

## Install and quick start

```bash
cargo build --release
target/release/oxisat file.cnf          # or: target/release/oxisat < file.cnf
```

The input is DIMACS CNF. The answer is printed in SAT-competition format (`s SATISFIABLE`
with `v` lines, or `s UNSATISFIABLE`), with exit code 10 (SAT), 20 (UNSAT) or 1 (error).
A few options, from `oxisat --help`:

```text
  --proof <path>, --proof=<path>  write a DRAT proof to <path>
  --proof-format text|binary      DRAT format (default: text)
  --lrat <path>, --lrat=<path>    write an LRAT proof to <path> (not with --proof)
  -branch=vsids|vmtf           decision heuristic (default: vsids)
  -restart=luby|glucose        restart policy (default: luby)
  -reduce=activity|lbd         learnt-clause reduction (default: activity)
```

As a library (the crate and library are both named `oxisat`):

```rust
use oxisat::{SolveResult, Solver};

let mut s = Solver::new(); // MiniSat 2.2's components and defaults
let (a, b) = (s.new_var(), s.new_var());
s.add_clause(&[a.pos_lit(), b.pos_lit()]);
s.add_clause(&[a.neg_lit()]);
assert_eq!(s.solve(), SolveResult::Sat);
```

## Documentation

- [Command line](docs/cli.md): every option, output lines, verbosity, statistics as JSON and exit codes
- [Library](docs/library.md): `Solver`, `SolverOptions`, preprocessing (variable elimination), assumptions, limited solving (conflicts, propagations, time) and heuristic reset, fixed values, selectors, minimal cores and model enumeration, proofs, progress reports, choosing components
- [Architecture](docs/architecture.md): modules, clause arena, watches, component hooks, unsafe code
- [Components](docs/components.md): the three traits, their implementations and a comparison
- [Verification](docs/verification.md): tests, exactness against C++ MiniSat, DRAT and LRAT checking
- [Benchmarks](docs/benchmarks.md): measurements of each step of the reimplementation

## License

MIT; see [LICENSE](LICENSE). oxisat is a port of MiniSat, so the license file carries
MiniSat's original copyright notice (Niklas Een, Niklas Sorensson) next to oxisat's own.
