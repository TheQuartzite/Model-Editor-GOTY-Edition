#!/usr/bin/env bash
# The model editor and Malen.org share one version number. Prints it, or fails if
# the two apps' Cargo.toml files differ.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)

version() { sed -n 's/^version = "\(.*\)"/\1/p' "$root/$1/Cargo.toml" | head -n1; }

editor=$(version model-editor) malen=$(version malen)
if [ -z "$editor" ] || [ "$editor" != "$malen" ]; then
    echo "Both apps must have the same version, but model-editor is '$editor' and malen is '$malen'." >&2
    echo "Set the higher one in both Cargo.toml files, and add notes to both CHANGELOG.md files." >&2
    exit 1
fi
echo "$editor"
