---
title: Android Libraries
summary: Resolve Maven libraries with their dependencies and vendor them into an app or crate.
---

## In an app

Run these at or below the directory that holds `nsh.json`.

```bash
nsh-native-deps android add com.google.mlkit:text-recognition:16.0.1
nsh-native-deps android list
nsh-native-deps android sync
nsh-native-deps android remove com.google.mlkit:text-recognition
```

`add` also changes the version of a library added before. `remove` drops it along with what only it needed. These commands use the network.

## What gets written

- The files, under `android/maven/`.
- `android/maven/maven.json`, with the libraries, repositories and each file's SHA-256.
- `android.libraries` in `nsh.json`. Entries you added yourself stay first. The file is rewritten as formatted JSON.

Commit `maven.json` with the files, or alone and run `sync` to download them.

## In a crate

Add `--crate`. The files go into the crate and are listed in `[package.metadata.nsh.android] libraries`, so every app that links the crate gets them. `sync` reads `[package.metadata.nsh-native-deps] android`, which you can edit by hand.

```bash
nsh-native-deps android add --crate com.google.mlkit:text-recognition:16.0.1
```

## Other repositories

The defaults are Google's Maven repository and Maven Central. `--repository` takes an `https://` or `file://` URL, can be repeated, and is remembered. `--dir` picks the app or crate.

## Resolution

Gradle module metadata is used when published, otherwise the POM. Each module gets one version, the highest the graph asks for. Downloads are checked against published checksums, and a file with none is reported. A failed download changes nothing.

## Limits

- No Gradle plugins.
- No dependency substitution rules or capability conflicts.
- No POM relocations.

Source: [maven.rs](https://github.com/SuperNSH/native-deps/blob/master/crates/nsh-native-deps/src/maven.rs).
