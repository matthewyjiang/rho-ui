#!/bin/sh
# Copy rho's shared docs theme (docs/src/theme/) into this repo, byte for byte,
# and record the rho commit in docs/src/theme/SOURCE.md.
#
# Usage: docs/sync-theme.sh [rho-ref]
#   rho-ref  a branch, tag or full commit sha of rho (default: main)
# Set RHO_REPO to fetch from a rho checkout instead of GitHub, for example
# RHO_REPO=../rho docs/sync-theme.sh origin/main.
set -eu

ref=${1:-main}
repo=${RHO_REPO:-https://github.com/matthewyjiang/rho.git}
# git runs in the temp repo below, so a local path must be absolute.
if [ -d "$repo" ]; then repo=$(cd "$repo" && pwd); fi
theme=$(cd "$(dirname "$0")" && pwd)/src/theme

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

git init -q "$tmp/rho"
git -C "$tmp/rho" fetch -q --depth 1 "$repo" "$ref"
sha=$(git -C "$tmp/rho" rev-parse FETCH_HEAD)
git -C "$tmp/rho" archive -o "$tmp/theme.tar" FETCH_HEAD docs/src/theme
mkdir "$tmp/out"
tar -x -C "$tmp/out" -f "$tmp/theme.tar"

rm -rf "$theme"
mv "$tmp/out/docs/src/theme" "$theme"
cat > "$theme/SOURCE.md" <<EOF
# Shared theme

This folder is a byte-for-byte copy of rho's \`docs/src/theme/\` at
[matthewyjiang/rho@${sha}](https://github.com/matthewyjiang/rho/tree/${sha}/docs/src/theme).
Both docs sites share it. Don't edit it here: change it in rho, then copy it
again from the root of this repo with \`docs/sync-theme.sh [rho-ref]\`.
EOF
echo "docs/src/theme now matches rho ${sha}"
echo "If rho's docs/astro.config.mjs (customCss, components, expressiveCode) or"
echo "package.json changed with the theme, make the same change here."
