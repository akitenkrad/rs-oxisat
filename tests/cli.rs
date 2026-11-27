//! End-to-end tests of the `rs-minisat` binary: output format and exit codes.

use std::io::Write;
use std::process::{Command, Stdio};

fn run_stdin(input: &str) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rs-minisat"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rs-minisat");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8(out.stdout).unwrap())
}

#[test]
fn sat_output_and_exit_code() {
    let (code, out) = run_stdin("p cnf 2 2\n1 2 0\n-1 0\n");
    assert_eq!(code, 10);
    assert!(out.lines().any(|l| l == "s SATISFIABLE"), "{out}");
    let v: Vec<&str> = out.lines().filter(|l| l.starts_with("v ")).collect();
    assert_eq!(v, vec!["v -1 2 0"]);
    assert!(out.lines().any(|l| l.starts_with("c decisions:")));
    assert!(out.lines().any(|l| l.starts_with("c propagations:")));
    assert!(out.lines().any(|l| l.starts_with("c conflicts:")));
    assert!(out.lines().any(|l| l.starts_with("c learnts:")));
    assert!(out.lines().any(|l| l.starts_with("c learnt lits:")));
    for key in ["c restarts:", "c reduce dbs:", "c removed lrnt:", "c gcs:"] {
        assert!(out.lines().any(|l| l.starts_with(key)), "missing {key}: {out}");
    }
}

#[test]
fn unsat_output_and_exit_code() {
    let (code, out) = run_stdin("p cnf 1 2\n1 0\n-1 0\n");
    assert_eq!(code, 20);
    assert!(out.lines().any(|l| l == "s UNSATISFIABLE"), "{out}");
    assert!(!out.lines().any(|l| l.starts_with("v ")));
}

#[test]
fn parse_error_exits_1() {
    let (code, _) = run_stdin("p cnf 1 1\n1 foo 0\n");
    assert_eq!(code, 1);
}

#[test]
fn missing_file_exits_1() {
    let out = Command::new(env!("CARGO_BIN_EXE_rs-minisat"))
        .arg("/nonexistent/definitely-missing.cnf")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn v_lines_are_wrapped() {
    // 200 independent unit clauses: the model needs several `v` lines.
    let n = 200;
    let mut text = format!("p cnf {n} {n}\n");
    for i in 1..=n {
        text += &format!("{} 0\n", if i % 2 == 0 { i } else { -i });
    }
    let (code, out) = run_stdin(&text);
    assert_eq!(code, 10);
    let v: Vec<&str> = out.lines().filter(|l| l.starts_with("v ")).collect();
    assert!(v.len() > 1);
    assert!(v.iter().all(|l| l.len() <= 80), "{v:?}");
    let lits: Vec<i32> = v.iter().flat_map(|l| l[2..].split_whitespace()).map(|t| t.parse().unwrap()).collect();
    assert_eq!(lits.last(), Some(&0));
    let expected: Vec<i32> = (1..=n).map(|i| if i % 2 == 0 { i } else { -i }).collect();
    assert_eq!(&lits[..lits.len() - 1], expected.as_slice());
}
