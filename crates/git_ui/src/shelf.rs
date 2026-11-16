//! IntelliJ's shelf: changes saved as patch files in
//! `<common git dir>/intellied/shelf/<id>.patch` and rolled back from the
//! working tree, apart from git's stash. A shelf file is a plain patch with a
//! `Subject:` header line (its name), which `git apply` skips.

use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;

const SUBJECT: &str = "Subject: ";
const DIFF_HEADER: &str = "diff --git a/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShelvedChangelist {
    /// Unix milliseconds when shelved; also the file name.
    pub id: u64,
    pub name: String,
    pub files: Vec<String>,
    pub path: PathBuf,
}

pub(crate) fn shelf_dir(common_dir: &Path) -> PathBuf {
    common_dir.join("intellied").join("shelf")
}

/// The shelf file's contents: the name header, then the patch.
pub(crate) fn shelf_contents(name: &str, patch: &str) -> String {
    let name = name.lines().next().unwrap_or_default().trim();
    format!("{SUBJECT}{name}\n\n{patch}")
}

/// Name and changed files of a shelf file's contents.
pub(crate) fn parse_shelf(contents: &str) -> (String, Vec<String>) {
    let name = contents.lines().next().and_then(|line| line.strip_prefix(SUBJECT)).unwrap_or_default().to_string();
    let files = contents.lines().filter_map(|line| line.strip_prefix(DIFF_HEADER)).map(diff_header_path).collect();
    (name, files)
}

/// The path of a rename-free `diff --git a/<path> b/<path>` header, given what
/// follows `a/`: both halves are the same path.
fn diff_header_path(rest: &str) -> String {
    let path_len = rest.len().saturating_sub(3) / 2;
    match (rest.get(..path_len), rest.get(path_len..path_len + 3)) {
        (Some(path), Some(" b/")) => path.to_string(),
        _ => rest.to_string(),
    }
}

/// Shelved changelists, newest first.
pub(crate) fn load_shelf(dir: &Path) -> Vec<ShelvedChangelist> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut shelf: Vec<_> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let id = path.file_stem()?.to_str()?.parse::<u64>().ok()?;
            if path.extension()? != "patch" {
                return None;
            }
            let (name, files) = parse_shelf(&std::fs::read_to_string(&path).ok()?);
            Some(ShelvedChangelist { id, name, files, path })
        })
        .collect();
    shelf.sort_by_key(|shelved| std::cmp::Reverse(shelved.id));
    shelf
}

/// Writes a new shelf file and returns its path; `id` is bumped past existing files.
pub(crate) fn write_shelf(dir: &Path, mut id: u64, name: &str, patch: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {dir:?}"))?;
    loop {
        let path = dir.join(format!("{id}.patch"));
        if !path.exists() {
            std::fs::write(&path, shelf_contents(name, patch)).with_context(|| format!("writing {path:?}"))?;
            return Ok(path);
        }
        id += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/src/a b.rs b/src/a b.rs\nindex 1..2 100644\n--- a/src/a b.rs\n+++ b/src/a b.rs\n@@ -1 +1 @@\n-x\n+diff --git a/fake b/fake\ndiff --git a/new.txt b/new.txt\nnew file mode 100644\n";

    #[test]
    fn test_parse_shelf() {
        let (name, files) = parse_shelf(&shelf_contents(" fix tests \nsecond line", PATCH));
        assert_eq!(name, "fix tests");
        // A `+diff --git` content line is not a header.
        assert_eq!(files, ["src/a b.rs", "new.txt"]);
        assert_eq!(parse_shelf("no header"), (String::new(), vec![]));
    }

    #[test]
    fn test_diff_header_path() {
        assert_eq!(diff_header_path("x b/x"), "x");
        assert_eq!(diff_header_path("odd"), "odd");
        assert_eq!(diff_header_path(""), "");
    }

    #[test]
    fn test_write_and_load_shelf_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf_dir(dir.path());
        assert!(load_shelf(&shelf).is_empty());
        let first = write_shelf(&shelf, 5, "first", PATCH).unwrap();
        let second = write_shelf(&shelf, 5, "second", PATCH).unwrap();
        assert_eq!(second.file_name().unwrap(), "6.patch");
        std::fs::write(shelf.join("notes.txt"), "x").unwrap();
        let loaded = load_shelf(&shelf);
        assert_eq!(loaded.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["second", "first"]);
        assert_eq!(loaded[1].path, first);
        assert_eq!(loaded[0].files.len(), 2);
    }
}
