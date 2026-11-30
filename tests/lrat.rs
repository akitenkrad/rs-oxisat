//! LRAT proofs ([`Solver::set_lrat`]).
//!
//! - Every UNSAT proof is checked with the small LRAT checker in
//!   `common::lrat` (no external tool needed), in the text and the binary
//!   format (which must hold the same steps): hand-made instances, random
//!   3-SAT at the threshold under every `ccmin_mode`, aggressive restarts /
//!   reductions / GC, the component combinations, and the preprocessor (with
//!   and without asymmetric branching).
//! - Answers and statistics must be identical with and without LRAT.
//! - Tampered proofs (a hint removed, two hints swapped) are rejected.
//! - Selectors, model enumeration and `minimize_core` before the refutation.
//! - If `lrat-check` is found (environment variable `LRAT_CHECK`, otherwise
//!   `bench/drat-trim/lrat-check`), proofs are also checked with it; otherwise
//!   those parts print that they are skipped.

mod common;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::lrat::{self, Report, Step};
use common::{SplitMix64, aggressive_options, random_3sat};
use oxisat::{
    ActivityReduction, BranchHeuristic, Cnf, DratFormat, DratWriter, Glucose, LbdReduction, Lit, LratFormat, LratSink, LratWriter, Luby,
    ReductionPolicy, RestartPolicy, SimpOptions, SolveResult, Solver, SolverOptions, Stats, Var, Vmtf, Vsids, dimacs,
};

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

impl SharedBuf {
    fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().clone()
    }
}

/// How a run is set up.
#[derive(Clone, Copy, Debug)]
struct Setup {
    opts: SolverOptions,
    /// `Some`: the preprocessor with these options, `eliminate(true)` after loading (as the CLI's `-pre`).
    pre: Option<SimpOptions>,
}

impl Setup {
    fn plain(opts: SolverOptions) -> Setup {
        Setup { opts, pre: None }
    }
}

struct Run {
    result: SolveResult,
    stats: Stats,
    proof: Vec<u8>,
}

/// Loads `cnf` as the CLI does (variables, every clause, then `simplify` or
/// `eliminate(true)`, then `solve`), with an LRAT proof in `format` if given.
fn run_with<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(cnf: &Cnf, setup: Setup, format: Option<LratFormat>) -> Run {
    let buf = SharedBuf::default();
    let mut s = Solver::<B, R, D>::with_components(setup.opts);
    if let Some(p) = setup.pre {
        s.enable_preprocessing(p);
    }
    if let Some(f) = format {
        s.set_lrat(Box::new(LratWriter::new(buf.clone(), f)), cnf.clauses.len() as u64);
    }
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        s.add_clause(c);
    }
    let ok = if setup.pre.is_some() { s.eliminate(true) } else { s.simplify() };
    let result = if ok { s.solve() } else { SolveResult::Unsat };
    s.flush_lrat().expect("proof written to memory");
    Run {
        result,
        stats: *s.stats(),
        proof: buf.bytes(),
    }
}

fn run(cnf: &Cnf, setup: Setup, format: Option<LratFormat>) -> Run {
    run_with::<Vsids, Luby, ActivityReduction>(cnf, setup, format)
}

fn parse(proof: &[u8], format: LratFormat) -> Vec<Step> {
    match format {
        LratFormat::Text => lrat::parse_text(std::str::from_utf8(proof).expect("text proof is UTF-8")).expect("parse text proof"),
        LratFormat::Binary => lrat::parse_binary(proof).expect("parse binary proof"),
    }
}

/// Solves `cnf` with and without LRAT in both formats; checks that the runs
/// agree and that an UNSAT proof passes the checker. Returns the answer, the
/// report and the steps of the text proof.
fn check_instance_with<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(
    cnf: &Cnf,
    setup: Setup,
    ctx: &str,
) -> (SolveResult, Option<(Report, Vec<Step>)>) {
    let plain = run_with::<B, R, D>(cnf, setup, None);
    let mut out = None;
    let mut text_steps: Option<Vec<Step>> = None;
    for format in [LratFormat::Text, LratFormat::Binary] {
        let r = run_with::<B, R, D>(cnf, setup, Some(format));
        assert_eq!(r.result, plain.result, "{ctx} ({format:?}): answer with vs without LRAT");
        assert_eq!(r.stats, plain.stats, "{ctx} ({format:?}): statistics with vs without LRAT");
        let steps = parse(&r.proof, format);
        let empties = steps.iter().filter(|s| matches!(s, Step::Add { lits, .. } if lits.is_empty())).count();
        match r.result {
            SolveResult::Sat => {
                assert_eq!(empties, 0, "{ctx}: a SAT proof has no empty clause");
                lrat::check_with(&cnf.to_dimacs_vecs(), &steps, false).unwrap_or_else(|e| panic!("{ctx} ({format:?}, SAT): {e}"));
            }
            SolveResult::Unsat => {
                assert_eq!(empties, 1, "{ctx}: exactly one empty clause");
                let rep = lrat::check(&cnf.to_dimacs_vecs(), &steps).unwrap_or_else(|e| panic!("{ctx} ({format:?}): {e}"));
                if format == LratFormat::Text {
                    out = Some((rep, steps.clone()));
                }
            }
        }
        match &text_steps {
            None => text_steps = Some(steps),
            Some(t) => assert_eq!(t, &steps, "{ctx}: text and binary proofs differ"),
        }
    }
    (plain.result, out)
}

fn check_instance(cnf: &Cnf, setup: Setup, ctx: &str) -> (SolveResult, Option<(Report, Vec<Step>)>) {
    check_instance_with::<Vsids, Luby, ActivityReduction>(cnf, setup, ctx)
}

fn cnf(text: &str) -> Cnf {
    dimacs::parse_str(text).expect("parse")
}

/// Random 3-SAT at ratio 4.26, `n` instances of 20..=50 variables.
fn random_instances(n: u64, seed: u64) -> impl Iterator<Item = (u64, Cnf)> {
    (0..n).map(move |i| {
        let s = seed + i;
        let num_vars = 20 + SplitMix64::new(s ^ 0xA5A5_A5A5).below(31) as usize;
        let num_clauses = (4.26 * num_vars as f64).round() as usize;
        (i, random_3sat(num_vars, num_clauses, s))
    })
}

const HAND_MADE: [(&str, &str); 9] = [
    // UNSAT found by `add_clause` (a unit contradicting a unit).
    ("contradicting units", "p cnf 1 2\n1 0\n-1 0\n"),
    // An empty clause in the input.
    ("empty input clause", "p cnf 2 2\n1 2 0\n0\n"),
    // A clause shortened by level-0 assignments, down to empty.
    ("shortened to empty", "p cnf 2 3\n1 0\n2 0\n-1 -2 0\n"),
    // A clause shortened to a unit, which then conflicts.
    ("shortened to unit", "p cnf 3 4\n1 0\n-1 2 0\n-1 -2 3 0\n-3 -2 0\n"),
    // A clause shortened, then UNSAT in search.
    ("shortened then search", "p cnf 3 6\n3 0\n-3 1 2 0\n1 -2 0\n-1 2 0\n-1 -2 0\n1 2 0\n"),
    // Repeated literals, a tautology and a satisfied clause (IDs consumed all the same).
    (
        "repeats and tautology",
        "p cnf 3 7\n1 1 2 0\n1 -1 3 0\n-1 -1 0\n-2 2 0\n3 0\n3 -2 0\n-2 0\n",
    ),
    // All four clauses over two variables: needs search.
    ("full 2-var", "p cnf 2 4\n1 2 0\n1 -2 0\n-1 2 0\n-1 -2 0\n"),
    // Pigeonhole 3 pigeons, 2 holes.
    (
        "php 3-2",
        "p cnf 6 9\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n",
    ),
    // Clauses after the contradiction still take IDs.
    ("clauses after UNSAT", "p cnf 2 4\n1 0\n-1 0\n1 2 0\n-2 0\n"),
];

#[test]
fn hand_made_unsat_instances() {
    for (name, text) in HAND_MADE {
        let c = cnf(text);
        for setup in [
            Setup::plain(SolverOptions::default()),
            Setup {
                opts: SolverOptions::default(),
                pre: Some(SimpOptions::default()),
            },
        ] {
            let ctx = format!("{name} (pre: {})", setup.pre.is_some());
            let (res, out) = check_instance(&c, setup, &ctx);
            assert_eq!(res, SolveResult::Unsat, "{ctx}");
            let (rep, steps) = out.unwrap();
            assert!(
                matches!(steps.last(), Some(Step::Add { lits, .. }) if lits.is_empty()),
                "{ctx}: the empty clause comes last\n{}",
                lrat::to_text(&steps)
            );
            println!("{ctx}: {rep:?}");
        }
    }
}

#[test]
fn input_ids_follow_add_clause_calls() {
    // Clause 1 is a unit, clause 2 is shortened by it: the short form is a new
    // clause (ID 4, after the 3 reserved) with the unit's ID and the original's,
    // and the original is deleted. Clause 3 is satisfied and writes nothing.
    let c = cnf("p cnf 4 3\n1 0\n-1 2 3 0\n1 4 0\n");
    let r = run(&c, Setup::plain(SolverOptions::default()), Some(LratFormat::Text));
    assert_eq!(r.result, SolveResult::Sat);
    assert_eq!(String::from_utf8(r.proof).unwrap(), "4 2 3 0 1 2 0\n4 d 2 0\n");
}

#[test]
#[should_panic(expected = "more input clauses than the 1 given to set_lrat")]
fn more_input_clauses_than_reserved_panics() {
    let mut s = Solver::new();
    let x = s.new_var();
    s.set_lrat(Box::new(LratWriter::new(io::sink(), LratFormat::Text)), 1);
    s.add_clause(&[x.pos_lit()]);
    s.add_clause(&[x.neg_lit()]);
}

#[test]
#[should_panic(expected = "DRAT and LRAT cannot be combined")]
fn drat_then_lrat_panics() {
    let mut s = Solver::new();
    s.set_proof(Box::new(DratWriter::new(io::sink(), DratFormat::Text)));
    s.set_lrat(Box::new(LratWriter::new(io::sink(), LratFormat::Text)), 0);
}

#[test]
#[should_panic(expected = "DRAT and LRAT cannot be combined")]
fn lrat_then_drat_panics() {
    let mut s = Solver::new();
    s.set_lrat(Box::new(LratWriter::new(io::sink(), LratFormat::Text)), 0);
    s.set_proof(Box::new(DratWriter::new(io::sink(), DratFormat::Text)));
}

#[test]
#[should_panic(expected = "set_lrat must be called before the first clause is added")]
fn set_lrat_after_a_clause_panics() {
    let mut s = Solver::new();
    let x = s.new_var();
    s.add_clause(&[x.pos_lit(), x.neg_lit()]);
    s.set_lrat(Box::new(LratWriter::new(io::sink(), LratFormat::Text)), 1);
}

#[test]
#[should_panic(expected = "an eliminated variable is used again while a proof sink (DRAT or LRAT) is set")]
fn revival_under_lrat_panics() {
    let mut s = Solver::new();
    s.enable_preprocessing(SimpOptions::default());
    let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
    s.set_lrat(Box::new(LratWriter::new(io::sink(), LratFormat::Text)), 10);
    s.add_clause(&[a.pos_lit(), b.pos_lit()]);
    s.add_clause(&[a.neg_lit(), c.pos_lit()]);
    assert!(s.eliminate(false));
    assert!(s.is_eliminated(a));
    s.add_clause(&[a.pos_lit()]);
}

/// Runs the random suite with `setup` under the components `B, R, D`.
fn random_suite_with<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(setup: Setup, n: u64, seed: u64, label: &str) -> usize {
    let (mut unsat, mut total) = (0, Report::default());
    for (i, c) in random_instances(n, seed) {
        let (res, out) = check_instance_with::<B, R, D>(&c, setup, &format!("{label}: instance {i}"));
        if res == SolveResult::Unsat {
            unsat += 1;
            let rep = out.unwrap().0;
            total.additions += rep.additions;
            total.deletions += rep.deletions;
            total.hints += rep.hints;
            total.satisfied_hints += rep.satisfied_hints;
        }
    }
    println!(
        "{label}: {unsat}/{n} UNSAT proofs checked; {} additions, {} deletions, {} hints ({} already satisfied)",
        total.additions, total.deletions, total.hints, total.satisfied_hints
    );
    assert!(unsat as u64 > n / 8, "{label}: too few UNSAT instances ({unsat})");
    unsat
}

fn random_suite(setup: Setup, label: &str) {
    random_suite_with::<Vsids, Luby, ActivityReduction>(setup, 300, 0x1A7A_2026_1130_0000, label);
}

#[test]
fn random_3sat_proofs_ccmin_modes() {
    for mode in [0, 1, 2] {
        let opts = SolverOptions {
            ccmin_mode: mode,
            ..SolverOptions::default()
        };
        random_suite(Setup::plain(opts), &format!("ccmin_mode {mode}"));
    }
    let opts = SolverOptions {
        random_var_freq: 0.05,
        ccmin_mode: 1,
        ..SolverOptions::default()
    };
    random_suite(Setup::plain(opts), "rnd-freq 0.05, ccmin_mode 1");
}

#[test]
fn random_3sat_proofs_with_aggressive_options() {
    random_suite(Setup::plain(aggressive_options()), "aggressive");
    let opts = SolverOptions {
        ccmin_mode: 1,
        ..aggressive_options()
    };
    random_suite(Setup::plain(opts), "aggressive, ccmin_mode 1");
}

#[test]
fn random_3sat_proofs_with_components() {
    let seed = 0xC0C0_2026_1130_0000;
    for opts in [SolverOptions::default(), aggressive_options()] {
        let s = Setup::plain(opts);
        random_suite_with::<Vmtf, Luby, ActivityReduction>(s, 150, seed, "vmtf luby activity");
        random_suite_with::<Vsids, Glucose, ActivityReduction>(s, 150, seed, "vsids glucose activity");
        random_suite_with::<Vsids, Luby, LbdReduction>(s, 150, seed, "vsids luby lbd");
        random_suite_with::<Vsids, Glucose, LbdReduction>(s, 150, seed, "vsids glucose lbd");
        random_suite_with::<Vmtf, Glucose, LbdReduction>(s, 150, seed, "vmtf glucose lbd");
        random_suite_with::<Vmtf, Glucose, ActivityReduction>(s, 150, seed, "vmtf glucose activity");
        random_suite_with::<Vmtf, Luby, LbdReduction>(s, 150, seed, "vmtf luby lbd");
    }
}

#[test]
fn random_3sat_proofs_with_preprocessing() {
    let pre = SimpOptions::default();
    random_suite(
        Setup {
            opts: SolverOptions::default(),
            pre: Some(pre),
        },
        "pre",
    );
    let asymm = SimpOptions {
        use_asymm: true,
        grow: 2,
        ..pre
    };
    random_suite(
        Setup {
            opts: SolverOptions::default(),
            pre: Some(asymm),
        },
        "pre, asymm, grow 2",
    );
    let rcheck = SimpOptions { use_rcheck: true, ..pre };
    random_suite(
        Setup {
            opts: aggressive_options(),
            pre: Some(rcheck),
        },
        "pre, rcheck, aggressive",
    );
    random_suite_with::<Vmtf, Glucose, LbdReduction>(
        Setup {
            opts: SolverOptions::default(),
            pre: Some(asymm),
        },
        150,
        7,
        "pre, asymm, vmtf glucose lbd",
    );
}

/// Structured instances where the preprocessor does more: random 3-SAT with
/// many binary clauses (so eliminations, strengthening and units are frequent).
#[test]
fn mixed_width_proofs_with_preprocessing() {
    let (mut unsat, mut sat) = (0, 0);
    for i in 0..200u64 {
        let mut rng = SplitMix64::new(0xB1B1 ^ i);
        let n = 15 + rng.below(20) as usize;
        let mut c = random_3sat(n, (2.5 * n as f64) as usize, 0x77 + i);
        for _ in 0..(n as f64 * 0.9) as usize {
            let a = rng.below(n as u64) as u32;
            let b = (a + 1 + rng.below(n as u64 - 1) as u32) % n as u32;
            c.clauses.push(vec![Lit::new(Var(a), rng.coin()), Lit::new(Var(b), rng.coin())]);
        }
        for pre in [
            SimpOptions::default(),
            SimpOptions {
                use_asymm: true,
                grow: 4,
                ..SimpOptions::default()
            },
        ] {
            let (res, _) = check_instance(
                &c,
                Setup {
                    opts: SolverOptions::default(),
                    pre: Some(pre),
                },
                &format!("mixed {i}"),
            );
            if res == SolveResult::Unsat {
                unsat += 1;
            } else {
                sat += 1;
            }
        }
    }
    println!("mixed-width with preprocessing: {unsat} UNSAT, {sat} SAT");
    assert!(unsat > 40 && sat > 40, "degenerate split");
}

// ---------------------------------------------------------------------------
// Tampering

/// Some UNSAT proofs (text steps) and their CNFs.
fn some_proofs(n: u64) -> Vec<(Cnf, Vec<Step>)> {
    let mut out = Vec::new();
    for (i, c) in random_instances(n, 0x7A3F_2026_1130_0000) {
        let (res, proof) = check_instance(&c, Setup::plain(SolverOptions::default()), &format!("tamper source {i}"));
        if res == SolveResult::Unsat {
            out.push((c, proof.unwrap().1));
        }
    }
    out
}

/// The steps with the hints of step `k` replaced.
fn with_hints(steps: &[Step], k: usize, hints: Vec<i64>) -> Vec<Step> {
    let mut t = steps.to_vec();
    if let Step::Add { hints: h, .. } = &mut t[k] {
        *h = hints;
    }
    t
}

/// Removing any one hint of a derived clause makes the proof fail (every hint
/// the solver writes is needed); putting the conflict clause first makes it
/// fail too, unless that clause happens to be unit at that point.
///
/// `lrat-check` must reject the tampered proofs in which a hint has two
/// literals that are not false. It is not asked about those whose hints end
/// without a conflict: it accepts such a step as RAT when the negation of its
/// first literal never occurred, and it treats the empty clause that way too,
/// so it accepts an empty clause whose hints end without a conflict (even one
/// without hints: `n+1 0 0` "verifies" any CNF of `n` clauses). The checker of
/// `common::lrat` rejects both.
#[test]
fn tampered_proofs_are_rejected() {
    let tool = lrat_check();
    let dir = tmp_dir();
    let (mut removed, mut reordered, mut external) = (0, 0, 0);
    for (j, (c, steps)) in some_proofs(60).into_iter().enumerate() {
        let cnf = c.to_dimacs_vecs();
        let mut rng = SplitMix64::new(j as u64);
        for (k, st) in steps.iter().enumerate() {
            let Step::Add { hints, .. } = st else { continue };
            if hints.len() < 2 || rng.below(4) != 0 {
                continue;
            }
            let mut tampered = Vec::new();
            for drop in 0..hints.len() {
                let mut h = hints.clone();
                h.remove(drop);
                let t = with_hints(&steps, k, h);
                let err = lrat::check(&cnf, &t).expect_err("a proof with a hint removed must fail");
                assert!(err.starts_with(&format!("step {k}:")), "fails at the tampered step: {err}");
                removed += 1;
                if err.contains("two literals not false") {
                    tampered.push(t);
                }
            }
            // Conflict clause first, then the rest in order.
            if hints.len() >= 3 {
                let mut h = vec![*hints.last().unwrap()];
                h.extend_from_slice(&hints[..hints.len() - 1]);
                let t = with_hints(&steps, k, h);
                if let Err(err) = lrat::check(&cnf, &t) {
                    assert!(err.starts_with(&format!("step {k}:")), "{err}");
                    reordered += 1;
                    if err.contains("two literals not false") {
                        tampered.push(t);
                    }
                }
            }
            if let Some(tool) = &tool
                && external < 200
            {
                let cnf_path = dir.join(format!("tamper-{j}.cnf"));
                write_cnf(&cnf_path, &c);
                for (n, t) in tampered.iter().enumerate() {
                    let p = dir.join(format!("tamper-{j}-{k}-{n}.lrat"));
                    std::fs::write(&p, lrat::to_text(t)).unwrap();
                    assert!(
                        !lrat_check_verifies(tool, &cnf_path, &p),
                        "lrat-check accepted a tampered proof ({})",
                        p.display()
                    );
                    let _ = std::fs::remove_file(&p);
                    external += 1;
                }
            }
        }
    }
    println!("rejected: {removed} proofs with a hint removed, {reordered} with the conflict clause moved first; lrat-check rejected {external}");
    assert!(removed > 300 && reordered > 50, "too few tampered proofs ({removed}, {reordered})");
    assert!(tool.is_none() || external > 100, "too few tampered proofs for lrat-check ({external})");
}

// ---------------------------------------------------------------------------
// Selectors, models, cores

/// Loads the first `k` clauses of `cnf` (reserving IDs for all of them),
/// enumerates models through selectors, minimises a core, adds and releases a
/// selector clause, then adds the remaining clauses and refutes the set. The
/// whole proof must check against `cnf` (in the order of its clauses).
#[test]
fn selectors_models_and_cores_before_the_refutation() {
    let tool = lrat_check();
    let dir = tmp_dir();
    let (mut refuted, mut rat_steps) = (0, 0);
    for (i, c) in random_instances(120, 0x5E1E_2026_1130_0000) {
        for format in [LratFormat::Text, LratFormat::Binary] {
            let buf = SharedBuf::default();
            let mut s = Solver::new();
            s.set_lrat(Box::new(LratWriter::new(buf.clone(), format)), c.clauses.len() as u64);
            for _ in 0..c.num_vars {
                s.new_var();
            }
            let half = c.clauses.len() * 3 / 5;
            for cl in &c.clauses[..half] {
                s.add_clause(cl);
            }
            let vars: Vec<Var> = (0..4).map(Var).collect();
            let models = s.enumerate_models(&[], Some(&vars), Some(5));
            let mut rng = SplitMix64::new(i);
            let assumptions: Vec<Lit> = (0..8).map(|_| Lit::new(Var(rng.below(c.num_vars as u64) as u32), rng.coin())).collect();
            let _ = s.minimize_core(&assumptions);
            let sel = s.new_selector();
            s.add_clause_with_selector(sel, &[Lit::new(Var(0), false), Lit::new(Var(1), true)]);
            let _ = s.solve_with(&[sel]);
            s.release_selector(sel);
            for cl in &c.clauses[half..] {
                s.add_clause(cl);
            }
            let res = s.solve();
            s.flush_lrat().unwrap();
            let steps = parse(&buf.bytes(), format);
            let ctx = format!("instance {i} {format:?} ({} models)", models.len());
            if res == SolveResult::Sat {
                lrat::check_with(&c.to_dimacs_vecs(), &steps, false).unwrap_or_else(|e| panic!("{ctx} (SAT): {e}"));
                continue;
            }
            let rep = lrat::check(&c.to_dimacs_vecs(), &steps).unwrap_or_else(|e| panic!("{ctx}: {e}"));
            assert!(rep.rat_steps >= 2, "{ctx}: the selector clauses are RAT steps");
            if format == LratFormat::Text {
                refuted += 1;
                rat_steps += rep.rat_steps;
                if let Some(tool) = &tool {
                    let (cnf_path, proof_path) = (dir.join(format!("sel-{i}.cnf")), dir.join(format!("sel-{i}.lrat")));
                    write_cnf(&cnf_path, &c);
                    std::fs::write(&proof_path, buf.bytes()).unwrap();
                    assert!(lrat_check_verifies(tool, &cnf_path, &proof_path), "{ctx}: lrat-check");
                    let _ = std::fs::remove_file(&proof_path);
                    let _ = std::fs::remove_file(&cnf_path);
                }
            }
        }
    }
    println!("{refuted} refutations after selectors, models and cores; {rat_steps} RAT steps");
    assert!(refuted > 30, "too few refutations ({refuted})");
}

/// An UNSAT answer caused by the assumptions writes no empty clause; the
/// lemmas written so far all check.
#[test]
fn assumptions_write_no_empty_clause() {
    let mut by_assumptions = 0;
    for (i, c) in random_instances(120, 0xA55E_2026_1130_0000) {
        let buf = SharedBuf::default();
        let mut s = Solver::new();
        s.set_lrat(Box::new(LratWriter::new(buf.clone(), LratFormat::Text)), c.clauses.len() as u64);
        for _ in 0..c.num_vars {
            s.new_var();
        }
        for cl in &c.clauses {
            s.add_clause(cl);
        }
        let mut rng = SplitMix64::new(i);
        let assumptions: Vec<Lit> = (0..6).map(|_| Lit::new(Var(rng.below(c.num_vars as u64) as u32), rng.coin())).collect();
        if s.solve_with(&assumptions) == SolveResult::Unsat && !s.conflict().is_empty() {
            s.flush_lrat().unwrap();
            let steps = parse(&buf.bytes(), LratFormat::Text);
            assert!(
                !steps.iter().any(|st| matches!(st, Step::Add { lits, .. } if lits.is_empty())),
                "instance {i}: empty clause under assumptions"
            );
            lrat::check_with(&c.to_dimacs_vecs(), &steps, false).unwrap_or_else(|e| panic!("instance {i}: {e}"));
            by_assumptions += 1;
        }
    }
    assert!(by_assumptions > 10, "{by_assumptions}");
}

/// A custom sink sees IDs from `num_input_clauses + 1` upwards, in order.
#[test]
fn custom_sink_sees_increasing_ids() {
    #[derive(Default)]
    struct Ids(Arc<Mutex<Vec<u64>>>);
    impl LratSink for Ids {
        fn add(&mut self, id: u64, _: &[Lit], _: &[u64]) {
            self.0.lock().unwrap().push(id);
        }
        fn delete(&mut self, _: u64, _: &[u64]) {}
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let c = cnf("p cnf 6 9\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n");
    let ids = Arc::new(Mutex::new(Vec::new()));
    let mut s = Solver::new();
    s.set_lrat(Box::new(Ids(ids.clone())), 100);
    assert!(s.has_lrat());
    for _ in 0..6 {
        s.new_var();
    }
    for cl in &c.clauses {
        s.add_clause(cl);
    }
    assert_eq!(s.solve(), SolveResult::Unsat);
    let ids = ids.lock().unwrap().clone();
    assert_eq!(ids.first(), Some(&101));
    assert!(ids.windows(2).all(|w| w[1] == w[0] + 1), "{ids:?}");
    assert!(s.take_lrat().is_some());
    assert!(!s.has_lrat());
}

// ---------------------------------------------------------------------------
// lrat-check (optional)

fn lrat_check() -> Option<PathBuf> {
    let p = match std::env::var_os("LRAT_CHECK") {
        Some(p) => PathBuf::from(p),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("bench/drat-trim/lrat-check"),
    };
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("skipped: lrat-check not found at {} (set LRAT_CHECK)", p.display());
        None
    }
}

fn tmp_dir() -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lrat");
    std::fs::create_dir_all(&d).unwrap();
    d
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

/// Whether `lrat-check` prints `c VERIFIED` and exits 0 (it reads text only).
fn lrat_check_verifies(tool: &Path, cnf: &Path, proof: &Path) -> bool {
    let out = Command::new(tool).arg(cnf).arg(proof).output().expect("run lrat-check");
    let stdout = String::from_utf8_lossy(&out.stdout);
    out.status.success() && stdout.lines().any(|l| l.trim() == "c VERIFIED")
}

#[test]
fn lrat_check_verifies_library_proofs_if_available() {
    let Some(tool) = lrat_check() else { return };
    let dir = tmp_dir();
    let mut checked = 0;
    let setups = [
        ("default", Setup::plain(SolverOptions::default())),
        ("aggressive", Setup::plain(aggressive_options())),
        (
            "pre",
            Setup {
                opts: SolverOptions::default(),
                pre: Some(SimpOptions::default()),
            },
        ),
        (
            "pre-asymm",
            Setup {
                opts: aggressive_options(),
                pre: Some(SimpOptions {
                    use_asymm: true,
                    grow: 2,
                    ..SimpOptions::default()
                }),
            },
        ),
    ];
    for (name, setup) in setups {
        for (i, c) in random_instances(100, 0x7A1E_2026_1130_0000) {
            for format in [LratFormat::Text, LratFormat::Binary] {
                let r = run(&c, setup, Some(format));
                if r.result != SolveResult::Unsat {
                    continue;
                }
                let base = dir.join(format!("{name}-{i}-{format:?}"));
                let (cnf_path, proof_path) = (base.with_extension("cnf"), base.with_extension("lrat"));
                write_cnf(&cnf_path, &c);
                // lrat-check reads text: the binary proof is decoded first.
                std::fs::write(&proof_path, lrat::to_text(&parse(&r.proof, format))).unwrap();
                assert!(lrat_check_verifies(&tool, &cnf_path, &proof_path), "{name} instance {i} {format:?}");
                let _ = std::fs::remove_file(&proof_path);
                let _ = std::fs::remove_file(&cnf_path);
                checked += 1;
            }
        }
    }
    println!("lrat-check verified {checked} proofs");
    assert!(checked > 100);
}

#[test]
fn cli_lrat_is_verified() {
    let dir = tmp_dir();
    let cnf_path = dir.join("cli-php.cnf");
    std::fs::write(
        &cnf_path,
        "c a comment\np cnf 6 10\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n1 1 -1 0\n",
    )
    .unwrap();
    let tool = lrat_check();
    let c = dimacs::parse_str(&std::fs::read_to_string(&cnf_path).unwrap()).unwrap();
    for pre in [false, true] {
        for (fmt, args) in [("text", vec!["--lrat"]), ("binary", vec!["--lrat-format", "binary", "--lrat"])] {
            let proof = dir.join(format!("cli-php-{fmt}-{pre}.lrat"));
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_oxisat"));
            if pre {
                cmd.arg("-pre");
            }
            let out = cmd.args(&args).arg(&proof).arg(&cnf_path).output().unwrap();
            assert_eq!(out.status.code(), Some(20), "{fmt}");
            let bytes = std::fs::read(&proof).unwrap();
            let format = if fmt == "text" { LratFormat::Text } else { LratFormat::Binary };
            let steps = parse(&bytes, format);
            lrat::check(&c.to_dimacs_vecs(), &steps).unwrap_or_else(|e| panic!("cli {fmt}: {e}"));
            if let Some(tool) = &tool {
                let text = dir.join(format!("cli-php-{fmt}-{pre}.txt.lrat"));
                std::fs::write(&text, lrat::to_text(&steps)).unwrap();
                assert!(lrat_check_verifies(tool, &cnf_path, &text), "cli {fmt} (pre {pre})");
            }
        }
    }
}

#[test]
fn cli_lrat_option_errors() {
    let dir = tmp_dir();
    let cnf_path = dir.join("cli-err.cnf");
    std::fs::write(&cnf_path, "p cnf 1 1\n1 0\n").unwrap();
    let p = dir.join("err.lrat");
    let d = dir.join("err.drat");
    let cases: Vec<Vec<String>> = vec![
        vec!["--lrat".into(), p.display().to_string(), "--proof".into(), d.display().to_string()],
        vec!["--lrat-format".into(), "binary".into()],
        vec!["--lrat".into(), p.display().to_string(), "--lrat-format=bin".into()],
        vec!["--lrat=".into()],
    ];
    for args in cases {
        let out = Command::new(env!("CARGO_BIN_EXE_oxisat")).args(&args).arg(&cnf_path).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stderr).starts_with("error: "), "{args:?}");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_oxisat"))
        .arg(format!("--lrat={}", p.display()))
        .arg(&cnf_path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(10));
    assert_eq!(std::fs::read(&p).unwrap(), b"", "SAT without derived clauses: an empty proof");
}
