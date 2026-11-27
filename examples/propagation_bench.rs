//! Compares unit-propagation speed of the reference DPLL (clause rescanning) and
//! `Solver` (two watched literals) on every `.cnf` file in a directory.
//!
//! usage: cargo run --release --example propagation_bench -- <dir>
//!
//! Each file is parsed once; the timed region is `reference::solve_with_stats` for
//! the reference, and `Solver` construction + `add_clause` + `solve` for `Solver`.
//! Both solve the same search tree, which is also checked here (conflicts equal;
//! decisions equal on UNSAT, `Solver >= reference` on SAT).

use std::fs::File;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use minisat_rs::dimacs::{self, Cnf};
use minisat_rs::{SolveResult, Solver, Stats, check_model, reference};

#[derive(Default)]
struct Totals {
    time: Duration,
    decisions: u64,
    conflicts: u64,
    propagations: u64,
}

impl Totals {
    fn add(&mut self, time: Duration, s: &Stats) {
        self.time += time;
        self.decisions += s.decisions;
        self.conflicts += s.conflicts;
        self.propagations += s.propagations;
    }

    fn ns_per_prop(&self) -> f64 {
        self.time.as_nanos() as f64 / self.propagations as f64
    }
}

fn solve_with_solver(cnf: &Cnf) -> (bool, Vec<bool>, Stats) {
    let mut s = Solver::new();
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        if !s.add_clause(c) {
            break;
        }
    }
    let sat = s.solve() == SolveResult::Sat;
    let model = s.model().iter().map(|&v| v == minisat_rs::LBool::True).collect();
    (sat, model, *s.stats())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir] = args.as_slice() else {
        eprintln!("usage: propagation_bench <dir>");
        return ExitCode::from(2);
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

    let mut reference_totals = Totals::default();
    let mut solver_totals = Totals::default();
    let (mut sat, mut unsat) = (0usize, 0usize);
    let mut mismatches = Vec::new();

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

        let mut ref_stats = Stats::default();
        let t = Instant::now();
        let ref_model = reference::solve_with_stats(&cnf, &mut ref_stats);
        reference_totals.add(t.elapsed(), &ref_stats);

        let t = Instant::now();
        let (ours_sat, model, stats) = solve_with_solver(&cnf);
        solver_totals.add(t.elapsed(), &stats);

        let name = path.file_name().unwrap().to_string_lossy();
        if ours_sat != ref_model.is_some() {
            mismatches.push(format!("{name}: verdict differs"));
        }
        if ours_sat {
            sat += 1;
            if check_model(&cnf, &model).is_err() {
                mismatches.push(format!("{name}: bad model"));
            }
        } else {
            unsat += 1;
        }
        let decisions_ok = if ours_sat {
            stats.decisions >= ref_stats.decisions
        } else {
            stats.decisions == ref_stats.decisions
        };
        if stats.conflicts != ref_stats.conflicts || !decisions_ok {
            mismatches.push(format!(
                "{name}: search tree differs (conflicts {} vs {}, decisions {} vs {})",
                stats.conflicts, ref_stats.conflicts, stats.decisions, ref_stats.decisions
            ));
        }
    }

    println!("{dir}: {} files ({sat} SAT, {unsat} UNSAT)", files.len());
    println!();
    println!("| solver | total time (ms) | decisions | conflicts | propagations | ns/propagation |");
    println!("|---|---:|---:|---:|---:|---:|");
    for (name, t) in [("reference (rescan)", &reference_totals), ("Solver (2WL)", &solver_totals)] {
        println!(
            "| {name} | {:.1} | {} | {} | {} | {:.1} |",
            t.time.as_secs_f64() * 1e3,
            t.decisions,
            t.conflicts,
            t.propagations,
            t.ns_per_prop()
        );
    }
    println!();
    println!(
        "speed-up (total time, reference / Solver): {:.1}x",
        reference_totals.time.as_secs_f64() / solver_totals.time.as_secs_f64()
    );
    println!("search-tree check: {} mismatches", mismatches.len());
    for m in &mismatches {
        println!("  {m}");
    }
    if mismatches.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) }
}
