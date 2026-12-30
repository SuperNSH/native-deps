---
title: npm Files for the Web
summary: Ship files of an npm package as a crate's assets, from build.rs.
---

## When to use it

Use `npm_assets` for files a crate loads at run time on the web, such as a script and its `.wasm`. The files become the crate's assets. An app that uses the crate needs no extra command and no change to its `nsh.json`.

TSX cannot `import` these files. Keep JavaScript that TSX imports in the crate itself.

It needs `nsh-native-deps` 0.4 or later.

## Set it up

List the files in `Cargo.toml`:

```toml
[[package.metadata.nsh-npm-assets]]
name = "example-wasm"
version = "1.2.3"
integrity = "sha512-..."
files = { "dist/example.js" = "example.js", "dist/example.wasm" = "example.wasm" }

[build-dependencies]
nsh-native-deps = { version = "0.4", default-features = false, features = ["npm"] }
```

- `version` is one exact version.
- `integrity` is npm's SHA-512 of the package. `npm view example-wasm@1.2.3 dist.integrity` prints it.
- `files` gives each file in the package its asset name.

Download them from `build.rs`:

```rust
fn main() {
    nsh_native_deps::npm_assets().unwrap();
}
```

Register them in the crate's `#[native_module]` function:

```rust
registry.assets_for(&[nsh_core::platform::Os::Web], include!(concat!(env!("OUT_DIR"), "/nsh_npm_assets.rs")));
```

The app loads them from `asset:/@<crate>/example.js`.

## What a build does

| Case | What happens |
| --- | --- |
| The first build | Downloads the package from `registry.npmjs.org` into `npm-cache` in NSH's home (`NSH_HOME`, else `~/.nsh`) |
| Later builds, and other crates | Use the cached package, and check its checksum again |
| `CARGO_NET_OFFLINE=true`, which NSH sets for vendored builds | Uses the cache only. A package that is not there stops the build |
| docs.rs | Ships an empty list, downloads nothing |
| A package is removed from `Cargo.toml` | The next build removes its files |

A package that does not match `integrity` stops the build. Only the listed files are unpacked. No package manager is used, and install scripts never run.

Every target's build downloads the package, because NSH reads a crate's assets before it knows the target. `assets_for` keeps the files out of the other targets' packages.

## Limits

- A package's own dependencies are not downloaded. List each package you need.
- Only the public npm registry is used, and `.npmrc` is not read.
- `cargo build --offline` does not tell a build script that it is offline. Set `CARGO_NET_OFFLINE=true`.
- Not checked yet: a real npm package in an NSH web app.

Source: [npm.rs](https://github.com/SuperNSH/native-deps/blob/master/crates/nsh-native-deps/src/npm.rs).
