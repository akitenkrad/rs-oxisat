//! The preprocessor (`Solver::enable_preprocessing`, MiniSat 2.2's
//! `SimpSolver`): variable elimination, subsumption, self-subsuming resolution.
//!
//! - On random small CNFs (clauses of 1–4 literals, so that elimination fires),
//!   the answer with the preprocessor equals the reference DPLL's, and every
//!   model satisfies the original clauses (the eliminated variables included);
//!   also with `asymm`, `rcheck`, `grow`, no clause limit and `eliminate(true)`.
//! - Incremental use: frozen variables as assumptions over many calls; unfrozen
//!   variables as assumptions and new clauses that revive eliminated variables
//!   (also recursively); the answers equal those of a solver without the
//!   preprocessor.
//! - A revival under a proof sink panics.
//! - `models` and `minimize_core` give the same model sets and minimal cores
//!   as without the preprocessor; the budgets and the interrupt still work.
//! - Proofs: every UNSAT proof written with the preprocessor passes the RUP
//!   checker, and drat-trim (`DRAT_TRIM`, or `bench/drat-trim/drat-trim`)
//!   verifies some of them and that of `oxisat -pre --proof`.

mod common;

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::{SplitMix64, rup};
use oxisat::{Cnf, DratFormat, DratWriter, LBool, Lit, SimpOptions, SolveResult, Solver, Var, check_model, reference};

/// A random CNF with clauses of 1 to 4 distinct variables (mostly 2 and 3).
fn random_cnf(rng: &mut SplitMix64, n: usize, m: usize) -> Cnf {
    let mut clauses = Vec::with_capacity(m);
    while clauses.len() < m {
        let k = match rng.below(20) {
            0 => 1,
            1..=7 => 2,
            8..=17 => 3,
            _ => 4,
        }
        .min(n);
        let mut vars: Vec<u32> = Vec::new();
        while vars.len() < k {
            let v = rng.below(n as u64) as u32;
            if !vars.contains(&v) {
                vars.push(v);
            }
        }
        clauses.push(vars.iter().map(|&v| Lit::new(Var(v), rng.coin())).collect());
    }
    Cnf { num_vars: n, clauses }
}

fn load(cnf: &Cnf, simp: Option<SimpOptions>) -> Solver {
    let mut s = Solver::new();
    if let Some(o) = simp {
        s.enable_preprocessing(o);
    }
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        s.add_clause(c);
    }
    s
}

fn bool_model(s: &Solver) -> Vec<bool> {
    s.model().iter().map(|&v| v == LBool::True).collect()
}

fn holds(model: &[LBool], l: Lit) -> bool {
    model[l.var().index()] == if l.sign() { LBool::False } else { LBool::True }
}

/// The CNF plus unit clauses for `assumptions`.
fn with_units(cnf: &Cnf, assumptions: &[Lit]) -> Cnf {
    let mut c = cnf.clone();
    c.clauses.extend(assumptions.iter().map(|&l| vec![l]));
    c
}

fn option_sets() -> Vec<(&'static str, SimpOptions, bool)> {
    let d = SimpOptions::default();
    vec![
        ("default", d, false),
        ("turn off", d, true),
        ("asymm", SimpOptions { use_asymm: true, ..d }, false),
        ("rcheck", SimpOptions { use_rcheck: true, ..d }, false),
        (
            "grow 3, no limits",
            SimpOptions {
                grow: 3,
                clause_lim: -1,
                subsumption_lim: -1,
                ..d
            },
            false,
        ),
        ("no elim", SimpOptions { use_elim: false, ..d }, false),
        ("gc", SimpOptions { simp_garbage_frac: 0.0, ..d }, true),
    ]
}

#[test]
fn answers_and_models_match_the_reference() {
    let mut rng = SplitMix64::new(0x5150_2026);
    for (label, opts, turn_off) in option_sets() {
        let (mut sat, mut unsat, mut eliminated) = (0, 0, 0u64);
        for round in 0..400 {
            let n = 4 + rng.below(22) as usize;
            let m = (n as f64 * (0.8 + rng.below(30) as f64 / 10.0)) as usize;
            let cnf = random_cnf(&mut rng, n, m);
            let mut s = load(&cnf, Some(opts));
            let ok = s.eliminate(turn_off);
            eliminated += s.simp_stats().unwrap().eliminated_vars;
            let got = if ok { s.solve() } else { SolveResult::Unsat };
            let expect = reference::solve(&cnf);
            assert_eq!(got == SolveResult::Sat, expect.is_some(), "{label}, round {round}: answer");
            if got == SolveResult::Sat {
                sat += 1;
                assert_eq!(check_model(&cnf, &bool_model(&s)), Ok(()), "{label}, round {round}: model");
                assert!(
                    s.model().iter().all(|v| !v.is_undef()),
                    "{label}, round {round}: every variable has a value"
                );
            } else {
                unsat += 1;
            }
        }
        assert!(sat > 50 && unsat > 50, "{label}: {sat} SAT, {unsat} UNSAT");
        if opts.use_elim {
            assert!(eliminated > 500, "{label}: only {eliminated} variables eliminated");
        } else {
            assert_eq!(eliminated, 0, "{label}");
        }
    }
}

#[test]
fn elimination_inside_solve_matches_the_reference() {
    // No explicit `eliminate`: `solve` runs it (MiniSat's `do_simp`).
    let mut rng = SplitMix64::new(0x5150_0001);
    let mut eliminated = 0;
    for round in 0..400 {
        let n = 4 + rng.below(20) as usize;
        let cnf = random_cnf(&mut rng, n, n * 2);
        let mut s = load(&cnf, Some(SimpOptions::default()));
        let r = s.solve();
        eliminated += s.simp_stats().unwrap().eliminated_vars;
        assert_eq!(r == SolveResult::Sat, reference::solve(&cnf).is_some(), "round {round}");
        if r == SolveResult::Sat {
            assert_eq!(check_model(&cnf, &bool_model(&s)), Ok(()), "round {round}");
        }
        // A second call (nothing new to eliminate) gives the same answer.
        assert_eq!(s.solve(), r, "round {round}: second call");
    }
    assert!(eliminated > 500);
}

#[test]
fn frozen_assumptions_over_many_calls() {
    let mut rng = SplitMix64::new(0xF002_0007);
    let mut checked = 0;
    for round in 0..120 {
        let n = 8 + rng.below(16) as usize;
        let cnf = random_cnf(&mut rng, n, (n as f64 * 1.6) as usize);
        let mut s = load(&cnf, Some(SimpOptions::default()));
        let mut plain = load(&cnf, None);
        let frozen: Vec<Var> = (0..n as u32).map(Var).filter(|_| rng.below(3) == 0).collect();
        for &v in &frozen {
            s.freeze(v);
        }
        if !s.eliminate(false) {
            assert_eq!(plain.solve(), SolveResult::Unsat, "round {round}");
            continue;
        }
        for &v in &frozen {
            assert!(!s.is_eliminated(v) && s.is_frozen(v), "round {round}: a frozen variable was eliminated");
        }
        for call in 0..10 {
            let k = rng.below(frozen.len() as u64 + 1) as usize;
            let a: Vec<Lit> = (0..k)
                .map(|_| Lit::new(frozen[rng.below(frozen.len().max(1) as u64) as usize], rng.coin()))
                .collect();
            let a = if frozen.is_empty() { Vec::new() } else { a };
            let got = s.solve_with(&a);
            assert_eq!(got, plain.solve_with(&a), "round {round}, call {call}");
            if got == SolveResult::Sat {
                assert_eq!(check_model(&cnf, &bool_model(&s)), Ok(()), "round {round}, call {call}");
                assert!(a.iter().all(|&l| holds(s.model(), l)), "round {round}, call {call}: assumptions");
            } else {
                assert_eq!(
                    reference::solve(&with_units(&cnf, s.conflict().iter().map(|&l| !l).collect::<Vec<_>>().as_slice())),
                    None,
                    "round {round}, call {call}: the conflict is implied"
                );
            }
            checked += 1;
        }
        assert_eq!(s.simp_stats().unwrap().revived_vars, 0, "round {round}: frozen variables need no revival");
    }
    assert!(checked > 500);
}

#[test]
fn revival_by_assumptions_and_clauses() {
    let mut rng = SplitMix64::new(0x02EF_17A1);
    let (mut revived, mut checked) = (0, 0);
    for round in 0..200 {
        let n = 6 + rng.below(14) as usize;
        let mut cnf = random_cnf(&mut rng, n, (n as f64 * 1.4) as usize);
        let mut s = load(&cnf, Some(SimpOptions::default()));
        let mut plain = load(&cnf, None);
        for call in 0..8 {
            if rng.coin() {
                // Assumptions on any variables (eliminated ones are revived).
                let k = 1 + rng.below(3) as usize;
                let a: Vec<Lit> = (0..k).map(|_| Lit::new(Var(rng.below(n as u64) as u32), rng.coin())).collect();
                let got = s.solve_with(&a);
                assert_eq!(got, plain.solve_with(&a), "round {round}, call {call}: assumptions {a:?}");
                if got == SolveResult::Sat {
                    assert_eq!(check_model(&cnf, &bool_model(&s)), Ok(()), "round {round}, call {call}");
                    assert!(a.iter().all(|&l| holds(s.model(), l)), "round {round}, call {call}");
                }
            } else {
                // A new clause (eliminated variables in it are revived).
                let c = random_cnf(&mut rng, n, 1).clauses.remove(0);
                s.add_clause(&c);
                plain.add_clause(&c);
                cnf.clauses.push(c);
                let got = s.solve();
                assert_eq!(got, plain.solve(), "round {round}, call {call}: after a clause");
                if got == SolveResult::Sat {
                    assert_eq!(check_model(&cnf, &bool_model(&s)), Ok(()), "round {round}, call {call}");
                }
            }
            checked += 1;
            if !plain.okay() {
                break;
            }
        }
        revived += s.simp_stats().unwrap().revived_vars;
    }
    assert!(revived > 50, "only {revived} revivals");
    assert!(checked > 800);
}

/// The chain `a ∨ b`, `¬b ∨ c`, `¬c ∨ d` with `a` and `d` frozen: `b` and `c`
/// are both eliminated. Reviving the one eliminated first must revive the other
/// too, since its removed clauses contain it.
#[test]
fn revival_is_recursive() {
    let build = || {
        let mut s = Solver::new();
        s.enable_preprocessing(SimpOptions::default());
        let v: Vec<Var> = (0..4).map(|_| s.new_var()).collect();
        let (a, b, c, d) = (v[0], v[1], v[2], v[3]);
        s.freeze(a);
        s.freeze(d);
        s.add_clause(&[a.pos_lit(), b.pos_lit()]);
        s.add_clause(&[b.neg_lit(), c.pos_lit()]);
        s.add_clause(&[c.neg_lit(), d.pos_lit()]);
        assert!(s.eliminate(false));
        assert!(s.is_eliminated(b) && s.is_eliminated(c), "b and c eliminated");
        (s, a, b, c, d)
    };
    let mut counts = Vec::new();
    for revive_b in [true, false] {
        let (mut s, a, b, c, d) = build();
        let x = if revive_b { b } else { c };
        // With ¬a, `a ∨ b` forces b, and b → c: so ¬x contradicts.
        let r = s.solve_with(&[a.neg_lit(), x.neg_lit()]);
        assert_eq!(r, SolveResult::Unsat, "¬a forces b and c");
        assert!(!s.is_eliminated(x));
        let st = s.simp_stats().unwrap();
        counts.push(st.revived_vars);
        // Everything is consistent afterwards.
        assert_eq!(s.solve_with(&[a.neg_lit(), d.pos_lit()]), SolveResult::Sat);
        assert!(holds(s.model(), b.pos_lit()) && holds(s.model(), c.pos_lit()));
    }
    counts.sort_unstable();
    assert_eq!(counts, vec![1, 2], "one order revives one variable, the other both");
}

/// A `Write` into a shared buffer.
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

#[test]
#[should_panic(expected = "proof sink")]
fn revival_with_a_proof_sink_panics() {
    let mut s = Solver::new();
    s.set_proof(Box::new(DratWriter::new(SharedBuf::default(), DratFormat::Text)));
    s.enable_preprocessing(SimpOptions::default());
    let v: Vec<Var> = (0..3).map(|_| s.new_var()).collect();
    s.freeze(v[0]);
    s.freeze(v[2]);
    s.add_clause(&[v[0].pos_lit(), v[1].pos_lit()]);
    s.add_clause(&[v[1].neg_lit(), v[2].pos_lit()]);
    assert!(s.eliminate(false));
    assert!(s.is_eliminated(v[1]));
    s.add_clause(&[v[1].pos_lit()]);
}

#[test]
fn fixed_value_is_none_for_eliminated_variables() {
    let mut s = Solver::new();
    s.enable_preprocessing(SimpOptions::default());
    let v: Vec<Var> = (0..3).map(|_| s.new_var()).collect();
    s.add_clause(&[v[0].pos_lit(), v[1].pos_lit()]);
    s.add_clause(&[v[1].neg_lit(), v[2].pos_lit()]);
    assert!(s.eliminate(false));
    for &x in &v {
        if s.is_eliminated(x) {
            assert_eq!(s.fixed_value(x.pos_lit()), None);
        }
    }
    assert!(v.iter().any(|&x| s.is_eliminated(x)));
}

#[test]
fn selectors_are_frozen() {
    let mut s = Solver::new();
    s.enable_preprocessing(SimpOptions::default());
    let x = s.new_var();
    let sel = s.new_selector();
    assert!(s.is_frozen(sel.var()));
    s.add_clause_with_selector(sel, &[x.pos_lit()]);
    assert_eq!(s.solve_with(&[sel, x.neg_lit()]), SolveResult::Unsat);
    assert_eq!(s.solve_with(&[x.neg_lit()]), SolveResult::Sat);
    assert!(!s.is_eliminated(sel.var()));
}

fn brute_force(cnf: &Cnf, assumptions: &[Lit]) -> Vec<u32> {
    let n = cnf.num_vars;
    let h = |m: u32, l: Lit| ((m >> l.var().index()) & 1 == 1) != l.sign();
    (0..1u32 << n)
        .filter(|&m| cnf.clauses.iter().all(|c| c.iter().any(|&l| h(m, l))) && assumptions.iter().all(|&l| h(m, l)))
        .collect()
}

#[test]
fn models_match_those_without_preprocessing() {
    let mut rng = SplitMix64::new(0x0030_DE15);
    let mut total = 0;
    for round in 0..150 {
        let n = 5 + rng.below(7) as usize;
        let cnf = random_cnf(&mut rng, n, (n as f64 * 1.2) as usize);
        let proj: Option<Vec<Var>> = if rng.coin() {
            Some((0..n as u32).map(Var).filter(|_| rng.coin()).collect())
        } else {
            None
        };
        let a: Vec<Lit> = if rng.below(3) == 0 {
            vec![Lit::new(Var(rng.below(n as u64) as u32), rng.coin())]
        } else {
            vec![]
        };
        let mut s = load(&cnf, Some(SimpOptions::default()));
        // Eliminate first, so that the enumeration has to revive variables.
        if !s.eliminate(false) {
            assert!(brute_force(&cnf, &[]).is_empty(), "round {round}");
            continue;
        }
        let frozen_before: Vec<bool> = (0..n as u32).map(|v| s.is_frozen(Var(v))).collect();
        let got: BTreeSet<Vec<Lit>> = s.enumerate_models(&a, proj.as_deref(), None).into_iter().collect();
        let mut plain = load(&cnf, None);
        let expect: BTreeSet<Vec<Lit>> = plain.enumerate_models(&a, proj.as_deref(), None).into_iter().collect();
        assert_eq!(got, expect, "round {round}");
        // The projection's models agree with brute force too.
        let vars: Vec<Var> = proj.clone().unwrap_or_else(|| (0..n as u32).map(Var).collect());
        let bf: BTreeSet<Vec<Lit>> = brute_force(&cnf, &a)
            .iter()
            .map(|&m| vars.iter().map(|&v| Lit::new(v, (m >> v.index()) & 1 == 0)).collect())
            .collect();
        assert_eq!(got, bf, "round {round}: brute force");
        total += got.len();
        // The freezing state is back, and the solver still solves.
        let frozen_after: Vec<bool> = (0..n as u32).map(|v| s.is_frozen(Var(v))).collect();
        assert_eq!(frozen_before, frozen_after, "round {round}: frozen state restored");
        let r = s.solve();
        assert_eq!(r == SolveResult::Sat, !brute_force(&cnf, &[]).is_empty(), "round {round}: after");
        if r == SolveResult::Sat {
            assert_eq!(check_model(&cnf, &bool_model(&s)), Ok(()), "round {round}");
        }
    }
    assert!(total > 300, "{total} models");
}

#[test]
fn minimal_cores_match_those_without_preprocessing() {
    let mut rng = SplitMix64::new(0xC0DE_5151);
    let mut cores = 0;
    for round in 0..200 {
        let n = 8 + rng.below(12) as usize;
        let cnf = random_cnf(&mut rng, n, (n as f64 * 1.3) as usize);
        let k = 2 + rng.below(6) as usize;
        let a: Vec<Lit> = (0..k).map(|_| Lit::new(Var(rng.below(n as u64) as u32), rng.coin())).collect();
        let mut s = load(&cnf, Some(SimpOptions::default()));
        let mut plain = load(&cnf, None);
        if !s.eliminate(false) {
            continue;
        }
        let got = s.minimize_core(&a);
        let expect = plain.minimize_core(&a);
        assert_eq!(got.is_some(), expect.is_some(), "round {round}");
        if let Some(core) = got {
            cores += 1;
            // UNSAT and minimal, by the reference.
            assert_eq!(reference::solve(&with_units(&cnf, &core)), None, "round {round}: core is UNSAT");
            for i in 0..core.len() {
                let mut rest = core.clone();
                rest.remove(i);
                assert!(reference::solve(&with_units(&cnf, &rest)).is_some(), "round {round}: core is minimal");
            }
            assert!(core.iter().all(|l| a.contains(l)));
        }
        for v in 0..n as u32 {
            assert!(!s.is_frozen(Var(v)), "round {round}: assumptions thawed after minimize_core");
        }
    }
    assert!(cores > 40, "{cores} cores");
}

#[test]
fn budgets_and_interrupts_with_preprocessing() {
    let mut rng = SplitMix64::new(0x00B0_D6E7);
    for round in 0..60 {
        let n = 30 + rng.below(30) as usize;
        let cnf = common::random_3sat(n, (n as f64 * 4.26) as usize, rng.next_u64());
        let expect = reference::solve(&cnf).is_some();
        let mut s = load(&cnf, Some(SimpOptions::default()));
        s.set_conflict_budget(Some(5));
        let mut calls = 0;
        let r = loop {
            calls += 1;
            assert!(calls < 10_000);
            if let Some(r) = s.solve_limited(&[]) {
                break r;
            }
            assert!(s.okay() && s.model().is_empty(), "round {round}: a stopped call");
        };
        assert_eq!(r == SolveResult::Sat, expect, "round {round}");
        if r == SolveResult::Sat {
            assert_eq!(check_model(&cnf, &bool_model(&s)), Ok(()), "round {round}");
        }
        // With the flag raised, a limited call stops at once (also inside
        // the elimination), and the next call after clearing decides.
        let mut t = load(&cnf, Some(SimpOptions::default()));
        t.interrupt_handle().interrupt();
        assert_eq!(t.solve_limited(&[]), None, "round {round}: interrupted");
        t.clear_interrupt();
        assert_eq!(
            t.solve_limited(&[]).map(|r| r == SolveResult::Sat),
            Some(expect),
            "round {round}: after clearing"
        );
        if expect {
            assert_eq!(check_model(&cnf, &bool_model(&t)), Ok(()), "round {round}");
        }
    }
}

#[test]
fn no_preprocessing_changes_nothing() {
    // The preprocessing API on a solver without it: no-ops.
    let mut rng = SplitMix64::new(0x0FF);
    for _ in 0..50 {
        let cnf = common::random_3sat(30, 120, rng.next_u64());
        let mut a = load(&cnf, None);
        let mut b = load(&cnf, None);
        b.freeze(Var(0));
        b.thaw(Var(1));
        b.set_simp_on_solve(true, true);
        assert!(!b.is_eliminated(Var(0)) && !b.is_frozen(Var(0)) && b.simp_stats().is_none());
        assert_eq!(a.eliminate(false), b.simplify());
        assert_eq!(a.solve(), b.solve());
        assert_eq!(a.stats(), b.stats());
    }
}

// ---------------------------------------------------------------------
// Proofs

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

/// Solves with the preprocessor and a text proof; returns the answer and the proof.
fn solve_with_proof(cnf: &Cnf, opts: SimpOptions, turn_off: bool) -> (SolveResult, Vec<u8>, u64) {
    let buf = SharedBuf::default();
    let mut s = Solver::new();
    s.set_proof(Box::new(DratWriter::new(buf.clone(), DratFormat::Text)));
    s.enable_preprocessing(opts);
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        s.add_clause(c);
    }
    let r = if s.eliminate(turn_off) { s.solve() } else { SolveResult::Unsat };
    s.flush_proof().unwrap();
    let elim = s.simp_stats().unwrap().eliminated_vars;
    if r == SolveResult::Sat {
        assert_eq!(check_model(cnf, &bool_model(&s)), Ok(()));
    }
    let proof = buf.0.lock().unwrap().clone();
    (r, proof, elim)
}

#[test]
fn proofs_pass_the_rup_checker() {
    let mut rng = SplitMix64::new(0xD2A7_5151);
    for (label, opts, turn_off) in option_sets() {
        let mut unsat = 0;
        for round in 0..200 {
            let n = 6 + rng.below(30) as usize;
            let cnf = random_cnf(&mut rng, n, (n as f64 * 2.6) as usize);
            let (r, proof, _) = solve_with_proof(&cnf, opts, turn_off);
            assert_eq!(r == SolveResult::Sat, reference::solve(&cnf).is_some(), "{label}, round {round}");
            if r == SolveResult::Unsat {
                unsat += 1;
                let steps = rup::parse_text(std::str::from_utf8(&proof).unwrap()).unwrap();
                rup::check(cnf.num_vars, &cnf.to_dimacs_vecs(), &steps).unwrap_or_else(|e| panic!("{label}, round {round}: {e}"));
            }
        }
        assert!(unsat > 30, "{label}: {unsat} UNSAT");
    }
}

#[test]
fn proofs_verify_with_drat_trim() {
    let Some(tool) = drat_trim() else { return };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("simp");
    std::fs::create_dir_all(&dir).unwrap();
    let mut rng = SplitMix64::new(0xD7A7_5150);
    let (mut verified, mut eliminated) = (0, 0);
    let mut round = 0;
    while verified < 40 {
        round += 1;
        assert!(round < 5_000);
        let n = 40 + rng.below(40) as usize;
        // Without unit clauses, so that the refutation needs more than propagation.
        let mut cnf = random_cnf(&mut rng, n, (n as f64 * 2.2) as usize);
        cnf.clauses.retain(|c| c.len() > 1);
        let opts = if round % 2 == 0 {
            SimpOptions::default()
        } else {
            SimpOptions {
                use_asymm: true,
                grow: 2,
                ..SimpOptions::default()
            }
        };
        let (r, proof, elim) = solve_with_proof(&cnf, opts, round % 3 == 0);
        if r != SolveResult::Unsat {
            continue;
        }
        eliminated += elim;
        let (c, p) = (dir.join(format!("{round}.cnf")), dir.join(format!("{round}.drat")));
        write_cnf(&c, &cnf);
        std::fs::write(&p, &proof).unwrap();
        for extra in [&[][..], &["-f"][..]] {
            let out = Command::new(&tool).arg(&c).arg(&p).args(extra).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                text.lines().any(|l| l.trim() == "s VERIFIED"),
                "round {round} {extra:?}: drat-trim says\n{text}"
            );
        }
        verified += 1;
    }
    assert!(eliminated > 100, "{eliminated} variables eliminated");
}

#[test]
fn cli_pre_proof_verifies_with_drat_trim() {
    let Some(tool) = drat_trim() else { return };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("simp-cli");
    std::fs::create_dir_all(&dir).unwrap();
    let mut rng = SplitMix64::new(0xC11_5150);
    let mut verified = 0;
    let mut round = 0;
    while verified < 5 {
        round += 1;
        assert!(round < 1_000);
        let cnf = random_cnf(&mut rng, 60, 150);
        if reference::solve(&cnf).is_some() {
            continue;
        }
        let (c, p) = (dir.join(format!("{round}.cnf")), dir.join(format!("{round}.drat")));
        write_cnf(&c, &cnf);
        let out = Command::new(env!("CARGO_BIN_EXE_oxisat"))
            .arg("-pre")
            .arg("--proof")
            .arg(&p)
            .arg(&c)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(20));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.lines().any(|l| l.starts_with("c elim vars:")), "{stdout}");
        let out = Command::new(&tool).arg(&c).arg(&p).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.lines().any(|l| l.trim() == "s VERIFIED"), "round {round}: drat-trim says\n{text}");
        verified += 1;
    }
}

#[test]
fn cli_pre_output() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("simp-cli");
    std::fs::create_dir_all(&dir).unwrap();
    let c = dir.join("chain.cnf");
    std::fs::write(&c, "p cnf 4 3\n1 2 0\n-2 3 0\n-3 4 0\n").unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_oxisat")).args(args).arg(&c).output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap())
    };
    let (code, plain) = run(&[]);
    assert_eq!(code, Some(10));
    assert!(
        !plain.contains("Eliminated") && !plain.contains("elim vars") && !plain.contains("simp time"),
        "{plain}"
    );
    let (code, pre) = run(&["-pre"]);
    assert_eq!(code, Some(10));
    assert!(pre.lines().any(|l| l.starts_with("c |  Eliminated clauses:")), "{pre}");
    assert!(pre.lines().any(|l| l.starts_with("c simp time:")), "{pre}");
    let elim: u64 = pre.lines().find_map(|l| l.strip_prefix("c elim vars:")).unwrap().trim().parse().unwrap();
    assert!(elim > 0);
    let (_, quiet) = run(&["-pre", "-verb=0"]);
    assert!(!quiet.contains("Eliminated") && !quiet.contains("simp time"));
    let (code, noelim) = run(&["-pre", "-no-elim"]);
    assert_eq!(code, Some(10));
    assert!(noelim.lines().any(|l| l == "c elim vars:    0"), "{noelim}");
    let j = dir.join("chain.json");
    let (_, _) = run(&["-pre", &format!("-stats-json={}", j.display())]);
    let json = std::fs::read_to_string(&j).unwrap();
    assert!(
        json.contains("\"simp\":{\"eliminated_vars\":") && json.contains("\"simp_time\":"),
        "{json}"
    );
    for bad in ["-cl-lim=-2", "-sub-lim=-5", "-simp-gc-frac=0", "-pre=1"] {
        let (code, _) = run(&[bad]);
        assert_eq!(code, Some(1), "{bad}");
    }
}
