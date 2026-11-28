#!/usr/bin/env bash
# Run rs-minisat with one component combination on every instance of a set,
# check the answers, and record the search statistics (phase 8, docs/components.md).
#
# usage: scripts/compare-components.sh <dir> [-j N] [<solver option> ...]
#   e.g. scripts/compare-components.sh bench/satlib/uf250-1065 -j 4 -restart=glucose -reduce=lbd
#
# For every *.cnf in <dir>, a copy with SATLIB's '%' trailer removed is solved by
# target/release/rs-minisat (built here) with the given options. A SAT model is
# checked against the CNF by the binary itself (it aborts on a bad model). The
# answer is compared with the expected one: the C++ MiniSat answer recorded by
# scripts/compare-minisat.sh in bench/compare/<dir name>.tsv if that file exists,
# otherwise the uf*/uuf* naming convention (uf = SAT, uuf = UNSAT); an instance
# with no expected answer is only counted.
#
# Results go to bench/components/<dir name>_<options>.tsv (file, answer, decisions,
# conflicts, propagations, restarts, reduce_dbs, wall seconds). The summary line
# gives the totals; the script exits non-zero on a wrong answer or a solver failure.
# -j N runs N instances in parallel (default 1); wall times then include contention.
# TIMEOUT=<seconds> kills runs that take longer (counted as failures).
set -euo pipefail

if [ "$#" -lt 1 ]; then
    echo "usage: $0 <dir> [-j N] [<solver option> ...]" >&2
    exit 2
fi
dir="${1%/}"
shift
jobs=1
opts=()
while [ "$#" -gt 0 ]; do
    case "$1" in
        -j) jobs="$2"; shift 2 ;;
        -[a-z]*) opts+=("$1"); shift ;;
        *) echo "not a solver option: '$1'" >&2; exit 2 ;;
    esac
done
[ -d "$dir" ] || { echo "not a directory: $dir" >&2; exit 2; }

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cargo build --release --quiet --manifest-path "$ROOT/Cargo.toml"
RS="$ROOT/target/release/rs-minisat"
TIMEOUT="${TIMEOUT:-0}"

name="$(basename "$dir")"
label="default"
if [ "${#opts[@]}" -gt 0 ]; then
    label="$(printf '%s' "${opts[*]}" | tr -c 'A-Za-z0-9.=-' '_')"
fi
mkdir -p "$ROOT/bench/components"
tsv="$ROOT/bench/components/${name}_${label}.tsv"
tmp="$(mktemp -d "$ROOT/bench/.components.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT

expected_tsv="$ROOT/bench/compare/$name.tsv"

# One instance: prints a TSV row. Arguments: the CNF, then the solver options.
cat >"$tmp/one.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
f="$1"
shift
base="$(basename "$f")"
copy="$TMPD/$base"
sed '/^%/,$d' "$f" >"$copy"
out="$TMPD/$base.out"
read -r code secs < <(perl -MTime::HiRes=time -e '
    my ($out, $limit, @cmd) = @ARGV;
    my $t = time;
    my $pid = fork() // die "fork: $!";
    if ($pid == 0) { open(STDOUT, ">", $out) or die; open(STDERR, ">", "/dev/null"); exec(@cmd) or exit 127; }
    if ($limit > 0) { local $SIG{ALRM} = sub { kill 9, $pid }; alarm $limit; waitpid($pid, 0); alarm 0; } else { waitpid($pid, 0); }
    my $code = $? & 127 ? 128 + ($? & 127) : $? >> 8;
    printf "%d %.6f\n", $code, time - $t;
' "$out" "$TIMEOUT" "$RS" "$@" "$copy")
case "$code" in 10) ans=SAT ;; 20) ans=UNSAT ;; *) ans="ERR$code" ;; esac
# "c <key>: <value>"; the key of the reductions is two words ("reduce dbs:").
get() { awk -v k="$1" '$1 == "c" && $2 == k { print $3 }' "$out"; }
reduce_dbs=$(awk '$1 == "c" && $2 == "reduce" && $3 == "dbs:" { print $4 }' "$out")
printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$base" "$ans" "$(get decisions:)" "$(get conflicts:)" "$(get propagations:)" \
    "$(get restarts:)" "$reduce_dbs" "$secs"
rm -f "$copy" "$out"
EOF
chmod +x "$tmp/one.sh"
# xargs appends the file after its fixed arguments; this wrapper puts it first.
{
    printf '#!/usr/bin/env bash\nexec %q "$1"' "$tmp/one.sh"
    for o in ${opts[@]+"${opts[@]}"}; do printf ' %q' "$o"; done
    printf '\n'
} >"$tmp/wrap.sh"
chmod +x "$tmp/wrap.sh"

printf 'file\tanswer\tdecisions\tconflicts\tpropagations\trestarts\treduce_dbs\tseconds\n' >"$tsv"
export TMPD="$tmp" RS TIMEOUT
find "$dir" -maxdepth 1 -type f -name '*.cnf' -print0 | sort -z | xargs -0 -n 1 -P "$jobs" "$tmp/wrap.sh" | sort >>"$tsv"

awk -F '\t' -v name="$name" -v label="$label" -v tsv="$tsv" -v exp_tsv="$expected_tsv" '
BEGIN {
    while ((getline line < exp_tsv) > 0) {
        split(line, f, "\t")
        if (f[1] != "file") expected[f[1]] = f[2]
    }
}
NR == 1 { next }
{
    n++
    want = ($1 in expected) ? expected[$1] : ($1 ~ /^uuf/ ? "UNSAT" : ($1 ~ /^uf/ ? "SAT" : ""))
    if ($2 !~ /^(SAT|UNSAT)$/) { failed++; bad[++nb] = $1 " " $2 }
    else if (want != "" && want != $2) { wrong++; bad[++nb] = $1 " " $2 " (expected " want ")" }
    if (want != "") checked++
    if ($2 == "SAT") sat++
    dec += $3; conf += $4; prop += $5; rst += $6; red += $7; t += $8
}
END {
    printf "%s [%s]: %d instances (%d SAT), answers checked %d, wrong %d, failures %d; conflicts %d, decisions %d, propagations %d, restarts %d, reduce_dbs %d, wall %.3fs\n", \
        name, label, n, sat, checked, wrong, failed, conf, dec, prop, rst, red, t
    for (i = 1; i <= nb && i <= 5; i++) print "  BAD: " bad[i]
    printf "  TSV: %s\n", tsv
    exit (wrong > 0 || failed > 0) ? 1 : 0
}' "$tsv"
