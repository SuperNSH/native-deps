---
title: Linking & Embedding SDKs
summary: Link frameworks and libraries from build.rs, then put the dynamic ones in the package.
---

## The list

`ios`, `macos`, `linux` and `windows` take paths. An entry can also be `{ path, wholeArchive }`.

- `ios` covers devices, the simulator and Mac Catalyst. An XCFramework must hold a library for the target being built, or the build stops and names what it has.
- On Linux and Windows, `{arch}` becomes `x86_64` or `aarch64`.
- `wholeArchive` links every member of a static library, which Objective-C categories and classes looked up at run time need. It is an error on a dynamic one.
- On Windows, a `.lib` with a `.dll` of the same name in the list is treated as its import library.

Call the SDK under `#[cfg(target_os = ...)]`. Targets outside the list link nothing, so the crate still builds there.

To choose a path in the build script instead, call `nsh_native_deps::link`. `embed` only finds what the `Cargo.toml` list declares.

```rust
fn main() {
    nsh_native_deps::link("apple/Scanner.xcframework", false).unwrap();
}
```

## Embed after packaging

Static libraries are already part of the executable. Dynamic ones have to travel with the app. Run this in the app's directory after each `nsh package`:

```bash
nsh-native-deps embed .nsh/out/Scanner.app
nsh-native-deps embed .nsh/out/Scanner.ipa
nsh-native-deps embed .nsh/out/Scanner
```

The first line is for macOS and the iOS simulator, the second for iOS devices, and the third for a Linux or Windows package directory.

- On Apple platforms it uses `ditto`, `otool`, `install_name_tool` and `codesign`, so it runs on a Mac. It signs with the identity the app already has, keeps its entitlements, and takes `--sign` to use another.
- Linux needs `patchelf`.
- The `.tar.gz` or `.zip` next to a desktop package is made again. A Windows installer is rebuilt when Inno Setup is installed.

## Run before packaging

`nsh run` and `nsh test` run programs where Cargo built them. Set the library path first.

```bash
eval "$(nsh-native-deps env)"
nsh run
```

In PowerShell, use `nsh-native-deps env | Invoke-Expression`.

## See what is linked

```bash
nsh-native-deps list
nsh-native-deps list --target aarch64-apple-ios-sim
```

## Limits

- System frameworks need none of this.
- Swift runtime search paths are not added.
- A static library's privacy manifest is not merged into the app's.
- List a static library in one crate only, or each crate carries a copy.

Source: [lib.rs](https://github.com/SuperNSH/native-deps/blob/master/crates/nsh-native-deps/src/lib.rs), [embed.rs](https://github.com/SuperNSH/native-deps/blob/master/crates/nsh-native-deps/src/embed.rs).
