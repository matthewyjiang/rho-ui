# shellcheck shell=sh
# Installs the guest pack of a rho-ui release into a rho home: `here.rs` in
# POSIX sh. rho-ui runs it on a machine it reaches over ssh or through
# `rho-ui serve`, with four arguments:
# $1: the rho home. $2: the release's version, or empty for the newest.
# $3 and $4: the seconds connecting may take, and a download may stand still.
# It then says how it went last on stdout, for `outcome` in guest_pack.rs.
#
# The docs site serves this same file for a person to run, with none:
#
#   curl -fsSL https://matthewyjiang.github.io/rho-ui/install-guest.sh | sh
#
# RHO_HOME is the rho home (~/.rho), and RHO_UI_VERSION=0.30.0 installs that
# release's instead of the newest. It then ends with a line for them, and
# exits with 1 if it failed. install.ps1 does the same on Windows.

# In a function that the last line calls, so a script cut off on its way
# here runs nothing.
guest_pack() {
  person=
  if [ $# -eq 0 ]; then
    person=yes
    version=${RHO_UI_VERSION:-latest}
    [ "$version" != latest ] || version=
    # The seconds are CONNECT_SECS and STALL_SECS in guest_pack.rs.
    set -- "${RHO_HOME:-$HOME/.rho}" "${version#v}" 15 60
  fi
  version=$2 connect=$3 stall=$4
  guest=$1/guest
  pack=rho-ui-guest-v1.zip
  record=rho-ui-guest-v1.release
  releases=https://github.com/matthewyjiang/rho-ui/releases
  stage=
  umask 077
  trap '[ -z "$stage" ] || rm -rf "$stage"' EXIT
  trap 'exit 1' HUP INT PIPE TERM

  finish() {
    if [ -z "$person" ]; then
      printf '\nrho-ui-guest-pack\n%s\n%s' "$1" "$2"
      exit 0
    fi
    case $1 in
      installed)
        echo "Installed the guest page of Rho UI $version: $guest/$pack"
        exit 0
        ;;
      no-curl) why="this needs curl" ;;
      no-hash) why="this needs sha256sum or shasum" ;;
      unreleased) why="there is none for Rho UI $2. The first is 0.25.0's" ;;
      mismatch) why="the download doesn't match its checksum" ;;
      *) why=$2 ;;
    esac
    echo "error: the guest page wasn't installed: $why" >&2
    exit 1
  }
  must() {
    why=$("$@" 2>&1) || finish folder "$why"
  }
  fetch() {
    curl -q -fsS --proto '=https' --connect-timeout "$connect" \
      --speed-limit 1 --speed-time "$stall" "$@" 2>"$stage/why"
  }
  get() {
    code=$(fetch -L -w '%{http_code}' -o "$stage/$1" "$releases/download/v$version/$1") && return
    [ "$code" = 404 ] && finish unreleased "$version"
    finish download "$(cat "$stage/why")"
  }

  command -v curl >/dev/null 2>&1 || finish no-curl
  if command -v sha256sum >/dev/null 2>&1; then
    digest() { sha256sum; }
  elif command -v shasum >/dev/null 2>&1; then
    digest() { shasum -a 256; }
  else
    finish no-hash
  fi

  # The daemon makes its rho home, for its user alone. rho-ui asks it which one.
  if [ -n "$person" ]; then
    [ -d "$1" ] ||
      finish folder "there is no $1. Run this on the machine that runs the session, as the user who runs Rho there, with RHO_HOME set if Rho has it set"
    # As with sudo: the daemon couldn't read what another user installs.
    [ -n "$(find -H "$1" -prune -user "$(id -u)")" ] ||
      finish folder "$1 belongs to another user. Run this as the user who runs Rho"
  fi
  must mkdir -p "$guest"
  must chmod 700 "$guest"
  # What a killed download left. One under way writes to its folder.
  for old in "$guest"/.rho-ui-*; do
    recent=$(find "$old" -mmin -60 2>/dev/null) && [ -z "$recent" ] && rm -rf "$old"
  done
  must mktemp -d "$guest/.rho-ui-XXXXXXXX"
  stage=$why

  if [ -z "$version" ]; then
    page=$(fetch -o /dev/null -w '%{redirect_url}' "$releases/latest") ||
      finish download "$(cat "$stage/why")"
    version=${page##*/tag/v}
    case $version in
      "$page" | '' | *[!0-9A-Za-z.+-]*) finish download "GitHub named no release" ;;
    esac
  fi

  [ -z "$person" ] || echo "Downloading the guest page of Rho UI $version..."
  get SHA256SUMS
  sum=$(awk -v pack="$pack" '$2 == pack { n++; sum = $1 } END { if (n == 1) print sum }' "$stage/SHA256SUMS")
  [ -n "$sum" ] || finish unreleased "$version"
  get "$pack"
  got=$(digest <"$stage/$pack")
  [ "${got%% *}" = "$sum" ] || finish mismatch

  # From here it takes no time, so a Ctrl+C waits for it.
  trap '' HUP INT PIPE TERM
  # Without a record between the two, a kill there downloads the pack again.
  # Two releases installing in the same instant can swap records: accepted, as
  # either pack works.
  printf '%s\n' "$version" >"$stage/$record" || finish folder "couldn't write $stage/$record"
  must rm -f "$guest/$record"
  must mv -f "$stage/$pack" "$guest/$pack"
  must mv -f "$stage/$record" "$guest/$record"
  finish installed
}

guest_pack "$@"
