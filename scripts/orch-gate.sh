#!/usr/bin/env bash
# The build, typecheck and verify commands `orch integrate` runs after a merge.
#
# Two things this has to survive, both learned the hard way on this machine:
#
# 1. Each task lands on its own branch, so a stage can only ask for crates that
#    branch actually brought: `vedit-templates` and its test arrive with the
#    template task, and a merge of any other task must not name them.
# 2. The machine has 16 GB and Concat's UI crate is a Slint + Skia monster.
#    `cargo build -p concat` on a cold target took 35 minutes of a single rustc
#    at 17 % CPU — it was swapping, not compiling. A gate therefore checks
#    (`cargo check`, no codegen) and runs the tests it has, and leaves the full
#    binary build to whoever needs a runnable app.
#
# Usage: scripts/orch-gate.sh build|typecheck|check|test|verify [--with-concat]

set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=../.cargo-env.sh
source .cargo-env.sh
cd src

# Keep peak memory inside the machine: the default job count runs ten rustc
# processes over the heavy crates at once and pushes the box into swap.
export CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS="${ORCH_CARGO_JOBS:-4}"

# Which crates the gate covers: every `vedit-*` crate the merged tree has, plus
# the two host crates whose tests carry the evidence for them. This used to be
# a list written out by hand, and it still said `vedit-templates
# vedit-editorial vedit-audio` after `vedit-speech` had landed, so a merge could
# add a crate and no gate would ever look at it. The list now comes from the
# metadata `cargo` itself resolves, and is filtered by role rather than
# enumerated.
#
# The derivation also has to be robust: the old test grepped one exact line of
# compact JSON (`"name":"concat-host"`), but `tr ',' '\n'` leaves the `{` that
# opens the package object on that same line, so nothing ever matched and every
# stage silently lost its `-p` arguments. `cargo check` with no `-p` then checks
# the whole workspace, Slint/Skia window included - the slow build this script
# exists to avoid.
workspace_packages() {
  cargo metadata --no-deps --format-version 1 2>/dev/null |
    python3 -c '
import json
import sys

try:
    packages = json.load(sys.stdin)["packages"]
except ValueError:
    sys.exit("orch-gate: cargo metadata printed no JSON to read")
print("\n".join(sorted({package["name"] for package in packages})))
'
}

command -v python3 >/dev/null || {
  echo "orch-gate: python3 is not on PATH; it is what turns cargo metadata into the crate list" >&2
  exit 1
}

members="$(workspace_packages)" || {
  echo "orch-gate: cargo metadata failed; the gate cannot say which crates this merge brought" >&2
  exit 1
}
[[ -n "$members" ]] || {
  echo "orch-gate: cargo metadata listed no packages" >&2
  exit 1
}

has_package() {
  printf '%s\n' "$members" | grep -qxF -- "$1"
}

names=()
packages=()
while IFS= read -r name; do
  [[ -n "$name" ]] || continue
  names+=("$name")
  packages+=(-p "$name")
done < <(printf '%s\n' "$members" | grep -E '^(vedit-.*|concat-host|concat-speech)$' || true)
if ((${#packages[@]} == 0)); then
  echo "orch-gate: the merged tree has no vedit-*/concat-host crate to gate" >&2
  exit 1
fi

case "${1:-}" in
  build)
    # No codegen: this is the "did the merge break the tree" gate, not a release.
    cargo check --profile quick -p concat
    ;;
  typecheck)
    echo "orch-gate: typecheck covers: ${names[*]}"
    cargo check --profile quick "${packages[@]}"
    ;;
  verify)
    # The merged crates are checked first, so this stage names every crate the
    # merge brought - `vedit-speech` included, which the handwritten list had
    # been missing since it landed.
    echo "orch-gate: verify covers: ${names[*]}"
    cargo check --profile quick "${packages[@]}"
    if has_package vedit-templates; then
      cargo test --profile quick -p concat-host --test templates_bundled_fonts
    else
      echo "orch-gate: no template test in this merge; the merged crates above were checked instead"
    fi
    if [[ "${2:-}" == "--with-concat" ]]; then
      echo "orch-gate: the window's own tests were asked for; this is the 40 minute build"
      cargo test --profile quick -p concat --lib
    else
      echo "orch-gate: the window's tests were not run; pass --with-concat when a merge touches src/crates/concat"
    fi
    ;;
  check)
    # Types only, no codegen and no test binaries: what a fixer runs in its own
    # worktree when the question is "did I break the merge".
    echo "orch-gate: check covers: ${names[*]}"
    cargo check --profile quick "${packages[@]}"
    ;;
  test)
    # The merged crates' own tests. `concat` is not among them on purpose: its
    # test binary links Slint, Skia, wgpu and whisper, which on the 16 GB Mac
    # measured 38-49 minutes at 8% CPU and, because it holds cargo's artifact
    # lock, parks every other build behind it. A UI-level run is asked for
    # explicitly with `verify --with-concat`, in the main checkout, in the
    # background.
    echo "orch-gate: test covers: ${names[*]}"
    cargo check --profile quick "${packages[@]}"
    cargo test --profile quick "${packages[@]}" --lib
    ;;
  *)
    echo "usage: $0 build|typecheck|check|test|verify [--with-concat]" >&2
    exit 2
    ;;
esac
