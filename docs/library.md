**English** | [日本語](library.ja.md)

# Library

The crate `oxisat` (library name `oxisat`) exposes the solver, its options and
statistics, the DIMACS parser, the model checker, DRAT and LRAT proof output and the
swappable components. It has no dependencies.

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
| `fixed_value(Lit)`, `fixed_literals()` | the values fixed at decision level 0 (not in MiniSat). See [Values fixed at level 0](#values-fixed-at-level-0) |
| `new_selector()`, `add_clause_with_selector(s, &[Lit])`, `release_selector(s)` | clauses that hold only while a selector is assumed, and can be disabled for good (not in MiniSat). See [Selectors](#selectors) |
| `minimize_core(&[Lit])`, `minimize_core_limited(&[Lit])` | a minimal UNSAT subset of the assumptions (not in MiniSat). See [Minimal cores](#minimal-cores) |
| `enumerate_models(&[Lit], projection, limit)`, `models(&[Lit], projection)` | the models, by blocking clauses, optionally projected (not in MiniSat). See [Model enumeration](#model-enumeration) |
| `enable_preprocessing(SimpOptions)`, `eliminate(turn_off)`, `freeze(v)`, `thaw(v)`, `is_eliminated(v)` | variable elimination, MiniSat 2.2's `SimpSolver` (off by default). See [Preprocessing](#preprocessing-variable-elimination) |
| `model()` | the assignment from the last successful `solve` or `solve_with`, indexed by variable (with the preprocessor, the eliminated variables included) |
| `stats()` | `Stats`: decisions, random decisions, propagations, conflicts, learnt clauses and literals, restarts, reductions, removed learnts, garbage collections (accumulated across `solve` calls); `Stats::to_json()` writes them as JSON |
| `set_progress(sink)` | progress reports during the search, as MiniSat's table at `-verb=1`. See [Progress reports](#progress-reports) |
| `set_proof(sink)`, `set_lrat(sink, n)` | a DRAT proof, or an LRAT proof (not both). See [DRAT proofs](#drat-proofs) and [LRAT proofs](#lrat-proofs) |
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

`solve_limited(&assumptions)` is `solve_with` with four limits, all off by default:

| method | meaning | MiniSat |
|---|---|---|
| `set_conflict_budget(Option<u64>)` | conflicts each `solve_limited` call may spend; `None` = no limit | `setConfBudget` |
| `set_propagation_budget(Option<u64>)` | propagations (as counted in `Stats::propagations`) each call may spend | `setPropBudget` |
| `set_time_budget(Option<Duration>)` | wall-clock time each call may spend | — (extension) |
| `budget_off()` | the three budgets to `None` | `budgetOff` |
| `conflict_budget()`, `propagation_budget()`, `time_budget()` | the current budgets | |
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

The time budget is measured with `std::time::Instant` from the start of the call, and
the clock is read at those same points (only when a time budget is set). A long run of
conflicts or one long unit propagation can overshoot it by that much; the time spent in
`add_clause` or `simplify` is not limited. MiniSat's solver has no time limit; its
`main` limits the CPU time of the whole process with `setrlimit` (`-cpu-lim`).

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

A time limit is `set_time_budget(Some(duration))`. A thread that raises the flag does
the same from outside, and also stops calls that ignore the budgets:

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

### Values fixed at level 0

`fixed_value(lit)` is `Some(true)` or `Some(false)` when the solver has assigned `lit`'s
variable at decision level 0, `None` otherwise; `fixed_literals()` lists those literals
in the order they were assigned (the level-0 part of the trail). Every one of them is
implied by the clause set.

Between calls the solver is at level 0, and the level-0 assignment is closed under unit
propagation: `add_clause` assigns a unit clause (or a clause that level-0 values shorten
to one literal) and propagates it before it returns, and a clause with two or more
unassigned literals cannot become unit without a later assignment, which is propagated
in turn. A unit just added and its consequences are therefore visible at once; there is
no separate propagation call. The set only grows: by units added, and by the learnt
units of `solve`, `solve_with` and `solve_limited` (also of a stopped or
assumption-UNSAT call). Assumptions and what they imply are never fixed, and `simplify`
fixes nothing new. Once `okay()` is `false` the clause set is UNSAT and the list is
only what was assigned before the contradiction was found. With the preprocessor,
`fixed_value` is `None` for an eliminated variable (see
[Preprocessing](#preprocessing-variable-elimination)).

```rust
use oxisat::Solver;

let mut s = Solver::new();
let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
s.add_clause(&[a.neg_lit(), b.pos_lit()]); // a → b
s.add_clause(&[b.neg_lit(), c.neg_lit()]); // b → ¬c
s.add_clause(&[a.pos_lit()]); // propagated at once
assert_eq!(s.fixed_literals(), &[a.pos_lit(), b.pos_lit(), c.neg_lit()]);
assert_eq!(s.fixed_value(c.pos_lit()), Some(false));
```

### Selectors

A selector (activation literal) is a fresh variable added negated to the clauses it
guards, so that they can be switched on per call and removed for good later:

- `new_selector()` creates the variable and returns its positive literal `s`;
- `add_clause_with_selector(s, &lits)` adds `¬s ∨ lits`;
- with `s` among the assumptions of a call the guarded clauses hold; without it they
  are free (the solver can set `s` false);
- `release_selector(s)` adds the unit clause `¬s`, which satisfies every guarded clause
  for good; `simplify` then removes them.

A selector must appear only through these methods: negated in clauses, positive in
assumptions. Then no clause contains `s`, so every guarded clause and the final `¬s`
are RAT on `¬s`. With a proof sink, both methods write the clause to the proof as a
lemma with `¬s` first, so a proof written by a solver that uses selectors still checks
against the original CNF (drat-trim, backward and forward modes).

```rust
use oxisat::{SolveResult, Solver};

let mut s = Solver::new();
let x = s.new_var();
let sel = s.new_selector();
s.add_clause_with_selector(sel, &[x.pos_lit()]); // x, while sel is assumed
assert_eq!(s.solve_with(&[sel, x.neg_lit()]), SolveResult::Unsat);
assert_eq!(s.solve_with(&[x.neg_lit()]), SolveResult::Sat); // not assumed: free
s.release_selector(sel); // gone for good
```

### Minimal cores

`conflict()` names a subset of the assumptions that is UNSAT with the clause set, but
not a minimal one. `minimize_core(&assumptions)` shrinks it: it solves under the
assumptions, takes those named in the conflict, and removes them one at a time (the
deletion method). A literal whose removal leaves the rest UNSAT is dropped, and the
candidates are cut down to the new conflict; one whose removal makes the rest SAT is
kept, and stays necessary because the core only shrinks. The result is a minimal core
— removing any one of its literals makes the clause set satisfiable — though not
necessarily the smallest one; it takes at most one `solve_with` call per literal of the
first conflict, plus one. It returns `None` if the clause set is satisfiable under the
assumptions, and `Some(vec![])` if it is UNSAT without them. The literals come back in
the order of `assumptions`. The clause set is not changed (only learnt clauses are
added).

`minimize_core_limited(&assumptions)` makes every call with `solve_limited`, under the
budgets and the interrupt flag, and returns a `CoreResult`: `Unknown` if the first call
was stopped, `Sat`, or `Unsat { core, minimal }`. A literal whose check was stopped is
kept, and `minimal` is then `false`.

```rust
use oxisat::Solver;

let mut s = Solver::new();
let (a, b, c, d) = (s.new_var(), s.new_var(), s.new_var(), s.new_var());
s.add_clause(&[a.neg_lit(), b.neg_lit()]); // ¬(a ∧ b)
s.add_clause(&[c.neg_lit(), d.neg_lit()]); // ¬(c ∧ d)
let core = s.minimize_core(&[a.pos_lit(), b.pos_lit(), c.pos_lit(), d.pos_lit()]).unwrap();
assert!(core == [a.pos_lit(), b.pos_lit()] || core == [c.pos_lit(), d.pos_lit()]);
```

### Model enumeration

`enumerate_models(&assumptions, projection, limit)` returns the models of the clause
set under the assumptions, distinct on the variables of `projection` (`None`: every
variable that exists when the enumeration starts), at most `limit` of them (`None`:
all). Each model is a `Vec<Lit>` holding, for each enumerated variable, its literal
that is true in the model, in the order of `projection` (or of the variables).
`models(&assumptions, projection)` is the iterator it collects.

After each model, the negation of the model on the projected variables is added as a
blocking clause, guarded by a selector `a` created for the enumeration: the clause is
`¬a ∨ block`, and every call assumes `a` after the given assumptions. When the iterator
is dropped, exhausted or not, `release_selector(a)` adds `¬a`, which disables every
blocking clause: the solver has its original solutions again (on the original
variables) and keeps what it learnt. As with any selector, the blocking clauses and
`¬a` are written to the proof as RAT lemmas, so the enumeration can be used on a solver
that writes a proof: an UNSAT answer found later still has a proof that checks against
the original CNF.

Each enumeration creates one variable, fixed false at the end; a later enumeration
without a projection includes it in its models (its literal is negative).

```rust
use oxisat::Solver;

let mut s = Solver::new();
let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
s.add_clause(&[a.pos_lit(), b.pos_lit()]); // a ∨ b
assert_eq!(s.enumerate_models(&[], Some(&[a, b]), None).len(), 3);
assert_eq!(s.enumerate_models(&[], Some(&[a, b, c]), None).len(), 6);
assert_eq!(s.enumerate_models(&[c.pos_lit()], Some(&[a, b, c]), Some(2)).len(), 2);
```

### Preprocessing (variable elimination)

`enable_preprocessing(SimpOptions::default())`, called before the first clause is added,
switches on the preprocessor of MiniSat 2.2's `simp/SimpSolver.cc` (the SatELite
algorithm): variable elimination by clause distribution, backward subsumption,
self-subsuming resolution, and optionally asymmetric branching (`use_asymm`) and the
implied-clause check (`use_rcheck`). It is **off by default**: a solver without it
carries one `Option` pointer and searches exactly as MiniSat's core solver.

- `eliminate(turn_off)` (MiniSat's `eliminate`): at decision level 0, `simplify`, then
  subsumption, strengthening and elimination until nothing changes; `false` if the
  clause set is UNSAT. A variable is eliminated when it is unassigned, not frozen, and
  replacing its clauses by their non-tautological resolvents adds at most `grow` clauses
  with none longer than `clause_lim`; the candidates are tried cheapest first (the
  product of the occurrence counts of the two literals). With `turn_off` the occurrence
  lists are freed for good (MiniSat's `turn_off_elim`); the eliminated variables stay
  eliminated.
- `solve`, `solve_with` and `solve_limited` run `eliminate(false)` before searching, with
  the variables of the assumptions frozen for that call (MiniSat's `solve_` with
  `do_simp` and `extra_frozen`). `set_simp_on_solve(do_simp, turn_off_simp)` changes
  that, as MiniSat's two `solve` arguments.
- `freeze(v)` / `thaw(v)` (MiniSat's `setFrozen`) keep a variable from being eliminated,
  or allow it again; `is_frozen(v)`, `is_eliminated(v)` report the state.
- `model()` after SAT covers the eliminated variables: their values come from the
  clauses removed with them (MiniSat's `extendModel`), so the model satisfies the
  original clauses.
- `simp_stats()` returns `SimpStats` (eliminated variables, revivals, resolvents
  computed, literals removed by asymmetric branching, the size of the clauses kept for
  model extension); `SimpStats::to_json()` writes it as JSON.

| `SimpOptions` field | default | MiniSat option |
|---|---|---|
| `use_elim` | true | `-elim` |
| `use_asymm` | false | `-asymm` |
| `use_rcheck` | false | `-rcheck` |
| `grow` | 0 | `-grow` |
| `clause_lim` | 20 (−1 = no limit) | `-cl-lim` |
| `subsumption_lim` | 1000 (−1 = no limit) | `-sub-lim` |
| `simp_garbage_frac` | 0.5 | `-simp-gc-frac` |

```rust
use oxisat::{SimpOptions, SolveResult, Solver};

let mut s = Solver::new();
s.enable_preprocessing(SimpOptions::default());
let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
s.freeze(a); // a will be used in assumptions
s.add_clause(&[a.pos_lit(), b.pos_lit()]);
s.add_clause(&[b.neg_lit(), c.pos_lit()]);
assert!(s.eliminate(false));
assert!(s.is_eliminated(b) || s.is_eliminated(c));
assert_eq!(s.solve_with(&[a.neg_lit()]), SolveResult::Sat);
```

**Reviving eliminated variables (not in MiniSat).** MiniSat asserts that an eliminated
variable is never used again. oxisat brings it back instead, as CaDiCaL's `restore`
does, when it appears in a clause (`add_clause`, `add_clause_with_selector`), in an
assumption, in a projection of `models`, or in `freeze`: the clauses removed when it was
eliminated (both polarities) are added back, every eliminated variable they contain is
revived in turn, its group leaves the model-extension clauses, and it becomes a decision
variable again. A revived variable is not frozen, so a later `eliminate` may remove it
again; assumptions are frozen for their call, the variables of `models` (and its
selector) while the enumeration lasts, the assumptions of `minimize_core` during it,
and selectors from `new_selector` for good. A `models` call without a projection
enumerates every variable, so it revives every eliminated one.

**Proofs.** With a proof sink, every resolvent and every strengthened clause is written
as a lemma (it is RUP), and every clause removed by elimination or subsumption as a
deletion; for an eliminated variable the resolvents come first, then the deletions. In
an LRAT proof the hints of a resolvent are the units of its literals false at level 0
and its two antecedents; those of a clause strengthened by self-subsuming resolution
are the subsuming clause (or the unit of the level-0 literal) and the clause itself; and
those of a clause shortened by asymmetric branching are the propagation chain that
refuted the rest of the clause. A revival cannot be justified in the proof, so
**reviving panics when a proof sink is set, DRAT or LRAT** (the message says so): freeze
every variable that will appear in later clauses, assumptions or projections before
eliminating.

**Values fixed at level 0.** `fixed_value` is `None` for an eliminated variable. Learnt
clauses that contain a variable are kept when it is eliminated (as in MiniSat), so in an
incremental run such a clause can still assign it at level 0; `fixed_literals()` (a
slice of the trail) then lists that literal, which is implied by the clause set.

### MiniSat correspondence of the incremental API

| oxisat | MiniSat 2.2 | |
|---|---|---|
| `solve()`, `solve_with(&a)` | `solve()`, `solve(assumps)` | same search; oxisat does not clear the budgets |
| `solve_limited(&a)` | `solveLimited(assumps)` | `None` for `l_Undef` |
| `set_conflict_budget(Some(x))` | `setConfBudget(x)` | per call here, from the time of the call in MiniSat |
| `set_propagation_budget(Some(x))` | `setPropBudget(x)` | likewise |
| `budget_off()` | `budgetOff()` | |
| `interrupt_handle().interrupt()`, `clear_interrupt()` | `interrupt()`, `clearInterrupt()` | |
| `set_time_budget(Some(t))` | — | extension (MiniSat's `main` has `-cpu-lim`, CPU time) |
| `conflict()` | `conflict` | |
| `reset_heuristic()` | — | extension |
| `reset_phases()` | — | extension |
| `fixed_value(l)`, `fixed_literals()` | `value(l)` at level 0, `trail` (not public) | extension |
| `new_selector()`, `add_clause_with_selector`, `release_selector` | `newVar()` and `addClause` by hand | extension (with the RAT lemmas in the proof) |
| `minimize_core`, `minimize_core_limited` | — | extension |
| `enumerate_models`, `models` | — | extension |
| `set_progress(sink)` | `verbosity >= 1` (prints to stdout) | same rows at the same points |
| `stats().to_json()` | — | extension |
| `enable_preprocessing(opts)` | `SimpSolver` instead of `Solver` | opt-in here; MiniSat's `simp` binary preprocesses by default |
| `eliminate(turn_off)` | `eliminate(turn_off_elim)` | same; the interrupt flag stops it as `asynch_interrupt` does |
| `freeze(v)`, `thaw(v)` | `setFrozen(v, true)`, `setFrozen(v, false)` | `freeze` revives an eliminated variable first |
| `is_eliminated(v)` | `isEliminated(v)` | |
| `set_simp_on_solve(do_simp, turn_off_simp)` | the `do_simp`, `turn_off_simp` arguments of `solve` | a setting for later calls |
| `solve_with(&a)` with the preprocessor | `SimpSolver::solve(assumps)` | assumptions frozen for the call (`extra_frozen`) |
| `model()` with the preprocessor | `model` after `extendModel` | |
| `simp_stats()` | `eliminated_vars`, `merges`, `asymm_lits` | extension (as a struct) |
| revival of eliminated variables | — (asserts) | extension; panics under a proof sink (DRAT or LRAT) |
| `set_proof(sink)` | the DRUP patch of MiniSat 2.2 (not in the release) | DRAT, text or binary |
| `set_lrat(sink, n)` | — | extension: LRAT, text or binary |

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

Clauses added with `add_clause_with_selector` and `release_selector` (and so the
blocking clauses of a model enumeration) are written to the proof as additions, since
the input CNF does not contain them; they are RAT on their first literal (see
[Selectors](#selectors)). Other clauses added after the start are not written: like the
input, they must be in the CNF given to the checker. With the preprocessor, resolvents
and strengthened clauses are written as lemmas and the clauses it removes as deletions
(see [Preprocessing](#preprocessing-variable-elimination)); reviving an eliminated
variable panics while a sink is set.

The sink methods (`add`, `delete`, `flush`) cannot fail during the search: a writer
keeps its first I/O error and returns it from `flush`, so an I/O problem never changes
the search. The search and its statistics are the same with or without a proof.
`has_proof()` tells whether a sink is set; `take_proof()` removes it without flushing.
To collect a proof in memory, implement `ProofSink` yourself.

## LRAT proofs

An `LratSink` set with `Solver::set_lrat(sink, num_input_clauses)` receives an LRAT proof
instead: every clause has an ID, and every clause the solver derives comes with the IDs
of the clauses ("hints") that make it follow by unit propagation, in order, the last one
conflicting. A checker such as `lrat-check` (in the drat-trim repository) then only
replays the hints. `LratWriter` writes the text format (`id lits 0 hints 0`, and
`id d ids 0` for deletions) or the binary one (`a` / `d` records with varints, as in
drat-trim and CaDiCaL):

```rust
use std::fs::File;
use oxisat::{LratFormat, LratWriter, SolveResult, Solver};

let mut s = Solver::new();
let (a, b) = (s.new_var(), s.new_var());
let clauses = [[a.pos_lit(), b.pos_lit()], [a.pos_lit(), b.neg_lit()], [a.neg_lit(), b.pos_lit()], [a.neg_lit(), b.neg_lit()]];
// Before the first clause; the input clauses take the IDs 1..=4.
s.set_lrat(Box::new(LratWriter::new(File::create("out.lrat")?, LratFormat::Text)), clauses.len() as u64);
for c in &clauses {
    s.add_clause(c);
}
assert_eq!(s.solve(), SolveResult::Unsat);
s.flush_lrat()?; // reports the first write error, if any
drop(s.take_lrat()); // closes the file
```

**Clause IDs.** The clauses given to `add_clause` are numbered 1, 2, … in the order of
the calls. Every call takes a number, also for a clause the solver drops (a tautology, a
clause satisfied at level 0, a clause added after the solver became UNSAT), so the IDs
are the positions of the clauses in a DIMACS file loaded in order, and the checker is
given that file as it is. The derived clauses are numbered from `num_input_clauses + 1`,
in the order they are written; `num_input_clauses` must cover every clause that will be
added (more is allowed). Adding more input clauses than that panics.

**What is written.**

| step | hints |
|---|---|
| a learnt clause | the units of the level-0 literals it needs, the reasons of the literals resolved away (by conflict analysis and by minimisation, in any `ccmin_mode`) in trail order, then the conflict clause |
| a unit clause for each literal assigned at decision level 0 (written as it is assigned) | the units of its reason's other literals, then the reason |
| an input clause shortened by level-0 values or with a repeated literal | the units of the removed literals, then the original clause (which is then deleted) |
| a resolvent, a strengthened clause (preprocessor) | see [Preprocessing](#preprocessing-variable-elimination) |
| a clause of `add_clause_with_selector`, `release_selector` (and so `models`) | none: a RAT step on `¬s`, which no clause contradicts since no clause contains `s` |
| the empty clause | the units of the conflict clause's literals, then the conflict clause |

Removed clauses (by `reduce_db`, `simplify`, the preprocessor) are deleted by ID; the
writer merges consecutive deletions into one line. An UNSAT answer caused by the
assumptions writes no empty clause, as with DRAT.

`lrat-check` accepts a step without hints when the negation of its first literal has
never occurred in a clause, which is the case for the selector clauses; it was checked
on proofs written after `models`, `minimize_core` and selector clauses
(`tests/lrat.rs`).

**Rules.**

- DRAT and LRAT cannot be combined: `set_lrat` panics if a DRAT sink is set, and
  `set_proof` panics if an LRAT sink is set.
- `set_lrat` must be called before the first `add_clause` (variables may exist).
- Reviving an eliminated variable panics, as with DRAT.
- The search and its statistics are the same with and without LRAT. With LRAT, every
  clause carries its ID in two extra arena words (left out of the garbage-collection
  accounting, so collections happen at the same points); without it nothing is
  stored.

`has_lrat()`, `flush_lrat()` and `take_lrat()` mirror the DRAT methods. To collect a
proof in memory, implement `LratSink` (`add(id, lits, hints)`, `delete(last_id, ids)`,
`flush`).

## Progress reports

A `ProgressSink` set with `Solver::set_progress` receives the rows of the table MiniSat
2.2 prints with `verbosity >= 1`, at the same points: `solve_start` when a `solve` call
starts (MiniSat prints the header), `progress` after a conflict whenever MiniSat's
learnt-clause limit adjustment runs (after conflicts 100, 250, 475, 812, ... of each
call: `learntsize_adjust_start_confl`, then intervals growing by
`learntsize_adjust_inc`), and `solve_end` when the call ends, decided or stopped. A row
(`Progress`) holds the conflicts, the variables not fixed at level 0, the problem
clauses and their literals, the learnt-clause limit (`None` for a reduction policy
without one, such as `LbdReduction`), the learnt clauses and their literals, and
MiniSat's `progressEstimate`. The schedule is the solver's own, so it is the same for
every reduction policy. The sink only observes: the search is the same with or without
it.

`ProgressTable::new(writer, prefix)` writes MiniSat's table, each line preceded by
`prefix`. With the default components the rows are character for character those of
C++ MiniSat 2.2.0 on the same input; the command line's `-verb=2` uses it with the
prefix `"c "`.

```rust
use oxisat::{ProgressTable, Solver};

let mut s = Solver::new();
s.set_progress(Box::new(ProgressTable::new(std::io::stdout(), "")));
// ... add clauses, solve: the table goes to stdout as MiniSat's does ...
```

## Statistics as JSON

`Stats::to_json()` returns the statistics as one JSON object, a member per field named
as the field, in declaration order (`{"decisions":12,"rnd_decisions":0,...,"gcs":1}`).
The command line's `-stats-json=<path>` writes it together with the answer and the
sizes and times of the run (see [cli.md](cli.md#statistics-as-json)).
