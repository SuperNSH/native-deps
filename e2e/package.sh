#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
root=$PWD
os=${1:?usage: package.sh linux|windows|macos|ios-simulator}
target_dir=${CARGO_TARGET_DIR:-$root/target}
tool=$target_dir/debug/nsh-native-deps
[ "$os" != windows ] || tool=$tool.exe
work=$root/out/package-$os
out=$root/nsh/.nsh/out
name="Native Deps"
id=dev.supernsh.nativedeps
version=1.2.0
expect="scanner=42 codec=7"
original_path=$PATH

fail() { echo "e2e: $*" >&2; exit 1; }
# why: Perl sends a lone argument with spaces, such as "Native Deps.app", to the shell.
bounded() {
  if command -v timeout >/dev/null; then timeout 180 "$@"; else perl -e 'alarm shift; exec { $ARGV[0] } @ARGV or die "exec $ARGV[0]: $!\n"' 180 "$@"; fi
}
native() { if [ "$os" = windows ]; then cygpath -w "$1"; else echo "$1"; fi; }
runs() {
  rm -f "$work/result"
  E2E_OUT=$(native "$work/result") bounded "$@" >"$work/run.log" 2>&1 || { cat "$work/run.log"; fail "$1 did not run"; }
  [ "$(cat "$work/result")" = "$expect" ] || fail "$1 printed $(cat "$work/result")"
}
cannot_load() {
  local pattern=$1
  shift
  if E2E_OUT=$(native "$work/result") bounded "$@" >"$work/run.log" 2>&1; then fail "$1 ran before embed"; fi
  grep -q "$pattern" "$work/run.log" || { cat "$work/run.log"; fail "$1 failed otherwise"; }
}
resources_are_in() {
  grep -qx table "$1/Codec.bundle/table.txt" || fail "$1 lacks the static framework's bundle"
  grep -q NSPrivacyAccessedAPICategoryUserDefaults "$1/PrivacyInfo.xcprivacy" || fail "$1 lacks the privacy manifest"
}

rm -rf "$work" "$out" && mkdir -p "$work"
cargo build --quiet --manifest-path ../Cargo.toml --target-dir "$target_dir" -p nsh-native-deps

case $os in
  linux)
    ./libs.sh
    cd nsh
    eval "$("$tool" --manifest-path Cargo.toml env)"
    formats=${E2E_FORMATS-deb rpm appimage flatpak}
    nsh package . --target linux
    for format in $formats; do nsh package . --target linux --format "$format"; done
    unset LD_LIBRARY_PATH
    dir="$out/$name"
    arch=$(uname -m)
    cannot_load 'libscanner\.so' "$dir/NativeDeps"
    "$tool" embed "$dir"
    runs "$dir/NativeDeps"
    for archive in "$out/$name.tar.gz" "$out/Native-Deps-$version-linux-$arch.tar.gz"; do
      rm -rf "$work/tar" && mkdir "$work/tar"
      tar -xzf "$archive" -C "$work/tar"
      runs "$work/tar/$name/NativeDeps"
    done
    for format in $formats; do
      case $format in
        deb)
          sudo apt-get install -y "$(echo "$out"/native-deps_*.deb)"
          [ -z "$(dpkg --verify native-deps)" ] || fail "dpkg finds changed files"
          runs /usr/bin/NativeDeps
          sudo apt-get remove -y native-deps
          ;;
        rpm)
          rpm=$(echo "$out"/native-deps-*.rpm)
          rpm -K --nosignature "$rpm"
          sudo rpm -i --nodeps "$rpm"
          sudo rpm -V --nodeps native-deps
          runs /usr/bin/NativeDeps
          sudo rpm -e --nodeps native-deps
          ;;
        appimage)
          APPIMAGE_EXTRACT_AND_RUN=1 runs "$out/$name-$arch.AppImage"
          ;;
        flatpak)
          flatpak install --user -y --bundle "$out/$name.flatpak"
          find "${XDG_DATA_HOME:-$HOME/.local/share}/flatpak/app/$id" -name libscanner.so.1 | grep -q . || fail "the Flatpak lacks the library"
          flatpak uninstall --user -y $id
          ;;
      esac
    done
    ;;
  windows)
    ./libs.sh
    arch=x86_64
    export PATH="$root/sdk/vendor/$arch:$PATH"
    kit=$(ls -d "/c/Program Files (x86)/Windows Kits/10/bin/"10.*/x64 | sort -V | tail -1)
    export PATH="$kit:$PATH"
    cert=$(cygpath -w "$work/e2e.pfx")
    NSH_WINDOWS_CERT_PASSWORD=$(openssl rand -hex 16)
    export NSH_WINDOWS_CERT_PASSWORD
    powershell -NoProfile -Command "\$c = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=NativeDepsE2E' -CertStoreLocation Cert:\\CurrentUser\\My; \$p = ConvertTo-SecureString -String \$env:NSH_WINDOWS_CERT_PASSWORD -Force -AsPlainText; Export-PfxCertificate -Cert \$c -FilePath '$cert' -Password \$p | Out-Null; Remove-Item \$c.PSPath"
    cd nsh
    nsh package . --target windows --format msix --sign "$cert"
    dir="$out/$name"
    (
      export PATH="$original_path"
      if E2E_OUT=$(native "$work/result") bounded "$dir/$name.exe" >/dev/null 2>&1; then fail "it ran before embed"; fi
    )
    "$tool" embed "$dir" --sign "$cert"
    export PATH="$original_path:$kit"
    runs "$dir/$name.exe"
    for archive in "$out/$name.zip" "$out/Native-Deps-$version-windows-$arch.zip"; do
      rm -rf "$work/zip" && mkdir "$work/zip"
      "$(cygpath "$SYSTEMROOT")/System32/tar.exe" -xf "$(native "$archive")" -C "$(native "$work/zip")"
      runs "$work/zip/$name/$name.exe"
    done
    MSYS_NO_PATHCONV=1 bounded "$out/$name-setup.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
    installed="$(cygpath "$LOCALAPPDATA")/Programs/$name"
    runs "$installed/$name.exe"
    MSYS_NO_PATHCONV=1 bounded "$installed/unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
    "$(cygpath "$SYSTEMROOT")/System32/tar.exe" -tf "$(native "$out/$name.msix")" >"$work/msix.list"
    grep -q AppxSignature.p7x "$work/msix.list" || fail "the MSIX package is not signed"
    MSYS_NO_PATHCONV=1 makeappx unpack /o /p "$(native "$out/$name.msix")" /d "$(native "$work/msix")" >/dev/null
    runs "$work/msix/$name.exe"
    ;;
  macos)
    ./apple-libs.sh
    cd nsh
    eval "$("$tool" --manifest-path Cargo.toml env)"
    nsh package . --target macos --sign -
    unset DYLD_FALLBACK_FRAMEWORK_PATH
    app="$out/$name.app"
    exe="Contents/MacOS/$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist")"
    arch=$(uname -m)
    [ "$arch" != arm64 ] || arch=aarch64
    [ ! -e "$app/Contents/Frameworks/Scanner.framework" ] || fail "nsh already packaged the framework"
    cp "$app/$exe" "$work/bare"
    cannot_load 'Library not loaded' "$work/bare"
    "$tool" embed "$app"
    codesign --verify --deep --strict "$app"
    resources_are_in "$app/Contents/Resources"
    runs "$app/$exe"
    mkdir "$work/update"
    tar -xzf "$out/Native-Deps-$version-macos-$arch.tar.gz" -C "$work/update"
    codesign --verify --deep --strict "$work/update/$name.app"
    runs "$work/update/$name.app/$exe"
    ;;
  ios-simulator)
    ./apple-libs.sh
    udid=${SIM_UDID:-$(xcrun simctl list devices available | grep -E '^ +iPhone' | head -1 | grep -oE '[0-9A-F-]{36}')}
    xcrun simctl bootstatus "$udid" -b >/dev/null
    trap 'xcrun simctl uninstall "$udid" "$id" >/dev/null 2>&1 || true' EXIT
    cd nsh
    eval "$("$tool" --manifest-path Cargo.toml env)"
    nsh package . --target ios-simulator
    unset DYLD_FALLBACK_FRAMEWORK_PATH
    app="$out/$name.app"
    exe=$(plutil -extract CFBundleExecutable raw "$app/Info.plist")
    if SIMCTL_CHILD_E2E_OUT="$work/result" bounded xcrun simctl spawn "$udid" "$app/$exe" >"$work/run.log" 2>&1; then fail "it ran before embed"; fi
    grep -q 'Library not loaded' "$work/run.log" || { cat "$work/run.log"; fail "it failed otherwise"; }
    "$tool" embed "$app"
    codesign --verify --deep --strict "$app"
    resources_are_in "$app"
    xcrun simctl install "$udid" "$app"
    rm -f "$work/result"
    SIMCTL_CHILD_E2E_OUT="$work/result" bounded xcrun simctl launch --console --terminate-running-process "$udid" "$id" >"$work/run.log" 2>&1 || true
    [ "$(cat "$work/result" 2>/dev/null)" = "$expect" ] || { cat "$work/run.log"; fail "the installed app did not run"; }
    ;;
  *) fail "usage: package.sh linux|windows|macos|ios-simulator" ;;
esac
echo "e2e package $os: ok"
