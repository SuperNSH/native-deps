use std::{
    collections::BTreeSet,
    env, fmt, fs,
    io::{ErrorKind, Read as _},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, anyhow, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest as _, Sha512};

use crate::http;

const METADATA_KEY: &str = "nsh-npm-assets";
const PACKAGE_KEYS: [&str; 4] = ["name", "version", "integrity", "files"];
const REGISTRY: &str = "https://registry.npmjs.org";
const GENERATED_FILE: &str = "nsh_npm_assets.rs";
const ASSETS_DIR: &str = "nsh-npm-assets";
const SHA512_BYTES: usize = 64;

const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "heic", "svg"];
const FONT_EXTENSIONS: [&str; 4] = ["ttf", "otf", "woff", "woff2"];

type Fetch<'a> = &'a dyn Fn(&str) -> anyhow::Result<Option<Vec<u8>>>;

pub fn npm_assets() -> anyhow::Result<()> {
    let agent = http::agent();
    Build::from_env()?.run(&|url| http::get(&agent, url))
}

struct Build {
    crate_name: String,
    crate_dir: PathBuf,
    out_dir: PathBuf,
    cache: Option<PathBuf>,
    offline: bool,
    docs_rs: bool,
}

struct Package {
    name: String,
    version: String,
    integrity: String,
    files: Vec<PackageFile>,
}

struct PackageFile {
    inside: String,
    asset: String,
}

struct Asset {
    name: String,
    bytes: Vec<u8>,
}

impl Build {
    fn from_env() -> anyhow::Result<Self> {
        let required = |name: &str| {
            env::var_os(name)
                .with_context(|| format!("not run by Cargo as a build script: no {name}"))
        };
        let build = Build {
            crate_name: required("CARGO_PKG_NAME")?.to_string_lossy().into_owned(),
            crate_dir: crate::crate_dir()?,
            out_dir: required("OUT_DIR")?.into(),
            cache: nsh_home().map(|home| home.join("npm-cache")),
            offline: env::var_os("CARGO_NET_OFFLINE").is_some_and(|v| is_on(&v.to_string_lossy())),
            docs_rs: env::var_os("DOCS_RS").is_some(),
        };
        println!("cargo:rerun-if-changed={}", build.manifest().display());
        println!("cargo:rerun-if-env-changed=DOCS_RS");
        Ok(build)
    }

    fn manifest(&self) -> PathBuf {
        self.crate_dir.join("Cargo.toml")
    }

    fn run(&self, fetch: Fetch) -> anyhow::Result<()> {
        self.write_assets(fetch)
            .map_err(|e| anyhow!("{}: {e:#}", self.crate_name))
    }

    fn write_assets(&self, fetch: Fetch) -> anyhow::Result<()> {
        let packages = self.declared()?;
        self.check_asset_names(&packages)?;
        let mut assets = Vec::new();
        if !self.docs_rs {
            for package in &packages {
                assets.extend(package.unpack(&self.tarball(package, fetch)?)?);
            }
        }
        self.replace_assets(&assets)?;
        let listed = self.generated(&assets)?;
        write_atomically(&self.out_dir.join(GENERATED_FILE), listed.as_bytes())
    }

    fn declared(&self) -> anyhow::Result<Vec<Package>> {
        let manifest = self.manifest();
        let text = fs::read_to_string(&manifest)
            .with_context(|| format!("cannot read {}", manifest.display()))?;
        let toml: toml::Table = text
            .parse()
            .with_context(|| format!("{} is not TOML", manifest.display()))?;
        let Some(entries) = toml
            .get("package")
            .and_then(|p| p.get("metadata"))
            .and_then(|m| m.get(METADATA_KEY))
        else {
            return Ok(Vec::new());
        };
        entries
            .as_array()
            .and_then(|list| list.iter().map(toml::Value::as_table).collect::<Option<Vec<_>>>())
            .with_context(|| {
                format!("`{METADATA_KEY}` is a list of tables: write [[package.metadata.{METADATA_KEY}]]")
            })?
            .into_iter()
            .map(Package::parse)
            .collect()
    }

    fn check_asset_names(&self, packages: &[Package]) -> anyhow::Result<()> {
        let mut taken = BTreeSet::new();
        for package in packages {
            for PackageFile { asset, .. } in &package.files {
                ensure!(
                    taken.insert(asset.to_lowercase()),
                    "{package}: another file already has the asset name `{asset}`"
                );
                ensure!(
                    !self.crate_dir.join("assets").join(asset).exists(),
                    "{package}: the crate's assets folder already has `{asset}`"
                );
            }
        }
        Ok(())
    }

    fn tarball(&self, package: &Package, fetch: Fetch) -> anyhow::Result<Vec<u8>> {
        let cache = self
            .cache
            .as_deref()
            .context("no home directory to keep npm packages in: set NSH_HOME")?;
        let cached = cache.join(package.cache_name());
        let kept = match fs::read(&cached) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", cached.display())),
        };
        match kept {
            Some(bytes) if integrity_of(&bytes) == package.integrity => return Ok(bytes),
            Some(bytes) if self.offline => bail!(
                "{package}: {} does not match \"integrity\" in Cargo.toml and this build is offline; \
                 build once with a network\n  expected {}\n  got      {}",
                cached.display(),
                package.integrity,
                integrity_of(&bytes)
            ),
            None if self.offline => bail!(
                "{package} is not in {} and this build is offline; build once with a network",
                cache.display()
            ),
            _ => {}
        }
        let url = package.url();
        let bytes = fetch(&url)
            .with_context(|| format!("{package}: cannot download it"))?
            .with_context(|| {
                format!("{package} is not in the npm registry: {url} was not found")
            })?;
        let got = integrity_of(&bytes);
        ensure!(
            got == package.integrity,
            "{package}: the download does not match \"integrity\" in Cargo.toml\n  expected {}\n  got      {got}",
            package.integrity
        );
        fs::create_dir_all(cache).with_context(|| format!("cannot create {}", cache.display()))?;
        write_atomically(&cached, &bytes)?;
        Ok(bytes)
    }

    fn replace_assets(&self, assets: &[Asset]) -> anyhow::Result<()> {
        let staged = self.out_dir.join(format!("{ASSETS_DIR}.new"));
        remove_dir(&staged)?;
        for asset in assets {
            let path = asset.path_in(&staged);
            path.parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::write(&path, &asset.bytes))
                .with_context(|| format!("cannot write {}", path.display()))?;
        }
        let assets_dir = self.out_dir.join(ASSETS_DIR);
        remove_dir(&assets_dir)?;
        if !assets.is_empty() {
            fs::rename(&staged, &assets_dir)
                .with_context(|| format!("cannot write {}", assets_dir.display()))?;
        }
        Ok(())
    }

    fn generated(&self, assets: &[Asset]) -> anyhow::Result<String> {
        let mut text = String::from("{\n    const FILES: &[::nsh_core::element::AssetFile] = &[\n");
        for asset in assets {
            let path = asset.path_in(&self.out_dir.join(ASSETS_DIR));
            let source = path
                .to_str()
                .with_context(|| format!("the path {} is not UTF-8", path.display()))?;
            let uri = format!("asset:/@{}/{}", self.crate_name, asset.name);
            text.push_str(&format!(
                "        ::nsh_core::element::AssetFile {{\n            \
                 uri: {uri:?},\n            \
                 source: ::nsh_core::__asset_source!({source:?}),\n            \
                 kind: ::nsh_core::element::AssetKind::{},\n        }},\n",
                asset.kind()
            ));
        }
        text.push_str("    ];\n    FILES\n}\n");
        Ok(text)
    }
}

impl fmt::Display for Package {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} {}", self.name, self.version)
    }
}

impl Package {
    fn parse(entry: &toml::Table) -> anyhow::Result<Self> {
        let name = entry
            .get("name")
            .and_then(toml::Value::as_str)
            .with_context(|| format!("a [[package.metadata.{METADATA_KEY}]] has no \"name\""))?;
        ensure!(
            is_package_name(name),
            "`{name}` is not the name of an npm package"
        );
        if let Some(key) = entry.keys().find(|k| !PACKAGE_KEYS.contains(&k.as_str())) {
            bail!(
                "{name}: `{key}` is not something nsh-native-deps reads ({})",
                PACKAGE_KEYS.map(|k| format!("`{k}`")).join(", ")
            );
        }
        let text = |key: &str| {
            entry
                .get(key)
                .and_then(toml::Value::as_str)
                .with_context(|| format!("{name}: \"{key}\" is missing, or is not a string"))
        };
        let version = text("version")?;
        ensure!(
            is_exact_version(version),
            "{name}: version \"{version}\" is not exact; write one, such as \"1.2.3\""
        );
        let integrity = text("integrity")?;
        ensure!(
            is_sha512(integrity),
            "{name} {version}: \"integrity\" is not one npm SHA-512 (\"sha512-...\"); \
             `npm view {name}@{version} dist.integrity` prints it"
        );
        let files = entry
            .get("files")
            .and_then(toml::Value::as_table)
            .filter(|files| !files.is_empty())
            .with_context(|| {
                format!("{name} {version}: \"files\" names no file; write {{ \"file in the package\" = \"asset name\" }}")
            })?
            .iter()
            .map(|(inside, asset)| {
                let asset = asset
                    .as_str()
                    .with_context(|| format!("{name} {version}: the asset name of `{inside}` is not a string"))?;
                ensure!(
                    is_inner_path(inside),
                    "{name} {version}: `{inside}` is not a path inside the package"
                );
                ensure!(
                    is_inner_path(asset) && !asset.contains(['?', '#', '%']),
                    "{name} {version}: `{asset}` is not an asset name"
                );
                Ok(PackageFile {
                    inside: inside.clone(),
                    asset: asset.to_owned(),
                })
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Package {
            name: name.to_owned(),
            version: version.to_owned(),
            integrity: integrity.to_owned(),
            files,
        })
    }

    fn url(&self) -> String {
        let Package { name, version, .. } = self;
        let unscoped = name.rsplit('/').next().unwrap_or(name);
        format!("{REGISTRY}/{name}/-/{unscoped}-{version}.tgz")
    }

    fn cache_name(&self) -> String {
        format!("{}-{}.tgz", self.name.replace('/', "+"), self.version)
    }

    fn unpack(&self, tarball: &[u8]) -> anyhow::Result<Vec<Asset>> {
        let mut found: Vec<Option<Vec<u8>>> = self.files.iter().map(|_| None).collect();
        let unreadable = || format!("{self}: cannot read the package");
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tarball));
        for entry in archive.entries().with_context(unreadable)? {
            let mut entry = entry.with_context(unreadable)?;
            let path = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            ensure!(
                !path.starts_with(['/', '\\']) && path.split(['/', '\\']).all(|part| part != ".."),
                "{self}: `{path}` leaves the package's folder"
            );
            let Some(at) = path
                .split_once('/')
                .and_then(|(_, inside)| self.files.iter().position(|f| f.inside == inside))
            else {
                continue;
            };
            ensure!(
                entry.header().entry_type().is_file(),
                "{self}: {} is a link or a folder, not a file",
                self.files[at].inside
            );
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).with_context(unreadable)?;
            found[at] = Some(bytes);
        }
        self.files
            .iter()
            .zip(found)
            .map(|(file, bytes)| {
                Ok(Asset {
                    name: file.asset.clone(),
                    bytes: bytes.with_context(|| format!("{self} has no file {}", file.inside))?,
                })
            })
            .collect()
    }
}

impl Asset {
    fn path_in(&self, dir: &Path) -> PathBuf {
        let mut path = dir.to_owned();
        path.extend(self.name.split('/'));
        path
    }

    fn kind(&self) -> &'static str {
        let extension = Path::new(&self.name)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
            "Image"
        } else if FONT_EXTENSIONS.contains(&extension.as_str()) {
            "Font"
        } else {
            "File"
        }
    }
}

fn nsh_home() -> Option<PathBuf> {
    let set = |name: &str| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let user_home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    set("NSH_HOME").or_else(|| set(user_home).map(|home| home.join(".nsh")))
}

fn is_on(value: &str) -> bool {
    !matches!(value, "" | "0" | "false")
}

fn is_package_name(name: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
    };
    match name.strip_prefix('@') {
        Some(scoped) => scoped
            .split_once('/')
            .is_some_and(|(scope, name)| is_part(scope) && is_part(name)),
        None => is_part(name),
    }
}

fn is_exact_version(version: &str) -> bool {
    let (numbers, prerelease) = match version.split_once('-') {
        Some((numbers, prerelease)) => (numbers, Some(prerelease)),
        None => (version, None),
    };
    let numbers: Vec<&str> = numbers.split('.').collect();
    numbers.len() == 3
        && numbers.iter().all(|n| {
            !n.is_empty()
                && n.chars().all(|c| c.is_ascii_digit())
                && (*n == "0" || !n.starts_with('0'))
        })
        && prerelease.is_none_or(|p| {
            p.split('.').all(|part| {
                !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
        })
}

fn is_sha512(integrity: &str) -> bool {
    integrity
        .strip_prefix("sha512-")
        .and_then(|hash| STANDARD.decode(hash).ok())
        .is_some_and(|hash| hash.len() == SHA512_BYTES)
}

fn integrity_of(bytes: &[u8]) -> String {
    format!("sha512-{}", STANDARD.encode(Sha512::digest(bytes)))
}

fn is_inner_path(path: &str) -> bool {
    path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !path.contains(|c: char| matches!(c, '\\' | ':') || c.is_control())
}

fn remove_dir(dir: &Path) -> anyhow::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            Err(e).with_context(|| format!("cannot remove {}", dir.display()))
        }
        _ => Ok(()),
    }
}

fn write_atomically(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_nanos());
    let mut partial = path.as_os_str().to_owned();
    partial.push(format!(".{}-{nanos}.partial", std::process::id()));
    let partial = PathBuf::from(partial);
    fs::write(&partial, bytes)
        .and_then(|()| fs::rename(&partial, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&partial);
        })
        .with_context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
mod tests;
