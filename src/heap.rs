//! A binary min-heap of variables: a port of MiniSat 2.2's `mtl/Heap.h`.
//!
//! The heap holds variable indices. `indices[v]` is the position of `v` in `heap`,
//! or `ABSENT` when `v` is absent (MiniSat's `-1`; a `u32` keeps the table at 4
//! bytes per variable where `Option<usize>` takes 16). The index arithmetic (`left`, `right`, `parent`)
//! and the two percolation loops are MiniSat's, line for line, so that ties
//! between equal keys break exactly as in the C++ code.
//!
//! # The comparator and borrowing
//!
//! MiniSat stores the comparator inside the heap (`VarOrderLt`, which holds a
//! reference to the solver's `activity` vector) and orders by
//! `lt(x, y) = activity[x] > activity[y]`, i.e. the "minimum" is the variable of
//! highest activity. In Rust, storing `&Vec<f64>` in the heap would borrow the
//! solver's `activity` for as long as the heap lives, which conflicts with
//! `var_bump_activity` mutating it. Instead every operation that compares takes
//! the activity slice as an argument (`act: &[f64]`). Callers pass the solver's
//! current `activity`; since the heap and `activity` are two disjoint fields of
//! the solver, both borrows are fine. The heap never keeps the slice beyond the
//! call, and it must always be handed the same logical array.

use crate::types::Var;

/// `indices[v]` of a variable not in the heap.
const ABSENT: u32 = u32::MAX;

/// MiniSat's `VarOrderLt`: `x` comes before `y` if its activity is higher.
#[inline]
fn lt(act: &[f64], x: u32, y: u32) -> bool {
    act[x as usize] > act[y as usize]
}

#[inline]
fn left(i: usize) -> usize {
    i * 2 + 1
}

#[inline]
fn right(i: usize) -> usize {
    (i + 1) * 2
}

#[inline]
fn parent(i: usize) -> usize {
    (i - 1) >> 1
}

/// The variable-order heap. See the module documentation.
#[derive(Clone, Debug, Default)]
pub struct Heap {
    /// Heap of variable indices.
    heap: Vec<u32>,
    /// Position of each variable in `heap`, [`ABSENT`] if absent.
    indices: Vec<u32>,
}

impl Heap {
    pub fn new() -> Heap {
        Heap::default()
    }

    fn percolate_up(&mut self, act: &[f64], mut i: usize) {
        let x = self.heap[i];
        // `p` is only meaningful while `i != 0`; MiniSat computes it eagerly with
        // signed arithmetic, which is harmless there.
        while i != 0 {
            let p = parent(i);
            if !lt(act, x, self.heap[p]) {
                break;
            }
            self.heap[i] = self.heap[p];
            self.indices[self.heap[p] as usize] = i as u32;
            i = p;
        }
        self.heap[i] = x;
        self.indices[x as usize] = i as u32;
    }

    fn percolate_down(&mut self, act: &[f64], mut i: usize) {
        let x = self.heap[i];
        while left(i) < self.heap.len() {
            let child = if right(i) < self.heap.len() && lt(act, self.heap[right(i)], self.heap[left(i)]) {
                right(i)
            } else {
                left(i)
            };
            if !lt(act, self.heap[child], x) {
                break;
            }
            self.heap[i] = self.heap[child];
            self.indices[self.heap[i] as usize] = i as u32;
            i = child;
        }
        self.heap[i] = x;
        self.indices[x as usize] = i as u32;
    }

    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    #[inline]
    pub fn in_heap(&self, v: Var) -> bool {
        self.indices.get(v.index()).is_some_and(|&i| i != ABSENT)
    }

    /// The element at heap position `index` (MiniSat's `operator[]`).
    pub fn get(&self, index: usize) -> Var {
        Var(self.heap[index])
    }

    /// Restores the heap after the key of `v` *decreased* in heap order, i.e.
    /// its activity increased (MiniSat's `decrease`).
    #[inline]
    pub fn decrease(&mut self, act: &[f64], v: Var) {
        let i = self.indices[v.index()];
        assert!(i != ABSENT, "decrease: variable not in heap");
        let i = i as usize;
        self.percolate_up(act, i);
    }

    /// Restores the heap after the activity of `v` decreased (MiniSat's `increase`).
    pub fn increase(&mut self, act: &[f64], v: Var) {
        let i = self.indices[v.index()];
        assert!(i != ABSENT, "increase: variable not in heap");
        let i = i as usize;
        self.percolate_down(act, i);
    }

    /// Inserts `v`, which must not be in the heap.
    pub fn insert(&mut self, act: &[f64], v: Var) {
        let n = v.index();
        if self.indices.len() < n + 1 {
            self.indices.resize(n + 1, ABSENT);
        }
        debug_assert!(!self.in_heap(v));
        self.indices[n] = u32::try_from(self.heap.len()).expect("heap exceeds u32 positions");
        self.heap.push(v.0);
        self.percolate_up(act, self.heap.len() - 1);
    }

    /// Removes and returns the variable of highest activity.
    ///
    /// # Panics
    /// If the heap is empty.
    #[inline]
    pub fn remove_min(&mut self, act: &[f64]) -> Var {
        let x = self.heap[0];
        let last = *self.heap.last().expect("remove_min on an empty heap");
        self.heap[0] = last;
        self.indices[last as usize] = 0;
        self.indices[x as usize] = ABSENT;
        self.heap.pop();
        if self.heap.len() > 1 {
            self.percolate_down(act, 0);
        }
        Var(x)
    }

    /// Rebuilds the heap from scratch with the variables in `ns`, in that order,
    /// then heapifies bottom-up (MiniSat's `build`).
    pub fn build(&mut self, act: &[f64], ns: &[Var]) {
        for &x in &self.heap {
            self.indices[x as usize] = ABSENT;
        }
        self.heap.clear();
        for (i, &v) in ns.iter().enumerate() {
            if self.indices.len() < v.index() + 1 {
                self.indices.resize(v.index() + 1, ABSENT);
            }
            self.indices[v.index()] = u32::try_from(i).expect("heap exceeds u32 positions");
            self.heap.push(v.0);
        }
        for i in (0..self.heap.len() / 2).rev() {
            self.percolate_down(act, i);
        }
    }

    /// Empties the heap.
    pub fn clear(&mut self) {
        for &x in &self.heap {
            self.indices[x as usize] = ABSENT;
        }
        self.heap.clear();
    }

    /// Checks the heap property and the `indices` back-pointers (tests only).
    #[cfg(test)]
    fn check(&self, act: &[f64]) {
        for (i, &x) in self.heap.iter().enumerate() {
            assert_eq!(self.indices[x as usize], i as u32);
            if i > 0 {
                assert!(!lt(act, x, self.heap[parent(i)]), "heap property violated at {i}");
            }
        }
        let present = self.indices.iter().filter(|&&i| i != ABSENT).count();
        assert_eq!(present, self.heap.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(h: &mut Heap, act: &[f64]) -> Vec<u32> {
        let mut out = Vec::new();
        while !h.is_empty() {
            out.push(h.remove_min(act).0);
            h.check(act);
        }
        out
    }

    #[test]
    fn orders_by_descending_activity() {
        let act = vec![0.5, 3.0, 1.0, 7.0, 2.0, 0.0];
        let mut h = Heap::new();
        for v in 0..act.len() as u32 {
            h.insert(&act, Var(v));
            h.check(&act);
        }
        assert_eq!(drain(&mut h, &act), vec![3, 1, 4, 2, 0, 5]);
        assert!(!h.in_heap(Var(0)));
    }

    /// With all keys equal nothing percolates, so the order is fixed by the
    /// "move the last element to the root" step of `remove_min`. These sequences
    /// are what MiniSat's `Heap` produces for the same inserts.
    #[test]
    fn tie_behaviour_matches_minisat() {
        let act = vec![0.0; 5];
        let mut h = Heap::new();
        for v in 0..5 {
            h.insert(&act, Var(v));
        }
        // [0,1,2,3,4] -> remove 0, 4 to root (no move) -> [4,1,2,3] -> remove 4,
        // 3 to root -> [3,1,2] -> 3, then [2,1] -> 2, then 1.
        assert_eq!(drain(&mut h, &act), vec![0, 4, 3, 2, 1]);

        let act3 = vec![0.0; 3];
        let mut h = Heap::new();
        for v in 0..3 {
            h.insert(&act3, Var(v));
        }
        assert_eq!(drain(&mut h, &act3), vec![0, 2, 1]);

        // A strict comparison means an equal key does not move up past its parent.
        let mut act = vec![1.0, 0.0, 0.0, 0.0];
        let mut h = Heap::new();
        for v in 0..4 {
            h.insert(&act, Var(v));
        }
        act[3] = 1.0; // ties with the root
        h.decrease(&act, Var(3));
        h.check(&act);
        assert_eq!(h.get(0), Var(0));
        assert_eq!(h.get(1), Var(3), "3 overtakes its parent 1 but not the tied root");
    }

    #[test]
    fn decrease_moves_bumped_variable_up() {
        let mut act = vec![0.0; 8];
        let mut h = Heap::new();
        for v in 0..8 {
            h.insert(&act, Var(v));
        }
        act[6] = 5.0;
        h.decrease(&act, Var(6));
        h.check(&act);
        assert_eq!(h.get(0), Var(6));
        act[2] = 1.0;
        h.decrease(&act, Var(2));
        assert_eq!(h.remove_min(&act), Var(6));
        assert_eq!(h.remove_min(&act), Var(2));
        h.check(&act);
    }

    #[test]
    fn build_and_clear() {
        let act = vec![1.0, 4.0, 2.0, 9.0, 3.0];
        let mut h = Heap::new();
        h.insert(&act, Var(0));
        h.build(&act, &[Var(1), Var(2), Var(3), Var(4)]);
        h.check(&act);
        assert!(!h.in_heap(Var(0)));
        assert_eq!(drain(&mut h, &act), vec![3, 1, 4, 2]);
        h.build(&act, &[Var(0), Var(3)]);
        h.clear();
        assert!(h.is_empty());
        assert!(!h.in_heap(Var(3)));
    }

    #[test]
    fn random_operations_keep_the_invariant() {
        let n = 200usize;
        let mut act = vec![0.0f64; n];
        let mut h = Heap::new();
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for v in 0..n as u32 {
            h.insert(&act, Var(v));
        }
        for _ in 0..5000 {
            let r = next();
            let v = Var((r % n as u64) as u32);
            match (r >> 32) % 3 {
                0 => {
                    act[v.index()] += ((r >> 40) % 100) as f64;
                    if h.in_heap(v) {
                        h.decrease(&act, v);
                    }
                }
                1 if !h.is_empty() => {
                    let m = h.remove_min(&act);
                    assert!(h.heap.iter().all(|&x| act[x as usize] <= act[m.index()]));
                }
                _ => {
                    if !h.in_heap(v) {
                        h.insert(&act, v);
                    }
                }
            }
            h.check(&act);
        }
    }
}
