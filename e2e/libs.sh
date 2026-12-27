#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
arch=$(uname -m)
[ "$arch" = arm64 ] && arch=aarch64
case "$(uname -s)" in
  Linux) os=linux ;;
  MINGW* | MSYS* | CYGWIN*) os=windows; arch=${PROCESSOR_ARCHITECTURE:-AMD64}
    [ "$arch" = ARM64 ] && arch=aarch64 || arch=x86_64 ;;
  *) echo "e2e: Linux and Windows only"; exit 1 ;;
esac
vendor="sdk/vendor/$arch"
rm -rf "$vendor" && mkdir -p "$vendor"
if [ $os = linux ]; then
  cc -shared -fPIC -Wl,-soname,libscanner.so.1 -o "$vendor/libscanner.so" c/scanner.c
  cc -c -fPIC -o "$vendor/codec.o" c/codec.c && ar rcs "$vendor/libcodec.a" "$vendor/codec.o"
else
  clang -shared -o "$vendor/scanner.dll" c/scanner.c
  clang -c -o "$vendor/codec.obj" c/codec.c && llvm-lib "/out:$vendor/codec.lib" "$vendor/codec.obj"
fi
