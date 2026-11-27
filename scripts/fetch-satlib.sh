#!/usr/bin/env bash
# Download SATLIB uniform random 3-SAT benchmark sets into bench/satlib/<name>/.
#
# usage: scripts/fetch-satlib.sh <set-name> [<set-name> ...]
#   e.g. scripts/fetch-satlib.sh uf20-91 uuf20-91
#        scripts/fetch-satlib.sh uf50-218 uuf50-218 uf100-430 uuf100-430 uf250-1065 uuf250-1065
#
# Each set is fetched from $SATLIB_BASE/<set-name>.tar.gz, and every *.cnf in the
# archive (whatever directory layout it uses) ends up flat in bench/satlib/<set-name>/.
# A set whose directory already holds .cnf files is skipped; pass FORCE=1 to refetch.
set -euo pipefail

SATLIB_BASE="${SATLIB_BASE:-https://www.cs.ubc.ca/~hoos/SATLIB/Benchmarks/SAT/RND3SAT}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST_ROOT="$ROOT/bench/satlib"

if [ "$#" -eq 0 ]; then
    sed -n '2,10p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 1
fi

mkdir -p "$DEST_ROOT"

for name in "$@"; do
    case "$name" in
        *[!A-Za-z0-9._-]*|'') echo "invalid set name: '$name'" >&2; exit 1 ;;
    esac
    dest="$DEST_ROOT/$name"
    if [ -z "${FORCE:-}" ] && [ -d "$dest" ] && [ -n "$(find "$dest" -maxdepth 1 -name '*.cnf' -print -quit)" ]; then
        echo "$name: already present in $dest ($(find "$dest" -maxdepth 1 -name '*.cnf' | wc -l | tr -d ' ') files), skipping"
        continue
    fi

    tmp="$(mktemp -d "$DEST_ROOT/.fetch-$name.XXXXXX")"
    trap 'rm -rf "$tmp"' EXIT
    url="$SATLIB_BASE/$name.tar.gz"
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
