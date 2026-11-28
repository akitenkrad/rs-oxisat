//! Core types: variables, literals and three-valued booleans.
//!
//! The encoding follows MiniSat: a literal is `var * 2 + sign`, where `sign == 1`
//! means the literal is negative. Variables are 0-based internally; DIMACS
//! variables are 1-based.

use std::fmt;
use std::ops::Not;

/// A propositional variable (0-based).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Var(pub u32);

impl Var {
    /// The index of this variable, for array indexing.
    #[inline]
    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// The positive literal of this variable.
    #[inline]
    pub fn pos_lit(self) -> Lit {
        Lit::new(self, false)
    }

    /// The negative literal of this variable.
    #[inline]
    pub fn neg_lit(self) -> Lit {
        Lit::new(self, true)
    }

    /// The 1-based DIMACS number of this variable.
    #[inline]
    pub fn to_dimacs(self) -> i32 {
        i32::try_from(self.0 + 1).expect("variable does not fit in a DIMACS i32")
    }
}

impl fmt::Display for Var {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "x{}", self.0 + 1)
    }
}

/// A literal: a variable or its negation, encoded as `var * 2 + sign`.
///
/// `#[repr(transparent)]` lets the clause arena ([`crate::clause`]) view its `u32`
/// words as `[Lit]` without copying.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Lit(pub u32);

impl Lit {
    /// Builds a literal from a variable and a sign (`true` = negative).
    #[inline]
    pub fn new(var: Var, negative: bool) -> Lit {
        Lit(var.0 * 2 + negative as u32)
    }

    /// The variable of this literal.
    #[inline]
    pub fn var(self) -> Var {
        Var(self.0 >> 1)
    }

    /// The sign of this literal: `true` if the literal is negative.
    #[inline]
    pub fn sign(self) -> bool {
        self.0 & 1 == 1
    }

    /// The raw encoding `var * 2 + sign`, for array indexing (e.g. watch lists).
    #[inline]
    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// Converts a non-zero DIMACS literal (`3`, `-7`, ...) into a literal.
    /// Returns `None` for `0` and for `i32::MIN`.
    pub fn from_dimacs(d: i32) -> Option<Lit> {
        if d == 0 || d == i32::MIN {
            return None;
        }
        let var = Var(d.unsigned_abs() - 1);
        Some(Lit::new(var, d < 0))
    }

    /// Converts this literal into a non-zero DIMACS literal.
    pub fn to_dimacs(self) -> i32 {
        let v = self.var().to_dimacs();
        if self.sign() { -v } else { v }
    }
}

impl Not for Lit {
    type Output = Lit;
    #[inline]
    fn not(self) -> Lit {
        Lit(self.0 ^ 1)
    }
}

impl fmt::Display for Lit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_dimacs())
    }
}

/// A three-valued boolean, as MiniSat's `lbool`.
///
/// The discriminants are MiniSat's (`l_True = 0`, `l_False = 1`, `l_Undef = 2`), so
/// that the value of a literal can be tested with one comparison: a literal `l` of
/// an assigned variable is true iff `assigns[l.var()] as u8 == l.sign() as u8`
/// ([`LBool::is_true_for`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum LBool {
    True = 0,
    False = 1,
    #[default]
    Undef = 2,
}

impl LBool {
    /// Lifts a `bool`.
    #[inline]
    pub fn from_bool(b: bool) -> LBool {
        if b { LBool::True } else { LBool::False }
    }

    /// `Some(b)` if assigned, `None` if undefined.
    #[inline]
    pub fn to_bool(self) -> Option<bool> {
        match self {
            LBool::True => Some(true),
            LBool::False => Some(false),
            LBool::Undef => None,
        }
    }

    #[inline]
    pub fn is_undef(self) -> bool {
        self == LBool::Undef
    }

    /// Whether the literal `l`, whose variable has this value, is true: the
    /// branch-free form of `(if l.sign() { !self } else { self }) == LBool::True`.
    #[inline]
    pub fn is_true_for(self, l: Lit) -> bool {
        self as u8 == (l.0 & 1) as u8
    }

    /// Whether the literal `l`, whose variable has this value, is false: the
    /// branch-free form of `(if l.sign() { !self } else { self }) == LBool::False`.
    #[inline]
    pub fn is_false_for(self, l: Lit) -> bool {
        self as u8 == ((l.0 & 1) ^ 1) as u8
    }
}

impl Not for LBool {
    type Output = LBool;
    #[inline]
    fn not(self) -> LBool {
        match self {
            LBool::True => LBool::False,
            LBool::False => LBool::True,
            LBool::Undef => LBool::Undef,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_encoding_matches_minisat() {
        let v = Var(3);
        assert_eq!(Lit::new(v, false).0, 6);
        assert_eq!(Lit::new(v, true).0, 7);
        assert_eq!(v.pos_lit().index(), 6);
        assert_eq!(v.neg_lit().index(), 7);
        assert_eq!(Lit(7).var(), v);
        assert!(Lit(7).sign());
        assert!(!Lit(6).sign());
    }

    #[test]
    fn negation_flips_sign_only() {
        for raw in 0..100u32 {
            let l = Lit(raw);
            assert_eq!(!!l, l);
            assert_eq!((!l).var(), l.var());
            assert_ne!((!l).sign(), l.sign());
        }
    }

    #[test]
    fn dimacs_round_trip() {
        assert_eq!(Lit::from_dimacs(1), Some(Lit(0)));
        assert_eq!(Lit::from_dimacs(-1), Some(Lit(1)));
        assert_eq!(Lit::from_dimacs(5), Some(Lit(8)));
        assert_eq!(Lit::from_dimacs(-5), Some(Lit(9)));
        assert_eq!(Lit::from_dimacs(0), None);
        assert_eq!(Lit::from_dimacs(i32::MIN), None);
        for d in (-1000..=1000).filter(|&d| d != 0) {
            assert_eq!(Lit::from_dimacs(d).unwrap().to_dimacs(), d);
        }
        assert_eq!(Lit::from_dimacs(i32::MAX).unwrap().to_dimacs(), i32::MAX);
        assert_eq!(Lit::from_dimacs(-i32::MAX).unwrap().to_dimacs(), -i32::MAX);
        assert_eq!(Var(0).to_dimacs(), 1);
    }

    #[test]
    fn lbool_literal_tests_agree_with_negation() {
        for v in [LBool::True, LBool::False, LBool::Undef] {
            for l in [Lit(6), Lit(7)] {
                let value = if l.sign() { !v } else { v };
                assert_eq!(v.is_true_for(l), value == LBool::True, "{v:?} {l:?}");
                assert_eq!(v.is_false_for(l), value == LBool::False, "{v:?} {l:?}");
            }
        }
    }

    #[test]
    fn lbool_ops() {
        assert_eq!(!LBool::True, LBool::False);
        assert_eq!(!LBool::False, LBool::True);
        assert_eq!(!LBool::Undef, LBool::Undef);
        assert_eq!(LBool::from_bool(true).to_bool(), Some(true));
        assert_eq!(LBool::default(), LBool::Undef);
    }
}
