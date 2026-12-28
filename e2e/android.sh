#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
root=$PWD
step=${1:?usage: android.sh build <abi> <directory> | run <apk>}
id=dev.supernsh.nativedeps
[ -z "${ANDROID_HOME:-}" ] || PATH=$ANDROID_HOME/platform-tools:$PATH
expect='gson="codec" html=&lt;a&gt;'
fail() { echo "e2e: $*" >&2; exit 1; }

case $step in
  build)
    abi=${2:?abi}
    out=${3:?output directory}
    target_dir=${CARGO_TARGET_DIR:-$root/target}
    tool=$target_dir/debug/nsh-native-deps
    work=$(mktemp -d)
    cp nsh/nsh.json "$work/nsh.json"
    cp sdk/Cargo.toml "$work/Cargo.toml"
    restore() {
      cp "$work/nsh.json" "$root/nsh/nsh.json"
      cp "$work/Cargo.toml" "$root/sdk/Cargo.toml"
      rm -rf "$root/nsh/android" "$root/sdk/android" "$work"
    }
    trap restore EXIT
    cargo build --quiet --manifest-path ../Cargo.toml --target-dir "$target_dir" -p nsh-native-deps
    if [ "$(uname -s)" = Darwin ]; then ./apple-libs.sh; else ./libs.sh; fi
    eval "$("$tool" --manifest-path nsh/Cargo.toml env)"
    jq 'del(.updater)' "$work/nsh.json" >nsh/nsh.json

    "$tool" android --dir nsh add androidx.core:core:1.13.1
    "$tool" android --dir sdk --crate add com.google.code.gson:gson:2.11.0
    "$tool" android --dir nsh sync

    record=nsh/android/maven/maven.json
    cp $record "$work/maven.json"
    jq '.resolved[0].sha256 = ("0" * 64)' "$work/maven.json" >$record
    if "$tool" android --dir nsh sync 2>"$work/sync.log"; then fail "a changed checksum was accepted"; fi
    grep -q 'maven.json records' "$work/sync.log" || { cat "$work/sync.log"; fail "sync failed otherwise"; }
    cp "$work/maven.json" $record

    mkdir "$work/netty" && echo '{}' >"$work/netty/nsh.json"
    "$tool" android --dir "$work/netty" add io.netty:netty-all:4.1.115.Final
    [ -n "$(find "$work/netty/android/maven" -name 'netty-transport-native-epoll-*-linux-x86_64.jar')" ] ||
      fail "the classified jar is missing"

    (cd nsh && nsh package . --target android --abi "$abi" --out "$out")
    ;;
  run)
    apk=${2:?apk}
    adb uninstall $id >/dev/null 2>&1 || true
    trap 'adb uninstall $id >/dev/null 2>&1 || true' EXIT
    adb install "$apk"
    activity=$(adb shell cmd package resolve-activity --brief -c android.intent.category.LAUNCHER $id | tail -1 | tr -d '\r')
    adb shell am start -n "$activity"
    line=
    for _ in $(seq 90); do
      pid=$(adb shell pidof $id | tr -d '\r') || pid=
      [ -z "$pid" ] || line=$(adb logcat -d --pid="$pid" -s native-deps-e2e:I | grep 'native-deps-e2e' | tail -1 | tr -d '\r') || true
      [ -z "$line" ] || break
      sleep 2
    done
    echo "$line"
    case $line in
      *"$expect"*) ;;
      *)
        [ -z "$pid" ] || adb logcat -d --pid="$pid" | tail -60
        fail "the vendored libraries did not answer"
        ;;
    esac
    ;;
  *) fail "usage: android.sh build <abi> <directory> | run <apk>" ;;
esac
echo "e2e android $step: ok"
