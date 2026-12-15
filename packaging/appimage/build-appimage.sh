#!/bin/sh
# Build an x86_64 AppImage of one app in this repo.
#
#   packaging/appimage/build-appimage.sh malen
#   packaging/appimage/build-appimage.sh model-editor
#
# Output lands in dist/ at the repo root. Needs: cargo, mksquashfs
# (squashfs-tools), curl. It packs the release binary with the official
# AppImage type 2 runtime directly, so no appimagetool or FUSE is needed to
# build. Graphics, Wayland and X11 libraries come from the host system at run
# time (any desktop distro, including Bazzite, has them).
set -eu

APP="${1:?usage: $0 malen|model-editor}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
HERE="$ROOT/packaging/appimage"
DIST="$ROOT/dist"
RUNTIME_URL="https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64"
RUNTIME="${APPIMAGE_RUNTIME:-$HERE/.cache/runtime-x86_64}"

case "$APP" in
  malen)
    SRC="$ROOT/malen"
    APP_ID="io.github.thequartzite.Malen"
    NAME="Malen.org"
    MAIN_BIN="malen"
    BINS="malen"
    CARGO_ARGS=""
    PNG_DIR=""
    ;;
  model-editor)
    SRC="$ROOT/model-editor"
    APP_ID="io.github.thequartzite.TF3ModelEditor"
    NAME="TF3-Model-Editor"
    MAIN_BIN="tf3-model-editor"
    BINS="tf3-model-editor tf3me"
    CARGO_ARGS="-p tf3-model-editor -p tf3me"
    PNG_DIR="$SRC/crates/editor/assets/icon"
    ;;
  *)
    echo "unknown app: $APP (expected malen or model-editor)" >&2
    exit 1
    ;;
esac

VERSION="$(cd "$SRC" && cargo metadata --no-deps --format-version 1 \
  | sed -n 's/.*"name":"'"$MAIN_BIN"'","version":"\([^"]*\)".*/\1/p' | head -n1)"
VERSION="${VERSION:-dev}"

echo "==> Building $APP $VERSION (release)"
# shellcheck disable=SC2086
(cd "$SRC" && cargo build --release --locked $CARGO_ARGS)

if [ ! -s "$RUNTIME" ]; then
  echo "==> Downloading AppImage runtime"
  mkdir -p "$(dirname "$RUNTIME")"
  curl -sSfL -o "$RUNTIME" "$RUNTIME_URL"
fi

APPDIR="$(mktemp -d)/$APP.AppDir"
trap 'rm -rf "$(dirname "$APPDIR")"' EXIT
mkdir -p "$APPDIR/usr/bin" \
  "$APPDIR/usr/share/applications" \
  "$APPDIR/usr/share/metainfo" \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps"

for b in $BINS; do
  install -m755 "$SRC/target/release/$b" "$APPDIR/usr/bin/$b"
done
install -m644 "$SRC/flatpak/$APP_ID.desktop" "$APPDIR/usr/share/applications/$APP_ID.desktop"
install -m644 "$SRC/flatpak/$APP_ID.metainfo.xml" "$APPDIR/usr/share/metainfo/$APP_ID.appdata.xml"
install -m644 "$SRC/flatpak/$APP_ID.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/$APP_ID.svg"
# PNG sizes too, for launchers and taskbars that skip SVG icons.
if [ -n "$PNG_DIR" ]; then
  for s in 48 64 128 256; do
    install -Dm644 "$PNG_DIR/icon-$s.png" \
      "$APPDIR/usr/share/icons/hicolor/${s}x${s}/apps/$APP_ID.png"
  done
fi
# AppImage convention: desktop file and icon at the AppDir root too.
cp "$APPDIR/usr/share/applications/$APP_ID.desktop" "$APPDIR/$APP_ID.desktop"
cp "$SRC/flatpak/$APP_ID.svg" "$APPDIR/$APP_ID.svg"
ln -s "$APP_ID.svg" "$APPDIR/.DirIcon"
sed "s/@MAIN_BIN@/$MAIN_BIN/" "$HERE/AppRun.in" > "$APPDIR/AppRun"
chmod 755 "$APPDIR/AppRun"

mkdir -p "$DIST"
OUT="$DIST/$NAME-$VERSION-x86_64.AppImage"
SQUASH="$(dirname "$APPDIR")/fs.squashfs"
echo "==> Packing $OUT"
mksquashfs "$APPDIR" "$SQUASH" -root-owned -noappend -comp zstd -Xcompression-level 19 -quiet
cat "$RUNTIME" "$SQUASH" > "$OUT"
chmod 755 "$OUT"
echo "==> Done: $OUT"
