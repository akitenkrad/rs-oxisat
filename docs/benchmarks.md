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
