//! A port of MiniSat 2.2's `mtl/Sort.h`.
//!
//! MiniSat does not use `std::sort`: `reduceDB` calls its own `sort`, a selection
//! sort for up to 15 elements and otherwise a Hoare-partition quicksort whose pivot
//! is the middle element. Porting it line for line makes the order of equal keys
//! (e.g. learnt clauses of equal activity) the same as in the C++ solver, which
//! matters because `reduce_db` removes "the first half" of the sorted list.
//!
//! `lt` only has to be irreflexive and deterministic for the partition loops to
//! stay in bounds (the classic sentinel argument); MiniSat's `reduceDB_lt` is.

/// MiniSat's `selectionSort`.
fn selection_sort<T: Copy>(a: &mut [T], lt: &mut impl FnMut(T, T) -> bool) {
    let size = a.len();
    if size < 2 {
        return;
    }
    for i in 0..size - 1 {
        let mut best_i = i;
        for j in i + 1..size {
            if lt(a[j], a[best_i]) {
                best_i = j;
            }
        }
        a.swap(i, best_i);
    }
}

/// MiniSat's `sort(T* array, int size, LessThan lt)`.
pub fn sort_by_lt<T: Copy>(a: &mut [T], lt: &mut impl FnMut(T, T) -> bool) {
    let size = a.len();
    if size <= 15 {
        selection_sort(a, lt);
        return;
    }
    let pivot = a[size / 2];
    // `i` and `j` are MiniSat's signed cursors, starting one outside each end.
    let mut i: usize = 0;
    let mut j: usize = size;
    let mut first = true;
    loop {
        // do i++; while (lt(array[i], pivot));
        if first {
            first = false;
        } else {
            i += 1;
        }
        while lt(a[i], pivot) {
            i += 1;
        }
        // do j--; while (lt(pivot, array[j]));
        j -= 1;
        while lt(pivot, a[j]) {
            j -= 1;
        }
        if i >= j {
            break;
        }
        a.swap(i, j);
    }
    let (left, right) = a.split_at_mut(i);
    sort_by_lt(left, lt);
    sort_by_lt(right, lt);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xorshift(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    #[test]
    fn sorts_like_std() {
        let mut seed = 0xdead_beef_u64;
        for n in [0usize, 1, 2, 3, 15, 16, 17, 40, 100, 1000] {
            for modulus in [3u64, 1000] {
                let mut v: Vec<u64> = (0..n).map(|_| xorshift(&mut seed) % modulus).collect();
                let mut expected = v.clone();
                expected.sort();
                sort_by_lt(&mut v, &mut |x, y| x < y);
                assert_eq!(v, expected, "n = {n}, modulus = {modulus}");
            }
        }
    }

    /// Equal keys are not kept in input order (neither sort is stable); the order
    /// is the one MiniSat's algorithm produces, traced by hand here.
    #[test]
    fn selection_sort_tie_order() {
        // Keys (key, tag): selection sort swaps the minimum into place, so the
        // first tied element that reaches the front is the first in scan order.
        let mut v = vec![(2, 'a'), (1, 'b'), (2, 'c'), (1, 'd')];
        sort_by_lt(&mut v, &mut |x: (i32, char), y: (i32, char)| x.0 < y.0);
        // i=0: min is (1,b) at 1 -> [(1,b),(2,a),(2,c),(1,d)]
        // i=1: min is (1,d) at 3 -> [(1,b),(1,d),(2,c),(2,a)]
        // i=2: (2,c) stays.
        assert_eq!(v, vec![(1, 'b'), (1, 'd'), (2, 'c'), (2, 'a')]);
    }
}
