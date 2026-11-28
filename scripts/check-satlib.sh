#!/usr/bin/env bash
# Run the release binary on every .cnf in a directory and check the verdicts.
#
# usage: scripts/check-satlib.sh <dir> <sat|unsat> [<solver option> ...]
#   e.g. scripts/check-satlib.sh bench/satlib/uf20-91 sat
#        scripts/check-satlib.sh bench/satlib/uf20-91 sat -restart=glucose -reduce=lbd
#
# Solver options (MiniSat syntax) are passed to every run. A SAT answer's model
# is checked against the CNF by the binary itself, which aborts on a bad model.
#
# Expects exit code 10 for sat and 20 for unsat. Prints a pass/fail count, the
# failing files, the total wall time, and the maximum per-instance wall time with
# the slowest file; exits non-zero on any mismatch (or if no .cnf is found).
#
# Per-instance times are measured with perl's Time::HiRes, because macOS ships
# neither GNU `timeout`/`date +%N` nor a bash with $EPOCHREALTIME (bash 3.2).
set -euo pipefail

if [ "$#" -lt 2 ]; then
    echo "usage: $0 <dir> <sat|unsat> [<solver option> ...]" >&2
    exit 2
fi
dir="$1"
case "$2" in
    sat) expected=10 ;;
    unsat) expected=20 ;;
    *) echo "expected must be 'sat' or 'unsat', got '$2'" >&2; exit 2 ;;
esac
opts=("${@:3}")
if [ ! -d "$dir" ]; then
    echo "not a directory: $dir" >&2
    exit 2
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cargo build --release --quiet --manifest-path "$ROOT/Cargo.toml"
BIN="$ROOT/target/release/rs-minisat"

# Runs "$@" with stdout/stderr discarded; prints "<exit code> <wall seconds>".
timed_run() {
    perl -MTime::HiRes=time -e '
        my $t = time;
        my $pid = fork() // die "fork: $!";
        if ($pid == 0) {
            open(STDOUT, ">", "/dev/null");
            open(STDERR, ">", "/dev/null");
            exec(@ARGV) or exit 127;
        }
        waitpid($pid, 0);
        my $code = $? & 127 ? 128 + ($? & 127) : $? >> 8;
        printf "%d %.6f\n", $code, time - $t;
    ' "$@"
}

pass=0
fail=0
failures=()
max_time=0
slowest=""
total_time=0
while IFS= read -r -d '' f; do
    read -r code secs < <(timed_run "$BIN" ${opts[@]+"${opts[@]}"} "$f")
    total_time=$(perl -e 'printf "%.6f", $ARGV[0] + $ARGV[1]' "$total_time" "$secs")
    if perl -e 'exit !($ARGV[0] > $ARGV[1])' "$secs" "$max_time"; then
        max_time="$secs"
        slowest="$f"
    fi
    if [ "$code" -eq "$expected" ]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        failures+=("$f (exit $code)")
    fi
done < <(find "$dir" -maxdepth 1 -type f -name '*.cnf' -print0 | sort -z)

total=$((pass + fail))
for f in ${failures[@]+"${failures[@]}"}; do
    echo "FAIL: $f"
done
printf '%s: expected %s: pass %d/%d, fail %d (total %.2fs, max %.3fs: %s)\n' \
    "$dir" "$2" "$pass" "$total" "$fail" "$total_time" "$max_time" "$(basename "${slowest:-none}")"

if [ "$total" -eq 0 ]; then
    echo "no .cnf files in $dir" >&2
    exit 1
fi
[ "$fail" -eq 0 ]
