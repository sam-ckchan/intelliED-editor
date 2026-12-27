//! Rename for Java without a language server, on `java_index`. A usage is only changed when it is
//! certain; the others are counted for the user. The result is checked by resolving the names again
//! as if the rename were done: whatever would then mean something else refuses it.

use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use language::ToOffset as _;
use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use text::Anchor;
use tree_sitter::Node;

use crate::Project;
use crate::ProjectPath;
use crate::buffer_store::ProjectTransaction;
use crate::java_index::FileId;
use crate::java_index::Gap;
use crate::java_index::Index;
use crate::java_index::Kind;
use crate::java_index::Library;
use crate::java_index::MethodId;
use crate::java_index::Res;
use crate::java_index::Sources;
use crate::java_index::Sure;
use crate::java_index::TypeId;
use crate::java_index::TypeName;
use crate::java_index::Variable;
use crate::java_index::field;
use crate::java_index::kids;
use crate::java_index::node_at;
use crate::java_index::read_source;
use crate::java_index::text;
use crate::java_navigation::library_sources;
use crate::lsp_store::LspStore;

/// The resolver follows an expression's structure, which nests deeply in long call chains. The
/// memory is only used when touched.
const STACK_SIZE: usize = 256 << 20;
const MAX_WORKERS: usize = 8;

/// What a rename reads, collected on the main thread.
struct RenameQuery {
    path: PathBuf,
    offset: usize,
    /// Every Java file of the project.
    files: Vec<PathBuf>,
    gradle_files: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    /// Texts of open files with unsaved changes.
    unsaved: HashMap<PathBuf, String>,
    library: Library,
}

/// The name at the caret.
#[derive(Debug, PartialEq, Eq)]
struct RenameStart {
    name: String,
    range: Range<usize>,
}

/// Places in the open buffers.
pub type Places = Vec<(Entity<Buffer>, Vec<Range<Anchor>>)>;

/// A rename that is worked out and shown, but not made yet.
#[derive(Debug)]
pub struct JavaRenameReview {
    pub old_name: String,
    pub new_name: String,
    pub usages: Places,
    pub unsure: Places,
    pub moved: Option<(PathBuf, PathBuf)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct JavaRename {
    old_name: String,
    new_name: String,
    /// Where the old name is replaced, by file.
    usages: Vec<(PathBuf, Vec<Range<usize>>)>,
    /// Where the old name may mean the same thing, but it isn't certain. They stay as they are.
    unsure: Vec<(PathBuf, Vec<Range<usize>>)>,
    /// The file of a top-level class of the same name.
    moved: Option<(PathBuf, PathBuf)>,
}

/// A declaration by its file and the offset of its name.
type Place = (String, usize);

/// Everything that has to get the new name together.
struct Symbol {
    kind: SymbolKind,
    places: HashSet<Place>,
    /// Numbers of parameters of the methods; `true` for a variable number.
    arities: Vec<(usize, bool)>,
    /// Files where the new name could clash: the declaration's and those of its subtypes.
    around: HashSet<String>,
    top_level_type: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SymbolKind {
    Type,
    Method,
    Field,
    /// A record's component is a field and a method.
    Component,
    Local,
    TypeParameter,
}

/// The names in the project's files that matter to a rename.
struct Scan {
    sources: Sources,
    with_old: Vec<String>,
    with_new: Vec<String>,
    /// Files that extend, implement or instantiate a type, by its simple name.
    heirs: HashMap<String, Vec<String>>,
}

/// The role of a name in the code, as far as its syntax tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Type,
    /// The number of arguments, if it is a call.
    Method(Option<usize>),
    Variable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Meaning {
    Places(Vec<Place>, Sure),
    Library,
    Unknown,
    Other,
}

struct Occurrence {
    at: usize,
    role: Role,
    meaning: Meaning,
}

impl Project {
    pub fn is_java(buffer: &Entity<Buffer>, cx: &App) -> bool {
        buffer.read(cx).language().is_some_and(|language| language.name().as_ref() == "Java")
    }

    fn java_rename_query(&self, buffer: &Entity<Buffer>, position: Anchor, cx: &App) -> Result<RenameQuery> {
        let path_of = |buffer: &Buffer| {
            let path = ProjectPath::from_file(buffer.file()?.as_ref(), cx);
            self.absolute_path(&path, cx)
        };
        let worktrees: Vec<_> = self.visible_worktrees(cx).map(|worktree| worktree.read(cx)).collect();
        let roots: Vec<PathBuf> = worktrees.iter().map(|worktree| worktree.abs_path().to_path_buf()).collect();
        let path = path_of(buffer.read(cx)).filter(|path| roots.iter().any(|root| path.starts_with(root)));
        let path = path.context("Only files of the project can be renamed in")?;
        let mut files = Vec::new();
        let mut gradle_files = Vec::new();
        for worktree in worktrees {
            for entry in worktree.files(false, 0) {
                let name = entry.path.file_name().unwrap_or_default();
                if name.ends_with(".java") {
                    files.push(worktree.absolutize(&entry.path));
                } else if name.ends_with(".gradle") || name.ends_with(".gradle.kts") {
                    gradle_files.push(worktree.absolutize(&entry.path));
                }
            }
        }
        if !files.contains(&path) {
            files.push(path.clone());
        }
        let open = self.buffer_store.read(cx).buffers().map(|buffer| buffer.read(cx));
        let unsaved = open.filter(|open| open.is_dirty() || open.has_conflict());
        let unsaved = unsaved.filter_map(|open| Some((path_of(open)?, open.text())));
        let unsaved = unsaved.filter(|(path, _)| path.extension().is_some_and(|extension| extension == "java"));
        let parents = roots.iter().filter_map(|root| root.parent().map(Path::to_path_buf)).collect();
        Ok(RenameQuery {
            offset: position.to_offset(&buffer.read(cx).snapshot()),
            unsaved: unsaved.collect(),
            library: library_sources(parents, roots.clone()),
            path,
            files,
            gradle_files,
            roots,
        })
    }

    /// The range of the name at `position`, if it can be renamed.
    pub fn prepare_java_rename(
        &self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        cx: &App,
    ) -> Task<Result<Range<Anchor>>> {
        let query = match self.java_rename_query(buffer, position, cx) {
            Ok(query) => query,
            Err(error) => return Task::ready(Err(error)),
        };
        let snapshot = buffer.read(cx).snapshot();
        cx.background_spawn(async move {
            let range = prepare(&query)?.range;
            Ok(snapshot.anchor_before(range.start)..snapshot.anchor_after(range.end))
        })
    }

    /// Works out what a rename would change and opens those files, without changing them.
    pub fn plan_java_rename(
        &self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        new_name: String,
        cx: &Context<Self>,
    ) -> Task<Result<JavaRenameReview>> {
        let query = match self.java_rename_query(buffer, position, cx) {
            Ok(query) => query,
            Err(error) => return Task::ready(Err(error)),
        };
        let planned = cx.background_spawn(async move { plan(&query, &new_name) });
        cx.spawn(async move |this, cx| {
            let JavaRename { old_name, new_name, usages, unsure, moved } = planned.await?;
            let mut opened: [Places; 2] = Default::default();
            for (files, opened) in [usages, unsure].into_iter().zip(&mut opened) {
                for (path, ranges) in files {
                    let buffer = this.update(cx, |project, cx| project.open_local_buffer(&path, cx))?.await?;
                    let ranges = buffer.read_with(cx, |buffer, _| {
                        let anchored = ranges.into_iter().map(|range| {
                            let end = range.end.min(buffer.len());
                            let range = buffer.anchor_after(range.start.min(end))..buffer.anchor_before(end);
                            has_text(buffer, &range, &old_name).then_some(range)
                        });
                        anchored.collect::<Option<Vec<_>>>()
                    });
                    let ranges =
                        ranges.with_context(|| format!("{} was changed meanwhile. Try again", path.display()))?;
                    opened.push((buffer, ranges));
                }
            }
            let [usages, unsure] = opened;
            Ok(JavaRenameReview { old_name, new_name, usages, unsure, moved })
        })
    }

    /// Moves the class's file, then replaces the names in the buffers. Places where the old name is
    /// gone are passed over.
    pub fn apply_java_rename(
        &self,
        old_name: String,
        new_name: String,
        usages: Places,
        moved: Option<(PathBuf, PathBuf)>,
        cx: &Context<Self>,
    ) -> Task<Result<ProjectTransaction>> {
        let lsp_store = self.lsp_store.clone();
        cx.spawn(async move |_, cx| {
            let mut transaction = ProjectTransaction::default();
            if let Some((from, to)) = moved {
                let options = fs::RenameOptions { overwrite: false, ignore_if_exists: false, create_parents: false };
                LspStore::move_file(&lsp_store, &from, &to, options, cx).await?;
                transaction.1.push((from, to));
            }
            for (buffer, ranges) in usages {
                let made = buffer.update(cx, |buffer, cx| {
                    let ranges = ranges.into_iter().filter(|range| has_text(buffer, range, &old_name));
                    let edits: Vec<_> = ranges.map(|range| (range, new_name.as_str())).collect();
                    buffer.finalize_last_transaction();
                    buffer.start_transaction();
                    buffer.edit(edits, None, cx);
                    buffer.end_transaction(cx)?;
                    buffer.finalize_last_transaction().cloned()
                });
                if let Some(made) = made {
                    transaction.0.insert(buffer, made);
                }
            }
            Ok(transaction)
        })
    }
}

fn has_text(buffer: &Buffer, range: &Range<Anchor>, text: &str) -> bool {
    buffer.text_for_range(range.clone()).collect::<String>() == text
}

/// Checks that the name at the caret can be renamed. Reads files, so not for the main thread.
fn prepare(query: &RenameQuery) -> Result<RenameStart> {
    with_deep_stack(|| {
        let start = name_at_caret(query)?;
        let scan = scan(query, &start.name, None);
        let mut index = Index::new(&scan.sources);
        symbol_at(&mut index, &scan, query, &start)?;
        Ok(start)
    })
}

/// Works out the rename without changing anything. Reads files, so not for the main thread.
fn plan(query: &RenameQuery, new_name: &str) -> Result<JavaRename> {
    with_deep_stack(|| plan_inner(query, new_name))
}

fn with_deep_stack<T: Send>(run: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(STACK_SIZE).spawn_scoped(scope, run)?;
        thread.join().unwrap_or_else(|_| bail!("The rename failed on this code. Nothing was changed"))
    })
}

fn plan_inner(query: &RenameQuery, new_name: &str) -> Result<JavaRename> {
    let start = name_at_caret(query)?;
    let old_name = start.name.clone();
    check_name(new_name)?;
    if new_name == old_name {
        bail!("{old_name} already has this name");
    }
    let mut scan = scan(query, &old_name, Some(new_name));
    let mut index = Index::new(&scan.sources);
    let symbol = symbol_at(&mut index, &scan, query, &start)?;
    check_declarations(&mut index, &scan, &symbol, &old_name, new_name)?;
    let doc_names = documented(&mut index, &symbol, &old_name);
    drop(index);

    let file_only = matches!(symbol.kind, SymbolKind::Local | SymbolKind::TypeParameter);
    let own_file = query.path.to_string_lossy().into_owned();
    let files = if file_only { vec![own_file.clone()] } else { scan.with_old.clone() };
    let mut usages: HashMap<String, Vec<usize>> = HashMap::default();
    let mut unsure: HashMap<String, Vec<usize>> = HashMap::default();
    for (path, occurrences) in occurrences(&scan.sources, &files, &old_name) {
        for Occurrence { at, role, meaning } in occurrences {
            match belongs(&symbol, role, &meaning) {
                Belongs::Yes => usages.entry(path.clone()).or_default().push(at),
                Belongs::Maybe => unsure.entry(path.clone()).or_default().push(at),
                Belongs::No => {}
                Belongs::Shared => bail!(
                    "{old_name} is imported in {} together with other members of that name, which keep it",
                    short(&path)
                ),
            }
        }
    }

    let moved = moved_file(&symbol, &old_name, new_name)?;
    // Names that are there already and could mean something else afterwards.
    let mut nearby: Vec<String> = if file_only {
        vec![own_file]
    } else {
        let package = symbol.top_level_type.then(|| directory(&own_place(&symbol).0).to_string());
        let near = |path: &&String| {
            usages.contains_key(*path)
                || symbol.around.contains(*path)
                || package.as_ref().is_some_and(|package| directory(path) == package)
        };
        scan.with_new.iter().filter(near).cloned().collect()
    };
    nearby.retain(|path| scan.with_new.contains(path));
    let before = occurrences(&scan.sources, &nearby, new_name);

    apply(&mut scan.sources, &usages, &old_name, new_name, moved.as_ref());
    let renamed = Renamed { usages: &usages, moved: moved.as_ref(), old: &old_name, new: new_name };
    let mut files: Vec<_> = usages.keys().chain(&nearby).map(|path| renamed.path(path)).collect();
    files.sort();
    files.dedup();
    let after: HashMap<Place, Occurrence> = occurrences(&scan.sources, &files, new_name)
        .into_iter()
        .flat_map(|(path, all)| all.into_iter().map(move |one| ((path.clone(), one.at), one)))
        .collect();
    let places: HashSet<Place> = symbol.places.iter().map(|place| renamed.place(place)).collect();
    for (path, offsets) in &usages {
        for at in offsets {
            let is_same = after.get(&renamed.place(&(path.clone(), *at))).is_some_and(|occurrence| {
                matches!(&occurrence.meaning, Meaning::Places(found, sure) if *sure != Sure::No && found.iter().all(|place| places.contains(place)))
            });
            if !is_same {
                bail!("{new_name} would mean something else in {}", line_of(query, path, *at));
            }
        }
    }
    for (path, all) in &before {
        for Occurrence { at, meaning, .. } in all {
            let expected = match meaning {
                Meaning::Places(found, sure) => {
                    Meaning::Places(found.iter().map(|place| renamed.place(place)).collect(), *sure)
                }
                other => other.clone(),
            };
            let now = after.get(&renamed.place(&(path.clone(), *at))).map(|occurrence| &occurrence.meaning);
            if now != Some(&expected) {
                bail!("{new_name} already means something else in {}", line_of(query, path, *at));
            }
        }
    }

    for (path, at) in doc_names {
        let offsets = usages.entry(path).or_default();
        offsets.push(at);
        offsets.sort_unstable();
    }
    let ranges = |found: HashMap<String, Vec<usize>>| {
        let mut files: Vec<_> = found
            .into_iter()
            .map(|(path, offsets)| (path.into(), offsets.into_iter().map(|at| at..at + old_name.len()).collect()))
            .collect();
        files.sort_by(|a: &(PathBuf, Vec<_>), b| a.0.cmp(&b.0));
        files
    };
    let (usages, unsure) = (ranges(usages), ranges(unsure));
    let moved = moved.map(|(from, to)| (from.into(), to.into()));
    Ok(JavaRename { new_name: new_name.to_string(), usages, unsure, moved, old_name })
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
/// Names that a type can't have.
const CONTEXTUAL_KEYWORDS: [&str; 5] = ["var", "yield", "record", "sealed", "permits"];

fn check_name(name: &str) -> Result<()> {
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
fn words<'s>(source: &'s str, word: &'s str) -> impl Iterator<Item = usize> + 's {
    source.match_indices(word).map(|(at, _)| at).filter(move |at| {
        !source[..*at].chars().next_back().is_some_and(is_name_char)
            && !source[at + word.len()..].chars().next().is_some_and(is_name_char)
    })
}

fn name_at_caret(query: &RenameQuery) -> Result<RenameStart> {
    let source = read(query, &query.path).context("This file can't be read")?;
    let before = source.get(..query.offset).unwrap_or(&source);
    let start = before.len() - before.chars().rev().take_while(|c| is_name_char(*c)).map(char::len_utf8).sum::<usize>();
    let name: String = source[start..].chars().take_while(|c| is_name_char(*c)).collect();
    if name.is_empty() || check_name(&name).is_err() {
        bail!("There is no name to rename at the caret");
    }
    Ok(RenameStart { range: start..start + name.len(), name })
}

fn short(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

fn line_of(query: &RenameQuery, path: &str, at: usize) -> String {
    let source = read(query, path.as_ref()).unwrap_or_default();
    let line = source.get(..at).map_or(0, |before| before.matches('\n').count()) + 1;
    format!("{}, line {line}", short(path))
}

// ---- reading the project

fn read(query: &RenameQuery, path: &Path) -> Option<String> {
    query.unsaved.get(path).cloned().or_else(|| read_source(path))
}

/// The package that a source file is in.
fn package_of(source: &str) -> &str {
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

/// The simple names after `extends`, `implements` and `new`: which types a file may inherit from.
fn inherited_names(source: &str) -> HashSet<&str> {
    let mut names = HashSet::default();
    for keyword in ["extends", "implements"] {
        for at in words(source, keyword) {
            let list = &source[at + keyword.len()..];
            let end = list.find(['{', ';', ')']).unwrap_or(list.len());
            names.extend(list[..end].split(|c| !is_name_char(c)).filter(|name| !name.is_empty()));
        }
    }
    for at in words(source, "new") {
        let created = source[at + 3..].trim_start();
        let end = created.find(|c| !is_name_char(c) && c != '.').unwrap_or(created.len());
        names.extend(created[..end].rsplit('.').next());
    }
    names
}

/// The modules that each module's build file names, and theirs.
fn dependencies(query: &RenameQuery) -> HashMap<String, HashSet<String>> {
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

fn scan(query: &RenameQuery, old: &str, new: Option<&str>) -> Scan {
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
        },
        with_old: Vec::new(),
        with_new: Vec::new(),
        heirs: HashMap::default(),
    });
    std::thread::scope(|scope| {
        for _ in 0..MAX_WORKERS {
            scope.spawn(|| {
                while let Some(path) = query.files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Some(source) = read(query, path) else {
                        continue;
                    };
                    let package = package_of(&source).replace('.', "/");
                    let name = path.to_string_lossy().into_owned();
                    let relative = format!("{package}{}{}", if package.is_empty() { "" } else { "/" }, short(&name));
                    let has_old = words(&source, old).next().is_some();
                    let has_new = new.is_some_and(|new| words(&source, new).next().is_some());
                    let inherited = inherited_names(&source);
                    let mut scan = scan.lock().unwrap_or_else(|error| error.into_inner());
                    scan.sources.project.entry(relative).or_default().push(name.clone());
                    if has_old {
                        scan.with_old.push(name.clone());
                    }
                    if has_new {
                        scan.with_new.push(name.clone());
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
    scan
}

// ---- what is renamed

fn symbol_at(index: &mut Index, scan: &Scan, query: &RenameQuery, start: &RenameStart) -> Result<Symbol> {
    let name = &start.name;
    let path = query.path.to_string_lossy();
    let file = index.load(&path, true).context("This file can't be read")?;
    let found = match index.resolve(file, start.range.start) {
        Res::Sym(found, sure) if sure != Sure::No && !found.is_empty() => found,
        Res::Sym(..) | Res::Unknown => bail!("It isn't certain what {name} means here. Rename it at its declaration"),
        Res::Lib => bail!("{name} is declared in a library"),
        Res::Other => bail!("Only classes, methods, fields, variables and type parameters can be renamed"),
    };
    let symbol = symbol(index, scan, name, found[0])?;
    let known = |(file, at): &(FileId, usize)| symbol.places.contains(&(index.files[*file].path.clone(), *at));
    if !found.iter().all(known) {
        bail!("{name} means several things here. Rename one of them at its declaration");
    }
    Ok(symbol)
}

/// All that is renamed with the declaration at `at`.
fn symbol(index: &mut Index, scan: &Scan, name: &str, (file, at): (FileId, usize)) -> Result<Symbol> {
    let types = index.files[file].types.clone();
    let place = |index: &Index, file: FileId, at: usize| (index.files[file].path.clone(), at);
    let mut symbol = Symbol {
        kind: SymbolKind::Local,
        places: HashSet::from_iter([place(index, file, at)]),
        arities: Vec::new(),
        around: HashSet::from_iter([index.files[file].path.clone()]),
        top_level_type: false,
    };
    if let Some(id) =
        types.iter().copied().find(|id| index.types[*id].at == at && index.types[*id].kind != Kind::Anonymous)
    {
        symbol.kind = SymbolKind::Type;
        symbol.top_level_type = index.files[file].top.contains(&id);
        if let Some(outer) = index.types[id].outer {
            for heir in heirs(index, scan, outer) {
                symbol.around.insert(file_of(index, heir));
            }
        }
        return Ok(symbol);
    }
    let method = types.iter().find_map(|id| {
        let method = index.types[*id].methods.iter().position(|method| method.at == at && !method.ctor)?;
        Some((*id, method))
    });
    let field = types.iter().find_map(|id| {
        let field = index.types[*id].fields.iter().position(|field| field.at == at)?;
        Some((*id, field))
    });
    if let Some(method) = method {
        return methods(index, scan, name, method, symbol);
    }
    if let Some((owner, field)) = field {
        // A component whose accessor is written out.
        if index.types[owner].fields[field].component
            && let Some(method) = accessor(index, owner, name)
        {
            return methods(index, scan, name, method, symbol);
        }
        symbol.kind = SymbolKind::Field;
        for heir in heirs(index, scan, owner) {
            symbol.around.insert(file_of(index, heir));
        }
        return Ok(symbol);
    }
    let parsed = index.files[file].clone();
    if node_at(&parsed, at).parent().is_some_and(|parent| parent.kind() == "type_parameter") {
        symbol.kind = SymbolKind::TypeParameter;
    }
    Ok(symbol)
}

fn file_of(index: &Index, id: TypeId) -> String {
    index.files[index.types[id].file].path.clone()
}

fn accessor(index: &Index, owner: TypeId, name: &str) -> Option<MethodId> {
    let methods = &index.types[owner].methods;
    let method = methods.iter().position(|method| method.name == name && !method.ctor && method.params.is_empty())?;
    Some((owner, method))
}

/// `owner` and every project type below it.
fn heirs(index: &mut Index, scan: &Scan, owner: TypeId) -> Vec<TypeId> {
    let mut found = vec![owner];
    let mut next = 0;
    while let Some(id) = found.get(next).copied() {
        next += 1;
        let (name, own_file) = (index.types[id].name.clone(), file_of(index, id));
        for path in scan.heirs.get(&name).into_iter().flatten().chain([&own_file]) {
            let Some(file) = index.load(path, true) else {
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

/// The methods that override each other, seen from every type that has several of them, and the
/// record components that some of them read.
fn methods(index: &mut Index, scan: &Scan, name: &str, start: MethodId, mut symbol: Symbol) -> Result<Symbol> {
    let declared = |index: &Index, (owner, method): MethodId| {
        let method = &index.types[owner].methods[method];
        (method.is_private || method.is_static, method.params.len(), method.varargs)
    };
    if name == "value" && index.types[start.0].kind == Kind::Annotation {
        bail!("value is what an annotation's unnamed argument sets, so it keeps its name");
    }
    symbol.kind = SymbolKind::Method;
    let mut family = vec![start];
    let mut below: Vec<TypeId> = Vec::new();
    let mut next = 0;
    while let Some(id) = family.get(next).copied() {
        next += 1;
        for heir in heirs(index, scan, id.0) {
            if !below.contains(&heir) {
                below.push(heir);
            }
        }
        if declared(index, id).0 {
            break;
        }
        for heir in below.clone() {
            let mut inherited = Vec::new();
            let gap = index.find_methods(heir, name, &mut HashSet::default(), &mut inherited);
            if !inherited.contains(&id) {
                continue;
            }
            for other in inherited {
                if family.contains(&other) || declared(index, other).0 {
                    continue;
                }
                match index.same_signature(heir, id, other) {
                    Some(false) => continue,
                    Some(true) => {}
                    None => bail!(
                        "It isn't certain which methods called {name} override each other in {}",
                        type_label(index, heir)
                    ),
                }
                if !index.files[index.types[other.0].file].project {
                    bail!(
                        "{name} overrides or implements a method of {}, which is in a library",
                        type_label(index, other.0)
                    );
                }
                family.push(other);
            }
            if gap != Gap::None {
                bail!(
                    "{} inherits from a class whose source isn't found, so {name} may override a method of it",
                    type_label(index, heir)
                );
            }
        }
    }
    symbol.places.clear();
    for id in family {
        let owner = index.types[id.0].clone();
        let method = &owner.methods[id.1];
        let path = index.files[owner.file].path.clone();
        symbol.places.insert((path.clone(), method.at));
        symbol.arities.push((method.params.len(), method.varargs));
        let component = owner.fields.iter().position(|field| field.component && field.name == name);
        let Some(component) = component.filter(|_| method.params.is_empty()) else {
            continue;
        };
        symbol.kind = SymbolKind::Component;
        symbol.places.insert((path.clone(), owner.fields[component].at));
        // The parameters of a constructor that is written out have the names of the components.
        let components = owner.fields.iter().filter(|field| field.component).count();
        let parsed = index.files[owner.file].clone();
        for constructor in owner.methods.iter().filter(|method| method.ctor && method.params.len() == components) {
            let declaration = node_at(&parsed, constructor.at).parent();
            let parameters = declaration.and_then(|declaration| field(declaration, "parameters")).map(kids);
            let parameter =
                parameters.unwrap_or_default().get(component).and_then(|parameter| field(*parameter, "name"));
            if let Some(parameter) = parameter.filter(|parameter| text(&parsed, *parameter) == name) {
                symbol.places.insert((path.clone(), parameter.start_byte()));
            }
        }
    }
    symbol.around.extend(below.into_iter().map(|id| file_of(index, id)));
    Ok(symbol)
}

fn type_label(index: &Index, id: TypeId) -> String {
    let ty = &index.types[id];
    if ty.name.is_empty() { format!("a class in {}", short(&index.files[ty.file].path)) } else { ty.name.clone() }
}

// ---- clashes

/// Two declarations of one name where only one is allowed, or where one would hide the other.
fn check_declarations(index: &mut Index, scan: &Scan, symbol: &Symbol, old: &str, new: &str) -> Result<()> {
    if matches!(symbol.kind, SymbolKind::Type | SymbolKind::TypeParameter) && CONTEXTUAL_KEYWORDS.contains(&new) {
        bail!("A type can't have the name {new}");
    }
    let mut places: Vec<_> = symbol.places.iter().cloned().collect();
    places.sort();
    for (path, at) in places {
        let Some(file) = index.load(&path, true) else {
            continue;
        };
        let parsed = index.files[file].clone();
        let node = node_at(&parsed, at);
        let owner = parsed.types.iter().copied().find(|id| {
            let ty = &index.types[*id];
            ty.fields.iter().any(|field| field.at == at) || ty.methods.iter().any(|method| method.at == at)
        });
        match (symbol.kind, owner) {
            (SymbolKind::Type, _) => check_type(index, scan, symbol, &parsed.package, (file, at), new)?,
            (SymbolKind::TypeParameter, _) => {
                if !matches!(index.type_name(file, node, new), TypeName::None) {
                    bail!("There is already a type {new} here");
                }
            }
            (_, Some(owner)) => {
                let method = index.types[owner].methods.iter().position(|method| method.at == at && !method.ctor);
                let is_field = index.types[owner].fields.iter().any(|field| field.at == at);
                for heir in heirs(index, scan, owner) {
                    if is_field && index.find_field(heir, new).is_ok() {
                        bail!("{} already has a field {new}", type_label(index, heir));
                    }
                    let mut others = Vec::new();
                    index.find_methods(heir, new, &mut HashSet::default(), &mut others);
                    for other in others {
                        if method
                            .is_some_and(|method| index.same_parameters(heir, (owner, method), other) != Some(false))
                        {
                            bail!("{} already has a method {new} with these parameters", type_label(index, heir));
                        }
                    }
                }
            }
            // A local variable, or the parameter of a record's constructor.
            (_, None) => {
                let clash = matches!(index.variable(file, node, new), Variable::Local(_));
                let mut declared = words(&parsed.text, new).filter(|at| {
                    let node = node_at(&parsed, *at);
                    matches!(index.resolve(file, *at), Res::Sym(found, _) if found == [(file, *at)])
                        && matches!(index.variable(file, node, new), Variable::Local(_) | Variable::None)
                        && matches!(index.variable(file, node, old), Variable::Local(found) if found == node_at(&parsed, found).start_byte() && symbol.places.contains(&(path.clone(), found)))
                });
                if clash || declared.next().is_some() {
                    bail!("There is already a variable {new} here");
                }
            }
        }
    }
    Ok(())
}

fn check_type(
    index: &mut Index,
    scan: &Scan,
    symbol: &Symbol,
    package: &str,
    (file, at): (FileId, usize),
    new: &str,
) -> Result<()> {
    let parsed = index.files[file].clone();
    let id = parsed.types.iter().copied().find(|id| index.types[*id].at == at).context("The type is gone")?;
    // The types around it and in it can't have the same name.
    let mut outer = index.types[id].outer;
    while let Some(id) = outer {
        if index.types[id].name == new {
            bail!("It is inside a type {new}");
        }
        outer = index.types[id].outer;
    }
    for other in parsed.types.iter().copied().filter(|other| index.types[*other].name == new) {
        let mut around = index.types[other].outer;
        while let Some(outer) = around {
            if outer == id {
                bail!("It has a type {new} in it");
            }
            around = index.types[outer].outer;
        }
    }
    if !symbol.top_level_type {
        if let Some(outer) = index.types[id].outer {
            for heir in heirs(index, scan, outer) {
                if index.member_type(heir, new).is_some() {
                    bail!("{} already has a type {new}", type_label(index, heir));
                }
            }
        }
        return Ok(());
    }
    let own = format!("{}{}", package.replace('.', "/"), if package.is_empty() { "" } else { "/" });
    let mut taken = scan.sources.project.contains_key(&format!("{own}{new}.java"));
    for path in &scan.with_new {
        if taken {
            break;
        }
        if scan.sources.project.get(&format!("{own}{}", short(path))).is_some_and(|paths| paths.contains(path))
            && let Some(file) = index.load(path, true)
        {
            taken = index.files[file].top.iter().any(|id| index.types[*id].name == new);
        }
    }
    if taken {
        bail!("The package {package} already has a type {new}");
    }
    Ok(())
}

fn own_place(symbol: &Symbol) -> Place {
    symbol.places.iter().next().cloned().unwrap_or_default()
}

/// The new place of the file that a top-level type gives its name to.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn moved_file(symbol: &Symbol, old: &str, new: &str) -> Result<Option<(String, String)>> {
    let (path, _) = own_place(symbol);
    if !symbol.top_level_type || short(&path) != format!("{old}.java") {
        return Ok(None);
    }
    let target = format!("{}/{new}.java", directory(&path));
    if Path::new(&target).exists() && !old.eq_ignore_ascii_case(new) {
        bail!("There is already a file {new}.java");
    }
    Ok(Some((path, target)))
}

/// Where a doc comment names a renamed parameter: `@param name`.
fn documented(index: &mut Index, symbol: &Symbol, old: &str) -> Vec<Place> {
    let mut found = Vec::new();
    for (path, at) in &symbol.places {
        let Some(file) = index.load(path, true) else {
            continue;
        };
        let parsed = index.files[file].clone();
        let mut node = node_at(&parsed, *at);
        let parameter_of = loop {
            let Some(parent) = node.parent() else {
                break None;
            };
            match parent.kind() {
                "formal_parameters" | "type_parameters" => break parent.parent(),
                "formal_parameter" | "spread_parameter" | "variable_declarator" | "type_parameter" => node = parent,
                _ => break None,
            }
        };
        let comment = parameter_of.and_then(|declaration| declaration.prev_sibling());
        let Some(comment) = comment.filter(|comment| comment.kind() == "block_comment") else {
            continue;
        };
        let doc = text(&parsed, comment);
        let is_type = symbol.kind == SymbolKind::TypeParameter;
        for at in words(doc, "@param").map(|at| at + "@param".len()) {
            let name = doc[at..].trim_start_matches([' ', '\t']);
            let name = if is_type { name.strip_prefix('<') } else { Some(name) };
            if let Some(name) = name
                && words(name, old).next() == Some(0)
            {
                found.push((path.clone(), comment.end_byte() - name.len()));
            }
        }
    }
    found
}

// ---- usages

enum Belongs {
    Yes,
    Maybe,
    No,
    /// One name for the renamed declaration and for others.
    Shared,
}

fn belongs(symbol: &Symbol, role: Role, meaning: &Meaning) -> Belongs {
    let could_be = match (symbol.kind, role) {
        (SymbolKind::Local | SymbolKind::TypeParameter, _) => false,
        (SymbolKind::Type, Role::Type) | (SymbolKind::Field | SymbolKind::Component, Role::Variable) => true,
        // `Name.member`: a variable or a type.
        (SymbolKind::Type, Role::Variable) => true,
        (SymbolKind::Method | SymbolKind::Component, Role::Method(arguments)) => arguments.is_none_or(|arguments| {
            symbol.arities.iter().any(|(count, varargs)| arguments == *count || *varargs && arguments + 1 >= *count)
        }),
        _ => false,
    };
    match meaning {
        Meaning::Places(found, sure) => {
            let own = found.iter().filter(|place| symbol.places.contains(*place)).count();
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

fn role(node: Node) -> Role {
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

/// What `name` means at every place in the code of `files`.
fn occurrences(sources: &Sources, files: &[String], name: &str) -> Vec<(String, Vec<Occurrence>)> {
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let work = || {
        let mut index = Index::new(sources);
        while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            let Some(file) = index.load(path, true) else {
                continue;
            };
            let parsed = index.files[file].clone();
            let mut all = Vec::new();
            for at in words(&parsed.text, name) {
                let node = node_at(&parsed, at);
                if !matches!(node.kind(), "identifier" | "type_identifier") {
                    continue;
                }
                let ambiguous = index.ambiguous.len();
                let meaning = match index.resolve(file, at) {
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
                };
                all.push(Occurrence { at, role: role(node), meaning });
            }
            found.lock().unwrap_or_else(|error| error.into_inner()).push((path.clone(), all));
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..MAX_WORKERS.min(files.len().div_ceil(8)) {
            let spawned = std::thread::Builder::new().stack_size(STACK_SIZE).spawn_scoped(scope, work);
            if spawned.is_err() {
                break;
            }
        }
        work();
    });
    found.into_inner().unwrap_or_else(|error| error.into_inner())
}

/// Makes the rename in `sources` only, to see what the names would mean afterwards.
fn apply(
    sources: &mut Sources,
    usages: &HashMap<String, Vec<usize>>,
    old: &str,
    new: &str,
    moved: Option<&(String, String)>,
) {
    for (path, offsets) in usages {
        let Some(mut source) = sources.read(path) else {
            continue;
        };
        for at in offsets.iter().rev() {
            source.replace_range(*at..*at + old.len(), new);
        }
        sources.unsaved.insert(path.clone(), source);
    }
    let Some((from, to)) = moved else {
        return;
    };
    if let Some(source) = sources.unsaved.remove(from) {
        sources.unsaved.insert(to.clone(), source);
    }
    let relative = sources.project.iter().find(|(_, paths)| paths.contains(from)).map(|(relative, _)| relative.clone());
    if let Some(relative) = relative {
        let renamed = format!("{}{new}.java", &relative[..relative.len() - short(&relative).len()]);
        sources.project.entry(relative).or_default().retain(|path| path != from);
        sources.project.retain(|_, paths| !paths.is_empty());
        sources.project.entry(renamed).or_default().push(to.clone());
    }
}

/// Where things are after the rename.
struct Renamed<'a> {
    usages: &'a HashMap<String, Vec<usize>>,
    moved: Option<&'a (String, String)>,
    old: &'a str,
    new: &'a str,
}

impl Renamed<'_> {
    fn path(&self, path: &str) -> String {
        self.moved.filter(|(from, _)| from == path).map_or(path, |(_, to)| to).to_string()
    }

    fn place(&self, (path, at): &Place) -> Place {
        let before = self.usages.get(path).map_or(0, |offsets| offsets.partition_point(|offset| offset < at));
        (self.path(path), at + before * self.new.len() - before * self.old.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARY: [(&str, &str); 9] = [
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
            "java/util/List.java",
            "package java.util; public interface List<E> { E get(int i); void forEach(java.util.function.Consumer<E> c); <R> List<R> map(java.util.function.Function<E, R> f); }",
        ),
        (
            "java/util/function/Function.java",
            "package java.util.function; public interface Function<T, R> { R apply(T t); }",
        ),
    ];

    struct Outcome {
        /// The files that change, with their new text.
        changed: Vec<(String, String)>,
        unsure: usize,
        moved: Option<(String, String)>,
    }

    /// Renames what `^` is in front of.
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn rename(files: &[(&str, &str)], new: &str) -> Result<Outcome> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("project");
        let library = directory.path().join("library");
        for (path, source) in LIBRARY {
            std::fs::create_dir_all(library.join(path).parent().unwrap())?;
            std::fs::write(library.join(path), source)?;
        }
        std::fs::write(
            library.join("java/util/function/Consumer.java"),
            "package java.util.function; public interface Consumer<T> { void accept(T t); }",
        )?;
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
        let query = RenameQuery {
            path,
            offset,
            files: all("java"),
            gradle_files: all("gradle"),
            roots: vec![root.clone()],
            unsaved: HashMap::default(),
            library: std::sync::Arc::new(move |relative| Some(library.join(relative)).filter(|path| path.is_file())),
        };
        prepare(&query)?;
        let plan = plan(&query, new)?;
        let name = |path: &PathBuf| path.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
        let changed = plan.usages.iter().map(|(path, ranges)| {
            let mut source = std::fs::read_to_string(path).unwrap();
            for range in ranges.iter().rev() {
                source.replace_range(range.clone(), new);
            }
            (name(path), source)
        });
        Ok(Outcome {
            changed: changed.collect(),
            unsure: plan.unsure.iter().map(|(_, ranges)| ranges.len()).sum(),
            moved: plan.moved.map(|(from, to)| (name(&from), name(&to))),
        })
    }

    /// One file, `A.java`.
    fn rename_in(source: &str, new: &str) -> Result<String> {
        let outcome = rename(&[("src/main/java/A.java", source)], new)?;
        assert_eq!((outcome.changed.len(), outcome.unsure), (1, 0));
        Ok(outcome.changed.into_iter().next().unwrap().1)
    }

    fn error<T>(result: Result<T>) -> String {
        result.err().expect("refused").to_string()
    }

    #[test]
    fn test_rename_local_variable_not_its_namesakes() {
        let source = "class A { int count; int f(int ^count) { return count + this.count; } int g() { int count = 1; return count; } }";
        let renamed = "class A { int count; int f(int total) { return total + this.count; } int g() { int count = 1; return count; } }";
        assert_eq!(rename_in(source, "total").unwrap(), renamed);
    }

    #[test]
    fn test_rename_parameter_with_its_doc() {
        let source = "class A {\n/**\n * The size.\n * @param size the size of size\n * @param <T> x\n */\n<T> int f(int ^size) { return size; } }";
        let renamed = "class A {\n/**\n * The size.\n * @param width the size of size\n * @param <T> x\n */\n<T> int f(int width) { return width; } }";
        assert_eq!(rename_in(source, "width").unwrap(), renamed);
    }

    #[test]
    fn test_rename_type_parameter() {
        let source = "class T {} class A<X> { <^T extends A<X>> T f(T t) { T u = t; return u; } T g; }";
        let renamed = "class T {} class A<X> { <N extends A<X>> N f(N t) { N u = t; return u; } T g; }";
        assert_eq!(rename_in(source, "N").unwrap(), renamed);
        assert_eq!(error(rename_in(source, "X")), "There is already a type X here");
    }

    #[test]
    fn test_rename_lambda_and_pattern_variables() {
        let source = "import java.util.List; class A { int size; void f(List<A> all, Object o) { all.forEach(^a -> { int x = a.size; }); if (o instanceof A a) { a.size++; } } }";
        let renamed = source.replace("^a ->", "one ->").replace("x = a.size", "x = one.size");
        assert_eq!(rename_in(source, "one").unwrap(), renamed);
        let source = source.replace('^', "").replace("instanceof A a", "instanceof A ^a");
        let renamed = source.replace("A ^a)", "A one)").replace("{ a.size++", "{ one.size++");
        assert_eq!(rename_in(&source, "one").unwrap(), renamed);
    }

    #[test]
    fn test_refuses_variable_clashes() {
        assert_eq!(
            error(rename_in("class A { void f(int ^a) { int b = a; } }", "b")),
            "There is already a variable b here"
        );
        assert_eq!(
            error(rename_in("class A { void f(int a) { int ^b = a; } }", "a")),
            "There is already a variable a here"
        );
        // The field would be read instead of the parameter, or the other way round.
        let source = "class A { int size; int f(int ^width) { return size + width; } }";
        assert_eq!(error(rename_in(source, "size")), "size already means something else in A.java, line 1");
        let source = "class A { int ^size; int f(int width) { return size + width; } }";
        assert_eq!(error(rename_in(source, "width")), "width would mean something else in A.java, line 1");
        // Not in scope at the same time.
        let source = "class A { void f() { { int ^a = 1; a++; } { int b = 2; b++; } } }";
        assert!(rename_in(source, "b").unwrap().contains("{ int b = 1; b++; } { int b = 2; b++; }"));
    }

    const SHAPE: &str =
        "package app; public interface Shape { int ^area(); default int twice() { return area() * 2; } }";
    const CIRCLE: &str = "package app; public class Circle implements Shape { @Override public int area() { return 3; } int area(int scale) { return scale; } }";
    const USE: &str = "package app.web; import app.*; import java.util.List; class Use { int area; int f(Circle c, List<Shape> all) { return c.area() + c.area(2) + all.get(0).area() + this.area; } List<Integer> g(List<Shape> all) { return all.map(Shape::area); } }";

    #[test]
    fn test_rename_method_with_overrides_but_not_overloads() {
        let files = [
            ("m/src/main/java/app/Shape.java", SHAPE),
            ("m/src/main/java/app/Circle.java", CIRCLE),
            ("w/src/main/java/app/web/Use.java", USE),
        ];
        let outcome = rename(&files, "surface").unwrap();
        assert_eq!((outcome.unsure, outcome.moved), (0, None));
        let changed: Vec<_> = outcome.changed.iter().map(|(_, source)| source.as_str()).collect();
        assert_eq!(changed[0], CIRCLE.replace("int area()", "int surface()"));
        assert_eq!(changed[1], SHAPE.replace("^area()", "surface()").replace("return area()", "return surface()"));
        assert_eq!(
            changed[2],
            USE.replace("c.area()", "c.surface()")
                .replace("(0).area()", "(0).surface()")
                .replace("Shape::area", "Shape::surface")
        );
    }

    #[test]
    fn test_method_inherited_for_an_interface_joins_it() {
        let files = [
            ("src/main/java/Base.java", "class Base { public void ^go() {} }"),
            ("src/main/java/Going.java", "interface Going { void go(); }"),
            ("src/main/java/Both.java", "class Both extends Base implements Going { }"),
            ("src/main/java/Other.java", "class Other { void go() {} void f(Going g) { g.go(); go(); } }"),
        ];
        let outcome = rename(&files, "run").unwrap();
        let changed: Vec<_> = outcome.changed.iter().map(|(_, source)| source.as_str()).collect();
        assert_eq!(
            changed,
            [
                "class Base { public void run() {} }",
                "interface Going { void run(); }",
                "class Other { void go() {} void f(Going g) { g.run(); go(); } }"
            ]
        );
    }

    #[test]
    fn test_refuses_methods_of_libraries() {
        let source = "class A { public String ^toString() { return null; } }";
        assert_eq!(
            error(rename_in(source, "text")),
            "toString overrides or implements a method of Object, which is in a library"
        );
        assert_eq!(
            error(rename_in("class A { int f(String s) { return s.^length(); } }", "size")),
            "length is declared in a library"
        );
        let source = "import org.lib.Base; class A extends Base { void ^go() {} }";
        assert_eq!(
            error(rename_in(source, "run")),
            "A inherits from a class whose source isn't found, so go may override a method of it"
        );
        // A private method overrides nothing.
        let source = "import org.lib.Base; class A extends Base { private void ^go() {} void f() { this.go(); } }";
        rename(&[("A.java", source)], "run").unwrap();
    }

    #[test]
    fn test_uncertain_usages_stay_and_are_counted() {
        let files = [
            ("src/main/java/Shape.java", "class Shape { int ^area() { return 1; } int area(int x) { return x; } }"),
            (
                "src/main/java/Use.java",
                "import org.lib.Maker; class Use { int f(Shape s) { return s.area() + Maker.make().area() + Maker.make().area(1, 2); } }",
            ),
        ];
        let outcome = rename(&files, "surface").unwrap();
        assert_eq!(outcome.unsure, 1);
        assert!(outcome.changed[1].1.contains("s.surface() + Maker.make().area() + Maker.make().area(1, 2)"));
    }

    #[test]
    fn test_refuses_method_clashes() {
        let source = "class A { void ^a(String s) {} void b(String s) {} }";
        assert_eq!(error(rename_in(source, "b")), "A already has a method b with these parameters");
        rename_in("class A { void ^a(String s) {} void b(int i) {} void f() { a(null); b(1); } }", "b").unwrap();
        // `b` of the inner class would hide the outer one.
        let source = "class A { void ^a() {} class B { void b(int i) {} void f() { a(); } } }";
        assert_eq!(error(rename_in(source, "b")), "b would mean something else in A.java, line 1");
        // A subclass has it.
        let files = [("A.java", "class A { void ^a() {} }"), ("B.java", "class B extends A { void b() {} }")];
        assert_eq!(error(rename(&files, "b")), "B already has a method b with these parameters");
    }

    #[test]
    fn test_static_imports() {
        let files = [
            (
                "src/main/java/app/Tools.java",
                "package app; public class Tools { public static int ^one() { return 1; } public static final int LIMIT = 2; }",
            ),
            (
                "src/main/java/web/Use.java",
                "package web; import static app.Tools.one; import static app.Tools.LIMIT; class Use { int f() { return one() + LIMIT; } }",
            ),
        ];
        let outcome = rename(&files, "single").unwrap();
        assert_eq!(
            outcome.changed[1].1,
            "package web; import static app.Tools.single; import static app.Tools.LIMIT; class Use { int f() { return single() + LIMIT; } }"
        );
        // The import also stands for the overload, which keeps its name.
        let files = [
            (
                files[0].0,
                "package app; public class Tools { public static int ^one() { return 1; } public static int one(int i) { return i; } }",
            ),
            files[1],
        ];
        assert_eq!(
            error(rename(&files, "single")),
            "one is imported in Use.java together with other members of that name, which keep it"
        );
    }

    #[test]
    fn test_rename_field() {
        let files = [
            ("src/main/java/A.java", "class A { protected int ^size; void f(int size) { this.size = size; } }"),
            (
                "src/main/java/B.java",
                "class B extends A { int g(B other) { return size + other.size + new C().size; } } class C { int size; }",
            ),
        ];
        let outcome = rename(&files, "width").unwrap();
        assert_eq!(outcome.changed[0].1, "class A { protected int width; void f(int size) { this.width = size; } }");
        assert_eq!(
            outcome.changed[1].1,
            "class B extends A { int g(B other) { return width + other.width + new C().size; } } class C { int size; }"
        );
        assert_eq!(
            error(rename(&[files[0], ("B.java", "class B extends A { int width; }")], "width")),
            "B already has a field width"
        );
    }

    #[test]
    fn test_rename_enum_constant() {
        let source = "enum A { ^RED, BLUE; static int f(A a) { switch (a) { case RED: return 1; default: return A.RED == a ? 2 : 3; } } }";
        let renamed = "enum A { GREEN, BLUE; static int f(A a) { switch (a) { case GREEN: return 1; default: return A.GREEN == a ? 2 : 3; } } }";
        assert_eq!(rename_in(source, "GREEN").unwrap(), renamed);
        assert_eq!(error(rename_in(source, "BLUE")), "A already has a field BLUE");
    }

    #[test]
    fn test_rename_record_component() {
        let source = "interface Sized { int size(); } record A(int ^size, String name) implements Sized { A { if (size < 0) size = 0; } int twice() { return size + size(); } static int f(Sized s, A a) { return s.size() + a.size(); } }";
        let renamed = source.replace('^', "").replace("size", "width");
        assert_eq!(rename_in(source, "width").unwrap(), renamed);
        // A constructor and an accessor that are written out; another record's component stays.
        let source = "record A(int size) { A(int size) { this.size = size; } public int ^size() { return size; } } record B(int size) { }";
        let renamed = "record A(int width) { A(int width) { this.width = width; } public int width() { return width; } } record B(int size) { }";
        assert_eq!(rename_in(source, "width").unwrap(), renamed);
    }

    #[test]
    fn test_rename_class_moves_its_file() {
        let files = [
            (
                "src/main/java/app/Order.java",
                "package app; public class ^Order { public Order() {} static Order of() { return new Order(); } static class Line {} }",
            ),
            (
                "src/main/java/web/Use.java",
                "package web; import app.Order; import app.Order.Line; class Use { Order order = Order.of(); app.Order other; Line line; String text = \"Order\"; }",
            ),
            (
                "src/main/java/web/Wild.java",
                "package web; import app.*; import java.util.List; class Wild { List<Order> all; Object f() { return all.map(Order::toString); } }",
            ),
            ("src/main/java/other/Order.java", "package other; public class Order { Order next; }"),
            ("src/main/java/other/Same.java", "package other; class Same { Order order; }"),
        ];
        let outcome = rename(&files, "Purchase").unwrap();
        assert_eq!(outcome.unsure, 0);
        assert_eq!(
            outcome.moved,
            Some(("src/main/java/app/Order.java".into(), "src/main/java/app/Purchase.java".into()))
        );
        assert_eq!(outcome.changed.len(), 3);
        assert_eq!(outcome.changed[0].1, files[0].1.replace('^', "").replace("Order", "Purchase"));
        assert_eq!(
            outcome.changed[1].1,
            "package web; import app.Purchase; import app.Purchase.Line; class Use { Purchase order = Purchase.of(); app.Purchase other; Line line; String text = \"Order\"; }"
        );
        assert_eq!(outcome.changed[2].1, files[2].1.replace("Order", "Purchase"));
    }

    #[test]
    fn test_refuses_class_clashes() {
        let order = ("src/main/java/app/Order.java", "package app; public class ^Order { class Line {} }");
        let refused = |others: &[(&str, &str)], new: &str| error(rename(&[&[order], others].concat(), new));
        assert_eq!(
            refused(&[("src/main/java/app/Item.java", "package app; class Item {}")], "Item"),
            "The package app already has a type Item"
        );
        assert_eq!(
            refused(&[("src/main/java/app/More.java", "package app; class More {} class Item {}")], "Item"),
            "The package app already has a type Item"
        );
        assert_eq!(refused(&[], "Line"), "It has a type Line in it");
        assert_eq!(refused(&[], "record"), "A type can't have the name record");
        // `String` in the same package would be the renamed class.
        let user = ("src/main/java/app/User.java", "package app; class User { String name; }");
        assert_eq!(refused(&[user], "String"), "String already means something else in User.java, line 1");
        let user = (
            "src/main/java/web/User.java",
            "package web; import app.Order; import other.Item; class User { Order o; Item i; }",
        );
        let item = ("src/main/java/other/Item.java", "package other; public class Item {}");
        assert_eq!(refused(&[user, item], "Item"), "Item already means something else in User.java, line 1");
    }

    #[test]
    fn test_rename_nested_class_leaves_the_file() {
        let source = "class A { static class ^Line { Line() {} } Line line = new Line(); A.Line other; }";
        assert_eq!(
            rename_in(source, "Row").unwrap(),
            "class A { static class Row { Row() {} } Row line = new Row(); A.Row other; }"
        );
        assert_eq!(error(rename_in(source, "A")), "It is inside a type A");
    }

    #[test]
    fn test_same_class_in_two_modules() {
        let own = "package app; public class Setup { public static void ^start() {} }";
        let other = "package app; public class Setup { public static void start() {} }";
        let user = "package app; class Main { void f() { Setup.start(); } }";
        let files = [
            ("a/src/main/java/app/Setup.java", own),
            ("a/src/main/java/app/Main.java", user),
            ("b/src/main/java/app/Setup.java", other),
            ("b/src/main/java/app/Main.java", user),
            ("c/build.gradle", "dependencies { implementation project(':a') }"),
            ("c/src/main/java/app/Main.java", user),
            ("d/src/main/java/app/Main.java", user),
        ];
        let outcome = rename(&files, "begin").unwrap();
        let changed: Vec<_> = outcome.changed.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(
            changed,
            ["a/src/main/java/app/Main.java", "a/src/main/java/app/Setup.java", "c/src/main/java/app/Main.java"]
        );
        assert_eq!(outcome.unsure, 1);
    }

    #[test]
    fn test_refuses_bad_names_and_places() {
        let source = "class A { int ^a; }";
        assert_eq!(error(rename_in(source, "class")), "class is a Java keyword");
        assert_eq!(error(rename_in(source, "1a")), "\"1a\" is not a valid Java name");
        assert_eq!(error(rename_in(source, "a b")), "\"a b\" is not a valid Java name");
        assert_eq!(error(rename_in(source, "a")), "a already has this name");
        assert_eq!(error(rename_in("^class A { }", "b")), "There is no name to rename at the caret");
        assert_eq!(
            error(rename_in("package ^app; class A { }", "b")),
            "Only classes, methods, fields, variables and type parameters can be renamed"
        );
        assert_eq!(
            error(rename_in("@interface A { String ^value(); }", "b")),
            "value is what an annotation's unnamed argument sets, so it keeps its name"
        );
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
        let names =
            inherited_names("class A<T extends X> extends b.B<C> implements D, E { Object o = new f.F() {}; G g; }");
        let mut names: Vec<_> = names.into_iter().collect();
        names.sort_unstable();
        assert_eq!(names, ["B", "C", "D", "E", "F", "X", "b", "extends", "implements"]);
    }
}
