use std::{collections::BTreeMap, fs, path::PathBuf};

use nsh_native_deps::maven::{Coordinate, Source};

#[derive(Default)]
pub struct Fake(pub BTreeMap<String, Vec<u8>>);

impl Source for Fake {
    fn get(&mut self, path: &str) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self.0.get(path).cloned())
    }
    fn describe(&self, path: &str) -> String {
        format!("fake/{path}")
    }
}

impl Fake {
    pub fn pom(&mut self, g: &str, a: &str, v: &str, body: &str) -> &mut Self {
        let path = format!("{}/{a}/{v}/{a}-{v}.pom", g.replace('.', "/"));
        let xml = format!(
            "<project><groupId>{g}</groupId><artifactId>{a}</artifactId><version>{v}</version>{body}</project>"
        );
        self.0.insert(path, xml.into_bytes());
        self
    }
    pub fn put(&mut self, path: &str, bytes: &[u8]) -> &mut Self {
        self.0.insert(path.to_owned(), bytes.to_vec());
        self
    }
}

pub fn coordinate(text: &str) -> Coordinate {
    text.parse().unwrap()
}

pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nsh-native-deps-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}
