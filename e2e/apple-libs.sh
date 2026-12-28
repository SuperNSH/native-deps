#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
out=$PWD/sdk/vendor/apple
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rm -rf "$out" && mkdir -p "$out"

info() {
  cat >"$1" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>$2</string>
<key>CFBundleIdentifier</key><string>dev.supernsh.nativedeps.$2</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>MinimumOSVersion</key><string>14.0</string>
</dict></plist>
PLIST
}

resources() {
  mkdir -p "$1/Codec.bundle"
  echo table >"$1/Codec.bundle/table.txt"
  cat >"$1/PrivacyInfo.xcprivacy" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>NSPrivacyTracking</key><false/>
<key>NSPrivacyAccessedAPITypes</key><array><dict>
<key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategoryUserDefaults</string>
<key>NSPrivacyAccessedAPITypeReasons</key><array><string>CA92.1</string></array>
</dict></array>
</dict></plist>
PLIST
}

versioned() {
  mkdir -p "$1/Versions/A/Resources"
  ln -s A "$1/Versions/Current"
  ln -s "Versions/Current/$2" "$1/$2"
  ln -s Versions/Current/Resources "$1/Resources"
}

slice() {
  local name=$1 sdk=$2 layout=$3
  shift 3
  local scanner="$work/$name/Scanner.framework" codec="$work/$name/Codec.framework"
  local clang=(xcrun --sdk "$sdk" clang "$@")
  local binary install resource_dir codec_binary codec_resources
  if [ "$layout" = versioned ]; then
    versioned "$scanner" Scanner
    versioned "$codec" Codec
    binary="$scanner/Versions/A/Scanner"
    install=@rpath/Scanner.framework/Versions/A/Scanner
    resource_dir="$scanner/Versions/A/Resources"
    codec_binary="$codec/Versions/A/Codec"
    codec_resources="$codec/Versions/A/Resources"
  else
    mkdir -p "$scanner" "$codec"
    binary="$scanner/Scanner"
    install=@rpath/Scanner.framework/Scanner
    resource_dir=$scanner
    codec_binary="$codec/Codec"
    codec_resources=$codec
  fi
  "${clang[@]}" -dynamiclib -install_name "$install" -o "$binary" c/scanner.c
  "${clang[@]}" -c -o "$work/$name/codec.o" c/codec.c
  xcrun --sdk "$sdk" libtool -static -o "$codec_binary" "$work/$name/codec.o"
  info "$resource_dir/Info.plist" Scanner
  info "$codec_resources/Info.plist" Codec
  resources "$codec_resources"
}

slice macos macosx versioned -arch arm64 -arch x86_64 -mmacosx-version-min=11.0
slice simulator iphonesimulator shallow -arch arm64 -arch x86_64 -mios-simulator-version-min=14.0
slice device iphoneos shallow -arch arm64 -miphoneos-version-min=14.0

for name in Scanner Codec; do
  xcodebuild -create-xcframework \
    -framework "$work/macos/$name.framework" \
    -framework "$work/simulator/$name.framework" \
    -framework "$work/device/$name.framework" \
    -output "$out/$name.xcframework" >/dev/null
done
