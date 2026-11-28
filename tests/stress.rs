//! Stress test of the phase-4 machinery: restarts, learnt-clause reduction,
//! top-level simplification and arena garbage collection.
//!
//! The solver runs with options that make those paths fire constantly
//! ([`common::aggressive_options`]: `garbage_frac = 0.0` collects on any waste,
//! `restart_first = 1` restarts after 1, 1, 2, 1, 1, 2, 4, ... conflicts, and
//! `learntsize_factor = 0.01` keeps the learnt-clause limit tiny). Answers must
//! match the reference DPLL and splr, and every model must check.
//!
//! In debug builds every garbage collection also runs `Solver::check_invariants`
//! (watches point to live clauses, reasons are live with the implied literal at
//! `c[0]`, every clause is watched by its first two literals), so run this under
//! `cargo test` as well as `cargo test --release`.
//!
//! The test also asserts that the paths actually ran on a large share of the
//! instances, so a regression that silently disables one of them is caught.
//!
//! Since phase 5 the random 3-SAT stress also runs with random decisions
//! (`random_var_freq = 0.05`) and with each phase-saving mode (0, 1, 2).

mod common;

use std::fs::File;
use std::path::{Path, PathBuf};

use common::{SplitMix64, aggressive_options, bool_model, load_with, random_3sat, splr_is_sat};
use minisat_rs::{Cnf, SolveResult, SolverOptions, Stats, check_model, dimacs, reference};

/// Same instances as `differential_1000_random_3sat`.
const BASE_SEED: u64 = 0x5EED_2026_1127_0000;

/// How often each mechanism ran, over a set of instances.
#[derive(Default, Debug)]
struct Coverage {
    instances: usize,
    sat: usize,
    with_restarts: usize,
    with_reduce_db: usize,
    with_gc: usize,
    with_removed: usize,
    totals: Stats,
}

impl Coverage {
    fn add(&mut self, s: &Stats, sat: bool) {
        self.instances += 1;
        self.sat += sat as usize;
        self.with_restarts += (s.restarts > 0) as usize;
        self.with_reduce_db += (s.reduce_dbs > 0) as usize;
        self.with_gc += (s.gcs > 0) as usize;
        self.with_removed += (s.removed_learnts > 0) as usize;
        self.totals.conflicts += s.conflicts;
        self.totals.restarts += s.restarts;
        self.totals.reduce_dbs += s.reduce_dbs;
        self.totals.removed_learnts += s.removed_learnts;
        self.totals.gcs += s.gcs;
    }

    fn report(&self, label: &str) {
        let n = self.instances;
        println!(
            "{label}: {n} instances ({} SAT); with restarts {}/{n}, with reduce_db {}/{n}, with GC {}/{n}, \
             with removed learnts {}/{n}; totals: conflicts {}, restarts {}, reduce_dbs {}, removed learnts {}, GCs {}",
            self.sat,
            self.with_restarts,
            self.with_reduce_db,
            self.with_gc,
            self.with_removed,
            self.totals.conflicts,
            self.totals.restarts,
            self.totals.reduce_dbs,
            self.totals.removed_learnts,
            self.totals.gcs
        );
    }

    /// Each path must have run on at least `min_fraction` of the instances.
    fn assert_fraction(&self, label: &str, min_fraction: f64) {
        let n = self.instances as f64;
        for (name, count) in [("restarts", self.with_restarts), ("reduce_db", self.with_reduce_db), ("gc", self.with_gc)] {
            assert!(
                count as f64 >= min_fraction * n,
                "{label}: {name} ran on only {count}/{} instances (expected at least {:.0}%)",
                self.instances,
                min_fraction * 100.0
            );
        }
    }
}

/// Solves `cnf` with the aggressive options, checks the model and compares the
/// verdict with the reference (if asked) and splr. Returns the verdict and stats.
///
/// With `tolerate_splr_panic`, a panic inside splr is caught and the splr
/// comparison skipped for that instance (counted in `splr_panics`): splr 0.19
/// trips one of its own `debug_assert!`s on some SATLIB uf50-218 files in debug
/// builds (`elim.add_cid_occur ... found a strange negative clause`); in release
/// builds it does not.
fn check(cnf: &Cnf, ctx: &str, with_reference: bool, tolerate_splr_panic: bool, splr_panics: &mut usize) -> (bool, Stats) {
    check_with(cnf, aggressive_options(), ctx, with_reference, tolerate_splr_panic, splr_panics)
}

fn check_with(cnf: &Cnf, opts: SolverOptions, ctx: &str, with_reference: bool, tolerate_splr_panic: bool, splr_panics: &mut usize) -> (bool, Stats) {
    let mut solver = load_with(cnf, opts);
    let sat = solver.solve() == SolveResult::Sat;
    if sat {
        assert_eq!(check_model(cnf, &bool_model(&solver)), Ok(()), "{ctx}: our model");
    } else {
        assert!(solver.model().is_empty(), "{ctx}: UNSAT must leave no model");
    }
    if with_reference {
        assert_eq!(sat, reference::solve(cnf).is_some(), "{ctx}: Solver vs reference");
    }
    if tolerate_splr_panic {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| splr_is_sat(cnf))) {
            Ok(splr_sat) => assert_eq!(sat, splr_sat, "{ctx}: Solver vs splr"),
            Err(_) => *splr_panics += 1,
        }
    } else {
        assert_eq!(sat, splr_is_sat(cnf), "{ctx}: Solver vs splr");
    }
    (sat, *solver.stats())
}

/// The 1,000 random instances, solved with `opts`; returns the coverage and the
/// total number of random decisions.
fn stress_random(opts: SolverOptions, label: &str) -> (Coverage, u64) {
    let mut cov = Coverage::default();
    let mut rnd_decisions = 0u64;
    for index in 0..1000u64 {
        let seed = BASE_SEED + index;
        let num_vars = 20 + SplitMix64::new(seed ^ 0xA5A5_A5A5).below(31) as usize; // 20..=50
        let num_clauses = (4.26 * num_vars as f64).round() as usize;
        let cnf = random_3sat(num_vars, num_clauses, seed);
        let ctx = format!("{label}: instance {index} (seed {seed:#x}, {num_vars} vars)");
        let (sat, stats) = check_with(&cnf, opts, &ctx, true, false, &mut 0);
        rnd_decisions += stats.rnd_decisions;
        cov.add(&stats, sat);
    }
    cov.report(label);
    assert!(cov.sat > 0 && cov.sat < cov.instances, "degenerate SAT/UNSAT split");
    cov.assert_fraction(label, 0.5);
    (cov, rnd_decisions)
}

#[test]
fn stress_1000_random_3sat_with_aggressive_options() {
    let (_, rnd) = stress_random(aggressive_options(), "random 3-SAT 20-50 vars");
    assert_eq!(rnd, 0, "random_var_freq = 0 never decides at random");
}

#[test]
fn stress_1000_random_3sat_with_random_decisions() {
    let opts = SolverOptions {
        random_var_freq: 0.05,
        ..aggressive_options()
    };
    let (_, rnd) = stress_random(opts, "random 3-SAT, random_var_freq 0.05");
    println!("random 3-SAT, random_var_freq 0.05: {rnd} random decisions");
    assert!(rnd > 0, "random decisions must happen");
}

#[test]
fn stress_1000_random_3sat_with_each_phase_saving_mode() {
    for mode in 0..=2 {
        let opts = SolverOptions {
            phase_saving: mode,
            ..aggressive_options()
        };
        stress_random(opts, &format!("random 3-SAT, phase_saving {mode}"));
    }
}

fn cnf_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "cnf"))
        .collect();
    files.sort();
    files
}

/// SATLIB uf50-218 (all SAT), if fetched with `scripts/fetch-satlib.sh uf50-218`.
#[test]
fn stress_satlib_uf50_218_if_present() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("bench/satlib/uf50-218");
    let files = cnf_files(&dir);
    if files.is_empty() {
        println!("skipped: no .cnf files in {}", dir.display());
        return;
    }
    let mut cov = Coverage::default();
    let mut splr_panics = 0usize;
    for path in &files {
        let (cnf, _warnings) = dimacs::parse_reader(File::open(path).expect("open")).expect("parse");
        let ctx = path.file_name().unwrap().to_string_lossy().into_owned();
        let (sat, stats) = check(&cnf, &ctx, true, cfg!(debug_assertions), &mut splr_panics);
        assert!(sat, "{ctx}: uf50-218 instances are all satisfiable");
        cov.add(&stats, sat);
    }
    cov.report("SATLIB uf50-218");
    println!("SATLIB uf50-218: splr panicked (debug build only) on {splr_panics} instances; compared on the rest");
    if !cfg!(debug_assertions) {
        assert_eq!(splr_panics, 0);
    }
    cov.assert_fraction("uf50-218", 0.5);
}
