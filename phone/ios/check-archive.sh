#!/usr/bin/env bash
# Check both archives before export.
set -euo pipefail

archive=$1
build=$2
app="$archive/Products/$(/usr/libexec/PlistBuddy -c 'Print :ApplicationProperties:ApplicationPath' "$archive/Info.plist")"
failed=0
fail() {
  echo "::error::$1" >&2
  failed=1
}
info() { /usr/libexec/PlistBuddy -c "Print :$1" "$app/Info.plist" 2>/dev/null || echo "(missing)"; }
expect() {
  actual=$(info "$1")
  [ "$actual" = "$2" ] || fail "Info.plist $1 is $actual, not $2"
}

expect CFBundleVersion "$build"
expect ITSAppUsesNonExemptEncryption false
expect CFBundleIcons:CFBundlePrimaryIcon:CFBundleIconName AppIcon
assets=$(xcrun assetutil --info "$app/Assets.car") ||
  fail "the app has no readable Assets.car (was AppIcon.icon compiled?)"
grep -Eq '"PixelHeight" *: *1024' <<< "$assets" ||
  fail "Assets.car has no 1024 px app icon"
grep -Eq '"AssetType" *: *"IconImageStack"' <<< "$assets" ||
  fail "Assets.car has no layered app icon (AppIcon.icon)"


# The notification service extension is part of the archive's shape. It is
# intentionally small: unlike the app it must not link the Rust core, whose
# cost does not fit a service extension's memory limit.
extension="$app/PlugIns/RhoNotifications.appex"
if [ ! -d "$extension" ]; then
  fail "the app has no RhoNotifications.appex in PlugIns"
else
  ext_info() { /usr/libexec/PlistBuddy -c "Print :$1" "$extension/Info.plist" 2>/dev/null || echo "(missing)"; }
  [ "$(ext_info CFBundlePackageType)" = "XPC!" ] ||
    fail "RhoNotifications CFBundlePackageType is $(ext_info CFBundlePackageType), not XPC!"
  [ "$(ext_info NSExtension:NSExtensionPointIdentifier)" = "com.apple.usernotifications.service" ] ||
    fail "RhoNotifications has the wrong extension point: $(ext_info NSExtension:NSExtensionPointIdentifier)"
  case "$(ext_info CFBundleIdentifier)" in
    *.rho.notifications) ;;
    *) fail "RhoNotifications bundle id is $(ext_info CFBundleIdentifier)" ;;
  esac
  [ "$(ext_info CFBundleShortVersionString)" = "$(info CFBundleShortVersionString)" ] || fail "extension version mismatch"
  [ "$(ext_info CFBundleVersion)" = "$build" ] || fail "extension build mismatch"
  ext_binary="$extension/$(ext_info CFBundleExecutable)"
  if [ ! -f "$ext_binary" ]; then
    fail "RhoNotifications has no executable at $ext_binary"
  elif ext_symbols=$(nm "$ext_binary" 2>/dev/null); then
    grep -Eq 'rho_mobile_core|RhoMobileCoreFFI' <<< "$ext_symbols" &&
      fail "RhoNotifications links the Rust core"
  else
    fail "RhoNotifications symbols aren't readable"
  fi
fi

# Apple's required-reason APIs: each one the binary links (a C function, a
# Foundation constant, or an Objective-C selector it sends) needs its
# category in the privacy manifest, or App Store Connect flags the upload
# (ITMS-91053).
manifest="$app/PrivacyInfo.xcprivacy"
if [ -f "$manifest" ]; then
  binary="$app/$(info CFBundleExecutable)"
  [ -f "$binary" ] || { fail "the app has no executable at $binary"; exit 1; }
  symbols=$(nm -u "$binary")
  selectors=$(otool -v -s __TEXT __objc_methname "$binary" | awk '{ print $NF }')
  linked=$symbols$'\n'$selectors
  declared=$(plutil -convert json -o - "$manifest")
  needs() {
    status=0
    calls=$(grep -E "$2" <<< "$linked") || status=$?
    [ "$status" != 1 ] || return 0
    [ "$status" = 0 ] || { fail "bad pattern for $1: $2"; return 0; }
    calls=$(paste -sd, - <<< "$calls")
    grep -q "NSPrivacyAccessedAPICategory$1\"" <<< "$declared" ||
      fail "the app calls $calls, which its privacy manifest must declare under $1"
  }
  needs FileTimestamp '^_(stat|fstat|fstatat|lstat|getattrlist|getattrlistbulk|fgetattrlist|getattrlistat|NSFile(Creation|Modification)Date|NSURL(Creation|ContentModification|ContentAccess|AttributeModification)DateKey)$'
  needs SystemBootTime '^(_mach_absolute_time|systemUptime)$'
  needs DiskSpace '^_(statfs|statvfs|fstatfs|fstatvfs|NSFileSystem(Free)?Size|NSURLVolume(AvailableCapacity[A-Za-z]*|TotalCapacity)Key)$'
  needs ActiveKeyboards '^activeInputModes$'
  needs UserDefaults 'NSUserDefaults|10Foundation12UserDefaults'
else
  fail "the app has no privacy manifest"
fi

[ "$failed" = 0 ] || exit 1
echo "bundle-id=$(info CFBundleIdentifier)"
echo "version=$(info CFBundleShortVersionString)"
echo "build=$(info CFBundleVersion)"
