#!/bin/sh
# Build the Windows .exe of one app in this repo. Run it on Windows, in Git
# Bash, with Rust's default (MSVC) toolchain.
#
#   packaging/windows/build-exe.sh malen
#   packaging/windows/build-exe.sh model-editor
#
# Output lands in dist/ at the repo root: one file that needs nothing
# installed. TPF3_RELEASE_EXE marks it as a build that may update itself (see
# shared/updater).
set -eu

APP="${1:?usage: $0 malen|model-editor}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
case "$APP" in
  # Keep NAME in step with shared/updater's file_name().
  malen) BIN="malen"; NAME="Malen.org" ;;
  model-editor) BIN="tpf3-model-editor"; NAME="Modular-Creation-Engine" ;;
  *) echo "unknown app: $APP (expected malen or model-editor)" >&2; exit 1 ;;
esac

# crt-static: no Visual C++ redistributable needed.
export TPF3_RELEASE_EXE=1 RUSTFLAGS="-C target-feature=+crt-static"
(cd "$ROOT/$APP" && cargo build --release --locked -p "$BIN")
mkdir -p "$ROOT/dist"
cp "$ROOT/$APP/target/release/$BIN.exe" "$ROOT/dist/$NAME.exe"
echo "==> Done: $ROOT/dist/$NAME.exe"
