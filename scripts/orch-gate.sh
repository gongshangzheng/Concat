#!/usr/bin/env bash
# The build, typecheck and verify commands `orch integrate` runs after a merge.
#
# Each task lands on its own branch, so a stage can only ask for crates that
# branch actually brought: `vedit-templates` and its test arrive with the
# template task, and a merge of any other task must not name them. The script
# asks the workspace what it has instead of assuming the whole change is in.
#
# Usage: scripts/orch-gate.sh build|typecheck|verify

set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=../.cargo-env.sh
source .cargo-env.sh
cd src

has_package() {
  cargo metadata --no-deps --format-version 1 2>/dev/null | tr ',' '\n' | grep -qx "\\"name\\":\\"$1\\""
}

packages=()
for name in concat-host vedit-templates; do
  if has_package "$name"; then packages+=(-p "$name"); fi
done

case "${1:-}" in
  build)
    cargo build --profile quick -p concat
    ;;
  typecheck)
    cargo check --profile quick "${packages[@]}"
    ;;
  verify)
    if has_package vedit-templates; then
      cargo test --profile quick -p concat-host --test templates_bundled_fonts
    else
      echo "orch-gate: no template test in this merge; checking concat-host instead"
      cargo check --profile quick -p concat-host
    fi
    ;;
  *)
    echo "usage: $0 build|typecheck|verify" >&2
    exit 2
    ;;
esac
