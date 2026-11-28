//! A small forward RUP checker for DRAT proofs, independent of the solver.
//!
//! Each added lemma must be a reverse-unit-propagation consequence of the
//! current clause set: assigning the negation of its literals and running unit
//! propagation must reach a conflict. Deletions remove one copy of the clause.
//! As `drat-trim` does by default, the deletion of a (pseudo) unit clause — one
//! whose literals are all false at the top level except one true literal, i.e.
//! a clause that may be the reason of a top-level assignment — is ignored and
//! counted. The proof is valid if the empty clause is added (and checks).
//!
//! RAT lemmas are not accepted; a CDCL solver without inprocessing only emits
//! RUP lemmas.
#![allow(dead_code)]

use std::collections::HashMap;

/// A proof step: `(is_deletion, DIMACS literals)`.
pub type Step = (bool, Vec<i32>);

/// Parses a textual DRAT proof.
pub fn parse_text(text: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('c') {
            continue;
        }
        let (del, body) = match line.strip_prefix('d') {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let mut lits: Vec<i32> = body
            .split_whitespace()
            .map(|t| t.parse::<i32>().map_err(|e| format!("line {}: {e}", n + 1)))
            .collect::<Result<_, _>>()?;
        if lits.pop() != Some(0) || lits.contains(&0) {
            return Err(format!("line {}: a clause must end with a single 0", n + 1));
        }
        steps.push((del, lits));
    }
    Ok(steps)
}

/// Parses a binary DRAT proof (`a`/`d`, varint literals `2 * var + sign`, 0).
pub fn parse_binary(bytes: &[u8]) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let del = match bytes[i] {
            b'a' => false,
            b'd' => true,
            b => return Err(format!("byte {i}: expected 'a' or 'd', found {b:#x}")),
        };
        i += 1;
        let mut lits = Vec::new();
        loop {
            let mut u: u64 = 0;
            let mut shift = 0;
            loop {
                let b = *bytes.get(i).ok_or("truncated binary proof")?;
                i += 1;
                u |= ((b & 0x7f) as u64) << shift;
                if b & 0x80 == 0 {
                    break;
                }
                shift += 7;
                if shift > 35 {
                    return Err("varint too long".into());
                }
            }
            if u == 0 {
                break;
            }
            if u < 2 {
                return Err(format!("invalid literal code {u}"));
            }
            let v = (u >> 1) as i32;
            lits.push(if u & 1 == 1 { -v } else { v });
        }
        steps.push((del, lits));
    }
    Ok(steps)
}

/// What the checker saw.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RupReport {
    pub lemmas: usize,
    pub deletions: usize,
    /// Deletions of (pseudo) unit clauses, ignored.
    pub ignored_unit_deletions: usize,
}

struct Checker {
    /// Clauses (DIMACS literals); `None` once deleted.
    clauses: Vec<Option<Vec<i32>>>,
    /// Sorted literal set -> live clause ids, for deletions.
    index: HashMap<Vec<i32>, Vec<usize>>,
    /// occ[code(l)]: clauses containing `l` (possibly deleted).
    occ: Vec<Vec<usize>>,
    /// Top-level value of each variable: 0 unassigned, 1 true, -1 false.
    top: Vec<i8>,
    top_conflict: bool,
}

fn code(l: i32) -> usize {
    2 * l.unsigned_abs() as usize + (l < 0) as usize
}

fn value(vals: &[i8], l: i32) -> i8 {
    let v = vals[l.unsigned_abs() as usize];
    if l < 0 { -v } else { v }
}

impl Checker {
    fn new(num_vars: usize) -> Self {
        Checker {
            clauses: Vec::new(),
            index: HashMap::new(),
            occ: vec![Vec::new(); 2 * num_vars + 2],
            top: vec![0; num_vars + 1],
            top_conflict: false,
        }
    }

    fn ensure_var(&mut self, l: i32) {
        let v = l.unsigned_abs() as usize;
        if v >= self.top.len() {
            self.top.resize(v + 1, 0);
            self.occ.resize(2 * v + 2, Vec::new());
        }
    }

    /// Unit propagation from the literals `trail[head..]` (already assigned in
    /// `vals`). Returns `true` on a conflict.
    fn propagate(&self, vals: &mut [i8], trail: &mut Vec<i32>, mut head: usize) -> bool {
        while head < trail.len() {
            let p = trail[head];
            head += 1;
            // Clauses where `¬p` (now false) occurs.
            let Some(occ) = self.occ.get(code(-p)) else { continue };
            for &ci in occ {
                let Some(c) = &self.clauses[ci] else { continue };
                let mut unassigned = None;
                let mut n_unassigned = 0;
                let mut satisfied = false;
                for &l in c {
                    match value(vals, l) {
                        1 => {
                            satisfied = true;
                            break;
                        }
                        0 => {
                            // Stored clauses have no duplicate literals.
                            n_unassigned += 1;
                            unassigned = Some(l);
                        }
                        _ => {}
                    }
                }
                if satisfied {
                    continue;
                }
                match n_unassigned {
                    0 => return true,
                    1 => {
                        let u = unassigned.unwrap();
                        vals[u.unsigned_abs() as usize] = if u > 0 { 1 } else { -1 };
                        trail.push(u);
                    }
                    _ => {}
                }
            }
        }
        false
    }

    /// Adds a clause and extends the top-level assignment.
    fn add(&mut self, mut lits: Vec<i32>) {
        for &l in &lits {
            self.ensure_var(l);
        }
        lits.sort_unstable();
        lits.dedup();
        let id = self.clauses.len();
        for &l in &lits {
            self.occ[code(l)].push(id);
        }
        self.index.entry(lits.clone()).or_default().push(id);
        self.clauses.push(Some(lits.clone()));
        if self.top_conflict {
            return;
        }
        // Is it unit or falsified under the top-level assignment?
        let mut unassigned = Vec::new();
        for &l in &lits {
            match value(&self.top, l) {
                1 => return,
                0 => unassigned.push(l),
                _ => {}
            }
        }
        match unassigned.len() {
            0 => self.top_conflict = true,
            1 => {
                let u = unassigned[0];
                let mut top = std::mem::take(&mut self.top);
                top[u.unsigned_abs() as usize] = if u > 0 { 1 } else { -1 };
                let mut trail = vec![u];
                self.top_conflict = self.propagate(&mut top, &mut trail, 0);
                self.top = top;
            }
            _ => {}
        }
    }

    /// RUP check of `lits` against the current clause set.
    fn is_rup(&self, lits: &[i32]) -> bool {
        if self.top_conflict {
            return true;
        }
        let mut vals = self.top.clone();
        let mut trail = Vec::new();
        for &l in lits {
            let v = l.unsigned_abs() as usize;
            if v >= vals.len() {
                vals.resize(v + 1, 0);
            }
            match value(&vals, l) {
                1 => return true, // ¬l conflicts at once
                0 => {
                    vals[v] = if l > 0 { -1 } else { 1 };
                    trail.push(-l);
                }
                _ => {}
            }
        }
        self.propagate(&mut vals, &mut trail, 0)
    }

    /// Deletes one copy of `lits`; returns `Ok(true)` if it was ignored as a (pseudo) unit.
    fn delete(&mut self, lits: &[i32]) -> Result<bool, String> {
        let mut key = lits.to_vec();
        key.sort_unstable();
        key.dedup();
        let ids = self
            .index
            .get_mut(&key)
            .ok_or_else(|| format!("deleted clause {lits:?} is not in the clause set"))?;
        let id = *ids.last().ok_or_else(|| format!("deleted clause {lits:?} is not in the clause set"))?;
        // A (pseudo) unit: all literals false at the top level but one, which is true.
        let n_true = key.iter().filter(|&&l| value(&self.top, l) == 1).count();
        let n_false = key.iter().filter(|&&l| value(&self.top, l) == -1).count();
        if key.len() <= 1 || (n_true == 1 && n_false == key.len() - 1) {
            return Ok(true);
        }
        ids.pop();
        if ids.is_empty() {
            self.index.remove(&key);
        }
        self.clauses[id] = None;
        Ok(false)
    }
}

/// Checks `steps` against the CNF clauses `cnf` (DIMACS literals). Returns the
/// report, or an error naming the first failing step (1-based).
pub fn check(num_vars: usize, cnf: &[Vec<i32>], steps: &[Step]) -> Result<RupReport, String> {
    let mut ck = Checker::new(num_vars);
    for c in cnf {
        ck.add(c.clone());
    }
    let mut report = RupReport::default();
    for (n, (del, lits)) in steps.iter().enumerate() {
        if *del {
            report.deletions += 1;
            if ck.delete(lits).map_err(|e| format!("step {}: {e}", n + 1))? {
                report.ignored_unit_deletions += 1;
            }
        } else {
            if !ck.is_rup(lits) {
                return Err(format!("step {}: lemma {lits:?} is not RUP", n + 1));
            }
            report.lemmas += 1;
            if lits.is_empty() {
                return Ok(report);
            }
            ck.add(lits.clone());
        }
    }
    Err("the proof does not derive the empty clause".into())
}
