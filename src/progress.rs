//! Search progress reports: the table MiniSat 2.2 prints with `-verb=1`.
//!
//! A [`Solver`](crate::Solver) given a progress sink with
//! [`Solver::set_progress`](crate::Solver::set_progress) calls it at the points
//! where MiniSat's `solve_` and `search` print their "Search Statistics" table
//! (with `verbosity >= 1`):
//!
//! - [`ProgressSink::solve_start`] at the start of every `solve` call (MiniSat
//!   prints the table header there);
//! - [`ProgressSink::progress`] after a conflict whenever MiniSat's learnt-clause
//!   limit adjustment runs (`--learntsize_adjust_cnt == 0`): after
//!   `learntsize_adjust_start_confl` conflicts of the call (100 by default), then
//!   at intervals growing by `learntsize_adjust_inc` (1.5): conflicts 100, 250,
//!   475, 812, ... of each call;
//! - [`ProgressSink::solve_end`] when the call ends, decided or stopped (MiniSat
//!   prints the closing rule there).
//!
//! The schedule is the solver's own, so it is the same whatever the reduction
//! policy; with [`ActivityReduction`](crate::ActivityReduction) (the default) it
//! coincides with the growth of the learnt-clause limit, as in MiniSat. Like a
//! proof sink, a progress sink only observes: the search is the same with or
//! without it.
//!
//! [`ProgressTable`] writes the reports in MiniSat's exact layout, each line
//! optionally prefixed (the command line uses `"c "`, so that the output stays in
//! SAT-competition format).

use std::io::{self, Write};

/// One row of MiniSat's progress table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    /// Conflicts so far (all calls).
    pub conflicts: u64,
    /// Decision variables not assigned at decision level 0 (MiniSat's
    /// `dec_vars - trail_lim[0]`).
    pub vars: usize,
    /// Stored problem clauses ([`Solver::num_clauses`](crate::Solver::num_clauses)).
    pub clauses: usize,
    /// Literals of the stored problem clauses (MiniSat's `clauses_literals`).
    pub clause_literals: u64,
    /// The limit on learnt clauses (MiniSat's `max_learnts`), if the reduction
    /// policy has one ([`ReductionPolicy::learnt_limit`](crate::ReductionPolicy::learnt_limit)).
    pub learnt_limit: Option<f64>,
    /// Stored learnt clauses ([`Solver::num_learnts`](crate::Solver::num_learnts)).
    pub learnts: usize,
    /// Literals of the stored learnt clauses (MiniSat's `learnts_literals`).
    pub learnt_literals: u64,
    /// MiniSat's `progressEstimate()`, a fraction in `[0, 1]`: the trail weighted
    /// by `(1 / vars)^level` per decision level, over the number of variables.
    pub estimate: f64,
}

impl Progress {
    /// The table header MiniSat prints at the start of `solve` (four lines).
    pub const HEADER: [&'static str; 4] = [
        "============================[ Search Statistics ]==============================",
        "| Conflicts |          ORIGINAL         |          LEARNT          | Progress |",
        "|           |    Vars  Clauses Literals |    Limit  Clauses Lit/Cl |          |",
        "===============================================================================",
    ];

    /// The rule MiniSat prints at the end of `solve`.
    pub const FOOTER: &'static str = "===============================================================================";

    /// This row in MiniSat's layout,
    /// `"| %9d | %7d %8d %8d | %8d %8d %6.0f | %6.3f %% |"`. A policy without a
    /// learnt-clause limit shows `-` as the limit; with no learnt clause the mean
    /// length is `nan`, as C's `printf` shows `0.0 / 0`.
    pub fn row(&self) -> String {
        let limit = match self.learnt_limit {
            Some(l) => format!("{:8}", l as i64),
            None => format!("{:>8}", "-"),
        };
        let per_clause = if self.learnts == 0 {
            format!("{:>6}", "nan")
        } else {
            format!("{:6.0}", self.learnt_literals as f64 / self.learnts as f64)
        };
        format!(
            "| {:9} | {:7} {:8} {:8} | {limit} {:8} {per_clause} | {:6.3} % |",
            self.conflicts,
            self.vars,
            self.clauses,
            self.clause_literals,
            self.learnts,
            self.estimate * 100.0
        )
    }
}

/// Receives the progress reports of a search. See the module documentation for
/// when each method is called. The methods cannot fail: a sink that writes
/// somewhere keeps its first error, as [`ProofSink`](crate::ProofSink) does.
pub trait ProgressSink {
    /// A `solve` call starts.
    fn solve_start(&mut self) {}
    /// A row of the table.
    fn progress(&mut self, p: &Progress);
    /// The `solve` call ends (decided, or stopped by a limit).
    fn solve_end(&mut self) {}
}

/// A [`ProgressSink`] that writes MiniSat's table to `W`, one line at a time,
/// each line preceded by a prefix. Write errors are kept: after the first one
/// nothing more is written, and [`ProgressTable::error`] returns it.
pub struct ProgressTable<W: Write> {
    out: W,
    prefix: String,
    error: Option<io::Error>,
}

impl<W: Write> ProgressTable<W> {
    /// Writes to `out`, each line preceded by `prefix` (for example `"c "`, or
    /// `""` for MiniSat's own output).
    pub fn new(out: W, prefix: &str) -> Self {
        ProgressTable {
            out,
            prefix: prefix.to_string(),
            error: None,
        }
    }

    /// The first write error, if any.
    pub fn error(&self) -> Option<&io::Error> {
        self.error.as_ref()
    }

    /// The writer.
    pub fn into_inner(self) -> W {
        self.out
    }

    fn line(&mut self, s: &str) {
        if self.error.is_some() {
            return;
        }
        let r = writeln!(self.out, "{}{s}", self.prefix).and_then(|()| self.out.flush());
        if let Err(e) = r {
            self.error = Some(e);
        }
    }
}

impl<W: Write> ProgressSink for ProgressTable<W> {
    fn solve_start(&mut self) {
        for h in Progress::HEADER {
            self.line(h);
        }
    }

    fn progress(&mut self, p: &Progress) {
        self.line(&p.row());
    }

    fn solve_end(&mut self) {
        self.line(Progress::FOOTER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_has_minisat_layout() {
        let p = Progress {
            conflicts: 100,
            vars: 250,
            clauses: 1065,
            clause_literals: 3195,
            learnt_limit: Some(390.5),
            learnts: 97,
            learnt_literals: 1940,
            estimate: 0.012345,
        };
        assert_eq!(p.row(), "|       100 |     250     1065     3195 |      390       97     20 |  1.234 % |");
        assert_eq!(p.row().len(), Progress::FOOTER.len());
        for h in Progress::HEADER {
            assert_eq!(h.len(), Progress::FOOTER.len());
        }
        let q = Progress {
            learnt_limit: None,
            learnts: 0,
            ..p
        };
        assert_eq!(q.row(), "|       100 |     250     1065     3195 |        -        0    nan |  1.234 % |");
    }

    #[test]
    fn table_writes_prefixed_lines() {
        let mut t = ProgressTable::new(Vec::new(), "c ");
        t.solve_start();
        t.solve_end();
        let s = String::from_utf8(t.into_inner()).unwrap();
        let lines: Vec<&str> = s.lines().collect();
        assert_eq!(lines.len(), 5);
        assert!(lines.iter().all(|l| l.starts_with("c ")));
        assert_eq!(lines[1], format!("c {}", Progress::HEADER[1]));
    }
}
