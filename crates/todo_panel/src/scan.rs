//! Finds TODO comments: the lines of the project's files that match the pattern.

use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Result;
use futures::future::join_all;
use gpui::BackgroundExecutor;
use project::ProjectPath;
use regex::Regex;
use regex::RegexBuilder;
use util::paths::PathMatcher;
use util::rel_path::RelPath;

pub(crate) const DEFAULT_PATTERN: &str = r"\b(todo|fixme)\b.*";

/// Larger files are generated or data.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_LINE_CHARS: usize = 300;
/// The panel is narrow: with more text than this before the match, the match would be out of sight.
const MAX_CHARS_BEFORE_MATCH: usize = 24;
const MAX_ITEMS_PER_FILE: usize = 1000;
const SCAN_TASKS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TodoItem {
    /// Zero-based, as is `column`, in bytes.
    pub(crate) line: u32,
    pub(crate) column: u32,
    /// The line without its indent.
    pub(crate) text: String,
    /// The match in `text`.
    pub(crate) matched: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScannedFile {
    pub(crate) path: ProjectPath,
    pub(crate) abs_path: PathBuf,
    pub(crate) items: Vec<TodoItem>,
}

/// The pattern's regex, ignoring case; an empty pattern is the default one.
pub(crate) fn pattern_regex(pattern: &str) -> Result<Regex, regex::Error> {
    let pattern = if pattern.trim().is_empty() { DEFAULT_PATTERN } else { pattern };
    RegexBuilder::new(pattern).case_insensitive(true).build()
}

/// The folders, files or globs of the comma-separated `filter`.
pub(crate) fn path_filter(filter: &str) -> Result<PathMatcher> {
    let globs = filter.split(',').map(|glob| glob.trim().trim_end_matches('/')).filter(|glob| !glob.is_empty());
    Ok(PathMatcher::new(globs)?)
}

/// Whether `path` or a folder it is in passes the filter; everything passes an empty one.
pub(crate) fn passes_filter(filter: &PathMatcher, path: &RelPath) -> bool {
    filter.sources().next().is_none() || path.ancestors().any(|path| !path.is_empty() && filter.is_match(path))
}

pub(crate) fn find_todos(text: &str, regex: &Regex) -> Vec<TodoItem> {
    text.lines()
        .enumerate()
        .filter_map(|(line_ix, line)| {
            let found = regex.find(line).filter(|found| !found.is_empty())?;
            let indent = line.len() - line.trim_start().len();
            let start = indent.min(found.start());
            let is_far = line[start..found.start()].chars().count() > MAX_CHARS_BEFORE_MATCH;
            let (prefix, start) = if is_far { ("…", found.start()) } else { ("", start) };
            let shown = line[start..].trim_end().chars().take(MAX_LINE_CHARS);
            let text: String = prefix.chars().chain(shown).collect();
            let in_text = |offset: usize| (prefix.len() + offset - start).min(text.len());
            let matched = in_text(found.start())..in_text(found.end());
            Some(TodoItem { line: line_ix as u32, column: found.start() as u32, matched, text })
        })
        .take(MAX_ITEMS_PER_FILE)
        .collect()
}

/// The file's text, unless it is large or binary.
fn read_text(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    (!bytes.contains(&0)).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// Scans `files` on several threads. Every file comes back, also without items.
pub(crate) async fn scan_files(
    files: Vec<(ProjectPath, PathBuf)>,
    regex: Regex,
    executor: BackgroundExecutor,
) -> Vec<ScannedFile> {
    let chunk_size = files.len().div_ceil(SCAN_TASKS).max(1);
    let scans = files.chunks(chunk_size).map(|chunk| {
        let (chunk, regex) = (chunk.to_vec(), regex.clone());
        executor.spawn(async move {
            let mut scanned = Vec::with_capacity(chunk.len());
            for (path, abs_path) in chunk {
                let items = read_text(&abs_path).map(|text| find_todos(&text, &regex)).unwrap_or_default();
                scanned.push(ScannedFile { path, abs_path, items });
                // Where a dropped scan stops.
                async_macos::yield_now().await;
            }
            scanned
        })
    });
    join_all(scans).await.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_todos(text: &str) -> Vec<TodoItem> {
        find_todos(text, &pattern_regex("").unwrap())
    }

    #[test]
    fn test_find_todos() {
        let todos = default_todos("class A {\n    // TODO: total  \n    int id; // fixme rounding\n    todos();\n}\n");
        assert_eq!(
            todos,
            [
                TodoItem { line: 1, column: 7, text: "// TODO: total".into(), matched: 3..14 },
                TodoItem { line: 2, column: 15, text: "int id; // fixme rounding".into(), matched: 11..25 },
            ]
        );
        assert_eq!(&todos[1].text[todos[1].matched.clone()], "fixme rounding");
        assert_eq!(default_todos("nothing\n"), []);
    }

    #[test]
    fn test_find_todos_in_long_lines() {
        let text = format!("{}TODO {}", "é ".repeat(200), "x".repeat(1000));
        let todo = &default_todos(&text)[0];
        assert!(todo.text.starts_with("…TODO x"));
        assert_eq!(todo.text.chars().count(), MAX_LINE_CHARS + 1);
        assert_eq!(todo.matched, "…".len()..todo.text.len());
        assert_eq!(todo.column as usize, text.find("TODO").unwrap());
    }

    #[test]
    fn test_find_todos_matching_trailing_spaces() {
        let todo = &find_todos("abc  ", &pattern_regex(r"\s+$").unwrap())[0];
        assert_eq!((todo.text.as_str(), todo.matched.clone()), ("abc", 3..3));
    }

    #[test]
    fn test_pattern_regex() {
        assert!(pattern_regex(r"\bhack\b").unwrap().is_match("// HACK"));
        assert!(pattern_regex("  ").unwrap().is_match("todo"));
        pattern_regex("(").unwrap_err();
    }

    #[test]
    fn test_path_filter() {
        let passes = |filter: &str, path: &str| {
            passes_filter(&path_filter(filter).unwrap(), RelPath::new(Path::new(path)).unwrap().as_ref())
        };
        assert!(passes("", "a.txt"));
        assert!(passes("src/main", "src/main/java/A.java"));
        assert!(passes("src/main/", "src/main/java/A.java"));
        assert!(passes("java", "src/main/java/A.java"));
        assert!(!passes("src/test", "src/main/java/A.java"));
        assert!(passes("docs, *.java", "src/main/java/A.java"));
        assert!(!passes("docs, *.kt", "src/main/java/A.java"));
    }

    #[test]
    fn test_read_text_skips_binary_and_large_files() {
        let dir = std::env::temp_dir().join(format!("todo-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let read = |name: &str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes).unwrap();
            read_text(&dir.join(name))
        };
        assert_eq!(read("a", b"todo").as_deref(), Some("todo"));
        assert_eq!(read("b", b"todo\0"), None);
        assert_eq!(read("c", &vec![b'a'; MAX_FILE_BYTES as usize + 1]), None);
        assert_eq!(read_text(&dir.join("missing")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
