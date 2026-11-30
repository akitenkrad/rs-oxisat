**English** | [日本語](components.ja.md)

# Replaceable components

The MiniSat 2.2 core reproduction matches the MiniSat 2.2.0 core solver: on every SATLIB set checked, the
conflict, decision and propagation counts equal those of the C++ binary, at the same
speed. Replaceable components turn that solver into a platform for experiments: the decision
heuristic, the restart policy and the learnt-clause reduction policy are now type
parameters of `Solver`, and each has a new implementation next to MiniSat's.

```rust
pub struct Solver<B: BranchHeuristic = Vsids, R: RestartPolicy = Luby, D: ReductionPolicy = ActivityReduction> { .. }
```

| role | trait | MiniSat 2.2 (default) | new |
|---|---|---|---|
| decision heuristic | `BranchHeuristic` (`src/branch.rs`) | `Vsids` | `Vmtf` |
| restart policy | `RestartPolicy` (`src/restart.rs`) | `Luby` (also MiniSat's geometric restarts with `luby_restart = false`) | `Glucose` |
| learnt-clause reduction | `ReductionPolicy` (`src/reduction.rs`) | `ActivityReduction` | `LbdReduction` |

## Usage

Library:

```rust
use oxisat::{Glucose, LbdReduction, Solver, SolverOptions, Vmtf, Vsids};

let mut minisat = Solver::new();                       // Solver<Vsids, Luby, ActivityReduction>
let mut glucose_like = Solver::<Vsids, Glucose, LbdReduction>::with_components(SolverOptions::default());
let mut vmtf = Solver::<Vmtf, Glucose, LbdReduction>::with_components(SolverOptions::default());
```

`Solver::new()` and `Solver::with_options()` are defined on the default type only (as
`HashMap::new` is), so existing code that names `Solver` without parameters keeps
compiling and keeps MiniSat's search. Every other method is available for every
combination. The constants of the new components are fields of `SolverOptions`
(`glucose_k`, `glucose_r`, `glucose_lbd_queue`, `glucose_trail_queue`,
`glucose_blocking_min`, `reduce_first`, `reduce_inc`); the default components ignore
them.

Command line (MiniSat option syntax):

```text
-branch=vsids|vmtf        decision heuristic       (default: vsids)
-restart=luby|glucose     restart policy           (default: luby)
-reduce=activity|lbd      learnt-clause reduction  (default: activity)
-glucose-k=<double>       Glucose restart factor K (default: 0.8)
-glucose-r=<double>       Glucose blocking factor R (default: 1.4)
-reduce-first=<int>       LBD reduction: conflicts before the first reduction (default: 2000)
-reduce-inc=<int>         LBD reduction: growth of the interval (default: 300)
```

`main.rs` matches the three choices and calls `run_with::<B, R, D>` for the
combination, so each of the eight combinations is a separate monomorphised solver.
The binary prints the combination as `c components: vsids luby activity`.

## Design

The components are statically dispatched: no `dyn`, no function pointers. The calls
sit on the hottest paths outside `propagate` (a variable bump per seen literal in
`analyze`, a heap or queue update per unassigned variable in `cancel_until`), and with
generics they compile to the same code as the tuned monomorphic solver (the solver
before components became replaceable) for the default combination. `propagate` does not call any component.

What the solver keeps for itself: the trail, levels and reasons, the clause arena and
watch lists, conflict analysis and minimisation, the saved phases (`polarity`, phase
saving in `cancel_until`), the `decision` flags, MiniSat's random generator (`drand`),
`simplify`, garbage collection, and the DRAT proof. A component never removes a clause
itself: `reduce_db` asks the policy which clauses to remove and removes them through
`remove_clause`, which writes the deletion to the proof.

### `BranchHeuristic`

| method | called from | when |
|---|---|---|
| `from_options(&opts)` | `Solver::with_components` | construction |
| `new_var(v, decision, &mut seed)` | `Solver::new_var` | a variable is created |
| `bump(v)` | `Solver::analyze` | a variable above level 0 is newly marked `seen` (conflict clause and every reason walked; not minimisation) |
| `conflict_done(&assigns)` | `Solver::search` | once per conflict, after the learnt clause is stored and its asserting literal enqueued |
| `unassign(v, &decision)` | `Solver::cancel_until` | a variable is unassigned (trail order, last first) |
| `pick(PickContext)` | `Solver::pick_branch_lit` | the next decision variable; `None` if every decision variable is assigned |
| `rebuild(&assigns, &decision)` | `Solver::simplify` | after satisfied clauses are removed at level 0 (MiniSat's `rebuildOrderHeap`) |
| `reset(&assigns, &decision, &mut seed)` | `Solver::reset_heuristic` | the user asks to forget the scores, at level 0: return to the state of a new solver (as `from_options`, `new_var` for every variable, then `rebuild`). Not in MiniSat. Has a default implementation that does nothing, so existing implementations keep compiling; `Vsids` and `Vmtf` override it |

`PickContext` lends the heuristic the assignment, the decision flags, the random
generator, `random_var_freq` and the `rnd_decisions` counter. The solver chooses the
polarity after `pick` returns (saved phase, or `drand` with `rnd_pol`). With `Vsids`
the calls to `drand` are therefore in MiniSat's order: one per `pick`, one more inside
`irand` when a random pick is tried, then one for the polarity; `rnd_init_act` draws
from the same generator in `new_var`.

### `RestartPolicy`

| method | called from | when |
|---|---|---|
| `solve_start()` | `Solver::solve` | start of every `solve` |
| `search_start()` | `Solver::solve` | before each call of `search` |
| `on_conflict(lbd, trail_len, conflicts)` | `Solver::search` | once per conflict above level 0, after the learnt clause is stored; `trail_len` is the trail length at the conflict (before backjumping) |
| `should_restart()` | `Solver::search` | after each propagation without conflict, before `simplify`, reduction and the next decision |
| `on_restart()` | `Solver::solve` | after `search` returned for a restart |

`const NEEDS_LBD: bool` says whether `on_conflict` needs the LBD of the learnt clause.
`Luby` keeps MiniSat's arithmetic: `search_start` computes the budget
`(luby(restart_inc, curr_restarts) * restart_first) as i32`, `on_conflict` counts
conflicts in this `search` (saturating), `should_restart` is
`budget >= 0 && conflict_c >= budget`, `on_restart` advances `curr_restarts`, which
`solve_start` resets. This is MiniSat's `search(nof_conflicts)` loop moved into a struct.

### `ReductionPolicy`

| method | called from | when |
|---|---|---|
| `solve_start(num_clauses)` | `Solver::solve` | start of every `solve` |
| `on_learnt(ca, learnts, cr)` | `Solver::search` | a learnt clause (size ≥ 2) was stored and attached |
| `on_clause_used(ca, learnts, cr)` | `Solver::analyze` | a learnt clause takes part in conflict analysis, before its literals are scanned |
| `conflict_done()` | `Solver::search` | once per conflict |
| `should_reduce(num_learnts, n_assigns, conflicts)` | `Solver::search` | before each decision |
| `begin_reduce`, `lt`, `removable` | `Solver::reduce_db` | during a reduction |

`reduce_db` is shared: `begin_reduce`, then MiniSat's `sort` (`src/sort.rs`) with the
policy's `lt`, then every clause `i` of `n` in sorted order is removed if
`removable(ca, cr, i, n)` holds and it is not locked. `ActivityReduction` holds
MiniSat's clause activity (`cla_inc`, `claBumpActivity`, `claDecayActivity`),
`max_learnts` and the `learntsize_adjust` schedule; its `lt` is `reduceDB_lt` and
`removable` is `size > 2 && (i < n / 2 || activity < cla_inc / n)`.

`const STORES_LBD: bool` makes the solver store the LBD of each learnt clause in the
arena and update it during analysis (below).

### LBD

The LBD of a clause is the number of distinct decision levels among its literals
(Glucose's `computeLBD`, a stamp per level; level 0 counts as a level). The solver
computes it for a new learnt clause right after `analyze`, while the levels are
those of the conflict, when `R::NEEDS_LBD || D::STORES_LBD`. Both are associated
constants, so for the default combination the computation and the per-level stamp
array are compiled out (the stamp array is not even allocated).

Storage: with `D::STORES_LBD` a learnt clause is allocated with
`ClauseAllocator::alloc_with_lbd`, which appends a second extra word after the activity
word and sets header bit 2 (`has_lbd`, one of the two bits MiniSat reserves for `mark`).
Garbage collection copies the word. Other clauses, and every clause of the default
combination, keep the layout of the solver before this change (header, literals, activity for learnt clauses),
so the default memory footprint is unchanged and `MAX_CLAUSE_SIZE` stays at
2^26 − 1 literals. The cost of the word is paid only by the LBD-based reduction.

Update: when a learnt clause with stored LBD > 2 takes part in conflict analysis, its
LBD is recomputed and kept if smaller. Glucose keeps the new value only if it is
smaller by at least 2 (`nblevels + 1 < lbd`); here any decrease is kept.

### `Glucose` restarts

Glucose 2.1 / 3.0's dynamic restarts (Audemard and Simon, IJCAI 2009 and CP 2012):

- the LBDs of the last 50 learnt clauses (`glucose_lbd_queue`) are kept in a bounded
  queue, and the sum and count of all LBDs since the solver was created;
- **restart** when the queue is full and its mean × K (`glucose_k`, 0.8) exceeds the
  mean of all LBDs; the queue is emptied on a restart;
- **blocking**: at every conflict the trail length is pushed into a queue of the last
  5000 (`glucose_trail_queue`); after more than 10000 conflicts
  (`glucose_blocking_min`), if the LBD queue is full and the trail is longer than
  R (`glucose_r`, 1.4) × the mean of that queue, the LBD queue is emptied, which delays
  the next restart by at least 50 conflicts.

Differences from the C++ code: the means are `f64` (Glucose's `bqueue::getavg`
truncates to an integer), and Glucose 3.0's `var_decay` ramp from 0.8 to 0.95 is not
part of the restart policy (VSIDS keeps `var_decay = 0.95`).

### `LbdReduction`

Glucose's clause-database reduction:

- **when**: first after 2000 conflicts (`reduce_first`), then each interval is 300
  conflicts longer than the previous one (`reduce_inc`): reductions at 2000, 4300,
  6900, ... conflicts, checked before decisions, so a reduction happens at the first
  decision at or after the scheduled count. (Glucose's source computes the schedule as
  `conflicts >= curRestart * nbclausesbeforereduce`, which spaces the reductions
  slightly differently.)
- **order**: binary clauses last; the rest by decreasing LBD, ties by increasing
  activity (Glucose's `reduceDB_lt`; equivalently ascending LBD from the back);
- **removed**: clauses in the first half with LBD > 2. Glue clauses (LBD ≤ 2, which
  includes every binary clause) and locked clauses are kept.

Clause activities are maintained as in MiniSat (bump on learning and use, decay per
conflict) for the tie break. Glucose's further rules (protecting a clause whose LBD
just dropped, `specialIncReduceDB` when the median LBD is small) are not included.

### `Vmtf`

Variable move-to-front as evaluated by Biere and Fröhlich ("Evaluating CDCL Variable
Scoring Schemes", SAT 2015) and used in CaDiCaL: the variables form a doubly linked
queue ordered by an enqueue stamp; a bumped variable moves to the back with a fresh
stamp; a `search` cursor marks a position behind which every variable is assigned, so
`pick` walks from the cursor towards the front to the first unassigned decision
variable.

- `bump` records the variable (the same variables VSIDS bumps: every variable seen in
  the analysis above level 0); `conflict_done` moves them to the back sorted by their
  old stamps, so their relative order is kept, and moves the cursor onto any that is
  unassigned;
- `unassign(v)` moves the cursor to `v` if `v` is more recent;
- new variables are enqueued at the back (the last created is picked first, as in
  CaDiCaL);
- `random_var_freq` picks a uniformly random variable index with that probability;
- `rebuild` unlinks the variables fixed at level 0 and resets the cursor.

## Default configuration: unchanged search and speed

The default combination (`Vsids`, `Luby`, `ActivityReduction`) must search exactly as
the tuned monomorphic solver, hence as C++ MiniSat 2.2.0, and run at the same speed.

**Search.** `scripts/compare-minisat.sh` on every set after this change: answers,
conflicts, decisions and propagations equal the C++ core solver's on every instance.

| set | instances | identical answers / conflicts / decisions / propagations | time C++ (s) | time Rust (s) | Rust / C++ |
|---|---:|---:|---:|---:|---:|
| uf20-91 | 1000 | 1000 | 3.732 | 3.683 | 0.987 |
| uf50-218 | 1000 | 1000 | 4.171 | 4.379 | 1.050 |
| uuf50-218 | 1000 | 1000 | 4.061 | 4.064 | 1.001 |
| uf100-430 | 1000 | 1000 | 4.313 | 4.228 | 0.980 |
| uuf100-430 | 1000 | 1000 | 5.010 | 4.943 | 0.987 |
| flat200-479 | 100 | 100 | 1.009 | 1.041 | 1.032 |
| logistics | 4 | 4 | 0.021 | 0.025 | 1.195 |
| blocksworld | 7 | 7 | 0.086 | 0.102 | 1.184 |
| ais | 4 | 4 | 0.018 | 0.019 | 1.023 |
| aim | 72 | 72 | 0.294 | 0.293 | 0.994 |
| uf250-1065 | 100 | 100 | 49.090 | 49.493 | **1.008** |
| uuf250-1065 | 100 | 100 | 220.016 | 222.308 | **1.010** |

With options (all instances identical in answer, conflicts, decisions and propagations):

| set | options | time C++ (s) | time Rust (s) | Rust / C++ |
|---|---|---:|---:|---:|
| uuf100-430 | `-ccmin-mode=1` | 5.077 | 5.013 | 0.988 |
| uuf100-430 | `-phase-saving=1` | 5.365 | 5.166 | 0.963 |
| uuf100-430 | `-rnd-freq=0.05 -rnd-seed=12345 -rnd-init` | 5.278 | 5.191 | 0.984 |
| flat200-479 | `-ccmin-mode=1` | 0.879 | 0.918 | 1.045 |
| flat200-479 | `-phase-saving=1` | 0.953 | 1.001 | 1.050 |
| flat200-479 | `-rnd-freq=0.05 -rnd-seed=12345 -rnd-init` | 0.996 | 1.020 | 1.023 |

The sets below 0.1 s per instance mostly measure process start-up and parsing; their
ratios move by a few percent between runs (as measured in the profile-guided tuning
section of [benchmarks.md](benchmarks.md)).

**Speed against the tuned monomorphic solver.** The binary before this change (built
from commit `e50c643`) and the binary after it on the ten-instance uuf250-1065 subset
used in the profile-guided tuning section of [benchmarks.md](benchmarks.md) (01, 021, 031, 033, 034, 051, 053, 079, 081, 092), sequentially, the order of the two
binaries alternating per instance, 3 rounds, each run under `/usr/bin/time -l`:

| measure | before (per round) | after (per round) | median ratio after / before |
|---|---|---|---:|
| wall (s) | 32.36, 32.34, 32.53 | 32.66, 32.68, 32.57 | 1.009 |
| cycles (10⁹) | 127.47, 127.42, 127.49 | 128.33, 128.39, 127.96 | **1.007** |
| instructions (10⁹) | 189.73, 189.71, 189.76 | 195.23, 195.22, 195.22 | 1.029 |

Conflicts were identical in every run. Two changes were needed to get there. The first
version passed `decision[v]` (a bounds-checked load) to `unassign` for every unassigned
variable, where MiniSat's `insertVarOrder` reads it only if the variable is not in the
heap; passing the slice instead restored the short circuit. And with eight solver
instantiations in the binary, the inliner stopped inlining `Heap::decrease`,
`Heap::remove_min`, `Vsids::bump` and `Vsids::pick` into the default solver; they are now
marked `#[inline]` / `#[inline(always)]`. Before these two changes the subset ratio was
+0.9 % cycles and +5.2 % instructions; after them +0.7 % cycles and +2.9 %
instructions, about the per-round noise of cycle ratios (±1 %) measured in the profile-guided tuning
section of [benchmarks.md](benchmarks.md).

## Comparison of the combinations

`scripts/compare-components.sh <set> -j 4 -branch=.. -restart=.. -reduce=..` for each of
the eight combinations on each set, with the default constants; the script writes per-instance TSVs under
`bench/components/`. Every
answer was checked: against the C++ answers in `bench/compare/<set>.tsv`, and every SAT
model against the CNF by the binary itself. No answer differed and no run failed or
timed out (`TIMEOUT=600`). Times are wall-clock sums with 4 instances in parallel on a
14-core machine shared with other jobs, including process start-up and parsing; they
are single runs, so differences of a few percent are noise. "×default" is the ratio to
the default combination (first row of each set) in the same batch.

### Main sets

| set | branch | restart | reduce | solved | conflicts | ×default | decisions | ×default | restarts | reductions | time (s) | ×default |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| uf250-1065 | vsids | luby | activity **(default)** | 100/100 | 11,067,356 | 1.00 | 13,440,333 | 1.00 | 28,028 | 16,772 | 51.28 | 1.00 |
| uf250-1065 | vsids | luby | lbd | 100/100 | 5,714,112 | 0.52 | 6,844,385 | 0.51 | 16,614 | 1,223 | 57.02 | 1.11 |
| uf250-1065 | vsids | glucose | activity | 100/100 | 7,714,782 | 0.70 | 9,190,744 | 0.68 | 5,260 | 12,822 | 35.38 | 0.69 |
| uf250-1065 | vsids | glucose | lbd | 100/100 | 4,978,325 | 0.45 | 5,846,224 | 0.43 | 3,216 | 1,126 | 45.82 | 0.89 |
| uf250-1065 | vmtf | luby | activity | 100/100 | 12,184,826 | 1.10 | 15,462,634 | 1.15 | 30,323 | 17,532 | 67.89 | 1.32 |
| uf250-1065 | vmtf | luby | lbd | 100/100 | 9,643,666 | 0.87 | 11,843,710 | 0.88 | 25,550 | 1,576 | 137.90 | 2.69 |
| uf250-1065 | vmtf | glucose | activity | 100/100 | 25,307,504 | 2.29 | 31,295,487 | 2.33 | 22,406 | 29,665 | 135.48 | 2.64 |
| uf250-1065 | vmtf | glucose | lbd | 100/100 | 12,216,567 | 1.10 | 14,627,075 | 1.09 | 10,027 | 1,941 | 163.13 | 3.18 |
| uuf250-1065 | vsids | luby | activity **(default)** | 100/100 | 46,917,179 | 1.00 | 56,486,406 | 1.00 | 100,662 | 55,368 | 228.67 | 1.00 |
| uuf250-1065 | vsids | luby | lbd | 100/100 | 13,385,516 | 0.29 | 15,833,949 | 0.28 | 35,514 | 2,307 | 148.55 | 0.65 |
| uuf250-1065 | vsids | glucose | activity | 100/100 | 20,641,964 | 0.44 | 24,523,436 | 0.43 | 13,476 | 28,657 | 97.67 | 0.43 |
| uuf250-1065 | vsids | glucose | lbd | 100/100 | 10,554,139 | 0.22 | 12,313,999 | 0.22 | 6,407 | 2,003 | 108.86 | 0.48 |
| uuf250-1065 | vmtf | luby | activity | 100/100 | 177,824,219 | 3.79 | 221,511,038 | 3.92 | 324,183 | 155,238 | 985.38 | 4.31 |
| uuf250-1065 | vmtf | luby | lbd | 100/100 | 53,972,982 | 1.15 | 64,387,586 | 1.14 | 115,215 | 5,190 | 1017.77 | 4.45 |
| uuf250-1065 | vmtf | glucose | activity | 100/100 | 157,641,856 | 3.36 | 194,255,030 | 3.44 | 129,716 | 136,121 | 891.80 | 3.90 |
| uuf250-1065 | vmtf | glucose | lbd | 100/100 | 33,883,568 | 0.72 | 40,102,115 | 0.71 | 26,748 | 3,970 | 529.06 | 2.31 |
| flat200-479 | vsids | luby | activity **(default)** | 100/100 | 76,719 | 1.00 | 104,452 | 1.00 | 473 | 32 | 1.47 | 1.00 |
| flat200-479 | vsids | luby | lbd | 100/100 | 70,470 | 0.92 | 96,855 | 0.93 | 444 | 5 | 1.45 | 0.99 |
| flat200-479 | vsids | glucose | activity | 100/100 | 102,340 | 1.33 | 129,081 | 1.24 | 175 | 60 | 1.70 | 1.16 |
| flat200-479 | vsids | glucose | lbd | 100/100 | 101,595 | 1.32 | 128,122 | 1.23 | 170 | 13 | 1.74 | 1.19 |
| flat200-479 | vmtf | luby | activity | 100/100 | 77,234 | 1.01 | 115,274 | 1.10 | 459 | 38 | 1.42 | 0.97 |
| flat200-479 | vmtf | luby | lbd | 100/100 | 77,508 | 1.01 | 115,705 | 1.11 | 467 | 10 | 1.54 | 1.05 |
| flat200-479 | vmtf | glucose | activity | 100/100 | 112,882 | 1.47 | 156,085 | 1.49 | 196 | 66 | 1.80 | 1.23 |
| flat200-479 | vmtf | glucose | lbd | 100/100 | 122,719 | 1.60 | 168,711 | 1.62 | 222 | 17 | 1.97 | 1.35 |
| aim | vsids | luby | activity **(default)** | 72/72 | 3,523 | 1.00 | 13,773 | 1.00 | 10 | 1 | 0.84 | 1.00 |
| aim | vsids | luby | lbd | 72/72 | 3,428 | 0.97 | 13,614 | 0.99 | 9 | 0 | 0.74 | 0.88 |
| aim | vsids | glucose | activity | 72/72 | 3,355 | 0.95 | 13,306 | 0.97 | 0 | 2 | 0.74 | 0.87 |
| aim | vsids | glucose | lbd | 72/72 | 3,355 | 0.95 | 13,307 | 0.97 | 0 | 0 | 0.77 | 0.91 |
| aim | vmtf | luby | activity | 72/72 | 3,300 | 0.94 | 12,554 | 0.91 | 8 | 0 | 0.76 | 0.91 |
| aim | vmtf | luby | lbd | 72/72 | 3,300 | 0.94 | 12,554 | 0.91 | 8 | 0 | 0.75 | 0.90 |
| aim | vmtf | glucose | activity | 72/72 | 2,937 | 0.83 | 12,012 | 0.87 | 0 | 0 | 0.78 | 0.93 |
| aim | vmtf | glucose | lbd | 72/72 | 2,937 | 0.83 | 12,012 | 0.87 | 0 | 0 | 0.74 | 0.88 |
| logistics | vsids | luby | activity **(default)** | 4/4 | 653 | 1.00 | 6,225 | 1.00 | 4 | 0 | 0.50 | 1.00 |
| logistics | vsids | luby | lbd | 4/4 | 653 | 1.00 | 6,225 | 1.00 | 4 | 0 | 0.53 | 1.06 |
| logistics | vsids | glucose | activity | 4/4 | 743 | 1.14 | 6,477 | 1.04 | 0 | 0 | 0.51 | 1.02 |
| logistics | vsids | glucose | lbd | 4/4 | 743 | 1.14 | 6,477 | 1.04 | 0 | 0 | 0.51 | 1.01 |
| logistics | vmtf | luby | activity | 4/4 | 1,282 | 1.96 | 7,785 | 1.25 | 9 | 0 | 0.51 | 1.03 |
| logistics | vmtf | luby | lbd | 4/4 | 1,282 | 1.96 | 7,785 | 1.25 | 9 | 0 | 0.49 | 0.98 |
| logistics | vmtf | glucose | activity | 4/4 | 813 | 1.25 | 5,684 | 0.91 | 2 | 0 | 0.53 | 1.05 |
| logistics | vmtf | glucose | lbd | 4/4 | 813 | 1.25 | 5,684 | 0.91 | 2 | 0 | 0.53 | 1.06 |
| blocksworld | vsids | luby | activity **(default)** | 7/7 | 2,709 | 1.00 | 5,986 | 1.00 | 15 | 0 | 0.56 | 1.00 |
| blocksworld | vsids | luby | lbd | 7/7 | 2,709 | 1.00 | 5,986 | 1.00 | 15 | 0 | 0.56 | 1.01 |
| blocksworld | vsids | glucose | activity | 7/7 | 5,132 | 1.89 | 10,083 | 1.68 | 19 | 0 | 0.61 | 1.09 |
| blocksworld | vsids | glucose | lbd | 7/7 | 4,779 | 1.76 | 9,537 | 1.59 | 22 | 1 | 0.60 | 1.07 |
| blocksworld | vmtf | luby | activity | 7/7 | 2,624 | 0.97 | 6,321 | 1.06 | 17 | 0 | 0.57 | 1.01 |
| blocksworld | vmtf | luby | lbd | 7/7 | 2,624 | 0.97 | 6,321 | 1.06 | 17 | 0 | 0.54 | 0.97 |
| blocksworld | vmtf | glucose | activity | 7/7 | 3,426 | 1.26 | 7,255 | 1.21 | 22 | 0 | 0.60 | 1.06 |
| blocksworld | vmtf | glucose | lbd | 7/7 | 4,203 | 1.55 | 8,735 | 1.46 | 34 | 1 | 0.59 | 1.06 |
| ais | vsids | luby | activity **(default)** | 4/4 | 201 | 1.00 | 590 | 1.00 | 0 | 0 | 0.49 | 1.00 |
| ais | vsids | luby | lbd | 4/4 | 201 | 1.00 | 590 | 1.00 | 0 | 0 | 0.52 | 1.07 |
| ais | vsids | glucose | activity | 4/4 | 201 | 1.00 | 590 | 1.00 | 0 | 0 | 0.51 | 1.04 |
| ais | vsids | glucose | lbd | 4/4 | 201 | 1.00 | 590 | 1.00 | 0 | 0 | 0.47 | 0.97 |
| ais | vmtf | luby | activity | 4/4 | 181 | 0.90 | 669 | 1.13 | 0 | 0 | 0.50 | 1.02 |
| ais | vmtf | luby | lbd | 4/4 | 181 | 0.90 | 669 | 1.13 | 0 | 0 | 0.50 | 1.02 |
| ais | vmtf | glucose | activity | 4/4 | 181 | 0.90 | 669 | 1.13 | 0 | 0 | 0.48 | 0.99 |
| ais | vmtf | glucose | lbd | 4/4 | 181 | 0.90 | 669 | 1.13 | 0 | 0 | 0.51 | 1.06 |

### Small random sets (reference)

These instances need a few dozen to a few hundred conflicts; the policies hardly come
into play (the first Glucose restart needs 50 conflicts, the first LBD reduction 2000),
and the times are dominated by start-up.

| set | branch | restart | reduce | solved | conflicts | ×default | decisions | ×default | restarts | reductions | time (s) | ×default |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| uf20-91 | vsids | luby | activity **(default)** | 1000/1000 | 5,691 | 1.00 | 11,683 | 1.00 | 0 | 0 | 4.14 | 1.00 |
| uf20-91 | vsids | luby | lbd | 1000/1000 | 5,691 | 1.00 | 11,683 | 1.00 | 0 | 0 | 4.37 | 1.05 |
| uf20-91 | vsids | glucose | activity | 1000/1000 | 5,691 | 1.00 | 11,683 | 1.00 | 0 | 0 | 4.37 | 1.06 |
| uf20-91 | vsids | glucose | lbd | 1000/1000 | 5,691 | 1.00 | 11,683 | 1.00 | 0 | 0 | 4.42 | 1.07 |
| uf20-91 | vmtf | luby | activity | 1000/1000 | 5,786 | 1.02 | 11,919 | 1.02 | 0 | 0 | 4.52 | 1.09 |
| uf20-91 | vmtf | luby | lbd | 1000/1000 | 5,786 | 1.02 | 11,919 | 1.02 | 0 | 0 | 4.25 | 1.03 |
| uf20-91 | vmtf | glucose | activity | 1000/1000 | 5,786 | 1.02 | 11,919 | 1.02 | 0 | 0 | 4.39 | 1.06 |
| uf20-91 | vmtf | glucose | lbd | 1000/1000 | 5,786 | 1.02 | 11,919 | 1.02 | 0 | 0 | 5.11 | 1.23 |
| uf50-218 | vsids | luby | activity **(default)** | 1000/1000 | 29,026 | 1.00 | 44,177 | 1.00 | 3 | 7 | 4.16 | 1.00 |
| uf50-218 | vsids | luby | lbd | 1000/1000 | 29,013 | 1.00 | 44,145 | 1.00 | 2 | 0 | 4.58 | 1.10 |
| uf50-218 | vsids | glucose | activity | 1000/1000 | 29,033 | 1.00 | 44,171 | 1.00 | 0 | 7 | 4.58 | 1.10 |
| uf50-218 | vsids | glucose | lbd | 1000/1000 | 29,013 | 1.00 | 44,142 | 1.00 | 0 | 0 | 4.63 | 1.11 |
| uf50-218 | vmtf | luby | activity | 1000/1000 | 31,756 | 1.09 | 47,349 | 1.07 | 12 | 9 | 4.26 | 1.02 |
| uf50-218 | vmtf | luby | lbd | 1000/1000 | 31,761 | 1.09 | 47,353 | 1.07 | 12 | 0 | 4.45 | 1.07 |
| uf50-218 | vmtf | glucose | activity | 1000/1000 | 31,735 | 1.09 | 47,305 | 1.07 | 0 | 8 | 4.38 | 1.05 |
| uf50-218 | vmtf | glucose | lbd | 1000/1000 | 31,739 | 1.09 | 47,309 | 1.07 | 0 | 0 | 4.52 | 1.09 |
| uuf50-218 | vsids | luby | activity **(default)** | 1000/1000 | 63,092 | 1.00 | 71,546 | 1.00 | 29 | 14 | 4.46 | 1.00 |
| uuf50-218 | vsids | luby | lbd | 1000/1000 | 63,065 | 1.00 | 71,510 | 1.00 | 28 | 0 | 4.55 | 1.02 |
| uuf50-218 | vsids | glucose | activity | 1000/1000 | 63,097 | 1.00 | 71,521 | 1.00 | 0 | 14 | 4.52 | 1.01 |
| uuf50-218 | vsids | glucose | lbd | 1000/1000 | 63,069 | 1.00 | 71,481 | 1.00 | 0 | 0 | 4.46 | 1.00 |
| uuf50-218 | vmtf | luby | activity | 1000/1000 | 69,558 | 1.10 | 79,450 | 1.11 | 67 | 26 | 4.48 | 1.00 |
| uuf50-218 | vmtf | luby | lbd | 1000/1000 | 69,464 | 1.10 | 79,328 | 1.11 | 67 | 0 | 4.38 | 0.98 |
| uuf50-218 | vmtf | glucose | activity | 1000/1000 | 69,543 | 1.10 | 79,350 | 1.11 | 0 | 25 | 4.37 | 0.98 |
| uuf50-218 | vmtf | glucose | lbd | 1000/1000 | 69,493 | 1.10 | 79,289 | 1.11 | 0 | 0 | 4.38 | 0.98 |
| uf100-430 | vsids | luby | activity **(default)** | 1000/1000 | 217,308 | 1.00 | 280,561 | 1.00 | 1,411 | 1,042 | 4.67 | 1.00 |
| uf100-430 | vsids | luby | lbd | 1000/1000 | 216,344 | 1.00 | 279,125 | 0.99 | 1,395 | 0 | 4.64 | 1.00 |
| uf100-430 | vsids | glucose | activity | 1000/1000 | 233,468 | 1.07 | 291,568 | 1.04 | 13 | 1,131 | 4.81 | 1.03 |
| uf100-430 | vsids | glucose | lbd | 1000/1000 | 228,605 | 1.05 | 285,834 | 1.02 | 12 | 0 | 4.88 | 1.05 |
| uf100-430 | vmtf | luby | activity | 1000/1000 | 286,464 | 1.32 | 372,676 | 1.33 | 1,886 | 1,778 | 4.88 | 1.05 |
| uf100-430 | vmtf | luby | lbd | 1000/1000 | 282,169 | 1.30 | 365,850 | 1.30 | 1,864 | 0 | 5.72 | 1.23 |
| uf100-430 | vmtf | glucose | activity | 1000/1000 | 307,240 | 1.41 | 385,230 | 1.37 | 31 | 1,798 | 4.87 | 1.04 |
| uf100-430 | vmtf | glucose | lbd | 1000/1000 | 303,447 | 1.40 | 380,791 | 1.36 | 37 | 0 | 4.96 | 1.06 |
| uuf100-430 | vsids | luby | activity **(default)** | 1000/1000 | 479,688 | 1.00 | 572,310 | 1.00 | 3,240 | 2,542 | 5.38 | 1.00 |
| uuf100-430 | vsids | luby | lbd | 1000/1000 | 457,994 | 0.95 | 545,614 | 0.95 | 3,090 | 0 | 5.34 | 0.99 |
| uuf100-430 | vsids | glucose | activity | 1000/1000 | 533,370 | 1.11 | 619,666 | 1.08 | 19 | 2,749 | 5.51 | 1.02 |
| uuf100-430 | vsids | glucose | lbd | 1000/1000 | 519,971 | 1.08 | 603,264 | 1.05 | 12 | 0 | 5.53 | 1.03 |
| uuf100-430 | vmtf | luby | activity | 1000/1000 | 752,386 | 1.57 | 916,234 | 1.60 | 4,914 | 5,270 | 5.82 | 1.08 |
| uuf100-430 | vmtf | luby | lbd | 1000/1000 | 685,216 | 1.43 | 832,159 | 1.45 | 4,598 | 0 | 5.78 | 1.07 |
| uuf100-430 | vmtf | glucose | activity | 1000/1000 | 733,091 | 1.53 | 871,229 | 1.52 | 51 | 4,504 | 5.82 | 1.08 |
| uuf100-430 | vmtf | glucose | lbd | 1000/1000 | 708,738 | 1.48 | 840,289 | 1.47 | 64 | 0 | 5.87 | 1.09 |

### Observations

Within the range of these runs:

- **Random 3-SAT at 250 variables**: both Glucose components cut the number of
  conflicts. On uuf250-1065 the conflicts fall to 0.29× of the default with LBD
  reduction alone, 0.44× with Glucose restarts alone and 0.22× with both; on
  uf250-1065 to 0.52×, 0.70× and 0.45×. Time falls less than conflicts with LBD
  reduction (uuf250: 0.65× and 0.48×; uf250: 1.11× and 0.89×): the LBD schedule removes
  far fewer clauses (about 2,000–2,300 reductions in total against 55,000 for
  uuf250-1065), so the database is larger and each conflict costs more (about 11 µs per
  conflict against 4.9 µs on uuf250-1065, from the totals). Glucose restarts with
  activity-based reduction keep the cost per conflict (4.7 µs) and were the fastest on
  both 250-variable sets (0.43× and 0.69×).
- **Glucose restarts are rare on random 3-SAT**: 13,476 restarts in 20.6 M conflicts on
  uuf250-1065 (one per ~1,500 conflicts), against 100,662 Luby restarts in 46.9 M
  conflicts. With K = 0.8 a restart needs the recent LBDs to be 25 % above the long-run
  mean, which these instances rarely show.
- **VMTF on random 3-SAT** needs more conflicts than VSIDS with the same restart and
  reduction policies (uuf250-1065: 3.79× with Luby and activity, 1.15× vs 0.29× with
  Luby and LBD; uuf100-430: 1.43–1.57×); only with Glucose and LBD does it go below the
  MiniSat default in conflicts on uuf250-1065 (0.72×), and it is slower in time
  in every VMTF combination at 250 variables (1.32–4.45×).
- **Structured sets** go the other way for restarts: on flat200-479 (graph colouring)
  Glucose restarts increase conflicts (1.32–1.60×) while LBD reduction with Luby is
  neutral to slightly better (0.92×), and on blocksworld Glucose restarts need
  1.76–1.89× the conflicts with VSIDS. VMTF with Luby is close to VSIDS on flat200-479
  (1.01×) and blocksworld (0.97×) but needs 1.96× on logistics. These sets are small
  (4–100 instances, under 2 s in total per combination), so they show a direction, not
  a measured speed-up or slow-down.
- The comparison is of the components as specified here, not of Glucose or CaDiCaL:
  Glucose's other parts (its `var_decay` ramp, the LBD-based protection of clauses,
  binary-clause minimisation) and CaDiCaL's other parts (its restarts, phase handling,
  inprocessing) are absent, and the constants are the published defaults, not tuned.

## Verification

- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (debug,
  `debug_assert!` on) and `cargo test --release -- --include-ignored` pass.
- `tests/components.rs` runs, for each of the seven non-default combinations: the
  differential test (300 random 3-SAT instances with 20–50 variables against the
  reference DPLL and splr, 100 with 60–100 variables against splr), the learnt-clause
  soundness test (`CNF ∧ ¬C` UNSAT for up to 30 learnt clauses per instance, 100
  instances, with the default options and with stress options), a stress test (options
  that make restarts, reductions and garbage collection fire on at least half of 300
  instances: `restart_first = 1`, `learntsize_factor = 0.01`, `garbage_frac = 0`, a
  5-entry LBD queue with `K = 1.5` and blocking from the first conflict, LBD reductions
  every 10 + 2k conflicts), and DRAT proofs checked by the independent RUP checker of
  `tests/common/rup.rs` (200 instances, with the statistics required to be equal with
  and without a proof). It also checks that `Solver` and
  `Solver<Vsids, Luby, ActivityReduction>` search identically. In debug builds every
  garbage collection checks that exactly the learnt clauses carry an LBD word when the
  reduction policy stores LBDs. Unit tests cover the LBD computation and storage, the
  LBD word in the arena and its relocation, the VMTF queue, the bounded queue, Luby's
  budgets and Glucose's restart and blocking rules.
- Every SATLIB set with every combination: all answers correct (see the tables above).
- `scripts/check-drat.sh`, 8 parallel jobs:

| set | format | combination | UNSAT | VERIFIED | (a) = (b) | solve (a) (s) | solve (b) (s) | drat-trim total (s) | proofs total |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| uuf100-430 | text | vsids luby lbd | 1000 | 1000 | 1000 | 5.86 | 5.91 | 30.48 | 15.6 MiB |
| uuf100-430 | text | vsids glucose activity | 1000 | 1000 | 1000 | 6.01 | 6.47 | 31.39 | 21.9 MiB |
| uuf100-430 | text | vsids glucose lbd | 1000 | 1000 | 1000 | 6.05 | 6.48 | 32.21 | 19.0 MiB |
| uuf100-430 | text | vmtf luby activity | 1000 | 1000 | 1000 | 6.20 | 6.67 | 30.38 | 32.7 MiB |
| uuf100-430 | text | vmtf luby lbd | 1000 | 1000 | 1000 | 6.43 | 6.93 | 30.84 | 20.5 MiB |
| uuf100-430 | text | vmtf glucose activity | 1000 | 1000 | 1000 | 5.75 | 6.13 | 29.45 | 31.6 MiB |
| uuf100-430 | text | vmtf glucose lbd | 1000 | 1000 | 1000 | 5.67 | 5.92 | 29.29 | 25.9 MiB |
| uuf250-1065 | binary | vsids luby lbd | 100 | 100 | 100 | 158.81 | 160.60 | 138.73 | 613 MiB |
| uuf250-1065 | binary | vsids glucose activity | 100 | 100 | 100 | 101.41 | 103.62 | 77.47 | 924 MiB |
| uuf250-1065 | binary | vsids glucose lbd | 100 | 100 | 100 | 112.09 | 121.37 | 107.29 | 464 MiB |
| uuf250-1065 | binary | vmtf glucose lbd | 100 | 100 | 100 | 575.65 | 577.88 | 400.27 | 1.58 GiB |

  "(a) = (b)": answer and conflict / decision / propagation counts are the same with and
  without the proof. The deletions of the LBD reduction go through `remove_clause` like
  MiniSat's, so the proofs need no special handling.

Not run: the uuf250-1065 DRAT check of the three remaining VMTF combinations (their
uuf100-430 proofs were checked), and any instance outside SATLIB.
