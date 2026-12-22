# shellcheck shell=sh
# Installs the guest pack of a rho-ui release into a rho home, on a machine
# rho-ui reaches over ssh or through `rho-ui serve`: `here.rs` in POSIX sh.
# $1: the rho home. $2: the release's version, or empty for the newest.
# $3 and $4: the seconds connecting may take, and a download may stand still.
# Says how it went last on stdout, for `outcome` in guest_pack.rs.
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
  printf '\nrho-ui-guest-pack\n%s\n%s' "$1" "$2"
  exit 0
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

get SHA256SUMS
sum=$(awk -v pack="$pack" '$2 == pack { n++; sum = $1 } END { if (n == 1) print sum }' "$stage/SHA256SUMS")
[ -n "$sum" ] || finish unreleased "$version"
get "$pack"
got=$(digest <"$stage/$pack")
[ "${got%% *}" = "$sum" ] || finish mismatch

# Without a record between the two, a stop there downloads the pack again.
# Two releases installing in the same instant can swap records: harmless, as
# either pack works.
printf '%s\n' "$version" >"$stage/$record" || finish folder "couldn't write $stage/$record"
must rm -f "$guest/$record"
must mv -f "$stage/$pack" "$guest/$pack"
must mv -f "$stage/$record" "$guest/$record"
finish installed
