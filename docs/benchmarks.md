# Benchmarks

## Phase 2: two-watched-literal propagation

Phase 2 replaced the internals of `Solver` with a clause arena, MiniSat 2.2-style
two-watched-literal (2WL) unit propagation and a trail with decision levels. The search
itself is still plain DPLL with the same branching as the reference solver
(`minisat_rs::reference`): lowest-index unassigned variable, `false` first, chronological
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

## Phase 3: CDCL

Phase 3 turned `Solver` into a conflict-driven clause-learning (CDCL) solver: every
conflict is analysed into a first-UIP learnt clause (a port of MiniSat 2.2's
`Solver::analyze` without clause minimisation), the solver backjumps to the clause's
asserting level, and the learnt clause is stored and propagates its asserting literal.
Branching is unchanged (lowest-index unassigned variable, `false` first). There is no
VSIDS, no restart, no phase saving, no clause minimisation and no learnt-clause deletion
yet; every learnt clause is kept until the solver is dropped.

Because learning changes the search tree, `propagation_bench` no longer checks that
`Solver` and the reference explore the same tree; it checks verdicts and models only.
The phase-2 section above describes the benchmark as it was at that phase.

### Setup

Same machine and compiler as phase 2 (Apple M4 Pro, `rustc 1.99.0 (b940084d7 2026-09-28)`).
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

### uf50-218 and uuf50-218: phase-2 DPLL vs phase-3 CDCL

The DPLL rows are the phase-2 `Solver` (2WL) numbers recorded above.

| set | solver | total time (ms) | decisions | conflicts | propagations |
|---|---|---:|---:|---:|---:|
| uf50-218 | phase 2 DPLL | 140.4 | 185569 | 175786 | 2007244 |
| uf50-218 | phase 3 CDCL | 90.4 | 70783 | 46665 | 701458 |
| uuf50-218 | phase 2 DPLL | 331.3 | 478905 | 479905 | 5306366 |
| uuf50-218 | phase 3 CDCL | 192.9 | 145076 | 116403 | 1620160 |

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
