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
Exit code: 10 = SATISFIABLE, 20 = UNSATISFIABLE, 0 = UNKNOWN (a limit was reached), 1 = error.

Proof output:
  --proof <path>, --proof=<path>  write a DRAT proof to <path>
  --proof-format text|binary      DRAT format (default: text)
  --lrat <path>, --lrat=<path>    write an LRAT proof to <path> (not with --proof)
  --lrat-format text|binary       LRAT format (default: text)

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

Preprocessing (MiniSat 2.2 simp; off by default here, on by default in MiniSat simp):
  -pre, -no-pre                variable elimination before the search (default: off)
  -elim, -no-elim              perform variable elimination (default: on)
  -asymm, -no-asymm            shrink clauses by asymmetric branching (default: off)
  -rcheck, -no-rcheck          check if a clause is already implied (default: off)
  -grow=<int32>                allow elimination to grow the clause count by this (default: 0)
  -cl-lim=<int32> [-1, imax]   no resolvent longer than this; -1 = no limit (default: 20)
  -sub-lim=<int32> [-1, imax]  no subsumption against longer clauses; -1 = no limit (default: 1000)
  -simp-gc-frac=<double> (0, inf) wasted fraction that triggers GC while preprocessing (default: 0.5)

Limits (not in MiniSat's main; prints s UNKNOWN when one is reached):
  -conf-budget=<int64> [0, imax] stop after about this many conflicts (default: none)
  -prop-budget=<int64> [0, imax] stop after about this many propagations (default: none)
  -time-limit=<double> (0, inf)  stop after this many seconds, wall clock (default: none)

Output:
  -verb=<int32> [0, 2]         0 = answer only, 1 = statistics, 2 = progress table (default: 1)
  -stats-json=<path>           write the answer and the statistics as JSON to <path>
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
`set_propagation_budget`; see [library.md](library.md#limited-solving)).
`-time-limit=<seconds>` stops it once that much **wall-clock** time has passed since the
program started (parsing and loading the clauses included; the library's
`set_time_budget` is given what is left). The limits are checked before each decision
and after each restart, so the search may overshoot a conflict budget by a few
conflicts, and a time limit by the length of one such stretch. When a limit is reached
the statistics are printed as usual, followed by `s UNKNOWN`, and the exit code is 0,
as MiniSat's `main` does for an indeterminate answer. Without these options the search
is the plain `solve`, unchanged.

MiniSat's `main` has no conflict or propagation budget. It has `-cpu-lim=<seconds>`,
which limits the **CPU time** of the process with `setrlimit` and prints
`INDETERMINATE` when the limit's signal arrives, and `-mem-lim`. `-time-limit` measures
wall-clock time instead (`std::time::Instant`), which also counts time the process
spends waiting for the CPU; there is no memory limit.

## Preprocessing

`-pre` switches on variable elimination, MiniSat 2.2's `simp` preprocessor (the
library's `enable_preprocessing`; see [library.md](library.md#preprocessing-variable-elimination)).
After loading the clauses the solver runs `eliminate(true)` once, as MiniSat's
`simp/Main.cc` does, and reports UNSAT at once if that finds the clause set
unsatisfiable; then it searches as usual. The options are those of MiniSat's `simp`
binary, with the same names, defaults and ranges:

| option | `SimpOptions` field | meaning | default |
|---|---|---|---|
| `-pre` / `-no-pre` | (`enable_preprocessing`) | preprocess at all | **off** |
| `-elim` / `-no-elim` | `use_elim` | variable elimination | on |
| `-asymm` / `-no-asymm` | `use_asymm` | shrink clauses by asymmetric branching | off |
| `-rcheck` / `-no-rcheck` | `use_rcheck` | drop a clause that unit propagation shows implied | off |
| `-grow=<int32>` | `grow` | allow an elimination to grow the clause count by this | 0 |
| `-cl-lim=<int32> [-1, imax]` | `clause_lim` | no resolvent longer than this (-1: no limit) | 20 |
| `-sub-lim=<int32> [-1, imax]` | `subsumption_lim` | no subsumption check against longer clauses (-1: no limit) | 1000 |
| `-simp-gc-frac=<double> (0, inf)` | `simp_garbage_frac` | wasted arena fraction that triggers GC while preprocessing | 0.5 |

**The default differs from MiniSat's `simp` binary**, which preprocesses unless given
`-no-pre`: oxisat's default is `-no-pre`, so that its default output and search stay
those of MiniSat's `core` binary (and `scripts/compare-minisat.sh` keeps comparing with
it). With `-pre`, the search equals that of MiniSat's `simp` binary with its defaults:
on the SATLIB sets checked, the answer and the conflict, decision and propagation
counts, and the number of eliminated variables, are identical (see
[verification.md](verification.md#scriptscompare-minisat-simpsh-exactness-against-minisat-simp)).
MiniSat's `-dimacs=<file>` (write the simplified CNF and stop) is not implemented.
The limits (`-conf-budget`, `-prop-budget`, `-time-limit`) apply to the search, not to
the preprocessing.

With `-pre` and `-verb=1` or more, two lines follow `c parse time`, and one more follows
`c gcs`:

```text
c |  Eliminated clauses:           0.01 Mb
c simp time:    0.000412 s
...
c elim vars:    37
```

`c |  Eliminated clauses` is MiniSat's line (the size of the clauses kept to extend the
model), printed only when some variable was eliminated; `c simp time` is the
preprocessing time; `c elim vars` the number of eliminated variables (MiniSat's
`eliminated_vars`, which its `simp` binary does not print). Without `-pre` none of these
lines is printed. A proof (`--proof`) with `-pre` also contains the preprocessing's
resolvents and deletions, and drat-trim verifies it.

## Verbosity

`-verb=<n>` sets how much is printed, as MiniSat's `-verb` (`0=silent, 1=some,
2=more`, range [0, 2]):

| `-verb` | output |
|---|---|
| `0` | the answer only (`s` and `v` lines), and parser warnings |
| `1` (default) | the statistics as `c` lines, then the answer: the output described below, unchanged from earlier versions |
| `2` | as `1`, plus MiniSat's progress table while solving |

With `-verb=2` the table comes after `c parse time` and before `c components`, and each
line is MiniSat's line preceded by `c `, so that the output stays in SAT-competition
format. It is written to standard output, where MiniSat's `printf` writes it, one line
at a time as the search goes. The header is printed when the search starts, a row after
conflicts 100, 250, 475, 812, ... (whenever MiniSat's learnt-clause limit grows), and
the closing rule when the search ends:

```text
c ============================[ Search Statistics ]==============================
c | Conflicts |          ORIGINAL         |          LEARNT          | Progress |
c |           |    Vars  Clauses Literals |    Limit  Clauses Lit/Cl |          |
c ===============================================================================
c |       100 |     250     1065     3195 |      390      100     13 |  0.002 % |
c |       250 |     250     1065     3195 |      429      250     13 |  0.002 % |
c ...
c ===============================================================================
```

The rows are those of C++ MiniSat 2.2.0 at `-verb=1`, character for character, with the
default components (the columns are described in [library.md](library.md#progress-reports)).
With `-reduce=lbd` there is no learnt-clause limit, and the `Limit` column shows `-`.

MiniSat prints its table at verbosity 1, its default; oxisat's default output never had
it. In MiniSat's terms the default output (`-verb=1`) corresponds to the statistics part
of MiniSat's verbosity 1 (problem size and parse time before the search, the counters
after it) without the table, and `-verb=0` to MiniSat's verbosity 0 (the answer only).
To keep the default output as it was, the table moved to level 2. MiniSat's own level 2
adds nothing to the core solver's output.

## Statistics as JSON

`-stats-json=<path>` writes the answer and the statistics of the run to `<path>` as one
JSON object (and a newline), whatever `-verb` is:

```json
{"result":"UNSATISFIABLE","exit_code":20,"variables":42,"clauses":133,"solver_vars":42,
 "components":"vsids luby activity","conf_budget":null,"prop_budget":null,"time_limit":null,
 "parse_time":0.000123,"solve_time":0.002772,
 "stats":{"decisions":2357,"rnd_decisions":0,"propagations":26558,"conflicts":1898,
          "learnts":1897,"learnt_literals":21178,"max_literals":23950,"tot_literals":21178,
          "restarts":12,"reduce_dbs":47,"removed_learnts":1838,"gcs":48}}
```

For the pigeonhole formula PHP(7, 6) (wrapped here; the file has it on one line).

| member | meaning |
|---|---|
| `result` | `SATISFIABLE`, `UNSATISFIABLE` or `UNKNOWN` |
| `exit_code` | 10, 20 or 0 |
| `variables`, `clauses` | the input's variable count (header) and clause count |
| `solver_vars` | variables created by the solver |
| `components` | as the `c components` line |
| `conf_budget`, `prop_budget`, `time_limit` | the limits given, or `null` |
| `parse_time`, `solve_time` | seconds |
| `stats` | every field of the library's `Stats`, named as the field (`Stats::to_json`) |
| `simp_time`, `simp` | only with `-pre`: the preprocessing time in seconds, and every field of the library's `SimpStats` (`SimpStats::to_json`) |

The file is written after the answer is printed; a failure to write it is reported then,
and the exit code is 1.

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

`--lrat <path>` (or `--lrat=<path>`) writes an LRAT proof instead, in the format given
by `--lrat-format text|binary` (default `text`); see
[library.md](library.md#lrat-proofs) for what it contains. The input clauses take the
IDs 1, 2, … in the order of the file (every clause counts, including those the solver
drops as tautologies or satisfied), and the derived clauses the IDs after the file's
clause count, so the proof is checked against the file as it is. `--lrat-format` without
`--lrat` is an error, and so is `--lrat` together with `--proof` (exit code 1): one run
writes one proof. As with DRAT, the proof is also written when the answer is SAT, it
does not change the search or its statistics, and it works with `-pre`. The text format
can be checked with `lrat-check` from the drat-trim repository:

```bash
target/release/oxisat --lrat out.lrat file.cnf
lrat-check file.cnf out.lrat    # prints "c VERIFIED"
```

`lrat-check` reads the text format only; a binary proof can be decoded to text first
(`scripts/check-lrat.sh` does this). Note that `lrat-check` accepts an empty clause
whose hints end without a conflict (see [verification.md](verification.md#scriptscheck-lratsh-lrat-proofs)).

## Output

Statistics are printed as `c` lines, then the answer (with the default `-verb=1`). For example:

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
| `c \|  Eliminated clauses`, `c simp time`, `c elim vars` | only with `-pre`; see [Preprocessing](#preprocessing) |
| `s SATISFIABLE` + `v ... 0` | a model, in lines of about 80 characters, ending with `0` |
| `s UNSATISFIABLE` | no model exists |
| `s UNKNOWN` | a limit (`-conf-budget`, `-prop-budget`, `-time-limit`) was reached first |

Every model is checked against the input before it is printed.

## Exit codes

| code | meaning |
|---|---|
| 10 | SATISFIABLE |
| 20 | UNSATISFIABLE |
| 0 | UNKNOWN: a limit was reached |
| 1 | error: bad option (including `--proof` with `--lrat`), unreadable or malformed input, or a failure to write the proof or the JSON file (reported after the answer) |

`-h` / `--help` exits with 0.

## Tracing

Setting the environment variable `OXISAT_TRACE=1` makes the solver print every
decision, conflict and learnt clause to standard error. It is meant for debugging small
instances.
