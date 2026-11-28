//! DRAT proof output (phase 6).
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
