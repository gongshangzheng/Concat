#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Reclaim Rust build output, but only when nothing is compiling.
#
# A `target/` directory is build output: regenerable, and in this repository it
# reaches tens of gigabytes, because the `quick` profile keeps every dependency
# artifact and a full incremental cache. What it must never do is disappear
# under a running `cargo`: that turns a measurement or a gate into a mysterious
# failure. So this script waits for the compilers to go quiet before it touches
# anything.
#
# Usage:
#   scripts/reclaim-target.sh                    # show what would go, and its size
#   scripts/reclaim-target.sh --delete           # wait for quiet, then remove it
#   scripts/reclaim-target.sh --delete --quiet-for 600
#   scripts/reclaim-target.sh --delete --now     # skip the wait (you are sure)
#   scripts/reclaim-target.sh --just-incremental --delete
#   scripts/reclaim-target.sh --root ../other-repo --delete
#
# Exit codes: 0 done (or dry run finished), 3 nothing removed because the
# compilers never went quiet, 2 a target directory looked wrong and was left
# alone, 1 bad usage.
#
# The policy this encodes, and AGENTS.md repeats: build output is not hoarded,
# and it is reclaimed after a build session rather than during one.

set -uo pipefail

delete=0
now=0
quiet_for=300
root=""
incremental_only=0
poll=5

while [ $# -gt 0 ]; do
    case "$1" in
        --delete | --yes) delete=1 ;;
        --now) now=1 ;;
        --just-incremental | --incremental-only) incremental_only=1 ;;
        --quiet-for) shift; quiet_for="${1:?--quiet-for needs seconds}" ;;
        --root) shift; root="${1:?--root needs a directory}" ;;
        --poll) shift; poll="${1:?--poll needs seconds}" ;;
        -h | --help) sed -n '2,30p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 1 ;;
    esac
    shift
done

case "$quiet_for$poll" in
    *[!0-9]*) echo "--quiet-for and --poll take whole seconds" >&2; exit 1 ;;
esac

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
root=${root:-$(cd -- "$script_dir/.." && pwd)}
root=$(cd -- "$root" 2>/dev/null && pwd) || { echo "no such directory: $root" >&2; exit 1; }

bytes() {
    # du in 1K blocks, printed as a human-readable size, so this works on macOS
    # and on Linux without a `-b` that means different things.
    local kb=$1
    if [ "$kb" -ge 1048576 ]; then
        awk -v k="$kb" 'BEGIN { printf "%.1f GB", k / 1048576 }'
    elif [ "$kb" -ge 1024 ]; then
        awk -v k="$kb" 'BEGIN { printf "%.0f MB", k / 1024 }'
    else
        echo "${kb} KB"
    fi
}

size_of() {
    du -sk "$1" 2>/dev/null | awk '{print $1}'
}

# Every place a compile could be writing to. `rustc` is the one that matters:
# cargo spawns it and stays alive while a build runs, but a rustc orphan is
# exactly the case where a stale child outlives the parent.
compilers_running() {
    pgrep -f 'rustc( |$)|cargo (build|check|test|clippy|run|bench)( |$)|rustdoc( |$)' >/dev/null 2>&1
}

# The target directories this repository can grow: the workspace one, plus any
# per-crate one a stray invocation left behind.
targets=()
for candidate in "$root"/src/target "$root"/target "$root"/*/target; do
    [ -d "$candidate" ] || continue
    case "$(basename -- "$(dirname -- "$candidate")")" in
        node_modules) continue ;;
    esac
    targets+=("$candidate")
done

if [ ${#targets[@]} -eq 0 ]; then
    echo "nothing to reclaim under $root"
    exit 0
fi

total=0
for dir in "${targets[@]}"; do
    size=$(size_of "$dir")
    total=$((total + size))
    printf '%8s  %s\n' "$(bytes "$size")" "$dir"
    if [ "$incremental_only" -eq 1 ] && [ -d "$dir/incremental" ]; then
        printf '%8s    of which incremental\n' "$(bytes "$(size_of "$dir/incremental")")"
    fi
done
echo "----"
printf '%8s  total\n' "$(bytes "$total")"

if [ "$delete" -eq 0 ]; then
    echo
    echo "dry run: nothing removed. Re-run with --delete to reclaim it."
    echo "with --delete this waits until no rustc/cargo has run for ${quiet_for}s."
    exit 0
fi

if [ "$now" -eq 0 ]; then
    quiet=0
    waited=0
    while [ "$quiet" -lt "$quiet_for" ]; do
        if compilers_running; then
            if [ "$quiet" -gt 0 ]; then
                echo "a compiler started again — waiting for ${quiet_for}s of quiet once more"
            fi
            quiet=0
        else
            quiet=$((quiet + poll))
        fi
        waited=$((waited + poll))
        if [ "$waited" -gt 7200 ]; then
            echo "gave up after two hours of waiting; nothing removed" >&2
            exit 3
        fi
        [ "$quiet" -lt "$quiet_for" ] && sleep "$poll"
    done
    echo "no compiler has run for ${quiet_for}s — reclaiming"
else
    if compilers_running; then
        echo "warning: a compiler is running right now (--now was given)" >&2
    fi
fi

removed=0
for dir in "${targets[@]}"; do
    size=$(size_of "$dir")
    if [ "$incremental_only" -eq 1 ]; then
        [ -d "$dir/incremental" ] || continue
        rm -rf -- "$dir/incremental" || { echo "could not remove $dir/incremental" >&2; exit 2; }
        removed=$((removed + size))
        printf 'reclaimed %8s  %s/incremental\n' "$(bytes "$size")" "$dir"
    else
        rm -rf -- "$dir" || { echo "could not remove $dir" >&2; exit 2; }
        removed=$((removed + size))
        printf 'reclaimed %8s  %s\n' "$(bytes "$size")" "$dir"
    fi
done

left=$(du -sk "$root" 2>/dev/null | awk '{print $1}')
printf '----\nreclaimed %s; %s now occupies %s\n' "$(bytes "$removed")" "$(basename -- "$root")" "$(bytes "$left")"
