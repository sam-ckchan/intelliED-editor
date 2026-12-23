//! Finds TODO comments: the lines of the project's files that match the filter.

use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;

use futures::future::join_all;
use globset::GlobBuilder;
use globset::GlobSet;
use gpui::BackgroundExecutor;
use project::ProjectPath;
use regex::Regex;
use regex::RegexBuilder;
use util::rel_path::RelPath;

/// Any TODO, when no filter is chosen.
const ANY_TODO: &str = r"\b(todo|fixme)\b.*";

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

/// Matches what any of `patterns` does, ignoring case; without patterns, any TODO.
pub(crate) fn filter_regex(patterns: &[String]) -> Result<Regex, regex::Error> {
    let build = |pattern: &str| RegexBuilder::new(pattern).case_insensitive(true).build();
    // One by one first, so that an error is about the pattern as it was typed.
    for pattern in patterns {
        build(pattern)?;
    }
    let any = patterns.iter().map(|pattern| format!("(?:{pattern})")).collect::<Vec<_>>().join("|");
    build(if patterns.is_empty() { ANY_TODO } else { &any })
}

/// The files to look into, given by lines like those of a `.gitignore`: a folder stands for all in it, a
/// leading `/` is a project's root, and `!` excludes. Without includes, every file but the excluded ones.
#[derive(Clone, Debug, Default)]
pub(crate) struct PathScope {
    included: GlobSet,
    excluded: GlobSet,
}

impl PathScope {
    pub(crate) fn new(patterns: &[String]) -> Result<Self, globset::Error> {
        let (mut included, mut excluded) = (GlobSet::builder(), GlobSet::builder());
        for pattern in patterns {
            let (globs, pattern) = match pattern.strip_prefix('!') {
                Some(pattern) => (&mut excluded, pattern.trim_start()),
                None => (&mut included, pattern.as_str()),
            };
            let pattern = pattern.trim_end_matches('/');
            let glob = pattern.strip_prefix('/').map_or_else(|| format!("**/{pattern}"), String::from);
            globs.add(GlobBuilder::new(&glob).literal_separator(true).backslash_escape(true).build()?);
        }
        Ok(Self { included: included.build()?, excluded: excluded.build()? })
    }

    pub(crate) fn contains(&self, path: &RelPath) -> bool {
        let is_in = |globs: &GlobSet| {
            !globs.is_empty() && path.ancestors().any(|path| !path.is_empty() && globs.is_match(path.display()))
        };
        (self.included.is_empty() || is_in(&self.included)) && !is_in(&self.excluded)
    }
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

/// The file with its items, if it is in `scope` and has any.
fn scan_file(path: ProjectPath, abs_path: PathBuf, regex: &Regex, scope: &PathScope) -> Option<ScannedFile> {
    if !scope.contains(&path.path) {
        return None;
    }
    let items = find_todos(&read_text(&abs_path)?, regex);
    (!items.is_empty()).then_some(ScannedFile { path, abs_path, items })
}

/// The files with items among those of `files` that are in `scope`, read on several threads.
pub(crate) async fn scan_files(
    files: Vec<(ProjectPath, PathBuf)>,
    regex: Regex,
    scope: PathScope,
    executor: BackgroundExecutor,
) -> Vec<ScannedFile> {
    let chunk_size = files.len().div_ceil(SCAN_TASKS).max(1);
    let scans = files.chunks(chunk_size).map(|chunk| {
        let (chunk, regex, scope) = (chunk.to_vec(), regex.clone(), scope.clone());
        executor.spawn(async move {
            let mut scanned = Vec::with_capacity(chunk.len());
            for (path, abs_path) in chunk {
                scanned.extend(scan_file(path, abs_path, &regex, &scope));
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
        find_todos(text, &filter_regex(&[]).unwrap())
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
        let todo = &find_todos("abc  ", &filter_regex(&[r"\s+$".into()]).unwrap())[0];
        assert_eq!((todo.text.as_str(), todo.matched.clone()), ("abc", 3..3));
    }

    #[test]
    fn test_filter_regex() {
        let regex = |patterns: &[&str]| filter_regex(&patterns.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert!(regex(&[r"\bhack\b", "xxx"]).unwrap().is_match("// HACK"));
        assert!(regex(&["hack", "a|xxx"]).unwrap().is_match("XXX"));
        assert!(!regex(&["hack"]).unwrap().is_match("todo"));
        for text in ["todo", "FIXME: later", "// TODO sam"] {
            assert!(regex(&[]).unwrap().is_match(text));
        }
        regex(&["hack", "("]).unwrap_err();
        regex(&["(", ")"]).unwrap_err();
    }

    #[test]
    fn test_path_scope() {
        let contains = |patterns: &[&str], path: &str| {
            let patterns: Vec<_> = patterns.iter().map(ToString::to_string).collect();
            PathScope::new(&patterns).unwrap().contains(RelPath::new(Path::new(path)).unwrap().as_ref())
        };
        let java = "src/main/java/A.java";
        assert!(contains(&[], java));
        assert!(contains(&["src/main/"], java));
        assert!(contains(&["java"], java));
        assert!(contains(&["docs", "*.java"], java));
        assert!(!contains(&["docs", "*.kt"], java));
        assert!(contains(&["/src"], java));
        assert!(!contains(&["/java"], java));
        assert!(contains(&["/src/**/java"], java));
        assert!(!contains(&["/*.java"], java));
        assert!(!contains(&["!java/"], java));
        assert!(contains(&["!/java/"], java));
        assert!(!contains(&["src", "!*.java"], java));
        assert!(contains(&["src", "!*.java"], "src/main/a.kt"));
        PathScope::new(&["a[".into()]).unwrap_err();
    }

    #[test]
    fn test_scan_file_uses_filter_and_scope() {
        let dir = std::env::temp_dir().join(format!("todo-scan-file-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        std::fs::write(dir.join("a.rs"), "// TODO sam\n// TODO x").unwrap();
        std::fs::write(dir.join(".claude/b.md"), "TODO sam").unwrap();
        let count = |name: &str, filter: &[&str], scope: &[&str]| {
            let [filter, scope] =
                [filter, scope].map(|lines| lines.iter().map(ToString::to_string).collect::<Vec<_>>());
            let path = ProjectPath {
                worktree_id: project::WorktreeId::from_usize(1),
                path: RelPath::new(Path::new(name)).unwrap().into_arc(),
            };
            let (regex, scope) = (filter_regex(&filter).unwrap(), PathScope::new(&scope).unwrap());
            scan_file(path, dir.join(name), &regex, &scope).map(|file| file.items.len())
        };
        assert_eq!(count("a.rs", &[], &[]), Some(2));
        assert_eq!(count(".claude/b.md", &[], &[]), Some(1));
        assert_eq!(count("a.rs", &["todo sam"], &["!/.claude/"]), Some(1));
        assert_eq!(count(".claude/b.md", &["todo sam"], &["!/.claude/"]), None);
        assert_eq!(count("a.rs", &["hack"], &[]), None);
        std::fs::remove_dir_all(&dir).unwrap();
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
