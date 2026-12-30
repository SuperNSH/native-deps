---
title: Rust API & Commands
summary: The command line and the public Rust items.
---

## Commands

| Command | What it does |
| --- | --- |
| `nsh-native-deps embed <package> [--sign <identity>]` | Copies dynamic libraries into a package |
| `nsh-native-deps env [--target <triple>]` | Prints the shell line that sets the library path |
| `nsh-native-deps list [--target <triple>]` | Lists what each entry links |
| `nsh-native-deps android add <group:artifact:version>...` | Adds or updates Android libraries |
| `nsh-native-deps android remove <group:artifact>...` | Removes them |
| `nsh-native-deps android sync` | Resolves and downloads again |
| `nsh-native-deps android list` | Shows libraries and files |

`embed`, `env` and `list` read `.nsh/rust/Cargo.toml`, else `Cargo.toml`, or `--manifest-path`. The `android` commands take `--dir`, `--crate` and `--repository`.

## Features

| Feature | Gives |
| --- | --- |
| `cli` (default) | The command, and `maven` |
| `maven` | The `maven` module |
| `npm` | `npm_assets` |

Build scripts turn default features off.

## Build script functions

```rust
link_declared() -> anyhow::Result<()>
link(path: impl AsRef<Path>, whole_archive: bool) -> anyhow::Result<()>
npm_assets() -> anyhow::Result<()>
declared(manifest: &Path, platform: Platform, crate_name: &str) -> anyhow::Result<Vec<Framework>>
frameworks_of(table: &Value, dir: &Path, platform: Platform, crate_name: &str) -> anyhow::Result<Vec<Framework>>
directives(frameworks: &[Framework], target: Target) -> anyhow::Result<Vec<String>>
directives_for(frameworks: &[Framework], triple: &str) -> anyhow::Result<Vec<String>>
is_dynamic(binary: &Path) -> anyhow::Result<bool>
```

Types and constants: `Target`, `Platform`, `Framework`, `Library`, `Value`, `METADATA_KEY`, `ANDROID_KEY`.

## `desktop` module

`DesktopTarget`, `Os`, `DesktopLibrary`, `resolve`, `libraries`, `directives`, `carried`, `executable_target`.

## `maven` module

`resolve`, `vendor`, `repositories_of`, `compare_versions`, `Coordinate`, `Module`, `Resolved`, `Record`, `RecordedFile`, `Summary`, `Target`, `Source`, `Repositories`, `DEFAULT_REPOSITORIES`, `VENDOR_DIR`.

Source: [lib.rs](https://github.com/SuperNSH/native-deps/blob/master/crates/nsh-native-deps/src/lib.rs), [main.rs](https://github.com/SuperNSH/native-deps/blob/master/crates/nsh-native-deps/src/main.rs).
