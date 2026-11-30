**English** | [日本語](verification.ja.md)

# Verification

oxisat is checked in three independent ways: the Rust test suite (answers, models,
learnt clauses and proofs against built-in oracles), instance-by-instance comparison
with the C++ MiniSat 2.2.0 core solver (the search statistics must be identical), and
proof checking: DRAT with drat-trim, LRAT with lrat-check. The preprocessor (`-pre`) is compared in the same
way with the C++ MiniSat 2.2.0 `simp` solver.

In short: **the default search equals MiniSat's core solver; with `-pre` it equals
MiniSat's `simp` solver; the revival of eliminated variables is an extension that
MiniSat does not have** (it is checked against the reference DPLL and against oxisat
without the preprocessor, since there is nothing in MiniSat to compare it with).

## Test suite

```bash
cargo test                                   # unit, edge-case, CLI, differential, learning, stress, DRAT, LRAT
cargo test --release -- --include-ignored    # also the slow SATLIB proof tests
cargo clippy --all-targets -- -D warnings
```

| file | what it checks |
|---|---|
| `tests/differential.rs` | 1,000 random 3-SAT instances (20–50 variables, clauses = round(4.26 × vars), fixed seeds) solved by oxisat, the built-in reference DPLL (`oxisat::reference`) and [splr](https://crates.io/crates/splr); all three must agree and every model is checked clause by clause. Also 300 instances with 60–100 variables, compared with splr only |
| `tests/learning.rs` | every learnt clause `C` is implied by the input (`CNF ∧ ¬C` is UNSAT by the reference DPLL), on 300 instances with 20–40 variables, also with each minimisation mode |
| `tests/stress.rs` | options that make restarts, reductions, simplification and garbage collection fire constantly; answers against the reference and splr; the test asserts that those paths actually ran. In debug builds every garbage collection also checks the clause-database invariants |
| `tests/drat.rs` | every UNSAT proof, text and binary, is checked by a small forward RUP checker in `tests/common`; answers and statistics are identical with and without a proof; with drat-trim present, some proofs (and the CLI's) are also checked by it |
| `tests/lrat.rs` | LRAT proofs. Every UNSAT proof, text and binary (which must hold the same steps), is checked by the small LRAT checker in `tests/common/lrat.rs`, which replays the hints with `lrat-check`'s rules but rejects every step whose hints end without a conflict (except a hint-free RAT step whose pivot's negation never occurred); answers and statistics are identical with and without LRAT. Random 3-SAT at the threshold under `ccmin_mode` 0, 1 and 2, random decisions, aggressive restarts / reductions / GC, the seven other component combinations, and the preprocessor (default, `asymm` with `grow`, `rcheck`, mixed-width CNFs where it does more); hand-made instances (UNSAT found while adding clauses, an empty input clause, clauses shortened to empty or to a unit, repeated literals, clauses after the contradiction); the input IDs, the reservation, and the panics (DRAT and LRAT together, `set_lrat` after a clause, revival). Tampered proofs (each hint removed in turn, the conflict clause moved first) are rejected, also by `lrat-check` when a hint has two unassigned literals. Selectors, model enumeration and `minimize_core` before the refutation; no empty clause for an UNSAT answer caused by the assumptions. With `lrat-check` present (`LRAT_CHECK`, or `bench/drat-trim/lrat-check`), library and CLI proofs are also checked by it |
| `tests/components.rs` | the seven non-default component combinations run through the differential, learnt-soundness, stress and DRAT checks |
| `tests/budget.rs` | `solve_limited`: after a stop by a conflict budget, a propagation budget, a time budget or an interrupt from another thread, the solver is still `okay` with an empty model and conflict, and calling again reaches the right answer (also under assumptions); a stop writes no empty clause, and the refutation finished by later calls passes the RUP checker and drat-trim (`DRAT_TRIM`, or the copy under `bench/`); without limits the answers and statistics equal `solve_with` |
| `tests/reset.rs` | `reset_heuristic` + `reset_phases` after a query that learnt nothing: the next search equals that of a new solver in answer, decisions, conflicts and propagations, with `Vsids` and `Vmtf`, with and without `rnd_init_act` and random decisions; without the reset it differs on some of the cases. Learnt clauses are kept, and a heuristic that does not override `BranchHeuristic::reset` keeps its state |
| `tests/fixed.rs` | `fixed_value` / `fixed_literals`: after every `add_clause` the fixed literals are exactly the unit-propagation closure of the clauses so far (a naive propagator), and the solver is UNSAT exactly when that propagation conflicts; solving only adds literals, each implied by the clause set (reference DPLL); assumptions are never fixed |
| `tests/core.rs` | `minimize_core`: the core is a subset of the assumptions, UNSAT, and minimal (each literal removed, the rest is SAT, by the reference DPLL), on 300 random cases; `None` exactly for SAT, an empty core for an UNSAT clause set; under a budget a stopped check keeps its literal and reports `minimal: false` |
| `tests/enumerate.rs` | `enumerate_models` / `models`: the models equal a brute-force enumeration, with and without a projection and under assumptions, each found once; after an enumeration (also a stopped one) the solutions are back; with a proof, an UNSAT answer found after enumerating is VERIFIED by drat-trim in its backward and forward (`-f`, every lemma checked) modes; selectors switch clauses on and off |
| `tests/progress.rs` | `set_progress`: answers and statistics equal those without a sink, for three component combinations; rows come after conflicts 100, 250, 475, ... of every call, between `solve_start` and `solve_end`, also for a stopped call |
| `tests/simp.rs` | the preprocessor: on 400 random small CNFs per option set (default, `eliminate(true)`, `asymm`, `rcheck`, `grow` without limits, no elimination, constant garbage collection), the answer equals the reference DPLL's and every model satisfies the original clauses, eliminated variables included; `solve` eliminating by itself; frozen variables as assumptions over many calls equal a solver without the preprocessor and need no revival; assumptions and new clauses on eliminated variables revive them (also recursively, checked on a hand-made chain) with the same answers as without the preprocessor; a revival under a proof sink panics; `models` and `minimize_core` give the same model sets (and brute-force ones) and minimal cores, and restore the frozen state; budgets and the interrupt flag stop and resume; every UNSAT proof passes the RUP checker, and drat-trim verifies 40 library proofs (backward and `-f`) and those of `oxisat -pre --proof`; the `-pre` output lines, JSON members and option ranges |
| `tests/edge_cases.rs`, `tests/cli.rs` | corner cases of the solver and the parser; output format and exit codes of the binary, `-time-limit`, the `-verb` levels (level 1 is the default output) and the `-stats-json` file (parsed and compared with the `c` lines) |

splr is a dev-dependency only. The tests that use SATLIB files, drat-trim or lrat-check
look for them under `bench/` and are skipped (with a message) when they are absent.

## External tools in `bench/`

The scripts expect the following under `bench/` (which is gitignored, so nothing there is
committed):

| path | what | how to obtain |
|---|---|---|
| `bench/satlib/<set>/` | SATLIB benchmark instances | `scripts/fetch-satlib.sh` (below) |
| `bench/minisat-2.2.0/core/minisat_release` | the C++ MiniSat 2.2.0 core solver | download the MiniSat 2.2.0 source release into `bench/minisat-2.2.0`, then build the release binary of `core` (`make r` in `core/` with `MROOT` set to the source directory). Recent compilers may need two small portability fixes to the 2.2.0 source (a default argument on a `friend` declaration of `mkLit` in `core/SolverTypes.h`, and a missing `memUsedPeak` on macOS in `utils/System.cc`); they do not affect the search. `MINISAT_CPP=<path>` points `compare-minisat.sh` at a binary elsewhere |
| `bench/minisat-2.2.0/simp/minisat_release` | the C++ MiniSat 2.2.0 `simp` solver (variable elimination) | in the same source tree, `make r` in `simp/` with `MROOT` set. `MINISAT_SIMP_CPP=<path>` points `compare-minisat-simp.sh` elsewhere |
| `bench/minisat-simp-stats/minisat_simp_stats` | the same `simp` solver, printing the number of eliminated variables | a copy of `simp/Main.cc` with `printf("eliminated vars       : %d\n", S.eliminated_vars);` after each `printStats(S);`, compiled and linked with the objects of the `simp` build (`g++ -O3 -D NDEBUG -D __STDC_LIMIT_MACROS -D __STDC_FORMAT_MACROS -I<minisat> -c Main.cc`, then linked with `simp/SimpSolver.or`, `core/Solver.or`, `utils/Options.or`, `utils/System.or` and `-lz`). The search is untouched; only the line is added. `compare-minisat-simp.sh` prefers it when present |
| `bench/drat-trim/drat-trim` | the drat-trim proof checker | clone drat-trim into `bench/drat-trim` and build it with `make` |
| `bench/drat-trim/lrat-check` | the LRAT checker of the drat-trim repository | built by the same `make` (`lrat-check.c`); `LRAT_CHECK=<path>` points `check-lrat.sh` and `tests/lrat.rs` elsewhere |
| `bench/lrat-check-strict/lrat-check` | `lrat-check` with one line added, so that it rejects an empty clause whose hints end without a conflict (see [below](#scriptscheck-lratsh-lrat-proofs)) | copy `lrat-check.c`, add `if (size == 0) return FAILED;` as the first statement of the `if (RATs == 0)` branch of `checkClause`, and build it with `gcc -std=c99 -O2` |

### SATLIB

```text
# usage: scripts/fetch-satlib.sh <set> [<set> ...]
#   e.g. scripts/fetch-satlib.sh uf20-91 uuf50-218
#        scripts/fetch-satlib.sh uf50-218 uuf50-218 uf100-430 uuf100-430 uf250-1065 uuf250-1065
#        scripts/fetch-satlib.sh GCP/flat200-479 PLANNING/Logistics/logistics DIMACS/AIM/aim
```

A plain set name is a uniform random 3-SAT set from the
[SATLIB RND3SAT page](https://www.cs.ubc.ca/~hoos/SATLIB/benchm.html); a name containing
`/` is a path below SATLIB's `Benchmarks/SAT` directory, stored under its last
component (e.g. `bench/satlib/flat200-479/`). Every `*.cnf` of the archive ends up flat
in `bench/satlib/<name>/`. A set whose directory already holds `.cnf` files is skipped;
`FORCE=1` refetches. SATLIB has no `uuf20-91`; the smallest unsatisfiable random set is
`uuf50-218`.

## Scripts

All scripts build or use `target/release/oxisat` (run `cargo build --release` first)
and pass extra MiniSat-style solver options through.

### `scripts/check-satlib.sh`: verdicts

```bash
scripts/check-satlib.sh bench/satlib/uf20-91 sat
scripts/check-satlib.sh bench/satlib/uuf50-218 unsat
scripts/check-satlib.sh bench/satlib/uf20-91 sat -restart=glucose -reduce=lbd
```

Runs the binary on every `.cnf` of a directory and expects exit code 10 (`sat`) or 20
(`unsat`); the binary itself checks every model. Prints the pass/fail count, the total
and the maximum per-instance wall time.

### `scripts/compare-minisat.sh`: exactness against C++ MiniSat

```bash
scripts/compare-minisat.sh bench/satlib/uuf50-218
scripts/compare-minisat.sh bench/satlib/uf50-218 -rnd-freq=0.05 -ccmin-mode=1
```

Both solvers run on the same copy of each instance (SATLIB's `%` trailer removed,
because the C++ parser rejects it), with the same options. The answer, decisions,
conflicts, propagations and wall time of each are recorded in
`bench/compare/<set>.tsv`. The summary reports answer disagreements (must be 0) and the
number of instances whose conflict, decision and propagation counts are all identical.
With the default options the expected result is "all three" identical on every
instance; for example:

```text
uf50-218: 1000 instances (1000 SAT by C++)
  answer disagreements: 0, solver failures: 0
  identical conflicts: 1000/1000, identical decisions: 1000/1000, identical propagations: 1000/1000, all three: 1000/1000
```

`TIMEOUT=<seconds>` kills runs that take longer (counted as failures). The sets
compared and the full results are in [benchmarks.md](benchmarks.md).

### `scripts/compare-minisat-simp.sh`: exactness against MiniSat simp

```bash
scripts/compare-minisat-simp.sh bench/satlib/uuf50-218
scripts/compare-minisat-simp.sh bench/satlib/flat200-479 -asymm
```

As `compare-minisat.sh`, but against the C++ `simp` solver, with `-pre` added to
oxisat's options (MiniSat's `simp` preprocesses by default). It also compares the number
of eliminated variables when the C++ binary prints it (see the table above). Results go
to `bench/compare/simp_<set>.tsv`.

With MiniSat simp's default options, on the 12 SATLIB sets of
[benchmarks.md](benchmarks.md) (5,387 instances), every instance has the same answer and
identical conflict, decision and propagation counts and the same number of eliminated
variables:

| set | instances | identical (conflicts, decisions, propagations, eliminated) | total conflicts (both) |
|---|---|---|---|
| uf20-91 | 1000 | 1000 | 4,882 |
| uf50-218 | 1000 | 1000 | 28,183 |
| uuf50-218 | 1000 | 1000 | 61,974 |
| uf100-430 | 1000 | 1000 | 215,895 |
| uuf100-430 | 1000 | 1000 | 475,463 |
| uf250-1065 | 100 | 100 | 13,615,242 |
| uuf250-1065 | 100 | 100 | 44,612,234 |
| flat200-479 | 100 | 100 | 51,975 |
| aim | 72 | 72 | 804 |
| ais | 4 | 4 | 128 |
| blocksworld | 7 | 7 | 898 |
| logistics | 4 | 4 | 554 |

The non-default preprocessing options were compared on uf50-218, uuf50-218,
flat200-479, aim, ais, blocksworld and logistics (2,187 instances each): `-asymm`,
`-rcheck`, `-no-elim`, `-grow=2 -cl-lim=-1` and `-sub-lim=5 -simp-gc-frac=0.01` are
identical on every instance as well. The default comparison against the core solver
(`compare-minisat.sh`, without `-pre`) is unchanged by the preprocessor: all three counts
identical on all 5,387 instances.

Proofs with `-pre`: `scripts/check-drat.sh <set> -j 8 -pre` gives `s VERIFIED` from
drat-trim on 1000/1000 of uuf50-218, 1000/1000 of uuf100-430 and 24/24 UNSAT of aim,
with the same counts with and without the proof.

### `scripts/check-drat.sh`: DRAT proofs

```bash
scripts/check-drat.sh bench/satlib/uuf50-218 -j 8
scripts/check-drat.sh bench/satlib/uuf100-430 --binary
```

For every instance: solve without a proof, solve again with `--proof`, require equal
answers and equal conflict / decision / propagation counts, and, if UNSAT, require
drat-trim to print `s VERIFIED`. Results go to `bench/drat/<set>.tsv`; the summary
reports the VERIFIED count, solve times with and without a proof, drat-trim time and
proof sizes. `-j N` runs N instances in parallel.

### `scripts/check-lrat.sh`: LRAT proofs

```bash
scripts/check-lrat.sh bench/satlib/uuf50-218 -j 8
scripts/check-lrat.sh bench/satlib/uuf100-430 --binary -pre
LRAT_CHECK=bench/lrat-check-strict/lrat-check scripts/check-lrat.sh bench/satlib/aim
```

As `check-drat.sh`, with `--lrat` and `lrat-check`: for every instance, solve without a
proof, solve again with `--lrat`, require equal answers and conflict / decision /
propagation counts, and, if UNSAT, require `lrat-check <cnf> <proof>` to print
`c VERIFIED` and exit 0. `lrat-check` reads the text format only, so a binary proof
(`--binary`) is first decoded to text by a small Perl decoder in the script. The checker
gets the instance file itself (SATLIB's `%` trailer removed): the input clause IDs are
the positions of its clauses. Results go to `bench/lrat/<set>.tsv`.

**A weakness of `lrat-check`.** It accepts a step whose hints end without a conflict
when the negation of the step's first literal has never occurred in a clause (a RAT step
with no clause to resolve with). This is what lets the selector clauses through, and it
is sound for a non-empty clause; but it also applies to the empty clause, which has no
first literal, so `lrat-check` accepts an empty clause whose hints end without a
conflict: a proof made of the single line `n+1 0 0` "verifies" any CNF of `n` clauses.
A `c VERIFIED` from it is therefore not enough on its own. The checker of
`tests/common/lrat.rs` rejects such a step, and `bench/lrat-check-strict/lrat-check`
(the one-line patch in the table above) does too; every proof below was checked with
both the original and the patched `lrat-check`.

Results with the default options and with `-pre` (all SATLIB sets with UNSAT instances;
the SAT sets ais, blocksworld, logistics and flat200-479 were run as well, with equal
counts and no proof to check). Every row: no solver failure, no mismatch of answer or
counts between the runs with and without the proof, 0 `lrat-check` warnings, and the
same VERIFIED counts with the patched checker (text, default and `-pre`):

| set | options | VERIFIED (text) | VERIFIED (binary) | solve time with / without LRAT (text) | mean proof size text / binary | `lrat-check` time (total, text) |
|---|---|---|---|---|---|---|
| uuf50-218 | — | 1000/1000 | 1000/1000 | 1.10 | 4.3 KiB / 2.1 KiB | 8.6 s |
| uuf50-218 | `-pre` | 1000/1000 | 1000/1000 | 1.06 | 4.4 KiB / 2.1 KiB | 8.2 s |
| uuf100-430 | — | 1000/1000 | 1000/1000 | 1.14 | 44.2 KiB / 21.7 KiB | 8.8 s |
| uuf100-430 | `-pre` | 1000/1000 | 1000/1000 | 1.13 | 44.2 KiB / 21.7 KiB | 8.9 s |
| uuf250-1065 | — | 100/100 | 100/100 | 1.25 | 82.3 MiB / 38.3 MiB | 134.0 s |
| uuf250-1065 | `-pre` | 100/100 | 100/100 | 1.26 | 78.0 MiB / 36.3 MiB | 121.5 s |
| aim (24 UNSAT) | — | 24/24 | 24/24 | 1.07 | 4.2 KiB / 2.0 KiB | 0.2 s |
| aim (24 UNSAT) | `-pre` | 24/24 | 24/24 | 1.09 | 5.8 KiB / 2.7 KiB | 0.2 s |

`-pre -asymm` (text) verifies on the same counts: 1000/1000, 1000/1000, 100/100 and
24/24. The solve times are sums over the instances run 12 at a time, so they include
contention; the processes share the disk, which the uuf250-1065 proofs (up to 211 MiB
each in text) load.

**Without LRAT the search is unchanged and as fast.** With the LRAT code in, but no
proof, `scripts/compare-minisat.sh` still gives identical conflict, decision and
propagation counts on all 5,387 instances of the 12 sets. Against the binary of the
previous commit, run alternately instance by instance on one otherwise idle machine,
the total wall time ratio (new / old) is 0.999 on uf250-1065 (100 instances) and 1.010
on the first 34 instances of uuf250-1065, with identical conflict counts.

### `scripts/compare-components.sh`: other component combinations

```bash
scripts/compare-components.sh bench/satlib/flat200-479 -j 4 -restart=glucose -reduce=lbd
```

Solves every instance with the given combination and compares the answer with the one
C++ MiniSat gave (from `bench/compare/<set>.tsv`, if present) or with the `uf`/`uuf`
naming convention. Per-instance statistics go to `bench/components/<set>_<options>.tsv`;
the script exits non-zero on a wrong answer or a solver failure. See
[components.md](components.md) for the comparison of all combinations.
