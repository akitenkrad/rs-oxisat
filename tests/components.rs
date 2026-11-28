//! Phase 8: the non-default component combinations (decision heuristic, restart
//! policy, reduction policy) run through the same checks as the default solver.
//!
//! For each combination of [`Vsids`] / [`Vmtf`], [`Luby`] / [`Glucose`] and
//! [`ActivityReduction`] / [`LbdReduction`] other than the default:
//!
//! - **differential**: random 3-SAT near the threshold, answers compared with the
//!   reference DPLL (20–50 variables) and splr (20–50 and 60–100 variables); every
//!   model passes `check_model`;
//! - **learnt soundness**: every learnt clause `C` still known (capped per
//!   instance) satisfies `CNF ∧ ¬C` UNSAT (reference DPLL), with the default
//!   options and with aggressive options; the learnt-clause bookkeeping adds up;
//! - **stress**: options that make restarts, reductions and garbage collection
//!   fire constantly ([`stress_options`]), answers vs splr, and each mechanism
//!   must actually have run on a share of the instances;
//! - **DRAT**: with a proof sink, the answer and the statistics are unchanged and
//!   every UNSAT proof passes the independent RUP checker (`common::rup`).
//!
//! In debug builds every garbage collection also checks the clause-database
//! invariants (including that exactly the learnt clauses carry an LBD word when
//! the reduction policy stores LBDs).

mod common;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use common::rup;
use common::{SplitMix64, random_3sat, splr_is_sat};
use minisat_rs::{
    ActivityReduction, BranchHeuristic, Cnf, DratFormat, DratWriter, Glucose, LBool, LbdReduction, Lit, Luby, ReductionPolicy, RestartPolicy,
    SolveResult, Solver, SolverOptions, Stats, Vmtf, Vsids, check_model, reference,
};

const BASE_SEED: u64 = 0xC0C0_2026_1128_0000;

fn load<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(cnf: &Cnf, opts: SolverOptions) -> Solver<B, R, D> {
    let mut s = Solver::<B, R, D>::with_components(opts);
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        if !s.add_clause(c) {
            break;
        }
    }
    s
}

fn model<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(s: &Solver<B, R, D>) -> Vec<bool> {
    s.model().iter().map(|&v| v == LBool::True).collect()
}

fn instance(seed: u64, min_vars: usize, max_vars: usize) -> Cnf {
    let span = (max_vars - min_vars + 1) as u64;
    let num_vars = min_vars + SplitMix64::new(seed ^ 0xA5A5_A5A5).below(span) as usize;
    random_3sat(num_vars, (4.26 * num_vars as f64).round() as usize, seed)
}

/// Options that make every mechanism fire on small instances: restarts after
/// 1, 1, 2, ... conflicts (Luby) or a short LBD queue with blocking from the
/// start and `K = 1.5`, so that a restart only needs the recent LBDs to be above
/// two thirds of the mean (Glucose), a tiny learnt limit (activity) or a reduction every few
/// conflicts (LBD), and garbage collection on any waste.
fn stress_options() -> SolverOptions {
    SolverOptions {
        garbage_frac: 0.0,
        restart_first: 1,
        learntsize_factor: 0.01,
        glucose_k: 1.5,
        glucose_lbd_queue: 5,
        glucose_trail_queue: 20,
        glucose_blocking_min: 0,
        reduce_first: 10,
        reduce_inc: 2,
        ..SolverOptions::default()
    }
}

fn differential<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(label: &str) {
    let mut sat = 0;
    let n = 300;
    for i in 0..n {
        let cnf = instance(BASE_SEED + i, 20, 50);
        let mut s = load::<B, R, D>(&cnf, SolverOptions::default());
        let ours = s.solve() == SolveResult::Sat;
        if ours {
            assert_eq!(check_model(&cnf, &model(&s)), Ok(()), "{label}: instance {i}: model");
            sat += 1;
        }
        let r = reference::solve(&cnf);
        assert_eq!(ours, r.is_some(), "{label}: instance {i}: vs reference");
        assert_eq!(ours, splr_is_sat(&cnf), "{label}: instance {i}: vs splr");
    }
    assert!(sat > 0 && sat < n, "{label}: degenerate split");
    for i in 0..100 {
        let cnf = instance(BASE_SEED + 0x8000 + i, 60, 100);
        let mut s = load::<B, R, D>(&cnf, SolverOptions::default());
        let ours = s.solve() == SolveResult::Sat;
        if ours {
            assert_eq!(check_model(&cnf, &model(&s)), Ok(()), "{label}: large instance {i}: model");
        }
        assert_eq!(ours, splr_is_sat(&cnf), "{label}: large instance {i}: vs splr");
    }
    println!("{label}: differential ok ({sat}/{n} SAT among the small instances)");
}

fn learnt_soundness<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(opts: SolverOptions, label: &str) {
    let mut checked = 0;
    for i in 0..100 {
        let cnf = instance(BASE_SEED + 0x4000 + i, 20, 40);
        let mut s = load::<B, R, D>(&cnf, opts);
        s.solve();
        let learnts: Vec<Vec<Lit>> = s.learnt_clauses().map(<[Lit]>::to_vec).collect();
        let stats = *s.stats();
        assert_eq!(
            learnts.iter().filter(|c| c.len() > 1).count(),
            s.num_learnts(),
            "{label}: instance {i}: stored learnts"
        );
        assert_eq!(
            learnts.len() as u64 + stats.removed_learnts,
            stats.learnts,
            "{label}: instance {i}: bookkeeping"
        );
        for c in learnts.iter().take(30) {
            let mut f = cnf.clone();
            for &l in c {
                f.clauses.push(vec![!l]);
            }
            assert!(
                reference::solve(&f).is_none(),
                "{label}: instance {i}: learnt clause {c:?} is not implied"
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "{label}: too few learnt clauses checked ({checked})");
    println!("{label}: {checked} learnt clauses implied");
}

fn stress<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(label: &str) {
    let n = 300;
    let (mut restarts, mut reduces, mut gcs, mut removed) = (0, 0, 0, 0);
    let mut totals = Stats::default();
    for i in 0..n {
        let cnf = instance(BASE_SEED + 0x2000 + i, 30, 60);
        let mut s = load::<B, R, D>(&cnf, stress_options());
        let ours = s.solve() == SolveResult::Sat;
        if ours {
            assert_eq!(check_model(&cnf, &model(&s)), Ok(()), "{label}: instance {i}: model");
        }
        assert_eq!(ours, splr_is_sat(&cnf), "{label}: instance {i}: vs splr");
        let st = s.stats();
        restarts += (st.restarts > 0) as usize;
        reduces += (st.reduce_dbs > 0) as usize;
        gcs += (st.gcs > 0) as usize;
        removed += (st.removed_learnts > 0) as usize;
        totals.conflicts += st.conflicts;
        totals.restarts += st.restarts;
        totals.reduce_dbs += st.reduce_dbs;
        totals.gcs += st.gcs;
    }
    println!(
        "{label}: stress: with restarts {restarts}/{n}, reduce_db {reduces}/{n}, GC {gcs}/{n}, removed {removed}/{n}; \
         conflicts {}, restarts {}, reduce_dbs {}, GCs {}",
        totals.conflicts, totals.restarts, totals.reduce_dbs, totals.gcs
    );
    for (name, count) in [("restarts", restarts), ("reduce_db", reduces), ("gc", gcs), ("removed", removed)] {
        assert!(count * 2 >= n as usize, "{label}: {name} ran on only {count}/{n} instances");
    }
}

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

fn solve_with_proof<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(
    cnf: &Cnf,
    opts: SolverOptions,
    proof: bool,
) -> (SolveResult, Stats, Vec<u8>) {
    let buf = SharedBuf::default();
    let mut s = Solver::<B, R, D>::with_components(opts);
    if proof {
        s.set_proof(Box::new(DratWriter::new(buf.clone(), DratFormat::Text)));
    }
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        s.add_clause(c);
    }
    let result = if s.simplify() { s.solve() } else { SolveResult::Unsat };
    s.flush_proof().expect("proof written to memory");
    let bytes = buf.0.lock().unwrap().clone();
    (result, *s.stats(), bytes)
}

fn drat<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(label: &str) {
    let mut unsat = 0;
    let mut deletions = 0usize;
    for opts in [SolverOptions::default(), stress_options()] {
        for i in 0..100 {
            let cnf = instance(BASE_SEED + 0x6000 + i, 30, 60);
            let (plain, plain_stats, _) = solve_with_proof::<B, R, D>(&cnf, opts, false);
            let (res, stats, bytes) = solve_with_proof::<B, R, D>(&cnf, opts, true);
            assert_eq!(res, plain, "{label}: instance {i}: answer with vs without proof");
            assert_eq!(stats, plain_stats, "{label}: instance {i}: statistics with vs without proof");
            if res == SolveResult::Unsat {
                let steps = rup::parse_text(std::str::from_utf8(&bytes).unwrap()).expect("parse proof");
                deletions += steps.iter().filter(|(del, _)| *del).count();
                rup::check(cnf.num_vars, &cnf.to_dimacs_vecs(), &steps).unwrap_or_else(|e| panic!("{label}: instance {i}: {e}"));
                unsat += 1;
            }
        }
    }
    assert!(unsat > 20, "{label}: too few UNSAT instances ({unsat})");
    assert!(deletions > 0, "{label}: no deletion was checked");
    println!("{label}: {unsat} UNSAT proofs checked ({deletions} deletions)");
}

macro_rules! combination {
    ($name:ident, $b:ty, $r:ty, $d:ty) => {
        mod $name {
            use super::*;
            const LABEL: &str = stringify!($name);

            #[test]
            fn differential_vs_reference_and_splr() {
                differential::<$b, $r, $d>(LABEL);
            }

            #[test]
            fn learnt_clauses_are_implied() {
                learnt_soundness::<$b, $r, $d>(SolverOptions::default(), LABEL);
                learnt_soundness::<$b, $r, $d>(stress_options(), &format!("{LABEL} (stress options)"));
            }

            #[test]
            fn stress_restarts_reduction_and_gc() {
                stress::<$b, $r, $d>(LABEL);
            }

            #[test]
            fn drat_proofs_check() {
                drat::<$b, $r, $d>(LABEL);
            }
        }
    };
}

combination!(vsids_luby_lbd, Vsids, Luby, LbdReduction);
combination!(vsids_glucose_activity, Vsids, Glucose, ActivityReduction);
combination!(vsids_glucose_lbd, Vsids, Glucose, LbdReduction);
combination!(vmtf_luby_activity, Vmtf, Luby, ActivityReduction);
combination!(vmtf_luby_lbd, Vmtf, Luby, LbdReduction);
combination!(vmtf_glucose_activity, Vmtf, Glucose, ActivityReduction);
combination!(vmtf_glucose_lbd, Vmtf, Glucose, LbdReduction);

/// The default type parameters are MiniSat's components: `Solver` and the explicit
/// `Solver<Vsids, Luby, ActivityReduction>` search identically.
#[test]
fn default_parameters_are_the_minisat_components() {
    for i in 0..50 {
        let cnf = instance(BASE_SEED + 0x7000 + i, 40, 70);
        let mut a = load::<Vsids, Luby, ActivityReduction>(&cnf, SolverOptions::default());
        let mut b = common::load(&cnf);
        assert_eq!(a.solve(), b.solve());
        assert_eq!(a.stats(), b.stats(), "instance {i}");
    }
}

/// On 80–100-variable instances, the Glucose restart policy (with `K = 1.2`) and
/// the LBD reduction (first after 50 conflicts) actually run. (The stored LBDs
/// are checked by the solver's unit tests and, in debug builds, by the invariant
/// check after every garbage collection.)
#[test]
fn lbd_policies_record_lbds_and_glucose_restarts() {
    let mut restarts = 0;
    let mut reductions = 0;
    for i in 0..50 {
        let cnf = instance(BASE_SEED + 0x7800 + i, 80, 100);
        let opts = SolverOptions {
            reduce_first: 50,
            reduce_inc: 10,
            glucose_k: 1.2,
            glucose_blocking_min: 0,
            ..SolverOptions::default()
        };
        let mut s = load::<Vsids, Glucose, LbdReduction>(&cnf, opts);
        s.solve();
        restarts += s.stats().restarts;
        reductions += s.stats().reduce_dbs;
    }
    assert!(restarts > 0, "Glucose never restarted");
    assert!(reductions > 0, "LBD reduction never ran");
}
