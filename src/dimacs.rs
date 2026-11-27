//! DIMACS CNF parser.
//!
//! Accepted input:
//! - `c` comment lines and blank lines anywhere;
//! - an optional `p cnf <vars> <clauses>` header (at most one, before any clause);
//! - clauses terminated by `0`, which may span several lines, or share a line;
//! - arbitrary whitespace between tokens;
//! - SATLIB's trailer: parsing stops at a line starting with `%`;
//! - a missing trailing `0` on the last clause (warning);
//! - a clause count, or a variable index, that differs from the header (warning).
//!
//! Empty clauses (a bare `0`) are kept: they make the formula UNSAT.

use std::fmt;
use std::io::{self, Read};

use crate::types::Lit;

/// A CNF formula as read from DIMACS.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cnf {
    /// Number of variables: the header value, raised to the largest variable used.
    pub num_vars: usize,
    /// The clauses, exactly as written (no normalisation).
    pub clauses: Vec<Vec<Lit>>,
}

impl Cnf {
    /// The clauses as DIMACS integers, e.g. for feeding another solver.
    pub fn to_dimacs_vecs(&self) -> Vec<Vec<i32>> {
        self.clauses.iter().map(|c| c.iter().map(|l| l.to_dimacs()).collect()).collect()
    }
}

/// A non-fatal irregularity in the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseWarning {
    /// No `p cnf` header; the variable count was inferred from the clauses.
    MissingHeader,
    /// The header declared a different number of clauses than were read.
    ClauseCountMismatch { declared: usize, found: usize },
    /// A literal used a variable larger than the header declared.
    VarOutOfRange { line: usize, var: usize, declared: usize },
    /// The last clause was not terminated by `0`; it was accepted anyway.
    MissingTrailingZero { line: usize },
}

impl fmt::Display for ParseWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseWarning::MissingHeader => write!(f, "no 'p cnf' header"),
            ParseWarning::ClauseCountMismatch { declared, found } => write!(f, "header declares {declared} clauses but {found} were read"),
            ParseWarning::VarOutOfRange { line, var, declared } => write!(f, "line {line}: variable {var} exceeds the declared {declared} variables"),
            ParseWarning::MissingTrailingZero { line } => {
                write!(f, "line {line}: last clause is not terminated by 0")
            }
        }
    }
}

/// What went wrong in a [`ParseError`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseErrorKind {
    /// The `p` line is not of the form `p cnf <vars> <clauses>`.
    InvalidHeader(String),
    /// A second `p` line.
    DuplicateHeader,
    /// A `p` line after the first clause.
    HeaderAfterClauses,
    /// A token that is not an integer.
    InvalidToken(String),
    /// A literal whose variable does not fit in a DIMACS `i32`.
    LiteralOutOfRange(String),
    /// The input is not valid UTF-8 or could not be read.
    Io(String),
}

/// A fatal parse error, with the 1-based line number where it occurred.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub kind: ParseErrorKind,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            ParseErrorKind::InvalidHeader(s) => {
                write!(f, "line {}: invalid header '{}'", self.line, s)
            }
            ParseErrorKind::DuplicateHeader => write!(f, "line {}: duplicate header", self.line),
            ParseErrorKind::HeaderAfterClauses => {
                write!(f, "line {}: header after the first clause", self.line)
            }
            ParseErrorKind::InvalidToken(s) => {
                write!(f, "line {}: invalid token '{}'", self.line, s)
            }
            ParseErrorKind::LiteralOutOfRange(s) => {
                write!(f, "line {}: literal out of range '{}'", self.line, s)
            }
            ParseErrorKind::Io(s) => write!(f, "line {}: read error: {}", self.line, s),
        }
    }
}

impl std::error::Error for ParseError {}

/// Parses DIMACS text, discarding warnings.
pub fn parse_str(input: &str) -> Result<Cnf, ParseError> {
    parse_str_with_warnings(input).map(|(cnf, _)| cnf)
}

/// Parses DIMACS from a reader, returning the formula and any warnings.
pub fn parse_reader<R: Read>(mut reader: R) -> Result<(Cnf, Vec<ParseWarning>), ParseError> {
    let mut buf = String::new();
    reader.read_to_string(&mut buf).map_err(|e: io::Error| ParseError {
        line: 0,
        kind: ParseErrorKind::Io(e.to_string()),
    })?;
    parse_str_with_warnings(&buf)
}

/// Parses DIMACS text, returning the formula and any warnings.
pub fn parse_str_with_warnings(input: &str) -> Result<(Cnf, Vec<ParseWarning>), ParseError> {
    let mut warnings = Vec::new();
    let mut header: Option<(usize, usize)> = None;
    let mut clauses: Vec<Vec<Lit>> = Vec::new();
    let mut current: Vec<Lit> = Vec::new();
    let mut max_var = 0usize;
    let mut last_lit_line = 0usize;
    let mut warned_vars = false;

    for (i, raw) in input.lines().enumerate() {
        let line_no = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('c') {
            continue;
        }
        if line.starts_with('%') {
            break;
        }
        if line.starts_with('p') {
            if header.is_some() {
                return Err(ParseError {
                    line: line_no,
                    kind: ParseErrorKind::DuplicateHeader,
                });
            }
            if !clauses.is_empty() || !current.is_empty() {
                return Err(ParseError {
                    line: line_no,
                    kind: ParseErrorKind::HeaderAfterClauses,
                });
            }
            header = Some(parse_header(line).ok_or_else(|| ParseError {
                line: line_no,
                kind: ParseErrorKind::InvalidHeader(line.to_string()),
            })?);
            continue;
        }
        for tok in line.split_whitespace() {
            let n: i64 = tok.parse().map_err(|_| ParseError {
                line: line_no,
                kind: ParseErrorKind::InvalidToken(tok.to_string()),
            })?;
            if n == 0 {
                clauses.push(std::mem::take(&mut current));
                continue;
            }
            if n.unsigned_abs() > i32::MAX as u64 {
                return Err(ParseError {
                    line: line_no,
                    kind: ParseErrorKind::LiteralOutOfRange(tok.to_string()),
                });
            }
            let lit = Lit::from_dimacs(n as i32).expect("non-zero and in range");
            let var = lit.var().index() + 1;
            if let Some((declared, _)) = header
                && var > declared
                && !warned_vars
            {
                warnings.push(ParseWarning::VarOutOfRange {
                    line: line_no,
                    var,
                    declared,
                });
                warned_vars = true;
            }
            max_var = max_var.max(var);
            current.push(lit);
            last_lit_line = line_no;
        }
    }

    if !current.is_empty() {
        warnings.push(ParseWarning::MissingTrailingZero { line: last_lit_line });
        clauses.push(current);
    }

    let num_vars = match header {
        Some((declared_vars, declared_clauses)) => {
            if declared_clauses != clauses.len() {
                warnings.push(ParseWarning::ClauseCountMismatch {
                    declared: declared_clauses,
                    found: clauses.len(),
                });
            }
            declared_vars.max(max_var)
        }
        None => {
            warnings.insert(0, ParseWarning::MissingHeader);
            max_var
        }
    };

    Ok((Cnf { num_vars, clauses }, warnings))
}

fn parse_header(line: &str) -> Option<(usize, usize)> {
    let mut it = line.split_whitespace();
    if it.next()? != "p" || it.next()? != "cnf" {
        return None;
    }
    let vars: usize = it.next()?.parse().ok()?;
    let clauses: usize = it.next()?.parse().ok()?;
    if it.next().is_some() || vars > i32::MAX as usize {
        return None;
    }
    Some((vars, clauses))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lits(ds: &[i32]) -> Vec<Lit> {
        ds.iter().map(|&d| Lit::from_dimacs(d).unwrap()).collect()
    }

    #[test]
    fn basic_with_comments() {
        let (cnf, w) = parse_str_with_warnings("c a comment\nc another\np cnf 3 2\n1 -2 0\n2 3 -1 0\n").unwrap();
        assert_eq!(cnf.num_vars, 3);
        assert_eq!(cnf.clauses, vec![lits(&[1, -2]), lits(&[2, 3, -1])]);
        assert!(w.is_empty());
    }

    #[test]
    fn clauses_spanning_lines_and_sharing_lines() {
        let cnf = parse_str("p cnf 4 3\n1\n -2\n\t3 0 4 0\n-1   -4\n0\n").unwrap();
        assert_eq!(cnf.clauses, vec![lits(&[1, -2, 3]), lits(&[4]), lits(&[-1, -4])]);
    }

    #[test]
    fn arbitrary_whitespace() {
        let cnf = parse_str("  p   cnf\t2  1  \r\n\t 1 \t -2\t0 \r\n").unwrap();
        assert_eq!(cnf.num_vars, 2);
        assert_eq!(cnf.clauses, vec![lits(&[1, -2])]);
    }

    #[test]
    fn satlib_percent_trailer() {
        // The exact shape of the SATLIB uf20-91 files.
        let text = "c This Formular is generated by mcnf\nc\np cnf 3 2 \n 1 -2 3 0\n-1 2 -3 0\n%\n0\n\n";
        let (cnf, w) = parse_str_with_warnings(text).unwrap();
        assert_eq!(cnf.num_vars, 3);
        assert_eq!(cnf.clauses, vec![lits(&[1, -2, 3]), lits(&[-1, 2, -3])]);
        // The `0` after `%` must not become an empty clause.
        assert!(cnf.clauses.iter().all(|c| !c.is_empty()));
        assert!(w.is_empty(), "{w:?}");
    }

    #[test]
    fn missing_trailing_zero_is_accepted() {
        let (cnf, w) = parse_str_with_warnings("p cnf 2 2\n1 2 0\n-1 -2").unwrap();
        assert_eq!(cnf.clauses, vec![lits(&[1, 2]), lits(&[-1, -2])]);
        assert_eq!(w, vec![ParseWarning::MissingTrailingZero { line: 3 }]);
    }

    #[test]
    fn clause_count_mismatch_warns() {
        let (cnf, w) = parse_str_with_warnings("p cnf 2 5\n1 2 0\n").unwrap();
        assert_eq!(cnf.clauses.len(), 1);
        assert_eq!(w, vec![ParseWarning::ClauseCountMismatch { declared: 5, found: 1 }]);
    }

    #[test]
    fn var_beyond_header_grows_num_vars() {
        let (cnf, w) = parse_str_with_warnings("p cnf 2 1\n1 5 0\n").unwrap();
        assert_eq!(cnf.num_vars, 5);
        assert!(matches!(w[0], ParseWarning::VarOutOfRange { var: 5, .. }));
    }

    #[test]
    fn empty_clause_is_kept() {
        let cnf = parse_str("p cnf 1 2\n1 0\n0\n").unwrap();
        assert_eq!(cnf.clauses, vec![lits(&[1]), vec![]]);
    }

    #[test]
    fn missing_header_infers_vars() {
        let (cnf, w) = parse_str_with_warnings("1 -3 0\n").unwrap();
        assert_eq!(cnf.num_vars, 3);
        assert_eq!(w, vec![ParseWarning::MissingHeader]);
    }

    #[test]
    fn empty_input() {
        let (cnf, _) = parse_str_with_warnings("").unwrap();
        assert_eq!(cnf, Cnf::default());
        let cnf = parse_str("p cnf 0 0\n").unwrap();
        assert_eq!(cnf, Cnf::default());
    }

    #[test]
    fn errors_carry_line_numbers() {
        let e = parse_str("p cnf 2 1\n1 x 0\n").unwrap_err();
        assert_eq!(e.line, 2);
        assert_eq!(e.kind, ParseErrorKind::InvalidToken("x".into()));

        let e = parse_str("c\np dnf 2 1\n").unwrap_err();
        assert_eq!(e.line, 2);
        assert!(matches!(e.kind, ParseErrorKind::InvalidHeader(_)));

        let e = parse_str("p cnf 2 1\np cnf 2 1\n").unwrap_err();
        assert_eq!((e.line, e.kind), (2, ParseErrorKind::DuplicateHeader));

        let e = parse_str("1 0\np cnf 2 1\n").unwrap_err();
        assert_eq!((e.line, e.kind), (2, ParseErrorKind::HeaderAfterClauses));

        let e = parse_str("p cnf 2 1\n1 99999999999 0\n").unwrap_err();
        assert_eq!(e.line, 2);
        assert!(matches!(e.kind, ParseErrorKind::LiteralOutOfRange(_)));
    }
}
