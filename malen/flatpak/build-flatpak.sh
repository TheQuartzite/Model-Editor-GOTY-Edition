#!/bin/sh
# Build Malen.org as a Flatpak and install it for the current user.
# Run from anywhere; needs org.flatpak.Builder (see the manifest for the one-time setup).
set -e
cd "$(dirname "$0")"
flatpak run org.flatpak.Builder --user --install --force-clean --install-deps-from=flathub \
  build-dir io.github.thequartzite.Malen.yml
echo "Installed. Start it from your app menu, or: flatpak run io.github.thequartzite.Malen"
