//! Data sources (connections): saved, without passwords, in
//! `<data dir>/databases.json`, shared by every project and never written into
//! one. Passwords live in the macOS login Keychain.

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use serde::Deserialize;
use serde::Serialize;

use crate::driver::ConnectionParams;
use crate::driver::DbKind;

/// The Keychain service the passwords are stored under; the account is the source's id.
const KEYCHAIN_SERVICE: &str = "intelliED.database";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataSource {
    pub id: String,
    pub name: String,
    pub kind: DbKind,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub user: String,
    /// PostgreSQL's database; for MySQL and ClickHouse the default database (may be empty).
    #[serde(default)]
    pub database: String,
}

impl DataSource {
    pub fn params(&self, password: Option<String>) -> ConnectionParams {
        ConnectionParams {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            password,
            database: self.database.clone(),
        }
    }

    /// `user@host:port/database`, for the tree's muted detail.
    pub fn detail(&self) -> String {
        let mut detail = String::new();
        if !self.user.is_empty() {
            detail.push_str(&self.user);
            detail.push('@');
        }
        detail.push_str(&self.host);
        if !self.host.starts_with("http") {
            write!(detail, ":{}", self.port).ok();
        }
        if !self.database.is_empty() {
            detail.push('/');
            detail.push_str(&self.database);
        }
        detail
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataSources {
    pub sources: Vec<DataSource>,
}

impl DataSources {
    pub fn file_path() -> PathBuf {
        paths::data_dir().join("databases.json")
    }

    /// Reads the saved sources; a missing or unreadable file gives none.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self)?).with_context(|| format!("writing {}", path.display()))
    }

    /// Adds `source`, or replaces the one with its id, keeping the order.
    pub fn upsert(&mut self, source: DataSource) {
        match self.sources.iter_mut().find(|existing| existing.id == source.id) {
            Some(existing) => *existing = source,
            None => self.sources.push(source),
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.sources.retain(|source| source.id != id);
    }

    pub fn get(&self, id: &str) -> Option<&DataSource> {
        self.sources.iter().find(|source| source.id == id)
    }
}

/// A new source id, unique among `existing`.
pub fn new_id(existing: &DataSources, now_millis: u128) -> String {
    let mut n = now_millis;
    loop {
        let id = format!("ds-{n}");
        if existing.get(&id).is_none() {
            return id;
        }
        n += 1;
    }
}

/// `security` arguments that store a source's password (replacing an old one).
pub fn keychain_store_args(id: &str, password: &str) -> Vec<String> {
    ["add-generic-password", "-U", "-s", KEYCHAIN_SERVICE, "-a", id, "-w", password].map(String::from).to_vec()
}

pub fn keychain_read_args(id: &str) -> Vec<String> {
    ["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", id, "-w"].map(String::from).to_vec()
}

pub fn keychain_delete_args(id: &str) -> Vec<String> {
    ["delete-generic-password", "-s", KEYCHAIN_SERVICE, "-a", id].map(String::from).to_vec()
}

async fn security(args: Vec<String>) -> Result<std::process::Output> {
    async_macos::command::new_command("/usr/bin/security").args(&args).output().await.context("running security")
}

/// The source's saved password; `None` when it has none.
pub async fn read_password(id: String) -> Option<String> {
    let output = security(keychain_read_args(&id)).await.ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim_end_matches('\n').to_string())
}

/// Saves the password, or removes it when empty.
pub async fn store_password(id: String, password: String) -> Result<()> {
    if password.is_empty() {
        security(keychain_delete_args(&id)).await.ok();
        return Ok(());
    }
    let output = security(keychain_store_args(&id, &password)).await?;
    anyhow::ensure!(output.status.success(), "saving the password: {}", String::from_utf8_lossy(&output.stderr));
    Ok(())
}

pub async fn delete_password(id: String) {
    security(keychain_delete_args(&id)).await.ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str) -> DataSource {
        DataSource {
            id: id.into(),
            name: format!("db {id}"),
            kind: DbKind::Postgres,
            host: "localhost".into(),
            port: 5432,
            user: "sam".into(),
            database: "app".into(),
        }
    }

    #[test]
    fn test_upsert_remove_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("databases.json");
        assert_eq!(DataSources::load(&path), DataSources::default());
        let mut sources = DataSources::default();
        sources.upsert(source("a"));
        sources.upsert(source("b"));
        sources.upsert(DataSource { name: "renamed".into(), ..source("a") });
        assert_eq!(sources.sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["renamed", "db b"]);
        sources.save(&path).unwrap();
        assert_eq!(DataSources::load(&path), sources);
        sources.remove("a");
        assert_eq!(sources.sources.len(), 1);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(DataSources::load(&path), DataSources::default());
    }

    #[test]
    fn test_new_id_skips_taken_ids() {
        let mut sources = DataSources::default();
        sources.upsert(source("ds-5"));
        assert_eq!(new_id(&sources, 5), "ds-6");
        assert_eq!(new_id(&sources, 7), "ds-7");
    }

    #[test]
    fn test_detail() {
        assert_eq!(source("a").detail(), "sam@localhost:5432/app");
        let clickhouse = DataSource {
            kind: DbKind::ClickHouse,
            host: "https://ch.example".into(),
            user: String::new(),
            database: String::new(),
            ..source("c")
        };
        assert_eq!(clickhouse.detail(), "https://ch.example");
    }

    #[test]
    fn test_keychain_args() {
        assert_eq!(
            keychain_read_args("ds-1"),
            ["find-generic-password", "-s", "intelliED.database", "-a", "ds-1", "-w"]
        );
        assert_eq!(keychain_store_args("ds-1", "pw")[..2], ["add-generic-password", "-U"]);
        assert_eq!(keychain_delete_args("ds-1")[0], "delete-generic-password");
    }
}
