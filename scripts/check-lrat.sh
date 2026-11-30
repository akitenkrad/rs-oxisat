#!/usr/bin/env bash
# Check oxisat's LRAT proofs with lrat-check (from the drat-trim repository),
# instance by instance. Modelled on scripts/check-drat.sh.
#
# usage: scripts/check-lrat.sh <dir> [-j N] [--binary] [<solver option> ...]
#   e.g. scripts/check-lrat.sh bench/satlib/uuf50-218
#        scripts/check-lrat.sh bench/satlib/uuf250-1065 -j 4 -pre
#        scripts/check-lrat.sh bench/satlib/uuf100-430 --binary
#
# For every *.cnf in <dir>, a copy with SATLIB's '%' trailer removed (everything
# from the first line starting with '%') is written to a temporary directory under
# bench/, as scripts/compare-minisat.sh does. On that copy:
#   (a) target/release/oxisat solves it without a proof;
#   (b) it solves it again with --lrat (text, or binary with --binary);
#   (c) the answers and the conflict / decision / propagation counts of (a) and
#       (b) must be equal (a SAT answer is also checked against the CNF by the
#       binary itself, which aborts on a bad model);
#   (d) if UNSAT, bench/drat-trim/lrat-check <cnf> <proof> must print a line
#       "c VERIFIED" and exit 0. lrat-check reads the textual format only, so a
#       binary proof is first decoded to text (by the Perl decoder below);
#   (e) the proof file is deleted.
# Results go to bench/lrat/<dir name>.tsv (bench/lrat/<dir name>_binary.tsv with
# --binary, plus the solver options if any). The summary reports the counts, the
# VERIFIED count, mismatches between (a) and (b), solve times (a)/(b),
# lrat-check time and proof sizes. Exits non-zero on any failure or mismatch.
#
# -j N runs N instances in parallel (default 1). Wall times are per process, so
# with -j > 1 they include contention.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RS="$ROOT/target/release/oxisat"
LRAT_CHECK="${LRAT_CHECK:-$ROOT/bench/drat-trim/lrat-check}"

# Runs "$@" with stdout to $1 and stderr discarded; prints "<exit code> <wall seconds>".
timed_run() {
    perl -MTime::HiRes=time -e '
        my ($out, @cmd) = @ARGV;
        my $t = time;
        my $pid = fork() // die "fork: $!";
        if ($pid == 0) {
            open(STDOUT, ">", $out) or die;
            open(STDERR, ">", "/dev/null");
            exec(@cmd) or exit 127;
        }
        waitpid($pid, 0);
        my $code = $? & 127 ? 128 + ($? & 127) : $? >> 8;
        printf "%d %.6f\n", $code, time - $t;
    ' "$@"
}

answer() {
    case "$1" in
        10) echo SAT ;;
        20) echo UNSAT ;;
        *) echo "ERR$1" ;;
    esac
}

# Binary LRAT (stdin) to text (stdout): 'a' id lits 0 hints 0 / 'd' ids 0, every
# number a base-128 varint of 2*x (+1 if negative).
decode_binary_lrat() {
    perl -e '
        binmode STDIN;
        local $/; my $b = <STDIN>; my $i = 0; my $n = length $b; my $last = 0;
        sub num { my ($v, $s) = (0, 0); while (1) { die "truncated\n" if $i >= $n; my $c = ord substr($b, $i++, 1);
                  $v |= ($c & 127) << $s; $s += 7; last if $c < 128 } return ($v & 1) ? -($v >> 1) : ($v >> 1) }
        while ($i < $n) {
            my $t = substr($b, $i++, 1);
            if ($t eq "a") { my $id = num(); $last = $id; my @l; while ((my $x = num()) != 0) { push @l, $x }
                             my @h; while ((my $x = num()) != 0) { push @h, $x } print join(" ", $id, @l, 0, @h, 0), "\n" }
            elsif ($t eq "d") { my @d; while ((my $x = num()) != 0) { push @d, $x } print join(" ", $last, "d", @d, 0), "\n" }
            else { die "bad record type at byte ", $i - 1, "\n" }
        }'
}

stat_of() { # <output file> <key>
    awk -v k="$2:" '$1 == "c" && $2 == k { print $3 }' "$1"
}

# Worker: one instance. Environment: WORK_TMP, PROOF_FORMAT, SOLVER_OPTS (newline-separated).
if [ "${1:-}" = "--worker" ]; then
    f="$2"
    base="$(basename "$f" .cnf)"
    w="$WORK_TMP/$base"
    mkdir -p "$w"
    copy="$w/$base.cnf"
    sed '/^%/,$d' "$f" >"$copy"
    opts=()
    if [ -n "${SOLVER_OPTS:-}" ]; then
        while IFS= read -r o; do opts+=("$o"); done <<<"$SOLVER_OPTS"
    fi

    read -r acode asecs < <(timed_run "$w/a.out" "$RS" ${opts[@]+"${opts[@]}"} "$copy")
    proof="$w/$base.lrat"
    read -r bcode bsecs < <(timed_run "$w/b.out" "$RS" ${opts[@]+"${opts[@]}"} --lrat "$proof" --lrat-format "$PROOF_FORMAT" "$copy")
    bytes=$(wc -c <"$proof" 2>/dev/null | tr -d ' ' || echo -)

    aconf=$(stat_of "$w/a.out" conflicts); bconf=$(stat_of "$w/b.out" conflicts)
    adec=$(stat_of "$w/a.out" decisions); bdec=$(stat_of "$w/b.out" decisions)
    aprop=$(stat_of "$w/a.out" propagations); bprop=$(stat_of "$w/b.out" propagations)
    same=no
    if [ "$acode" = "$bcode" ] && [ -n "$aconf" ] && [ "$aconf" = "$bconf" ] && [ "$adec" = "$bdec" ] && [ "$aprop" = "$bprop" ]; then
        same=yes
    fi

    check=- csecs=0 warnings=0
    if [ "$bcode" = 20 ]; then
        text="$proof"
        if [ "$PROOF_FORMAT" = binary ]; then
            text="$w/$base.txt.lrat"
            decode_binary_lrat <"$proof" >"$text" || : >"$text"
        fi
        read -r ccode csecs < <(timed_run "$w/c.out" "$LRAT_CHECK" "$copy" "$text")
        warnings=$(grep -c 'WARNING' "$w/c.out" || true)
        if [ "$ccode" = 0 ] && grep -qx 'c VERIFIED' "$w/c.out"; then
            check=VERIFIED
        else
            check="FAILED$ccode"
            cp "$w/c.out" "$WORK_TMP/../lrat-check-$base.out" 2>/dev/null || true
        fi
    fi

    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$base.cnf" \
        "$(answer "$acode")" "$(answer "$bcode")" "${aconf:--}" "${bconf:--}" "${adec:--}" "${bdec:--}" \
        "${aprop:--}" "${bprop:--}" "$same" "$asecs" "$bsecs" "$bytes" "$check" "$csecs" "$warnings" \
        >"$WORK_TMP/$base.tsv"
    rm -rf "$w"
    exit 0
fi

if [ "$#" -lt 1 ]; then
    echo "usage: $0 <dir> [-j N] [--binary] [<solver option> ...]" >&2
    exit 2
fi
dir="${1%/}"
shift
jobs=1
format=text
opts=()
while [ "$#" -gt 0 ]; do
    case "$1" in
        -j) jobs="${2:?-j needs a value}"; shift 2 ;;
        -j*) jobs="${1#-j}"; shift ;;
        --binary) format=binary; shift ;;
        -[a-z]*) opts+=("$1"); shift ;;
        *) echo "unexpected argument: '$1'" >&2; exit 2 ;;
    esac
done
case "$jobs" in
    '' | *[!0-9]* | 0) echo "-j needs a positive integer, got '$jobs'" >&2; exit 2 ;;
esac
if [ ! -d "$dir" ]; then
    echo "not a directory: $dir" >&2
    exit 2
fi
if [ ! -x "$LRAT_CHECK" ]; then
    echo "lrat-check not found or not executable: $LRAT_CHECK" >&2
    exit 2
fi
cargo build --release --quiet --manifest-path "$ROOT/Cargo.toml"

name="$(basename "$dir")"
[ "$format" = binary ] && name="${name}_binary"
if [ "${#opts[@]}" -gt 0 ]; then
    name="${name}_$(printf '%s' "${opts[*]}" | tr -c 'A-Za-z0-9.=-' '_')"
fi
mkdir -p "$ROOT/bench/lrat"
tsv="$ROOT/bench/lrat/$name.tsv"
tmp="$(mktemp -d "$ROOT/bench/.lrat.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/work"

# Warm-up (first launch of a fresh binary on macOS is slow).
printf 'p cnf 1 1\n1 0\n' >"$tmp/warmup.cnf"
"$RS" "$tmp/warmup.cnf" >/dev/null 2>&1 || true

count=$(find "$dir" -maxdepth 1 -type f -name '*.cnf' | wc -l | tr -d ' ')
if [ "$count" -eq 0 ]; then
    echo "no .cnf files in $dir" >&2
    exit 1
fi

wall_start=$(perl -MTime::HiRes=time -e 'printf "%.6f", time')
SOLVER_OPTS="$(printf '%s\n' ${opts[@]+"${opts[@]}"})"
export WORK_TMP="$tmp/work" PROOF_FORMAT="$format" SOLVER_OPTS
find "$dir" -maxdepth 1 -type f -name '*.cnf' -print0 | sort -z | xargs -0 -n 1 -P "$jobs" "$0" --worker
wall=$(perl -MTime::HiRes=time -e 'printf "%.3f", time - $ARGV[0]' "$wall_start")

printf 'file\ta_answer\tb_answer\ta_conflicts\tb_conflicts\ta_decisions\tb_decisions\ta_propagations\tb_propagations\tsame\ta_seconds\tb_seconds\tproof_bytes\tcheck\tcheck_seconds\tlrat_check_warnings\n' >"$tsv"
find "$tmp/work" -maxdepth 1 -type f -name '*.tsv' -print0 | sort -z | xargs -0 cat >>"$tsv"
for o in "$tmp"/lrat-check-*.out; do
    [ -e "$o" ] && cp "$o" "$ROOT/bench/lrat/"
done

awk -F '\t' -v name="$name" -v tsv="$tsv" -v expected="$count" -v wall="$wall" -v jobs="$jobs" '
NR == 1 { next }
{
    n++
    if ($2 !~ /^(SAT|UNSAT)$/ || $3 !~ /^(SAT|UNSAT)$/) failed++
    if ($2 == "SAT") sat++
    if ($3 == "UNSAT") unsat++
    if ($10 != "yes") { mismatch++; if (shown < 5) bad[++shown] = sprintf("  %s: answer %s/%s, conflicts %s/%s, decisions %s/%s, propagations %s/%s (a/b)", $1, $2, $3, $4, $5, $6, $7, $8, $9) }
    if ($14 == "VERIFIED") verified++
    else if ($14 != "-") { notver++; if (shownf < 5) badf[++shownf] = sprintf("  %s: %s", $1, $14) }
    at += $11; bt += $12; ct += $15; bytes += $13; warn += $16
    if ($13 > maxbytes) maxbytes = $13
    if ($15 > maxct) { maxct = $15; maxctf = $1 }
}
END {
    printf "%s: %d instances (%d SAT, %d UNSAT), %d parallel jobs, %.1fs wall\n", name, n, sat, unsat, jobs, wall
    printf "  solver failures: %d, (a)/(b) mismatches: %d\n", failed, mismatch
    printf "  lrat-check: VERIFIED %d/%d UNSAT, failed %d, warnings %d\n", verified, unsat, notver, warn
    printf "  solve time: (a) without proof %.3fs, (b) with proof %.3fs, (b)/(a) = %.3f\n", at, bt, (at > 0 ? bt / at : 0)
    printf "  lrat-check time: total %.3fs, max %.3fs (%s)\n", ct, maxct, maxctf
    printf "  proof size: total %.1f KiB, mean %.1f KiB, max %.1f KiB\n", bytes / 1024, (n > 0 ? bytes / n / 1024 : 0), maxbytes / 1024
    for (i = 1; i <= shown; i++) print bad[i]
    for (i = 1; i <= shownf; i++) print badf[i]
    printf "  TSV: %s\n", tsv
    exit (n != expected || failed > 0 || mismatch > 0 || notver > 0) ? 1 : 0
}' "$tsv"
