**English** | [日本語](benchmarks.ja.md)

# Benchmarks

The sections follow the order in which the solver was built; each one measures the change it describes.

## Two-watched-literal propagation

This change replaced the internals of `Solver` with a clause arena, MiniSat 2.2-style
two-watched-literal (2WL) unit propagation and a trail with decision levels. The search
itself is still plain DPLL with the same branching as the reference solver
(`oxisat::reference`): lowest-index unassigned variable, `false` first, chronological
backtracking. The two solvers therefore explore the same search tree, which the benchmark
checks on every file (equal conflicts; equal decisions on UNSAT; `Solver` ≥ reference on
SAT, because the reference stops once every clause is satisfied while `Solver` assigns
every variable). Any difference in time comes from propagation and bookkeeping alone.

### Setup

- Machine: Apple M4 Pro (`sysctl -n machdep.cpu.brand_string`)
- Compiler: `rustc 1.99.0 (b940084d7 2026-09-28)`
- Instances: SATLIB uniform random 3-SAT, `uf50-218` (1,000 SAT) and `uuf50-218` (1,000 UNSAT),
  fetched with `scripts/fetch-satlib.sh uf50-218 uuf50-218`.

```bash
cargo run --release --example propagation_bench -- bench/satlib/uf50-218
cargo run --release --example propagation_bench -- bench/satlib/uuf50-218
```

Each file is parsed once. The timed region is `reference::solve_with_stats` for the
reference, and `Solver` construction + `add_clause` + `solve` for `Solver`. Times are
single runs, summed over the 1,000 files of a set.

### uf50-218 (1,000 SAT)

| solver | total time (ms) | decisions | conflicts | propagations | ns/propagation |
|---|---:|---:|---:|---:|---:|
| reference (rescan) | 1006.3 | 184051 | 175786 | 2773308 | 362.8 |
| Solver (2WL) | 140.4 | 185569 | 175786 | 2007244 | 69.9 |

Speed-up in total time: **7.2×**. Search-tree check: 0 mismatches.

### uuf50-218 (1,000 UNSAT)

| solver | total time (ms) | decisions | conflicts | propagations | ns/propagation |
|---|---:|---:|---:|---:|---:|
| reference (rescan) | 2571.7 | 478905 | 479905 | 7538501 | 341.1 |
| Solver (2WL) | 331.3 | 478905 | 479905 | 5306366 | 62.4 |

Speed-up in total time: **7.8×**. Search-tree check: 0 mismatches.

### The two solvers count propagations differently

`propagations` is not the same quantity in the two rows, so compare total time first and
read ns/propagation as an indication only.

- The reference counts every literal it assigns by unit propagation, when it is assigned.
- `Solver` counts, as MiniSat does, every literal *dequeued from the trail* by `propagate`.
  That includes decision literals, flipped literals and level-0 units, but excludes the
  literals still queued when a conflict stops propagation (MiniSat sets `qhead` to the end
  of the trail on a conflict).

On these sets the second effect dominates: `Solver` reports about 28–30% fewer
propagations for the same search tree. Its ns/propagation is therefore inflated relative to
the reference, and the ns/propagation ratio (5.2× on uf50-218, 5.5× on uuf50-218) is lower
than the total-time ratio. The total-time ratio is the fair figure, since the work done
(the search tree) is identical.

### Why 2WL is faster

The reference finds unit clauses by rescanning every clause after each round of
assignments, so the cost of one assignment grows with the size of the whole formula, and
most of the clauses it reads are satisfied or have several unassigned literals and need no
action. With two watched literals, assigning `p` visits only the clauses in `watches[p]`,
those that watch `¬p`, and a clause whose blocker literal is already true is skipped
without even reading it. Only a clause that loses a watch is inspected, and only until a
replacement watch is found. Backtracking is also cheap: undoing an assignment clears its
entry in `assigns` and shortens the trail, and the watch lists are not touched at all,
because a watched literal that becomes unassigned again is still a valid watch. The
reference does no explicit undo work either, but it pays the full rescan again on the
next propagation.

## CDCL

This change turned `Solver` into a conflict-driven clause-learning (CDCL) solver: every
conflict is analysed into a first-UIP learnt clause (a port of MiniSat 2.2's
`Solver::analyze` without clause minimisation), the solver backjumps to the clause's
asserting level, and the learnt clause is stored and propagates its asserting literal.
Branching is unchanged (lowest-index unassigned variable, `false` first). There is no
VSIDS, no restart, no phase saving, no clause minimisation and no learnt-clause deletion
yet; every learnt clause is kept until the solver is dropped.

Because learning changes the search tree, `propagation_bench` no longer checks that
`Solver` and the reference explore the same tree; it checks verdicts and models only.
The two-watched-literal section above describes the benchmark as it was before this change.

### Setup

Same machine and compiler as the two-watched-literal measurements (Apple M4 Pro, `rustc 1.99.0 (b940084d7 2026-09-28)`).
`uf100-430` (1,000 SAT) and `uuf100-430` (1,000 UNSAT) were fetched with
`scripts/fetch-satlib.sh uf100-430 uuf100-430`.

```bash
cargo run --release --example propagation_bench -- bench/satlib/uf50-218
cargo run --release --example propagation_bench -- bench/satlib/uuf50-218
cargo run --release --example cdcl_bench -- bench/satlib/uf100-430
cargo run --release --example cdcl_bench -- bench/satlib/uuf100-430
```

`cdcl_bench` runs `Solver` alone (the reference DPLL is too slow on 100 variables) and
times `Solver` construction + `add_clause` + `solve`, as `propagation_bench` does. Times
are single runs, summed over the 1,000 files of a set.

### uf50-218 and uuf50-218: 2WL DPLL vs CDCL

The 2WL DPLL rows are the `Solver` (2WL) numbers recorded above.

| set | solver | total time (ms) | decisions | conflicts | propagations |
|---|---|---:|---:|---:|---:|
| uf50-218 | 2WL DPLL | 140.4 | 185569 | 175786 | 2007244 |
| uf50-218 | CDCL | 90.4 | 70783 | 46665 | 701458 |
| uuf50-218 | 2WL DPLL | 331.3 | 478905 | 479905 | 5306366 |
| uuf50-218 | CDCL | 192.9 | 145076 | 116403 | 1620160 |

CDCL needs 3.8× fewer conflicts on uf50-218 and 4.1× fewer on uuf50-218, and 2.6× / 3.3×
fewer decisions. Total time drops less (1.6× / 1.7×), because each conflict now costs an
analysis, and the learnt clauses, which are never deleted, make propagation slower:
ns/propagation rises from 69.9 to 128.9 on uf50-218 and from 62.4 to 119.1 on uuf50-218.

Full `propagation_bench` output for the 50-variable sets:

| set | solver | total time (ms) | decisions | conflicts | propagations | ns/propagation | learnts | learnt literals |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| uf50-218 | reference (DPLL, rescan) | 968.5 | 184051 | 175786 | 2773308 | 349.2 | 0 | 0 |
| uf50-218 | Solver (CDCL, 2WL) | 90.4 | 70783 | 46665 | 701458 | 128.9 | 46665 | 265932 |
| uuf50-218 | reference (DPLL, rescan) | 2489.0 | 478905 | 479905 | 7538501 | 330.2 | 0 | 0 |
| uuf50-218 | Solver (CDCL, 2WL) | 192.9 | 145076 | 116403 | 1620160 | 119.1 | 115403 | 599664 |

Verdict/model check: 0 mismatches on both sets.

### uf100-430 and uuf100-430: CDCL totals

| set | total time (ms) | decisions | conflicts | propagations | learnts | learnt literals | avg learnt size |
|---|---:|---:|---:|---:|---:|---:|---:|
| uf100-430 (1,000 SAT) | 3206.8 | 1239062 | 954088 | 21872432 | 954088 | 10544409 | 11.05 |
| uuf100-430 (1,000 UNSAT) | 10111.0 | 3163808 | 2555499 | 57077145 | 2554499 | 26854848 | 10.51 |

Model check: 0 bad models. `learnts` counts learnt units too. On the UNSAT sets it is
exactly `conflicts − 1000`: the last conflict of each instance happens at level 0 and
ends the search without learning a clause.

### Why learning and backjumping cut conflicts

Chronological DPLL forgets why a branch failed. When a conflict is caused by an early
decision together with a few implications, DPLL flips only the most recent decision and
then meets the same conflict again in every sub-branch below the real culprit. Conflict
analysis turns the conflict into a clause that names exactly the assignments responsible
for it, cut at the first unique implication point of the current level. That clause is
implied by the input, so it stays valid for the rest of the search, and it prunes every
later branch that would recreate the same combination: unit propagation now derives the
negation of the UIP literal before the conflict can recur. Backjumping then undoes
every level that played no part in the conflict, up to the second-highest level of the
learnt clause, where the clause becomes unit and asserts its literal at once. Levels in
between, whose decisions were irrelevant, are not re-explored one flip at a time.

## VSIDS, restarts, clause-database reduction and garbage collection

This change ports the rest of MiniSat 2.2's core search (`core/Solver.cc`, `mtl/Heap.h`,
`mtl/Sort.h`) with MiniSat's default options (`SolverOptions::default()`):

- **VSIDS**: variable activities bumped in `analyze`, decayed by `var_decay = 0.95` per
  conflict, rescaled above `1e100`; branching takes the most active unassigned variable from
  a binary heap whose tie behaviour matches `mtl/Heap.h`. The polarity is still MiniSat's
  default (negative literal first); phase saving comes with the complete core (next section).
- **Luby restarts**: `search` is called with a conflict budget of `luby(2, i) * 100`.
- **Learnt-clause reduction** (`reduceDB`): clause activities (`f32`, bumped in `analyze`,
  decayed by `clause_decay = 0.999`), a learnt-clause limit starting at a third of the
  problem clauses and growing by 1.1× on a 100 × 1.5ⁿ conflict schedule; when exceeded, the
  less active half of the non-binary, unlocked learnt clauses is removed.
- **Top-level simplification** (`simplify`): at level 0, learnt and problem clauses
  satisfied by level-0 assignments are removed.
- **Garbage collection**: removed clauses are detached lazily (dirty watch lists) and their
  arena words counted as wasted; above 20 % waste the arena is compacted by relocating every
  live clause (`relocAll`).

Clause minimisation, phase saving and random decisions are not implemented yet.

### Setup

Same machine and compiler as before (Apple M4 Pro, `rustc 1.99.0 (b940084d7 2026-09-28)`).
`uf250-1065` (100 SAT) and `uuf250-1065` (100 UNSAT) were fetched with
`scripts/fetch-satlib.sh uf250-1065 uuf250-1065`.

```bash
cargo run --release --example cdcl_bench -- bench/satlib/uf100-430
cargo run --release --example cdcl_bench -- bench/satlib/uuf100-430
cargo run --release --example cdcl_bench -- bench/satlib/uf250-1065
cargo run --release --example cdcl_bench -- bench/satlib/uuf250-1065
cargo run --release --example cdcl_bench -- bench/satlib/uuf100-430 no-restarts   # ablations
cargo run --release --example cdcl_bench -- bench/satlib/uuf100-430 no-reduce
cargo run --release --example cdcl_bench -- bench/satlib/uuf100-430 geometric
```

`cdcl_bench` times `Solver` construction + `add_clause` + `solve` per file (single runs),
and now also reports the restart / reduction / GC counters and the slowest instance.

### uf100-430 and uuf100-430: CDCL vs VSIDS/Luby/reduceDB

The CDCL rows are the numbers recorded in the CDCL section above.

| set | solver | total time (ms) | decisions | conflicts | propagations |
|---|---|---:|---:|---:|---:|
| uf100-430 | CDCL with a fixed order | 3206.8 | 1239062 | 954088 | 21872432 |
| uf100-430 | VSIDS/Luby/reduceDB | 673.9 | 297529 | 233109 | 5587328 |
| uuf100-430 | CDCL with a fixed order | 10111.0 | 3163808 | 2555499 | 57077145 |
| uuf100-430 | VSIDS/Luby/reduceDB | 1396.5 | 593956 | 499639 | 11602523 |

VSIDS/Luby/reduceDB needs 4.1× fewer conflicts on uf100-430 and 5.1× fewer on uuf100-430, and is
4.8× / 7.2× faster. The average learnt clause shrinks from 11.05 to 8.51 literals (uf100)
and from 10.51 to 7.88 (uuf100). Model check: 0 bad models.

| set | restarts | reduce_dbs | removed learnts | GCs | slowest instance (ms) |
|---|---:|---:|---:|---:|---:|
| uf100-430 | 1502 | 1175 | 125706 | 1439 | 3.7 (`uf100-0731.cnf`) |
| uuf100-430 | 3370 | 2617 | 389007 | 4320 | 3.3 (`uuf100-0950.cnf`) |

### uf250-1065 and uuf250-1065

| set | total time (ms) | decisions | conflicts | propagations | avg learnt size | max time per instance (ms) |
|---|---:|---:|---:|---:|---:|---:|
| uf250-1065 (100 SAT) | 101688.1 | 18200602 | 15054471 | 667612174 | 17.97 | 6025.0 (`uf250-07.cnf`) |
| uuf250-1065 (100 UNSAT) | 398348.0 | 68324246 | 56790225 | 2501476006 | 17.93 | 16210.8 (`uuf250-046.cnf`) |

| set | restarts | reduce_dbs | removed learnts | GCs |
|---|---:|---:|---:|---:|
| uf250-1065 | 36023 | 20771 | 14944430 | 20793 |
| uuf250-1065 | 120229 | 63891 | 56688867 | 64583 |

`scripts/check-satlib.sh`, which times each run of the release binary (parsing and process
start-up included), gives the same picture:

```text
bench/satlib/uf20-91: expected sat: pass 1000/1000, fail 0 (total 3.60s, max 0.159s: uf20-01.cnf)
bench/satlib/uf50-218: expected sat: pass 1000/1000, fail 0 (total 3.60s, max 0.148s: uf50-01.cnf)
bench/satlib/uuf50-218: expected unsat: pass 1000/1000, fail 0 (total 3.74s, max 0.148s: uuf50-01.cnf)
bench/satlib/uf100-430: expected sat: pass 1000/1000, fail 0 (total 4.36s, max 0.161s: uf100-01.cnf)
bench/satlib/uuf100-430: expected unsat: pass 1000/1000, fail 0 (total 5.18s, max 0.155s: uuf100-01.cnf)
bench/satlib/uf250-1065: expected sat: pass 100/100, fail 0 (total 99.40s, max 6.035s: uf250-07.cnf)
bench/satlib/uuf250-1065: expected unsat: pass 100/100, fail 0 (total 400.12s, max 16.507s: uuf250-046.cnf)
```

On the small sets the maximum is the first file of the directory: it is the cost of the
first launch of the binary (about 0.15 s on macOS), not of solving. Every instance of
uf250-1065 and uuf250-1065 is judged correctly, and the slowest takes 16.5 s.

### Ablation on uuf100-430

Each row changes one option from the defaults.

| variant | total time (ms) | decisions | conflicts | restarts | reduce_dbs | removed learnts |
|---|---:|---:|---:|---:|---:|---:|
| defaults | 1396.5 | 593956 | 499639 | 3370 | 2617 | 389007 |
| no restarts (`restart_first = i32::MAX`) | 1573.9 | 640910 | 553485 | 0 | 2981 | 441331 |
| no reduction (`learntsize_factor = 1e9`) | 1380.9 | 568369 | 478509 | 3232 | 0 | 253937 |
| geometric restarts (`luby_restart = false`) | 1316.5 | 570660 | 483768 | 2001 | 2329 | 372791 |

With `learntsize_factor = 1e9` `reduce_db` never runs, but `simplify` still removes learnt
clauses satisfied at level 0, hence the non-zero "removed learnts". Times are single runs,
and the rows differ by at most about 20 % in time and 16 % in conflicts.

### What each mechanism buys

VSIDS is where almost all of the gain over CDCL with a fixed order comes from. Bumping the variables met in
conflict analysis and decaying the rest concentrates branching on the variables involved in
recent conflicts, so successive conflicts share variables and the learnt clauses combine
into short, strong ones; branching in a fixed index order ignores the conflicts entirely.
Restarts let that focus move: after a restart the solver rebuilds the trail in the current
activity order and keeps all its learnt clauses, which escapes early decisions that later
turn out to be bad. On these small, uniform random instances the effect is modest (11 %
more conflicts without restarts), and Luby is not better than geometric here; restarts
matter more on structured instances with heavy-tailed run times. Learnt-clause reduction
bounds the clause database: without it every learnt clause stays watched, and propagation
slows down as the database grows. On 100-variable instances that run for a few hundred
conflicts it hardly matters (and keeping everything is even slightly better here). Its
purpose is the long runs: on uf250/uuf250, with hundreds of thousands of conflicts per
instance, it keeps the database, and so the cost per propagation, bounded (the ablation was
not run on those sets). Simplification removes clauses made permanently
satisfied by level-0 units, and garbage collection returns the arena words of removed
clauses, so memory follows the live database instead of everything ever learnt.

## The rest of the MiniSat 2.2 core, and exactness against C++ MiniSat

This change ports the last pieces of MiniSat 2.2's `core/Solver.cc` and checks the result
against the original C++ solver, instance by instance:

- **Learnt-clause minimisation** (`ccmin_mode`, default 2): `analyze` now minimises the
  first-UIP clause, either locally (mode 1: a literal goes if every other literal of its
  reason is already in the clause or at level 0) or recursively (mode 2: `litRedundant`,
  a depth-first walk over reason clauses using `analyze_stack`, `analyze_toclear` and the
  32-bit `abstractLevel` filter). `max_literals` / `tot_literals` count the learnt literals
  before / after minimisation, as in MiniSat.
- **Phase saving** (`phase_saving`, default 2): `cancel_until` stores the sign of every
  unassigned variable (mode 2), or only of those assigned after the last decision
  (mode 1, MiniSat's `c > trail_lim.last()`), and `pick_branch_lit` uses it.
- **Random decisions** (`random_var_freq` default 0, `random_seed` default 91648253,
  `rnd_pol`, `rnd_init_act`): MiniSat's `drand` / `irand` generator and its exact call order
  in `pickBranchLit` (one `drand` on every call, even with frequency 0; one more inside
  `irand` when the random pick is tried; one for the polarity with `rnd_pol`). The stat
  `rnd_decisions` counts random picks that were usable, as MiniSat does.
- **Decisions are counted where MiniSat counts them**: before `pickBranchLit`, so the final
  call that finds no unassigned variable is counted too (SAT answers have one more decision
  than branching literals).
- **The command-line path follows `core/Main.cc` and `core/Dimacs.h`**: variables are
  created on demand up to the largest index seen (not the header's count), every clause is
  passed to `add_clause` even after the formula became UNSAT, and `simplify()` is called
  once before `solve()` (UNSAT there is reported without search). Variables declared in the
  header but never used are unknown to the solver, as in MiniSat, and are printed as false
  in the `v` lines. The binary also accepts MiniSat's search options with the same syntax
  (`-ccmin-mode=1`, `-rnd-freq=0.05`, `-no-luby`, ...), so both solvers can be run with
  identical settings.
- `OXISAT_TRACE=1` makes the solver print every decision, conflict, learnt clause and
  restart to stderr, for locating a divergence.

### Audit of the VSIDS/Luby/reduceDB code against the C++ source

The VSIDS/Luby/reduceDB code had ported three details from memory. Against `bench/minisat-2.2.0` they were
already right:

- `propagate` calls `watches.cleanAll()` once at its start and then reads `watches[p]`
  (`operator[]`, not `lookup`); the Rust code does the same.
- `mtl/Sort.h`: selection sort up to 15 elements, otherwise Hoare partitioning around
  `array[size / 2]` with recursion on `[0, i)` and `[i, size)`; the Rust code matches line by
  line.
- `solve_` sets `max_learnts = nClauses() * learntsize_factor` (no lower bound; the
  `min_learnts_lim` of later MiniSat versions does not exist in 2.2.0),
  `learntsize_adjust_confl = 100` and `learntsize_adjust_cnt = 100` on every call;
  the Rust code matches.

The audit found these differences elsewhere (all fixed or documented in the complete core):

| difference in VSIDS/Luby/reduceDB | effect | complete core |
|---|---|---|
| `decisions` counted after `pickBranchLit`, only for assigned literals | statistic only (SAT runs: one decision fewer) | counted before the call, as MiniSat |
| CLI created the header's number of variables before adding clauses | unused declared variables would be decided on; `decisions` differs on such files | variables created on demand, as `readClause` |
| CLI stopped adding clauses at the first `add_clause` failure | none on the answer; fewer variables known | every clause added, as `parse_DIMACS` |
| CLI did not call `simplify()` before `solve()` | none on the counts (the first `simplify` inside `search` does the same work before the first decision) | called, as `Main.cc` |
| `cancel_until` clears `reason[x]`; MiniSat leaves `vardata` as is | none: a reason is only read for assigned variables | kept (clearer invariant) |
| `reloc_all` clears a reason that is neither relocated nor locked; MiniSat leaves it dangling | none: unreachable, `remove_clause` already clears a locked clause's reason | kept |
| no `max_literals` | statistic only | added; `learnt_literals` = `tot_literals` |

Not ported (outside the core search, or unused by `core/Main.cc`): assumptions and
`analyzeFinal`, conflict / propagation budgets and `interrupt`, `progressEstimate` and the
verbose progress table, `dec_vars` / `setDecisionVar` / `setPolarity`, `toDimacs`, and
Main's CPU / memory limits, gzip input and result file.

### The C++ reference

- Source: MiniSat 2.2.0 (`niklasso/minisat`, tag `releases/2.2.0`), in `bench/minisat-2.2.0/`
  (not committed; `bench/` is ignored).
- Binary: the core solver `core/minisat_release`, built with `make r`, i.e. `-O3 -DNDEBUG`
  (the static `make rs` does not link on macOS). The system C++ compiler is
  `Apple clang version 15.0.0 (clang-1500.3.9.4)`.
- Two compile fixes, no logic change (`bench/minisat-2.2.0.patch`):
  1. `core/SolverTypes.h`: the default argument of `mkLit` moved from the `friend`
     declaration to the definition (it does not compile as released with the current
     compiler).
  2. `utils/System.cc`: an Apple `memUsedPeak()` (returning `memUsed()`) was added, since
     2.2.0 defines it for Linux and FreeBSD but not in the `__APPLE__` branch.
- The C++ parser rejects SATLIB's `%` trailer, so both solvers read a copy of each file
  with everything from the first `%` line removed (`sed '/^%/,$d'`).

### Setup

Apple M4 Pro, `rustc 1.99.0 (b940084d7 2026-09-28)`. Structured sets were fetched with the
extended fetch script (a set name containing `/` is a path under SATLIB's
`Benchmarks/SAT/`, as linked from <https://www.cs.ubc.ca/~hoos/SATLIB/benchm.html>):

```bash
scripts/fetch-satlib.sh GCP/flat200-479 PLANNING/Logistics/logistics \
    PLANNING/BlocksWorld/blocksworld AIS/ais DIMACS/AIM/aim
scripts/compare-minisat.sh bench/satlib/uuf250-1065                  # one set
scripts/compare-minisat.sh bench/satlib/uf100-430 -ccmin-mode=1       # with options
```

`compare-minisat.sh` runs both binaries once, untimed, as a warm-up (the first launch of a
freshly built binary on macOS costs 0.2–0.5 s), then runs each instance with the C++ solver
and then with ours, sequentially, on an otherwise idle machine. It records answer,
decisions, conflicts, propagations and wall time (process start-up and parsing included)
in `bench/compare/<set>.tsv`. Times are single runs.

### Comparison with C++ MiniSat 2.2.0 (default options)

| set | instances | answer agreement | identical conflicts | identical decisions | identical propagations | conflicts C++ | conflicts Rust | time C++ (s) | time Rust (s) | Rust / C++ |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| uf20-91 | 1000 | 1000 | 1000 | 1000 | 1000 | 5691 | 5691 | 3.831 | 3.816 | 0.996 |
| uf50-218 | 1000 | 1000 | 1000 | 1000 | 1000 | 29026 | 29026 | 4.248 | 4.146 | 0.976 |
| uuf50-218 | 1000 | 1000 | 1000 | 1000 | 1000 | 63092 | 63092 | 3.987 | 3.927 | 0.985 |
| uf100-430 | 1000 | 1000 | 1000 | 1000 | 1000 | 217308 | 217308 | 4.127 | 4.219 | 1.022 |
| uuf100-430 | 1000 | 1000 | 1000 | 1000 | 1000 | 479688 | 479688 | 4.725 | 5.040 | 1.067 |
| uf250-1065 | 100 | 100 | 100 | 100 | 100 | 11067356 | 11067356 | 49.047 | 67.791 | 1.382 |
| uuf250-1065 | 100 | 100 | 100 | 100 | 100 | 46917179 | 46917179 | 218.371 | 304.379 | 1.394 |
| flat200-479 (GCP) | 100 | 100 | 100 | 100 | 100 | 76719 | 76719 | 1.000 | 1.071 | 1.071 |
| logistics (planning) | 4 | 4 | 4 | 4 | 4 | 653 | 653 | 0.023 | 0.027 | 1.182 |
| blocksworld (planning) | 7 | 7 | 7 | 7 | 7 | 2709 | 2709 | 0.084 | 0.109 | 1.299 |
| ais (all-interval series) | 4 | 4 | 4 | 4 | 4 | 201 | 201 | 0.017 | 0.017 | 1.014 |
| aim (DIMACS, 48 SAT / 24 UNSAT) | 72 | 72 | 72 | 72 | 72 | 3523 | 3523 | 0.260 | 0.266 | 1.023 |

On all 5,387 instances the answer, the number of conflicts, the number of decisions and the
number of propagations are identical. Total decisions also agree on every set (e.g.
uuf250-1065: 56486406 on both sides; flat200-479: 104452), and so do total propagations
(uuf250-1065: 2085738855; uf250-1065: 495428022).

The same check with non-default options, passed identically to both binaries, on
uuf50-218, uf100-430, flat200-479 and aim (2,172 instances per row):

| options | answer agreement | identical conflicts / decisions / propagations |
|---|---:|---:|
| `-ccmin-mode=0` | 2172 / 2172 | 2172 / 2172 |
| `-ccmin-mode=1` | 2172 / 2172 | 2172 / 2172 |
| `-phase-saving=0` | 2172 / 2172 | 2172 / 2172 |
| `-phase-saving=1` | 2172 / 2172 | 2172 / 2172 |
| `-rnd-freq=0.05` | 2172 / 2172 | 2172 / 2172 |
| `-rnd-freq=0.05 -rnd-seed=12345 -rnd-init` | 2172 / 2172 | 2172 / 2172 |
| `-no-luby` | 2172 / 2172 | 2172 / 2172 |

(On `flat200-1.cnf` with the random options, both report 907 decisions, 37 of them random:
MiniSat prints "4.08 % random".) `rnd_pol` has no command-line option in MiniSat and was
not compared.

On the sets that take a few milliseconds per instance, the time is dominated by process
start-up and both solvers are within a few per cent. On uf250-1065 and uuf250-1065, where
the search dominates, our solver takes about 1.39× as long as the C++ one for the same
search.

### VSIDS/Luby/reduceDB → complete core on uf250-1065 and uuf250-1065

The VSIDS/Luby/reduceDB rows are the numbers recorded in the VSIDS section (`cdcl_bench` counts and
`check-satlib.sh` wall time); the complete-core counts are the totals from `compare-minisat.sh`,
the time from `check-satlib.sh` below.

| set | solver | decisions | conflicts | propagations | wall time (s) |
|---|---|---:|---:|---:|---:|
| uf250-1065 | VSIDS/Luby/reduceDB | 18200602 | 15054471 | 667612174 | 99.40 |
| uf250-1065 | complete core | 13440333 | 11067356 | 495428022 | 68.15 |
| uuf250-1065 | VSIDS/Luby/reduceDB | 68324246 | 56790225 | 2501476006 | 400.12 |
| uuf250-1065 | complete core | 56486406 | 46917179 | 2085738855 | 307.61 |

With both features switched off (`-ccmin-mode=0 -phase-saving=0`), the complete core
reproduces the VSIDS/Luby/reduceDB search exactly: on uuf100-430 it gives 499639 conflicts
and 593956 decisions, the VSIDS/Luby/reduceDB totals (UNSAT set, so the new decision
counting adds nothing).

Minimisation and phase saving cut conflicts by 26.5 % on uf250-1065 and 17.4 % on
uuf250-1065. (Complete-core decisions on uf250-1065 include the 100 final `pickBranchLit` calls
of the new counting; on the UNSAT set there are none.)

`scripts/check-satlib.sh` on the random sets (release binary, every verdict checked):

```text
bench/satlib/uf20-91: expected sat: pass 1000/1000, fail 0 (total 3.24s, max 0.127s: uf20-01.cnf)
bench/satlib/uf50-218: expected sat: pass 1000/1000, fail 0 (total 3.07s, max 0.140s: uf50-01.cnf)
bench/satlib/uuf50-218: expected unsat: pass 1000/1000, fail 0 (total 3.09s, max 0.136s: uuf50-01.cnf)
bench/satlib/uf100-430: expected sat: pass 1000/1000, fail 0 (total 3.67s, max 0.147s: uf100-01.cnf)
bench/satlib/uuf100-430: expected unsat: pass 1000/1000, fail 0 (total 4.54s, max 0.135s: uuf100-01.cnf)
bench/satlib/uf250-1065: expected sat: pass 100/100, fail 0 (total 68.15s, max 3.627s: uf250-011.cnf)
bench/satlib/uuf250-1065: expected unsat: pass 100/100, fail 0 (total 307.61s, max 8.129s: uuf250-087.cnf)
```

The slowest instance went from 16.5 s (VSIDS/Luby/reduceDB, `uuf250-046.cnf`) to 8.1 s.

### Remaining divergences

- **Search counts: none.** No instance differs in conflicts, decisions or propagations, with
  default options or with any of the option sets above, so no C++-side trace was needed.
- **Run time on the 250-variable sets (≈ 1.39×): hypothesis, not profiled.** The search is
  the same, so the gap is per-operation cost. Likely contributors are bounds-checked
  indexing in `propagate` and the clause arena (`Vec<u32>` words read through slices),
  `Option<CRef>` reasons and `Option<usize>` heap indices instead of MiniSat's packed
  sentinels, and taking each watch list out of its vector with `mem::take` in `propagate`.
  None of this has been measured.

## DRAT proofs

This change makes the solver certify its UNSAT answers. A [`ProofSink`](../src/proof.rs) set with
`Solver::set_proof` receives every change to the clause database that a DRAT checker
needs; `DratWriter` writes them, buffered, to any `std::io::Write`. The command line
exposes it as `--proof <path>` and `--proof-format text|binary` (default `text`). The
double-dash spelling keeps these options apart from MiniSat's single-dash ones, which are
parsed as before.

### Proof formats

- **Text**: one clause per line, DIMACS literals ending in `0`; deletions start with `d `.
- **Binary** (the format `drat-trim` detects automatically): `a` (0x61) for an addition or
  `d` (0x64) for a deletion, then each literal as `2 * var + sign` (1-based variable,
  `sign = 1` for a negative literal) in a little-endian base-128 varint (7 bits per byte,
  continuation bit 0x80), then a 0 byte.

### What is recorded

As in MiniSat's DRUP patch:

| event | where | written |
|---|---|---|
| learnt clause (after minimisation), units included | `search`, right after `analyze` | addition |
| clause removal: `reduce_db`, and `simplify`'s `remove_satisfied` on learnt and problem clauses | `remove_clause`, before the clause is marked deleted | deletion, with the literals the clause has at that moment |
| problem clause shortened by level-0 false literals in `add_clause` | `add_clause` | addition of the shortened clause, then deletion of the original (sorted, duplicates removed); if nothing is left, only the empty clause |
| clause satisfied at level 0 or tautological in `add_clause` | — | nothing |
| UNSAT: empty clause in `add_clause`, level-0 conflict in `add_clause`, `simplify` or `search` | `add_clause`, `simplify`, `solve` | the empty clause, exactly once |

Deletions are written while the clause's literals can still be read, so garbage collection
and `reloc_all`, which move clauses, never matter. Watch swaps reorder the literals inside a
clause, which does not change it as a clause. `reduce_db` never removes a locked (reason)
clause; `simplify` does remove satisfied clauses at level 0, some of which are reasons of
level-0 assignments (a debug assertion checks that a locked clause is only ever removed at
level 0). A checker sees those as deletions of pseudo-unit clauses, which `drat-trim`
ignores by default, as it does for MiniSat.

The sink only observes. `solve` flushes it on return; a write error is kept (the first
one) and returned by `Solver::flush_proof`, and the search goes on unchanged. The binary
prints the answer as usual, then reports the error and exits with code 1. Without a sink
the cost is a branch on an `Option` per learnt or removed clause.

### Setup

`scripts/check-drat.sh <dir> [-j N] [--binary]` copies each instance without SATLIB's `%`
trailer, solves it (a) without and (b) with a proof, requires the same answer, conflicts,
decisions and propagations from (a) and (b), runs `bench/drat-trim/drat-trim <cnf> <proof>`
on UNSAT answers (it must print `s VERIFIED` and exit 0), and deletes the proof. SAT
answers are checked against the CNF by the binary itself. Results go to
`bench/drat/<set>.tsv`. The runs below used `-j 8` on the same Apple M4 Pro, so their
wall times include contention between the 8 jobs. Times are the sums of per-process wall
times (process start-up and parsing included); drat-trim ran in its default backward mode.

```bash
scripts/check-drat.sh bench/satlib/uuf250-1065 -j 8
scripts/check-drat.sh bench/satlib/uuf100-430 -j 8 --binary
```

### Results

| set | format | instances | UNSAT | VERIFIED | (a) = (b) | solve (a) (s) | solve (b) (s) | drat-trim total (s) | drat-trim max (s) | proofs total | proof max |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| uuf50-218 | text | 1000 | 1000 | 1000 | 1000 | 3.56 | 3.73 | 22.66 | 0.03 | 1.4 MiB | 4.9 KiB |
| uuf50-218 | binary | 1000 | 1000 | 1000 | 1000 | 3.67 | 3.86 | 22.85 | 0.03 | 0.6 MiB | 1.8 KiB |
| uuf100-430 | text | 1000 | 1000 | 1000 | 1000 | 6.00 | 6.33 | 28.02 | 0.07 | 19.5 MiB | 52.1 KiB |
| uuf100-430 | binary | 1000 | 1000 | 1000 | 1000 | 5.28 | 5.53 | 24.55 | 0.07 | 8.9 MiB | 22.6 KiB |
| uuf250-1065 | text | 100 | 100 | 100 | 100 | 333.32 | 366.47 | 186.13 | 4.39 | 4.81 GiB | 128.9 MiB |
| uuf250-1065 | binary | 100 | 100 | 100 | 100 | 326.19 | 329.14 | 123.52 | 2.93 | 2.14 GiB | 57.6 MiB |
| aim (48 SAT / 24 UNSAT) | text | 72 | 24 | 24 | 72 | 0.29 | 0.31 | 0.55 | 0.03 | 0.1 MiB | 20.3 KiB |
| uf20-91 | text | 1000 | 0 | — | 1000 | 3.84 | 4.05 | — | — | 0.1 MiB | 0.2 KiB |
| uf50-218 | text | 1000 | 0 | — | 1000 | 3.66 | 3.77 | — | — | 0.5 MiB | 3.6 KiB |
| uf100-430 | text | 1000 | 0 | — | 1000 | 4.24 | 4.42 | — | — | 8.0 MiB | 45.6 KiB |
| uf250-1065 | text | 100 | 0 | — | 100 | 71.35 | 76.86 | — | — | 1.16 GiB | 61.8 MiB |
| flat200-479 | text | 100 | 0 | — | 100 | 1.16 | 1.21 | — | — | 6.9 MiB | 0.7 MiB |
| logistics, blocksworld, ais | text | 15 | 0 | — | 15 | 0.15 | 0.15 | — | — | 0.8 MiB | 0.5 MiB |

Every UNSAT proof is verified by drat-trim, in both formats, and no instance differs
between (a) and (b) in answer, conflicts, decisions or propagations. (SAT proofs are
partial — every lemma written up to the model — and are not checked.)

Run alone (`-j 1`) on uuf100-430, the solve time goes from 4.53 s without a proof to
4.68 s with a text proof (+3.3 %, mostly the extra file creation per process). With 8
parallel jobs on uuf250-1065 the text proof costs about +10 % solve time and the binary
one about +1 %; the binary proof is 2.2× smaller than the text one and drat-trim checks it
in two thirds of the time. drat-trim's verification time stays well below the solve time
(uuf250-1065: 124–186 s against about 330 s).

`scripts/compare-minisat.sh` after this change still reports identical conflicts,
decisions and propagations for all of uuf100-430 (1000/1000, 479688 conflicts) and
flat200-479 (100/100, 76719 conflicts), so the proof code did not change the search.

### Tests

`tests/drat.rs` checks proofs without drat-trim, with a small forward RUP checker in
`tests/common/rup.rs`: each added lemma must yield a conflict by unit propagation after
its negation is assigned, deletions are applied (a pseudo-unit deletion is ignored and
counted, as drat-trim does), and the empty clause must be derived. It reads both formats
and runs on hand-made instances covering each UNSAT path, on 400 random 3-SAT instances
at the threshold (default options, the aggressive `reduce_db`/GC options of `stress.rs`,
and random decisions with each `ccmin_mode` / `phase_saving` mode), and on SATLIB
uuf50-218 (all 1,000 and 200 of uuf100-430 in the ignored tests). Every run also compares
answer, statistics and model with and without a proof, and the text and binary proofs
step by step. When `bench/drat-trim/drat-trim` exists, 164 random proofs and the CLI's
proofs are also verified with it; otherwise those tests print that they were skipped.

## Profile-guided tuning

Before tuning, the solver matched C++ MiniSat 2.2.0 decision for decision but was about 1.4× slower on the
250-variable sets (uf250-1065: 48.6 s vs 67.5 s; uuf250-1065: 215.7 s vs 302.1 s). Since the
search is identical, the whole difference is the cost per operation. The tuning removes it
without changing the search: every change below keeps the order of floating-point
operations, comparisons, clause literals and watchers, and was checked against the C++
statistics on uuf100-430 and flat200-479 before it was kept.

### Method

- **Profiles**: macOS `/usr/bin/sample <pid> 60 1` (1 ms interval) over a whole run of
  uuf250-046 and uuf250-09 (two of the heaviest uuf250-1065 instances), for our binary
  (built with `CARGO_PROFILE_RELEASE_DEBUG=true` and, for the profile only,
  `#[inline(never)]` on `analyze`, `lit_redundant`, `var_bump_activity`, `cancel_until`,
  `pick_branch_lit`, `reduce_db`, `simplify`, `garbage_collect` and `search`, so that they
  show up as their own frames as in the C++ binary) and for the unmodified C++
  `core/minisat_release`. Counts are top-of-stack samples. The C++ binary inlines its heap
  into `analyze` and `cancelUntil`, so the heap and the VSIDS bump are grouped with
  `analyze` on both sides.
- **Timing**: a fixed subset of ten uuf250-1065 instances (01, 021, 031, 033, 034, 051,
  053, 079, 081, 092; 3.9–5.0 s each before tuning), run sequentially (never in parallel),
  each binary once per instance per round, the order of the binaries rotated on every
  instance so that the runs being compared are seconds apart; 3 rounds. Each run is
  wrapped in `/usr/bin/time -l`, which on Apple Silicon also reports the process's
  **cycles elapsed** and **instructions retired**. The machine was shared with other jobs
  during part of this work (load average up to 50), so the primary measure is cycles
  (insensitive to time slicing), with instructions as a deterministic second measure; the
  per-round ratio to a reference binary is reported as the median over the rounds. Every
  run's conflicts and propagations are compared between binaries (no mismatch in any run).
- **Noise**: two copies of the same binary differ by 0.3 % in median wall time; the
  per-round cycle ratio between two binaries varies by about ±1 % (±0.1 % for
  instructions). Wall time on an idle machine varies by 1–2 % per round. Changes below
  about 1 % in cycles are therefore not resolved individually.

### Profile before and after

Samples (1 ms) over whole runs; percentages are of the run's total. "Other" includes start-up,
parsing and a sampling artefact (`_dyld_start`, 200–320 samples on some Rust runs).

uuf250-046 (1,143,882 conflicts):

| function (group) | before tuning (Rust) | C++ | tuned (Rust) | C++ (same session) |
|---|---:|---:|---:|---:|
| `propagate` | 5192 (76.3 %) | 3608 (72.6 %) | 3663 (67.9 %) | 3487 (72.1 %) |
| `analyze` + VSIDS bump + heap | 801 (11.8 %) | 795 (16.0 %) | 902 (16.7 %) | 782 (16.2 %) |
| `lit_redundant` | 219 (3.2 %) | 238 (4.8 %) | 222 (4.1 %) | 247 (5.1 %) |
| `cancel_until` | 89 (1.3 %) | 102 (2.1 %) | 86 (1.6 %) | 102 (2.1 %) |
| `reduce_db` (sort, `locked`) | 99 (1.5 %) | 106 (2.1 %) | 94 (1.7 %) | 83 (1.7 %) |
| garbage collection (`reloc`) | 15 (0.2 %) | 56 (1.1 %) | 20 (0.4 %) | 60 (1.2 %) |
| `pick_branch_lit` | 9 (0.1 %) | 43 (0.9 %) | 14 (0.3 %) | 47 (1.0 %) |
| other | 382 (5.6 %) | 19 (0.4 %) | 390 (7.2 %) | 30 (0.6 %) |
| total | 6806 | 4967 | 5391 | 4838 |

uuf250-09 (1,129,424 conflicts):

| function (group) | before tuning (Rust) | C++ | tuned (Rust) | C++ (same session) |
|---|---:|---:|---:|---:|
| `propagate` | 5665 (77.1 %) | 4350 (73.0 %) | 3356 (70.8 %) | 3498 (73.0 %) |
| `analyze` + VSIDS bump + heap | 984 (13.4 %) | 942 (15.8 %) | 882 (18.6 %) | 751 (15.7 %) |
| `lit_redundant` | 228 (3.1 %) | 302 (5.1 %) | 225 (4.7 %) | 224 (4.7 %) |
| `cancel_until` | 117 (1.6 %) | 118 (2.0 %) | 77 (1.6 %) | 103 (2.2 %) |
| `reduce_db` (sort, `locked`) | 132 (1.8 %) | 97 (1.6 %) | 97 (2.0 %) | 69 (1.4 %) |
| garbage collection (`reloc`) | 25 (0.3 %) | 72 (1.2 %) | 28 (0.6 %) | 62 (1.3 %) |
| `pick_branch_lit` | 16 (0.2 %) | 57 (1.0 %) | 16 (0.3 %) | 50 (1.0 %) |
| other | 181 (2.5 %) | 20 (0.3 %) | 59 (1.2 %) | 33 (0.7 %) |
| total | 7348 | 5958 | 4740 | 4790 |

(The first C++ profile of uuf250-09 ran while the machine was busier; its sample total is
inflated, the shares are not.)

What the profile before tuning showed: everything outside `propagate` already cost the same as in
C++ (analyze group plus `lit_redundant`: 1020 samples against 1033 on uuf250-046), and
`propagate` alone accounted for the difference (+1584 of +1839 samples). The disassembly of
its inner loop showed why:

- each literal test `lit_value(l) == LBool::True` was a load plus two branches (on the sign,
  then on the value), because `LBool` was an enum without fixed discriminants and `!v` a
  `match`. C++ compares the `lbool` byte with the literal's sign bit;
- the loop reloaded `assigns`' pointer and length after every push to another watch list
  (the fields were reached through `&mut self`);
- bounds checks on `ws[i]`, `ws[j]`, on the clause header and slice, on `c[0]` and `c[1]`,
  on every `assigns[..]`, and on `level` / `reason` in the inlined `unchecked_enqueue`;
- `reason` was `Vec<Option<CRef>>`: an 8-byte store of a tag and the reference.

After tuning, `propagate` takes slightly *fewer* samples than C++'s and the analyze group
slightly more (the profile build's `#[inline(never)]` on `var_bump_activity` adds a call per
bumped variable there that the normal build inlines).

### Changes and their effect

Cumulative, in the order they were made. "Wall" is from an early run on a lightly loaded
machine; "cycles" and "instructions" are the median per-round ratios of the new binary to
the previous step on the ten-instance subset (negative = faster / fewer).

| step | change | wall | cycles | instructions |
|---|---|---:|---:|---:|
| B | `LBool` gets MiniSat's discriminants (`#[repr(u8)]`, `True = 0`, `False = 1`, `Undef = 2`) and the branch-free tests `is_true_for(l)` / `is_false_for(l)` (`assigns[v] as u8 == sign` / `== sign ^ 1`), used in `propagate` | −19.6 % | | |
| C | `propagate` destructures `self` into disjoint borrows of `ca`, `watches`, `assigns`, `level`, `reason`, `trail`, `qhead` and inlines `unchecked_enqueue` | | −1.3 % | +1.3 % |
| D | `reason: Vec<CRef>` with `CRef::UNDEF = u32::MAX` (MiniSat's `CRef_Undef`) instead of `Vec<Option<CRef>>` | | −0.5 % | −1.6 % |
| E | heap `indices: Vec<u32>` with an `ABSENT` sentinel instead of `Vec<Option<usize>>` | | +0.2 % | −0.3 % |
| F | `analyze` builds the learnt clause in a buffer that `search` hands back (`learnt_buf`), instead of a new `Vec` per conflict | | −3.9 % | −6.2 % |
| G0 | `propagate` splits the clause once with `split_at_mut(2)` and scans `c[2..]` with an iterator (one length check per clause instead of three, none in the scan) | | +0.9 % | −2.6 % |
| G1 | unsafe: clause lookup without bounds checks (`ClauseAllocator::lits_mut_unchecked`) | | −0.4 % | −4.4 % |
| G2 | unsafe: the watch-list read/write cursors without bounds checks (`put_watcher`, `get_unchecked(i)`); the tail copy after a conflict uses `copy_within` | | −1.9 % | −7.2 % |
| G3 | unsafe: `assigns` reads in `propagate` without bounds checks (`var_value`) | | −1.7 % | −7.7 % |
| H | `assigns`, `level`, `reason` taken as slices in `propagate` (pointer and length stay in registers) | | −1.3 % | +0.4 % |
| P | `Cargo.toml`: `[profile.release] codegen-units = 1`, `panic = "abort"` | | −2.3 % | −7.2 % |

Steps C–G3 together: −8.4 % cycles and −25.7 % instructions relative to step B.

`Cargo.toml` options, measured one at a time on top of step H (cycles / instructions vs
H): `codegen-units = 1` +1.0 % / −1.8 %; `lto = "fat"` +1.6 % / −0.5 %; `panic = "abort"`
−1.2 % / −3.8 %; `codegen-units = 1` + `panic = "abort"` −2.3 % / −7.2 %; all three
−0.5 % / −6.4 %. On the code before tuning, in wall time on a quiet machine: `codegen-units = 1`
−0.5 %, `lto = "fat"` −0.7 %, `panic = "abort"` −1.6 %, all three −3.7 %. Only
`codegen-units = 1` with `panic = "abort"` is kept. Tests are unaffected by `panic`
(cargo builds them with unwinding). `-C target-cpu=native` was not used (the C++ build
does not use `-march=native`) and not measured.

### What the unsafe code buys

The unsafe accesses are all in `Solver::propagate` and its helpers; each has a `// SAFETY:`
comment stating the invariant and a `debug_assert!` of the same condition, so the debug
test suite checks them.

| unsafe site | invariant | effect (step) |
|---|---|---|
| `ClauseAllocator::lits_mut_unchecked` (`clause.rs`), called once per inspected clause | the `CRef` comes from a watcher in a clean list, hence is a live clause of the arena (watchers of deleted clauses are dropped by `clean_all_watches` at the start of `propagate`; garbage collection relocates every kept watcher) | G1: −0.4 % cycles, −4.4 % instructions |
| `put_watcher` and `ws.get_unchecked(i)` (`solver.rs`) | `j <= i < ws.len()` throughout the watch-list loop | G2: −1.9 % cycles, −7.2 % instructions |
| `var_value` (`solver.rs`), four call sites in `propagate` | every literal in a clause or watcher has a declared variable (`add_clause` asserts it; learnt clauses are made of trail literals), so it indexes `assigns` | G3: −1.7 % cycles, −7.7 % instructions |

Ablation on the final code (same `Cargo.toml`, propagate with step G0's safe code instead
of G1–G3), ten-instance subset, 3 rounds on a quiet machine:

| binary | wall (s) | cycles (10⁹) | instructions (10⁹) |
|---|---:|---:|---:|
| before tuning | 46.77 | 179.6 | 267.0 |
| tuned, without the unsafe accesses | 34.33 | 131.2 | 217.3 |
| tuned | 33.41 | 128.1 | 190.0 |
| C++ MiniSat 2.2.0 | 33.36 | 128.0 | 171.3 |

The unsafe accesses are worth 2.7 % of wall time (2.4 % of cycles, 12.5 % of
instructions); the safe changes give the other 26 %.

### What did not help

- `lto = "fat"`: no gain on its own or on top of the other options (the crate is a single
  compilation unit for the hot code anyway); not kept.
- `codegen-units = 1` alone: within noise; it only pays together with `panic = "abort"`.
- Step E (4-byte heap indices) and step D (4-byte reasons): within noise on time, kept for
  the smaller memory footprint and because they follow MiniSat's representation.
- Step G0 (`split_at_mut`): fewer instructions but no measurable time change by itself;
  kept because G1 builds on it.
- Bounds checks outside `propagate` (`analyze`, `lit_redundant`, the heap) were left in
  place: that whole group already costs about what C++'s does, and making it unchecked
  could save at most a fraction of its 20 % share.

### Result: comparison with C++ MiniSat 2.2.0 after tuning

`scripts/compare-minisat.sh` on every set, after tuning (same machine, load average 4–8
from other jobs; single sequential runs, C++ and Rust alternating per instance, process
start-up and parsing included):

| set | instances | answer agreement | identical conflicts / decisions / propagations | conflicts (both) | time C++ (s) | time Rust (s) | Rust / C++ | before tuning Rust / C++ |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| uf20-91 | 1000 | 1000 | 1000 | 5691 | 3.222 | 3.305 | 1.026 | 0.996 |
| uf50-218 | 1000 | 1000 | 1000 | 29026 | 3.188 | 3.232 | 1.014 | 0.976 |
| uuf50-218 | 1000 | 1000 | 1000 | 63092 | 3.362 | 3.379 | 1.005 | 0.985 |
| uf100-430 | 1000 | 1000 | 1000 | 217308 | 3.758 | 3.911 | 1.041 | 1.022 |
| uuf100-430 | 1000 | 1000 | 1000 | 479688 | 4.383 | 4.492 | 1.025 | 1.067 |
| uf250-1065 | 100 | 100 | 100 | 11067356 | 50.165 | 50.252 | **1.002** | 1.382 |
| uuf250-1065 | 100 | 100 | 100 | 46917179 | 222.837 | 223.736 | **1.004** | 1.394 |
| flat200-479 (GCP) | 100 | 100 | 100 | 76719 | 0.966 | 0.953 | 0.986 | 1.071 |
| logistics (planning) | 4 | 4 | 4 | 653 | 0.020 | 0.023 | 1.129 | 1.182 |
| blocksworld (planning) | 7 | 7 | 7 | 2709 | 0.081 | 0.098 | 1.210 | 1.299 |
| ais (all-interval series) | 4 | 4 | 4 | 201 | 0.013 | 0.013 | 1.046 | 1.014 |
| aim (DIMACS) | 72 | 72 | 72 | 3523 | 0.243 | 0.250 | 1.026 | 1.023 |

With options, on uuf100-430 and flat200-479 (all instances identical in answer, conflicts,
decisions and propagations):

| set | options | conflicts (both) | time C++ (s) | time Rust (s) | Rust / C++ |
|---|---|---:|---:|---:|---:|
| uuf100-430 | `-ccmin-mode=1` | 479733 | 4.216 | 4.175 | 0.990 |
| uuf100-430 | `-phase-saving=1` | 473813 | 4.339 | 4.389 | 1.012 |
| uuf100-430 | `-rnd-freq=0.05 -rnd-seed=12345 -rnd-init` | 531654 | 4.403 | 4.459 | 1.013 |
| flat200-479 | `-ccmin-mode=1` | 64088 | 0.799 | 0.817 | 1.022 |
| flat200-479 | `-phase-saving=1` | 68149 | 0.848 | 0.873 | 1.030 |
| flat200-479 | `-rnd-freq=0.05 -rnd-seed=12345 -rnd-init` | 74084 | 0.892 | 0.938 | 1.051 |

On the two 250-variable sets together the ratio goes from 1.39 (before tuning) to **1.004**
(273.0 s C++, 274.0 s Rust): within the run-to-run noise, the Rust solver is now as fast as
the C++ one. The ten-instance subset agrees (wall 33.41 s vs 33.36 s, cycles 128.1 vs
128.0 × 10⁹). The Rust binary still executes about 11 % more instructions than the C++ one
on that subset (190.0 vs 171.3 × 10⁹), mostly the bounds checks left in `analyze`,
`lit_redundant` and the heap, but at the same number of cycles: the search is bound by
memory latency (watch lists and clause headers), not by instruction count.

The small sets take a few milliseconds per instance, so their totals measure process
start-up and parsing more than the search, and their ratios move by a few percent between
runs (uf20-91: 0.996 before tuning, 1.026 now, for the same search). The planning sets total
0.02–0.1 s.

DRAT proofs after tuning (`scripts/check-drat.sh`, 8 parallel jobs):

| set | format | UNSAT | VERIFIED | (a) = (b) | solve (a) (s) | solve (b) (s) | drat-trim total (s) | proofs total |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| uuf100-430 | text | 1000 | 1000 | 1000 | 4.42 | 4.92 | 24.64 | 19.5 MiB |
| uuf250-1065 | binary | 100 | 100 | 100 | 238.85 | 243.01 | 125.94 | 2.14 GiB |

The proofs have the same total and maximum sizes as before tuning (the search, hence the lemma
sequence, did not change); the uuf250-1065 solve time with 8 parallel jobs went from 326 s
to 239 s.

## Replaceable components

This change makes the decision heuristic, the restart policy and the learnt-clause reduction
policy type parameters of `Solver` and adds VMTF, Glucose restarts and LBD-based
reduction. The trait design, the comparison of all eight combinations on the SATLIB sets
and the check that the default combination still matches C++ MiniSat 2.2.0 instance by
instance (and runs within 1 % of the tuned solver: +0.7 % cycles on the ten-instance uuf250-1065
subset; Rust / C++ = 1.008 on uf250-1065 and 1.010 on uuf250-1065) are in
[components.md](components.md).
