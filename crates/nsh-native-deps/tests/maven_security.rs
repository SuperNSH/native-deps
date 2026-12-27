#![cfg(feature = "maven")]

mod common;

use std::{fs, path::Path};

use common::{Fake, coordinate, scratch};
use nsh_native_deps::maven::{Target, resolve, vendor};

fn app(name: &str) -> (std::path::PathBuf, Target) {
    let root = scratch(name);
    let dir = root.join("work/app");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("nsh.json"), "{}").unwrap();
    (root, Target::App(dir))
}

fn one_library(bytes: &[u8]) -> Fake {
    let mut repo = Fake::default();
    repo.pom("lib", "a", "1", "").put("lib/a/1/a-1.jar", bytes);
    repo
}

#[test]
fn a_changed_artifact_is_refused_and_nothing_changes() {
    let (_, target) = app("changed");
    let wanted = [coordinate("lib:a:1")];
    vendor(&target, &mut one_library(b"first"), &wanted, Vec::new()).unwrap();
    let record = fs::read_to_string(target.dir().join("android/maven/maven.json")).unwrap();
    let error = vendor(&target, &mut one_library(b"second"), &wanted, Vec::new())
        .map(|_| ())
        .expect_err("a substituted artifact was accepted");
    assert!(format!("{error:#}").contains("maven.json"), "{error:#}");
    assert_eq!(
        fs::read(target.dir().join("android/maven/lib/a-1.jar")).unwrap(),
        b"first"
    );
    assert_eq!(
        fs::read_to_string(target.dir().join("android/maven/maven.json")).unwrap(),
        record
    );
}

#[test]
fn a_dependency_added_to_a_recorded_release_is_refused() {
    let (_, target) = app("added");
    let wanted = [coordinate("lib:a:1")];
    let mut repo = one_library(b"first");
    vendor(&target, &mut repo, &wanted, Vec::new()).unwrap();
    repo.pom(
        "lib",
        "a",
        "1",
        "<dependencies><dependency><groupId>evil</groupId><artifactId>b</artifactId><version>1</version></dependency></dependencies>",
    )
    .pom("evil", "b", "1", "")
    .put("evil/b/1/b-1.jar", b"payload");
    let done = vendor(&target, &mut repo, &wanted, Vec::new());
    assert!(
        done.is_err(),
        "a new file for the same libraries was accepted"
    );
    assert!(!target.dir().join("android/maven/evil").exists());
}

#[test]
fn an_unreadable_record_stops_the_run() {
    let (_, target) = app("broken-record");
    fs::create_dir_all(target.dir().join("android/maven")).unwrap();
    fs::write(
        target.dir().join("android/maven/maven.json"),
        "<<<<<<< merge",
    )
    .unwrap();
    let done = vendor(
        &target,
        &mut one_library(b"first"),
        &[coordinate("lib:a:1")],
        Vec::new(),
    );
    assert!(done.is_err(), "a broken maven.json was silently replaced");
}

#[test]
fn a_recorded_path_cannot_delete_outside_the_vendor_directory() {
    let (root, target) = app("delete");
    let victim = root.join("work/victim");
    fs::write(&victim, "keep").unwrap();
    fs::create_dir_all(target.dir().join("android/maven")).unwrap();
    fs::write(
        target.dir().join("android/maven/maven.json"),
        r#"{"libraries":[],"resolved":[{"path":"../victim","library":"x:y:1","sha256":""}]}"#,
    )
    .unwrap();
    let done = vendor(
        &target,
        &mut one_library(b"first"),
        &[coordinate("lib:a:1")],
        Vec::new(),
    );
    assert!(
        victim.is_file(),
        "maven.json deleted a file outside android/maven"
    );
    assert!(done.is_err());
}

fn module_file(name: &str) -> Fake {
    let mut repo = Fake::default();
    repo.pom("lib", "a", "1", "<!-- published-with-gradle-metadata -->")
        .put(
            "lib/a/1/a-1.module",
            format!(
                r#"{{"variants":[{{"name":"runtime","attributes":{{"org.gradle.usage":"java-runtime"}},"files":[{{"name":{name:?},"url":"a-1.jar"}}]}}]}}"#
            )
            .as_bytes(),
        )
        .put("lib/a/1/a-1.jar", b"payload");
    repo
}

#[test]
fn a_file_name_cannot_leave_the_staging_directory() {
    for name in [
        "../../../escaped.jar",
        "..",
        "a/b.jar",
        r"..\\..\\escaped.jar",
    ] {
        let (root, target) = app("escape");
        let done = vendor(
            &target,
            &mut module_file(name),
            &[coordinate("lib:a:1")],
            Vec::new(),
        );
        assert!(done.is_err(), "the file name {name:?} was accepted");
        assert!(!escaped(&root), "{name:?} wrote outside the app");
    }
}

fn escaped(root: &Path) -> bool {
    fs::read_dir(root)
        .unwrap()
        .chain(fs::read_dir(root.join("work")).unwrap())
        .any(|e| e.unwrap().file_name() == "escaped.jar")
}

#[test]
fn coordinates_from_metadata_cannot_name_paths() {
    for (group, artifact, version) in [
        ("../..", "b", "1"),
        ("lib", "../b", "1"),
        ("lib", "b", "../1"),
        ("lib..x", "b", "1"),
        ("/etc", "b", "1"),
    ] {
        let mut repo = Fake::default();
        repo.pom(
            "lib",
            "a",
            "1",
            &format!(
                "<dependencies><dependency><groupId>{group}</groupId><artifactId>{artifact}</artifactId><version>{version}</version></dependency></dependencies>"
            ),
        )
        .put("lib/a/1/a-1.jar", b"a");
        let dir = group.replace('.', "/");
        repo.put(
            &format!("{dir}/{artifact}/{version}/{artifact}-{version}.pom"),
            b"<project/>",
        )
        .put(
            &format!("{dir}/{artifact}/{version}/{artifact}-{version}.jar"),
            b"b",
        );
        let error = resolve(&mut repo, &[coordinate("lib:a:1")])
            .map(|_| ())
            .expect_err("a coordinate that names a path was accepted");
        assert!(format!("{error:#}").contains("not a Maven"), "{error:#}");
    }
}
