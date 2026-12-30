---
title: Overview & Installation
summary: Declare the native SDKs of a Native Shell app in one list, then link, embed and vendor them.
---

## Why nsh-native-deps

A crate lists its native dependencies once, in `Cargo.toml`. `nsh-native-deps` uses that list on each platform.

- **A library for `build.rs`** links Apple frameworks and Linux or Windows libraries.
- **A command, `nsh-native-deps`,** copies dynamic libraries into the package `nsh package` made, and downloads Android libraries from Maven.

It does not change NSH. `nsh package` and `nsh run` stay offline, except for the first build of a crate that ships [npm files](/native-deps/latest/docs/guides/npm-assets/).

## Installation

The command:

```bash
cargo install nsh-native-deps
```

The library, for a build script:

```bash
cargo add --build nsh-native-deps --no-default-features
```

## Quick start

List the libraries in the crate that wraps the SDK. Paths are relative to the crate.

```toml
[build-dependencies]
nsh-native-deps = { version = "0.2", default-features = false }

[package.metadata.nsh-native-deps]
ios = ["apple/Scanner.xcframework"]
macos = ["apple/Scanner.xcframework", { path = "apple/Ads.xcframework", wholeArchive = true }]
linux = ["vendor/linux/{arch}/libscanner.so"]
windows = ["vendor/windows/{arch}/scanner.lib", "vendor/windows/{arch}/scanner.dll"]
android = ["com.google.mlkit:text-recognition:16.0.1"]
```

Link them from `build.rs`:

```rust
fn main() {
    nsh_native_deps::link_declared().unwrap();
}
```

The `android` list is not linked. Run the command to download it:

```bash
nsh-native-deps android sync --crate
```

## Platform support

| Platform | Link | After `nsh package` |
| --- | --- | --- |
| macOS | `.xcframework`, `.framework` | `embed` copies and signs dynamic frameworks |
| iOS | `.xcframework`, `.framework` | `embed` does the same for the simulator `.app` or a device `.ipa` |
| Linux | `.a`, `.so` | `embed` copies `.so` files and sets the rpath |
| Windows | `.lib`, `.dll` | `embed` copies `.dll` files |
| Android | Nothing to link | `android` commands vendor `.aar` and `.jar` files before packaging |

On the web there is nothing to link. A crate can ship [npm files](/native-deps/latest/docs/guides/npm-assets/) as its assets.

## What has been checked

- macOS and the iOS simulator were run by hand with a test library.
- CI runs an end-to-end test on Linux and Windows with a small C library, not with a real NSH app.
- Not checked: device packages signed with an identity, `.ipa` files, `nsh run` on the iOS simulator, Intel Macs and Mac Catalyst.

Details are in the [README](https://github.com/SuperNSH/native-deps/blob/master/README.md).

## Next

- [Linking and embedding SDKs](/native-deps/latest/docs/guides/link-and-embed/)
- [Android libraries](/native-deps/latest/docs/guides/android-libraries/)
- [npm files for the web](/native-deps/latest/docs/guides/npm-assets/)
- [API and commands](/native-deps/latest/docs/api/rust-and-cli/)
