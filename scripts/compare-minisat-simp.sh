#!/usr/bin/env bash
# Compare `oxisat -pre` with the C++ MiniSat 2.2.0 simp solver (variable
# elimination), instance by instance.
#
# usage: scripts/compare-minisat-simp.sh <dir> [<solver option> ...]
#   e.g. scripts/compare-minisat-simp.sh bench/satlib/uuf50-218
#        scripts/compare-minisat-simp.sh bench/satlib/flat200-479 -asymm -grow=2
#
# Solver options use MiniSat's syntax and are passed unchanged to both solvers;
# oxisat also gets -pre (MiniSat simp preprocesses by default, oxisat does not).
#
# The number of eliminated variables is compared when the C++ binary prints it
# as a line "eliminated vars : <n>" after its statistics, which the stock simp
# binary does not do. bench/minisat-simp-stats/minisat_simp_stats is such a
# build: simp/Main.cc with that one printf added after each printStats(S) (see
# docs/verification.md). It is used if present; otherwise the stock
# bench/minisat-2.2.0/simp/minisat_release, and the column shows '-'.
#
# For every *.cnf in <dir>, a copy with SATLIB's '%' trailer removed (everything
# from the first line starting with '%') is written to a temporary directory under
# bench/, because the C++ parser rejects that trailer. Both solvers run on the same
# copy:
#   C++  : bench/minisat-2.2.0/core/minisat_release (override with MINISAT_CPP=...)
#   Rust : target/release/oxisat (built here with cargo build --release)
# For each, the answer (exit 10 = SAT, 20 = UNSAT), decisions, conflicts,
# propagations and wall time are recorded in bench/compare/<dir name>.tsv (with
# options: bench/compare/<dir name>_<options>.tsv).
#
# The summary reports answer disagreements (must be 0), the number of instances
# with identical conflicts / decisions / propagations, the totals and time ratio,
# and the first few mismatches. Both binaries are run once, untimed, on a trivial
# input first (warm-up). Exits non-zero on any answer disagreement or
# solver failure. Set TIMEOUT=<seconds> to kill runs that take longer (a killed
# run counts as a failure).
set -euo pipefail

if [ "$#" -lt 1 ]; then
    echo "usage: $0 <dir> [<solver option> ...]" >&2
    exit 2
fi
dir="${1%/}"
shift
opts=("$@")
for o in ${opts[@]+"${opts[@]}"}; do
    case "$o" in
        -[a-z]*) ;;
        *) echo "not a solver option: '$o'" >&2; exit 2 ;;
    esac
done
if [ ! -d "$dir" ]; then
    echo "not a directory: $dir" >&2
    exit 2
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CPP="${MINISAT_SIMP_CPP:-}"
if [ -z "$CPP" ]; then
    CPP="$ROOT/bench/minisat-simp-stats/minisat_simp_stats"
    [ -x "$CPP" ] || CPP="$ROOT/bench/minisat-2.2.0/simp/minisat_release"
fi
if [ ! -x "$CPP" ]; then
    echo "C++ MiniSat binary not found or not executable: $CPP" >&2
    exit 2
fi
cargo build --release --quiet --manifest-path "$ROOT/Cargo.toml"
RS="$ROOT/target/release/oxisat"
TIMEOUT="${TIMEOUT:-0}"

name="simp_$(basename "$dir")"
if [ "${#opts[@]}" -gt 0 ]; then
    name="${name}_$(printf '%s' "${opts[*]}" | tr -c 'A-Za-z0-9.=-' '_')"
fi
mkdir -p "$ROOT/bench/compare"
tsv="$ROOT/bench/compare/$name.tsv"
tmp="$(mktemp -d "$ROOT/bench/.compare.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT

# Runs "$@" with stdout to $OUT_FILE and stderr discarded; prints
# "<exit code> <wall seconds>". With TIMEOUT > 0 the child is killed after that
# many seconds (exit code 128 + signal).
timed_run() {
    perl -MTime::HiRes=time -e '
        my ($out, $limit, @cmd) = @ARGV;
        my $t = time;
        my $pid = fork() // die "fork: $!";
        if ($pid == 0) {
            open(STDOUT, ">", $out) or die;
            open(STDERR, ">", "/dev/null");
            exec(@cmd) or exit 127;
        }
        if ($limit > 0) {
            local $SIG{ALRM} = sub { kill 9, $pid };
            alarm $limit;
            waitpid($pid, 0);
            alarm 0;
        } else {
            waitpid($pid, 0);
        }
        my $code = $? & 127 ? 128 + ($? & 127) : $? >> 8;
        printf "%d %.6f\n", $code, time - $t;
    ' "$OUT_FILE" "$TIMEOUT" "$@"
}

answer() {
    case "$1" in
        10) echo SAT ;;
        20) echo UNSAT ;;
        *) echo "ERR$1" ;;
    esac
}

# Warm-up: the first launch of a freshly built binary on macOS costs 0.2-0.5 s,
# which would be charged to the first instance. Run both once, untimed.
printf 'p cnf 1 1\n1 0\n' >"$tmp/warmup.cnf"
"$CPP" -verb=0 "$tmp/warmup.cnf" >/dev/null 2>&1 || true
"$RS" "$tmp/warmup.cnf" >/dev/null 2>&1 || true

printf 'file\tcpp_answer\trs_answer\tcpp_decisions\trs_decisions\tcpp_conflicts\trs_conflicts\tcpp_propagations\trs_propagations\tcpp_seconds\trs_seconds\tcpp_elim\trs_elim\n' >"$tsv"

count=0
while IFS= read -r -d '' f; do
    base="$(basename "$f")"
    copy="$tmp/$base"
    sed '/^%/,$d' "$f" >"$copy"

    OUT_FILE="$tmp/cpp.out"
    read -r ccode csecs < <(timed_run "$CPP" -verb=1 ${opts[@]+"${opts[@]}"} "$copy")
    cdec=$(awk '$1 == "decisions" && $2 == ":" { print $3 }' "$tmp/cpp.out")
    cconf=$(awk '$1 == "conflicts" && $2 == ":" { print $3 }' "$tmp/cpp.out")
    cprop=$(awk '$1 == "propagations" && $2 == ":" { print $3 }' "$tmp/cpp.out")
    celim=$(awk '$1 == "eliminated" && $2 == "vars" && $3 == ":" { print $4 }' "$tmp/cpp.out")

    OUT_FILE="$tmp/rs.out"
    read -r rcode rsecs < <(timed_run "$RS" -pre ${opts[@]+"${opts[@]}"} "$copy")
    rdec=$(awk '$1 == "c" && $2 == "decisions:" { print $3 }' "$tmp/rs.out")
    rconf=$(awk '$1 == "c" && $2 == "conflicts:" { print $3 }' "$tmp/rs.out")
    rprop=$(awk '$1 == "c" && $2 == "propagations:" { print $3 }' "$tmp/rs.out")
    relim=$(awk '$1 == "c" && $2 == "elim" && $3 == "vars:" { print $4 }' "$tmp/rs.out")

    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$base" "$(answer "$ccode")" "$(answer "$rcode")" \
        "${cdec:--}" "${rdec:--}" "${cconf:--}" "${rconf:--}" "${cprop:--}" "${rprop:--}" "$csecs" "$rsecs" "${celim:--}" "${relim:--}" >>"$tsv"
    count=$((count + 1))
done < <(find "$dir" -maxdepth 1 -type f -name '*.cnf' -print0 | sort -z)

if [ "$count" -eq 0 ]; then
    echo "no .cnf files in $dir" >&2
    exit 1
fi

awk -F '\t' -v name="$name" -v tsv="$tsv" '
NR == 1 { next }
{
    n++
    if ($2 !~ /^(SAT|UNSAT)$/ || $3 !~ /^(SAT|UNSAT)$/) failed++
    else if ($2 != $3) disagree++
    if ($2 == "SAT") sat++
    if ($6 == $7) same_conf++
    if ($4 == $5) same_dec++
    if ($8 == $9) same_prop++
    if ($6 == $7 && $4 == $5 && $8 == $9) same_all++
    if ($12 != "-" && $12 == $13) same_elim++
    if ($12 != "-") has_elim++
    cconf += $6; rconf += $7; cdec += $4; rdec += $5
    ct += $10; rt += $11
    bad = ($6 != $7 || $4 != $5 || $8 != $9 || $2 != $3 || ($12 != "-" && $12 != $13))
    if (bad && shown < 5) {
        mism[++shown] = sprintf("  %s: answer %s/%s, decisions %s/%s, conflicts %s/%s, propagations %s/%s, eliminated %s/%s (C++/Rust)", $1, $2, $3, $4, $5, $6, $7, $8, $9, $12, $13)
    }
    if (bad) mismatches++
}
END {
    printf "%s: %d instances (%d SAT by C++)\n", name, n, sat
    printf "  answer disagreements: %d, solver failures: %d\n", disagree, failed
    printf "  identical conflicts: %d/%d, identical decisions: %d/%d, identical propagations: %d/%d, all three: %d/%d\n", same_conf, n, same_dec, n, same_prop, n, same_all, n
    if (has_elim > 0) printf "  identical eliminated variables: %d/%d\n", same_elim, n
    else printf "  eliminated variables: not compared (the C++ binary does not print them)\n"
    printf "  total conflicts: C++ %d, Rust %d; total decisions: C++ %d, Rust %d\n", cconf, rconf, cdec, rdec
    printf "  total wall time: C++ %.3fs, Rust %.3fs, Rust/C++ = %.3f\n", ct, rt, (ct > 0 ? rt / ct : 0)
    if (mismatches > 0) {
        printf "  %d instances differ in a count; first %d:\n", mismatches, shown
        for (i = 1; i <= shown; i++) print mism[i]
    }
    printf "  TSV: %s\n", tsv
    exit (disagree > 0 || failed > 0) ? 1 : 0
}' "$tsv"
