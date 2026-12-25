#!/usr/bin/env bash
# Adds copies of Modular Creation Engine's release files under its earlier names, so
# that copies from before each renaming still find their update.
#
#   packaging/old-names.sh 7.1.0 dist
#
# Up to 0.5.36 the app looks for TF3-Model-Editor-*, up to 7.0.4 for
# TPF3-Model-Editor-*. Don't drop a name while copies that old may be in use.
set -euo pipefail
version=$1
cd "$2"
new=Modular-Creation-Engine
for old in TPF3-Model-Editor TF3-Model-Editor; do
    image="$old-$version-x86_64.AppImage"
    cp "$new-$version-x86_64.AppImage" "$image"
    zsyncmake -u "$image" -o "$image.zsync" "$image"
    cp "$new.exe" "$old.exe"
done
