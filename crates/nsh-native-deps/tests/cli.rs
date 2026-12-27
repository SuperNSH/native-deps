#![cfg(feature = "cli")]

use std::{fs, path::PathBuf, process::Command};

fn package(name: &str, metadata: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("nsh-native-deps-cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "").unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        format!("[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n{metadata}"),
    )
    .unwrap();
    dir
}

fn env(dir: &std::path::Path, target: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_nsh-native-deps"))
        .args(["env", "--target", target, "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn env_says_nothing_when_there_is_no_library_to_find() {
    let dir = package("empty", "");
    for target in ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"] {
        let line = env(&dir, target);
        assert_eq!(
            line.trim(),
            "",
            "{target}: an empty entry is the current directory"
        );
    }
}
