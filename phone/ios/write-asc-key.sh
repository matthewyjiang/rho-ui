#!/usr/bin/env bash
# Writes the App Store Connect API key in ASC_KEY_P8, the .p8 file's text or
# its base64, to a file only the runner's user reads, and points the job's
# later steps at it through ASC_KEY_PATH (.github/workflows/testflight.yml).
# Never prints the key.
set -euo pipefail

key=${RUNNER_TEMP:?}/AuthKey.p8
umask 077
if [[ $ASC_KEY_P8 == *"PRIVATE KEY"* ]]; then
  printf '%s\n' "$ASC_KEY_P8" > "$key"
else
  printf '%s' "$ASC_KEY_P8" | base64 --decode > "$key" 2>/dev/null || true
fi
grep -q -- '-----BEGIN PRIVATE KEY-----' "$key" ||
  { rm -f "$key"; echo "::error::ASC_KEY_P8 is neither a .p8 file's text nor its base64"; exit 1; }
echo "ASC_KEY_PATH=$key" >> "${GITHUB_ENV:?}"
