//! Limited solving (`Solver::solve_limited`, MiniSat's `solveLimited`): conflict
//! and propagation budgets and the interrupt flag.
//!
//! - A stopped call returns `None`, leaves the solver `okay` at level 0 with an
//!   empty model and conflict, and calling again goes on to the right answer.
//! - A stop writes no empty clause to the proof; a refutation finished by later
//!   calls is a valid proof (forward RUP checker, and drat-trim if available).
//! - The interrupt flag stops a call from another thread.
//! - A time budget (`set_time_budget`) stops a call after that much wall-clock
//!   time, and the search goes on with the next call.
//! - Without limits, `solve_limited` is `solve_with`: same answers and statistics.

mod common;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::rup;
use common::{SplitMix64, random_3sat};
use oxisat::{Cnf, DratFormat, DratWriter, Lit, SolveResult, Solver, SolverOptions, Var, check_model, reference};

/// A `Write` into a shared buffer, so the proof can be read after solving.
#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);

impl Write for SharedBuf {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The pigeonhole formula PHP(p, h): p pigeons in h holes, one per hole. UNSAT
/// iff p > h, and hard for resolution.
fn pigeonhole(p: usize, h: usize) -> Cnf {
    let x = |i: usize, j: usize| Var((i * h + j) as u32);
    let mut clauses = Vec::new();
    for i in 0..p {
        clauses.push((0..h).map(|j| x(i, j).pos_lit()).collect());
    }
    for j in 0..h {
        for i in 0..p {
            for k in i + 1..p {
                clauses.push(vec![x(i, j).neg_lit(), x(k, j).neg_lit()]);
            }
        }
    }
    Cnf { num_vars: p * h, clauses }
}

fn load(cnf: &Cnf, opts: SolverOptions) -> Solver {
    let mut s = Solver::with_options(opts);
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        s.add_clause(c);
    }
    s
}

fn bool_model(s: &Solver) -> Vec<bool> {
    s.model().iter().map(|&v| v == oxisat::LBool::True).collect()
}

/// Calls `solve_limited` until it decides; checks the state after every stop.
/// Returns the answer and the number of stops.
fn solve_in_slices(s: &mut Solver, assumptions: &[Lit], ctx: &str) -> (SolveResult, usize) {
    let mut stops = 0;
    loop {
        let c0 = s.stats().conflicts;
        match s.solve_limited(assumptions) {
            Some(r) => return (r, stops),
            None => {
                stops += 1;
                assert!(s.okay(), "{ctx}: a stop made the solver not okay");
                assert!(s.model().is_empty(), "{ctx}: model after a stop");
                assert!(s.conflict().is_empty(), "{ctx}: conflict after a stop");
                if let Some(b) = s.conflict_budget() {
                    assert!(s.stats().conflicts - c0 >= b, "{ctx}: stopped before the conflict budget");
                }
                assert!(stops < 1_000_000, "{ctx}: no progress");
            }
        }
    }
}

#[test]
fn a_stopped_search_goes_on_to_the_right_answer() {
    let mut rng = SplitMix64::new(0x00B0_D6E7_2026);
    let mut stopped = 0;
    for i in 0..60 {
        let c = random_3sat(60, 256, rng.next_u64());
        let expected = reference::solve(&c).is_some();
        for budget in [1, 7, 50] {
            let mut s = load(&c, SolverOptions::default());
            s.set_conflict_budget(Some(budget));
            let (r, stops) = solve_in_slices(&mut s, &[], &format!("instance {i} budget {budget}"));
            stopped += stops;
            assert_eq!(r == SolveResult::Sat, expected, "instance {i} budget {budget}");
            if r == SolveResult::Sat {
                assert!(check_model(&c, &bool_model(&s)).is_ok(), "instance {i}: bad model");
            } else {
                assert!(!s.okay(), "instance {i}: a refutation must make the solver not okay");
            }
        }
    }
    assert!(stopped > 100, "too few stops ({stopped}) to exercise anything");
}

#[test]
fn stopped_searches_under_assumptions() {
    let mut rng = SplitMix64::new(0xA55_2026);
    for i in 0..40 {
        let c = random_3sat(50, 200, rng.next_u64());
        let mut s = load(&c, SolverOptions::default());
        s.set_conflict_budget(Some(3));
        for k in 0..6 {
            let a: Vec<Lit> = (0..4).map(|_| Lit::new(Var(rng.below(50) as u32), rng.coin())).collect();
            let ctx = format!("instance {i} query {k}");
            let mut with_units = c.clone();
            with_units.clauses.extend(a.iter().map(|&l| vec![l]));
            let expected = reference::solve(&with_units).is_some();
            if !s.okay() {
                break;
            }
            let (r, _) = solve_in_slices(&mut s, &a, &ctx);
            assert_eq!(r == SolveResult::Sat, expected, "{ctx}");
            match r {
                SolveResult::Sat => assert!(check_model(&with_units, &bool_model(&s)).is_ok(), "{ctx}: bad model"),
                SolveResult::Unsat if s.okay() => {
                    assert!(!s.conflict().is_empty(), "{ctx}");
                    assert!(
                        s.conflict().iter().all(|l| a.contains(&!*l)),
                        "{ctx}: conflict is not over negated assumptions"
                    );
                }
                SolveResult::Unsat => assert!(s.conflict().is_empty(), "{ctx}"),
            }
        }
    }
}

#[test]
fn the_conflict_budget_is_per_call() {
    let c = pigeonhole(8, 7);
    let mut s = load(&c, SolverOptions::default());
    s.set_conflict_budget(Some(100));
    for _ in 0..5 {
        let c0 = s.stats().conflicts;
        assert_eq!(s.solve_limited(&[]), None);
        let used = s.stats().conflicts - c0;
        // Checked before each decision only, so a few conflicts in a row may overshoot.
        assert!((100..110).contains(&used), "used {used} conflicts on a budget of 100");
    }
    // Zero budget: stops at the first check, before any conflict.
    s.set_conflict_budget(Some(0));
    let c0 = s.stats().conflicts;
    assert_eq!(s.solve_limited(&[]), None);
    assert_eq!(s.stats().conflicts, c0);
    s.budget_off();
    assert_eq!(s.conflict_budget(), None);
    assert_eq!(s.solve_limited(&[]), Some(SolveResult::Unsat));
}

#[test]
fn the_propagation_budget_stops_a_call() {
    let c = pigeonhole(8, 7);
    let mut s = load(&c, SolverOptions::default());
    s.set_propagation_budget(Some(5_000));
    assert_eq!(s.propagation_budget(), Some(5_000));
    let p0 = s.stats().propagations;
    assert_eq!(s.solve_limited(&[]), None);
    let used = s.stats().propagations - p0;
    assert!(used >= 5_000, "stopped after {used} propagations");
    assert!(s.okay());
    s.set_propagation_budget(None);
    assert_eq!(s.solve_limited(&[]), Some(SolveResult::Unsat));
}

#[test]
fn solve_and_solve_with_ignore_the_limits() {
    let c = pigeonhole(6, 5);
    let mut s = load(&c, SolverOptions::default());
    s.set_conflict_budget(Some(0));
    s.interrupt_handle().interrupt();
    assert_eq!(s.solve(), SolveResult::Unsat);
    // ... and leave them as they are.
    assert_eq!(s.conflict_budget(), Some(0));
    assert!(s.interrupt_handle().is_interrupted());
}

#[test]
fn without_limits_solve_limited_is_solve_with() {
    let mut rng = SplitMix64::new(0x501E_2026);
    for i in 0..40 {
        let c = random_3sat(70, 298, rng.next_u64());
        let mut a = load(&c, SolverOptions::default());
        let mut b = a.clone();
        for k in 0..5 {
            let assumptions: Vec<Lit> = (0..k).map(|_| Lit::new(Var(rng.below(70) as u32), rng.coin())).collect();
            let ra = a.solve_with(&assumptions);
            let rb = b.solve_limited(&assumptions);
            assert_eq!(Some(ra), rb, "instance {i} call {k}");
            assert_eq!(a.stats(), b.stats(), "instance {i} call {k}");
            assert_eq!(a.model(), b.model(), "instance {i} call {k}");
            assert_eq!(a.conflict(), b.conflict(), "instance {i} call {k}");
            assert_eq!(a.okay(), b.okay(), "instance {i} call {k}");
            if !a.okay() {
                break;
            }
        }
    }
}

#[test]
fn an_interrupt_from_another_thread_stops_the_search() {
    // PHP(11, 10) takes MiniSat far longer than the 100 ms the timer waits.
    let c = pigeonhole(11, 10);
    let mut s = load(&c, SolverOptions::default());
    let handle = s.interrupt_handle();
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        handle.interrupt();
    });
    assert_eq!(s.solve_limited(&[]), None);
    timer.join().unwrap();
    assert!(s.okay() && s.model().is_empty() && s.conflict().is_empty());
    assert!(s.stats().conflicts > 0);

    // The flag stays raised: the next call stops at once, without a conflict.
    let c0 = s.stats().conflicts;
    assert_eq!(s.solve_limited(&[]), None);
    assert_eq!(s.stats().conflicts, c0);

    // Lowered, the search goes on (with a budget, to keep the test short).
    s.clear_interrupt();
    assert!(!s.interrupt_handle().is_interrupted());
    s.set_conflict_budget(Some(10));
    let c0 = s.stats().conflicts;
    assert_eq!(s.solve_limited(&[]), None);
    assert!(s.stats().conflicts - c0 >= 10);
}

#[test]
fn a_clone_has_its_own_interrupt_flag() {
    let c = pigeonhole(6, 5);
    let s = load(&c, SolverOptions::default());
    let mut t = s.clone();
    s.interrupt_handle().interrupt();
    assert!(!t.interrupt_handle().is_interrupted());
    assert_eq!(t.solve_limited(&[]), Some(SolveResult::Unsat));
    // A clone copies the current value.
    let u = s.clone();
    assert!(u.interrupt_handle().is_interrupted());
}

fn drat_trim() -> Option<PathBuf> {
    let p = std::env::var_os("DRAT_TRIM")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("bench/drat-trim/drat-trim"));
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("skipped: {} not found (set DRAT_TRIM)", p.display());
        None
    }
}

fn write_cnf(path: &Path, c: &Cnf) {
    let mut s = format!("p cnf {} {}\n", c.num_vars, c.clauses.len());
    for cl in c.to_dimacs_vecs() {
        for l in cl {
            s += &format!("{l} ");
        }
        s += "0\n";
    }
    std::fs::write(path, s).unwrap();
}

fn parse(proof: &[u8], format: DratFormat) -> Vec<rup::Step> {
    match format {
        DratFormat::Text => rup::parse_text(std::str::from_utf8(proof).unwrap()).unwrap(),
        DratFormat::Binary => rup::parse_binary(proof).unwrap(),
    }
}

#[test]
fn stops_write_no_empty_clause_and_the_finished_proof_checks() {
    let tool = drat_trim();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("budget");
    std::fs::create_dir_all(&dir).unwrap();
    let mut instances = vec![("php6-5".to_string(), pigeonhole(6, 5))];
    let mut rng = SplitMix64::new(0xD7A7_2026);
    while instances.len() < 12 {
        let c = random_3sat(60, 270, rng.next_u64());
        if load(&c, SolverOptions::default()).solve() == SolveResult::Unsat {
            instances.push((format!("random{}", instances.len()), c));
        }
    }
    for (name, c) in &instances {
        for format in [DratFormat::Text, DratFormat::Binary] {
            let ctx = format!("{name} {format:?}");
            let buf = SharedBuf::default();
            let mut s = load(c, SolverOptions::default());
            s.set_proof(Box::new(DratWriter::new(buf.clone(), format)));
            s.set_conflict_budget(Some(20));
            let mut stops = 0;
            let r = loop {
                match s.solve_limited(&[]) {
                    Some(r) => break r,
                    None => {
                        stops += 1;
                        s.flush_proof().unwrap();
                        let steps = parse(&buf.0.lock().unwrap(), format);
                        assert!(!steps.iter().any(|(del, l)| !del && l.is_empty()), "{ctx}: empty clause after a stop");
                    }
                }
            };
            assert_eq!(r, SolveResult::Unsat, "{ctx}");
            assert!(stops > 0, "{ctx}: never stopped");
            s.flush_proof().unwrap();
            let proof = buf.0.lock().unwrap().clone();
            let steps = parse(&proof, format);
            let empties = steps.iter().filter(|(del, l)| !del && l.is_empty()).count();
            assert_eq!(empties, 1, "{ctx}: the empty clause must be written once");
            rup::check(c.num_vars, &c.to_dimacs_vecs(), &steps).unwrap_or_else(|e| panic!("{ctx}: {e}"));
            if let Some(tool) = &tool {
                let base = dir.join(format!("{name}-{format:?}"));
                let (cnf_path, proof_path) = (base.with_extension("cnf"), base.with_extension("drat"));
                write_cnf(&cnf_path, c);
                std::fs::write(&proof_path, &proof).unwrap();
                let out = Command::new(tool).arg(&cnf_path).arg(&proof_path).output().expect("run drat-trim");
                let stdout = String::from_utf8_lossy(&out.stdout);
                let verified = stdout.lines().any(|l| l.trim_start_matches('\r') == "s VERIFIED");
                assert!(out.status.success() && verified, "{ctx}: drat-trim did not verify:\n{stdout}");
                let _ = std::fs::remove_file(&proof_path);
                let _ = std::fs::remove_file(&cnf_path);
            }
        }
    }
}

#[test]
fn time_budget_stops_and_the_search_goes_on() {
    // PHP(10, 9) takes about a second: 30 ms is not enough.
    let mut s = load(&pigeonhole(10, 9), SolverOptions::default());
    s.set_time_budget(Some(Duration::from_millis(30)));
    assert_eq!(s.time_budget(), Some(Duration::from_millis(30)));
    let t = std::time::Instant::now();
    assert_eq!(s.solve_limited(&[]), None);
    let took = t.elapsed();
    assert!(took >= Duration::from_millis(30), "stopped early: {took:?}");
    assert!(took < Duration::from_secs(2), "stopped late: {took:?}");
    assert!(s.okay() && s.model().is_empty());

    // PHP(9, 8) in 10 ms slices: stopped several times, then UNSAT, with the
    // statistics of the work done.
    let mut s = load(&pigeonhole(9, 8), SolverOptions::default());
    s.set_time_budget(Some(Duration::from_millis(10)));
    let (r, stops) = solve_in_slices(&mut s, &[], "php9-8 time");
    assert_eq!(r, SolveResult::Unsat);
    assert!(stops > 0, "never stopped");

    // A zero budget stops at the first check, before any decision.
    let cnf = random_3sat(100, 426, 0x7173_2026);
    let mut s = load(&cnf, SolverOptions::default());
    s.set_time_budget(Some(Duration::ZERO));
    assert_eq!(s.solve_limited(&[]), None);
    assert_eq!(s.stats().decisions, 0);
    // `solve_with` ignores the time budget; `budget_off` removes it.
    let expected = reference::solve(&cnf).is_some();
    assert_eq!(s.solve_with(&[]) == SolveResult::Sat, expected);
    s.budget_off();
    assert_eq!(s.time_budget(), None);
    assert_eq!(s.solve_limited(&[]).map(|r| r == SolveResult::Sat), Some(expected));
}

#[test]
fn time_budget_without_a_stop_is_solve_with() {
    let mut rng = SplitMix64::new(0x7173_0002);
    for _ in 0..20 {
        let cnf = random_3sat(50, 213, rng.next_u64());
        let mut a = load(&cnf, SolverOptions::default());
        let mut b = load(&cnf, SolverOptions::default());
        b.set_time_budget(Some(Duration::from_secs(3600)));
        assert_eq!(Some(a.solve()), b.solve_limited(&[]));
        assert_eq!(a.stats(), b.stats());
    }
}
