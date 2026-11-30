//! Proof output: DRAT (phase 6) and LRAT.
//!
//! # DRAT
//!
//! A [`Solver`](crate::Solver) given a proof sink with
//! [`Solver::set_proof`](crate::Solver::set_proof) reports every change to its
//! clause database that a DRAT checker needs, as MiniSat's DRUP patch does:
//!
//! - every learnt clause (after minimisation), units included, as an addition;
//! - every clause removed by `reduce_db` or `simplify` (learnt or problem), as a
//!   deletion of its literals at the time of removal;
//! - a problem clause shortened by level-0 assignments in `add_clause`, as the
//!   addition of the shortened clause followed by the deletion of the original;
//! - the empty clause once the clause set is known to be UNSAT.
//!
//! The sink only observes: nothing in the search reads it, so the search is the
//! same with or without a proof.
//!
//! [`ProofSink`] is the interface; [`DratWriter`] implements it for any
//! [`Write`] in the textual or the binary DRAT format (the one `drat-trim`
//! detects automatically).
//!
//! # LRAT
//!
//! A [`Solver`](crate::Solver) given an LRAT sink with
//! [`Solver::set_lrat`](crate::Solver::set_lrat) writes an LRAT proof instead:
//! every clause has an ID, and every added clause comes with the IDs of the
//! clauses ("hints") that make it follow by unit propagation, in the order in
//! which they become unit, the last one conflicting. A checker such as
//! `lrat-check` (from the `drat-trim` repository) then needs no search. The
//! clauses given to the solver are numbered 1, 2, … in the order of the
//! [`Solver::add_clause`](crate::Solver::add_clause) calls (every call takes a
//! number, also for a clause that is dropped), so that they match the clauses
//! of the DIMACS file in order. The derived clauses take the numbers after
//! the ones reserved for the input, in the order they are written:
//!
//! - every learnt clause, with the units of the level-0 literals it needs, the
//!   reasons of the literals resolved away (by conflict analysis and by
//!   minimisation) in trail order, then the conflict clause;
//! - a unit clause for every literal assigned at decision level 0, with the
//!   units of its reason's other literals and the reason;
//! - a clause shortened by level-0 values (or with a repeated literal), with
//!   the units of the removed literals and the original clause (which is then
//!   deleted);
//! - the preprocessor's resolvents and strengthened clauses (see
//!   [`Solver::enable_preprocessing`](crate::Solver::enable_preprocessing));
//! - the clauses of [`Solver::add_clause_with_selector`](crate::Solver::add_clause_with_selector)
//!   and [`Solver::release_selector`](crate::Solver::release_selector), without
//!   hints (RAT on the negated selector, which no clause contains positively);
//! - the empty clause once the clause set is known to be UNSAT.
//!
//! Removed clauses are deleted by ID. [`LratSink`] is the interface;
//! [`LratWriter`] writes the textual or the binary LRAT format.

use std::io::{self, BufWriter, Write};

use crate::types::Lit;

/// Receives the clause additions and deletions of a proof.
///
/// The methods cannot fail: a sink that writes somewhere keeps its first error
/// and reports it from [`ProofSink::flush`], so that an I/O problem never
/// changes the search.
pub trait ProofSink {
    /// A clause added to the proof (a lemma). The empty slice is the empty clause.
    fn add(&mut self, lits: &[Lit]);
    /// A clause deleted from the proof.
    fn delete(&mut self, lits: &[Lit]);
    /// Flushes buffered output. Returns the first error met since the sink was
    /// created (by a write or by this flush), if any.
    fn flush(&mut self) -> io::Result<()>;
}

/// The DRAT encoding written by [`DratWriter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DratFormat {
    /// `1 -2 3 0` / `d 1 -2 3 0`, one clause per line.
    #[default]
    Text,
    /// `a` (0x61) / `d` (0x64), then each literal as `2 * var + sign` (1-based
    /// variable, `sign = 1` for a negative literal) in a little-endian base-128
    /// varint, then a 0 byte.
    Binary,
}

/// A [`ProofSink`] writing DRAT to `W` through a [`BufWriter`].
///
/// After the first write error nothing more is written; the error is returned
/// by [`ProofSink::flush`] (and by [`DratWriter::finish`]).
pub struct DratWriter<W: Write> {
    out: BufWriter<W>,
    format: DratFormat,
    error: Option<io::Error>,
    /// Scratch buffer for one line / record.
    buf: Vec<u8>,
}

impl<W: Write> DratWriter<W> {
    pub fn new(out: W, format: DratFormat) -> Self {
        DratWriter {
            out: BufWriter::with_capacity(1 << 16, out),
            format,
            error: None,
            buf: Vec::with_capacity(64),
        }
    }

    pub fn format(&self) -> DratFormat {
        self.format
    }

    /// Flushes and returns the inner writer, or the first error.
    pub fn finish(mut self) -> io::Result<W> {
        ProofSink::flush(&mut self)?;
        self.out.into_inner().map_err(|e| e.into_error())
    }

    fn record(&mut self, delete: bool, lits: &[Lit]) {
        if self.error.is_some() {
            return;
        }
        self.buf.clear();
        match self.format {
            DratFormat::Text => {
                if delete {
                    self.buf.extend_from_slice(b"d ");
                }
                for &l in lits {
                    // `write!` to a Vec cannot fail.
                    let _ = write!(self.buf, "{} ", l.to_dimacs());
                }
                self.buf.extend_from_slice(b"0\n");
            }
            DratFormat::Binary => {
                self.buf.push(if delete { b'd' } else { b'a' });
                for &l in lits {
                    // `Lit` is `2 * var + sign` with a 0-based var; DRAT's var is 1-based.
                    let mut u = l.0 + 2;
                    while u > 0x7f {
                        self.buf.push((u & 0x7f) as u8 | 0x80);
                        u >>= 7;
                    }
                    self.buf.push(u as u8);
                }
                self.buf.push(0);
            }
        }
        if let Err(e) = self.out.write_all(&self.buf) {
            self.error = Some(e);
        }
    }
}

impl<W: Write> ProofSink for DratWriter<W> {
    fn add(&mut self, lits: &[Lit]) {
        self.record(false, lits);
    }

    fn delete(&mut self, lits: &[Lit]) {
        self.record(true, lits);
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(e) = self.error.take() {
            // Keep reporting a failure on later calls, without the original error value.
            self.error = Some(io::Error::new(e.kind(), e.to_string()));
            return Err(e);
        }
        if let Err(e) = self.out.flush() {
            self.error = Some(io::Error::new(e.kind(), e.to_string()));
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Var;

    fn lits(ds: &[i32]) -> Vec<Lit> {
        ds.iter().map(|&d| Lit::new(Var(d.unsigned_abs() - 1), d < 0)).collect()
    }

    #[test]
    fn text_format() {
        let mut w = DratWriter::new(Vec::new(), DratFormat::Text);
        w.add(&lits(&[1, -2, 3]));
        w.delete(&lits(&[-1, 2]));
        w.add(&[]);
        let out = w.finish().unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "1 -2 3 0\nd -1 2 0\n0\n");
    }

    #[test]
    fn binary_format() {
        let mut w = DratWriter::new(Vec::new(), DratFormat::Binary);
        // 2*1+0 = 2, 2*2+1 = 5, var 100 negative: 2*100+1 = 201 = 0xC9 -> 0xC9 0x01.
        w.add(&lits(&[1, -2, -100]));
        w.delete(&lits(&[63, -64]));
        w.add(&[]);
        let out = w.finish().unwrap();
        // 63 -> 126 = 0x7E; -64 -> 129 -> 0x81 0x01.
        assert_eq!(out, vec![b'a', 2, 5, 0xC9, 0x01, 0, b'd', 0x7E, 0x81, 0x01, 0, b'a', 0]);
    }

    struct Failing;
    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("disk full"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn first_error_is_reported_by_flush() {
        let mut w = DratWriter::new(Failing, DratFormat::Text);
        // Enough to overflow the 64 KiB buffer.
        for _ in 0..20_000 {
            w.add(&lits(&[1, 2, 3]));
        }
        let e = ProofSink::flush(&mut w).unwrap_err();
        assert_eq!(e.to_string(), "disk full");
        assert!(ProofSink::flush(&mut w).is_err(), "the failure is sticky");
    }
}

/// Receives the clause additions and deletions of an LRAT proof.
///
/// As with [`ProofSink`], the methods cannot fail: a sink keeps its first error
/// and reports it from [`LratSink::flush`].
pub trait LratSink {
    /// The clause `lits` (the empty slice is the empty clause) is added with
    /// clause ID `id`; `hints` are the IDs of the clauses that make it follow
    /// by unit propagation, in order. An empty `hints` is a RAT step on
    /// `lits[0]` that no clause contradicts (the selector clauses).
    fn add(&mut self, id: u64, lits: &[Lit], hints: &[u64]);
    /// The clauses with the IDs `ids` are deleted. `last_id` is the largest ID
    /// given out so far (the textual format starts a deletion line with it).
    fn delete(&mut self, last_id: u64, ids: &[u64]);
    /// Flushes buffered output. Returns the first error met since the sink was
    /// created (by a write or by this flush), if any.
    fn flush(&mut self) -> io::Result<()>;
}

/// The LRAT encoding written by [`LratWriter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LratFormat {
    /// `id lits 0 hints 0` for an addition and `id d ids 0` for a deletion,
    /// one per line, as `lrat-check` reads.
    #[default]
    Text,
    /// The binary LRAT of `drat-trim` and CaDiCaL: `a` (0x61), the ID, the
    /// literals, 0, the hints, 0 for an addition; `d` (0x64), the IDs, 0 for a
    /// deletion. Every number is a little-endian base-128 varint of `2 * x`
    /// for an ID `x` and of `2 * var + sign` for a literal (1-based variable,
    /// `sign = 1` for a negative literal), as in binary DRAT.
    Binary,
}

/// A [`LratSink`] writing LRAT to `W` through a [`BufWriter`].
///
/// Consecutive deletions are written as one deletion line. After the first
/// write error nothing more is written; the error is returned by
/// [`LratSink::flush`] (and by [`LratWriter::finish`]).
pub struct LratWriter<W: Write> {
    out: BufWriter<W>,
    format: LratFormat,
    error: Option<io::Error>,
    /// Deletions not written yet (merged into one line), and the `last_id` of the latest.
    pending_deletes: Vec<u64>,
    pending_last_id: u64,
    /// Scratch buffer for one line / record.
    buf: Vec<u8>,
}

/// Appends `u` as a little-endian base-128 varint.
fn push_varint(buf: &mut Vec<u8>, mut u: u64) {
    while u > 0x7f {
        buf.push((u & 0x7f) as u8 | 0x80);
        u >>= 7;
    }
    buf.push(u as u8);
}

impl<W: Write> LratWriter<W> {
    pub fn new(out: W, format: LratFormat) -> Self {
        LratWriter {
            out: BufWriter::with_capacity(1 << 16, out),
            format,
            error: None,
            pending_deletes: Vec::new(),
            pending_last_id: 0,
            buf: Vec::with_capacity(64),
        }
    }

    pub fn format(&self) -> LratFormat {
        self.format
    }

    /// Flushes and returns the inner writer, or the first error.
    pub fn finish(mut self) -> io::Result<W> {
        LratSink::flush(&mut self)?;
        self.out.into_inner().map_err(|e| e.into_error())
    }

    fn write_buf(&mut self) {
        if self.error.is_none()
            && let Err(e) = self.out.write_all(&self.buf)
        {
            self.error = Some(e);
        }
    }

    fn write_pending_deletes(&mut self) {
        if self.pending_deletes.is_empty() {
            return;
        }
        self.buf.clear();
        match self.format {
            LratFormat::Text => {
                // `write!` to a Vec cannot fail.
                let _ = write!(self.buf, "{} d ", self.pending_last_id);
                for &id in &self.pending_deletes {
                    let _ = write!(self.buf, "{id} ");
                }
                self.buf.extend_from_slice(b"0\n");
            }
            LratFormat::Binary => {
                self.buf.push(b'd');
                for &id in &self.pending_deletes {
                    push_varint(&mut self.buf, 2 * id);
                }
                self.buf.push(0);
            }
        }
        self.pending_deletes.clear();
        self.write_buf();
    }
}

impl<W: Write> LratSink for LratWriter<W> {
    fn add(&mut self, id: u64, lits: &[Lit], hints: &[u64]) {
        if self.error.is_some() {
            return;
        }
        self.write_pending_deletes();
        self.buf.clear();
        match self.format {
            LratFormat::Text => {
                let _ = write!(self.buf, "{id} ");
                for &l in lits {
                    let _ = write!(self.buf, "{} ", l.to_dimacs());
                }
                self.buf.extend_from_slice(b"0 ");
                for &h in hints {
                    let _ = write!(self.buf, "{h} ");
                }
                self.buf.extend_from_slice(b"0\n");
            }
            LratFormat::Binary => {
                self.buf.push(b'a');
                push_varint(&mut self.buf, 2 * id);
                for &l in lits {
                    // `Lit` is `2 * var + sign` with a 0-based var; LRAT's var is 1-based.
                    push_varint(&mut self.buf, l.0 as u64 + 2);
                }
                self.buf.push(0);
                for &h in hints {
                    push_varint(&mut self.buf, 2 * h);
                }
                self.buf.push(0);
            }
        }
        self.write_buf();
    }

    fn delete(&mut self, last_id: u64, ids: &[u64]) {
        if self.error.is_some() {
            return;
        }
        self.pending_deletes.extend_from_slice(ids);
        self.pending_last_id = last_id;
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.error.is_none() {
            self.write_pending_deletes();
        }
        if let Some(e) = self.error.take() {
            // Keep reporting a failure on later calls, without the original error value.
            self.error = Some(io::Error::new(e.kind(), e.to_string()));
            return Err(e);
        }
        if let Err(e) = self.out.flush() {
            self.error = Some(io::Error::new(e.kind(), e.to_string()));
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod lrat_tests {
    use super::*;
    use crate::types::Var;

    fn lits(ds: &[i32]) -> Vec<Lit> {
        ds.iter().map(|&d| Lit::new(Var(d.unsigned_abs() - 1), d < 0)).collect()
    }

    #[test]
    fn lrat_text_format_merges_deletions() {
        let mut w = LratWriter::new(Vec::new(), LratFormat::Text);
        w.add(5, &lits(&[1, -2]), &[1, 3]);
        w.delete(5, &[1]);
        w.delete(5, &[3]);
        w.add(6, &[], &[5, 2]);
        w.delete(6, &[5]);
        let out = w.finish().unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "5 1 -2 0 1 3 0\n5 d 1 3 0\n6 0 5 2 0\n6 d 5 0\n");
    }

    #[test]
    fn lrat_binary_format() {
        let mut w = LratWriter::new(Vec::new(), LratFormat::Binary);
        // id 70 -> 140 = 0x8C 0x01; literal 1 -> 2, -2 -> 5; hint 1 -> 2, 64 -> 128 = 0x80 0x01.
        w.add(70, &lits(&[1, -2]), &[1, 64]);
        w.delete(70, &[3]);
        w.delete(70, &[4]);
        w.add(71, &[], &[70]);
        let out = w.finish().unwrap();
        assert_eq!(
            out,
            vec![
                b'a', 0x8C, 0x01, 2, 5, 0, 2, 0x80, 0x01, 0, b'd', 6, 8, 0, b'a', 0x8E, 0x01, 0, 0x8C, 0x01, 0
            ]
        );
    }
}
