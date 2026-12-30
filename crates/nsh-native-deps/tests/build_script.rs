use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn scratch(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!(
        "nsh-native-deps-script-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    for part in ["crate", "generated", "out", "home"] {
        fs::create_dir_all(dir.join(part)).unwrap();
    }
    dir
}

fn retarget(dir: &Path, manifest: &str) {
    fs::write(
        dir.join("crate/Cargo.toml"),
        format!("[package]\nname = \"scanner\"\n{manifest}"),
    )
    .unwrap();
    fs::write(
        dir.join("generated/Cargo.toml"),
        "[package]\nname = \"scanner\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("generated/nsh-source-dir"),
        dir.join("crate").to_str().unwrap(),
    )
    .unwrap();
}

fn run_build_script(script: &str, dir: &Path) -> String {
    let output = Command::new(env::current_exe().unwrap())
        .args([script, "--exact", "--ignored", "--nocapture"])
        .env("CARGO_MANIFEST_DIR", dir.join("generated"))
        .env("CARGO_PKG_NAME", "scanner")
        .env("CARGO_NET_OFFLINE", "true")
        .env("NSH_HOME", dir.join("home"))
        .env("OUT_DIR", dir.join("out"))
        .env("TARGET", "x86_64-unknown-linux-gnu")
        .env_remove("DOCS_RS")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    text
}

fn watched(path: PathBuf) -> String {
    format!("cargo:rerun-if-changed={}\n", path.display())
}

#[test]
#[ignore = "the other tests run it as a build script"]
fn link_declared_script() {
    nsh_native_deps::link_declared().unwrap();
}

#[test]
fn a_retargeted_crate_links_what_its_own_manifest_lists() {
    let dir = scratch("link");
    retarget(
        &dir,
        "[package.metadata.nsh-native-deps]\nlinux = [\"libscanner.a\"]\n",
    );
    fs::write(dir.join("crate/libscanner.a"), b"!<arch>\n").unwrap();
    let printed = run_build_script("link_declared_script", &dir);
    for line in [
        "cargo:rustc-link-lib=static=scanner\n".to_owned(),
        watched(dir.join("crate").join("Cargo.toml")),
        watched(dir.join("generated").join("nsh-source-dir")),
    ] {
        assert!(printed.contains(&line), "{line}{printed}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(feature = "npm")]
mod npm {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use sha2::{Digest as _, Sha512};

    use super::*;

    const APP: &str = r##"
extern crate self as nsh_core;

#[macro_export]
macro_rules! __asset_source {
    ($path:literal) => {
        ::core::option::Option::Some($path)
    };
}

pub mod element {
    #[derive(Debug)]
    pub enum AssetKind {
        Image,
        Font,
        File,
    }
    pub struct AssetFile {
        pub uri: &'static str,
        pub source: Option<&'static str>,
        pub kind: AssetKind,
    }
}

fn ship(files: &'static [element::AssetFile]) {
    for file in files {
        let text = std::fs::read_to_string(file.source.unwrap()).unwrap();
        println!("{} {:?} {text}", file.uri, file.kind);
    }
}

fn main() {
    ship(include!(concat!(env!("OUT_DIR"), "/nsh_npm_assets.rs")));
}
"##;

    fn package() -> Vec<u8> {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut archive = tar::Builder::new(gzip);
        for (path, text) in [("package/a.js", "script"), ("package/b.png", "picture")] {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, path, text.as_bytes())
                .unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap()
    }

    fn printed_by_app(dir: &Path) -> String {
        let source = dir.join("app.rs");
        let app = dir.join(format!("app{}", env::consts::EXE_SUFFIX));
        fs::write(&source, APP).unwrap();
        let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let built = Command::new(rustc)
            .args(["--edition", "2024", "-A", "dead_code", "-o"])
            .args([&app, &source])
            .env("OUT_DIR", dir.join("out"))
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        String::from_utf8(Command::new(app).output().unwrap().stdout).unwrap()
    }

    #[test]
    #[ignore = "the other tests run it as a build script"]
    fn npm_assets_script() {
        nsh_native_deps::npm_assets().unwrap();
    }

    #[test]
    fn a_retargeted_crate_ships_what_its_own_manifest_lists() {
        let dir = scratch("npm");
        let package = package();
        let integrity = format!("sha512-{}", STANDARD.encode(Sha512::digest(&package)));
        retarget(
            &dir,
            &format!(
                "[[package.metadata.nsh-npm-assets]]\nname = \"some-package\"\n\
                 version = \"1.2.3\"\nintegrity = {integrity:?}\n\
                 files = {{ \"a.js\" = \"a.js\", \"b.png\" = \"img/b.png\" }}\n"
            ),
        );
        fs::create_dir_all(dir.join("home/npm-cache")).unwrap();
        fs::write(dir.join("home/npm-cache/some-package-1.2.3.tgz"), package).unwrap();
        let printed = run_build_script("npm::npm_assets_script", &dir);
        for line in [
            watched(dir.join("crate").join("Cargo.toml")),
            watched(dir.join("generated").join("nsh-source-dir")),
        ] {
            assert!(printed.contains(&line), "{line}{printed}");
        }
        assert_eq!(
            printed_by_app(&dir).lines().collect::<Vec<_>>(),
            [
                "asset:/@scanner/a.js File script",
                "asset:/@scanner/img/b.png Image picture"
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_crate_that_lists_no_package_ships_an_empty_list() {
        let dir = scratch("npm-none");
        retarget(&dir, "");
        run_build_script("npm::npm_assets_script", &dir);
        assert_eq!(printed_by_app(&dir), "");
        fs::remove_dir_all(&dir).unwrap();
    }
}
