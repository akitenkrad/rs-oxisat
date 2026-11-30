**English** | [日本語](architecture.ja.md)

# Architecture

oxisat follows the structure of MiniSat 2.2's `core/Solver.cc` closely, function by
function, so that the search can be compared with the C++ solver instance by instance.
Where Rust's ownership rules require a different shape (borrowing, storage of clause
references), the data layout differs but the order of operations is kept.

## Modules

| module | contents | MiniSat 2.2 counterpart |
|---|---|---|
| `types` | `Var`, `Lit`, `LBool` | `core/SolverTypes.h` |
| `dimacs` | DIMACS CNF parser, `Cnf`, warnings and errors | `core/Dimacs.h` |
| `clause` | the clause arena `ClauseAllocator`, `CRef` | `ClauseAllocator` in `core/SolverTypes.h`, `mtl/Alloc.h` |
| `solver` | `Solver`, `SolverOptions`, `Stats`, `CoreResult`, `Models`; propagation, analysis, search, reduction, simplification, garbage collection; the extensions built on them (fixed values, selectors, minimal cores, model enumeration) | `core/Solver.h`, `core/Solver.cc` |
| `heap` | binary heap of variables ordered by activity | `mtl/Heap.h` |
| `sort` | MiniSat's own sort (selection sort, then quicksort) | `mtl/Sort.h` |
| `branch` | `BranchHeuristic`, `Vsids`, `Vmtf` | VSIDS parts of `core/Solver.cc` |
| `restart` | `RestartPolicy`, `Luby`, `Glucose` | restart loop of `Solver::solve_` |
| `reduction` | `ReductionPolicy`, `ActivityReduction`, `LbdReduction` | `reduceDB` and clause activity |
| `proof` | `ProofSink`, `DratWriter`, `DratFormat`; `LratSink`, `LratWriter`, `LratFormat` (the LRAT bookkeeping of the solver is in `solver/lrat.rs`) | (MiniSat's DRUP patch); LRAT is not in MiniSat |
| `progress` | `ProgressSink`, `ProgressTable`, `Progress` | the `verbosity >= 1` table of `Solver::solve_` / `search` |
| `check` | `check_model` | |
| `reference` | naive DPLL, kept as a test oracle | |
| `main.rs` | the `oxisat` binary | `core/Main.cc` |

`heap.rs` and `sort.rs` port MiniSat's `mtl` line for line, because ties between equal
keys must break as in the C++ code: the heap decides which of two equally active
variables is picked, and the sort decides which half of the learnt clauses
`reduce_db` removes.

## Clause arena

Every clause lives in one flat `Vec<u32>` arena and is referred to by a `CRef`, the
offset of its header word. There is no per-clause allocation and no `Rc`/`RefCell`.
A clause is a header word, its literals, and for learnt clauses one extra word holding
the activity as an `f32` bit pattern. While an LRAT proof is written, every clause is
also preceded by two words holding its LRAT clause ID; they are left out of the arena's
word counts, so garbage collection happens at the same points as without them.

```text
 31                               6   5   4   3   2   1   0
+-----------------------------------+---+---+---+---+---+---+
|             size (26 bits)        | R | X | M | B | D | L |
+-----------------------------------+---+---+---+---+---+---+
```

- `L`: learnt; `D`: deleted; `B`: has an LBD word; `M`: reserved (MiniSat's `mark`);
  `X`: has the extra (activity) word; `R`: relocated by garbage collection (the first
  literal word then holds the forwarding `CRef`).
- `size`: up to 2^26 − 1 literals.

Freeing a clause only counts its words as wasted. When the wasted fraction exceeds
`garbage_frac`, the solver copies every live clause into a fresh arena, relocates every
reference to it (watchers, reasons, the clause lists) and swaps the arenas, as
MiniSat's `garbageCollect` / `relocAll`.

### LBD storage

When the reduction policy stores LBDs (`ReductionPolicy::STORES_LBD`, true for
`LbdReduction`), a learnt clause is allocated with one more word after the activity
word, holding its LBD, and header bit `B` is set. Other clauses, and every clause of
the default combination, keep the MiniSat layout, so the default memory footprint is
unchanged. The LBD is computed right after conflict analysis when the restart policy
needs it (`RestartPolicy::NEEDS_LBD`) or the reduction policy stores it; both are
associated constants, so for the default combination the computation is compiled out.

## Watches and propagation

Unit propagation uses two watched literals with blockers, a port of MiniSat 2.2's
`propagate`. For a clause `c`, a `Watcher { cref, blocker }` is kept in the list of
`¬c[0]` and of `¬c[1]`. When a literal `p` becomes true, `propagate` walks the list of
`p`: if the blocker is true the clause is skipped without reading it; otherwise the
false literal is moved to position 1 and a new non-false watch is searched among
`c[2..]`; failing that, the clause is unit (`c[0]` is enqueued) or conflicting. Watch
lists are not touched on backtracking.

Removing a clause does not search the watch lists: the clause is marked deleted and
its two lists are marked dirty; dirty lists are cleaned at the start of every
`propagate` and before garbage collection (MiniSat's `OccLists` with `smudge` and
`cleanAll`).

The assignment (`assigns`), the decision level and reason of every variable, and the
trail with its level boundaries are plain vectors indexed by variable or by position,
as in MiniSat.

## Search and component hooks

`solve` runs the restart loop and `search` the CDCL loop: propagate; on a conflict,
analyze (first UIP, then minimisation by `ccmin_mode`), backjump, store the learnt
clause and enqueue its asserting literal; without a conflict, check for a restart,
simplify at level 0, reduce the learnt-clause database if due, then decide.

With assumptions (`solve_with`), decision level `i + 1` belongs to assumption `i`: before
the decision heuristic is asked, the next assumption is decided (or, if already true,
given an empty level); one found false ends the search with `analyze_final`, which
walks the trail back through the reasons to the assumptions responsible and builds
`conflict`. Without assumptions this is a single comparison, so the default search is
unchanged.

`solve_limited` runs the same loops with the resource limits on (MiniSat's
`withinBudget`): next to the restart check, and again after `search` returns for a
restart, the conflict and propagation counts are compared with the limits of this call
and the interrupt flag is read; if one is reached the search returns undecided at level
0. `solve` and `solve_with` use a copy of the loops compiled without the check (a const
generic parameter), so the default search is unchanged in both counts and code.

The three component traits are called at fixed points of this loop:

| trait | called from |
|---|---|
| `BranchHeuristic` | `new_var` (a variable is created), `analyze` (bump each variable met), `search` (after each conflict), `cancel_until` (each unassigned variable), `pick_branch_lit` (the next decision), `simplify` (rebuild after level-0 simplification), `reset_heuristic` (back to the state of a new solver) |
| `RestartPolicy` | `solve` (start of `solve`, before each `search`, after a restart), `search` (each conflict, and the restart check after each conflict-free propagation) |
| `ReductionPolicy` | `solve` (start), `search` (each learnt clause stored, each conflict, the reduction check before each decision), `analyze` (a learnt clause takes part in analysis), `reduce_db` (ordering and removal) |

`propagate` calls no component. The solver keeps the trail, levels, reasons, the arena
and watches, conflict analysis and minimisation, saved phases, the `decision` flags,
MiniSat's random generator, `simplify`, garbage collection and the proof for itself; a
policy never removes a clause, it only tells `reduce_db` which ones to remove. The
calls are statically dispatched through the type parameters `Solver<B, R, D>`, so the
default combination compiles to the same code as a solver without traits. The full
method-by-method tables are in [components.md](components.md).

## Proof output

The solver reports to its `ProofSink` (if any): every learnt clause after minimisation
(units included), every clause removed by `reduce_db` or `simplify`, a problem clause
shortened by level-0 assignments in `add_clause` (the shortened clause, then the
deletion of the original), and the empty clause once the clause set is UNSAT. The sink
only observes; the search never reads it.

## Unsafe code

All `unsafe` accesses in the solver are in `propagate` and its helpers, for bounds-check
elimination on the hottest loop. Each has a `// SAFETY:` comment stating its invariant
and a `debug_assert!` of the same condition, so the debug test suite checks them.

| site | invariant |
|---|---|
| `ClauseAllocator::lits_mut_unchecked` (`clause.rs`), once per inspected clause | the `CRef` comes from a watcher in a clean list, hence refers to a live clause of the arena: watchers of deleted clauses are dropped when the lists are cleaned at the start of `propagate`, and garbage collection relocates every watcher it keeps |
| `put_watcher` and `ws.get_unchecked(i)` (`solver.rs`), the read and write cursors of the watch-list loop | `j <= i < ws.len()` throughout the loop |
| `var_value` (`solver.rs`), the value of a literal's variable | every literal in a clause or watcher has a created variable (`add_clause` asserts it; learnt clauses consist of trail literals), so its index is within `assigns` |

In addition, `ClauseAllocator::lits` / `lits_mut` view the arena's `u32` words as
`Lit`s; this relies on `Lit` being `#[repr(transparent)]` over `u32`. The measured
effect of the unsafe accesses is in [benchmarks.md](benchmarks.md).
