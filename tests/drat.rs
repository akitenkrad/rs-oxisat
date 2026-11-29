//! Phase 6: DRAT proofs.
//!
//! - Every UNSAT proof is checked with the small forward RUP checker in
//!   `common::rup` (no external tool needed), in both the text and the binary
//!   format: hand-made instances covering each way the solver can reach UNSAT,
//!   random 3-SAT at the threshold, SATLIB uuf50-218 if fetched, and the same
//!   under aggressive options (constant restarts, `reduce_db` and GC).
//! - Answers and statistics must be identical with and without a proof.
//! - If `bench/drat-trim/drat-trim` exists, some proofs (and the CLI's) are also
//!   checked with it; otherwise those tests print that they are skipped.
//! - Under assumptions (`solve_with`): no empty clause for an UNSAT answer
//!   caused by the assumptions, the lemmas stay sound, and a later refutation of
//!   the clause set checks as before.

mod common;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::rup::{self, RupReport};
use common::{SplitMix64, aggressive_options, bool_model, random_3sat};
use oxisat::{Cnf, DratFormat, DratWriter, ProofSink, SolveResult, Solver, SolverOptions, Stats, check_model, dimacs, reference};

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

struct Run {
    result: SolveResult,
    stats: Stats,
    model: Vec<bool>,
    proof: Vec<u8>,
}

/// Loads `cnf` as the CLI does (variables, then every clause, then `simplify`
/// and `solve`), with a proof in `format` if given.
fn run(cnf: &Cnf, opts: SolverOptions, format: Option<DratFormat>) -> Run {
    let buf = SharedBuf::default();
    let mut s = Solver::with_options(opts);
    if let Some(f) = format {
        s.set_proof(Box::new(DratWriter::new(buf.clone(), f)));
    }
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        s.add_clause(c);
    }
    let result = if s.simplify() { s.solve() } else { SolveResult::Unsat };
    s.flush_proof().expect("proof written to memory");
    let proof = buf.0.lock().unwrap().clone();
    Run {
        result,
        stats: *s.stats(),
        model: bool_model(&s),
        proof,
    }
}

fn parse(proof: &[u8], format: DratFormat) -> Vec<rup::Step> {
    match format {
        DratFormat::Text => rup::parse_text(std::str::from_utf8(proof).expect("text proof is UTF-8")).expect("parse text proof"),
        DratFormat::Binary => rup::parse_binary(proof).expect("parse binary proof"),
    }
}

/// Solves `cnf` with and without a proof in both formats; checks that the runs
/// agree, that a SAT model checks, and that an UNSAT proof passes the RUP
/// checker. Returns the answer and the RUP report of the text proof.
fn check_instance(cnf: &Cnf, opts: SolverOptions, ctx: &str) -> (SolveResult, Option<RupReport>) {
    let plain = run(cnf, opts, None);
    let mut report = None;
    let mut text_steps = None;
    for format in [DratFormat::Text, DratFormat::Binary] {
        let r = run(cnf, opts, Some(format));
        assert_eq!(r.result, plain.result, "{ctx} ({format:?}): answer with vs without proof");
        assert_eq!(r.stats, plain.stats, "{ctx} ({format:?}): statistics with vs without proof");
        assert_eq!(r.model, plain.model, "{ctx} ({format:?}): model with vs without proof");
        let steps = parse(&r.proof, format);
        match r.result {
            SolveResult::Sat => {
                assert_eq!(check_model(cnf, &r.model), Ok(()), "{ctx}: model");
                assert!(
                    steps.iter().all(|(del, l)| *del || !l.is_empty()),
                    "{ctx}: a SAT proof has no empty clause"
                );
            }
            SolveResult::Unsat => {
                let rep = rup::check(cnf.num_vars, &cnf.to_dimacs_vecs(), &steps).unwrap_or_else(|e| panic!("{ctx} ({format:?}): {e}"));
                if format == DratFormat::Text {
                    report = Some(rep);
                }
            }
        }
        match &text_steps {
            None => text_steps = Some(steps),
            Some(t) => assert_eq!(t, &steps, "{ctx}: text and binary proofs differ"),
        }
    }
    (plain.result, report)
}

fn cnf(text: &str) -> Cnf {
    dimacs::parse_str(text).expect("parse")
}

#[test]
fn hand_made_unsat_instances() {
    let cases = [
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
        // All four clauses over two variables: needs search.
        ("full 2-var", "p cnf 2 4\n1 2 0\n1 -2 0\n-1 2 0\n-1 -2 0\n"),
        // Pigeonhole 3 pigeons, 2 holes.
        (
            "php 3-2",
            "p cnf 6 9\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n",
        ),
    ];
    for (name, text) in cases {
        let c = cnf(text);
        let (res, rep) = check_instance(&c, SolverOptions::default(), name);
        assert_eq!(res, SolveResult::Unsat, "{name}");
        println!("{name}: {rep:?}");
        let proof = run(&c, SolverOptions::default(), Some(DratFormat::Text)).proof;
        let text = String::from_utf8(proof).unwrap();
        assert_eq!(text.lines().filter(|l| *l == "0").count(), 1, "{name}: exactly one empty clause\n{text}");
        assert_eq!(text.lines().last(), Some("0"), "{name}: the empty clause comes last\n{text}");
    }
}

#[test]
fn shortened_clause_is_added_then_original_deleted() {
    let c = cnf("p cnf 4 3\n1 0\n-1 2 3 0\n-2 -3 4 0\n");
    let r = run(&c, SolverOptions::default(), Some(DratFormat::Text));
    assert_eq!(r.result, SolveResult::Sat);
    let text = String::from_utf8(r.proof).unwrap();
    assert_eq!(text, "2 3 0\nd -1 2 3 0\n", "only the shortened clause is recorded");
}

#[test]
fn satisfied_input_clause_writes_nothing() {
    let c = cnf("p cnf 3 2\n1 0\n1 2 3 0\n");
    let r = run(&c, SolverOptions::default(), Some(DratFormat::Text));
    assert_eq!(r.result, SolveResult::Sat);
    assert!(r.proof.is_empty(), "{:?}", String::from_utf8_lossy(&r.proof));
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

fn random_suite(opts: SolverOptions, label: &str) {
    let (mut unsat, mut lemmas, mut deletions, mut ignored) = (0, 0, 0, 0);
    for (i, c) in random_instances(400, 0xD5A7_2026_1128_0000) {
        let (res, rep) = check_instance(&c, opts, &format!("{label}: instance {i}"));
        if res == SolveResult::Unsat {
            unsat += 1;
            let rep = rep.unwrap();
            lemmas += rep.lemmas;
            deletions += rep.deletions;
            ignored += rep.ignored_unit_deletions;
        }
    }
    println!("{label}: {unsat}/400 UNSAT proofs checked; {lemmas} lemmas, {deletions} deletions ({ignored} of pseudo-unit clauses)");
    assert!(unsat > 50, "{label}: too few UNSAT instances ({unsat})");
}

#[test]
fn random_3sat_proofs() {
    random_suite(SolverOptions::default(), "random 3-SAT, default options");
}

#[test]
fn random_3sat_proofs_with_aggressive_options() {
    random_suite(aggressive_options(), "random 3-SAT, aggressive options");
}

#[test]
fn random_3sat_proofs_with_random_decisions_and_ccmin_modes() {
    for ccmin in 0..=2 {
        let opts = SolverOptions {
            random_var_freq: 0.05,
            ccmin_mode: ccmin,
            phase_saving: ccmin, // 0, 1, 2 alongside
            ..aggressive_options()
        };
        random_suite(opts, &format!("random 3-SAT, rnd-freq 0.05, ccmin {ccmin}, phase-saving {ccmin}"));
    }
}

fn satlib_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("bench/satlib").join(name)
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

fn load_file(path: &Path) -> Cnf {
    dimacs::parse_reader(std::fs::File::open(path).expect("open")).expect("parse").0
}

fn satlib_suite(name: &str, limit: usize, opts: SolverOptions, expect: SolveResult) {
    let files = cnf_files(&satlib_dir(name));
    if files.is_empty() {
        eprintln!("skipped: no .cnf files in bench/satlib/{name} (scripts/fetch-satlib.sh {name})");
        return;
    }
    let (mut n, mut ignored) = (0, 0);
    for path in files.iter().take(limit) {
        let ctx = path.file_name().unwrap().to_string_lossy().into_owned();
        let (res, rep) = check_instance(&load_file(path), opts, &ctx);
        assert_eq!(res, expect, "{ctx}");
        ignored += rep.map_or(0, |r| r.ignored_unit_deletions);
        n += 1;
    }
    println!("SATLIB {name}: {n} instances checked ({ignored} pseudo-unit deletions ignored)");
}

#[test]
fn satlib_uuf50_218_proofs_if_present() {
    satlib_suite("uuf50-218", 60, SolverOptions::default(), SolveResult::Unsat);
}

#[test]
fn satlib_uuf50_218_proofs_with_aggressive_options_if_present() {
    satlib_suite("uuf50-218", 30, aggressive_options(), SolveResult::Unsat);
}

#[test]
fn satlib_uf50_218_same_with_and_without_proof_if_present() {
    satlib_suite("uf50-218", 60, SolverOptions::default(), SolveResult::Sat);
}

#[test]
#[ignore = "slow in debug builds; run with --include-ignored (release)"]
fn satlib_uuf50_218_all_proofs_if_present() {
    satlib_suite("uuf50-218", usize::MAX, SolverOptions::default(), SolveResult::Unsat);
    satlib_suite("uuf50-218", usize::MAX, aggressive_options(), SolveResult::Unsat);
}

#[test]
#[ignore = "slow in debug builds; run with --include-ignored (release)"]
fn satlib_uuf100_430_proofs_if_present() {
    satlib_suite("uuf100-430", 200, SolverOptions::default(), SolveResult::Unsat);
    satlib_suite("uuf100-430", 100, aggressive_options(), SolveResult::Unsat);
}

// ---------------------------------------------------------------------------
// Proof sink behaviour

struct FailingWriter;

impl Write for FailingWriter {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("no space left"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("no space left"))
    }
}

#[test]
fn write_errors_do_not_change_the_search() {
    let c = random_instances(400, 0xD5A7_2026_1128_0000)
        .map(|(_, c)| c)
        .find(|c| run(c, SolverOptions::default(), None).result == SolveResult::Unsat)
        .unwrap();
    let plain = run(&c, SolverOptions::default(), None);
    let mut s = Solver::new();
    s.set_proof(Box::new(DratWriter::new(FailingWriter, DratFormat::Text)));
    for _ in 0..c.num_vars {
        s.new_var();
    }
    for cl in &c.clauses {
        s.add_clause(cl);
    }
    let res = if s.simplify() { s.solve() } else { SolveResult::Unsat };
    assert_eq!(res, plain.result);
    assert_eq!(*s.stats(), plain.stats);
    let e = s.flush_proof().unwrap_err();
    assert!(e.to_string().contains("no space left"), "{e}");
}

/// A sink that counts events, to check the trait is usable on its own.
#[derive(Default)]
struct Counter(Arc<Mutex<(usize, usize, usize)>>);

impl ProofSink for Counter {
    fn add(&mut self, lits: &[oxisat::Lit]) {
        let mut g = self.0.lock().unwrap();
        g.0 += 1;
        g.2 += lits.is_empty() as usize;
    }
    fn delete(&mut self, _: &[oxisat::Lit]) {
        self.0.lock().unwrap().1 += 1;
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn custom_sink_sees_learnt_clauses_and_one_empty_clause() {
    let c = cnf("p cnf 6 9\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n");
    let counts = Arc::new(Mutex::new((0, 0, 0)));
    let mut s = Solver::new();
    s.set_proof(Box::new(Counter(counts.clone())));
    assert!(s.has_proof());
    for _ in 0..c.num_vars {
        s.new_var();
    }
    for cl in &c.clauses {
        s.add_clause(cl);
    }
    assert_eq!(s.solve(), SolveResult::Unsat);
    // Solving again (already UNSAT) must not write another empty clause.
    assert_eq!(s.solve(), SolveResult::Unsat);
    assert!(!s.simplify());
    let (adds, _dels, empties) = *counts.lock().unwrap();
    assert_eq!(adds as u64, s.stats().learnts + 1, "every learnt clause plus the empty clause");
    assert_eq!(empties, 1);
    // A clone has no proof sink.
    assert!(!s.clone().has_proof());
    assert!(s.take_proof().is_some());
    assert!(!s.has_proof());
}

// ---------------------------------------------------------------------------
// drat-trim (optional)

fn drat_trim() -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("bench/drat-trim/drat-trim");
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("skipped: {} not found", p.display());
        None
    }
}

fn tmp_dir() -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("drat");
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

/// Runs drat-trim; panics unless it prints `s VERIFIED` and exits 0.
fn assert_verified(tool: &Path, cnf: &Path, proof: &Path, ctx: &str) {
    let out = Command::new(tool).arg(cnf).arg(proof).output().expect("run drat-trim");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let verified = stdout.lines().any(|l| l.trim_start_matches('\r') == "s VERIFIED");
    assert!(out.status.success() && verified, "{ctx}: drat-trim did not verify:\n{stdout}");
}

#[test]
fn drat_trim_verifies_library_proofs_if_available() {
    let Some(tool) = drat_trim() else { return };
    let dir = tmp_dir();
    let mut checked = 0;
    for opts_name in ["default", "aggressive"] {
        let opts = if opts_name == "default" {
            SolverOptions::default()
        } else {
            aggressive_options()
        };
        for (i, c) in random_instances(120, 0x7A1E_2026_1128_0000) {
            for format in [DratFormat::Text, DratFormat::Binary] {
                let r = run(&c, opts, Some(format));
                if r.result != SolveResult::Unsat {
                    continue;
                }
                let base = dir.join(format!("{opts_name}-{i}-{format:?}"));
                let (cnf_path, proof_path) = (base.with_extension("cnf"), base.with_extension("drat"));
                write_cnf(&cnf_path, &c);
                std::fs::write(&proof_path, &r.proof).unwrap();
                assert_verified(&tool, &cnf_path, &proof_path, &format!("{opts_name} instance {i} {format:?}"));
                let _ = std::fs::remove_file(&proof_path);
                let _ = std::fs::remove_file(&cnf_path);
                checked += 1;
            }
        }
    }
    println!("drat-trim verified {checked} proofs");
    assert!(checked > 40);
}

#[test]
fn cli_proof_is_verified_by_drat_trim_if_available() {
    let dir = tmp_dir();
    let cnf_path = dir.join("cli-php.cnf");
    std::fs::write(
        &cnf_path,
        "p cnf 6 9\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n",
    )
    .unwrap();
    for (fmt, args) in [("text", vec!["--proof"]), ("binary", vec!["--proof-format", "binary", "--proof"])] {
        let proof = dir.join(format!("cli-php-{fmt}.drat"));
        let out = Command::new(env!("CARGO_BIN_EXE_oxisat"))
            .args(&args)
            .arg(&proof)
            .arg(&cnf_path)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(20), "{fmt}");
        let bytes = std::fs::read(&proof).unwrap();
        let c = load_file(&cnf_path);
        let steps = parse(&bytes, if fmt == "text" { DratFormat::Text } else { DratFormat::Binary });
        rup::check(c.num_vars, &c.to_dimacs_vecs(), &steps).unwrap_or_else(|e| panic!("cli {fmt}: {e}"));
        if let Some(tool) = drat_trim() {
            assert_verified(&tool, &cnf_path, &proof, &format!("cli {fmt}"));
        }
    }
}

// ---------------------------------------------------------------------------
// Assumptions

/// A solver loaded as in [`run`], with a proof sink in `format`.
fn load_with_proof(cnf: &Cnf, format: DratFormat) -> (Solver, SharedBuf) {
    let buf = SharedBuf::default();
    let mut s = Solver::new();
    s.set_proof(Box::new(DratWriter::new(buf.clone(), format)));
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        s.add_clause(c);
    }
    (s, buf)
}

fn dimacs_lits(lits: &[oxisat::Lit]) -> Vec<i32> {
    lits.iter().map(|l| l.to_dimacs()).collect()
}

fn proof_text(steps: &[rup::Step]) -> String {
    let mut s = String::new();
    for (del, lits) in steps {
        if *del {
            s += "d ";
        }
        for l in lits {
            s += &format!("{l} ");
        }
        s += "0\n";
    }
    s
}

/// Under random assumptions, on random 3-SAT at the threshold:
///
/// - an UNSAT answer caused by the assumptions writes no empty clause; the
///   lemmas written so far, then the conflict clause, then the empty clause,
///   form a valid proof for the CNF plus the assumptions named by the conflict
///   (as unit clauses), so every lemma is sound and the conflict follows from
///   them by unit propagation;
/// - a following `solve()` on the same solver (and proof) ends, if the clause
///   set is UNSAT, with exactly one empty clause, and the whole proof checks
///   against the CNF alone (with drat-trim too, if available);
/// - an UNSAT clause set refuted during `solve_with` itself writes the empty
///   clause at once, as `solve` does.
#[test]
fn assumption_proofs() {
    let tool = drat_trim();
    let dir = tmp_dir();
    let (mut by_assumptions, mut refuted, mut trimmed) = (0, 0, 0);
    for (i, c) in random_instances(150, 0xA55E_2026_1129_8000) {
        let mut rng = SplitMix64::new(0xA55E ^ i);
        let k = 1 + rng.below(6) as usize;
        let assumptions: Vec<oxisat::Lit> = (0..k)
            .map(|_| oxisat::Lit::new(oxisat::Var(rng.below(c.num_vars as u64) as u32), rng.coin()))
            .collect();
        let cnf_dimacs = c.to_dimacs_vecs();
        for format in [DratFormat::Text, DratFormat::Binary] {
            let ctx = format!("instance {i} {format:?}, assumptions {:?}", dimacs_lits(&assumptions));
            let (mut s, buf) = load_with_proof(&c, format);
            let res = s.solve_with(&assumptions);
            let steps = parse(&buf.0.lock().unwrap(), format);
            if res == SolveResult::Unsat && !s.conflict().is_empty() {
                assert!(s.okay(), "{ctx}");
                assert!(
                    !steps.iter().any(|(del, l)| !del && l.is_empty()),
                    "{ctx}: empty clause written under assumptions"
                );
                let conflict = dimacs_lits(s.conflict());
                let mut with_core = cnf_dimacs.clone();
                with_core.extend(conflict.iter().map(|&l| vec![-l]));
                let mut closed = steps.clone();
                closed.push((false, conflict.clone()));
                closed.push((false, Vec::new()));
                rup::check(c.num_vars, &with_core, &closed).unwrap_or_else(|e| panic!("{ctx}: lemmas + conflict: {e}"));
                if format == DratFormat::Text
                    && let Some(tool) = &tool
                {
                    let base = dir.join(format!("assume-core-{i}"));
                    let (cnf_path, proof_path) = (base.with_extension("cnf"), base.with_extension("drat"));
                    write_cnf(&cnf_path, &with_units(&c, &conflict));
                    std::fs::write(&proof_path, proof_text(&closed)).unwrap();
                    assert_verified(tool, &cnf_path, &proof_path, &format!("{ctx}: core"));
                    let _ = std::fs::remove_file(&proof_path);
                    let _ = std::fs::remove_file(&cnf_path);
                    trimmed += 1;
                }
                if format == DratFormat::Text {
                    by_assumptions += 1;
                }
                // Then refute (or not) the clause set itself with the same proof.
                let res = s.solve();
                assert_eq!(res == SolveResult::Sat, reference::solve(&c).is_some(), "{ctx}: solve() after");
                if res == SolveResult::Sat {
                    continue;
                }
            } else if res == SolveResult::Sat {
                assert!(steps.iter().all(|(del, l)| *del || !l.is_empty()), "{ctx}: empty clause on SAT");
                continue;
            }
            // The clause set is UNSAT: one empty clause, last, and the proof checks.
            assert!(!s.okay() && s.conflict().is_empty(), "{ctx}");
            let steps = parse(&buf.0.lock().unwrap(), format);
            assert_eq!(steps.iter().filter(|(del, l)| !del && l.is_empty()).count(), 1, "{ctx}: one empty clause");
            assert_eq!(steps.last(), Some(&(false, Vec::new())), "{ctx}: the empty clause comes last");
            rup::check(c.num_vars, &cnf_dimacs, &steps).unwrap_or_else(|e| panic!("{ctx}: {e}"));
            if let Some(tool) = &tool {
                let base = dir.join(format!("assume-full-{i}-{format:?}"));
                let (cnf_path, proof_path) = (base.with_extension("cnf"), base.with_extension("drat"));
                write_cnf(&cnf_path, &c);
                std::fs::write(&proof_path, &*buf.0.lock().unwrap()).unwrap();
                assert_verified(tool, &cnf_path, &proof_path, &format!("{ctx}: full"));
                let _ = std::fs::remove_file(&proof_path);
                let _ = std::fs::remove_file(&cnf_path);
                trimmed += 1;
            }
            if format == DratFormat::Text {
                refuted += 1;
            }
        }
    }
    println!("{by_assumptions} UNSAT under assumptions, {refuted} clause sets refuted; {trimmed} proofs verified by drat-trim");
    assert!(by_assumptions > 20 && refuted > 20, "degenerate split");
}

/// `cnf` plus the unit clauses `¬l` for every `l` in `conflict`.
fn with_units(cnf: &Cnf, conflict: &[i32]) -> Cnf {
    let mut c = cnf.clone();
    c.clauses.extend(conflict.iter().map(|&l| vec![oxisat::Lit::from_dimacs(-l).unwrap()]));
    c
}
