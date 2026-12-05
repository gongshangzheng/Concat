#!/usr/bin/env bash
# Upstream drift guard (see openspec/changes/migrate-vedit-features-to-concat/design.org, D2/D3).
#
# Concat moves fast, and the only files our line has to touch are the
# registration points every new capability hangs off. If one of them grows a
# real edit instead of a one-line append, the weekly merge stops being routine
# and starts being a port. This fails the build before that happens.
#
# Usage: scripts/check-upstream-drift.sh [base]
#   base defaults to the newest of upstream/main, origin/main, main.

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

# Registration points: one line each is what we may add. Everything else we
# build lives in files upstream does not have.
LIMIT_PER_FILE="${LIMIT_PER_FILE:-20}"
FILES=(
  src/Cargo.toml
  src/crates/concat-api/src/contract.rs
  src/crates/concat-doc/src/commands/mod.rs
  src/crates/concat/src/panes/mod.rs
  models/manifest.toml
)

echo "drift: comparing ${BASE}..HEAD on registration points (limit ${LIMIT_PER_FILE} changed lines per file)"

failed=0
for f in "${FILES[@]}"; do
  if ! git cat-file -e "${BASE}:${f}" 2>/dev/null; then
    echo "  ?? ${f} (absent in ${BASE}; new file upstream did not have)"
    continue
  fi
  stats=$(git diff --numstat "${BASE}...HEAD" -- "$f")
  added=$(printf '%s' "$stats" | awk 'NF{n+=$1} END{print n+0}')
  deleted=$(printf '%s' "$stats" | awk 'NF{n+=$2} END{print n+0}')
  total=$((added + deleted))
  if [ "$total" -gt "$LIMIT_PER_FILE" ]; then
    printf '  FAIL %s: %d changed lines (+%d/-%d)\n' "$f" "$total" "$added" "$deleted"
    git diff --stat "${BASE}...HEAD" -- "$f" | sed 's/^/       /'
    failed=1
  elif [ "$total" -gt 0 ]; then
    printf '  ok   %s: %d changed lines (+%d/-%d)\n' "$f" "$total" "$added" "$deleted"
  else
    printf '  ok   %s: untouched\n' "$f"
  fi
done

if [ "$failed" -ne 0 ]; then
  cat >&2 <<'MSG'

drift: a registration point changed by more than a one-line append.
Move the logic into a crate upstream does not have (src/crates/vedit-*), or
open an upstream issue and land the change there instead of keeping it in the
branch. See design.org D2 and D3.
MSG
  exit 1
fi

echo "drift: ok"
