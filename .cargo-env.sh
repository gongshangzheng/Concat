# Concat fork build environment (see design.org D8)
export RUSTUP_HOME=/Volumes/LEGION_PSSD/toolchain/rustup
export CARGO_HOME=/Volumes/LEGION_PSSD/toolchain/cargo
export PATH="$CARGO_HOME/bin:$PATH"
unset CARGO_TARGET_DIR
# Prebuilt Skia for this target, mirrored locally: the release download resets
# mid-transfer on this network, and the source fallback needs googlesource.
export SKIA_BINARIES_URL="file:///Volumes/LEGION_PSSD/toolchain/mirror/skia/{tag}/skia-binaries-{key}.tar.gz"
