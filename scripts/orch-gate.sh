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
# Usage: scripts/orch-gate.sh build|typecheck|verify

set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=../.cargo-env.sh
source .cargo-env.sh
cd src

# Keep peak memory inside the machine: the default job count runs ten rustc
# processes over the heavy crates at once and pushes the box into swap.
export CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS="${ORCH_CARGO_JOBS:-4}"

has_package() {
  cargo metadata --no-deps --format-version 1 2>/dev/null | tr ',' '\n' | grep -qxF "\"name\":\"$1\""
}

packages=()
for name in concat-host concat-speech vedit-templates vedit-editorial vedit-audio; do
  if has_package "$name"; then
    packages+=(-p "$name")
  fi
done

case "${1:-}" in
  build)
    # No codegen: this is the "did the merge break the tree" gate, not a release.
    cargo check --profile quick -p concat
    ;;
  typecheck)
    cargo check --profile quick "${packages[@]}"
    ;;
  verify)
    if has_package vedit-templates; then
      cargo test --profile quick -p concat-host --test templates_bundled_fonts
    else
      echo "orch-gate: no template test in this merge; checking the merged crates instead"
      cargo check --profile quick "${packages[@]}"
    fi
    ;;
  *)
    echo "usage: $0 build|typecheck|verify" >&2
    exit 2
    ;;
esac
