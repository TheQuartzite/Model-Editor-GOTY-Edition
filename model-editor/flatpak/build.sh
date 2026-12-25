#!/bin/sh
# Build and install Modular Creation Engine as a user Flatpak.
# Needs flatpak-builder (on Bazzite: `flatpak install flathub org.flatpak.Builder`
# then use `flatpak run org.flatpak.Builder` in place of `flatpak-builder`).
set -eu
cd "$(dirname "$0")/.."
if command -v flatpak-builder >/dev/null 2>&1; then
  BUILDER="flatpak-builder"
else
  BUILDER="flatpak run org.flatpak.Builder"
fi
flatpak --user remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
$BUILDER --user --install --force-clean --install-deps-from=flathub \
  .flatpak-build flatpak/io.github.thequartzite.TF3ModelEditor.yml
echo "Installed. Start it from your app menu, or: flatpak run io.github.thequartzite.TF3ModelEditor"
