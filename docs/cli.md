**English** | [日本語](cli.ja.md)

# Command line

```text
oxisat [OPTIONS] [FILE]
```

`oxisat` reads a DIMACS CNF from `FILE`, or from standard input when `FILE` is absent,
solves it and prints the result in SAT-competition format. Build it with
`cargo build --release`; the binary is `target/release/oxisat`.

## Usage text

`oxisat -h` (or `--help`) prints:

```text
usage: oxisat [OPTIONS] [FILE]

Reads a DIMACS CNF from FILE, or stdin if absent.
Exit code: 10 = SATISFIABLE, 20 = UNSATISFIABLE, 0 = UNKNOWN (budget used up), 1 = error.

Proof output:
  --proof <path>, --proof=<path>  write a DRAT proof to <path>
  --proof-format text|binary      DRAT format (default: text)

Options (MiniSat 2.2 core syntax and defaults):
  -rnd-init, -no-rnd-init      randomise the initial activity (default: off)
  -luby, -no-luby              Luby restart sequence (default: on)
  -rnd-freq=<double> [0, 1]    random decision frequency (default: 0)
  -rnd-seed=<double> (0, inf)  random seed (default: 91648253)
  -var-decay=<double> (0, 1)   variable activity decay (default: 0.95)
  -cla-decay=<double> (0, 1)   clause activity decay (default: 0.999)
  -rinc=<double> (1, inf)      restart interval increase factor (default: 2)
  -gc-frac=<double> (0, inf)   wasted fraction that triggers GC (default: 0.2)
  -rfirst=<int32> [1, imax]    base restart interval (default: 100)
  -ccmin-mode=<int32> [0, 2]   conflict clause minimisation (default: 2)
  -phase-saving=<int32> [0, 2] phase saving level (default: 2)

Components (defaults are MiniSat 2.2's):
  -branch=vsids|vmtf           decision heuristic (default: vsids)
  -restart=luby|glucose        restart policy (default: luby)
  -reduce=activity|lbd         learnt-clause reduction (default: activity)
  -glucose-k=<double> (0, inf) glucose restart factor K (default: 0.8)
  -glucose-r=<double> (0, inf) glucose blocking factor R (default: 1.4)
  -reduce-first=<int32> [1, imax] lbd: conflicts before the first reduction (default: 2000)
  -reduce-inc=<int32> [0, imax]   lbd: interval growth in conflicts (default: 300)

Limits (not in MiniSat's main; prints s UNKNOWN when one is reached):
  -conf-budget=<int64> [0, imax] stop after about this many conflicts (default: none)
  -prop-budget=<int64> [0, imax] stop after about this many propagations (default: none)
```

## Input

DIMACS CNF: `c` comment lines and blank lines anywhere, an optional `p cnf <vars> <clauses>`
header, clauses terminated by `0` (a clause may span several lines, and several clauses
may share a line). Parsing stops at a line starting with `%`, so SATLIB files are read
as they are. A missing final `0`, or a clause or variable count that differs from the
header, is reported as a `c warning:` line and does not stop the run. An empty clause
makes the formula UNSAT.

As in MiniSat's `core/Main.cc`, variables are created on demand up to the largest
index seen; variables declared in the header but never used are reported `false` in
the model.

## MiniSat-style options

The search options use MiniSat 2.2's `core` syntax: `-name=value`, and `-name` /
`-no-name` for booleans. Names, defaults and ranges are MiniSat's (`[` `]` are
inclusive bounds, `(` `)` exclusive). A value out of range, a malformed value or an
unknown option is an error (exit code 1).

| option | `SolverOptions` field | meaning |
|---|---|---|
| `-var-decay` | `var_decay` | variable activity decay |
| `-cla-decay` | `clause_decay` | clause activity decay |
| `-rnd-freq` | `random_var_freq` | frequency of random decisions |
| `-rnd-seed` | `random_seed` | seed of MiniSat's pseudo-random generator |
| `-ccmin-mode` | `ccmin_mode` | learnt-clause minimisation: 0 none, 1 basic, 2 deep |
| `-phase-saving` | `phase_saving` | 0 none, 1 limited, 2 full |
| `-rnd-init` / `-no-rnd-init` | `rnd_init_act` | small random initial activities |
| `-luby` / `-no-luby` | `luby_restart` | Luby restart sequence, otherwise geometric |
| `-rfirst` | `restart_first` | base restart interval in conflicts |
| `-rinc` | `restart_inc` | restart interval increase factor |
| `-gc-frac` | `garbage_frac` | wasted arena fraction that triggers garbage collection |

## Component options

The same syntax chooses the components (see [components.md](components.md)). The
defaults are MiniSat 2.2's, and with them the search is exactly that of C++ MiniSat 2.2.0.

| option | values | default |
|---|---|---|
| `-branch` | `vsids`, `vmtf` | `vsids` |
| `-restart` | `luby`, `glucose` | `luby` |
| `-reduce` | `activity`, `lbd` | `activity` |

Constants of the non-default components:

| option | used by | default |
|---|---|---|
| `-glucose-k` | `-restart=glucose`: restart when the recent mean LBD times K exceeds the global mean | 0.8 |
| `-glucose-r` | `-restart=glucose`: block a restart when the trail is longer than R times its recent mean | 1.4 |
| `-reduce-first` | `-reduce=lbd`: conflicts before the first reduction | 2000 |
| `-reduce-inc` | `-reduce=lbd`: growth of the interval between reductions, in conflicts | 300 |

The default components ignore these constants. Each of the eight combinations is a
separately compiled (monomorphised) solver.

## Limits

`-conf-budget=<n>` and `-prop-budget=<n>` stop the search after about `n` conflicts or
`n` propagations (the library's `solve_limited` with `set_conflict_budget` /
`set_propagation_budget`; see [library.md](library.md#limited-solving)). The limits are
checked before each decision, so the search may overshoot a conflict budget by a few
conflicts. When a limit is reached the statistics are printed as usual, followed by
`s UNKNOWN`, and the exit code is 0, as MiniSat's `main` does for an indeterminate
answer. MiniSat's `main` has no such options (it has `-cpu-lim` and `-mem-lim`).
Without them the search is the plain `solve`, unchanged.

## Proof options

`--proof <path>` (or `--proof=<path>`) writes a DRAT proof to `<path>`, in the format
given by `--proof-format text|binary` (default `text`). These two options use a double
dash so that they cannot clash with MiniSat's single-dash options, and they may appear
anywhere on the command line. `--proof-format` without `--proof` is an error. The proof
is also written (and closed) when the answer is SAT. Writing the proof does not change
the search or its statistics. The proof can be checked with drat-trim:

```bash
target/release/oxisat --proof out.drat file.cnf
drat-trim file.cnf out.drat
```

## Output

Statistics are printed as `c` lines, then the answer. For example:

```text
c variables:    3
c clauses:      3
c parse time:   0.000026 s
c components:   vsids luby activity
c solver vars:  3
c decisions:    1
c rnd decisions: 0
c propagations: 3
c conflicts:    0
c learnts:      0
c learnt lits:  0
c max lits:     0
c restarts:     0
c reduce dbs:   0
c removed lrnt: 0
c gcs:          1
c solve time:   0.000002 s
s SATISFIABLE
v -1 2 -3 0
```

| line | meaning |
|---|---|
| `c warning:` | a parser warning (if any) |
| `c variables`, `c clauses` | the input's variable count and clause count |
| `c components` | the chosen branching, restart and reduction components |
| `c solver vars` | variables created by the solver |
| `c decisions`, `c rnd decisions` | decisions, and how many of them were random |
| `c propagations`, `c conflicts` | as counted by MiniSat |
| `c learnts`, `c learnt lits`, `c max lits` | learnt clauses and their literals |
| `c restarts`, `c reduce dbs`, `c removed lrnt` | restarts, database reductions, learnt clauses removed |
| `c gcs` | garbage collections of the clause arena |
| `s SATISFIABLE` + `v ... 0` | a model, in lines of about 80 characters, ending with `0` |
| `s UNSATISFIABLE` | no model exists |
| `s UNKNOWN` | a limit (`-conf-budget`, `-prop-budget`) was reached first |

Every model is checked against the input before it is printed.

## Exit codes

| code | meaning |
|---|---|
| 10 | SATISFIABLE |
| 20 | UNSATISFIABLE |
| 0 | UNKNOWN: a limit was reached |
| 1 | error: bad option, unreadable or malformed input, or a failure to write the proof (reported after the answer) |

`-h` / `--help` exits with 0.

## Tracing

Setting the environment variable `OXISAT_TRACE=1` makes the solver print every
decision, conflict and learnt clause to standard error. It is meant for debugging small
instances.
