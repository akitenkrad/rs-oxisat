//! Runs `Solver` alone on every `.cnf` file in a directory and reports totals.
//! Use it on sets where the reference DPLL of `propagation_bench` is too slow.
//!
//! usage: cargo run --release --example cdcl_bench -- <dir> [variant]
//!
//! Each file is parsed once; the timed region is `Solver` construction +
//! `add_clause` + `solve`. Every model is checked with `check_model`.
//!
//! `variant` selects `SolverOptions` for an ablation (default: MiniSat's defaults):
//! - `no-restarts`: `restart_first = i32::MAX` (the first `search` never restarts);
//! - `no-reduce`: `learntsize_factor = 1e9` (`reduce_db` never triggers);
//! - `geometric`: `luby_restart = false` (restart intervals 100, 200, 400, ...).

use std::fs::File;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use minisat_rs::dimacs;
use minisat_rs::{LBool, SolveResult, Solver, SolverOptions, check_model};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, variant) = match args.as_slice() {
        [dir] => (dir, "default"),
        [dir, v] => (dir, v.as_str()),
        _ => {
            eprintln!("usage: cdcl_bench <dir> [default|no-restarts|no-reduce|geometric]");
            return ExitCode::from(2);
        }
    };
    let defaults = SolverOptions::default();
    let opts = match variant {
        "default" => defaults,
        "no-restarts" => SolverOptions {
            restart_first: i32::MAX,
            ..defaults
        },
        "no-reduce" => SolverOptions {
            learntsize_factor: 1e9,
            ..defaults
        },
        "geometric" => SolverOptions {
            luby_restart: false,
            ..defaults
        },
        other => {
            eprintln!("unknown variant: {other}");
            return ExitCode::from(2);
        }
    };
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "cnf"))
            .collect(),
        Err(e) => {
            eprintln!("cannot read {dir}: {e}");
            return ExitCode::from(1);
        }
    };
    files.sort();
    if files.is_empty() {
        eprintln!("no .cnf files in {dir}");
        return ExitCode::from(1);
    }

    let mut time = Duration::ZERO;
    let mut max_time = Duration::ZERO;
    let mut slowest = String::new();
    let (mut restarts, mut reduce_dbs, mut removed_learnts, mut gcs) = (0u64, 0u64, 0u64, 0u64);
    let (mut decisions, mut conflicts, mut propagations, mut learnts, mut learnt_literals) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let (mut sat, mut unsat) = (0usize, 0usize);
    let mut bad_models = Vec::new();

    for path in &files {
        let cnf = match File::open(path)
            .map_err(|e| e.to_string())
            .and_then(|f| dimacs::parse_reader(f).map_err(|e| e.to_string()))
        {
            Ok((cnf, _warnings)) => cnf,
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                return ExitCode::from(1);
            }
        };

        let t = Instant::now();
        let mut s = Solver::with_options(opts);
        for _ in 0..cnf.num_vars {
            s.new_var();
        }
        for c in &cnf.clauses {
            if !s.add_clause(c) {
                break;
            }
        }
        let result = s.solve();
        let elapsed = t.elapsed();
        time += elapsed;
        if elapsed > max_time {
            max_time = elapsed;
            slowest = path.file_name().unwrap().to_string_lossy().into_owned();
        }

        let st = s.stats();
        decisions += st.decisions;
        conflicts += st.conflicts;
        propagations += st.propagations;
        learnts += st.learnts;
        learnt_literals += st.learnt_literals;
        restarts += st.restarts;
        reduce_dbs += st.reduce_dbs;
        removed_learnts += st.removed_learnts;
        gcs += st.gcs;
        if result == SolveResult::Sat {
            sat += 1;
            let model: Vec<bool> = s.model().iter().map(|&v| v == LBool::True).collect();
            if check_model(&cnf, &model).is_err() {
                bad_models.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        } else {
            unsat += 1;
        }
    }

    println!("{dir}: {} files ({sat} SAT, {unsat} UNSAT), options: {variant}", files.len());
    println!();
    println!("| solver | total time (ms) | decisions | conflicts | propagations | learnts | learnt literals | avg learnt size |");
    println!("|---|---:|---:|---:|---:|---:|---:|---:|");
    println!(
        "| Solver (CDCL, VSIDS, restarts, reduceDB) | {:.1} | {decisions} | {conflicts} | {propagations} | {learnts} | {learnt_literals} | {:.2} |",
        time.as_secs_f64() * 1e3,
        learnt_literals as f64 / learnts.max(1) as f64
    );
    println!();
    println!("| restarts | reduce_dbs | removed learnts | GCs | max time per instance (ms) | slowest |");
    println!("|---:|---:|---:|---:|---:|---|");
    println!(
        "| {restarts} | {reduce_dbs} | {removed_learnts} | {gcs} | {:.1} | {slowest} |",
        max_time.as_secs_f64() * 1e3
    );
    println!();
    println!("model check: {} bad models", bad_models.len());
    for m in &bad_models {
        println!("  {m}");
    }
    if bad_models.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) }
}
