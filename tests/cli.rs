//! End-to-end tests of the `oxisat` binary: output format and exit codes.

use std::io::Write;
use std::process::{Command, Stdio};

fn run_stdin(input: &str) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_oxisat"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn oxisat");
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
    let out = Command::new(env!("CARGO_BIN_EXE_oxisat"))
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

#[test]
fn variables_are_created_as_minisat_main_does() {
    // The header declares 5 variables but only 1..=3 are used: as MiniSat's
    // `readClause`, the solver knows 3 variables; the model still lists 5 (the
    // unused ones false). x2 is free: one decision on it, plus MiniSat's final
    // `pickBranchLit` call that finds the model.
    let (code, out) = run_stdin("p cnf 5 2\n1 -3 0\n3 0\n");
    assert_eq!(code, 10, "{out}");
    assert!(out.lines().any(|l| l == "c solver vars:  3"), "{out}");
    let v: Vec<&str> = out.lines().filter(|l| l.starts_with("v ")).collect();
    assert_eq!(v, vec!["v 1 -2 3 -4 -5 0"]);
    assert!(out.lines().any(|l| l == "c decisions:    2"), "{out}");

    // A variable beyond the header is created too.
    let (code, out) = run_stdin("p cnf 1 1\n1 4 0\n");
    assert_eq!(code, 10, "{out}");
    assert!(out.lines().any(|l| l == "c solver vars:  4"), "{out}");
}

fn run_args(args: &[&str], input: &str) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_oxisat"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn oxisat");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8(out.stdout).unwrap())
}

#[test]
fn minisat_style_options() {
    let input = "p cnf 3 2\n1 2 3 0\n-1 -2 0\n";
    for args in [
        &["-ccmin-mode=0", "-phase-saving=1"][..],
        &["-rnd-freq=0.5", "-rnd-seed=42", "-rnd-init", "-no-luby"][..],
        &[
            "-var-decay=0.9",
            "-cla-decay=0.99",
            "-rfirst=10",
            "-rinc=1.5",
            "-gc-frac=0.5",
            "-luby",
            "-no-rnd-init",
        ][..],
    ] {
        let (code, out) = run_args(args, input);
        assert_eq!(code, 10, "{args:?}: {out}");
    }
    for bad in [
        "-ccmin-mode=3",
        "-rnd-freq=2",
        "-var-decay=1",
        "-rfirst=0",
        "-bogus",
        "-luby=1",
        "-rnd-seed",
    ] {
        let (code, _) = run_args(&[bad], input);
        assert_eq!(code, 1, "{bad} must be rejected");
    }
}

fn run_cli(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_oxisat")).args(args).output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn temp_path(name: &str) -> std::path::PathBuf {
    let d = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli");
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

#[test]
fn proof_option_writes_text_and_binary_drat() {
    let cnf = temp_path("proof-unsat.cnf");
    std::fs::write(&cnf, "p cnf 2 4\n1 2 0\n1 -2 0\n-1 2 0\n-1 -2 0\n").unwrap();
    let text = temp_path("proof-unsat.drat");
    // Mixed with MiniSat options, in any position, `--proof <path>` form.
    let (code, out, _) = run_cli(&["-ccmin-mode=1", "--proof", text.to_str().unwrap(), "-no-luby", cnf.to_str().unwrap()]);
    assert_eq!(code, 20, "{out}");
    let t = std::fs::read_to_string(&text).unwrap();
    assert_eq!(t.lines().last(), Some("0"), "{t}");

    let bin = temp_path("proof-unsat.bin");
    let (code, _, _) = run_cli(&[&format!("--proof={}", bin.display()), "--proof-format=binary", cnf.to_str().unwrap()]);
    assert_eq!(code, 20);
    let b = std::fs::read(&bin).unwrap();
    assert_eq!(b[0], b'a');
    assert_eq!(&b[b.len() - 2..], &[b'a', 0], "ends with the empty clause");
}

#[test]
fn proof_on_sat_instance_is_written_and_closed() {
    let cnf = temp_path("proof-sat.cnf");
    std::fs::write(&cnf, "p cnf 2 2\n1 2 0\n-1 0\n").unwrap();
    let p = temp_path("proof-sat.drat");
    let (code, out, _) = run_cli(&["--proof", p.to_str().unwrap(), cnf.to_str().unwrap()]);
    assert_eq!(code, 10, "{out}");
    let t = std::fs::read_to_string(&p).unwrap();
    assert!(!t.lines().any(|l| l == "0"), "no empty clause for SAT: {t}");
}

#[test]
fn proof_option_errors() {
    let cnf = temp_path("proof-err.cnf");
    std::fs::write(&cnf, "p cnf 1 1\n1 0\n").unwrap();
    let c = cnf.to_str().unwrap();
    for args in [
        vec!["--proof"],
        vec![c, "--proof"],
        vec!["--proof-format", "text", c],
        vec!["--proof", "/tmp/x.drat", "--proof-format", "xml", c],
        vec!["--proof", "/nonexistent-dir/definitely/missing.drat", c],
        vec!["--proof="],
    ] {
        let (code, _, err) = run_cli(&args);
        assert_eq!(code, 1, "{args:?}: {err}");
        assert!(err.contains("error"), "{args:?}: {err}");
    }
}

/// PHP(p, h) in DIMACS.
fn pigeonhole_dimacs(p: usize, h: usize) -> String {
    let x = |i: usize, j: usize| i * h + j + 1;
    let mut clauses = Vec::new();
    for i in 0..p {
        clauses.push((0..h).map(|j| format!("{} ", x(i, j))).collect::<String>() + "0");
    }
    for j in 0..h {
        for i in 0..p {
            for k in i + 1..p {
                clauses.push(format!("-{} -{} 0", x(i, j), x(k, j)));
            }
        }
    }
    format!("p cnf {} {}\n{}\n", p * h, clauses.len(), clauses.join("\n"))
}

#[test]
fn budgets_print_unknown_and_exit_0() {
    let php = pigeonhole_dimacs(8, 7);
    let (code, out) = run_args(&["-conf-budget=50"], &php);
    assert_eq!(code, 0, "{out}");
    assert!(out.lines().any(|l| l == "s UNKNOWN"), "{out}");
    let conflicts: u64 = out.lines().find_map(|l| l.strip_prefix("c conflicts:")).unwrap().trim().parse().unwrap();
    assert!((50..60).contains(&conflicts), "{out}");

    let (code, out) = run_args(&["-prop-budget=1000"], &php);
    assert_eq!(code, 0, "{out}");
    assert!(out.lines().any(|l| l == "s UNKNOWN"), "{out}");

    // A budget large enough: the answer, as without one.
    let small = pigeonhole_dimacs(4, 3);
    let (code, out) = run_args(&["-conf-budget=1000000"], &small);
    assert_eq!(code, 20, "{out}");
    let (code, _) = run_args(&["-conf-budget=-1"], &small);
    assert_eq!(code, 1);
}
