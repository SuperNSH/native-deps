use std::{cell::Cell, io::Write as _, net::TcpListener, thread};

use super::*;

const NAME: &str = "some-package";
const VERSION: &str = "1.2.3";

struct Fixture {
    root: PathBuf,
    build: Build,
    downloads: Cell<usize>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root =
            env::temp_dir().join(format!("nsh-native-deps-npm-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["crate", "out"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        Fixture {
            build: Build {
                crate_name: "scanner".into(),
                crate_dir: root.join("crate"),
                out_dir: root.join("out"),
                cache: Some(root.join("home/npm-cache")),
                offline: false,
                docs_rs: false,
            },
            downloads: Cell::new(0),
            root,
        }
    }

    fn declare(&self, tables: &str) -> &Self {
        let manifest = format!("[package]\nname = \"scanner\"\n{tables}");
        fs::write(self.build.manifest(), manifest).unwrap();
        self
    }

    fn run(&self, tarball: &[u8]) -> anyhow::Result<()> {
        self.run_with(&|_| Ok(Some(tarball.to_vec())))
    }

    fn run_with(&self, fetch: Fetch) -> anyhow::Result<()> {
        self.build.run(&|url| {
            self.downloads.set(self.downloads.get() + 1);
            fetch(url)
        })
    }

    fn error(&self, tarball: &[u8]) -> String {
        self.run(tarball).unwrap_err().to_string()
    }

    fn error_offline(&mut self) -> String {
        self.build.offline = true;
        self.run_with(&|url| panic!("an offline build asked for {url}"))
            .unwrap_err()
            .to_string()
    }

    fn cached(&self) -> PathBuf {
        self.root
            .join("home/npm-cache")
            .join(format!("{NAME}-{VERSION}.tgz"))
    }

    fn asset(&self, name: &str) -> Option<Vec<u8>> {
        fs::read(self.build.out_dir.join(ASSETS_DIR).join(name)).ok()
    }

    fn generated(&self) -> String {
        fs::read_to_string(self.build.out_dir.join(GENERATED_FILE)).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn table(name: &str, version: &str, integrity: &str, files: &str) -> String {
    format!(
        "[[package.metadata.nsh-npm-assets]]\nname = {name:?}\nversion = {version:?}\n\
         integrity = {integrity:?}\nfiles = {files}\n"
    )
}

fn some_package(tarball: &[u8], files: &str) -> String {
    table(NAME, VERSION, &integrity_of(tarball), files)
}

fn tarball_of(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut archive = tar::Builder::new(gzip);
    for (path, kind, bytes) in entries {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        if !kind.is_file() {
            header.set_link_name("elsewhere").unwrap();
        }
        header.set_cksum();
        archive.append(&header, *bytes).unwrap();
    }
    archive.into_inner().unwrap().finish().unwrap()
}

fn tarball(files: &[(&str, &[u8])]) -> Vec<u8> {
    let entries: Vec<_> = files
        .iter()
        .map(|(path, bytes)| (*path, tar::EntryType::Regular, *bytes))
        .collect();
    tarball_of(&entries)
}

fn runtime() -> Vec<u8> {
    tarball(&[
        ("package/package.json", b"{}"),
        ("package/dist/runtime.js", b"js"),
        ("package/dist/runtime.wasm", b"wasm"),
    ])
}

const RUNTIME_FILES: &str =
    r#"{ "dist/runtime.js" = "runtime.js", "dist/runtime.wasm" = "wasm/runtime.wasm" }"#;

#[test]
fn listed_files_become_assets() {
    let fixture = Fixture::new("listed");
    let package = runtime();
    fixture
        .declare(&some_package(&package, RUNTIME_FILES))
        .run_with(&|url| {
            assert_eq!(
                url,
                "https://registry.npmjs.org/some-package/-/some-package-1.2.3.tgz"
            );
            Ok(Some(package.clone()))
        })
        .unwrap();
    assert_eq!(fixture.asset("runtime.js").unwrap(), b"js");
    assert_eq!(fixture.asset("wasm/runtime.wasm").unwrap(), b"wasm");
    assert_eq!(fixture.asset("package.json"), None);
    let generated = fixture.generated();
    for uri in [
        "asset:/@scanner/runtime.js",
        "asset:/@scanner/wasm/runtime.wasm",
    ] {
        assert!(generated.contains(&format!("uri: {uri:?}")), "{generated}");
    }
    let mut left: Vec<_> = fs::read_dir(&fixture.build.out_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, [ASSETS_DIR, GENERATED_FILE]);
}

#[test]
fn the_folder_at_the_top_of_a_package_can_have_any_name() {
    let fixture = Fixture::new("top-folder");
    let package = tarball(&[("node/index.js", b"js")]);
    fixture
        .declare(&some_package(&package, r#"{ "index.js" = "index.js" }"#))
        .run(&package)
        .unwrap();
    assert_eq!(fixture.asset("index.js").unwrap(), b"js");
}

#[test]
fn a_scoped_package_has_its_own_url_and_cache_file() {
    let fixture = Fixture::new("scoped");
    let package = runtime();
    fixture
        .declare(&table(
            "@some-scope/runtime",
            "1.0.0-beta.1",
            &integrity_of(&package),
            RUNTIME_FILES,
        ))
        .run_with(&|url| {
            assert_eq!(
                url,
                "https://registry.npmjs.org/@some-scope/runtime/-/runtime-1.0.0-beta.1.tgz"
            );
            Ok(Some(package.clone()))
        })
        .unwrap();
    let cached = fixture
        .cached()
        .with_file_name("@some-scope+runtime-1.0.0-beta.1.tgz");
    assert_eq!(fs::read(cached).unwrap(), package);
}

#[test]
fn a_cached_package_is_not_downloaded_again() {
    let mut fixture = Fixture::new("cached");
    let package = runtime();
    fixture.declare(&some_package(&package, RUNTIME_FILES));
    fixture.run(&package).unwrap();
    fixture.run(&package).unwrap();
    assert_eq!(fixture.downloads.get(), 1);
    fixture.build.offline = true;
    fixture.run(&package).unwrap();
    assert_eq!(fixture.downloads.get(), 1);
    assert_eq!(fixture.asset("runtime.js").unwrap(), b"js");
}

#[test]
fn a_damaged_cache_file_is_downloaded_again() {
    let fixture = Fixture::new("damaged");
    let package = runtime();
    fixture.declare(&some_package(&package, RUNTIME_FILES));
    fixture.run(&package).unwrap();
    fs::write(fixture.cached(), b"damaged").unwrap();
    fixture.run(&package).unwrap();
    assert_eq!(fixture.downloads.get(), 2);
    assert_eq!(fs::read(fixture.cached()).unwrap(), package);
}

#[test]
fn a_damaged_cache_file_is_refused_offline() {
    let mut fixture = Fixture::new("damaged-offline");
    let package = runtime();
    fixture.declare(&some_package(&package, RUNTIME_FILES));
    fixture.run(&package).unwrap();
    fs::write(fixture.cached(), b"damaged").unwrap();
    let error = fixture.error_offline();
    assert!(error.contains("this build is offline"), "{error}");
    assert!(
        error.contains(&format!("got      {}", integrity_of(b"damaged"))),
        "{error}"
    );
}

#[test]
fn an_offline_build_needs_the_cached_package() {
    let mut fixture = Fixture::new("offline");
    fixture.declare(&some_package(&runtime(), RUNTIME_FILES));
    let cache = fixture.root.join("home/npm-cache");
    assert_eq!(
        fixture.error_offline(),
        format!(
            "scanner: some-package 1.2.3 is not in {} and this build is offline; \
             build once with a network",
            cache.display()
        )
    );
}

#[test]
fn a_download_with_another_checksum_is_refused() {
    let fixture = Fixture::new("checksum");
    let package = runtime();
    fixture.declare(&some_package(&package, RUNTIME_FILES));
    assert_eq!(
        fixture.error(b"something else"),
        format!(
            "scanner: some-package 1.2.3: the download does not match \"integrity\" in Cargo.toml\n  \
             expected {}\n  got      {}",
            integrity_of(&package),
            integrity_of(b"something else")
        )
    );
    assert!(!fixture.cached().exists());
    assert_eq!(fixture.asset("runtime.js"), None);
}

#[test]
fn a_package_the_registry_does_not_have_is_named() {
    let fixture = Fixture::new("unknown");
    fixture.declare(&some_package(&runtime(), RUNTIME_FILES));
    let error = fixture.run_with(&|_| Ok(None)).unwrap_err().to_string();
    assert!(
        error.starts_with("scanner: some-package 1.2.3 is not in the npm registry"),
        "{error}"
    );
}

#[test]
fn a_failed_download_says_why() {
    let fixture = Fixture::new("network");
    fixture.declare(&some_package(&runtime(), RUNTIME_FILES));
    let error = fixture
        .run_with(&|_| bail!("connection refused"))
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "scanner: some-package 1.2.3: cannot download it: connection refused"
    );
}

#[test]
fn a_build_without_a_home_directory_says_what_to_set() {
    let mut fixture = Fixture::new("home");
    fixture.build.cache = None;
    fixture.declare(&some_package(&runtime(), RUNTIME_FILES));
    let error = fixture.error(&runtime());
    assert!(error.contains("set NSH_HOME"), "{error}");
}

#[test]
fn versions_that_are_not_exact_are_refused() {
    let fixture = Fixture::new("version");
    for version in [
        "^1.2.3",
        "~1.2",
        "1.2",
        "1",
        "1.x.0",
        "latest",
        "*",
        "",
        "v1.2.3",
        "01.2.3",
        "1.2.3-",
        "1.2.3+build",
        ">=1.2.3",
        "1.2.3/../x",
    ] {
        fixture.declare(&table(NAME, version, &integrity_of(b""), RUNTIME_FILES));
        assert_eq!(
            fixture.error(b""),
            format!(
                "scanner: some-package: version \"{version}\" is not exact; \
                 write one, such as \"1.2.3\""
            )
        );
    }
}

#[test]
fn an_integrity_other_than_one_sha512_is_refused() {
    let fixture = Fixture::new("integrity");
    let valid = integrity_of(b"");
    for integrity in [
        "",
        "sha512-",
        "sha512-AAAA",
        "sha512-not base64",
        "sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk=",
        &format!("{valid} {valid}"),
    ] {
        fixture.declare(&table(NAME, VERSION, integrity, RUNTIME_FILES));
        let error = fixture.error(b"");
        assert!(
            error.contains("npm view some-package@1.2.3 dist.integrity"),
            "{integrity}: {error}"
        );
    }
}

#[test]
fn names_that_are_not_npm_packages_are_refused() {
    let fixture = Fixture::new("name");
    for name in [
        "", "..", "../x", "a/b", "@scope", "@scope/", "@/a", "@a/b/c", "a b", "a?b",
    ] {
        fixture.declare(&table(name, VERSION, &integrity_of(b""), RUNTIME_FILES));
        assert_eq!(
            fixture.error(b""),
            format!("scanner: `{name}` is not the name of an npm package")
        );
    }
}

#[test]
fn incomplete_and_unknown_keys_are_refused() {
    let fixture = Fixture::new("keys");
    let integrity = integrity_of(b"");
    for (table, expected) in [
        ("version = \"1.2.3\"".to_owned(), "has no \"name\""),
        ("name = \"a\"".into(), "a: \"version\" is missing"),
        (
            "name = \"a\"\nversion = 1".into(),
            "a: \"version\" is missing",
        ),
        (
            "name = \"a\"\nversion = \"1.2.3\"".into(),
            "a: \"integrity\" is missing",
        ),
        (
            "name = \"a\"\nregistry = \"x\"".into(),
            "a: `registry` is not something nsh-native-deps reads",
        ),
        (
            format!("name = \"a\"\nversion = \"1.2.3\"\nintegrity = {integrity:?}"),
            "a 1.2.3: \"files\" names no file",
        ),
        (
            format!("name = \"a\"\nversion = \"1.2.3\"\nintegrity = {integrity:?}\nfiles = {{}}"),
            "a 1.2.3: \"files\" names no file",
        ),
        (
            format!(
                "name = \"a\"\nversion = \"1.2.3\"\nintegrity = {integrity:?}\nfiles = {{ x = 1 }}"
            ),
            "a 1.2.3: the asset name of `x` is not a string",
        ),
    ] {
        fixture.declare(&format!("[[package.metadata.nsh-npm-assets]]\n{table}\n"));
        let error = fixture.error(b"");
        assert!(error.contains(expected), "{table}: {error}");
    }
}

#[test]
fn the_declaration_is_a_list_of_tables() {
    let fixture = Fixture::new("list");
    for declaration in [
        "[package.metadata.nsh-npm-assets]\nname = \"a\"\n",
        "[package.metadata]\nnsh-npm-assets = [\"a\"]\n",
    ] {
        let error = fixture.declare(declaration).error(b"");
        assert!(
            error.contains("write [[package.metadata.nsh-npm-assets]]"),
            "{error}"
        );
    }
}

#[test]
fn an_unreadable_manifest_is_named() {
    let fixture = Fixture::new("manifest");
    let error = fixture.error(b"");
    assert!(error.starts_with("scanner: cannot read "), "{error}");
    let error = fixture.declare("<<<<<<< merge").error(b"");
    assert!(error.contains("is not TOML"), "{error}");
}

#[test]
fn declared_paths_cannot_leave_their_folders() {
    let fixture = Fixture::new("declared-paths");
    for path in ["", "../a", "a/../../b", "/a", "a//b", "./a", r"..\a", "C:a"] {
        for (files, expected) in [
            (
                format!("{{ {path:?} = \"a\" }}"),
                "is not a path inside the package",
            ),
            (format!("{{ \"a\" = {path:?} }}"), "is not an asset name"),
        ] {
            fixture.declare(&some_package(b"", &files));
            let error = fixture.error(b"");
            assert!(error.contains(expected), "{files}: {error}");
        }
    }
    for asset in ["a?b", "a#b", "a%20b"] {
        fixture.declare(&some_package(b"", &format!("{{ \"a\" = {asset:?} }}")));
        let error = fixture.error(b"");
        assert!(error.contains("is not an asset name"), "{asset}: {error}");
    }
}

#[test]
fn a_package_with_a_path_that_leaves_its_folder_is_refused() {
    for path in [
        "package/../../escaped.js",
        "../escaped.js",
        "/escaped.js",
        r"package\..\..\escaped.js",
    ] {
        let fixture = Fixture::new("escape");
        let package = tarball(&[("package/index.js", b"js"), (path, b"escaped")]);
        fixture.declare(&some_package(&package, r#"{ "index.js" = "index.js" }"#));
        assert_eq!(
            fixture.error(&package),
            format!("scanner: some-package 1.2.3: `{path}` leaves the package's folder")
        );
        assert_eq!(fixture.asset("index.js"), None);
    }
}

#[test]
fn a_listed_file_that_is_a_link_or_a_folder_is_refused() {
    for kind in [
        tar::EntryType::Symlink,
        tar::EntryType::Link,
        tar::EntryType::Directory,
    ] {
        let fixture = Fixture::new("link");
        let package = tarball_of(&[("package/index.js", kind, b"")]);
        fixture.declare(&some_package(&package, r#"{ "index.js" = "index.js" }"#));
        let error = fixture.error(&package);
        assert!(
            error.contains("index.js is a link or a folder, not a file"),
            "{kind:?}: {error}"
        );
    }
}

#[test]
fn a_file_the_package_does_not_have_is_named() {
    let fixture = Fixture::new("missing");
    let package = runtime();
    fixture.declare(&some_package(
        &package,
        r#"{ "dist/absent.wasm" = "a.wasm" }"#,
    ));
    assert_eq!(
        fixture.error(&package),
        "scanner: some-package 1.2.3 has no file dist/absent.wasm"
    );
}

#[test]
fn a_download_that_is_no_package_is_refused() {
    let fixture = Fixture::new("not-gzip");
    fixture.declare(&some_package(b"not gzip", RUNTIME_FILES));
    let error = fixture.error(b"not gzip");
    assert!(
        error.starts_with("scanner: some-package 1.2.3: cannot read the package"),
        "{error}"
    );
}

#[test]
fn two_files_cannot_share_an_asset_name() {
    let fixture = Fixture::new("shared-name");
    let package = runtime();
    let one = some_package(&package, r#"{ "dist/runtime.js" = "runtime.js" }"#);
    let other = table(
        "other",
        VERSION,
        &integrity_of(&package),
        r#"{ "dist/runtime.js" = "Runtime.js" }"#,
    );
    assert_eq!(
        fixture.declare(&format!("{one}{other}")).error(&package),
        "scanner: other 1.2.3: another file already has the asset name `Runtime.js`"
    );
    assert_eq!(fixture.downloads.get(), 0);
}

#[test]
fn an_asset_name_of_the_crates_own_assets_is_refused() {
    let fixture = Fixture::new("own-assets");
    fs::create_dir_all(fixture.build.crate_dir.join("assets")).unwrap();
    fs::write(fixture.build.crate_dir.join("assets/runtime.js"), "own").unwrap();
    let error = fixture
        .declare(&some_package(&runtime(), RUNTIME_FILES))
        .error(&runtime());
    assert!(
        error.contains("the crate's assets folder already has `runtime.js`"),
        "{error}"
    );
}

#[test]
fn a_removed_package_leaves_no_files() {
    let fixture = Fixture::new("removed");
    let package = runtime();
    fixture
        .declare(&some_package(&package, RUNTIME_FILES))
        .run(&package)
        .unwrap();
    fixture.declare("").run(&package).unwrap();
    assert!(!fixture.build.out_dir.join(ASSETS_DIR).exists());
    assert!(!fixture.generated().contains("asset:/"));
}

#[test]
fn a_failed_build_keeps_the_files_of_the_last_one() {
    let fixture = Fixture::new("kept");
    let package = runtime();
    fixture
        .declare(&some_package(&package, RUNTIME_FILES))
        .run(&package)
        .unwrap();
    let generated = fixture.generated();
    fixture
        .declare(&some_package(&package, r#"{ "absent.js" = "absent.js" }"#))
        .run(&package)
        .unwrap_err();
    assert_eq!(fixture.asset("runtime.js").unwrap(), b"js");
    assert_eq!(fixture.generated(), generated);
}

#[test]
fn docs_rs_gets_an_empty_list_without_a_download() {
    let mut fixture = Fixture::new("docs-rs");
    fixture.build.docs_rs = true;
    fixture.build.cache = None;
    fixture.declare(&some_package(&runtime(), RUNTIME_FILES));
    fixture.run(b"").unwrap();
    assert_eq!(fixture.downloads.get(), 0);
    assert!(!fixture.generated().contains("asset:/"));
}

#[test]
fn cargos_offline_variable_can_say_no() {
    assert!(is_on("true") && is_on("1"));
    assert!(!is_on("false") && !is_on("0") && !is_on(""));
}

#[test]
fn assets_have_the_kinds_nsh_gives_them() {
    for (name, kind) in [
        ("a.js", "File"),
        ("a.wasm", "File"),
        ("a", "File"),
        ("img/a.PNG", "Image"),
        ("a.svg", "Image"),
        ("fonts/a.woff2", "Font"),
    ] {
        let asset = Asset {
            name: name.into(),
            bytes: Vec::new(),
        };
        assert_eq!(asset.kind(), kind, "{name}");
    }
}

#[test]
fn http_answers_are_a_body_nothing_or_an_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = [0; 4096];
            let read = stream.read(&mut request).unwrap();
            let request = String::from_utf8_lossy(&request[..read]).into_owned();
            let (status, body) = match request.split_whitespace().nth(1) {
                Some("/there") => ("200 OK", "body"),
                Some("/broken") => ("503 Service Unavailable", ""),
                _ => ("404 Not Found", ""),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let agent = http::agent();
    let get = |path: &str| http::get(&agent, &format!("{base}{path}"));
    assert_eq!(get("/there").unwrap().unwrap(), b"body");
    assert_eq!(get("/absent").unwrap(), None);
    let error = get("/broken").unwrap_err().to_string();
    assert!(error.contains("HTTP 503"), "{error}");
}
