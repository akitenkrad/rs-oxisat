//! Model enumeration with blocking clauses guarded by a selector
//! (`Solver::enumerate_models`, `Solver::models`, `Solver::new_selector`).
//!
//! - The models found are exactly those of a brute-force enumeration, with and
//!   without a projection and under assumptions, each once.
//! - Afterwards the solver has its original solutions again (on the original
//!   variables), also after an enumeration stopped by a limit.
//! - With a proof sink, the blocking clauses and the final `¬a` are RAT lemmas:
//!   an UNSAT answer found after enumerating has a proof that drat-trim verifies
//!   against the original CNF, in its backward and forward (`-f`, every lemma
//!   checked) modes (`DRAT_TRIM`, or `bench/drat-trim/drat-trim`).

mod common;

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::{SplitMix64, random_3sat};
use oxisat::{Cnf, DratFormat, DratWriter, Lit, SolveResult, Solver, Var};

/// Every assignment of the `n` variables satisfying `cnf` and `assumptions`,
/// as bit masks.
fn brute_force(cnf: &Cnf, assumptions: &[Lit]) -> Vec<u32> {
    let n = cnf.num_vars;
    let holds = |m: u32, l: Lit| ((m >> l.var().index()) & 1 == 1) != l.sign();
    (0..1u32 << n)
        .filter(|&m| cnf.clauses.iter().all(|c| c.iter().any(|&l| holds(m, l))) && assumptions.iter().all(|&l| holds(m, l)))
        .collect()
}

/// The projections of `models` onto `vars`, as literal vectors.
fn project(models: &[u32], vars: &[Var]) -> BTreeSet<Vec<Lit>> {
    models
        .iter()
        .map(|&m| vars.iter().map(|&v| Lit::new(v, (m >> v.index()) & 1 == 0)).collect())
        .collect()
}

fn all_vars(n: usize) -> Vec<Var> {
    (0..n as u32).map(Var).collect()
}

#[test]
fn enumeration_matches_brute_force() {
    let mut rng = SplitMix64::new(0xE7E7_2026);
    let (mut cases, mut total_models) = (0, 0);
    for round in 0..150 {
        let n = 6 + rng.below(7) as usize;
        let m = (n as f64 * (1.0 + rng.below(30) as f64 / 10.0)) as usize;
        let cnf = random_3sat(n, m, rng.next_u64());
        let k = rng.below(3) as usize;
        let assumptions: Vec<Lit> = (0..k).map(|_| Lit::new(Var(rng.below(n as u64) as u32), rng.coin())).collect();
        let models = brute_force(&cnf, &assumptions);
        let mut proj: Vec<Var> = all_vars(n).into_iter().filter(|_| rng.coin()).collect();
        if rng.coin() {
            proj.reverse();
        }

        let mut s = common::load(&cnf);
        for (projection, vars) in [(None, all_vars(n)), (Some(proj.as_slice()), proj.clone())] {
            let ctx = format!("round {round}, projection {projection:?}, assumptions {assumptions:?}");
            let found = s.enumerate_models(&assumptions, projection, None);
            let expected = project(&models, &vars);
            let set: BTreeSet<Vec<Lit>> = found.iter().cloned().collect();
            assert_eq!(set.len(), found.len(), "{ctx}: a model was found twice");
            assert_eq!(set, expected, "{ctx}");
            for model in &found {
                assert_eq!(model.iter().map(|l| l.var()).collect::<Vec<_>>(), vars, "{ctx}: shape");
            }
            // A limit takes the first ones. Without a projection, the models now
            // also cover the selector of the enumeration above, fixed false.
            let some = s.enumerate_models(&assumptions, projection, Some(2));
            assert_eq!(some.len(), expected.len().min(2), "{ctx}");
            for m in &some {
                assert!(expected.contains(&m[..vars.len()]), "{ctx}");
                assert!(
                    m[vars.len()..].iter().all(|&l| l.sign() && s.fixed_value(l) == Some(true)),
                    "{ctx}: {m:?}"
                );
            }
            total_models += found.len();
            cases += 1;
        }
        // The solutions are back: the same models on the original variables.
        let again = s.enumerate_models(&[], Some(&all_vars(n)), None);
        assert_eq!(
            again.into_iter().collect::<BTreeSet<_>>(),
            project(&brute_force(&cnf, &[]), &all_vars(n)),
            "round {round}"
        );
        assert_eq!(s.num_vars(), n + 5, "round {round}: one selector per enumeration");
        assert!(s.okay() || models.is_empty() && brute_force(&cnf, &[]).is_empty());
    }
    eprintln!("{cases} enumerations, {total_models} models");
    assert!(total_models > 1000);
}

#[test]
fn a_dropped_iterator_restores_the_solutions() {
    let mut s = Solver::new();
    let v: Vec<Var> = (0..4).map(|_| s.new_var()).collect();
    s.add_clause(&[v[0].pos_lit(), v[1].pos_lit()]);
    let first: Vec<Vec<Lit>> = s.models(&[], Some(&v)).take(3).collect();
    assert_eq!(first.len(), 3);
    let sel = Var(4).pos_lit();
    assert_eq!(s.fixed_value(sel), Some(false), "the selector is released");
    // 3 × 4 models over v; none is blocked any more.
    assert_eq!(s.enumerate_models(&[], Some(&v), None).len(), 12);
    for m in &first {
        assert_eq!(s.solve_with(m), SolveResult::Sat);
    }
}

#[test]
fn unsat_and_empty_projection() {
    let mut s = Solver::new();
    let (a, b) = (s.new_var(), s.new_var());
    s.add_clause(&[a.pos_lit()]);
    assert_eq!(s.enumerate_models(&[a.neg_lit()], None, None), Vec::<Vec<Lit>>::new());
    assert_eq!(s.enumerate_models(&[], Some(&[]), None), vec![Vec::<Lit>::new()]);
    assert_eq!(s.enumerate_models(&[], Some(&[b]), None).len(), 2);
    s.add_clause(&[a.neg_lit()]);
    assert!(!s.okay());
    assert!(s.enumerate_models(&[], None, None).is_empty());
}

#[test]
fn selectors_switch_clauses() {
    let mut s = Solver::new();
    let x = s.new_var();
    let y = s.new_var();
    let s1 = s.new_selector();
    let s2 = s.new_selector();
    s.add_clause_with_selector(s1, &[x.pos_lit()]);
    s.add_clause_with_selector(s2, &[x.neg_lit(), y.pos_lit()]);
    assert_eq!(s.solve_with(&[s1, s2, y.neg_lit()]), SolveResult::Unsat);
    let mut conflict = s.conflict().to_vec();
    conflict.sort_unstable();
    let mut expected = vec![!s1, !s2, y.pos_lit()];
    expected.sort_unstable();
    assert_eq!(conflict, expected);
    assert!(s.okay());
    assert_eq!(s.solve_with(&[s1, y.neg_lit()]), SolveResult::Sat);
    assert_eq!(s.solve_with(&[y.neg_lit()]), SolveResult::Sat);
    s.release_selector(s2);
    assert_eq!(s.fixed_value(s2), Some(false));
    assert_eq!(s.solve_with(&[s1, s2]), SolveResult::Unsat);
    assert_eq!(s.solve_with(&[s1, y.neg_lit()]), SolveResult::Sat);
}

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

/// F (satisfiable) is loaded and its models enumerated, with a proof sink; then
/// the clauses of G are added, which make F ∧ G UNSAT, and the solver refutes it.
/// The proof — learnt clauses, blocking clauses, `¬a`, deletions, the empty
/// clause — must check against the CNF F ∧ G.
#[test]
fn proof_after_enumeration_verifies() {
    let Some(tool) = drat_trim() else { return };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("enumerate");
    std::fs::create_dir_all(&dir).unwrap();
    let mut rng = SplitMix64::new(0xD7A7_E7E7);
    let mut verified = 0;
    let mut round = 0;
    while verified < 16 {
        round += 1;
        assert!(round < 10_000, "could not build instances");
        let n = 30 + rng.below(20) as usize;
        let f = random_3sat(n, (n as f64 * 3.6) as usize, rng.next_u64());
        let g = random_3sat(n, (n as f64 * 2.5) as usize, rng.next_u64());
        let fg = Cnf {
            num_vars: n,
            clauses: f.clauses.iter().chain(&g.clauses).cloned().collect(),
        };
        if common::load(&f).solve() != SolveResult::Sat || common::load(&fg).solve() != SolveResult::Unsat {
            continue;
        }
        let format = if verified % 2 == 0 { DratFormat::Text } else { DratFormat::Binary };
        let buf = SharedBuf::default();
        let mut s = Solver::new();
        s.set_proof(Box::new(DratWriter::new(buf.clone(), format)));
        for _ in 0..n {
            s.new_var();
        }
        for c in &f.clauses {
            s.add_clause(c);
        }
        let proj: Vec<Var> = (0..n.min(12) as u32).map(Var).collect();
        let projection = if verified % 4 < 2 { Some(proj.as_slice()) } else { None };
        let models = s.enumerate_models(&[], projection, Some(40));
        assert!(!models.is_empty());
        // An UNSAT query under assumptions in between, and a second enumeration.
        let _ = s.solve_with(&[Var(0).pos_lit(), Var(1).neg_lit()]);
        let _ = s.enumerate_models(&[Var(2).pos_lit()], None, Some(5));
        for c in &g.clauses {
            s.add_clause(c);
        }
        assert_eq!(s.solve(), SolveResult::Unsat, "round {round}");
        s.flush_proof().unwrap();
        drop(s.take_proof());
        let proof = buf.0.lock().unwrap().clone();
        let base = dir.join(format!("r{round}"));
        let (cnf_path, proof_path) = (base.with_extension("cnf"), base.with_extension("drat"));
        write_cnf(&cnf_path, &fg);
        std::fs::write(&proof_path, &proof).unwrap();
        // The default (backward) mode checks only the lemmas the refutation
        // needs; the forward mode (`-f`) checks every lemma, the blocking
        // clauses and `¬a` included.
        for mode in [None, Some("-f")] {
            let out = Command::new(&tool)
                .arg(&cnf_path)
                .arg(&proof_path)
                .args(mode)
                .output()
                .expect("run drat-trim");
            let stdout = String::from_utf8_lossy(&out.stdout);
            let ok = stdout.lines().any(|l| l.trim_start_matches('\r') == "s VERIFIED");
            assert!(
                ok,
                "round {round} ({format:?}, {mode:?}, {} models): drat-trim did not verify:\n{stdout}",
                models.len()
            );
        }
        let _ = std::fs::remove_file(&proof_path);
        let _ = std::fs::remove_file(&cnf_path);
        verified += 1;
    }
}
