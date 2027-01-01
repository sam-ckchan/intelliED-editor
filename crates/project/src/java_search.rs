//! Reads the project's Java files for a search and tells what a name means at every place in them.
//! Rename and find usages build on it.

use std::cell::Cell;
use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use gpui::App;
use gpui::AsyncApp;
use gpui::Entity;
use gpui::WeakEntity;
use language::Buffer;
use language::ToOffset as _;
use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use text::Anchor;
use tree_sitter::Node;

use crate::Project;
use crate::ProjectPath;
use crate::UsageKind;
use crate::java_index::FileId;
use crate::java_index::Index;
use crate::java_index::Library;
use crate::java_index::MethodId;
use crate::java_index::Res;
use crate::java_index::Sources;
use crate::java_index::Sure;
use crate::java_index::TypeId;
use crate::java_index::constructor_call;
use crate::java_index::field;
use crate::java_index::kids;
use crate::java_index::node_at;
use crate::java_index::read_source;
use crate::java_jars::ProjectJars;
use crate::java_libraries::Libraries;
use crate::java_maven::MavenSources;
use crate::java_maven::Missing;
use crate::java_maven::maven_sources_dir;
use crate::java_navigation::jdk;
use crate::java_navigation::library_sources;
use crate::java_navigation::modules_in;
use crate::java_navigation::sibling_modules;
use crate::java_navigation::sibling_repository;
use crate::java_usage_kinds::usage_kind;

/// The resolver follows an expression's structure, which nests deeply in long call chains. The
/// memory is only used when touched.
const STACK_SIZE: usize = 256 << 20;
const MAX_WORKERS: usize = 8;
/// How many files a worker keeps the syntax trees of.
const MAX_LOADED_FILES: usize = 250;
/// How many files of libraries are looked into for the types below one.
const MOST_HEIRS: usize = 100;

/// How much a search takes of the computer.
#[derive(Clone, Default)]
pub(crate) struct Effort {
    /// Nobody waits for it, so it leaves more of the processor to others.
    pub(crate) in_background: bool,
    /// The result isn't wanted any more.
    pub(crate) stopped: Arc<AtomicBool>,
}

impl Effort {
    pub(crate) const fn workers(&self) -> usize {
        if self.in_background { MAX_WORKERS / 2 } else { MAX_WORKERS }
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }
}

const BUILD_FOLDERS: [&str; 4] = ["build", "out", "target", "node_modules"];

/// The files that names are asked about in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Project,
    /// Also those of a repository next to the project. It is searched together with the project then.
    Repositories,
    /// Also those of the JDK and of libraries, which aren't searched.
    Everywhere,
}

/// What a search reads.
pub(crate) struct JavaQuery {
    pub(crate) path: PathBuf,
    pub(crate) offset: usize,
    /// Every Java file of the project.
    pub(crate) files: Vec<PathBuf>,
    pub(crate) gradle_files: Vec<PathBuf>,
    pub(crate) roots: Vec<PathBuf>,
    /// Texts of open files with unsaved changes.
    pub(crate) unsaved: HashMap<PathBuf, String>,
    /// The JDK and the repositories next to the project.
    pub(crate) library: Library,
    /// Only for going to definitions: reading libraries as well would slow a search down.
    pub(crate) maven: Arc<MavenSources>,
    /// Those that modules of the project keep themselves.
    pub(crate) jars: Arc<ProjectJars>,
    pub(crate) effort: Effort,
}

impl JavaQuery {
    fn add_repository(&mut self, repository: PathBuf) {
        for folder in modules_in(&repository) {
            self.files.extend(files_below(&folder.join("src")).into_iter().filter(|path| has_extension(path, "java")));
            let build_files = ["build.gradle", "build.gradle.kts"].map(|name| folder.join(name));
            self.gradle_files.extend(build_files.into_iter().filter(|path| path.is_file()));
        }
        self.roots.push(repository);
    }

    /// The libraries that a source was asked from in vain.
    pub(crate) fn missing(&self) -> Vec<Missing> {
        self.jars.missing().into_iter().chain(self.maven.missing()).collect()
    }

    pub(crate) fn is_in_project(&self, path: &Path) -> bool {
        self.roots.iter().any(|root| path.starts_with(root))
    }

    /// Adds what may implement the types of the library that `file` is in: its repository, or the libraries and
    /// repositories that the project is compiled with.
    pub(crate) fn add_library(&mut self, file: &Path) -> Libraries {
        let mut libraries = Libraries::default();
        if let Some(repository) = searched_repository(&self.roots, file) {
            self.add_repository(repository);
            return libraries;
        }
        // Its own jars come first, as other libraries may have copies of its classes.
        let (own_jars, other_jars): (Vec<_>, Vec<_>) =
            self.jars.sources().into_iter().partition(|(_, folder)| file.starts_with(folder));
        for (jar, folder) in self.maven.sources_of(file).into_iter().chain(own_jars) {
            libraries.add_jar(&jar, folder);
        }
        let repositories = self.maven.used_modules(sibling_modules(&self.roots));
        for (jar, folder) in self.maven.used_sources() {
            let is_repository = |(_, module): &(PathBuf, String)| {
                jar.file_name().is_some_and(|name| name.to_string_lossy().starts_with(&format!("{module}-")))
            };
            if !repositories.iter().any(is_repository) {
                libraries.add_jar(&jar, folder);
            }
        }
        for (jar, folder) in other_jars {
            libraries.add_jar(&jar, folder);
        }
        if let Some((archive, sources)) = jdk() {
            libraries.add_jdk(archive, sources.clone(), file.starts_with(sources));
        }
        for (repository, _) in repositories {
            if !self.roots.contains(&repository) {
                self.add_repository(repository);
            }
        }
        libraries.list();
        libraries.look_for_supertypes(&self.effort);
        libraries
    }
}

/// The name at the caret.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NameAtCaret {
    pub(crate) name: String,
    pub(crate) range: Range<usize>,
}

/// Places in the open buffers.
pub type Places = Vec<(Entity<Buffer>, Vec<Range<Anchor>>)>;

/// A declaration by its file and the offset of its name.
pub(crate) type Place = (String, usize);

/// The project's files, and where the names that matter to a search are.
pub(crate) struct Scan {
    pub(crate) sources: Sources,
    /// Files by the searched names that they contain.
    pub(crate) with: HashMap<String, Vec<String>>,
    /// Files with types that extend or implement one, by its simple name.
    heirs: HashMap<String, Vec<String>>,
    effort: Effort,
    /// How many files of libraries may still be looked into for heirs. Some types have thousands of them.
    left: Cell<usize>,
    is_cut_off: Cell<bool>,
}

impl Scan {
    pub(crate) fn with(&self, name: &str) -> &[String] {
        self.with.get(name).map_or(&[], |files| &files[..])
    }

    /// The files with types that may extend or implement one with this simple name.
    pub(crate) fn heirs(&self, name: &str) -> impl Iterator<Item = String> {
        let found = self.heirs.get(name).into_iter().flatten().cloned();
        found.chain(self.sources.archived.heirs(name))
    }

    /// Whether there may be more heirs than were looked at.
    pub(crate) const fn is_cut_off(&self) -> bool {
        self.is_cut_off.get()
    }
}

/// The role of a name in the code, as far as its syntax tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Type,
    /// The number of arguments, if it is a call.
    Method(Option<usize>),
    Variable,
    /// A call of a constructor, with the number of arguments.
    Constructor(Option<usize>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Meaning {
    Places(Vec<Place>, Sure),
    Library,
    Unknown,
    Other,
}

pub(crate) struct Occurrence {
    /// Which of the searched names it is.
    pub(crate) name: usize,
    pub(crate) range: Range<usize>,
    pub(crate) role: Role,
    pub(crate) kind: UsageKind,
    pub(crate) meaning: Meaning,
    /// In an import or a constructor's declaration.
    pub(crate) only_named: bool,
    pub(crate) is_import: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SymbolKind {
    Type,
    Method,
    Constructor,
    Field,
    /// A record's component is a field and a method.
    Component,
    Local,
    TypeParameter,
}

impl Project {
    pub fn is_java(buffer: &Entity<Buffer>, cx: &App) -> bool {
        buffer.read(cx).language().is_some_and(|language| language.name().as_ref() == "Java")
    }

    /// `None` for a file outside of `scope`. The query is made on the thread that uses it, as
    /// going through all files takes a while.
    pub(crate) fn java_query(
        &self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        scope: Scope,
        cx: &App,
    ) -> Option<impl FnOnce() -> JavaQuery + Send + use<>> {
        let path_of = |buffer: &Buffer| {
            let path = ProjectPath::from_file(buffer.file()?.as_ref(), cx);
            self.absolute_path(&path, cx)
        };
        let worktrees: Vec<_> = self.visible_worktrees(cx).map(|worktree| worktree.read(cx).snapshot()).collect();
        let roots: Vec<PathBuf> = worktrees.iter().map(|worktree| worktree.abs_path().to_path_buf()).collect();
        let path = path_of(buffer.read(cx))?;
        let repository = if scope == Scope::Repositories { searched_repository(&roots, &path) } else { None };
        if scope != Scope::Everywhere && repository.is_none() && !roots.iter().any(|root| path.starts_with(root)) {
            return None;
        }
        let offset = position.to_offset(&buffer.read(cx).snapshot());
        let open = self.buffer_store.read(cx).buffers();
        let unsaved = open.filter(|open| open == buffer || open.read(cx).is_dirty() || open.read(cx).has_conflict());
        let unsaved = unsaved.map(|open| open.read(cx));
        let unsaved = unsaved.filter_map(|open| Some((path_of(open)?, open.text())));
        let unsaved = unsaved.filter(|(path, _)| has_extension(path, "java"));
        let unsaved = unsaved.collect();
        Some(move || {
            let mut files = Vec::new();
            let mut gradle_files = Vec::new();
            let mut add = |name: &str, path: &dyn Fn() -> PathBuf| {
                if name.ends_with(".java") {
                    files.push(path());
                } else if name.ends_with(".gradle") || name.ends_with(".gradle.kts") {
                    gradle_files.push(path());
                }
            };
            for worktree in &worktrees {
                for entry in worktree.files(false, 0) {
                    add(entry.path.file_name().unwrap_or_default(), &|| worktree.absolutize(&entry.path));
                }
                let folders = worktree.directories(false, 0);
                for folder in folders.filter(|folder| folder.kind.is_unloaded() && !folder.is_external) {
                    for path in files_below(&worktree.absolutize(&folder.path)) {
                        add(&path.file_name().unwrap_or_default().to_string_lossy(), &|| path.clone());
                    }
                }
            }
            if repository.is_none() && !files.contains(&path) {
                files.push(path.clone());
            }
            let parents = roots.iter().filter_map(|root| root.parent().map(Path::to_path_buf)).collect();
            let library = library_sources(parents, roots.iter().chain(&repository).cloned().collect());
            let maven = Arc::new(MavenSources::new(roots.clone(), gradle_files.clone()));
            let jars = Arc::new(ProjectJars::new(gradle_files.clone(), maven_sources_dir()));
            let effort = Effort::default();
            let mut query =
                JavaQuery { path, offset, files, gradle_files, roots, unsaved, library, maven, jars, effort };
            if let Some(repository) = repository {
                query.add_repository(repository);
            }
            query
        })
    }

    /// Opens the files of `found` and marks the places in them. One of `names` has to be there still.
    pub(crate) async fn open_java_places(
        this: &WeakEntity<Self>,
        found: Vec<(PathBuf, Vec<Range<usize>>)>,
        names: &[&str],
        cx: &mut AsyncApp,
    ) -> Result<Places> {
        let mut opened = Places::new();
        for (path, ranges) in found {
            let mut buffer = this.update(cx, |project, cx| project.open_local_buffer(&path, cx))?.await;
            if buffer.is_err() {
                // The scan of a library's folder misses some of the files that were just taken out of its archive.
                buffer = this.update(cx, |project, cx| project.open_local_buffer(&path, cx))?.await;
            }
            let buffer = buffer?;
            let ranges = buffer.read_with(cx, |buffer, _| {
                let anchored = ranges.into_iter().map(|range| {
                    let end = range.end.min(buffer.len());
                    let range = buffer.anchor_after(range.start.min(end))..buffer.anchor_before(end);
                    names.iter().any(|name| has_text(buffer, &range, name)).then_some(range)
                });
                anchored.collect::<Option<Vec<_>>>()
            });
            let ranges = ranges.with_context(|| format!("{} was changed meanwhile. Try again", path.display()))?;
            opened.push((buffer, ranges));
        }
        Ok(opened)
    }
}

pub(crate) fn has_text(buffer: &Buffer, range: &Range<Anchor>, text: &str) -> bool {
    buffer.text_for_range(range.clone()).collect::<String>() == text
}

pub(crate) fn with_deep_stack<T: Send>(run: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(STACK_SIZE).spawn_scoped(scope, run)?;
        thread.join().unwrap_or_else(|_| bail!("The search through the Java code failed. Nothing was changed"))
    })
}

// ---- names

const KEYWORDS: [&str; 54] = [
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "try",
    "void",
    "volatile",
    "while",
    "true",
    "false",
    "null",
    "_",
];
pub(crate) fn check_name(name: &str) -> Result<()> {
    let mut chars = name.chars();
    let starts = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$');
    if !starts || !chars.all(is_name_char) {
        bail!("{name:?} is not a valid Java name");
    }
    if KEYWORDS.contains(&name) {
        bail!("{name} is a Java keyword");
    }
    Ok(())
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Where `word` is in `source` as a whole word.
pub(crate) fn words<'s>(source: &'s str, word: &'s str) -> impl Iterator<Item = usize> + 's {
    source.match_indices(word).map(|(at, _)| at).filter(move |at| {
        !source[..*at].chars().next_back().is_some_and(is_name_char)
            && !source[at + word.len()..].chars().next().is_some_and(is_name_char)
    })
}

/// The names and keywords in `source`, with their offsets.
fn all_words(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let words = source.split(|c| !is_name_char(c)).filter(|word| !word.is_empty());
    words.map(|word| (word.as_ptr() as usize - source.as_ptr() as usize, word))
}

pub(crate) fn name_at_caret(query: &JavaQuery) -> Option<NameAtCaret> {
    name_at(&read(query, &query.path)?, query.offset)
}

pub(crate) fn name_at(source: &str, offset: usize) -> Option<NameAtCaret> {
    let before = source.get(..offset).unwrap_or(source);
    let start = before.len() - before.chars().rev().take_while(|c| is_name_char(*c)).map(char::len_utf8).sum::<usize>();
    let name: String = source[start..].chars().take_while(|c| is_name_char(*c)).collect();
    check_name(&name).ok()?;
    Some(NameAtCaret { range: start..start + name.len(), name })
}

pub(crate) fn short(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

// ---- reading the project

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|it| it == extension)
}

/// The repository next to one of `roots` that `file` is a source of, if it is where libraries are looked for.
fn searched_repository(roots: &[PathBuf], file: &Path) -> Option<PathBuf> {
    let repository = sibling_repository(roots, file)?;
    let mut folders = file.strip_prefix(&repository).ok()?.components().take(2);
    folders.any(|folder| folder.as_os_str() == "src").then_some(repository)
}

/// The files in a folder that the project hasn't looked into yet: a deep one, outside of git.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
pub(crate) fn files_below(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let is_skipped = name.to_string_lossy().starts_with('.') || BUILD_FOLDERS.iter().any(|it| name == *it);
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && !is_skipped => folders.push(entry.path()),
                Ok(kind) if kind.is_file() => found.push(entry.path()),
                _ => {}
            }
        }
    }
    found
}

pub(crate) fn read(query: &JavaQuery, path: &Path) -> Option<String> {
    query.unsaved.get(path).cloned().or_else(|| read_source(path))
}

/// The package that a source file is in.
pub(crate) fn package_of(source: &str) -> &str {
    for line in source.lines().map(str::trim_start) {
        if let Some(name) = line.strip_prefix("package ") {
            return name.split(';').next().unwrap_or_default().trim();
        }
        if line.starts_with("import ") || line.contains('{') {
            break;
        }
    }
    ""
}

/// The simple names of what the types in a file extend and implement, with anonymous ones.
pub(crate) fn inherited_names(source: &str) -> HashSet<&str> {
    let mut names = HashSet::default();
    for keyword in ["extends", "implements"] {
        for at in words(source, keyword) {
            // Not of a wildcard or a type parameter.
            let before = source[..at].trim_end();
            let before = before.trim_end_matches(is_name_char).trim_end();
            if !before.ends_with(['?', '<', ',']) {
                add_supertypes(&source[at + keyword.len()..], &mut names);
            }
        }
    }
    for at in words(source, "new") {
        names.extend(anonymous_supertype(&source[at + 3..]));
    }
    names
}

/// Those listed up to the body, without their type arguments.
fn add_supertypes<'s>(mut rest: &'s str, names: &mut HashSet<&'s str>) {
    let mut depth = 0;
    loop {
        rest = after_space(rest);
        let name = &rest[..rest.find(|c| !is_name_char(c)).unwrap_or(rest.len())];
        if !name.is_empty() {
            if depth == 0 {
                names.insert(name);
            }
            rest = &rest[name.len()..];
            continue;
        }
        match rest.chars().next() {
            None | Some('{' | ';' | ')') => return,
            Some('<') => depth += 1,
            Some('>') => depth -= 1,
            _ => {}
        }
        rest = &rest[rest.chars().next().map_or(0, char::len_utf8)..];
    }
}

/// Of a class with a body in `new Type(…) { … }`, from what follows `new`.
fn anonymous_supertype(rest: &str) -> Option<&str> {
    let rest = after_space(rest);
    let end = rest.find(|c| !is_name_char(c) && c != '.')?;
    let name = rest[..end].rsplit('.').next()?;
    let mut rest = after_space(&rest[end..]);
    if rest.starts_with('<') {
        rest = after_space(after_brackets(rest, '<', '>')?);
    }
    let rest = rest.starts_with('(').then(|| after_brackets(rest, '(', ')'))??;
    after_space(rest).starts_with('{').then_some(name)
}

/// Without the space and comments at the start.
fn after_space(source: &str) -> &str {
    let mut rest = source.trim_start();
    loop {
        rest = if rest.starts_with("//") {
            rest.split_once('\n').map_or("", |(_, rest)| rest).trim_start()
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.split_once("*/").map_or("", |(_, rest)| rest).trim_start()
        } else {
            return rest;
        };
    }
}

/// What follows the closing bracket of the one at the start.
fn after_brackets(source: &str, open: char, close: char) -> Option<&str> {
    let (mut rest, mut depth) = (source, 0);
    loop {
        rest = after_space(rest);
        let next = rest.chars().next()?;
        if next == '"' || next == '\'' {
            rest = after_literal(rest);
            continue;
        }
        rest = &rest[next.len_utf8()..];
        if next == open {
            depth += 1;
        } else if next == close {
            depth -= 1;
            if depth == 0 {
                return Some(rest);
            }
        }
    }
}

/// What follows the string or character at the start.
fn after_literal(source: &str) -> &str {
    let quote = ["\"\"\"", "\"", "'"].into_iter().find(|quote| source.starts_with(quote)).unwrap_or("'");
    let mut rest = &source[quote.len()..];
    while !rest.is_empty() && !rest.starts_with(quote) {
        let mut chars = rest.chars();
        if chars.next() == Some('\\') {
            chars.next();
        }
        rest = chars.as_str();
    }
    rest.get(quote.len()..).unwrap_or_default()
}

/// The modules that each module's build file names, and theirs.
pub(crate) fn dependencies(query: &JavaQuery) -> HashMap<String, HashSet<String>> {
    let mut direct: HashMap<String, HashSet<String>> = HashMap::default();
    for path in &query.gradle_files {
        let Some(root) = query.roots.iter().find(|root| path.starts_with(root)) else {
            continue;
        };
        let (Some(module), Some(build)) = (path.parent(), read(query, path)) else {
            continue;
        };
        let named = build.split("project(").skip(1).filter_map(|call| call.split(['"', '\'']).nth(1));
        let named = named.map(|name| root.join(name.trim_start_matches(':').replace(':', "/")));
        let all = direct.entry(module.to_string_lossy().into_owned()).or_default();
        all.extend(named.map(|path| path.to_string_lossy().into_owned()));
    }
    let mut all = direct.clone();
    for modules in all.values_mut() {
        let mut queue: Vec<_> = modules.iter().cloned().collect();
        while let Some(module) = queue.pop() {
            for next in direct.get(&module).into_iter().flatten() {
                if modules.insert(next.clone()) {
                    queue.push(next.clone());
                }
            }
        }
    }
    all
}

pub(crate) fn scan(query: &JavaQuery, names: &HashSet<&str>) -> Scan {
    let next = AtomicUsize::new(0);
    let scan = Mutex::new(Scan {
        sources: Sources {
            project: HashMap::default(),
            unsaved: query
                .unsaved
                .iter()
                .map(|(path, text)| (path.to_string_lossy().into_owned(), text.clone()))
                .collect(),
            dependencies: dependencies(query),
            library: query.library.clone(),
            archived: Libraries::default(),
            jars: query.jars.clone(),
        },
        with: HashMap::default(),
        heirs: HashMap::default(),
        effort: query.effort.clone(),
        left: Cell::new(MOST_HEIRS),
        is_cut_off: Cell::new(false),
    });
    std::thread::scope(|scope| {
        for _ in 0..query.effort.workers() {
            scope.spawn(|| {
                while !query.effort.is_stopped()
                    && let Some(path) = query.files.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let Some(source) = read(query, path) else {
                        continue;
                    };
                    let package = package_of(&source).replace('.', "/");
                    let name = path.to_string_lossy().into_owned();
                    let relative = format!("{package}{}{}", if package.is_empty() { "" } else { "/" }, short(&name));
                    let present: HashSet<&str> =
                        all_words(&source).filter_map(|(_, word)| names.get(word)).copied().collect();
                    let inherited = inherited_names(&source);
                    let mut scan = scan.lock().unwrap_or_else(|error| error.into_inner());
                    scan.sources.project.entry(relative).or_default().push(name.clone());
                    for present in present {
                        scan.with.entry(present.to_string()).or_default().push(name.clone());
                    }
                    for inherited in inherited {
                        scan.heirs.entry(inherited.to_string()).or_default().push(name.clone());
                    }
                }
            });
        }
    });
    let mut scan = scan.into_inner().unwrap_or_else(|error| error.into_inner());
    scan.sources.project.values_mut().for_each(|paths| paths.sort());
    scan.heirs.values_mut().for_each(|paths| paths.sort());
    scan
}

pub(crate) fn file_of(index: &Index, id: TypeId) -> String {
    index.files[index.types[id].file].path.clone()
}

pub(crate) fn accessor(index: &Index, owner: TypeId, name: &str) -> Option<MethodId> {
    let methods = &index.types[owner].methods;
    let method = methods.iter().position(|method| method.name == name && !method.ctor && method.params.is_empty())?;
    Some((owner, method))
}

/// `owner` and every project type below it.
pub(crate) fn heirs(index: &mut Index, scan: &Scan, owner: TypeId) -> Vec<TypeId> {
    let mut found = vec![owner];
    let (mut next, mut ahead) = (0, 0);
    while let Some(id) = found.get(next).copied() {
        if next == ahead {
            let names: Vec<String> = found[ahead..].iter().map(|id| index.types[*id].name.clone()).collect();
            let mut seen = HashSet::default();
            let paths = names.iter().flat_map(|name| scan.heirs(name)).filter(|path| seen.insert(path.clone()));
            index
                .parse_ahead(paths.filter(|path| !index.is_loaded(path)).take(scan.left.get()).collect(), &scan.effort);
            ahead = found.len();
        }
        next += 1;
        let (name, own_file) = (index.types[id].name.clone(), file_of(index, id));
        if name.is_empty() {
            continue;
        }
        for path in scan.heirs(&name).chain([own_file]) {
            if !index.is_loaded(&path) && scan.sources.archived.has(&path) {
                let Some(left) = scan.left.get().checked_sub(1) else {
                    scan.is_cut_off.set(true);
                    continue;
                };
                scan.left.set(left);
            }
            let Some(file) = index.load(&path, true) else {
                continue;
            };
            for candidate in index.files[file].types.clone() {
                if !found.contains(&candidate) && index.extends(candidate, id) {
                    found.push(candidate);
                }
            }
        }
    }
    found
}

// ---- what names mean

pub(crate) fn role(node: Node) -> Role {
    let Some(parent) = node.parent() else {
        return Role::Variable;
    };
    let is = |name: &str| field(parent, name).is_some_and(|child| child.id() == node.id());
    match parent.kind() {
        "method_invocation" if is("name") => {
            Role::Method(field(parent, "arguments").map(|arguments| kids(arguments).len()))
        }
        "method_reference" if kids(parent).first().is_none_or(|first| first.id() != node.id()) => Role::Method(None),
        "element_value_pair" if is("key") => Role::Method(None),
        _ if node.kind() == "type_identifier" => Role::Type,
        _ => Role::Variable,
    }
}

/// What `names` mean at every place in the code of `files`. With `constructors`, calls of them are
/// found too, besides the class that they name.
pub(crate) fn occurrences(
    effort: &Effort,
    sources: &Sources,
    files: &[String],
    names: &[&str],
    constructors: bool,
) -> Vec<(String, Vec<Occurrence>)> {
    let numbers: HashMap<&str, usize> = names.iter().enumerate().map(|(number, name)| (*name, number)).collect();
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let work = || {
        let mut index = Index::new(sources);
        while !effort.is_stopped()
            && let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed))
        {
            if index.files.len() > MAX_LOADED_FILES {
                index = Index::new(sources);
            }
            let Some(file) = index.load(path, true) else {
                continue;
            };
            let parsed = index.files[file].clone();
            let mut all = Vec::new();
            for (at, word) in all_words(&parsed.text) {
                let Some(name) = numbers.get(word).copied() else {
                    continue;
                };
                let node = node_at(&parsed, at);
                let range = at..at + word.len();
                if constructors && let Some((call, arguments)) = constructor_call(node) {
                    let ambiguous = index.ambiguous.len();
                    let found = index.constructor(file, call);
                    let meaning = meaning(&index, file, ambiguous, found);
                    let role = Role::Constructor(arguments);
                    let kind = usage_kind(node, role);
                    let range = range.clone();
                    all.push(Occurrence { name, range, role, kind, meaning, only_named: false, is_import: false });
                }
                if !matches!(node.kind(), "identifier" | "type_identifier") {
                    continue;
                }
                let ambiguous = index.ambiguous.len();
                let found = index.resolve(file, at);
                let meaning = meaning(&index, file, ambiguous, found);
                let role = role(node);
                let kind = usage_kind(node, role);
                let (only_named, is_import) = (is_only_named(node), is_import(node));
                all.push(Occurrence { name, range, role, kind, meaning, only_named, is_import });
            }
            found.lock().unwrap_or_else(|error| error.into_inner()).push((path.clone(), all));
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..effort.workers().min(files.len().div_ceil(8)) {
            let spawned = std::thread::Builder::new().stack_size(STACK_SIZE).spawn_scoped(scope, work);
            if spawned.is_err() {
                break;
            }
        }
        work();
    });
    found.into_inner().unwrap_or_else(|error| error.into_inner())
}

/// `ambiguous`: how many ambiguous package paths there were before the name was resolved.
fn meaning(index: &Index, file: FileId, ambiguous: usize, found: Res) -> Meaning {
    match found {
        Res::Sym(found, sure) => {
            let places = found.iter().map(|(file, at)| (index.files[*file].path.clone(), *at));
            let mut places: Vec<_> = places.collect();
            places.sort();
            places.dedup();
            Meaning::Places(places, sure)
        }
        Res::Lib if index.ambiguous.len() > ambiguous || index.is_ambiguous(file) => Meaning::Unknown,
        Res::Lib => Meaning::Library,
        Res::Unknown => Meaning::Unknown,
        Res::Other => Meaning::Other,
    }
}

fn is_only_named(node: Node) -> bool {
    is_import(node)
        || node.parent().is_some_and(|parent| {
            matches!(parent.kind(), "constructor_declaration" | "compact_constructor_declaration")
                && field(parent, "name").is_some_and(|name| name.id() == node.id())
        })
}

fn is_import(node: Node) -> bool {
    let mut parent = node.parent();
    while let Some(outer) = parent.filter(|parent| parent.kind() == "scoped_identifier") {
        parent = outer.parent();
    }
    parent.is_some_and(|parent| parent.kind() == "import_declaration")
}

pub(crate) enum Belongs {
    Yes,
    Maybe,
    No,
    /// One name for the searched declaration and for others.
    Shared,
}

/// Whether a place means a symbol that is declared at `places`. `arities`: the numbers of
/// parameters of its methods, with `true` for a variable number.
pub(crate) fn belongs(
    kind: SymbolKind,
    places: &HashSet<Place>,
    arities: &[(usize, bool)],
    role: Role,
    meaning: &Meaning,
) -> Belongs {
    let fits = |arguments: Option<usize>| {
        arguments.is_none_or(|arguments| {
            arities.iter().any(|(count, varargs)| arguments == *count || *varargs && arguments + 1 >= *count)
        })
    };
    let could_be = match (kind, role) {
        (SymbolKind::Local | SymbolKind::TypeParameter, _) => false,
        (SymbolKind::Type, Role::Type) | (SymbolKind::Field | SymbolKind::Component, Role::Variable) => true,
        // `Name.member`: a variable or a type.
        (SymbolKind::Type, Role::Variable) => true,
        (SymbolKind::Method | SymbolKind::Component, Role::Method(arguments)) => fits(arguments),
        (SymbolKind::Constructor, Role::Constructor(arguments)) => fits(arguments),
        _ => false,
    };
    match meaning {
        Meaning::Places(found, sure) => {
            let own = found.iter().filter(|place| places.contains(*place)).count();
            match sure {
                _ if own == 0 => Belongs::No,
                Sure::All if own < found.len() => Belongs::Shared,
                Sure::All | Sure::OneOf if own == found.len() => Belongs::Yes,
                _ => Belongs::Maybe,
            }
        }
        Meaning::Unknown if could_be => Belongs::Maybe,
        _ => Belongs::No,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::java_maven::tests::add_jar_with;

    const LIBRARY: [(&str, &str); 11] = [
        (
            "java/lang/Object.java",
            "package java.lang; public class Object { public String toString() { return null; } public boolean equals(Object o) { return true; } }",
        ),
        ("java/lang/String.java", "package java.lang; public final class String { public int length() { return 0; } }"),
        ("java/lang/Integer.java", "package java.lang; public final class Integer { }"),
        ("java/lang/Override.java", "package java.lang; public @interface Override { }"),
        (
            "java/lang/Enum.java",
            "package java.lang; public abstract class Enum<E extends Enum<E>> { public final String name() { return null; } }",
        ),
        ("java/lang/Record.java", "package java.lang; public abstract class Record { }"),
        ("java/lang/Runnable.java", "package java.lang; public interface Runnable { void run(); }"),
        (
            "java/time/Day.java",
            "package java.time; public class Day implements Moment { public static Day parse(String s) { return null; } public Day plus(int days) { return this; } public Day at(int hour) { return this; } public Day at(String hour) { return this; } } interface Moment { default String text() { return null; } }",
        ),
        (
            "java/util/List.java",
            "package java.util; public interface List<E> { E get(int i); static <T> List<T> of(T... all) { return null; } void forEach(java.util.function.Consumer<E> c); <R> List<R> map(java.util.function.Function<E, R> f); }",
        ),
        (
            "java/util/function/Consumer.java",
            "package java.util.function; public interface Consumer<T> { void accept(T t); }",
        ),
        (
            "java/util/function/Function.java",
            "package java.util.function; public interface Function<T, R> { R apply(T t); }",
        ),
    ];

    /// Writes a project and asks about what `^` is in front of.
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    pub(crate) fn project(files: &[(&str, &str)]) -> Result<(tempfile::TempDir, JavaQuery)> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("project");
        let library = directory.path().join("library");
        for (path, source) in LIBRARY {
            std::fs::create_dir_all(library.join(path).parent().unwrap())?;
            std::fs::write(library.join(path), source)?;
        }
        let mut caret = None;
        for (path, source) in files {
            std::fs::create_dir_all(root.join(path).parent().unwrap())?;
            if let Some(at) = source.find('^') {
                caret = Some((root.join(path), at));
            }
            std::fs::write(root.join(path), source.replacen('^', "", 1))?;
        }
        let (path, offset) = caret.context("no caret")?;
        let all = |extension: &str| {
            files
                .iter()
                .map(|(path, _)| root.join(path))
                .filter(|path| path.extension().unwrap() == extension)
                .collect()
        };
        let query = JavaQuery {
            path,
            offset,
            files: all("java"),
            gradle_files: all("gradle"),
            roots: vec![root.clone()],
            unsaved: HashMap::default(),
            maven: Arc::new(MavenSources::with_cache(
                root.join("gradle"),
                directory.path().join("taken"),
                vec![root.clone()],
                Vec::new(),
            )),
            jars: Arc::new(ProjectJars::new(all("gradle"), directory.path().join("taken"))),
            effort: Effort::default(),
            library: std::sync::Arc::new(move |relative| Some(library.join(relative)).filter(|path| path.is_file())),
        };
        Ok((directory, query))
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_files_below() -> Result<()> {
        let directory = tempfile::tempdir()?;
        for path in ["a/b/A.java", "a/B.java", "a/build/C.java", "a/.git/D.java"] {
            let path = directory.path().join(path);
            std::fs::create_dir_all(path.parent().context("it has one")?)?;
            std::fs::write(path, "")?;
        }
        let mut found = files_below(directory.path());
        found.sort();
        assert_eq!(found, ["a/B.java", "a/b/A.java"].map(|path| directory.path().join(path)));
        Ok(())
    }

    /// A project next to a repository, asked about what `^` in the repository is in front of.
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    pub(crate) fn project_and_repository(
        in_project: &[(&str, &str)],
        in_repository: &[(&str, &str)],
    ) -> Result<(tempfile::TempDir, JavaQuery)> {
        let (directory, mut query) =
            project(&[in_project, &[("src/main/java/Caret.java", "class ^Caret {}")]].concat())?;
        let repository = directory.path().join("repository");
        for (path, source) in in_repository {
            let path = repository.join(path);
            std::fs::create_dir_all(path.parent().context("it has one")?)?;
            std::fs::write(&path, source.replacen('^', "", 1))?;
            if let Some(at) = source.find('^') {
                (query.path, query.offset) = (path, at);
            }
        }
        query.add_repository(repository);
        Ok((directory, query))
    }

    #[test]
    fn test_add_repository() -> Result<()> {
        let files = [
            ("src/main/java/A.java", "class ^A {}"),
            ("one/src/test/java/B.java", ""),
            ("one/src/main/resources/b.txt", ""),
            ("one/build.gradle.kts", ""),
            ("one/build/C.java", ""),
            ("one/two/src/main/java/D.java", ""),
            (".git/src/E.java", ""),
        ];
        let (directory, query) = project_and_repository(&[], &files)?;
        let repository = directory.path().join("repository");
        let of_repository = |paths: &[PathBuf]| {
            let paths = paths.iter().filter_map(|path| path.strip_prefix(&repository).ok());
            paths.map(|path| path.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        assert_eq!(of_repository(&query.files), ["src/main/java/A.java", "one/src/test/java/B.java"]);
        assert_eq!(of_repository(&query.gradle_files), ["one/build.gradle.kts"]);
        assert_eq!(query.roots, [directory.path().join("project"), repository.clone()]);
        Ok(())
    }

    #[test]
    fn test_searched_repository() {
        let roots = [PathBuf::from("/a/project")];
        let repository = |file: &str| searched_repository(&roots, Path::new(file));
        assert_eq!(repository("/a/core/src/main/java/A.java"), Some("/a/core".into()));
        assert_eq!(repository("/a/core/module/src/test/java/A.java"), Some("/a/core".into()));
        assert_eq!(repository("/a/project/src/main/java/A.java"), None);
        // Not where the sources of libraries are looked for, so it may be any large folder.
        assert_eq!(repository("/a/downloads/x/y/src/A.java"), None);
        assert_eq!(repository("/b/core/src/main/java/A.java"), None);
    }

    #[test]
    fn test_a_stopped_search_reads_nothing() -> Result<()> {
        let (_directory, query) = project(&[("src/main/java/A.java", "class ^A { A a; }")])?;
        let names = HashSet::from_iter(["A"]);
        assert_eq!(scan(&query, &names).with.len(), 1);
        query.effort.stopped.store(true, Ordering::Relaxed);
        assert!(scan(&query, &names).with.is_empty());
        Ok(())
    }

    #[test]
    fn test_words() {
        assert_eq!(words("a ab a_b $a a.a", "a").collect::<Vec<_>>(), [0, 12, 14]);
    }

    #[test]
    fn test_package_of() {
        assert_eq!(package_of("// x\npackage a.b;\nimport c;"), "a.b");
        assert_eq!(package_of("import c;\nclass A {}"), "");
    }

    #[test]
    fn test_inherited_names() {
        let sorted = |source| {
            let mut names: Vec<_> = inherited_names(source).into_iter().collect();
            names.sort_unstable();
            names.join(" ")
        };
        let source = "class A<T extends X, U extends Y> extends b.B<C> implements D<E, F<G>>, /* , { */ H {
            List<? extends Z> list = new ArrayList<>(3);
        }";
        assert_eq!(sorted(source), "B D H b implements");
        assert_eq!(sorted("Object o = new f.F<A>(\")\", g(1)) { }; new G(); new H[] { 1 };"), "F");
        assert_eq!(sorted("interface A extends // {\n B {}"), "B");
    }

    /// A project that uses a library, asked about what `^` is in front of in a project file.
    pub(crate) fn project_with_library(
        in_project: &[(&str, &str)],
        in_library: &[(&str, &str)],
    ) -> Result<(tempfile::TempDir, JavaQuery)> {
        let versions = ("gradle/libs.versions.toml", "a = \"org.a:a:1.0\"\n");
        let (directory, query) = project(&[in_project, &[versions]].concat())?;
        let cache = directory.path().join("project/gradle");
        let classes: Vec<_> = in_library.iter().map(|(path, _)| path.replace(".java", ".class")).collect();
        let classes: Vec<_> = classes.iter().map(|path| (path.as_str(), "")).collect();
        add_jar_with(&cache, "org.a/a", "1.0", "", &classes);
        add_jar_with(&cache, "org.a/a", "1.0", "-sources", in_library);
        Ok((directory, query))
    }

    #[test]
    fn test_only_so_many_files_of_libraries_are_looked_into() -> Result<()> {
        let of_library = |count: usize| {
            let name =
                |at: usize| (format!("org/a/A{at}.java"), format!("package org.a; class A{at} implements Shape {{}}"));
            let mut files: Vec<_> = (0..count).map(name).collect();
            files.push(("org/a/Shape.java".to_string(), "package org.a; public interface Shape {}".to_string()));
            files
        };
        for (count, is_cut_off) in [(MOST_HEIRS, false), (MOST_HEIRS + 1, true)] {
            let files = of_library(count);
            let files: Vec<_> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            let in_project = [("src/main/java/B.java", "import org.a.Shape; class B implements ^Shape {}")];
            let (_directory, mut query) = project_with_library(&in_project, &files)?;
            let shape = query.maven.source("org/a/Shape.java").context("it is in the jar")?;
            assert!(query.is_in_project(&query.path));
            let archived = query.add_library(&shape);
            let mut scan = scan(&query, &HashSet::default());
            scan.sources.archived = archived;
            let mut index = Index::new(&scan.sources);
            index.into_libraries = true;
            let file = index.load(&shape.to_string_lossy(), false).context("it was taken out")?;
            let shape = index.files[file].types[0];
            // With itself and the class of the project.
            assert_eq!(heirs(&mut index, &scan, shape).len(), MOST_HEIRS + 2);
            assert_eq!(scan.is_cut_off(), is_cut_off);
        }
        Ok(())
    }

    #[test]
    fn test_anonymous_supertype() {
        assert_eq!(anonymous_supertype(" a.B(')', \"\\\")\") { }"), Some("B"));
        assert_eq!(anonymous_supertype(" B<C<D>>() /* it */ { }"), Some("B"));
        assert_eq!(anonymous_supertype(" B()"), None);
        assert_eq!(anonymous_supertype(" int[] { 1 }"), None);
    }

    #[test]
    fn test_after() {
        assert_eq!(after_space(" /* a */ // b\n c"), "c");
        assert_eq!(after_space("/* a"), "");
        assert_eq!(after_brackets("(a(b) /* ) */ ')') c", '(', ')'), Some(" c"));
        assert_eq!(after_brackets("(a", '(', ')'), None);
        assert_eq!(after_literal(r#""a\"b" c"#), " c");
        assert_eq!(after_literal("\"\"\"\na \" b\"\"\" c"), " c");
        assert_eq!(after_literal("\"a"), "");
    }

    #[test]
    fn test_all_words() {
        let words: Vec<_> = all_words("a.é(b_1, $c)").collect();
        assert_eq!(words, [(0, "a"), (2, "é"), (5, "b_1"), (10, "$c")]);
    }
}
