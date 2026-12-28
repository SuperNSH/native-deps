# Changelog

## [0.3.0] - 2026-12-28

- `embed` makes every package that `nsh package` wrote again: update archives, Mac App Store `.pkg`, `.tar.gz`, `.zip`, `.deb`, `.rpm`, AppImage, Flatpak, Inno Setup installer and `.msix`. A package that cannot be made again is removed and `embed` fails.
- New: `embed --installer-sign` for a `.pkg`, and `embed --sign <cert.pfx>` for a signed `.msix`.
- After the update archive changes, run `nsh update-manifest` again. A GPG-signed `.rpm` must be signed again.
- `embed` copies a static framework's resources into the app and merges its privacy manifest. A compiled asset catalog cannot be merged and is reported.
- `env` prints nothing when there is no library to find. Soname links are kept in the user's cache directory instead of `/tmp`.
- `android`: a file that differs from the SHA-256 in `maven.json` is refused (new flag `--accept-changes`, new API `maven::vendor_with` and `maven::Changes`), and a broken `maven.json` stops the run.
- `android`: group, artifact, version and file names from repositories cannot name paths. Classifiers in POM and module metadata are honoured, and every repository request has a time limit.
- The macOS and iOS simulator packaging checks passed locally on 2026-12-28 while GitHub's macOS runners were busy.

## [0.2.0] - 2026-11-26

- `nsh-frameworks` and `nsh-maven` are now one crate and command, `nsh-native-deps`. README "Moving" lists what to change.
- `nsh-native-deps android add | remove | sync | list` replaces `nsh-maven`.
- `[package.metadata.nsh-native-deps]` takes `android`, the Maven libraries of a crate.

## [0.1.1] - 2026-11-26

- `nsh-frameworks` is now [`nsh-native-deps`](https://crates.io/crates/nsh-native-deps). No code changes; this is the last `nsh-frameworks` release.

## [0.1.0] - 2026-11-24

- First release on crates.io.
