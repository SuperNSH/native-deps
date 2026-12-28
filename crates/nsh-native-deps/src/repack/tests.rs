use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nsh-native-deps-repack-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn app() -> App {
    App {
        name: "My Scanner".into(),
        id: "com.example.scanner".into(),
        version: "1.2.0-beta.1".into(),
    }
}

/// A package directory with a library `embed` copied into it.
fn package_dir(root: &Path) -> PathBuf {
    let dir = root.join("My Scanner");
    fs::create_dir_all(dir.join("nsh")).unwrap();
    fs::write(dir.join("MyScanner"), "elf").unwrap();
    fs::write(dir.join("com.example.scanner.desktop"), "[Desktop Entry]").unwrap();
    fs::write(dir.join("nsh/app.json"), "{}").unwrap();
    fs::write(dir.join("libscanner.so.1"), vec![7u8; 3000]).unwrap();
    dir
}

fn file(path: &str, text: &str) -> Node {
    Node {
        path: path.into(),
        kind: Kind::File(text.into()),
        mode: 0o644,
    }
}

/// What a package made before `embed` installs.
fn old_nodes() -> Vec<Node> {
    vec![
        Node {
            path: "usr/lib/com.example.scanner".into(),
            kind: Kind::Dir,
            mode: 0o755,
        },
        file("usr/lib/com.example.scanner/MyScanner", "old elf"),
        file(
            "usr/share/applications/com.example.scanner.desktop",
            "entry",
        ),
    ]
}

fn paths(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(|n| n.path.as_str()).collect()
}

const NEW_PATHS: [&str; 6] = [
    "usr/lib/com.example.scanner",
    "usr/lib/com.example.scanner/MyScanner",
    "usr/lib/com.example.scanner/libscanner.so.1",
    "usr/lib/com.example.scanner/nsh",
    "usr/lib/com.example.scanner/nsh/app.json",
    "usr/share/applications/com.example.scanner.desktop",
];

#[test]
fn packages_are_named_as_nsh_names_them() {
    assert_eq!(deb_name("My Scanner"), "my-scanner");
    assert_eq!(deb_name("+x"), "appx");
    assert_eq!(deb_version("1.2.0-beta-1"), "1.2.0~beta.1");
    assert_eq!(app().executable_name(), "MyScanner");
    assert_eq!(
        update_archive("My Scanner", "1.0.0", "linux-x86_64", "tar.gz"),
        "My-Scanner-1.0.0-linux-x86_64.tar.gz"
    );
}

#[test]
fn a_deb_gets_the_librarys_files_checksums_and_size() {
    let root = scratch("deb");
    let dir = package_dir(&root);
    let control = write_tar_gz(
        5,
        &[
            file("control", "Package: my-scanner\nInstalled-Size: 2\n"),
            file("md5sums", "stale\n"),
        ],
    )
    .unwrap();
    let deb = ar_bytes(&[
        ("debian-binary".into(), 5, b"2.0\n".to_vec()),
        ("control.tar.gz".into(), 5, control),
        (
            "data.tar.gz".into(),
            5,
            write_tar_gz(5, &old_nodes()).unwrap(),
        ),
    ])
    .unwrap();
    let new = ar_members(&rewrite_deb(&deb, &dir, &app()).unwrap()).unwrap();
    assert_eq!(
        new.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(),
        ["debian-binary", "control.tar.gz", "data.tar.gz"]
    );
    let data = read_tar_gz(&new[2].2).unwrap();
    assert_eq!(paths(&data), NEW_PATHS);
    let control = read_tar_gz(&new[1].2).unwrap();
    let text = |name: &str| match &control.iter().find(|n| n.path == name).unwrap().kind {
        Kind::File(data) => String::from_utf8(data.clone()).unwrap(),
        _ => panic!("{name} is not a file"),
    };
    assert_eq!(text("control"), "Package: my-scanner\nInstalled-Size: 8\n");
    assert!(text("md5sums").contains(&format!(
        "{}  usr/lib/com.example.scanner/libscanner.so.1\n",
        hex(&Md5::digest(vec![7u8; 3000]))
    )));
}

fn old_rpm() -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    write_cpio(&mut gz, &old_nodes(), 9).unwrap();
    let header = write_header(
        63,
        vec![
            Tag::string(1000, "my-scanner"),
            Tag::int32(1006, &[9]),
            Tag::string(1125, "gzip"),
        ],
    );
    let mut rpm = vec![0xed, 0xab, 0xee, 0xdb, 3, 0];
    rpm.resize(96, 0);
    rpm.extend(write_header(62, vec![Tag::int32(1000, &[1])]));
    rpm.resize(rpm.len().next_multiple_of(8), 0);
    rpm.extend(header);
    rpm.extend(gz.finish().unwrap());
    rpm
}

#[test]
fn an_rpm_gets_the_librarys_files_and_matching_digests() {
    let root = scratch("rpm");
    let dir = package_dir(&root);
    let (rpm, signed) = rewrite_rpm(&old_rpm(), &dir, &app()).unwrap();
    assert!(!signed);
    let (signature, length) = parse_header(&rpm[96..]).unwrap();
    let header_at = 96 + length.next_multiple_of(8);
    let (tags, header_length) = parse_header(&rpm[header_at..]).unwrap();
    let tag = |tags: &[Tag], n: u32| tags.iter().find(|t| t.tag == n).unwrap().clone();
    assert_eq!(tag(&tags, 1000).text(), "my-scanner");
    assert_eq!(tag(&tags, 1117).count, 6);
    assert_eq!(
        tag(&signature, 273).text(),
        hex(&Sha256::digest(&rpm[header_at..header_at + header_length]))
    );
    assert_eq!(
        tag(&signature, 1004).data,
        Md5::digest(&rpm[header_at..]).to_vec()
    );
    let payload = &rpm[header_at + header_length..];
    assert_eq!(tag(&tags, 5092).text(), hex(&Sha256::digest(payload)));
    let mut cpio = Vec::new();
    flate2::read::GzDecoder::new(payload)
        .read_to_end(&mut cpio)
        .unwrap();
    assert_eq!(paths(&read_cpio(&cpio).unwrap()), NEW_PATHS);
}

#[test]
fn a_package_of_another_app_is_not_rewritten() {
    let root = scratch("other");
    let dir = package_dir(&root);
    let other = App {
        id: "com.example.other".into(),
        ..app()
    };
    let error = rewrite_rpm(&old_rpm(), &dir, &other).unwrap_err();
    assert!(error.to_string().contains("installs nothing"), "{error}");
}

#[test]
fn an_msix_gets_the_library_and_keeps_its_manifest_and_logos() {
    let root = scratch("msix");
    let dir = root.join("Scanner");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Scanner.exe"), "exe").unwrap();
    let old = root.join("Scanner.msix");
    let bytes = msix_bytes(&[
        ("Scanner.exe".into(), b"old".to_vec()),
        ("Assets/StoreLogo.png".into(), b"logo".to_vec()),
        ("AppxManifest.xml".into(), b"<Package/>".to_vec()),
    ])
    .unwrap();
    fs::write(&old, bytes).unwrap();
    assert!(!msix_is_signed(&old).unwrap());
    fs::write(dir.join("scanner.dll"), "dll").unwrap();
    fs::write(&old, rewrite_msix(&old, &dir).unwrap()).unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(&old).unwrap()).unwrap();
    let mut names = Vec::new();
    let mut block_map = String::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name == "AppxBlockMap.xml" {
            entry.read_to_string(&mut block_map).unwrap();
        }
        names.push(name);
    }
    assert_eq!(
        names,
        [
            "Scanner.exe",
            "scanner.dll",
            "Assets/StoreLogo.png",
            "AppxManifest.xml",
            "AppxBlockMap.xml",
            "[Content_Types].xml",
        ]
    );
    assert!(block_map.contains("<File Name=\"scanner.dll\" Size=\"3\" LfhSize=\"41\">"));
    assert!(block_map.contains(&STANDARD.encode(Sha256::digest(b"dll"))));
}

#[test]
fn a_zip_holds_the_directories_nsh_writes() {
    let root = scratch("zip");
    let dir = root.join("Scanner");
    fs::create_dir_all(dir.join("nsh/assets")).unwrap();
    fs::write(dir.join("scanner.dll"), "dll").unwrap();
    let zip = root.join("Scanner.zip");
    zip_dir(&dir, "Scanner", &zip).unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(&zip).unwrap()).unwrap();
    let mut names = Vec::new();
    for i in 0..archive.len() {
        names.push(archive.by_index(i).unwrap().name().unwrap().into_owned());
    }
    names.sort();
    assert_eq!(
        names,
        [
            "Scanner/",
            "Scanner/nsh/",
            "Scanner/nsh/assets/",
            "Scanner/scanner.dll",
        ]
    );
}

#[test]
fn a_package_that_cannot_be_made_again_is_removed_and_reported() {
    let root = scratch("fail");
    let stale = root.join("Scanner.deb");
    fs::write(&stale, "without the library").unwrap();
    let mut report = Report::default();
    report.replace(&stale, |_| bail!("no tool"));
    assert!(!stale.exists());
    let error = report.finish().unwrap_err().to_string();
    assert!(
        error.contains("Scanner.deb") && error.contains("no tool"),
        "{error}"
    );
}

#[test]
fn a_flatpak_build_without_the_library_is_named() {
    let root = scratch("flatpak");
    let dir = package_dir(&root);
    let build = root.join("flatpak/build");
    let lib = build.join("files/lib/com.example.scanner");
    fs::create_dir_all(&lib).unwrap();
    assert_eq!(
        flatpak_lacks(&dir, &build, &app().id).unwrap(),
        ["libscanner.so.1"]
    );
    fs::write(lib.join("libscanner.so.1"), "so").unwrap();
    assert!(flatpak_lacks(&dir, &build, &app().id).unwrap().is_empty());
}

#[test]
fn the_pkgs_installer_identity_is_read_from_pkgutil() {
    let signed = "Package \"App.pkg\":\n   Status: signed\n   Certificate Chain:\n    1. Developer ID Installer: Someone (ABCDE12345)\n       Expires: 2030\n    2. Developer ID Certification Authority\n";
    assert_eq!(
        installer_identity(signed).as_deref(),
        Some("Developer ID Installer: Someone (ABCDE12345)")
    );
    assert_eq!(
        installer_identity("Package \"App.pkg\":\n   Status: no signature\n"),
        None
    );
}
