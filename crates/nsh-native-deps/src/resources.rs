//! What a static framework holds besides code: resources and a privacy
//! manifest. The linker takes neither, so `embed` puts them in the app.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail};
use plist::{Dictionary, Value};

pub const PRIVACY_MANIFEST: &str = "PrivacyInfo.xcprivacy";

const NOT_RESOURCES: &[&str] = &[
    "Headers",
    "PrivateHeaders",
    "Modules",
    "Versions",
    "Resources",
    "Info.plist",
    "version.plist",
    "_CodeSignature",
    ".DS_Store",
    "module.modulemap",
    "Assets.car",
    PRIVACY_MANIFEST,
];

/// The directories of a static framework that may hold resources.
fn roots(bundle: &Path) -> Vec<PathBuf> {
    let resources = bundle.join("Resources");
    let versioned = bundle.join("Versions").is_dir();
    let mut found = Vec::new();
    if resources.is_dir() {
        found.push(resources);
    }
    if !versioned {
        found.push(bundle.to_owned());
    }
    found
}

/// Every resource of the static framework `bundle`, by the name it has in
/// an app.
pub fn of_framework(bundle: &Path) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
    let binary = bundle.file_stem().context("a framework has a name")?;
    let mut found = Vec::new();
    for root in roots(bundle) {
        let mut entries: Vec<_> = fs::read_dir(&root)
            .with_context(|| format!("read {}", root.display()))?
            .collect::<Result<_, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name();
            let text = name.to_string_lossy();
            let code = [".h", ".tbd", ".swiftmodule"]
                .iter()
                .any(|e| text.ends_with(e));
            if name == binary || code || NOT_RESOURCES.contains(&text.as_ref()) {
                continue;
            }
            found.push((PathBuf::from(&name), entry.path()));
        }
    }
    Ok(found)
}

/// Its compiled asset catalog, which cannot be merged into an app's.
pub fn asset_catalog(bundle: &Path) -> Option<PathBuf> {
    roots(bundle)
        .into_iter()
        .map(|r| r.join("Assets.car"))
        .find(|p| p.is_file())
}

pub fn privacy_manifest(bundle: &Path) -> Option<PathBuf> {
    roots(bundle)
        .into_iter()
        .map(|r| r.join(PRIVACY_MANIFEST))
        .find(|p| p.is_file())
}

fn same(a: &Path, b: &Path) -> bool {
    match (a.is_dir(), b.is_dir()) {
        (true, true) => {
            let names = |d: &Path| -> Option<BTreeSet<std::ffi::OsString>> {
                fs::read_dir(d)
                    .ok()?
                    .map(|e| e.ok().map(|e| e.file_name()))
                    .collect()
            };
            match (names(a), names(b)) {
                (Some(x), Some(y)) => x == y && x.iter().all(|n| same(&a.join(n), &b.join(n))),
                _ => false,
            }
        }
        (false, false) => matches!((fs::read(a), fs::read(b)), (Ok(x), Ok(y)) if x == y),
        _ => false,
    }
}

/// Copies `source` to `dest`. A `.bundle` is the framework's own and is
/// replaced; localization folders are merged; any other file that is there
/// with other bytes is an error, as one would hide the other.
pub fn place(
    source: &Path,
    dest: &Path,
    copy: &mut dyn FnMut(&Path, &Path) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    if dest.exists() && same(source, dest) {
        return Ok(false);
    }
    let extension = dest.extension().and_then(|e| e.to_str());
    if extension == Some("lproj") && source.is_dir() {
        fs::create_dir_all(dest)?;
        let mut any = false;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            if entry.file_name() == "InfoPlist.strings" {
                continue;
            }
            any |= place(&entry.path(), &dest.join(entry.file_name()), copy)?;
        }
        return Ok(any);
    }
    if dest.exists() {
        if extension != Some("bundle") {
            bail!(
                "{} and the app's {} differ and have one name: the framework's cannot be copied",
                source.display(),
                dest.display()
            );
        }
        fs::remove_dir_all(dest)?;
    }
    copy(source, dest)?;
    Ok(true)
}

fn union(into: &mut Vec<Value>, more: &[Value]) {
    for value in more {
        if !into.contains(value) {
            into.push(value.clone());
        }
    }
}

fn merge_by_key(into: &mut Vec<Value>, more: &[Value], key: &str) {
    for value in more {
        let Some(new) = value.as_dictionary() else {
            continue;
        };
        let existing = into
            .iter_mut()
            .filter_map(Value::as_dictionary_mut)
            .find(|d| d.get(key) == new.get(key));
        match existing {
            Some(old) => {
                for (name, value) in new {
                    match (old.get_mut(name), value) {
                        (None, _) => {
                            old.insert(name.clone(), value.clone());
                        }
                        (Some(Value::Array(a)), Value::Array(b)) => union(a, b),
                        (Some(Value::Boolean(a)), Value::Boolean(b)) => *a |= *b,
                        _ => {}
                    }
                }
            }
            None => into.push(value.clone()),
        }
    }
}

/// Adds what `more` declares to the privacy manifest `into`.
pub fn merge_privacy(into: &mut Dictionary, more: &Dictionary) {
    for (key, value) in more {
        let Some(old) = into.get_mut(key) else {
            into.insert(key.clone(), value.clone());
            continue;
        };
        match (old, value) {
            (Value::Boolean(a), Value::Boolean(b)) => *a |= *b,
            (Value::Array(a), Value::Array(b)) => match key.as_str() {
                "NSPrivacyAccessedAPITypes" => merge_by_key(a, b, "NSPrivacyAccessedAPIType"),
                "NSPrivacyCollectedDataTypes" => merge_by_key(a, b, "NSPrivacyCollectedDataType"),
                _ => union(a, b),
            },
            _ => {}
        }
    }
}

/// Merges the privacy manifests `sources` into the one at `dest`, made when
/// the app has none.
pub fn merge_privacy_files(sources: &[PathBuf], dest: &Path) -> anyhow::Result<bool> {
    if sources.is_empty() {
        return Ok(false);
    }
    let read = |path: &Path| -> anyhow::Result<Dictionary> {
        Value::from_file(path)
            .with_context(|| format!("{} is not a property list", path.display()))?
            .into_dictionary()
            .with_context(|| format!("{} is not a privacy manifest", path.display()))
    };
    let mut manifest = if dest.is_file() {
        read(dest)?
    } else {
        Dictionary::new()
    };
    let before = manifest.clone();
    for source in sources {
        merge_privacy(&mut manifest, &read(source)?);
    }
    if manifest == before && dest.is_file() {
        return Ok(false);
    }
    Value::Dictionary(manifest)
        .to_file_xml(dest)
        .with_context(|| format!("write {}", dest.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("nsh-native-deps-res-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn names(found: &[(PathBuf, PathBuf)]) -> Vec<String> {
        let mut names: Vec<String> = found.iter().map(|(n, _)| n.display().to_string()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_static_framework_gives_its_resources_and_not_its_code() {
        let dir = scratch("shallow").join("Codec.framework");
        for file in [
            "Codec",
            "Info.plist",
            "Headers/codec.h",
            "Modules/module.modulemap",
            "Codec.bundle/table.txt",
            "model.bin",
            "en.lproj/Codec.strings",
            "Assets.car",
            PRIVACY_MANIFEST,
        ] {
            touch(&dir.join(file), file);
        }
        assert_eq!(
            names(&of_framework(&dir).unwrap()),
            ["Codec.bundle", "en.lproj", "model.bin"]
        );
        assert_eq!(privacy_manifest(&dir), Some(dir.join(PRIVACY_MANIFEST)));
        assert_eq!(asset_catalog(&dir), Some(dir.join("Assets.car")));
    }

    #[test]
    fn a_versioned_framework_gives_what_resources_holds() {
        let dir = scratch("versioned").join("Codec.framework");
        for file in [
            "Versions/A/Codec",
            "Resources/Info.plist",
            "Resources/Codec.bundle/table.txt",
        ] {
            touch(&dir.join(file), file);
        }
        assert_eq!(names(&of_framework(&dir).unwrap()), ["Codec.bundle"]);
    }

    #[test]
    fn a_resource_never_hides_the_apps_own_file() {
        let dir = scratch("place");
        touch(&dir.join("sdk/model.bin"), "sdk");
        touch(&dir.join("app/model.bin"), "app");
        let mut copy = |a: &Path, b: &Path| -> anyhow::Result<()> {
            fs::copy(a, b)?;
            Ok(())
        };
        let error = place(
            &dir.join("sdk/model.bin"),
            &dir.join("app/model.bin"),
            &mut copy,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("differ"), "{error}");
        assert_eq!(
            fs::read_to_string(dir.join("app/model.bin")).unwrap(),
            "app"
        );
        fs::write(dir.join("app/model.bin"), "sdk").unwrap();
        assert!(
            !place(
                &dir.join("sdk/model.bin"),
                &dir.join("app/model.bin"),
                &mut copy
            )
            .unwrap()
        );
    }

    fn api(name: &str, reasons: &[&str]) -> Value {
        let mut d = Dictionary::new();
        d.insert("NSPrivacyAccessedAPIType".into(), name.into());
        d.insert(
            "NSPrivacyAccessedAPITypeReasons".into(),
            Value::Array(reasons.iter().map(|r| (*r).into()).collect()),
        );
        Value::Dictionary(d)
    }

    #[test]
    fn privacy_manifests_merge_what_each_declares() {
        let mut app = Dictionary::new();
        app.insert("NSPrivacyTracking".into(), false.into());
        app.insert(
            "NSPrivacyAccessedAPITypes".into(),
            Value::Array(vec![api("defaults", &["CA92.1"])]),
        );
        let mut sdk = Dictionary::new();
        sdk.insert("NSPrivacyTracking".into(), true.into());
        sdk.insert(
            "NSPrivacyTrackingDomains".into(),
            Value::Array(vec!["t.example".into()]),
        );
        sdk.insert(
            "NSPrivacyAccessedAPITypes".into(),
            Value::Array(vec![
                api("defaults", &["CA92.1", "1C8F.1"]),
                api("disk", &["E174.1"]),
            ]),
        );
        merge_privacy(&mut app, &sdk);
        assert_eq!(app.get("NSPrivacyTracking"), Some(&Value::Boolean(true)));
        assert_eq!(
            app.get("NSPrivacyAccessedAPITypes"),
            Some(&Value::Array(vec![
                api("defaults", &["CA92.1", "1C8F.1"]),
                api("disk", &["E174.1"]),
            ]))
        );
        let again = app.clone();
        merge_privacy(&mut app, &sdk);
        assert_eq!(app, again);
    }
}
