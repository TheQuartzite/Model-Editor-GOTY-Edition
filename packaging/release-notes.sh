#!/usr/bin/env bash
# Prints what an app's CHANGELOG.md says for a new release: the notes of its
# version and of every one before it, down to the last version released.
#
#   packaging/release-notes.sh model-editor 0.5.43 < tags
#
# `tags` are the release tags there are, one per line. Copies of the app read these
# notes from the release's page, so keep the lines as they are.
set -euo pipefail
app=$1 version=$2
root=$(cd "$(dirname "$0")/.." && pwd)

# The newest released version below this one.
last=$(
    { sed -n "s/^$app-v\([0-9.]*\)$/\1/p"; echo "$version"; } |
        sort -Vu | grep -Fx -B1 "$version" | head -n1
)
[ "$last" != "$version" ] || last=none

awk -v from="$version" -v to="$last" '
    /^## / { on = ($2 == from) || (on && $2 != to) ; if ($2 == to) exit }
    on
' "$root/$app/CHANGELOG.md"
