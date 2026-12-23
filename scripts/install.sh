#!/usr/bin/env sh
# Installs rho-ui from a GitHub release, on Linux (x86_64) or macOS (Apple
# silicon). The docs site serves it, so this installs the latest release:
#
#   curl -fsSL https://matthewyjiang.github.io/rho-ui/install.sh | sh
#
# RHO_UI_VERSION=0.1.0 installs that release instead. On Linux it puts
# rho-ui in RHO_UI_INSTALL_DIR (~/.local/bin) and adds it to the app menu. On
# macOS it puts Rho.app in RHO_UI_APP_DIR (/Applications, or ~/Applications
# when that isn't writable) and links rho-ui into RHO_UI_INSTALL_DIR.
# Running it again updates rho-ui in place.
set -eu

REPO="matthewyjiang/rho-ui"
VERSION="${RHO_UI_VERSION:-latest}"
INSTALL_DIR="${RHO_UI_INSTALL_DIR:-$HOME/.local/bin}"
FROM_SOURCE="https://matthewyjiang.github.io/rho-ui/guide/install#from-source"

fail() {
  echo "error: $*" >&2
  exit 1
}

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || fail "required command not found: $1"
}

# Sets `target` and `asset`: this machine's names in the release, as
# release.yml builds them.
platform() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$arch" in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
  esac
  # A shell under Rosetta on Apple silicon says x86_64; the arm64 build runs
  # natively there. Intel Macs lack this sysctl.
  if [ "$os-$arch" = Darwin-x86_64 ] &&
    [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then
    arch=aarch64
  fi
  case "$os-$arch" in
    Linux-x86_64) target=x86_64-linux asset=rho-ui-x86_64-linux.tar.gz ;;
    Darwin-aarch64) target=aarch64-macos asset=rho-ui-aarch64-macos.zip ;;
    *) fail "no rho-ui build for $os on $arch; build it from source: $FROM_SOURCE" ;;
  esac
}

# Where the release's files are: the latest release, or RHO_UI_VERSION's.
release_url() {
  case "$VERSION" in
    latest) echo "https://github.com/$REPO/releases/latest/download" ;;
    v*) echo "https://github.com/$REPO/releases/download/$VERSION" ;;
    *) echo "https://github.com/$REPO/releases/download/v$VERSION" ;;
  esac
}

# Prints the checksum SHA256SUMS (on stdin) lists for the file $1.
listed_sha256() {
  while read -r sum name; do
    if [ "$name" = "$1" ]; then
      echo "$sum"
      return
    fi
  done
}

# Says how to install the desktop's libraries, which rho-ui needs to start and
# a Linux server often lacks, as docs/guide/browser.md does.
missing_libraries() {
  if command -v dnf >/dev/null 2>&1; then
    install="sudo dnf install libxcb libxkbcommon libxkbcommon-x11"
  elif command -v apt >/dev/null 2>&1; then
    install="sudo apt install libxcb1 libxkbcommon0 libxkbcommon-x11-0"
  else
    echo "rho-ui needs libxcb, libxkbcommon and libxkbcommon-x11: install them, then run this again"
    return
  fi
  echo "rho-ui needs libraries this system lacks. Install them, then run this again:"
  echo "  $install"
}

# Checks that the rho-ui at $1 runs here before it replaces anything, so a
# Linux older than the build's glibc keeps the rho-ui it had. `--help`
# exits with 2 before any window opens (main.rs).
check_runs() {
  status=0
  output="$("$1" --help 2>&1)" || status=$?
  if [ "$status" -ne 2 ]; then
    echo "$output" >&2
    case "$output" in
      *"loading shared libraries: libxcb"* | *"loading shared libraries: libxkbcommon"*)
        missing_libraries >&2
        ;;
    esac
    echo "error: this rho-ui build doesn't run here (above), so nothing was installed" >&2
    return 1
  fi
}

if command -v curl >/dev/null 2>&1; then
  download() { curl --fail --location --proto '=https' --tlsv1.2 --silent --show-error "$1" --output "$2"; }
elif command -v wget >/dev/null 2>&1; then
  download() { wget -q "$1" -O "$2"; }
else
  fail "required command not found: curl or wget"
fi
need_cmd uname
need_cmd mktemp

platform
url="$(release_url)"
tmp="$(mktemp -d)"
# The new rho-ui, beside the one it replaces until it's whole: under a name
# of its own, so two installs at once never write the same file.
staged=""
# A folder that only one install at a time has, while it swaps Rho.app.
turn=""

# Leaves nothing behind but one whole rho-ui, however the script ends.
clean_up() {
  # A second Ctrl-C must not stop the old app from going back.
  trap '' HUP INT PIPE TERM
  # The app the new one was about to replace goes back, unless the new one
  # took its place: if that is gone, an install that didn't wait for its
  # turn is replacing it.
  if [ -n "$staged" ] && [ -d "$staged/old.app" ] && [ -d "$staged/Rho.app" ] &&
    [ ! -e "$apps/Rho.app" ]; then
    mv "$staged/old.app" "$apps/Rho.app" || {
      echo "error: Rho.app is in $staged/old.app: move it back to $apps/Rho.app" >&2
      staged=""
    }
  fi
  # Only now may another install move its own app.
  if [ -n "$turn" ]; then
    rmdir "$turn" 2>/dev/null || true
  fi
  rm -rf "$tmp" ${staged:+"$staged"}
}
trap clean_up EXIT
# A trap that doesn't exit would let the script go on.
trap 'exit 129' HUP
trap 'exit 130' INT
# As when the rho-ui that ran this quits, and nothing reads what it prints.
trap 'exit 141' PIPE
trap 'exit 143' TERM

# Waits for this install's turn to swap Rho.app: `mv` puts an app inside one
# that another install put there first. A swap takes milliseconds, so after
# 10 s it goes ahead: a killed install left its turn.
take_turn() {
  waits=100
  until mkdir "$apps/.Rho.app.turn" 2>/dev/null; do
    [ "$waits" -gt 0 ] || break
    [ "$waits" -lt 100 ] || echo "waiting up to 10 s for another install of Rho.app..."
    waits=$((waits - 1))
    sleep 0.1
  done
  turn="$apps/.Rho.app.turn"
}

echo "downloading $asset ($VERSION)..."
download "$url/$asset" "$tmp/$asset" ||
  fail "can't download $url/$asset: check that release $VERSION exists"
download "$url/SHA256SUMS" "$tmp/SHA256SUMS" ||
  fail "can't download $url/SHA256SUMS"
expected="$(listed_sha256 "$asset" < "$tmp/SHA256SUMS")"
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$tmp/$asset")"
else
  need_cmd shasum
  actual="$(shasum -a 256 "$tmp/$asset")"
fi
actual="${actual%% *}"
if [ -z "$expected" ] || [ "$actual" != "$expected" ]; then
  fail "$asset doesn't match its checksum in SHA256SUMS"
fi

mkdir -p "$INSTALL_DIR"
dir="$tmp/rho-ui-$target"
bin="$INSTALL_DIR/rho-ui"
case "$target" in
  *-linux)
    tar -xzf "$tmp/$asset" -C "$tmp"
    # Into a temporary name first, then renamed over the old one, so a
    # running rho-ui keeps its file. Checked there, not in $tmp, which may
    # be mounted noexec.
    staged="$(mktemp "$bin.new.XXXXXX")"
    cp "$dir/rho-ui" "$staged"
    chmod 0755 "$staged"
    check_runs "$staged" || exit 1
    mv -f "$staged" "$bin"

    # What an install that was killed left, once over a day old: one under
    # way is younger. Not +0, which on macOS means over a second.
    find "$INSTALL_DIR/" -maxdepth 1 -name 'rho-ui.new*' -mtime +1 -exec rm -f {} + || true

    # The app menu's entry. The menu doesn't get the shell's PATH, so it
    # names rho-ui by its full path.
    data="${XDG_DATA_HOME:-$HOME/.local/share}"
    mkdir -p "$data/applications" "$data/icons/hicolor/scalable/apps"
    sed "s|^Exec=rho-ui|Exec=$bin|" "$dir/rho-ui.desktop" > "$data/applications/rho-ui.desktop"
    icons="$data/icons/hicolor/scalable/apps"
    cp "$dir/icon.svg" "$icons/rho-ui.svg"
    # Older releases only have the default icon.
    if [ -f "$dir/icon-dark.svg" ]; then
      cp "$dir/icon-dark.svg" "$icons/rho-ui-dark.svg"
    fi
    ;;
  *-macos)
    if [ -n "${RHO_UI_APP_DIR:-}" ]; then
      apps="$RHO_UI_APP_DIR"
    elif [ -w /Applications ]; then
      apps=/Applications
    else
      apps="$HOME/Applications"
    fi
    # ditto keeps the bundle's signature intact. curl and wget mark no
    # download as quarantined, so Gatekeeper doesn't stop the first open.
    ditto -x -k "$tmp/$asset" "$tmp"
    check_runs "$dir/Rho.app/Contents/MacOS/rho-ui" || exit 1
    # Beside the old app first, so a failed move leaves the old one, which
    # then moves aside: clean_up puts it back if the new one doesn't follow.
    mkdir -p "$apps"
    staged="$(mktemp -d "$apps/.Rho.app.new.XXXXXX")"
    mv "$dir/Rho.app" "$staged/Rho.app"
    take_turn
    if [ -e "$apps/Rho.app" ]; then
      mv "$apps/Rho.app" "$staged/old.app"
    fi
    mv "$staged/Rho.app" "$apps/Rho.app"
    # Where an install that didn't wait for its turn, as an older script
    # doesn't, put its app there in between, mv moved this one into it.
    rm -rf "$apps/Rho.app/Rho.app"
    # What an install that was killed left, once over a day old: one under
    # way is younger. Not +0, which on macOS means over a second.
    find "$apps/" -maxdepth 1 -name '.Rho.app.new*' -mtime +1 -exec rm -rf {} + || true
    ln -sf "$apps/Rho.app/Contents/MacOS/rho-ui" "$bin"
    echo "Rho.app installed to $apps"
    ;;
esac

echo "rho-ui installed to $bin"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) echo "note: add $INSTALL_DIR to your PATH to run rho-ui from a terminal" ;;
esac
