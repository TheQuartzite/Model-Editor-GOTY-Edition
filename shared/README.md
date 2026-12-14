# Shared code

Small crates used by both apps.

- `update-check`: asks this repo's GitHub releases whether a newer build of
  the running app is out. Powers Help → Check for updates and the "new version"
  banner. Releases are tagged `model-editor-vX.Y.Z` and `malen-vX.Y.Z`; see
  `.github/workflows/appimage.yml`. Set `TPF3_NO_UPDATE_CHECK=1` to stop the
  quiet check at launch.
