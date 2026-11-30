//! `oxisat [OPTIONS] [FILE]` — solve a DIMACS CNF and print the result in
//! SAT-competition format. Reads stdin when FILE is absent.
//!
//! The search options use MiniSat 2.2's `core` syntax (`-name=value`, and
//! `-name` / `-no-name` for booleans), with the same names, defaults and ranges:
//! `-var-decay`, `-cla-decay`, `-rnd-freq`, `-rnd-seed`, `-ccmin-mode`,
//! `-phase-saving`, `-rnd-init`, `-luby`, `-rfirst`, `-rinc`, `-gc-frac`.
//!
//! The components are chosen in the same syntax: `-branch=vsids|vmtf`,
//! `-restart=luby|glucose`, `-reduce=activity|lbd` (defaults: vsids, luby,
//! activity, i.e. MiniSat 2.2), plus the constants `-glucose-k`, `-glucose-r`,
//! `-reduce-first` and `-reduce-inc`. Each of the eight combinations is a separate
//! monomorphised `Solver<B, R, D>`, chosen by a `match` in `run`.
//!
//! A search can be limited with `-conf-budget=<n>`, `-prop-budget=<n>` and
//! `-time-limit=<seconds>` (no limit by default): the solver stops after about
//! that many conflicts or propagations, or once that much wall-clock time has
//! passed since the program started (`Solver::solve_limited`), prints
//! `s UNKNOWN` and exits with 0, as MiniSat's `main` does for an indeterminate
//! answer. Without them the solver runs `Solver::solve`, as before.
//!
//! `-verb=<0..2>` (default 1) sets how much is printed: 0 only the answer (and
//! parser warnings), 1 the statistics as `c` lines (the output of earlier
//! versions), 2 also MiniSat's progress table, as `c` lines on stdout, while
//! solving. `-stats-json=<path>` writes the answer and the statistics as JSON.
//!
//! Variable elimination, MiniSat 2.2's `simp` preprocessor, is switched on with
//! `-pre` (off by default, unlike MiniSat's `simp` binary, so that the default
//! output stays that of MiniSat's `core`), with MiniSat's `simp` options
//! `-elim`, `-asymm`, `-rcheck`, `-grow`, `-cl-lim`, `-sub-lim` and
//! `-simp-gc-frac`. With `-pre` the solver eliminates once after loading
//! (`Solver::eliminate(true)`, as `simp/Main.cc`), then searches.
//!
//! A DRAT proof is written with `--proof <path>` (or `--proof=<path>`), in the
//! format given by `--proof-format text|binary` (default `text`). These two
//! options use a double dash, so they cannot clash with MiniSat's single-dash
//! options; they may appear anywhere on the command line. The proof is also
//! written (and closed) when the answer is SAT.
//!
//! An LRAT proof is written instead with `--lrat <path>` (or `--lrat=<path>`)
//! and `--lrat-format text|binary` (default `text`). Its input clause IDs are
//! the positions of the clauses in the DIMACS file (1, 2, …), so the proof is
//! checked against the file as it is. `--proof` and `--lrat` cannot be combined.
//!
//! Exit codes: 10 = SAT, 20 = UNSAT, 0 = UNKNOWN (a budget was used up), 1 =
//! error (including a failure to write the proof, which is reported after the
//! answer).

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use oxisat::dimacs::{self, Cnf};
use oxisat::{
    ActivityReduction, BranchHeuristic, DratFormat, DratWriter, Glucose, LBool, LbdReduction, LratFormat, LratWriter, Luby, ProgressTable,
    ReductionPolicy, RestartPolicy, SimpOptions, SolveResult, Solver, SolverOptions, Vmtf, Vsids, check_model,
};

const LINE_WIDTH: usize = 80;

const USAGE: &str = "usage: oxisat [OPTIONS] [FILE]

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
  -stats-json=<path>           write the answer and the statistics as JSON to <path>";

/// The decision heuristic chosen with `-branch`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Branch {
    #[default]
    Vsids,
    Vmtf,
}

/// The restart policy chosen with `-restart`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Restart {
    #[default]
    Luby,
    Glucose,
}

/// The reduction policy chosen with `-reduce`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Reduce {
    #[default]
    Activity,
    Lbd,
}

/// The component choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Components {
    branch: Branch,
    restart: Restart,
    reduce: Reduce,
}

impl Components {
    fn names(&self) -> String {
        let b = match self.branch {
            Branch::Vsids => "vsids",
            Branch::Vmtf => "vmtf",
        };
        let r = match self.restart {
            Restart::Luby => "luby",
            Restart::Glucose => "glucose",
        };
        let d = match self.reduce {
            Reduce::Activity => "activity",
            Reduce::Lbd => "lbd",
        };
        format!("{b} {r} {d}")
    }
}

/// The search limits chosen with `-conf-budget`, `-prop-budget` and `-time-limit`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Budgets {
    conflicts: Option<u64>,
    propagations: Option<u64>,
    /// Seconds of wall-clock time from the start of the program.
    time: Option<f64>,
}

impl Budgets {
    fn any(&self) -> bool {
        self.conflicts.is_some() || self.propagations.is_some() || self.time.is_some()
    }
}

/// What is printed: `-verb` and `-stats-json`.
#[derive(Clone, Debug, PartialEq)]
struct Report {
    verb: i32,
    stats_json: Option<String>,
}

impl Default for Report {
    fn default() -> Self {
        Report { verb: 1, stats_json: None }
    }
}

/// The preprocessing options: `-pre` and MiniSat's `simp` options.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pre {
    on: bool,
    opts: SimpOptions,
}

/// The proof options: the paths and the formats (DRAT and LRAT).
#[derive(Debug, Default, PartialEq)]
struct ProofOptions {
    path: Option<String>,
    format: DratFormat,
    lrat_path: Option<String>,
    lrat_format: LratFormat,
}

/// Takes the double-dash proof options out of `args`; returns them and the rest.
fn parse_proof_options(args: &[String]) -> Result<(ProofOptions, Vec<String>), String> {
    let mut p = ProofOptions::default();
    let (mut format_given, mut lrat_format_given) = (false, false);
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (a.as_str(), None),
        };
        if !matches!(name, "--proof" | "--proof-format" | "--lrat" | "--lrat-format") {
            rest.push(a.clone());
            continue;
        }
        let value = match inline {
            Some(v) => v,
            None => it.next().cloned().ok_or_else(|| format!("option {name} needs a value"))?,
        };
        match name {
            "--proof" | "--lrat" => {
                if value.is_empty() {
                    return Err(format!("option {name} needs a path"));
                }
                if name == "--proof" {
                    p.path = Some(value);
                } else {
                    p.lrat_path = Some(value);
                }
            }
            "--proof-format" => {
                p.format = match value.as_str() {
                    "text" => DratFormat::Text,
                    "binary" => DratFormat::Binary,
                    _ => return Err(format!("invalid proof format '{value}' (expected text or binary)")),
                };
                format_given = true;
            }
            _ => {
                p.lrat_format = match value.as_str() {
                    "text" => LratFormat::Text,
                    "binary" => LratFormat::Binary,
                    _ => return Err(format!("invalid LRAT format '{value}' (expected text or binary)")),
                };
                lrat_format_given = true;
            }
        }
    }
    if format_given && p.path.is_none() {
        return Err("--proof-format needs --proof".to_string());
    }
    if lrat_format_given && p.lrat_path.is_none() {
        return Err("--lrat-format needs --lrat".to_string());
    }
    if p.path.is_some() && p.lrat_path.is_some() {
        return Err("--proof and --lrat cannot be combined (one proof per run)".to_string());
    }
    Ok((p, rest))
}

/// The proof file of a run, if any.
enum ProofOut {
    Drat(DratWriter<File>),
    Lrat(LratWriter<File>),
}

/// Parses MiniSat-style options; returns the options and the remaining arguments.
#[allow(clippy::type_complexity)]
fn parse_options(args: &[String]) -> Result<(SolverOptions, Components, Budgets, Report, Pre, Vec<String>), String> {
    let mut o = SolverOptions::default();
    let mut pre = Pre::default();
    let mut comp = Components::default();
    let mut budgets = Budgets::default();
    let mut report = Report::default();
    let mut rest = Vec::new();
    for a in args {
        let Some(body) = a.strip_prefix('-').filter(|b| !b.is_empty()) else {
            rest.push(a.clone());
            continue;
        };
        let (name, value) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (body, None),
        };
        let double = |lo: f64, lo_incl: bool, hi: f64, hi_incl: bool| -> Result<f64, String> {
            let v: f64 = value
                .ok_or_else(|| format!("option -{name} needs a value"))?
                .parse()
                .map_err(|_| format!("invalid value in {a}"))?;
            let ok_lo = if lo_incl { v >= lo } else { v > lo };
            let ok_hi = if hi_incl { v <= hi } else { v < hi };
            if ok_lo && ok_hi {
                Ok(v)
            } else {
                Err(format!("value out of range in {a}"))
            }
        };
        let int = |lo: i32, hi: i32| -> Result<i32, String> {
            let v: i32 = value
                .ok_or_else(|| format!("option -{name} needs a value"))?
                .parse()
                .map_err(|_| format!("invalid value in {a}"))?;
            if (lo..=hi).contains(&v) {
                Ok(v)
            } else {
                Err(format!("value out of range in {a}"))
            }
        };
        let int64 = || -> Result<u64, String> {
            let v: i64 = value
                .ok_or_else(|| format!("option -{name} needs a value"))?
                .parse()
                .map_err(|_| format!("invalid value in {a}"))?;
            u64::try_from(v).map_err(|_| format!("value out of range in {a}"))
        };
        let choice = || value.ok_or_else(|| format!("option -{name} needs a value"));
        let flag = |on: bool| {
            if value.is_some() {
                Err(format!("option {a} takes no value"))
            } else {
                Ok(on)
            }
        };
        match name {
            "var-decay" => o.var_decay = double(0.0, false, 1.0, false)?,
            "cla-decay" => o.clause_decay = double(0.0, false, 1.0, false)?,
            "rnd-freq" => o.random_var_freq = double(0.0, true, 1.0, true)?,
            "rnd-seed" => o.random_seed = double(0.0, false, f64::INFINITY, false)?,
            "rinc" => o.restart_inc = double(1.0, false, f64::INFINITY, false)?,
            "gc-frac" => o.garbage_frac = double(0.0, false, f64::INFINITY, false)?,
            "rfirst" => o.restart_first = int(1, i32::MAX)?,
            "ccmin-mode" => o.ccmin_mode = int(0, 2)?,
            "phase-saving" => o.phase_saving = int(0, 2)?,
            "rnd-init" => o.rnd_init_act = flag(true)?,
            "no-rnd-init" => o.rnd_init_act = flag(false)?,
            "luby" => o.luby_restart = flag(true)?,
            "no-luby" => o.luby_restart = flag(false)?,
            "branch" => {
                comp.branch = match choice()? {
                    "vsids" => Branch::Vsids,
                    "vmtf" => Branch::Vmtf,
                    _ => return Err(format!("invalid value in {a} (expected vsids or vmtf)")),
                }
            }
            "restart" => {
                comp.restart = match choice()? {
                    "luby" => Restart::Luby,
                    "glucose" => Restart::Glucose,
                    _ => return Err(format!("invalid value in {a} (expected luby or glucose)")),
                }
            }
            "reduce" => {
                comp.reduce = match choice()? {
                    "activity" => Reduce::Activity,
                    "lbd" => Reduce::Lbd,
                    _ => return Err(format!("invalid value in {a} (expected activity or lbd)")),
                }
            }
            "glucose-k" => o.glucose_k = double(0.0, false, f64::INFINITY, false)?,
            "glucose-r" => o.glucose_r = double(0.0, false, f64::INFINITY, false)?,
            "reduce-first" => o.reduce_first = int(1, i32::MAX)? as u64,
            "reduce-inc" => o.reduce_inc = int(0, i32::MAX)? as u64,
            "conf-budget" => budgets.conflicts = Some(int64()?),
            "prop-budget" => budgets.propagations = Some(int64()?),
            "time-limit" => budgets.time = Some(double(0.0, false, f64::INFINITY, false)?),
            "pre" => pre.on = flag(true)?,
            "no-pre" => pre.on = flag(false)?,
            "elim" => pre.opts.use_elim = flag(true)?,
            "no-elim" => pre.opts.use_elim = flag(false)?,
            "asymm" => pre.opts.use_asymm = flag(true)?,
            "no-asymm" => pre.opts.use_asymm = flag(false)?,
            "rcheck" => pre.opts.use_rcheck = flag(true)?,
            "no-rcheck" => pre.opts.use_rcheck = flag(false)?,
            "grow" => pre.opts.grow = int(i32::MIN, i32::MAX)?,
            "cl-lim" => pre.opts.clause_lim = int(-1, i32::MAX)?,
            "sub-lim" => pre.opts.subsumption_lim = int(-1, i32::MAX)?,
            "simp-gc-frac" => pre.opts.simp_garbage_frac = double(0.0, false, f64::INFINITY, false)?,
            "verb" => report.verb = int(0, 2)?,
            "stats-json" => {
                let path = value.filter(|v| !v.is_empty()).ok_or_else(|| format!("option -{name} needs a path"))?;
                report.stats_json = Some(path.to_string());
            }
            _ => return Err(format!("unknown option {a}")),
        }
    }
    Ok((o, comp, budgets, report, pre, rest))
}

fn main() -> ExitCode {
    let start = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let parsed = parse_proof_options(&args).and_then(|(p, rest)| parse_options(&rest).map(|(o, c, b, r, pre, a)| (p, o, c, b, r, pre, a)));
    let (proof_opts, opts, comp, budgets, report, pre, args) = match parsed {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}\n{USAGE}");
            return ExitCode::from(1);
        }
    };
    if args.len() > 1 {
        eprintln!("{USAGE}");
        return ExitCode::from(1);
    }

    let parse_start = Instant::now();
    let parsed = match args.first() {
        Some(path) => match File::open(path) {
            Ok(f) => dimacs::parse_reader(f),
            Err(e) => {
                eprintln!("error: cannot open {path}: {e}");
                return ExitCode::from(1);
            }
        },
        None => dimacs::parse_reader(io::stdin().lock()),
    };
    let (cnf, warnings) = match parsed {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: parse failed: {e}");
            return ExitCode::from(1);
        }
    };
    let parse_time = parse_start.elapsed();

    let proof = match (&proof_opts.path, &proof_opts.lrat_path) {
        (Some(path), _) | (None, Some(path)) => match File::create(path) {
            Ok(f) if proof_opts.path.is_some() => Some(ProofOut::Drat(DratWriter::new(f, proof_opts.format))),
            Ok(f) => Some(ProofOut::Lrat(LratWriter::new(f, proof_opts.lrat_format))),
            Err(e) => {
                eprintln!("error: cannot create proof file {path}: {e}");
                return ExitCode::from(1);
            }
        },
        (None, None) => None,
    };

    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let input = Input {
        cnf: &cnf,
        warnings: &warnings,
        parse_secs: parse_time.as_secs_f64(),
        opts,
        comp,
        budgets,
        report,
        pre,
        start,
    };
    let code = match run(input, proof, &mut out) {
        Ok(code) => code,
        Err(e) => {
            let _ = out.flush();
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    if let Err(e) = out.flush() {
        eprintln!("error: {e}");
        return ExitCode::from(1);
    }
    ExitCode::from(code)
}

/// What `run` solves, and how.
struct Input<'a> {
    cnf: &'a Cnf,
    warnings: &'a [dimacs::ParseWarning],
    parse_secs: f64,
    opts: SolverOptions,
    comp: Components,
    budgets: Budgets,
    report: Report,
    pre: Pre,
    /// When the program started (`-time-limit` counts from here).
    start: Instant,
}

/// Picks the monomorphised solver for the component choice.
fn run(input: Input<'_>, proof: Option<ProofOut>, out: &mut impl Write) -> io::Result<u8> {
    let c = input.comp;
    match (c.branch, c.restart, c.reduce) {
        (Branch::Vsids, Restart::Luby, Reduce::Activity) => run_with::<Vsids, Luby, ActivityReduction>(input, proof, out),
        (Branch::Vsids, Restart::Luby, Reduce::Lbd) => run_with::<Vsids, Luby, LbdReduction>(input, proof, out),
        (Branch::Vsids, Restart::Glucose, Reduce::Activity) => run_with::<Vsids, Glucose, ActivityReduction>(input, proof, out),
        (Branch::Vsids, Restart::Glucose, Reduce::Lbd) => run_with::<Vsids, Glucose, LbdReduction>(input, proof, out),
        (Branch::Vmtf, Restart::Luby, Reduce::Activity) => run_with::<Vmtf, Luby, ActivityReduction>(input, proof, out),
        (Branch::Vmtf, Restart::Luby, Reduce::Lbd) => run_with::<Vmtf, Luby, LbdReduction>(input, proof, out),
        (Branch::Vmtf, Restart::Glucose, Reduce::Activity) => run_with::<Vmtf, Glucose, ActivityReduction>(input, proof, out),
        (Branch::Vmtf, Restart::Glucose, Reduce::Lbd) => run_with::<Vmtf, Glucose, LbdReduction>(input, proof, out),
    }
}

fn run_with<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(
    input: Input<'_>,
    proof: Option<ProofOut>,
    out: &mut impl Write,
) -> io::Result<u8> {
    let Input {
        cnf,
        warnings,
        parse_secs,
        opts,
        comp,
        budgets,
        report,
        pre,
        start,
    } = input;
    let stats_lines = report.verb >= 1;
    for w in warnings {
        writeln!(out, "c warning: {w}")?;
    }
    if stats_lines {
        writeln!(out, "c variables:    {}", cnf.num_vars)?;
        writeln!(out, "c clauses:      {}", cnf.clauses.len())?;
        writeln!(out, "c parse time:   {parse_secs:.6} s")?;
    }

    // As MiniSat's `core/Main.cc` with `Dimacs.h`: `readClause` creates variables
    // on demand, up to the largest index seen so far, before each clause is added
    // (the header's variable count is not used), and every clause is passed to
    // `addClause_` even after the solver became UNSAT.
    let mut solver = Solver::<B, R, D>::with_components(opts);
    if pre.on {
        solver.enable_preprocessing(pre.opts);
    }
    match proof {
        Some(ProofOut::Drat(p)) => solver.set_proof(Box::new(p)),
        // The input clause IDs are the clauses' positions in the file.
        Some(ProofOut::Lrat(p)) => solver.set_lrat(Box::new(p), cnf.clauses.len() as u64),
        None => {}
    }
    if report.verb >= 2 {
        // MiniSat prints the table with `printf`, to stdout; here each line is a
        // `c` line, written (and flushed) as it comes, after what is buffered.
        out.flush()?;
        solver.set_progress(Box::new(ProgressTable::new(io::stdout(), "c ")));
    }
    for clause in &cnf.clauses {
        for l in clause {
            while l.var().index() >= solver.num_vars() {
                solver.new_var();
            }
        }
        solver.add_clause(clause);
    }

    // With -pre, as simp/Main.cc: `eliminate(true)` (which starts with
    // `simplify()`); UNSAT if it fails ("Solved by simplification").
    let mut simp_secs = None;
    let simplified = if pre.on {
        let simp_start = Instant::now();
        let ok = solver.eliminate(true);
        let secs = simp_start.elapsed().as_secs_f64();
        simp_secs = Some(secs);
        if stats_lines {
            let words = solver.simp_stats().map_or(0, |s| s.elimclauses_words);
            if words > 0 {
                writeln!(out, "c |  Eliminated clauses:     {:10.2} Mb", (words * 4) as f64 / (1024.0 * 1024.0))?;
            }
            writeln!(out, "c simp time:    {secs:.6} s")?;
        }
        if report.verb >= 2 {
            out.flush()?;
        }
        ok
    } else {
        true
    };

    // Main.cc then calls `simplify()` and reports UNSAT ("Solved by unit
    // propagation") if it fails, before calling `solveLimited`. Without a limit
    // the search is `solve`; with one, `solve_limited` (`None` = UNKNOWN).
    let solve_start = Instant::now();
    let result = if !simplified || (!pre.on && !solver.simplify()) {
        Some(SolveResult::Unsat)
    } else if budgets.any() {
        solver.set_conflict_budget(budgets.conflicts);
        solver.set_propagation_budget(budgets.propagations);
        // The time limit counts from the start of the program: what parsing and
        // loading took is subtracted (an exhausted limit stops at the first check).
        solver.set_time_budget(
            budgets
                .time
                .map(|t| Duration::try_from_secs_f64(t).unwrap_or(Duration::MAX).saturating_sub(start.elapsed())),
        );
        solver.solve_limited(&[])
    } else {
        Some(solver.solve())
    };
    let solve_secs = solve_start.elapsed().as_secs_f64();
    // Flush and close the proof before reporting; a write error is reported
    // after the answer (exit code 1).
    let proof_result = solver.flush_proof().and(solver.flush_lrat());
    drop(solver.take_proof());
    drop(solver.take_lrat());
    drop(solver.take_progress());

    let stats = solver.stats();
    if stats_lines {
        writeln!(out, "c components:   {}", comp.names())?;
        writeln!(out, "c solver vars:  {}", solver.num_vars())?;
        writeln!(out, "c decisions:    {}", stats.decisions)?;
        writeln!(out, "c rnd decisions: {}", stats.rnd_decisions)?;
        writeln!(out, "c propagations: {}", stats.propagations)?;
        writeln!(out, "c conflicts:    {}", stats.conflicts)?;
        writeln!(out, "c learnts:      {}", stats.learnts)?;
        writeln!(out, "c learnt lits:  {}", stats.learnt_literals)?;
        writeln!(out, "c max lits:     {}", stats.max_literals)?;
        writeln!(out, "c restarts:     {}", stats.restarts)?;
        writeln!(out, "c reduce dbs:   {}", stats.reduce_dbs)?;
        writeln!(out, "c removed lrnt: {}", stats.removed_learnts)?;
        writeln!(out, "c gcs:          {}", stats.gcs)?;
        if let Some(ss) = solver.simp_stats() {
            writeln!(out, "c elim vars:    {}", ss.eliminated_vars)?;
        }
        writeln!(out, "c solve time:   {solve_secs:.6} s")?;
    }

    let (answer, code) = match result {
        Some(SolveResult::Sat) => ("SATISFIABLE", 10),
        Some(SolveResult::Unsat) => ("UNSATISFIABLE", 20),
        None => ("UNKNOWN", 0),
    };
    match result {
        Some(SolveResult::Sat) => {
            // Variables declared in the header but never used are unknown to the
            // solver (as in MiniSat); they are reported false.
            let mut model: Vec<bool> = solver.model().iter().map(|&v| v == LBool::True).collect();
            model.resize(cnf.num_vars.max(model.len()), false);
            if let Err(i) = check_model(cnf, &model) {
                panic!("internal error: model falsifies clause #{i} (0-based)");
            }
            writeln!(out, "s {answer}")?;
            write_model(out, &model)?;
        }
        _ => writeln!(out, "s {answer}")?,
    }
    proof_result.map_err(|e| io::Error::new(e.kind(), format!("writing the proof failed: {e}")))?;
    if let Some(path) = &report.stats_json {
        let json = stats_json(&StatsReport {
            answer,
            exit_code: code,
            cnf,
            solver_vars: solver.num_vars(),
            components: &comp.names(),
            budgets,
            parse_secs,
            solve_secs,
            stats_json: &stats.to_json(),
            simp: solver.simp_stats().map(|s| (s.to_json(), simp_secs.unwrap_or(0.0))),
        });
        std::fs::write(path, json + "\n").map_err(|e| io::Error::new(e.kind(), format!("writing {path} failed: {e}")))?;
    }
    Ok(code)
}

/// What `-stats-json` writes.
struct StatsReport<'a> {
    answer: &'a str,
    exit_code: u8,
    cnf: &'a Cnf,
    solver_vars: usize,
    components: &'a str,
    budgets: Budgets,
    parse_secs: f64,
    solve_secs: f64,
    /// `Stats::to_json`.
    stats_json: &'a str,
    /// With `-pre`: `SimpStats::to_json` and the preprocessing time.
    simp: Option<(String, f64)>,
}

/// The `-stats-json` object (hand-written JSON; every string here is plain ASCII
/// without quotes or backslashes, so nothing needs escaping).
fn stats_json(r: &StatsReport<'_>) -> String {
    fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
        v.map_or_else(|| "null".to_string(), |x| x.to_string())
    }
    let simp = match &r.simp {
        Some((json, secs)) => format!(",\"simp_time\":{secs:.6},\"simp\":{json}"),
        None => String::new(),
    };
    format!(
        "{{\"result\":\"{}\",\"exit_code\":{},\"variables\":{},\"clauses\":{},\"solver_vars\":{},\"components\":\"{}\",\"conf_budget\":{},\"prop_budget\":{},\"time_limit\":{},\"parse_time\":{:.6},\"solve_time\":{:.6},\"stats\":{}{}}}",
        r.answer,
        r.exit_code,
        r.cnf.num_vars,
        r.cnf.clauses.len(),
        r.solver_vars,
        r.components,
        opt(r.budgets.conflicts),
        opt(r.budgets.propagations),
        opt(r.budgets.time),
        r.parse_secs,
        r.solve_secs,
        r.stats_json,
        simp
    )
}

/// Writes `v` lines no wider than about [`LINE_WIDTH`] characters, ending with `0`.
fn write_model(out: &mut impl Write, model: &[bool]) -> io::Result<()> {
    let tokens = model
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            let d = i as i64 + 1;
            if b { d } else { -d }
        })
        .map(|d| d.to_string())
        .chain(std::iter::once("0".to_string()));
    let mut line = String::from("v");
    for tok in tokens {
        if line.len() + 1 + tok.len() > LINE_WIDTH && line.len() > 1 {
            writeln!(out, "{line}")?;
            line = String::from("v");
        }
        line.push(' ');
        line.push_str(&tok);
    }
    writeln!(out, "{line}")
}
