**English** | [日本語](library.ja.md)

# Library

The crate `oxisat` (library name `oxisat`) exposes the solver, its options and
statistics, the DIMACS parser, the model checker, DRAT proof output and the swappable
components. It has no dependencies.

```toml
[dependencies]
oxisat = { git = "https://github.com/akitenkrad/rs-oxisat" }
```

## Variables, literals and values

- `Var` is a 0-based variable; `v.pos_lit()` and `v.neg_lit()` are its literals.
- `Lit` follows MiniSat's encoding (`var * 2 + sign`, `sign == 1` for a negative
  literal); `!l` negates, `l.var()` and `l.sign()` take it apart,
  `Lit::from_dimacs(-3)` and `l.to_dimacs()` convert from and to 1-based DIMACS integers.
- `LBool` is `True`, `False` or `Undef` (`to_bool()` gives `Option<bool>`).

## Solving

```rust
use oxisat::{LBool, SolveResult, Solver};

let mut s = Solver::new();
let (a, b) = (s.new_var(), s.new_var());
s.add_clause(&[a.pos_lit(), b.pos_lit()]); // a ∨ b
s.add_clause(&[a.neg_lit()]); // ¬a
assert_eq!(s.solve(), SolveResult::Sat);
assert_eq!(s.model()[b.index()], LBool::True);
println!("{} conflicts, {} decisions", s.stats().conflicts, s.stats().decisions);
```

The main methods of `Solver`:

| method | |
|---|---|
| `new()`, `with_options(opts)` | MiniSat 2.2's solver (default components) |
| `with_components(opts)` | any component combination (see below) |
| `new_var()` | creates a variable |
| `add_clause(&[Lit])` | adds a clause; returns `false` once the clause set is known to be UNSAT. Every variable must have been created with `new_var` (otherwise it panics) |
| `simplify()` | top-level simplification (MiniSat's `simplify`); `false` if UNSAT |
| `solve()` | `SolveResult::Sat` or `SolveResult::Unsat`. Returns at decision level 0, so clauses can be added and `solve` called again |
| `solve_with(&[Lit])` | solves under assumptions, literals that must hold in this call only (MiniSat's `solve(assumps)`); `solve()` is `solve_with(&[])` |
| `solve_limited(&[Lit])` | `solve_with` under a conflict budget, a propagation budget and an interrupt flag; `None` if a limit stopped it (MiniSat's `solveLimited`). See [Limited solving](#limited-solving) |
| `reset_heuristic()`, `reset_phases()` | forget the decision heuristic's scores, or the saved phases, keeping the learnt clauses (not in MiniSat). See [Independent queries](#independent-queries-on-one-solver) |
| `conflict()` | after `solve_with` returned UNSAT because of the assumptions, a clause of negated assumptions implied by the clause set (MiniSat's `conflict`); empty otherwise |
| `model()` | the assignment from the last successful `solve` or `solve_with`, indexed by variable |
| `stats()` | `Stats`: decisions, random decisions, propagations, conflicts, learnt clauses and literals, restarts, reductions, removed learnts, garbage collections (accumulated across `solve` calls) |
| `okay()` | `false` once the solver is in an UNSAT state |
| `num_vars()`, `num_clauses()`, `num_learnts()`, `learnt_clauses()` | sizes and the learnt clauses |

### Assumptions

`solve_with(assumptions)` decides the assumptions first, in order, one decision level
each, before the decision heuristic is asked (MiniSat's `solve_`/`search`); they are
not added to the clause set. If it returns `Sat`, the model satisfies every assumption.
If it returns `Unsat` because of the assumptions, `conflict()` holds a clause made of
negations of assumptions that the clause set implies (MiniSat's `analyzeFinal`): the
clause set is UNSAT together with the assumptions it names, a subset of all of them
that need not be minimal. The solver then stays `okay()`, so it can be called again
with other assumptions, or after adding clauses, and no empty clause is written to the
DRAT proof. If the clause set itself is UNSAT, `conflict()` is empty and `okay()`
becomes `false`, as with `solve()`. Assumption decisions are not counted in
`stats().decisions`.

```rust
use oxisat::{SolveResult, Solver};

let mut s = Solver::new();
let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
s.add_clause(&[a.neg_lit(), b.pos_lit()]); // a → b
assert_eq!(s.solve_with(&[c.pos_lit(), a.pos_lit(), b.neg_lit()]), SolveResult::Unsat);
assert_eq!(s.conflict().len(), 2); // ¬a ∨ b: c is not needed
assert!(s.okay());
assert_eq!(s.solve_with(&[a.pos_lit()]), SolveResult::Sat); // b is true in the model
```

### Independent queries on one solver

As in MiniSat, a solver carries its state from one `solve` / `solve_with` call to the
next: the learnt clauses, the decision heuristic's scores (VSIDS activities and their
increment), the saved phases (phase saving), the clause activities and the random
generator. For a sequence of related queries this usually helps. For a sequence of
*independent* queries — the same clause set asked about many unrelated assumptions —
it can hurt badly: the activities left by earlier queries steer the search of the next
one, and a query whose answer is UNSAT can take orders of magnitude more conflicts
than on a new solver. This is a property of MiniSat's design, not of the port: C++
MiniSat 2.2 makes exactly the same conflicts, decisions and propagations on such a
sequence.

Two remedies:

- call `reset_heuristic()` before each query. The learnt clauses and the saved phases
  are kept; only the scores are forgotten. Call `reset_phases()` as well only when the
  next search should be exactly that of a new solver;
- build a new solver for each query.

On one workload of this kind (31 call sequences of 5–12 single-assumption queries,
each call stopped at one million conflicts), reusing the solver as it is took 10.8
million conflicts in total, and 14 sequences had a query over 100,000 conflicts;
resetting the activities before each call took 1.4 million, with 2 such sequences —
the level of a new solver per query (1.4 million, 2). Dropping the learnt clauses instead made it worse
(13.5 million), and so did resetting the saved phases as well as the activities
(2.0 million). Even a new solver has a heavy tail on such queries: a few of them still
need hundreds of thousands of conflicts. `solve_limited` caps a call so that it can be
retried (for example after `reset_heuristic()`) or given up.

```rust
use oxisat::{Lit, SolveResult, Solver};

fn independent_queries(s: &mut Solver, queries: &[Lit]) -> Vec<SolveResult> {
    queries
        .iter()
        .map(|&q| {
            s.reset_heuristic(); // as a new solver, but keep the learnt clauses
            s.solve_with(&[q])
        })
        .collect()
}
```

`reset_heuristic()` puts the decision heuristic back into the state it has in a new
solver (`BranchHeuristic::reset`): with `Vsids`, every activity to 0 (or to the same
random initial value as a new solver with `rnd_init_act`), the increment to 1 and the
heap rebuilt; with `Vmtf`, the queue back to creation order. It also reseeds the random
generator with `random_seed` first, so that random initial activities and random
decisions are those of a new solver. `reset_phases()` sets every saved phase back to
negative, MiniSat's initial value. Neither touches the learnt clauses, the clause
activities or the statistics. With both called and no learnt clauses, the next search
is that of a new solver (same decisions and conflicts) as long as the clauses are in
the same state; earlier propagation reorders the literals and watches of the clauses it
visited, which can change the order in which implications are found. Both must be
called between searches (at decision level 0), which is always the case from outside.

### Limited solving

`solve_limited(&assumptions)` is `solve_with` with three limits, all off by default:

| method | meaning | MiniSat |
|---|---|---|
| `set_conflict_budget(Option<u64>)` | conflicts each `solve_limited` call may spend; `None` = no limit | `setConfBudget` |
| `set_propagation_budget(Option<u64>)` | propagations (as counted in `Stats::propagations`) each call may spend | `setPropBudget` |
| `budget_off()` | both budgets to `None` | `budgetOff` |
| `conflict_budget()`, `propagation_budget()` | the current budgets | |
| `interrupt_handle()` | an `InterruptHandle` (`Clone + Send + Sync`) whose `interrupt()` stops the search from another thread | `interrupt` (`asynch_interrupt`) |
| `clear_interrupt()`, `InterruptHandle::clear()` | lower the flag | `clearInterrupt` |
| `solve_limited(&[Lit])` | `Some(Sat)`, `Some(Unsat)`, or `None` if a limit was reached | `solveLimited` (`l_Undef`) |

A budget counts **from the start of each `solve_limited` call**: every call may spend
the whole budget, and a stopped search is resumed by calling again. MiniSat's
`setConfBudget(x)` stores `conflicts + x` when it is called instead, so its budget is
shared by the calls that follow until it is set again; the two agree when the budget is
set right before each call, which is the usual pattern. The limits are checked where
MiniSat checks them, before each decision and after each restart, so a search may
overshoot a conflict budget by the few conflicts it meets in a row.

After `None` the solver is back at decision level 0 and still `okay()`; `model()` and
`conflict()` are empty; no empty clause is written to the proof; the learnt clauses,
activities and saved phases are kept, and `stats()` includes the work done. The next
call goes on from that state, with a fresh budget, a new restart sequence and a new
learnt-clause limit (as every call has). Without a budget and with the flag lowered,
`solve_limited` searches exactly as `solve_with`, with the same statistics.

`solve()` and `solve_with()` always decide: they do not look at the budgets or the
flag, and leave them as they are. (MiniSat's `solve` calls `budgetOff()` first.) The
interrupt flag stays raised until it is cleared, as in MiniSat, so every
`solve_limited` returns `None` at once while it is up. A clone of a solver gets its own
flag.

A time limit is a thread that raises the flag:

```rust
use std::time::Duration;
use oxisat::{SolveResult, Solver};

fn solve_with_timeout(s: &mut Solver, timeout: Duration) -> Option<SolveResult> {
    let handle = s.interrupt_handle();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let timer = std::thread::spawn(move || {
        if done_rx.recv_timeout(timeout).is_err() {
            handle.interrupt(); // time is up
        }
    });
    let result = s.solve_limited(&[]);
    let _ = done_tx.send(()); // stop the timer if it is still waiting
    timer.join().unwrap();
    s.clear_interrupt();
    result
}
```

Restarting a heavy query with a reset heuristic, a few times, before giving up:

```rust
use oxisat::{Lit, SolveResult, Solver};

fn query(s: &mut Solver, q: Lit) -> Option<SolveResult> {
    s.set_conflict_budget(Some(100_000));
    for _ in 0..3 {
        s.reset_heuristic();
        if let Some(r) = s.solve_limited(&[q]) {
            return Some(r);
        }
    }
    None
}
```

### MiniSat correspondence of the incremental API

| oxisat | MiniSat 2.2 | |
|---|---|---|
| `solve()`, `solve_with(&a)` | `solve()`, `solve(assumps)` | same search; oxisat does not clear the budgets |
| `solve_limited(&a)` | `solveLimited(assumps)` | `None` for `l_Undef` |
| `set_conflict_budget(Some(x))` | `setConfBudget(x)` | per call here, from the time of the call in MiniSat |
| `set_propagation_budget(Some(x))` | `setPropBudget(x)` | likewise |
| `budget_off()` | `budgetOff()` | |
| `interrupt_handle().interrupt()`, `clear_interrupt()` | `interrupt()`, `clearInterrupt()` | |
| `conflict()` | `conflict` | |
| `reset_heuristic()` | — | extension |
| `reset_phases()` | — | extension |

### From a DIMACS file

```rust
use oxisat::{SolveResult, Solver, check_model, dimacs};

let cnf = dimacs::parse_str("p cnf 3 3\n1 2 0\n-1 3 0\n-3 0\n")?;
let mut s = Solver::new();
for _ in 0..cnf.num_vars {
    s.new_var();
}
for clause in &cnf.clauses {
    if !s.add_clause(clause) {
        break; // UNSAT already at level 0
    }
}
if s.solve() == SolveResult::Sat {
    let model: Vec<bool> = s.model().iter().map(|v| v.to_bool() == Some(true)).collect();
    assert!(check_model(&cnf, &model).is_ok());
}
```

`dimacs::parse_reader(reader)` and `dimacs::parse_str_with_warnings(text)` also return
the parser's warnings. `check_model(&cnf, &model)` returns the index of the first
falsified clause as `Err(i)`. `oxisat::reference::solve(&cnf)` is a deliberately naive
DPLL solver kept as a test oracle.

## Options

`SolverOptions` holds the tuning parameters; `SolverOptions::default()` gives MiniSat
2.2's values.

```rust
use oxisat::{Solver, SolverOptions};

let opts = SolverOptions { ccmin_mode: 1, random_var_freq: 0.02, ..SolverOptions::default() };
let s = Solver::with_options(opts);
```

| field | default | MiniSat option |
|---|---|---|
| `var_decay` | 0.95 | `-var-decay` |
| `clause_decay` | 0.999 | `-cla-decay` |
| `random_var_freq` | 0.0 | `-rnd-freq` |
| `random_seed` | 91648253.0 | `-rnd-seed` |
| `ccmin_mode` | 2 | `-ccmin-mode` |
| `phase_saving` | 2 | `-phase-saving` |
| `rnd_pol` | false | (none) |
| `rnd_init_act` | false | `-rnd-init` |
| `luby_restart` | true | `-luby` |
| `restart_first` | 100 | `-rfirst` |
| `restart_inc` | 2.0 | `-rinc` |
| `learntsize_factor` | 1/3 | (none) |
| `learntsize_inc` | 1.1 | (none) |
| `learntsize_adjust_start_confl` | 100 | (none) |
| `learntsize_adjust_inc` | 1.5 | (none) |
| `garbage_frac` | 0.20 | `-gc-frac` |
| `remove_satisfied` | true | (none) |

Constants of the non-default components (ignored by the default ones):

| field | default | used by |
|---|---|---|
| `glucose_k` | 0.8 | `Glucose` |
| `glucose_r` | 1.4 | `Glucose` |
| `glucose_lbd_queue` | 50 | `Glucose` |
| `glucose_trail_queue` | 5000 | `Glucose` |
| `glucose_blocking_min` | 10000 | `Glucose` |
| `reduce_first` | 2000 | `LbdReduction` |
| `reduce_inc` | 300 | `LbdReduction` |

## Choosing components

`Solver` has three type parameters, with MiniSat's components as defaults:

```rust
pub struct Solver<B: BranchHeuristic = Vsids, R: RestartPolicy = Luby, D: ReductionPolicy = ActivityReduction> { .. }
```

`Solver::new()` and `Solver::with_options()` exist only for the default type; any
combination is built with `with_components`:

```rust
use oxisat::{Glucose, LbdReduction, SolveResult, Solver, SolverOptions, Vmtf};

let opts = SolverOptions { glucose_k: 0.7, reduce_first: 4000, ..SolverOptions::default() };
let mut s = Solver::<Vmtf, Glucose, LbdReduction>::with_components(opts);
let x = s.new_var();
s.add_clause(&[x.neg_lit()]);
assert_eq!(s.solve(), SolveResult::Sat);
```

| role | trait | implementations |
|---|---|---|
| decision heuristic | `BranchHeuristic` | `Vsids` (default), `Vmtf` |
| restart policy | `RestartPolicy` | `Luby` (default; geometric with `luby_restart = false`), `Glucose` |
| learnt-clause reduction | `ReductionPolicy` | `ActivityReduction` (default), `LbdReduction` |

The components are statically dispatched. A new implementation of a trait can be
plugged in the same way; [components.md](components.md) describes when the solver calls
each method, and [architecture.md](architecture.md) where the hooks sit in the search.

## DRAT proofs

A `ProofSink` set with `Solver::set_proof` receives every learnt clause, every clause
deletion, every clause shortened at level 0 and the final empty clause. `DratWriter`
writes them as text or binary DRAT:

```rust
use std::fs::File;
use oxisat::{DratFormat, DratWriter, SolveResult, Solver};

let mut s = Solver::new();
s.set_proof(Box::new(DratWriter::new(File::create("out.drat")?, DratFormat::Text)));
let a = s.new_var();
s.add_clause(&[a.pos_lit()]);
s.add_clause(&[a.neg_lit()]);
assert_eq!(s.solve(), SolveResult::Unsat);
s.flush_proof()?; // reports the first write error, if any
drop(s.take_proof()); // closes the file
```

The sink methods (`add`, `delete`, `flush`) cannot fail during the search: a writer
keeps its first I/O error and returns it from `flush`, so an I/O problem never changes
the search. The search and its statistics are the same with or without a proof.
`has_proof()` tells whether a sink is set; `take_proof()` removes it without flushing.
To collect a proof in memory, implement `ProofSink` yourself.
