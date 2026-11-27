//! `rs-minisat [FILE]` — solve a DIMACS CNF and print the result in
//! SAT-competition format. Reads stdin when FILE is absent.
//!
//! Exit codes: 10 = SAT, 20 = UNSAT, 1 = error.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::time::Instant;

use minisat_rs::dimacs::{self, Cnf};
use minisat_rs::{LBool, SolveResult, Solver, check_model};

const LINE_WIDTH: usize = 80;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("usage: rs-minisat [FILE]\n\nReads a DIMACS CNF from FILE, or stdin if absent.");
        println!("Exit code: 10 = SATISFIABLE, 20 = UNSATISFIABLE, 1 = error.");
        return ExitCode::SUCCESS;
    }
    if args.len() > 1 {
        eprintln!("usage: rs-minisat [FILE]");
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

    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let code = match run(&cnf, &warnings, parse_time.as_secs_f64(), &mut out) {
        Ok(code) => code,
        Err(e) => {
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

fn run(cnf: &Cnf, warnings: &[dimacs::ParseWarning], parse_secs: f64, out: &mut impl Write) -> io::Result<u8> {
    for w in warnings {
        writeln!(out, "c warning: {w}")?;
    }
    writeln!(out, "c variables:    {}", cnf.num_vars)?;
    writeln!(out, "c clauses:      {}", cnf.clauses.len())?;
    writeln!(out, "c parse time:   {parse_secs:.6} s")?;

    let mut solver = Solver::new();
    let vars: Vec<_> = (0..cnf.num_vars).map(|_| solver.new_var()).collect();
    debug_assert!(vars.iter().enumerate().all(|(i, v)| v.index() == i));
    for clause in &cnf.clauses {
        if !solver.add_clause(clause) {
            break;
        }
    }

    let solve_start = Instant::now();
    let result = solver.solve();
    let solve_secs = solve_start.elapsed().as_secs_f64();

    let stats = solver.stats();
    writeln!(out, "c decisions:    {}", stats.decisions)?;
    writeln!(out, "c propagations: {}", stats.propagations)?;
    writeln!(out, "c conflicts:    {}", stats.conflicts)?;
    writeln!(out, "c learnts:      {}", stats.learnts)?;
    writeln!(out, "c learnt lits:  {}", stats.learnt_literals)?;
    writeln!(out, "c restarts:     {}", stats.restarts)?;
    writeln!(out, "c reduce dbs:   {}", stats.reduce_dbs)?;
    writeln!(out, "c removed lrnt: {}", stats.removed_learnts)?;
    writeln!(out, "c gcs:          {}", stats.gcs)?;
    writeln!(out, "c solve time:   {solve_secs:.6} s")?;

    match result {
        SolveResult::Sat => {
            let model: Vec<bool> = solver.model().iter().map(|&v| v == LBool::True).collect();
            if let Err(i) = check_model(cnf, &model) {
                panic!("internal error: model falsifies clause #{i} (0-based)");
            }
            writeln!(out, "s SATISFIABLE")?;
            write_model(out, &model)?;
            Ok(10)
        }
        SolveResult::Unsat => {
            writeln!(out, "s UNSATISFIABLE")?;
            Ok(20)
        }
    }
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
