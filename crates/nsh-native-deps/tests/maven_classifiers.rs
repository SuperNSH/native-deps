#![cfg(feature = "maven")]

mod common;

use common::{Fake, coordinate, scratch};
use nsh_native_deps::maven::{Target, resolve, vendor};

fn dependency(artifact: &str, extra: &str) -> String {
    format!(
        "<dependency><groupId>n</groupId><artifactId>{artifact}</artifactId><version>1</version>{extra}</dependency>"
    )
}

fn files(repo: &mut Fake, name: &str) -> Vec<String> {
    let dir = scratch(name);
    std::fs::write(dir.join("nsh.json"), "{}").unwrap();
    let target = Target::App(dir);
    vendor(&target, repo, &[coordinate("app:a:1")], Vec::new()).unwrap();
    let mut files: Vec<String> = target
        .record()
        .unwrap()
        .resolved
        .into_iter()
        .map(|f| f.path.rsplit('/').next().unwrap().to_owned())
        .collect();
    files.sort();
    files
}

#[test]
fn a_classified_dependency_takes_the_classified_file() {
    let mut repo = Fake::default();
    let deps = [
        dependency(
            "epoll",
            "<classifier>linux-x86_64</classifier><scope>runtime</scope>",
        ),
        dependency("epoll", "<classifier>linux-aarch_64</classifier>"),
        dependency("only", "<classifier>natives</classifier>"),
        dependency("kit", "<type>test-jar</type>"),
    ]
    .concat();
    repo.pom(
        "app",
        "a",
        "1",
        &format!("<dependencies>{deps}</dependencies>"),
    )
    .put("app/a/1/a-1.jar", b"a")
    .pom("n", "epoll", "1", "")
    .put("n/epoll/1/epoll-1.jar", b"classes")
    .put("n/epoll/1/epoll-1-linux-x86_64.jar", b"x86")
    .put("n/epoll/1/epoll-1-linux-aarch_64.jar", b"arm")
    .pom("n", "only", "1", "")
    .put("n/only/1/only-1-natives.jar", b"natives")
    .pom("n", "kit", "1", "")
    .put("n/kit/1/kit-1.jar", b"kit")
    .put("n/kit/1/kit-1-tests.jar", b"tests");
    assert_eq!(
        files(&mut repo, "classified"),
        [
            "a-1.jar",
            "epoll-1-linux-aarch_64.jar",
            "epoll-1-linux-x86_64.jar",
            "kit-1-tests.jar",
            "only-1-natives.jar",
        ]
    );
}

#[test]
fn the_plain_file_stays_when_something_asks_for_it() {
    let mut repo = Fake::default();
    let deps = [
        dependency("epoll", "<classifier>linux-x86_64</classifier>"),
        dependency("epoll", ""),
    ]
    .concat();
    repo.pom(
        "app",
        "a",
        "1",
        &format!("<dependencies>{deps}</dependencies>"),
    )
    .put("app/a/1/a-1.jar", b"a")
    .pom("n", "epoll", "1", "")
    .put("n/epoll/1/epoll-1.jar", b"classes")
    .put("n/epoll/1/epoll-1-linux-x86_64.jar", b"x86");
    assert_eq!(
        files(&mut repo, "both"),
        ["a-1.jar", "epoll-1-linux-x86_64.jar", "epoll-1.jar"]
    );
}

#[test]
fn a_missing_classified_file_is_an_error() {
    let mut repo = Fake::default();
    let deps = dependency("epoll", "<classifier>linux-x86_64</classifier>");
    repo.pom(
        "app",
        "a",
        "1",
        &format!("<dependencies>{deps}</dependencies>"),
    )
    .put("app/a/1/a-1.jar", b"a")
    .pom("n", "epoll", "1", "")
    .put("n/epoll/1/epoll-1.jar", b"classes");
    let resolved = resolve(&mut repo, &[coordinate("app:a:1")]);
    let dir = scratch("missing");
    std::fs::write(dir.join("nsh.json"), "{}").unwrap();
    let done = vendor(
        &Target::App(dir),
        &mut repo,
        &[coordinate("app:a:1")],
        Vec::new(),
    );
    assert!(resolved.is_err() || done.is_err());
}
