//! A small LRAT checker, independent of the solver.
//!
//! The input clauses get the IDs 1, 2, … in order. Each added clause is checked
//! by its hints alone, with the semantics of `lrat-check` (drat-trim):
//! the literals of the clause are assigned false; then each hint, in order,
//! must name a live clause in which at most one literal is not false; if one,
//! that literal is assigned true (a "unit"), if none, the clause is a conflict
//! and the step is valid. A step whose hints end without a conflict is
//! rejected. A step without hints is accepted only as a RAT step that no
//! clause can contradict: its first literal's negation never occurred in any
//! clause (input, added, or deleted since), as `lrat-check` accepts it.
//!
//! IDs must be fresh; deletions must name live clauses. The proof is valid if
//! the empty clause is added (and checks).
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

/// A proof step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Add { id: u64, lits: Vec<i32>, hints: Vec<i64> },
    Delete { ids: Vec<u64> },
}

/// What a successful check saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub additions: usize,
    pub deletions: usize,
    pub hints: usize,
    /// Steps accepted as RAT without hints.
    pub rat_steps: usize,
    /// Hints whose unit literal was already true (`lrat-check` warns).
    pub satisfied_hints: usize,
}

/// Parses a textual LRAT proof.
pub fn parse_text(text: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('c') {
            continue;
        }
        let toks: Vec<&str> = line.split_whitespace().collect();
        let err = |m: &str| format!("line {}: {m}: {line}", n + 1);
        let id: u64 = toks[0].parse().map_err(|_| err("bad ID"))?;
        if toks.get(1) == Some(&"d") {
            let mut ids: Vec<u64> = toks[2..]
                .iter()
                .map(|t| t.parse::<u64>().map_err(|_| err("bad ID")))
                .collect::<Result<_, _>>()?;
            if ids.pop() != Some(0) || ids.contains(&0) {
                return Err(err("a deletion must end with a single 0"));
            }
            steps.push(Step::Delete { ids });
            continue;
        }
        let nums: Vec<i64> = toks[1..]
            .iter()
            .map(|t| t.parse::<i64>().map_err(|_| err("bad number")))
            .collect::<Result<_, _>>()?;
        let z = nums.iter().position(|&x| x == 0).ok_or_else(|| err("no 0 after the literals"))?;
        let lits: Vec<i32> = nums[..z].iter().map(|&x| x as i32).collect();
        let mut hints: Vec<i64> = nums[z + 1..].to_vec();
        if hints.pop() != Some(0) || hints.contains(&0) {
            return Err(err("the hints must end with a single 0"));
        }
        steps.push(Step::Add { id, lits, hints });
    }
    Ok(steps)
}

/// Parses a binary LRAT proof (`a` id lits 0 hints 0 / `d` ids 0; varints of
/// `2 * x + sign`).
pub fn parse_binary(bytes: &[u8]) -> Result<Vec<Step>, String> {
    let mut i = 0usize;
    let num = |i: &mut usize| -> Result<i64, String> {
        let (mut u, mut shift) = (0u64, 0);
        loop {
            let b = *bytes.get(*i).ok_or("truncated binary proof")?;
            *i += 1;
            u |= ((b & 0x7f) as u64) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                break;
            }
        }
        Ok(if u & 1 == 1 { -((u >> 1) as i64) } else { (u >> 1) as i64 })
    };
    let mut steps = Vec::new();
    while i < bytes.len() {
        let t = bytes[i];
        i += 1;
        match t {
            b'a' => {
                let id = num(&mut i)?;
                let mut lits = Vec::new();
                loop {
                    let x = num(&mut i)?;
                    if x == 0 {
                        break;
                    }
                    lits.push(x as i32);
                }
                let mut hints = Vec::new();
                loop {
                    let x = num(&mut i)?;
                    if x == 0 {
                        break;
                    }
                    hints.push(x);
                }
                steps.push(Step::Add { id: id as u64, lits, hints });
            }
            b'd' => {
                let mut ids = Vec::new();
                loop {
                    let x = num(&mut i)?;
                    if x == 0 {
                        break;
                    }
                    ids.push(x as u64);
                }
                steps.push(Step::Delete { ids });
            }
            b => return Err(format!("byte {}: expected 'a' or 'd', found {b:#x}", i - 1)),
        }
    }
    Ok(steps)
}

/// The textual form of `steps` (for an external checker).
pub fn to_text(steps: &[Step]) -> String {
    let mut s = String::new();
    let mut last = 0;
    for st in steps {
        match st {
            Step::Add { id, lits, hints } => {
                last = *id;
                s += &id.to_string();
                for l in lits {
                    s += &format!(" {l}");
                }
                s += " 0";
                for h in hints {
                    s += &format!(" {h}");
                }
                s += " 0\n";
            }
            Step::Delete { ids } => {
                s += &format!("{last} d");
                for id in ids {
                    s += &format!(" {id}");
                }
                s += " 0\n";
            }
        }
    }
    s
}

/// Checks `steps` against the input clauses `cnf`. `Err` names the first bad step.
pub fn check(cnf: &[Vec<i32>], steps: &[Step]) -> Result<Report, String> {
    check_with(cnf, steps, true)
}

/// [`check`]; with `require_empty == false`, a proof without the empty clause
/// is accepted if every step checks (for runs that do not refute the clauses).
pub fn check_with(cnf: &[Vec<i32>], steps: &[Step], require_empty: bool) -> Result<Report, String> {
    let mut db: HashMap<u64, Vec<i32>> = HashMap::new();
    let mut seen_lits: HashSet<i32> = HashSet::new();
    for (i, c) in cnf.iter().enumerate() {
        db.insert(i as u64 + 1, c.clone());
        seen_lits.extend(c.iter().copied());
    }
    let mut rep = Report::default();
    let mut refuted = false;
    // Assignment: `val[lit]` true means the literal is false ("falsified").
    let mut falsified: HashSet<i32> = HashSet::new();
    for (k, st) in steps.iter().enumerate() {
        match st {
            Step::Delete { ids } => {
                for id in ids {
                    if db.remove(id).is_none() {
                        return Err(format!("step {k}: deleting clause {id}, which is not live"));
                    }
                    rep.deletions += 1;
                }
            }
            Step::Add { id, lits, hints } => {
                if db.contains_key(id) {
                    return Err(format!("step {k}: ID {id} is in use"));
                }
                if hints.is_empty() {
                    let ok = lits.first().is_some_and(|&p| !seen_lits.contains(&-p));
                    if !ok {
                        return Err(format!(
                            "step {k}: clause {id} {lits:?} has no hints and is not RAT without resolution candidates"
                        ));
                    }
                    rep.rat_steps += 1;
                } else {
                    falsified.clear();
                    for &l in lits {
                        falsified.insert(l);
                    }
                    let mut conflict = false;
                    for &h in hints {
                        if h < 0 {
                            return Err(format!("step {k}: RAT hints are not supported ({h})"));
                        }
                        let c = db.get(&(h as u64)).ok_or_else(|| format!("step {k}: hint {h} is not a live clause"))?;
                        let mut unit = None;
                        for &q in c {
                            if falsified.contains(&q) {
                                continue;
                            }
                            if unit.is_some_and(|u| u != q) {
                                return Err(format!("step {k}: clause {id}: hint {h} {c:?} has two literals not false"));
                            }
                            unit = Some(q);
                        }
                        match unit {
                            None => {
                                conflict = true;
                                break;
                            }
                            Some(u) => {
                                if falsified.contains(&-u) {
                                    rep.satisfied_hints += 1;
                                }
                                falsified.insert(-u);
                            }
                        }
                    }
                    if !conflict {
                        return Err(format!("step {k}: clause {id} {lits:?}: the hints {hints:?} end without a conflict"));
                    }
                    rep.hints += hints.len();
                }
                seen_lits.extend(lits.iter().copied());
                db.insert(*id, lits.clone());
                rep.additions += 1;
                if lits.is_empty() {
                    refuted = true;
                }
            }
        }
    }
    if require_empty && !refuted {
        return Err("no empty clause".to_string());
    }
    Ok(rep)
}
