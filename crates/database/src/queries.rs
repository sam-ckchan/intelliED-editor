//! Saved queries: `<data dir>/queries/<pg|mysql|clickhouse>/<name>.sql`, outside every project so
//! git never sees them. The first line says which data source the query belongs to, by id and never
//! by address or password.

use std::io::ErrorKind;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use serde::Deserialize;
use serde::Serialize;

use crate::driver::DbKind;
use crate::source::DataSource;
use crate::source::DataSources;

const HEADER: &str = "-- intelliED: ";

/// Where a saved query runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// The data source's id.
    pub source: String,
    /// The PostgreSQL database the console was connected to; the others switch databases in SQL.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub database: String,
}

impl Target {
    pub fn new(source: &DataSource) -> Self {
        let database = if source.kind == DbKind::Postgres { source.database.clone() } else { String::new() };
        Self { source: source.id.clone(), database }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedQuery {
    pub kind: DbKind,
    pub path: PathBuf,
    /// `None` for a file put in the folder by hand.
    pub target: Option<Target>,
}

impl SavedQuery {
    pub fn name(&self) -> String {
        name(&self.path)
    }

    /// Whether to list the query under `source`: the one it was saved from or, when that is gone or
    /// was never known, every source of its kind.
    pub fn belongs_to(&self, source: &DataSource, sources: &DataSources) -> bool {
        let owner = self.target.as_ref().and_then(|target| sources.get(&target.source));
        self.kind == source.kind
            && owner.filter(|owner| owner.kind == self.kind).is_none_or(|owner| owner.id == source.id)
    }
}

/// A query's name: its file's, without `.sql`.
pub fn name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn root_dir() -> PathBuf {
    paths::data_dir().join("queries")
}

const fn folder(kind: DbKind) -> &'static str {
    match kind {
        DbKind::Postgres => "pg",
        DbKind::MySql => "mysql",
        DbKind::ClickHouse => "clickhouse",
    }
}

/// The saved queries of every kind, by name.
pub fn list(root: &Path) -> Vec<SavedQuery> {
    let mut queries = Vec::new();
    for kind in DbKind::ALL {
        let Ok(entries) = std::fs::read_dir(root.join(folder(kind))) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.extension().is_some_and(|extension| extension == "sql")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                queries.push(SavedQuery { kind, target: parse(&text).0, path });
            }
        }
    }
    queries.sort_by_cached_key(|query| query.name().to_lowercase());
    queries
}

/// Splits a file into where it runs and its SQL.
pub fn parse(text: &str) -> (Option<Target>, &str) {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    match first.strip_prefix(HEADER).and_then(|json| serde_json::from_str(json).ok()) {
        Some(target) => (Some(target), rest),
        None => (None, text),
    }
}

/// The file's text for `sql`.
pub fn render(target: &Target, sql: &str) -> Result<String> {
    Ok(format!("{HEADER}{}\n{sql}", serde_json::to_string(target)?))
}

/// The file name for a typed name, or why it can't be one.
fn file_name(name: &str) -> Result<String> {
    let name = name.trim();
    let name = name.strip_suffix(".sql").unwrap_or(name);
    anyhow::ensure!(!name.is_empty(), "Name is required");
    anyhow::ensure!(
        !name.starts_with('.') && !name.contains(['/', ':', '\n']),
        "A name can't have / or : or start with a dot"
    );
    Ok(format!("{name}.sql"))
}

/// Saves a new query, never over an existing one, whichever data source that belongs to.
pub fn create(root: &Path, kind: DbKind, name: &str, text: &str) -> Result<PathBuf> {
    let file_name = file_name(name)?;
    let dir = root.join(folder(kind));
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(file_name);
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut file) => file.write_all(text.as_bytes())?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            anyhow::bail!("A {} query with this name already exists", kind.label())
        }
        Err(error) => return Err(error).with_context(|| format!("writing {}", path.display())),
    }
    Ok(path)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    Saved,
    /// Deleted or renamed meanwhile; not created again.
    Gone,
    /// Changed by something else since `last`; left alone.
    Changed,
}

/// Writes `text` over a saved query last seen as `last`; `force` does so even if it changed on disk.
pub fn update(path: &Path, last: &str, text: &str, force: bool) -> Result<Update> {
    let on_disk = match std::fs::read_to_string(path) {
        Ok(on_disk) => on_disk,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Update::Gone),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    if on_disk != last && !force {
        return Ok(Update::Changed);
    }
    if on_disk != text {
        std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(Update::Saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, kind: DbKind) -> DataSource {
        DataSource {
            id: id.into(),
            name: format!("db {id}"),
            kind,
            host: "db.secret-host".into(),
            port: 5432,
            user: "sam".into(),
            database: "app".into(),
        }
    }

    #[test]
    fn test_file_text_names_the_source_but_not_its_address() {
        let target = Target::new(&source("ds-1", DbKind::Postgres));
        let text = render(&target, "SELECT 1;\n").unwrap();
        assert_eq!(text, "-- intelliED: {\"source\":\"ds-1\",\"database\":\"app\"}\nSELECT 1;\n");
        assert_eq!(parse(&text), (Some(target), "SELECT 1;\n"));
        // MySQL and ClickHouse follow the data source's own default database.
        assert_eq!(Target::new(&source("ds-2", DbKind::MySql)).database, "");
        // A file written by hand, also with a broken first line, is all SQL.
        assert_eq!(parse("SELECT 1"), (None, "SELECT 1"));
        assert_eq!(parse("-- intelliED: x\nSELECT 1"), (None, "-- intelliED: x\nSELECT 1"));
    }

    #[test]
    fn test_create_list_and_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(list(root).is_empty());
        let text = render(&Target::new(&source("a", DbKind::Postgres)), "SELECT 1").unwrap();
        let path = create(root, DbKind::Postgres, " Users ", &text).unwrap();
        assert_eq!(path, root.join("pg/Users.sql"));
        // The same name from another PostgreSQL source is refused, whatever its case; another kind is fine.
        create(root, DbKind::Postgres, "Users.sql", "x").unwrap_err();
        create(root, DbKind::ClickHouse, "Users", "SELECT 2").unwrap();
        create(root, DbKind::MySql, "active", "SELECT 3").unwrap();
        std::fs::write(root.join("pg/notes.txt"), "x").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

        let queries = list(root);
        assert_eq!(
            queries.iter().map(|query| (query.name(), query.kind)).collect::<Vec<_>>(),
            [
                ("active".to_string(), DbKind::MySql),
                ("Users".to_string(), DbKind::Postgres),
                ("Users".to_string(), DbKind::ClickHouse)
            ]
        );
        assert_eq!(queries[1].target.as_ref().unwrap().source, "a");
        assert_eq!(queries[2].target, None);
    }

    #[test]
    fn test_file_name() {
        assert_eq!(file_name(" daily report ").unwrap(), "daily report.sql");
        assert_eq!(file_name("a.b.sql").unwrap(), "a.b.sql");
        for bad in ["", " ", ".sql", ".hidden", "../x", "a/b", "a:b"] {
            assert!(file_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn test_belongs_to() {
        let mut sources = DataSources::default();
        for (id, kind) in [("a", DbKind::Postgres), ("b", DbKind::Postgres), ("m", DbKind::MySql)] {
            sources.upsert(source(id, kind));
        }
        let shown = |target: Option<&str>| {
            let target = target.map(|id| Target { source: id.into(), database: String::new() });
            let query = SavedQuery { kind: DbKind::Postgres, path: "q.sql".into(), target };
            sources
                .sources
                .iter()
                .filter(|source| query.belongs_to(source, &sources))
                .map(|source| source.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(Some("b")), ["b"]);
        // By hand, from a deleted source, or from one that is another kind now.
        assert_eq!(shown(None), ["a", "b"]);
        assert_eq!(shown(Some("gone")), ["a", "b"]);
        assert_eq!(shown(Some("m")), ["a", "b"]);
    }

    #[test]
    fn test_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("q.sql");
        assert_eq!(update(&path, "", "x", true).unwrap(), Update::Gone);
        assert!(!path.exists());
        std::fs::write(&path, "one").unwrap();
        assert_eq!(update(&path, "one", "two", false).unwrap(), Update::Saved);
        std::fs::write(&path, "other").unwrap();
        assert_eq!(update(&path, "two", "three", false).unwrap(), Update::Changed);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "other");
        assert_eq!(update(&path, "two", "three", true).unwrap(), Update::Saved);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "three");
    }
}
