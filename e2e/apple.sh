#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
root=$PWD
mode=${1:?usage: apple.sh mac|sim}
target_dir=${CARGO_TARGET_DIR:-$root/target}
tool=$target_dir/debug/nsh-native-deps
out=$root/out/apple-$mode
expect="scanner=42 codec=7"
id=dev.supernsh.nativedeps.e2e

fail() { echo "e2e: $*" >&2; exit 1; }
bounded() { perl -e 'alarm shift; exec @ARGV or die' 180 "$@"; }
prints() {
  local got
  got=$(bounded "$@" 2>&1) || fail "$* did not run: $got"
  grep -qx "$expect" <<<"$got" || fail "$* printed: $got"
}
cannot_load() {
  local got
  if got=$(bounded "$@" 2>&1); then fail "$* ran before embed"; fi
  grep -q 'Library not loaded' <<<"$got" || fail "$* failed otherwise: $got"
}
info() {
  cat >"$1" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>app</string>
<key>CFBundleIdentifier</key><string>$id</string>
<key>CFBundleName</key><string>App</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>1.0.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleSupportedPlatforms</key><array><string>$2</string></array>
<key>MinimumOSVersion</key><string>14.0</string>
<key>UIDeviceFamily</key><array><integer>1</integer></array>
</dict></plist>
PLIST
}
resources_are_in() {
  grep -qx table "$1/Codec.bundle/table.txt" || fail "$1 lacks the static framework's bundle"
  grep -q NSPrivacyAccessedAPICategoryUserDefaults "$1/PrivacyInfo.xcprivacy" || fail "$1 lacks the privacy manifest"
}

rm -rf "$out" && mkdir -p "$out"
./apple-libs.sh
cargo build --quiet --manifest-path ../Cargo.toml --target-dir "$target_dir" -p nsh-native-deps

case $mode in
  mac)
    cargo build --quiet -p app --target-dir "$target_dir"
    app=$out/App.app
    mkdir -p "$app/Contents/MacOS"
    cp "$target_dir/debug/app" "$app/Contents/MacOS/app"
    info "$app/Contents/Info.plist" MacOSX
    codesign --force --sign - "$app"
    arch=$(uname -m)
    [ "$arch" = arm64 ] && arch=aarch64
    update=$out/App-1.0.0-macos-$arch.tar.gz
    COPYFILE_DISABLE=1 tar -czf "$update" -C "$out" App.app
    productbuild --component "$app" /Applications "$out/App.pkg" >/dev/null
    cannot_load "$app/Contents/MacOS/app"

    "$tool" --manifest-path Cargo.toml list
    "$tool" --manifest-path Cargo.toml embed "$app"
    codesign --verify --deep --strict "$app"
    prints "$app/Contents/MacOS/app"
    resources_are_in "$app/Contents/Resources"

    mkdir "$out/update" && tar -xzf "$update" -C "$out/update"
    codesign --verify --deep --strict "$out/update/App.app"
    prints "$out/update/App.app/Contents/MacOS/app"

    pkgutil --expand-full "$out/App.pkg" "$out/pkg"
    installed=$(find "$out/pkg" -type d -name App.app | head -1)
    [ -n "$installed" ] || fail "the .pkg holds no App.app"
    codesign --verify --deep --strict "$installed"
    prints "$installed/Contents/MacOS/app"

    "$tool" --manifest-path Cargo.toml embed "$app"
    codesign --verify --deep --strict "$app"
    prints "$app/Contents/MacOS/app"

    got=$(eval "$("$tool" --manifest-path Cargo.toml env)" && "$target_dir/debug/app" 2>&1) || fail "env: $got"
    [ "$got" = "$expect" ] || fail "env: $got"

    cargo build --quiet -p app --target-dir "$target_dir" --target aarch64-apple-ios
    mkdir -p "$out/Payload/App.app"
    cp "$target_dir/aarch64-apple-ios/debug/app" "$out/Payload/App.app/app"
    info "$out/Payload/App.app/Info.plist" iPhoneOS
    codesign --force --sign - "$out/Payload/App.app"
    ditto -c -k --norsrc --keepParent "$out/Payload" "$out/App.ipa"
    "$tool" --manifest-path Cargo.toml embed "$out/App.ipa" --sign -
    mkdir "$out/ipa" && ditto -x -k "$out/App.ipa" "$out/ipa"
    codesign --verify --deep --strict "$out/ipa/Payload/App.app"
    [ -f "$out/ipa/Payload/App.app/Frameworks/Scanner.framework/Scanner" ] || fail "the .ipa lacks the framework"
    resources_are_in "$out/ipa/Payload/App.app"
    ;;
  sim)
    udid=${SIM_UDID:-$(xcrun simctl list devices available | grep -E '^ +iPhone' | head -1 | grep -oE '[0-9A-F-]{36}')}
    xcrun simctl bootstatus "$udid" -b >/dev/null
    trap 'xcrun simctl uninstall "$udid" "$id" >/dev/null 2>&1 || true' EXIT
    cargo build --quiet -p app --target-dir "$target_dir" --target aarch64-apple-ios-sim
    built=$target_dir/aarch64-apple-ios-sim/debug/app
    app=$out/App.app
    mkdir -p "$app"
    cp "$built" "$app/app"
    info "$app/Info.plist" iPhoneSimulator
    codesign --force --sign - "$app"
    cannot_load xcrun simctl spawn "$udid" "$app/app"

    "$tool" --manifest-path Cargo.toml embed "$app"
    codesign --verify --deep --strict "$app"
    resources_are_in "$app"
    prints xcrun simctl spawn "$udid" "$app/app"
    xcrun simctl install "$udid" "$app"
    prints xcrun simctl launch --console --terminate-running-process "$udid" "$id"

    ( eval "$("$tool" --manifest-path Cargo.toml env --target aarch64-apple-ios-sim)"
      prints xcrun simctl spawn "$udid" "$built" )
    ;;
  *) fail "usage: apple.sh mac|sim" ;;
esac
echo "e2e $mode: ok"
