#!/usr/bin/env bash
# Merge one task branch into the integration branch the way this repository has
# to: clean the change state first, merge without rerere, and settle the two
# files that are always generated.
#
# Why each step exists (see ../AGENTS.md):
# - openspec/changes/<change>/ is rewritten by every orch run, so a dirty tree
#   makes `orch integrate` refuse and the next run dirties it again. Commit the
#   state, don't discard it.
# - With rerere on, git prints "Recorded preimage for …" and `orch integrate`
#   reads that as the merge failing. Merge with rerere off.
# - tasks.org / task-graph.json conflict on every merge; the integration writes
#   its own state afterwards, so this side wins.
# - src/Cargo.lock conflicts whenever a branch adds a workspace member. Take this
#   side and let the gate's `cargo metadata` reconcile it.
#
# Usage: scripts/orch-premerge.sh <branch> <change>
#        scripts/orch-premerge.sh orch/migrate-vedit-features-to-concat/3.3 migrate-vedit-features-to-concat

set -euo pipefail

BRANCH="${1:?branch}"
CHANGE="${2:?change}"

cd "$(dirname "$0")/.."

if [ -n "$(git status --porcelain -- openspec/)" ]; then
  git add -A openspec
  git commit -q -m "chore(openspec): commit the change state before merging ${BRANCH##*/}"
  echo "premerge: committed the change state"
fi

if [ -n "$(git status --porcelain)" ]; then
  echo "premerge: the tree is dirty outside openspec/; commit or stash first" >&2
  git status --short >&2
  exit 2
fi

echo "premerge: merging ${BRANCH} with rerere off"
if ! git -c rerere.enabled=false merge --no-ff "$BRANCH" \
      -m "Merge branch '${BRANCH}' into $(git rev-parse --abbrev-ref HEAD)"; then
  echo "premerge: settling generated files"
  for f in "openspec/changes/${CHANGE}/tasks.org" "openspec/changes/${CHANGE}/task-graph.json" src/Cargo.lock; do
    if git diff --name-only --diff-filter=U | grep -qx "$f"; then
      git checkout --ours -- "$f"
      git add -- "$f"
      echo "  took this side: $f"
    fi
  done
  if [ -n "$(git diff --name-only --diff-filter=U)" ]; then
    echo "premerge: a real conflict is left; resolve by hand:" >&2
    git diff --name-only --diff-filter=U >&2
    exit 3
  fi
  git commit -q --no-verify -m "Merge branch '${BRANCH}' into $(git rev-parse --abbrev-ref HEAD)

Generated files conflicted; this side wins and the gate reconciles the lock."
  echo "premerge: merge committed"
fi

git log --oneline -1
