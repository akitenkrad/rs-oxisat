#!/usr/bin/env bash
# Download SATLIB benchmark sets into bench/satlib/<name>/.
#
# usage: scripts/fetch-satlib.sh <set> [<set> ...]
#   e.g. scripts/fetch-satlib.sh uf20-91 uuf50-218
#        scripts/fetch-satlib.sh uf50-218 uuf50-218 uf100-430 uuf100-430 uf250-1065 uuf250-1065
#        scripts/fetch-satlib.sh GCP/flat200-479 PLANNING/Logistics/logistics DIMACS/AIM/aim
#
# A plain <set> name is a uniform random 3-SAT set, fetched from
# $SATLIB_BASE/<set>.tar.gz ($SATLIB_BASE defaults to .../Benchmarks/SAT/RND3SAT).
# A <set> containing '/' is a path below $SATLIB_SAT (.../Benchmarks/SAT), as linked
# from https://www.cs.ubc.ca/~hoos/SATLIB/benchm.html, without the .tar.gz suffix;
# it is stored under its last component, e.g. bench/satlib/flat200-479/.
# Every *.cnf in the archive (whatever directory layout it uses) ends up flat in
# bench/satlib/<name>/. A set whose directory already holds .cnf files is skipped;
# pass FORCE=1 to refetch.
#
# Structured sets checked on benchm.html (2026-11-27):
#   GCP/flat30-60 ... GCP/flat200-479        "flat" graph colouring (SAT)
#   PLANNING/Logistics/logistics             logistics planning (4 SAT)
#   PLANNING/BlocksWorld/blocksworld         blocks world planning (SAT)
#   AIS/ais                                  all-interval series (SAT)
#   DIMACS/AIM/aim                           AIM (SAT and UNSAT)
#   SW-GCP/sw100-8-lp0-c5 ...                morphed graph colouring (SAT)
set -euo pipefail

SATLIB_SAT="${SATLIB_SAT:-https://www.cs.ubc.ca/~hoos/SATLIB/Benchmarks/SAT}"
SATLIB_BASE="${SATLIB_BASE:-$SATLIB_SAT/RND3SAT}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST_ROOT="$ROOT/bench/satlib"

if [ "$#" -eq 0 ]; then
    sed -n '2,29p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 1
fi

mkdir -p "$DEST_ROOT"

for spec in "$@"; do
    case "$spec" in
        *[!A-Za-z0-9._/-]*|''|/*|*/|*..*) echo "invalid set name: '$spec'" >&2; exit 1 ;;
    esac
    name="${spec##*/}"
    if [ "$name" = "$spec" ]; then
        url="$SATLIB_BASE/$name.tar.gz"
    else
        url="$SATLIB_SAT/$spec.tar.gz"
    fi
    dest="$DEST_ROOT/$name"
    if [ -z "${FORCE:-}" ] && [ -d "$dest" ] && [ -n "$(find "$dest" -maxdepth 1 -name '*.cnf' -print -quit)" ]; then
        echo "$name: already present in $dest ($(find "$dest" -maxdepth 1 -name '*.cnf' | wc -l | tr -d ' ') files), skipping"
        continue
    fi

    tmp="$(mktemp -d "$DEST_ROOT/.fetch-$name.XXXXXX")"
    trap 'rm -rf "$tmp"' EXIT
    echo "$name: downloading $url"
    if ! curl -fsSL --retry 3 -o "$tmp/$name.tar.gz" "$url"; then
        echo "$name: download failed; see https://www.cs.ubc.ca/~hoos/SATLIB/benchm.html for the set names" >&2
        echo "  (note: SATLIB has no uuf20-91; the smallest unsatisfiable set is uuf50-218)" >&2
        exit 1
    fi

    mkdir "$tmp/extract"
    tar -xzf "$tmp/$name.tar.gz" -C "$tmp/extract"

    rm -rf "$dest"
    mkdir -p "$dest"
    count=0
    while IFS= read -r -d '' f; do
        mv "$f" "$dest/"
        count=$((count + 1))
    done < <(find "$tmp/extract" -type f -name '*.cnf' -print0)

    rm -rf "$tmp"
    trap - EXIT
    if [ "$count" -eq 0 ]; then
        echo "$name: no .cnf files found in the archive" >&2
        exit 1
    fi
    echo "$name: $count files in $dest"
done
