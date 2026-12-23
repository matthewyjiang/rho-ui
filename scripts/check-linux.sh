#!/usr/bin/env bash
# Checks that the Linux rho-ui at $1 runs on the oldest glibc the docs name
# (docs/guide/requirements.md) and on Amazon Linux 2023, which stays on glibc
# 2.34. release.yml runs it before it packages the build.
set -euo pipefail

LIMIT=2.28
# amazonlinux:2023, on Docker Hub.
IMAGE="amazonlinux:2023@sha256:420626b3a88df1e5f87b9edb925aabe5ba35d1637b7ada340221f84895b61586"

program="$(realpath "$1")"

# The loader refuses a program that names a glibc version it lacks. One such
# as GLIBC_ABI_DT_RELR, which has no number, sorts above them all, and so
# fails too: it came with 2.36.
versions="$(objdump -p "$program" | grep -oE '\bGLIBC_[A-Za-z0-9_.]+' | sort -uV)"
highest="$(tail -n 1 <<< "$versions")"
above="$(printf '%s\n' "GLIBC_$LIMIT" "$versions" | sort -uV |
  awk -v limit="GLIBC_$LIMIT" 'past; $0 == limit { past = 1 }')"
if [ -n "$above" ]; then
  echo "::error::rho-ui needs $highest, above the limit, GLIBC_$LIMIT (scripts/check-linux.sh), for the symbols below"
  while read -r version; do
    echo "$version:"
    objdump -T "$program" | awk -v version="($version)" 'index($0, version) { print "  " $NF }'
  done <<< "$above"
  exit 1
fi
echo "rho-ui needs $highest; the limit is GLIBC_$LIMIT"

# With the libraries, and the command, docs/guide/browser.md names. No daemon
# runs there: the page is served without one.
# shellcheck disable=SC2016 # the container's shell expands it
timeout 10m docker run --rm --init --volume "$program:/usr/local/bin/rho-ui:ro" "$IMAGE" bash -euc '
  dnf install -y -q --setopt=timeout=30 --setopt=retries=3 libxcb libxkbcommon libxkbcommon-x11
  rho-ui serve > /tmp/serve.log 2>&1 &
  # It listens within about a second; curl tries again until then.
  if ! page="$(curl -fsS --compressed --max-time 10 --retry 30 --retry-delay 1 --retry-max-time 60 --retry-connrefused http://127.0.0.1:8765/)" ||
    [[ "$page" != *"<title>"* ]]; then
    echo "::error::rho-ui serve did not serve its page on Amazon Linux 2023"
    cat /tmp/serve.log
    exit 1
  fi
  echo "rho-ui serve served its page on Amazon Linux 2023"
'
