#!/usr/bin/env bash
# Upstream drift guard (see openspec/changes/migrate-vedit-features-to-concat/design.org, D2/D3).
#
# Concat moves fast, and the only files our line has to touch are the
# registration points every new capability hangs off. If one of them grows a
# real edit instead of an append, the weekly merge stops being routine and
# starts being a port. This fails the build before that happens.
#
# There are two judgements here, because the registration points are two kinds
# of thing:
#
#   LIMITED     Code registration points: a name goes into a list — the
#               workspace members, the command contract, the command dispatch,
#               the pane enum. Each new capability appends one line, so these
#               are measured in changed lines against a limit. The limit is a
#               tripwire that fires on purpose: a new `vedit-*` crate is one
#               member line, and when the headroom runs out the decision to make
#               is whether to talk to upstream, not whether to raise the number.
#
#   APPEND_ONLY Data registry: `models/manifest.toml` is one block per model, not
#               one line, so counting lines against it measures nothing. Any
#               number of appended entries is fine; deleting or rewriting an
#               existing entry is exactly the thing that turns the weekly merge
#               into a port, so that is what fails. Whether the TOML still
#               parses is not this script's business.
#
# Usage: scripts/check-upstream-drift.sh [base]
#   base defaults to the newest of upstream/main, origin/main, main.
#   Pass a commit (e.g. HEAD) to check a partially merged tree.

set -euo pipefail

cd "$(dirname "$0")/.."

BASE="${1:-}"
if [ -z "$BASE" ]; then
  for candidate in upstream/main origin/main main; do
    if git rev-parse --verify --quiet "$candidate" >/dev/null; then
      BASE="$candidate"
      break
    fi
  done
fi
[ -n "$BASE" ] || { echo "drift: no upstream base ref found" >&2; exit 2; }

LIMIT_PER_FILE="${LIMIT_PER_FILE:-20}"

LIMITED=(
  src/Cargo.toml
  src/crates/concat-api/src/contract.rs
  src/crates/concat-doc/src/commands/mod.rs
  src/crates/concat/src/panes/mod.rs
)

APPEND_ONLY=(
  models/manifest.toml
)

# Say out loud what is being judged. A three-dot diff is the right measure - a
# change that is not committed is not yet a merge risk - but a green read as
# "my working tree is clean" would be a false comfort, so this comes first.
echo "drift: judging commits (${BASE}...HEAD), not the working tree"
echo "drift: comparing ${BASE}..HEAD"
echo "  limited to ${LIMIT_PER_FILE} changed lines: code registration points"
echo "  append-only (no deletion, no rewrite): data registries"

limit_failed=0
rewrite_failed=0

# Sum one column of `git diff --numstat` over a file (renames report "-").
column() {
  printf '%s' "$1" | awk -v col="$2" '
    NF >= 2 && $1 ~ /^[0-9]+$/ { n += $col }
    END { print n + 0 }
  '
}

untouched_or_fail_header() {
  # $1 = file, $2 = base. Prints nothing; returns 0 when the file is present in
  # the base, 1 after reporting that it is a file upstream does not have.
  if git cat-file -e "${2}:${1}" 2>/dev/null; then
    return 0
  fi
  echo "  ??   ${1} (absent in ${2}; new file upstream did not have)"
  return 1
}

for f in "${LIMITED[@]}"; do
  untouched_or_fail_header "$f" "$BASE" || continue
  stats=$(git diff --numstat "${BASE}...HEAD" -- "$f")
  added=$(column "$stats" 1)
  deleted=$(column "$stats" 2)
  total=$((added + deleted))
  if [ "$total" -gt "$LIMIT_PER_FILE" ]; then
    printf '  FAIL %s: %d changed lines (+%d/-%d), limit is %d for a one-line append\n' \
      "$f" "$total" "$added" "$deleted" "$LIMIT_PER_FILE"
    git diff --stat "${BASE}...HEAD" -- "$f" | awk '{ print "       " $0 }'
    limit_failed=1
  elif [ "$total" -gt 0 ]; then
    printf '  ok   %s: %d changed lines (+%d/-%d), within the append budget\n' \
      "$f" "$total" "$added" "$deleted"
  else
    printf '  ok   %s: untouched\n' "$f"
  fi
done

for f in "${APPEND_ONLY[@]}"; do
  untouched_or_fail_header "$f" "$BASE" || continue
  stats=$(git diff --numstat "${BASE}...HEAD" -- "$f")
  added=$(column "$stats" 1)
  deleted=$(column "$stats" 2)
  if [ "$deleted" -gt 0 ]; then
    printf '  FAIL %s: %d existing line(s) deleted or rewritten (+%d/-%d)\n' \
      "$f" "$deleted" "$added" "$deleted"
    printf '       it is a data registry: entries may only be appended\n'
    git diff --stat "${BASE}...HEAD" -- "$f" | awk '{ print "       " $0 }'
    rewrite_failed=1
  elif [ "$added" -gt 0 ]; then
    printf '  ok   %s: %d line(s) appended, nothing removed or rewritten\n' \
      "$f" "$added"
  else
    printf '  ok   %s: untouched\n' "$f"
  fi
done

if [ "$limit_failed" -ne 0 ] || [ "$rewrite_failed" -ne 0 ]; then
  {
    echo
    if [ "$limit_failed" -ne 0 ]; then
      echo "drift: a code registration point changed by more than a one-line append."
      echo "Move the logic into a crate upstream does not have (src/crates/vedit-*), or"
      echo "open an upstream issue and land the change there instead of keeping it in the"
      echo "branch. If the append budget is what ran out, that is a decision to take with"
      echo "upstream on purpose, not a number to raise."
    fi
    if [ "$rewrite_failed" -ne 0 ]; then
      echo "drift: a data registry lost or rewrote an existing entry."
      echo "Append the new entries; leave the entries that are already there alone. If an"
      echo "entry genuinely has to change, upstream owns that table — land it there."
    fi
    echo "See design.org D2 and D3."
  } >&2
  exit 1
fi

echo "drift: ok"
