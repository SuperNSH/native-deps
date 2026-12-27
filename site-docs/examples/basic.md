---
title: Wrap an SDK in a Crate
summary: The three files that link a shared library on Linux.
---

## Layout

A crate named `scanner` with a library per processor:

```text
scanner/
  Cargo.toml
  build.rs
  src/lib.rs
  vendor/linux/x86_64/libscanner.so
  vendor/linux/aarch64/libscanner.so
```

`Cargo.toml`:

```toml
[package]
name = "scanner"
version = "0.1.0"
edition = "2024"

[build-dependencies]
nsh-native-deps = { version = "0.2", default-features = false }

[package.metadata.nsh-native-deps]
linux = ["vendor/linux/{arch}/libscanner.so"]
```

`build.rs`:

```rust
fn main() {
    nsh_native_deps::link_declared().unwrap();
}
```

`src/lib.rs`, for a C function `scanner_value`:

```rust
#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn scanner_value() -> i32;
}

#[cfg(target_os = "linux")]
pub fn value() -> i32 {
    unsafe { scanner_value() }
}
```

The repository's end-to-end test does the same with a shared and a static library: [e2e](https://github.com/SuperNSH/native-deps/blob/master/e2e/run.sh).
