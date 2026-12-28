//! Makes again what `nsh package` made from the app before `embed` changed
//! it, so that no package of it lacks the libraries. The layouts are the
//! ones `nsh` writes (`nsh-cli` `package.rs`, `linux_pkg.rs`,
//! `linux_store.rs`, `windows.rs`, `msix.rs`).

use std::{
    ffi::OsStr,
    fs,
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use md5::Md5;
use sha2::{Digest as _, Sha256};

use nsh_native_deps::desktop::{DesktopTarget, Os};

use crate::embed::run;

#[derive(Debug, Default)]
pub struct Report {
    pub made: Vec<PathBuf>,
    pub notes: Vec<String>,
    pub failures: Vec<String>,
}

impl Report {
    /// Replaces `path` with what `build` writes. A failure removes the old
    /// file too: it lacks what `embed` added.
    fn replace(&mut self, path: &Path, build: impl FnOnce(&Path) -> anyhow::Result<()>) {
        match replace(path, build) {
            Ok(()) => self.made.push(path.to_owned()),
            Err(error) => {
                let _ = fs::remove_file(path);
                self.failures.push(format!(
                    "{}: not made again, and removed as it lacks the libraries: {error:#}",
                    path.display()
                ));
            }
        }
    }

    pub fn finish(&self) -> anyhow::Result<()> {
        if !self.failures.is_empty() {
            bail!("{}", self.failures.join("\n"));
        }
        Ok(())
    }
}

fn replace(path: &Path, build: impl FnOnce(&Path) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let parent = path.parent().context("a package is in a directory")?;
    let staging = parent.join(".nsh-native-deps-repack");
    fs::create_dir_all(&staging)?;
    let new = staging.join(path.file_name().context("a package has a name")?);
    let _ = fs::remove_file(&new);
    let done = build(&new).and_then(|()| {
        fs::rename(&new, path).with_context(|| format!("move {} into place", path.display()))
    });
    let _ = fs::remove_dir_all(&staging);
    done
}

fn parent_of(path: &Path) -> PathBuf {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_owned(),
        _ => PathBuf::from("."),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub name: String,
    pub id: String,
    pub version: String,
}

impl App {
    /// From the `nsh/app.json` of a Linux or Windows package directory.
    pub fn read(dir: &Path) -> Option<App> {
        let text = fs::read(dir.join("nsh").join("app.json")).ok()?;
        let json: serde_json::Value = serde_json::from_slice(&text).ok()?;
        let field = |k: &str| json[k].as_str().map(str::to_owned);
        Some(App {
            name: field("name")?,
            id: field("id")?,
            version: field("version").unwrap_or_else(|| "1.0.0".into()),
        })
    }

    /// The executable `nsh` names after the app on Linux.
    pub fn executable_name(&self) -> String {
        let executable: String = self
            .name
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        if executable.is_empty() {
            "App".to_owned()
        } else {
            executable
        }
    }
}

/// The name of the archive the updater's feed serves.
pub fn update_archive(name: &str, version: &str, platform: &str, extension: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("{name}-{version}-{platform}.{extension}")
}

fn deb_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9' | '+' | '-' | '.') => c,
            _ => '-',
        })
        .collect();
    while out.starts_with(['-', '+', '.']) {
        out.remove(0);
    }
    if out.len() < 2 {
        out.insert_str(0, "app");
    }
    out
}

fn deb_version(version: &str) -> String {
    version.replacen('-', "~", 1).replace('-', ".")
}

fn tar_gz(archive: &Path, parent: &Path, name: &OsStr) -> anyhow::Result<()> {
    let output = Command::new("tar")
        .env("COPYFILE_DISABLE", "1")
        .arg("-czf")
        .arg(archive)
        .arg("-C")
        .arg(parent)
        .arg(name)
        .output()
        .context("run tar")?;
    if !output.status.success() {
        bail!(
            "tar failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

fn zip_dir(dir: &Path, root: &str, archive: &Path) -> anyhow::Result<()> {
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut writer = zip::ZipWriter::new(fs::File::create(archive)?);
    let mut pending = vec![(dir.to_owned(), root.to_owned())];
    while let Some((dir, prefix)) = pending.pop() {
        writer.add_directory(format!("{prefix}/"), options)?;
        let mut entries = fs::read_dir(&dir)
            .with_context(|| format!("read {}", dir.display()))?
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                pending.push((entry.path(), name));
            } else {
                writer.start_file(name, options)?;
                io::copy(&mut fs::File::open(entry.path())?, &mut writer)?;
            }
        }
    }
    writer.finish()?;
    Ok(())
}

/// The files under `dir`, `/`-separated and relative to it, sorted.
fn files_under(dir: &Path) -> anyhow::Result<Vec<String>> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> anyhow::Result<()> {
        for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|n| anyhow::anyhow!("{} is not UTF-8", n.to_string_lossy()))?;
            let path = format!("{prefix}{name}");
            if entry.path().is_dir() {
                walk(&entry.path(), &format!("{path}/"), out)?;
            } else {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out)?;
    out.sort();
    Ok(out)
}

/// A path a Linux package installs, relative to `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Node {
    path: String,
    kind: Kind,
    mode: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Dir,
    File(Vec<u8>),
    Link(String),
}

impl Node {
    fn size(&self) -> u64 {
        match &self.kind {
            Kind::Dir => 0,
            Kind::File(data) => data.len() as u64,
            Kind::Link(to) => to.len() as u64,
        }
    }

    fn full_mode(&self) -> u32 {
        self.mode
            | match self.kind {
                Kind::Dir => 0o040000,
                Kind::File(_) => 0o100000,
                Kind::Link(_) => 0o120000,
            }
    }
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    if meta.permissions().mode() & 0o111 != 0 {
        0o755
    } else {
        0o644
    }
}

#[cfg(not(unix))]
fn mode_of(_: &fs::Metadata) -> u32 {
    0o644
}

/// What `/usr/lib/<id>` holds: the package directory but for the files that
/// are installed under `/usr/share`.
fn installed(dir: &Path, app: &App) -> anyhow::Result<Vec<Node>> {
    fn walk(dir: &Path, prefix: &str, skip: &[String], out: &mut Vec<Node>) -> anyhow::Result<()> {
        for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if skip.iter().any(|s| *s == name) {
                continue;
            }
            let path = format!("{prefix}/{name}");
            let meta = fs::symlink_metadata(entry.path())?;
            let (kind, mode) = if meta.file_type().is_symlink() {
                let to = fs::read_link(entry.path())?;
                (Kind::Link(to.to_string_lossy().replace('\\', "/")), 0o755)
            } else if meta.is_dir() {
                (Kind::Dir, 0o755)
            } else {
                (Kind::File(fs::read(entry.path())?), mode_of(&meta))
            };
            let is_dir = kind == Kind::Dir;
            out.push(Node {
                path: path.clone(),
                kind,
                mode,
            });
            if is_dir {
                walk(&entry.path(), &path, &[], out)?;
            }
        }
        Ok(())
    }
    let root = format!("usr/lib/{}", app.id);
    let skip = ["desktop", "png", "metainfo.xml"].map(|e| format!("{}.{e}", app.id));
    let mut out = vec![Node {
        path: root.clone(),
        kind: Kind::Dir,
        mode: 0o755,
    }];
    walk(dir, &root, &skip, &mut out)?;
    Ok(out)
}

/// `old` with what is under `/usr/lib/<id>` taken from the directory.
fn reinstalled(old: Vec<Node>, dir: &Path, app: &App) -> anyhow::Result<Vec<Node>> {
    let root = format!("usr/lib/{}", app.id);
    let below = format!("{root}/");
    if !old.iter().any(|n| n.path.starts_with(&below)) {
        bail!("it installs nothing in /{root}: not a package `nsh` made of this app");
    }
    let mut nodes: Vec<Node> = old
        .into_iter()
        .filter(|n| n.path != root && !n.path.starts_with(&below))
        .collect();
    nodes.extend(installed(dir, app)?);
    nodes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(nodes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn ar_members(bytes: &[u8]) -> anyhow::Result<Vec<(String, u64, Vec<u8>)>> {
    let mut rest = bytes
        .strip_prefix(b"!<arch>\n")
        .context("not a Debian package")?;
    let mut members = Vec::new();
    while rest.len() >= 60 {
        let text =
            |from: usize, to: usize| String::from_utf8_lossy(&rest[from..to]).trim().to_owned();
        let name = text(0, 16).trim_end_matches('/').to_owned();
        let mtime = text(16, 28).parse().unwrap_or(0);
        let size: usize = text(48, 58)
            .parse()
            .context("an ar member without a size")?;
        let body = rest.get(60..60 + size).context("a cut Debian package")?;
        members.push((name, mtime, body.to_vec()));
        rest = &rest[(60 + size + size % 2).min(rest.len())..];
    }
    Ok(members)
}

fn ar_bytes(members: &[(String, u64, Vec<u8>)]) -> anyhow::Result<Vec<u8>> {
    let mut out = b"!<arch>\n".to_vec();
    for (name, mtime, body) in members {
        writeln!(
            out,
            "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`",
            name,
            mtime,
            0,
            0,
            "100644",
            body.len()
        )?;
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(b'\n');
        }
    }
    Ok(out)
}

fn read_tar_gz(bytes: &[u8]) -> anyhow::Result<Vec<Node>> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let mut nodes = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().into_owned();
        let path = path
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_owned();
        let mode = entry.header().mode()?;
        let kind = match entry.header().entry_type() {
            tar::EntryType::Directory => Kind::Dir,
            tar::EntryType::Symlink => Kind::Link(
                entry
                    .link_name()?
                    .context("a link without a target")?
                    .to_string_lossy()
                    .into_owned(),
            ),
            tar::EntryType::Regular => {
                let mut data = Vec::new();
                entry.read_to_end(&mut data)?;
                Kind::File(data)
            }
            other => bail!("{path}: an entry of type {other:?}, which `nsh` does not write"),
        };
        nodes.push(Node { path, kind, mode });
    }
    Ok(nodes)
}

fn write_tar_gz(mtime: u64, nodes: &[Node]) -> anyhow::Result<Vec<u8>> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let mut tar = tar::Builder::new(gz);
    for node in nodes {
        let mut header = tar::Header::new_gnu();
        header.set_mode(node.mode);
        header.set_mtime(mtime);
        header.set_uid(0);
        header.set_gid(0);
        header.set_username("root")?;
        header.set_groupname("root")?;
        let path = &node.path;
        match &node.kind {
            Kind::Dir => {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_size(0);
                tar.append_data(&mut header, format!("{path}/"), io::empty())?;
            }
            Kind::File(data) => {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_size(data.len() as u64);
                tar.append_data(&mut header, path, data.as_slice())?;
            }
            Kind::Link(to) => {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_size(0);
                tar.append_link(&mut header, path, to)?;
            }
        }
    }
    Ok(tar.into_inner()?.finish()?)
}

fn rewrite_deb(old: &[u8], dir: &Path, app: &App) -> anyhow::Result<Vec<u8>> {
    let mut members = ar_members(old)?;
    let position = |members: &[(String, u64, Vec<u8>)], name: &str| {
        members
            .iter()
            .position(|m| m.0 == name)
            .with_context(|| format!("it has no {name}: not a package `nsh` made"))
    };
    let data_at = position(&members, "data.tar.gz")?;
    let control_at = position(&members, "control.tar.gz")?;
    let mtime = members[data_at].1;
    let nodes = reinstalled(read_tar_gz(&members[data_at].2)?, dir, app)?;
    let installed_size: u64 = nodes.iter().map(|n| n.size().div_ceil(1024).max(1)).sum();
    let md5sums: String = nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::File(data) => Some(format!("{}  {}\n", hex(&Md5::digest(data)), n.path)),
            _ => None,
        })
        .collect();
    let mut control = read_tar_gz(&members[control_at].2)?;
    for node in &mut control {
        let Kind::File(data) = &mut node.kind else {
            continue;
        };
        match node.path.as_str() {
            "md5sums" => *data = md5sums.clone().into_bytes(),
            "control" => {
                let text: String = String::from_utf8_lossy(data)
                    .lines()
                    .map(|line| {
                        if line.starts_with("Installed-Size:") {
                            format!("Installed-Size: {installed_size}\n")
                        } else {
                            format!("{line}\n")
                        }
                    })
                    .collect();
                *data = text.into_bytes();
            }
            _ => {}
        }
    }
    members[control_at].2 = write_tar_gz(mtime, &control)?;
    members[data_at].2 = write_tar_gz(mtime, &nodes)?;
    ar_bytes(&members)
}

const RPM_CHAR: u32 = 1;
const RPM_INT8: u32 = 2;
const RPM_INT16: u32 = 3;
const RPM_INT32: u32 = 4;
const RPM_INT64: u32 = 5;
const RPM_STRING: u32 = 6;
const RPM_BIN: u32 = 7;
const RPM_STRING_ARRAY: u32 = 8;
const RPM_I18NSTRING: u32 = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tag {
    tag: u32,
    kind: u32,
    count: u32,
    data: Vec<u8>,
}

impl Tag {
    fn int16(tag: u32, values: &[u16]) -> Tag {
        Tag {
            tag,
            kind: RPM_INT16,
            count: values.len() as u32,
            data: values.iter().flat_map(|v| v.to_be_bytes()).collect(),
        }
    }

    fn int32(tag: u32, values: &[u32]) -> Tag {
        Tag {
            tag,
            kind: RPM_INT32,
            count: values.len() as u32,
            data: values.iter().flat_map(|v| v.to_be_bytes()).collect(),
        }
    }

    fn strings(tag: u32, values: &[String]) -> Tag {
        Tag {
            tag,
            kind: RPM_STRING_ARRAY,
            count: values.len() as u32,
            data: values.iter().flat_map(|v| v.bytes().chain([0])).collect(),
        }
    }

    fn string(tag: u32, value: &str) -> Tag {
        Tag {
            tag,
            kind: RPM_STRING,
            count: 1,
            data: value.bytes().chain([0]).collect(),
        }
    }

    fn text(&self) -> String {
        let end = self
            .data
            .iter()
            .position(|b| *b == 0)
            .unwrap_or(self.data.len());
        String::from_utf8_lossy(&self.data[..end]).into_owned()
    }
}

/// The tags of the header `bytes` begin with (its region tag left out), and
/// the header's length.
fn parse_header(bytes: &[u8]) -> anyhow::Result<(Vec<Tag>, usize)> {
    let u32_at = |at: usize| -> anyhow::Result<u32> {
        let four = bytes.get(at..at + 4).context("a cut RPM header")?;
        Ok(u32::from_be_bytes(four.try_into()?))
    };
    if !bytes.starts_with(&[0x8e, 0xad, 0xe8, 0x01]) {
        bail!("not an RPM header");
    }
    let entries = u32_at(8)? as usize;
    let size = u32_at(12)? as usize;
    let data_at = entries
        .checked_mul(16)
        .and_then(|n| n.checked_add(16))
        .context("a cut RPM header")?;
    let store = bytes
        .get(data_at..data_at.saturating_add(size))
        .context("a cut RPM header")?;
    let mut tags = Vec::new();
    for i in 0..entries {
        let at = 16 + i * 16;
        let (tag, kind, offset, count) = (
            u32_at(at)?,
            u32_at(at + 4)?,
            u32_at(at + 8)?,
            u32_at(at + 12)?,
        );
        if (61..=63).contains(&tag) {
            continue;
        }
        let from = store.get(offset as usize..).context("a cut RPM header")?;
        let n = count as usize;
        let length = match kind {
            RPM_CHAR | RPM_INT8 | RPM_BIN => n,
            RPM_INT16 => n * 2,
            RPM_INT32 => n * 4,
            RPM_INT64 => n * 8,
            RPM_STRING | RPM_STRING_ARRAY | RPM_I18NSTRING => {
                let strings = if kind == RPM_STRING { 1 } else { n };
                let mut length = 0;
                for _ in 0..strings {
                    let end = from
                        .get(length..)
                        .and_then(|rest| rest.iter().position(|b| *b == 0))
                        .context("a cut RPM string")?;
                    length += end + 1;
                }
                length
            }
            other => bail!("an RPM tag of the unknown type {other}"),
        };
        tags.push(Tag {
            tag,
            kind,
            count,
            data: from.get(..length).context("a cut RPM header")?.to_vec(),
        });
    }
    Ok((tags, data_at + size))
}

fn write_header(region: u32, mut tags: Vec<Tag>) -> Vec<u8> {
    tags.sort_by_key(|t| t.tag);
    let mut index = Vec::new();
    let mut data: Vec<u8> = Vec::new();
    let entry = |index: &mut Vec<u8>, tag: u32, kind: u32, offset: usize, count: u32| {
        for n in [tag, kind, offset as u32, count] {
            index.extend_from_slice(&n.to_be_bytes());
        }
    };
    for tag in &tags {
        let align = match tag.kind {
            RPM_INT16 => 2,
            RPM_INT32 => 4,
            RPM_INT64 => 8,
            _ => 1,
        };
        while !data.len().is_multiple_of(align) {
            data.push(0);
        }
        entry(&mut index, tag.tag, tag.kind, data.len(), tag.count);
        data.extend_from_slice(&tag.data);
    }
    let entries = tags.len() + 1;
    let trailer = data.len();
    let mut region_entry = Vec::new();
    entry(&mut region_entry, region, RPM_BIN, trailer, 16);
    let back = (-(entries as i32 * 16)) as u32 as usize;
    entry(&mut data, region, RPM_BIN, back, 16);
    let mut out = vec![0x8e, 0xad, 0xe8, 0x01, 0, 0, 0, 0];
    out.extend_from_slice(&(entries as u32).to_be_bytes());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&region_entry);
    out.extend_from_slice(&index);
    out.extend_from_slice(&data);
    out
}

fn read_cpio(bytes: &[u8]) -> anyhow::Result<Vec<Node>> {
    let mut at = 0;
    let mut nodes = Vec::new();
    loop {
        let header = bytes.get(at..at + 110).context("a cut RPM payload")?;
        if &header[..6] != b"070701" {
            bail!("the payload is not a newc cpio archive");
        }
        let field = |i: usize| -> anyhow::Result<u32> {
            let text = std::str::from_utf8(&header[6 + i * 8..14 + i * 8])?;
            Ok(u32::from_str_radix(text, 16)?)
        };
        let (mode, size, name_size) = (field(1)?, field(6)? as usize, field(11)? as usize);
        let name = bytes
            .get(at + 110..at + 110 + name_size.saturating_sub(1))
            .context("a cut RPM payload")?;
        let name = String::from_utf8_lossy(name).into_owned();
        at += (110 + name_size).next_multiple_of(4);
        if name == "TRAILER!!!" {
            return Ok(nodes);
        }
        let data = bytes.get(at..at + size).context("a cut RPM payload")?;
        at += size.next_multiple_of(4);
        let kind = match mode & 0o170000 {
            0o040000 => Kind::Dir,
            0o120000 => Kind::Link(String::from_utf8_lossy(data).into_owned()),
            _ => Kind::File(data.to_vec()),
        };
        nodes.push(Node {
            path: name
                .trim_start_matches("./")
                .trim_start_matches('/')
                .to_owned(),
            kind,
            mode: mode & 0o7777,
        });
    }
}

fn write_cpio(mut out: impl io::Write, nodes: &[Node], mtime: u64) -> io::Result<usize> {
    let mut size = 0;
    let mut put = |ino: usize, mode: u32, nlink: u32, name: &str, data: &[u8]| -> io::Result<()> {
        let mut header = b"070701".to_vec();
        for n in [
            ino as u32,
            mode,
            0,
            0,
            nlink,
            mtime as u32,
            data.len() as u32,
            0,
            0,
            0,
            0,
            name.len() as u32 + 1,
            0,
        ] {
            write!(&mut header, "{n:08x}")?;
        }
        header.extend_from_slice(name.as_bytes());
        header.push(0);
        header.resize(header.len().next_multiple_of(4), 0);
        out.write_all(&header)?;
        out.write_all(data)?;
        let padded = data.len().next_multiple_of(4);
        out.write_all(&[0; 3][..padded - data.len()])?;
        size += header.len() + padded;
        Ok(())
    };
    for (i, node) in nodes.iter().enumerate() {
        let data: &[u8] = match &node.kind {
            Kind::Dir => &[],
            Kind::File(data) => data,
            Kind::Link(to) => to.as_bytes(),
        };
        let nlink = if node.kind == Kind::Dir { 2 } else { 1 };
        put(
            i + 1,
            node.full_mode(),
            nlink,
            &format!("./{}", node.path),
            data,
        )?;
    }
    put(0, 0, 1, "TRAILER!!!", &[])?;
    Ok(size)
}

/// File tags `nsh` does not write, which would no longer match the files.
const UNKNOWN_FILE_TAGS: &[u32] = &[1045, 1140, 1141, 1143, 1144, 1147, 5008, 5009, 5010];

/// The RPM with new files, and whether it was GPG signed.
fn rewrite_rpm(old: &[u8], dir: &Path, app: &App) -> anyhow::Result<(Vec<u8>, bool)> {
    if old.len() < 96 || !old.starts_with(&[0xed, 0xab, 0xee, 0xdb]) {
        bail!("not an RPM package");
    }
    let (signature, length) = parse_header(&old[96..])?;
    let gpg = signature
        .iter()
        .any(|t| [267, 268, 1002, 1005].contains(&t.tag));
    let header_at = 96 + length.next_multiple_of(8);
    let (mut tags, header_length) =
        parse_header(old.get(header_at..).context("a cut RPM package")?)?;
    if tags.iter().any(|t| UNKNOWN_FILE_TAGS.contains(&t.tag)) {
        bail!("it has file tags `nsh` does not write: build it again yourself");
    }
    let tag = |tags: &[Tag], n: u32| tags.iter().find(|t| t.tag == n).cloned();
    if tag(&tags, 1125).is_some_and(|t| t.text() != "gzip") {
        bail!("its payload is not gzipped: not a package `nsh` made");
    }
    let mtime = tag(&tags, 1006)
        .and_then(|t| t.data.get(..4).and_then(|b| b.try_into().ok()))
        .map_or(0, u32::from_be_bytes);
    let mut cpio = Vec::new();
    flate2::read::GzDecoder::new(&old[header_at + header_length..]).read_to_end(&mut cpio)?;
    let nodes = reinstalled(read_cpio(&cpio)?, dir, app)?;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let raw_size = write_cpio(&mut gz, &nodes, u64::from(mtime))?;
    let payload = gz.finish()?;

    let mut dirnames: Vec<String> = Vec::new();
    let mut dirindexes = Vec::new();
    let mut basenames = Vec::new();
    for node in &nodes {
        let (parent, base) = node.path.rsplit_once('/').unwrap_or(("", &node.path));
        let parent = if parent.is_empty() {
            "/".to_owned()
        } else {
            format!("/{parent}/")
        };
        let i = dirnames
            .iter()
            .position(|d| *d == parent)
            .unwrap_or_else(|| {
                dirnames.push(parent);
                dirnames.len() - 1
            });
        dirindexes.push(i as u32);
        basenames.push(base.to_owned());
    }
    let n = nodes.len();
    let each = |s: &str| vec![s.to_owned(); n];
    let total: u64 = nodes.iter().map(Node::size).sum();
    let files = [
        Tag::int32(1009, &[total as u32]),
        Tag::int32(
            1028,
            &nodes.iter().map(|f| f.size() as u32).collect::<Vec<_>>(),
        ),
        Tag::int16(
            1030,
            &nodes
                .iter()
                .map(|f| f.full_mode() as u16)
                .collect::<Vec<_>>(),
        ),
        Tag::int16(1033, &vec![0; n]),
        Tag::int32(1034, &vec![mtime; n]),
        Tag::strings(
            1035,
            &nodes
                .iter()
                .map(|f| match &f.kind {
                    Kind::File(data) => hex(&Sha256::digest(data)),
                    _ => String::new(),
                })
                .collect::<Vec<_>>(),
        ),
        Tag::strings(
            1036,
            &nodes
                .iter()
                .map(|f| match &f.kind {
                    Kind::Link(to) => to.clone(),
                    _ => String::new(),
                })
                .collect::<Vec<_>>(),
        ),
        Tag::int32(1037, &vec![0; n]),
        Tag::strings(1039, &each("root")),
        Tag::strings(1040, &each("root")),
        Tag::int32(1095, &vec![1; n]),
        Tag::int32(1096, &(1..=n as u32).collect::<Vec<_>>()),
        Tag::strings(1097, &each("")),
        Tag::int32(1116, &dirindexes),
        Tag::strings(1117, &basenames),
        Tag::strings(1118, &dirnames),
        Tag::strings(5092, &[hex(&Sha256::digest(&payload))]),
    ];
    let new: Vec<u32> = files.iter().map(|t| t.tag).collect();
    tags.retain(|t| !new.contains(&t.tag));
    tags.extend(files);
    let header = write_header(63, tags);

    let mut md5 = Md5::new();
    md5.update(&header);
    md5.update(&payload);
    let signature = write_header(
        62,
        vec![
            Tag::string(273, &hex(&Sha256::digest(&header))),
            Tag::int32(1000, &[(header.len() + payload.len()) as u32]),
            Tag {
                tag: 1004,
                kind: RPM_BIN,
                count: 16,
                data: md5.finalize().to_vec(),
            },
            Tag::int32(1007, &[raw_size as u32]),
        ],
    );
    let mut out = old[..96].to_vec();
    out.extend_from_slice(&signature);
    while !out.len().is_multiple_of(8) {
        out.push(0);
    }
    out.extend_from_slice(&header);
    out.extend_from_slice(&payload);
    Ok((out, gpg))
}

const BLOCK: usize = 64 * 1024;
const DOS_DATE: u32 = 0x0021_0000;
const MSIX_SIGNATURE: &str = "AppxSignature.p7x";
const LOGOS: [&str; 3] = [
    "Assets/Square150x150Logo.png",
    "Assets/Square44x44Logo.png",
    "Assets/StoreLogo.png",
];

fn part_name(path: &str) -> String {
    let mut out = String::new();
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn content_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("exe" | "dll") => "application/x-msdownload",
        Some("png") => "image/png",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("ico") => "image/vnd.microsoft.icon",
        Some("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

struct Entry {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
}

fn offset(out: &[u8]) -> anyhow::Result<u32> {
    u32::try_from(out.len()).context("the app is over 4 GiB, too large for an MSIX package here")
}

fn stored(out: &mut Vec<u8>, name: &str, data: &[u8]) -> anyhow::Result<Entry> {
    let at = offset(out)?;
    let size = u32::try_from(data.len()).with_context(|| format!("{name} is over 4 GiB"))?;
    let mut crc = flate2::Crc::new();
    crc.update(data);
    let crc = crc.sum();
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&DOS_DATE.to_le_bytes());
    for n in [crc, size, size] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(data);
    Ok(Entry {
        name: name.to_owned(),
        crc,
        size,
        offset: at,
    })
}

/// An MSIX package of `parts` (the manifest last of them): a ZIP of stored
/// entries with its block map and content types, as `nsh` writes it.
fn msix_bytes(parts: &[(String, Vec<u8>)]) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut entries = Vec::new();
    let mut block_map = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<BlockMap xmlns=\"http://schemas.microsoft.com/appx/2010/blockmap\" HashMethod=\"http://www.w3.org/2001/04/xmlenc#sha256\">\n",
    );
    let mut defaults = std::collections::BTreeMap::new();
    let mut overrides = Vec::new();
    for (path, data) in parts {
        let name = part_name(path);
        let header = 30 + name.len();
        entries.push(stored(&mut out, &name, data)?);
        block_map.push_str(&format!(
            "  <File Name=\"{}\" Size=\"{}\" LfhSize=\"{header}\">\n",
            xml(&path.replace('/', "\\")),
            data.len()
        ));
        for block in data.chunks(BLOCK) {
            block_map.push_str(&format!(
                "    <Block Hash=\"{}\"/>\n",
                STANDARD.encode(Sha256::digest(block))
            ));
        }
        block_map.push_str("  </File>\n");
        if path == "AppxManifest.xml" {
            continue;
        }
        match path
            .rsplit_once('/')
            .map_or(path.as_str(), |(_, f)| f)
            .rsplit_once('.')
        {
            Some((_, ext)) if !ext.is_empty() => {
                defaults
                    .entry(ext.to_ascii_lowercase())
                    .or_insert_with(|| content_type(path));
            }
            _ => overrides.push((format!("/{name}"), content_type(path))),
        }
    }
    block_map.push_str("</BlockMap>\n");
    entries.push(stored(&mut out, "AppxBlockMap.xml", block_map.as_bytes())?);
    let mut types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
    );
    for (ext, ty) in defaults {
        types.push_str(&format!(
            "<Default Extension=\"{}\" ContentType=\"{ty}\"/>",
            xml(&ext)
        ));
    }
    for (part, ty) in overrides {
        types.push_str(&format!(
            "<Override PartName=\"{}\" ContentType=\"{ty}\"/>",
            xml(&part)
        ));
    }
    types.push_str(
        "<Override PartName=\"/AppxManifest.xml\" ContentType=\"application/vnd.ms-appx.manifest+xml\"/><Override PartName=\"/AppxBlockMap.xml\" ContentType=\"application/vnd.ms-appx.blockmap+xml\"/></Types>",
    );
    entries.push(stored(&mut out, "[Content_Types].xml", types.as_bytes())?);
    let start = offset(&out)?;
    for e in &entries {
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        for n in [e.crc, e.size, e.size] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        out.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0; 12]);
        out.extend_from_slice(&e.offset.to_le_bytes());
        out.extend_from_slice(e.name.as_bytes());
    }
    let size = offset(&out)? - start;
    let count = u16::try_from(entries.len()).context("too many files for an MSIX package")?;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

fn msix_is_signed(msix: &Path) -> anyhow::Result<bool> {
    let archive = zip::ZipArchive::new(fs::File::open(msix)?)?;
    Ok(archive.index_for_name(MSIX_SIGNATURE).is_some())
}

/// The package `old` with its app files taken from `dir`; its manifest and
/// logos stay.
fn rewrite_msix(old: &Path, dir: &Path) -> anyhow::Result<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(fs::File::open(old)?)?;
    let files = files_under(dir)?;
    let mut parts = Vec::new();
    for path in &files {
        parts.push((path.clone(), fs::read(dir.join(path))?));
    }
    let mut manifest = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.into_owned();
        let logo = LOGOS.contains(&name.as_str()) && !files.contains(&name);
        if name == "AppxManifest.xml" || logo {
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            if logo {
                parts.push((name, data));
            } else {
                manifest = Some((name, data));
            }
        }
    }
    parts.push(manifest.context("it has no AppxManifest.xml")?);
    msix_bytes(&parts)
}

fn signtool() -> PathBuf {
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("signtool.exe"))
        .find(|p| p.is_file());
    let in_kits = || {
        let base = PathBuf::from(std::env::var_os("ProgramFiles(x86)")?)
            .join("Windows Kits")
            .join("10")
            .join("bin");
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        fs::read_dir(base)
            .ok()?
            .flatten()
            .map(|e| e.path().join(arch).join("signtool.exe"))
            .filter(|p| p.is_file())
            .max()
    };
    on_path
        .or_else(in_kits)
        .unwrap_or_else(|| PathBuf::from("signtool"))
}

/// Signs `msix` with the certificate `cert` (`.pfx`), as `nsh` does.
fn sign_msix(msix: &Path, cert: &str) -> anyhow::Result<()> {
    let password = std::env::var("NSH_WINDOWS_CERT_PASSWORD").ok();
    let mut command;
    let signed = msix.with_extension("signed.msix");
    if cfg!(windows) {
        command = Command::new(signtool());
        command.args(["sign", "/fd", "SHA256", "/f", cert]);
        if let Some(password) = &password {
            command.arg("/p").arg(password);
        }
        command.arg(msix);
    } else {
        command = Command::new("osslsigncode");
        command.args(["sign", "-h", "sha256", "-pkcs12", cert]);
        if let Some(password) = &password {
            command.arg("-pass").arg(password);
        }
        command.arg("-in").arg(msix).arg("-out").arg(&signed);
    }
    let output = command
        .output()
        .context("run signtool (Windows SDK) or osslsigncode (2.6 or newer)")?;
    if !output.status.success() {
        bail!(
            "signing failed (the certificate's subject must equal windows.publisher): {}{}",
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    if !cfg!(windows) {
        fs::rename(&signed, msix)?;
    }
    Ok(())
}

fn which(tool: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(tool))
        .find(|p| p.is_file())
}

fn appimage(dir: &Path, app: &App, stem: &str, arch: &str, report: &mut Report) {
    let parent = parent_of(dir);
    let appdir = parent.join(format!("{stem}.AppDir"));
    let image = parent.join(format!("{stem}-{arch}.AppImage"));
    if !appdir.is_dir() {
        if image.is_file() {
            let _ = fs::remove_file(&image);
            report.failures.push(format!(
                "{}: removed, as it lacks the libraries and {} it was made of is gone",
                image.display(),
                appdir.display()
            ));
        }
        return;
    }
    let updated = update_appdir(dir, &appdir, app);
    if let Err(error) = updated {
        let _ = fs::remove_file(&image);
        report
            .failures
            .push(format!("{}: {error:#}", appdir.display()));
        return;
    }
    if !image.is_file() {
        report.made.push(appdir);
        return;
    }
    report.replace(&image, |new| {
        let tool = std::env::var_os("NSH_APPIMAGETOOL")
            .map(PathBuf::from)
            .or_else(|| which("appimagetool"))
            .context("appimagetool is not on PATH, and NSH_APPIMAGETOOL is not set")?;
        let output = Command::new(tool)
            .env("ARCH", arch)
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .arg("--no-appstream")
            .arg(&appdir)
            .arg(new)
            .output()
            .context("run appimagetool")?;
        if !output.status.success() {
            bail!(
                "appimagetool failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    });
}

fn update_appdir(dir: &Path, appdir: &Path, app: &App) -> anyhow::Result<()> {
    let lib = appdir.join("usr/lib").join(&app.id);
    if !lib.is_dir() {
        bail!("it has no usr/lib/{}: not an AppDir `nsh` made", app.id);
    }
    fs::remove_dir_all(&lib)?;
    for node in installed(dir, app)? {
        let path = appdir.join(&node.path);
        match node.kind {
            Kind::Dir => fs::create_dir_all(&path)?,
            Kind::File(data) => {
                fs::write(&path, data)?;
                set_mode(&path, node.mode)?;
            }
            Kind::Link(to) => symlink(&to, &path)?,
        }
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn symlink(to: &str, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(to, link)
}

#[cfg(not(unix))]
fn symlink(_: &str, _: &Path) -> io::Result<()> {
    Err(io::Error::other("a symbolic link cannot be made here"))
}

fn flatpak(dir: &Path, app: &App, stem: &str, report: &mut Report) {
    let parent = parent_of(dir);
    let bundle = parent.join(format!("{stem}.flatpak"));
    if !bundle.is_file() {
        return;
    }
    let work = parent.join("flatpak");
    let manifest = work.join(format!("{}.yml", app.id));
    report.replace(&bundle, |new| {
        if !manifest.is_file() {
            bail!("{} is gone", manifest.display());
        }
        let builder = which("flatpak-builder").context("flatpak-builder is not installed")?;
        let tool = which("flatpak").context("flatpak is not installed")?;
        let repo = work.join("repo");
        let build = work.join("build");
        // why: flatpak-builder's cache key for an archive given by path leaves out its content.
        let status = Command::new(builder)
            .args([
                "--user",
                "--install-deps-from=flathub",
                "--force-clean",
                "--disable-cache",
            ])
            .arg(format!("--repo={}", repo.display()))
            .arg(&build)
            .arg(&manifest)
            .status()
            .context("run flatpak-builder")?;
        if !status.success() {
            bail!("flatpak-builder failed");
        }
        let missing = flatpak_lacks(dir, &build, &app.id)?;
        if !missing.is_empty() {
            bail!(
                "flatpak-builder built the app without {}",
                missing.join(", ")
            );
        }
        let status = Command::new(tool)
            .arg("build-bundle")
            .arg(&repo)
            .arg(new)
            .arg(&app.id)
            .status()
            .context("run flatpak build-bundle")?;
        if !status.success() {
            bail!("flatpak build-bundle failed");
        }
        Ok(())
    });
}

fn flatpak_lacks(dir: &Path, build: &Path, id: &str) -> anyhow::Result<Vec<String>> {
    let lib = build.join("files/lib").join(id);
    let mut missing = files_under(dir)?;
    missing.retain(|path| {
        (path.ends_with(".so") || path.contains(".so.")) && !lib.join(path).is_file()
    });
    Ok(missing)
}

fn installer(dir: &Path, stem: &str, iscc: Option<PathBuf>, report: &mut Report) {
    let parent = parent_of(dir);
    let script = parent.join(format!("{stem}.iss"));
    if !script.is_file() {
        return;
    }
    let setup = parent.join(format!("{stem}-setup.exe"));
    let had = setup.is_file();
    let Some(iscc) = iscc else {
        if had {
            let _ = fs::remove_file(&setup);
            report.failures.push(format!(
                "{}: removed, as it lacks the libraries and Inno Setup's ISCC.exe was not found",
                setup.display()
            ));
        } else {
            report.notes.push(format!(
                "{} installs the directory: compile it with Inno Setup's ISCC.exe for an \
                 installer with the libraries",
                script.display()
            ));
        }
        return;
    };
    let _ = fs::remove_file(&setup);
    let output = std::path::absolute(&parent)
        .context("an absolute path")
        .and_then(|out| {
            run(
                &iscc.to_string_lossy(),
                &[
                    "/Qp".as_ref(),
                    format!("/O{}", out.display()).as_ref(),
                    script.as_os_str(),
                ],
            )
        });
    match output {
        Ok(_) if setup.is_file() => report.made.push(setup),
        Ok(_) => report
            .failures
            .push(format!("Inno Setup made no {}", setup.display())),
        Err(error) => report.failures.push(format!("{error:#}")),
    }
}

/// Makes again every package beside the Linux or Windows package directory
/// `dir` that was made from it. `sign` is the `.pfx` of an MSIX package.
pub fn desktop(
    dir: &Path,
    target: DesktopTarget,
    sign: Option<&str>,
    iscc: Option<PathBuf>,
) -> anyhow::Result<Report> {
    let dir = std::path::absolute(dir)?;
    let parent = parent_of(&dir);
    let name = dir.file_name().context("a package has a name")?.to_owned();
    let stem = name.to_string_lossy().into_owned();
    let app = App::read(&dir);
    let mut report = Report::default();
    let extension = match target.os {
        Os::Linux => "tar.gz",
        Os::Windows => "zip",
    };
    let os = match target.os {
        Os::Linux => "linux",
        Os::Windows => "windows",
    };
    let archive = parent.join(format!("{stem}.{extension}"));
    let pack = |new: &Path| match target.os {
        Os::Linux => tar_gz(new, &parent, &name),
        Os::Windows => zip_dir(&dir, &stem, new),
    };
    if archive.is_file() {
        report.replace(&archive, pack);
    }
    let Some(app) = app else {
        installer(&dir, &stem, iscc, &mut report);
        return Ok(report);
    };
    let update = parent.join(update_archive(
        &app.name,
        &app.version,
        &format!("{os}-{}", target.arch),
        extension,
    ));
    if update.is_file() {
        report.replace(&update, pack);
    }
    match target.os {
        Os::Linux => {
            let (deb_arch, rpm_arch) = match target.arch {
                "x86_64" => ("amd64", "x86_64"),
                _ => ("arm64", "aarch64"),
            };
            let (package, version) = (deb_name(&app.name), deb_version(&app.version));
            let deb = parent.join(format!("{package}_{version}_{deb_arch}.deb"));
            if deb.is_file() {
                let old = fs::read(&deb)?;
                report.replace(&deb, |new| {
                    Ok(fs::write(new, rewrite_deb(&old, &dir, &app)?)?)
                });
            }
            let rpm = parent.join(format!("{package}-{version}-1.{rpm_arch}.rpm"));
            if rpm.is_file() {
                let old = fs::read(&rpm)?;
                let mut signed = false;
                report.replace(&rpm, |new| {
                    let (bytes, gpg) = rewrite_rpm(&old, &dir, &app)?;
                    signed = gpg;
                    Ok(fs::write(new, bytes)?)
                });
                if signed {
                    report
                        .notes
                        .push(format!("{} was GPG signed: sign it again", rpm.display()));
                }
            }
            appimage(&dir, &app, &stem, target.arch, &mut report);
            flatpak(&dir, &app, &stem, &mut report);
        }
        Os::Windows => {
            installer(&dir, &stem, iscc, &mut report);
            let msix = parent.join(format!("{stem}.msix"));
            if msix.is_file() {
                let signed = msix_is_signed(&msix);
                report.replace(&msix, |new| {
                    if signed? && sign.is_none() {
                        bail!(
                            "the package was signed: pass --sign <cert.pfx> (its password in \
                             NSH_WINDOWS_CERT_PASSWORD) and run `nsh package` and `embed` again"
                        );
                    }
                    fs::write(new, rewrite_msix(&msix, &dir)?)?;
                    if let Some(cert) = sign {
                        sign_msix(new, cert)?;
                    }
                    Ok(())
                });
            }
        }
    }
    if report.made.contains(&update) {
        report.notes.push(MANIFEST_NOTE.to_owned());
    }
    Ok(report)
}

const MANIFEST_NOTE: &str = "the update archive changed: a latest.json written before this \
                             has the old checksum, so run `nsh update-manifest` (again)";

/// The installer identity `pkgutil --check-signature` names first, `None`
/// for an unsigned package.
pub fn installer_identity(pkgutil: &str) -> Option<String> {
    pkgutil
        .lines()
        .find_map(|line| line.trim().strip_prefix("1. "))
        .map(|name| name.trim().to_owned())
}

/// Makes again the update archives and the Mac App Store package of the
/// macOS app `app`.
pub fn macos(app: &Path, installer_sign: Option<&str>) -> anyhow::Result<Report> {
    let app = std::path::absolute(app)?;
    let parent = parent_of(&app);
    let file = app.file_name().context("an app has a name")?.to_owned();
    let name = app
        .file_stem()
        .context("an app has a name")?
        .to_string_lossy()
        .into_owned();
    let info = plist::Value::from_file(app.join("Contents/Info.plist"))?;
    let version = info
        .as_dictionary()
        .and_then(|d| d.get("CFBundleShortVersionString"))
        .and_then(plist::Value::as_string)
        .unwrap_or("1.0.0");
    let mut report = Report::default();
    for platform in ["macos-aarch64", "macos-x86_64"] {
        let archive = parent.join(update_archive(&name, version, platform, "tar.gz"));
        if archive.is_file() {
            report.replace(&archive, |new| tar_gz(new, &parent, &file));
        }
    }
    if !report.made.is_empty() {
        report.notes.push(MANIFEST_NOTE.to_owned());
    }
    let pkg = parent.join(format!("{name}.pkg"));
    if pkg.is_file() {
        let identity = installer_sign.map(str::to_owned).or_else(|| {
            let output = Command::new("pkgutil")
                .arg("--check-signature")
                .arg(&pkg)
                .output()
                .ok()?;
            installer_identity(&String::from_utf8_lossy(&output.stdout))
        });
        report.replace(&pkg, |new| {
            let mut args: Vec<&OsStr> = vec![
                "--component".as_ref(),
                app.as_os_str(),
                "/Applications".as_ref(),
            ];
            if let Some(identity) = &identity {
                args.push("--sign".as_ref());
                args.push(identity.as_ref());
            }
            args.push(new.as_os_str());
            run("productbuild", &args).map(drop)
        });
    }
    Ok(report)
}

#[cfg(test)]
mod tests;
