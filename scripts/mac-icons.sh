#!/bin/bash
# Run from the repo root before signing Rho.app. Keep the ICNS files for
# older systems and for Xcode versions that can't compile Icon Composer art.
set -euo pipefail
contents=$1
work=$(mktemp -d)
resources="$contents/Resources"
art="$work/Rho.icon/Assets"
mkdir -p "$resources" "$art" "$work/compiled"
cp assets/Rho.icon/icon.json "$work/Rho.icon/"

for variant in Peach Starlight; do
  suffix=''
  if [[ $variant == Starlight ]]; then suffix=-dark; fi
  icons="$work/$variant.iconset"
  mkdir -p "$icons"
  for size in 16 32 128 256 512; do
    source="assets/icon$suffix.svg"
    if [[ $size == 16 ]]; then source="assets/icon-small$suffix.svg"; fi
    sips -s format png -z "$size" "$size" "$source" --out "$icons/icon_${size}x${size}.png"
    sips -s format png -z "$((size * 2))" "$((size * 2))" "assets/icon$suffix.svg" --out "$icons/icon_${size}x${size}@2x.png"
  done
  iconutil -c icns -o "$resources/rho-ui$suffix.icns" "$icons"
  cp "$icons/icon_512x512@2x.png" "$art/$variant.png"
done

# Compile separately so actool can't overwrite the fallback. Only advertise
# an asset catalog when the build actually produced one.
if xcrun actool "$work/Rho.icon" --compile "$work/compiled" --app-icon Rho \
    --platform macosx --target-device mac --minimum-deployment-target 15.0 \
    --output-partial-info-plist "$work/icons.plist" --errors --warnings &&
    [[ -s $work/compiled/Assets.car ]]; then
  cp "$work/compiled/Assets.car" "$resources/"
  plutil -insert CFBundleIconName -string Rho "$contents/Info.plist"
else
  echo '::warning::Could not compile the adaptive icon. Rho.app will use the Peach ICNS.' >&2
fi
