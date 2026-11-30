//! Progress reports (`Solver::set_progress`, MiniSat's table at `-verb=1`).
//!
//! - The search and its statistics are the same with and without a sink, for
//!   every component combination.
//! - Each call reports `solve_start`, then rows after conflicts 100, 250, 475,
//!   812, ... of the call (MiniSat's `learntsize_adjust` schedule), then
//!   `solve_end`, also when a limit stops it.

mod common;

use std::sync::{Arc, Mutex};

use common::{SplitMix64, random_3sat};
use oxisat::{
    ActivityReduction, BranchHeuristic, Cnf, Glucose, LbdReduction, Luby, Progress, ProgressSink, ReductionPolicy, RestartPolicy, SolveResult,
    Solver, SolverOptions, Vmtf, Vsids,
};

#[derive(Clone, Debug, PartialEq)]
enum Event {
    Start,
    Row(Progress),
    End,
}

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Event>>>);

impl ProgressSink for Recorder {
    fn solve_start(&mut self) {
        self.0.lock().unwrap().push(Event::Start);
    }
    fn progress(&mut self, p: &Progress) {
        self.0.lock().unwrap().push(Event::Row(*p));
    }
    fn solve_end(&mut self) {
        self.0.lock().unwrap().push(Event::End);
    }
}

fn load<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(cnf: &Cnf) -> Solver<B, R, D> {
    let mut s = Solver::<B, R, D>::with_components(SolverOptions::default());
    for _ in 0..cnf.num_vars {
        s.new_var();
    }
    for c in &cnf.clauses {
        s.add_clause(c);
    }
    s
}

/// MiniSat's schedule: the conflict counts (within a call) after which a row is
/// printed, up to `max`.
fn schedule(max: u64) -> Vec<u64> {
    let (mut confl, mut at, mut out) = (100.0f64, 0u64, Vec::new());
    loop {
        at += confl as i32 as u64;
        if at > max {
            return out;
        }
        out.push(at);
        confl *= 1.5;
    }
}

fn check<B: BranchHeuristic, R: RestartPolicy, D: ReductionPolicy>(cnf: &Cnf, has_limit: bool, ctx: &str) -> usize {
    let mut plain = load::<B, R, D>(cnf);
    let mut watched = load::<B, R, D>(cnf);
    let rec = Recorder::default();
    watched.set_progress(Box::new(rec.clone()));
    // Two calls, so that the schedule is seen to restart with each.
    let a = cnf.clauses[0][0];
    let mut rows = 0;
    for assumptions in [vec![a], vec![]] {
        let c0 = watched.stats().conflicts;
        assert_eq!(plain.solve_with(&assumptions), watched.solve_with(&assumptions), "{ctx}");
        assert_eq!(plain.stats(), watched.stats(), "{ctx}: the sink changed the search");
        let events = std::mem::take(&mut *rec.0.lock().unwrap());
        assert_eq!(events.first(), Some(&Event::Start), "{ctx}");
        assert_eq!(events.last(), Some(&Event::End), "{ctx}");
        let got: Vec<Progress> = events[1..events.len() - 1]
            .iter()
            .map(|e| match e {
                Event::Row(p) => *p,
                other => panic!("{ctx}: {other:?} inside a call"),
            })
            .collect();
        let at: Vec<u64> = got.iter().map(|p| p.conflicts - c0).collect();
        assert_eq!(at, schedule(watched.stats().conflicts - c0), "{ctx}");
        for p in &got {
            assert_eq!(p.learnt_limit.is_some(), has_limit, "{ctx}");
            assert!(p.vars <= cnf.num_vars && p.clauses <= cnf.clauses.len(), "{ctx}");
            assert!((0.0..=1.0).contains(&p.estimate), "{ctx}");
            assert_eq!(p.row().len(), Progress::FOOTER.len(), "{ctx}");
        }
        rows += got.len();
    }
    rows
}

#[test]
fn reports_follow_minisat_and_leave_the_search_alone() {
    let mut rng = SplitMix64::new(0x9E06_2026);
    let mut rows = 0;
    for round in 0..12 {
        let cnf = random_3sat(150, 639, rng.next_u64());
        let ctx = format!("round {round}");
        rows += check::<Vsids, Luby, ActivityReduction>(&cnf, true, &ctx);
        rows += check::<Vmtf, Glucose, LbdReduction>(&cnf, false, &ctx);
        rows += check::<Vsids, Glucose, ActivityReduction>(&cnf, true, &ctx);
    }
    eprintln!("{rows} rows checked");
    assert!(rows > 100);
}

#[test]
fn a_stopped_call_ends_its_table() {
    let cnf = random_3sat(150, 639, 0x9E06_0002);
    let mut s = load::<Vsids, Luby, ActivityReduction>(&cnf);
    let rec = Recorder::default();
    s.set_progress(Box::new(rec.clone()));
    s.set_conflict_budget(Some(300));
    let r = s.solve_limited(&[]);
    let events = rec.0.lock().unwrap().clone();
    assert_eq!(events.first(), Some(&Event::Start));
    assert_eq!(events.last(), Some(&Event::End));
    if r.is_none() {
        // Rows after 100 and 250 conflicts.
        assert_eq!(events.len(), 4, "{events:?}");
    }
    assert!(s.take_progress().is_some());
    s.set_conflict_budget(None);
    assert!(matches!(s.solve_limited(&[]), Some(SolveResult::Sat | SolveResult::Unsat)));
    assert_eq!(rec.0.lock().unwrap().len(), events.len(), "no reports without a sink");
}
