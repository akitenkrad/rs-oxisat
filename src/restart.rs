//! Restart policies: when [`Solver`](crate::Solver) abandons the current
//! assignment and goes back to level 0.
//!
//! The solver calls the policy at these points:
//!
//! | method | called from | when |
//! |---|---|---|
//! | [`RestartPolicy::solve_start`] | `Solver::solve` | at the start of every `solve` call |
//! | [`RestartPolicy::search_start`] | `Solver::solve` | before every call of `search` (MiniSat's restart loop) |
//! | [`RestartPolicy::on_conflict`] | `Solver::search` | once per conflict above level 0, after the learnt clause is stored |
//! | [`RestartPolicy::should_restart`] | `Solver::search` | after every propagation without a conflict, before simplification, reduction and the next decision |
//! | [`RestartPolicy::on_restart`] | `Solver::solve` | after `search` returned because of a restart |
//!
//! [`RestartPolicy::on_conflict`] receives the LBD of the learnt clause (computed
//! only if [`RestartPolicy::NEEDS_LBD`] is set, otherwise 0) and the trail length
//! at the conflict (before backjumping).

use std::fmt::Debug;

use crate::solver::{SolverOptions, luby};

/// A restart policy. See the module documentation for when each method is called.
pub trait RestartPolicy: Clone + Debug {
    /// Whether [`RestartPolicy::on_conflict`] needs the learnt clause's LBD. When
    /// neither the restart nor the reduction policy needs it, the solver does not
    /// compute it.
    const NEEDS_LBD: bool;

    /// A policy for a solver with these options.
    fn from_options(opts: &SolverOptions) -> Self;

    /// A `solve` call starts.
    fn solve_start(&mut self);

    /// A call of `search` starts (at level 0).
    fn search_start(&mut self);

    /// A conflict was analysed: `lbd` is the learnt clause's LBD (0 unless
    /// [`RestartPolicy::NEEDS_LBD`]), `trail_len` the number of assigned
    /// literals at the conflict, `conflicts` the solver's conflict count so far
    /// (this one included).
    fn on_conflict(&mut self, lbd: u32, trail_len: usize, conflicts: u64);

    /// Whether to restart now.
    fn should_restart(&self) -> bool;

    /// The solver restarted.
    fn on_restart(&mut self);
}

/// MiniSat 2.2's restarts: `search` gets a conflict budget of
/// `restart_first × luby(restart_inc, k)` for its `k`-th call in this `solve`
/// (or `restart_first × restart_inc^k` with `luby_restart = false`), and restarts
/// once that many conflicts happened in it. The default policy; the same
/// arithmetic as `Solver::solve_` and `search(nof_conflicts)`.
#[derive(Clone, Debug)]
pub struct Luby {
    luby_restart: bool,
    restart_first: i32,
    restart_inc: f64,
    /// MiniSat's `curr_restarts` (per `solve` call).
    curr_restarts: i32,
    /// MiniSat's `nof_conflicts` for the current `search` (negative = no limit).
    budget: i32,
    /// MiniSat's `conflictC`: conflicts in the current `search`.
    conflict_c: i32,
}

impl RestartPolicy for Luby {
    const NEEDS_LBD: bool = false;

    fn from_options(opts: &SolverOptions) -> Self {
        Luby {
            luby_restart: opts.luby_restart,
            restart_first: opts.restart_first,
            restart_inc: opts.restart_inc,
            curr_restarts: 0,
            budget: -1,
            conflict_c: 0,
        }
    }

    fn solve_start(&mut self) {
        self.curr_restarts = 0;
    }

    fn search_start(&mut self) {
        let rest_base = if self.luby_restart {
            luby(self.restart_inc, self.curr_restarts)
        } else {
            self.restart_inc.powf(self.curr_restarts as f64)
        };
        // C++ converts the `double` argument to `int` implicitly; Rust's `as`
        // saturates instead of being undefined on overflow.
        self.budget = (rest_base * self.restart_first as f64) as i32;
        self.conflict_c = 0;
    }

    #[inline]
    fn on_conflict(&mut self, _lbd: u32, _trail_len: usize, _conflicts: u64) {
        self.conflict_c = self.conflict_c.saturating_add(1);
    }

    #[inline]
    fn should_restart(&self) -> bool {
        self.budget >= 0 && self.conflict_c >= self.budget
    }

    fn on_restart(&mut self) {
        self.curr_restarts += 1;
    }
}

/// A queue of the last `capacity` values with their sum (Glucose's `bqueue`).
#[derive(Clone, Debug)]
pub struct BoundedQueue {
    buf: Vec<u32>,
    capacity: usize,
    /// Position of the oldest element once the queue is full.
    head: usize,
    sum: u64,
}

impl BoundedQueue {
    /// An empty queue holding at most `capacity` (≥ 1) values.
    pub fn new(capacity: usize) -> BoundedQueue {
        assert!(capacity >= 1, "a bounded queue needs room for one value");
        BoundedQueue {
            buf: Vec::with_capacity(capacity),
            capacity,
            head: 0,
            sum: 0,
        }
    }

    /// Appends `x`, dropping the oldest value if the queue is full.
    #[inline]
    pub fn push(&mut self, x: u32) {
        if self.buf.len() < self.capacity {
            self.buf.push(x);
        } else {
            self.sum -= self.buf[self.head] as u64;
            self.buf[self.head] = x;
            self.head += 1;
            if self.head == self.capacity {
                self.head = 0;
            }
        }
        self.sum += x as u64;
    }

    /// `true` once `capacity` values have been pushed since the last clear
    /// (Glucose's `isvalid`).
    #[inline]
    pub fn is_full(&self) -> bool {
        self.buf.len() == self.capacity
    }

    /// The mean of the values held (0 if empty).
    #[inline]
    pub fn average(&self) -> f64 {
        if self.buf.is_empty() {
            0.0
        } else {
            self.sum as f64 / self.buf.len() as f64
        }
    }

    /// Empties the queue (Glucose's `fastclear`).
    #[inline]
    pub fn clear(&mut self) {
        self.buf.clear();
        self.head = 0;
        self.sum = 0;
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

/// Glucose's dynamic restarts (Audemard and Simon, "Predicting learnt clauses
/// quality in modern SAT solvers", IJCAI 2009; "Refining restarts strategies for
/// SAT and UNSAT", CP 2012), as in Glucose 2.1 / 3.0:
///
/// - **restart** when the LBD queue (the last [`SolverOptions::glucose_lbd_queue`]
///   learnt-clause LBDs, default 50) is full and its mean × `K`
///   ([`SolverOptions::glucose_k`], default 0.8) exceeds the mean LBD over every
///   conflict since the solver was created; the LBD queue is emptied on a restart;
/// - **blocking**: after more than [`SolverOptions::glucose_blocking_min`]
///   conflicts (default 10000), when the LBD queue is full and the trail at a
///   conflict is longer than `R` ([`SolverOptions::glucose_r`], default 1.4) times
///   the mean of the last [`SolverOptions::glucose_trail_queue`] trail lengths
///   (default 5000, this conflict's included), the LBD queue is emptied, which
///   postpones the next restart by at least that many conflicts.
///
/// Differences from the C++ code: the means are computed in `f64` (Glucose's
/// `bqueue::getavg` truncates to an integer), and Glucose 3.0's `var_decay` ramp
/// (0.8 → 0.95) is not part of this policy.
#[derive(Clone, Debug)]
pub struct Glucose {
    k: f64,
    r: f64,
    blocking_min: u64,
    lbd_queue: BoundedQueue,
    trail_queue: BoundedQueue,
    /// Sum and number of the LBDs of every conflict (Glucose's `sumLBD`,
    /// `conflictsRestarts`).
    sum_lbd: f64,
    conflicts: u64,
    /// Number of times the LBD queue was emptied by blocking.
    blocked: u64,
}

impl Glucose {
    /// How many times blocking emptied the LBD queue.
    pub fn blocked_restarts(&self) -> u64 {
        self.blocked
    }
}

impl RestartPolicy for Glucose {
    const NEEDS_LBD: bool = true;

    fn from_options(opts: &SolverOptions) -> Self {
        Glucose {
            k: opts.glucose_k,
            r: opts.glucose_r,
            blocking_min: opts.glucose_blocking_min,
            lbd_queue: BoundedQueue::new(opts.glucose_lbd_queue),
            trail_queue: BoundedQueue::new(opts.glucose_trail_queue),
            sum_lbd: 0.0,
            conflicts: 0,
            blocked: 0,
        }
    }

    fn solve_start(&mut self) {}

    fn search_start(&mut self) {}

    #[inline]
    fn on_conflict(&mut self, lbd: u32, trail_len: usize, _conflicts: u64) {
        self.conflicts += 1;
        let trail_len = u32::try_from(trail_len).unwrap_or(u32::MAX);
        self.trail_queue.push(trail_len);
        if self.conflicts > self.blocking_min && self.lbd_queue.is_full() && trail_len as f64 > self.r * self.trail_queue.average() {
            self.lbd_queue.clear();
            self.blocked += 1;
        }
        self.lbd_queue.push(lbd);
        self.sum_lbd += lbd as f64;
    }

    #[inline]
    fn should_restart(&self) -> bool {
        self.lbd_queue.is_full() && self.lbd_queue.average() * self.k > self.sum_lbd / self.conflicts as f64
    }

    fn on_restart(&mut self) {
        self.lbd_queue.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_queue_keeps_the_last_values() {
        let mut q = BoundedQueue::new(3);
        assert!(!q.is_full());
        assert_eq!(q.average(), 0.0);
        for x in [1, 2, 3] {
            q.push(x);
        }
        assert!(q.is_full());
        assert_eq!(q.average(), 2.0);
        q.push(7); // drops 1
        assert_eq!(q.average(), 4.0);
        q.push(8); // drops 2
        q.push(9); // drops 3
        assert_eq!(q.average(), 8.0);
        q.clear();
        assert!(q.is_empty());
        q.push(5);
        assert_eq!(q.average(), 5.0);
    }

    #[test]
    fn luby_budgets_follow_minisat() {
        let mut p = Luby::from_options(&SolverOptions::default());
        p.solve_start();
        let mut budgets = Vec::new();
        for _ in 0..7 {
            p.search_start();
            let mut n = 0;
            while !p.should_restart() {
                p.on_conflict(0, 0, 0);
                n += 1;
            }
            budgets.push(n);
            p.on_restart();
        }
        assert_eq!(budgets, vec![100, 100, 200, 100, 100, 200, 400]);
    }

    #[test]
    fn glucose_restarts_on_a_rising_lbd_and_blocks_on_a_long_trail() {
        let opts = SolverOptions {
            glucose_lbd_queue: 4,
            glucose_trail_queue: 4,
            glucose_blocking_min: 0,
            ..SolverOptions::default()
        };
        let mut p = Glucose::from_options(&opts);
        for _ in 0..8 {
            p.on_conflict(2, 10, 0);
            assert!(!p.should_restart(), "a flat LBD never restarts (2 * 0.8 < 2)");
        }
        for _ in 0..4 {
            p.on_conflict(10, 10, 0);
        }
        assert!(p.should_restart());
        p.on_restart();
        assert!(!p.should_restart(), "the LBD queue is emptied on a restart");
        for _ in 0..4 {
            p.on_conflict(10, 10, 0);
        }
        assert!(p.should_restart());
        // A trail far above the recent mean empties the LBD queue.
        p.on_conflict(10, 1000, 0);
        assert_eq!(p.blocked_restarts(), 1);
        assert!(!p.should_restart());
    }
}
