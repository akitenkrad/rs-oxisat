//! Model checking: does an assignment satisfy every clause?

use crate::dimacs::Cnf;

/// Checks `model` (indexed by variable) against every clause of `cnf`.
///
/// Returns `Err(i)` with the index of the first clause that the model does not
/// satisfy. An empty clause is never satisfied, and a literal whose variable is
/// beyond the end of `model` counts as false.
pub fn check_model(cnf: &Cnf, model: &[bool]) -> Result<(), usize> {
    for (i, clause) in cnf.clauses.iter().enumerate() {
        let satisfied = clause.iter().any(|l| model.get(l.var().index()).is_some_and(|&value| value != l.sign()));
        if !satisfied {
            return Err(i);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dimacs::parse_str;

    #[test]
    fn reports_first_falsified_clause() {
        let cnf = parse_str("p cnf 2 3\n1 2 0\n-1 0\n-2 0\n").unwrap();
        assert_eq!(check_model(&cnf, &[false, true]), Err(2));
        assert_eq!(check_model(&cnf, &[true, false]), Err(1));
        assert_eq!(check_model(&cnf, &[false, false]), Err(0));
        assert_eq!(check_model(&cnf, &[]), Err(0));
        let sat = parse_str("p cnf 2 2\n1 2 0\n-1 0\n").unwrap();
        assert_eq!(check_model(&sat, &[false, true]), Ok(()));
    }

    #[test]
    fn empty_clause_is_falsified() {
        let cnf = parse_str("p cnf 1 2\n1 0\n0\n").unwrap();
        assert_eq!(check_model(&cnf, &[true]), Err(1));
    }
}
