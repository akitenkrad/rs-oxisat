#!/usr/bin/env bash
# Run the release binary on every .cnf in a directory and check the verdicts.
#
# usage: scripts/check-satlib.sh <dir> <sat|unsat>
#   e.g. scripts/check-satlib.sh bench/satlib/uf20-91 sat
#
# Expects exit code 10 for sat and 20 for unsat. Prints a pass/fail count and the
# failing files, and exits non-zero on any mismatch (or if no .cnf is found).
set -euo pipefail

if [ "$#" -ne 2 ]; then
    echo "usage: $0 <dir> <sat|unsat>" >&2
    exit 2
fi
dir="$1"
case "$2" in
    sat) expected=10 ;;
    unsat) expected=20 ;;
    *) echo "expected must be 'sat' or 'unsat', got '$2'" >&2; exit 2 ;;
esac
if [ ! -d "$dir" ]; then
    echo "not a directory: $dir" >&2
    exit 2
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cargo build --release --quiet --manifest-path "$ROOT/Cargo.toml"
BIN="$ROOT/target/release/rs-minisat"

pass=0
fail=0
failures=()
start=$(date +%s)
while IFS= read -r -d '' f; do
    set +e
    "$BIN" "$f" > /dev/null 2>&1
    code=$?
    set -e
    if [ "$code" -eq "$expected" ]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        failures+=("$f (exit $code)")
    fi
done < <(find "$dir" -maxdepth 1 -type f -name '*.cnf' -print0 | sort -z)
elapsed=$(( $(date +%s) - start ))

total=$((pass + fail))
for f in ${failures[@]+"${failures[@]}"}; do
    echo "FAIL: $f"
done
echo "$dir: expected $2: pass $pass/$total, fail $fail (${elapsed}s)"

if [ "$total" -eq 0 ]; then
    echo "no .cnf files in $dir" >&2
    exit 1
fi
[ "$fail" -eq 0 ]
