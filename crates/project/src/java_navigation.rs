//! Go to definition for Java without a language server (`research/java-support.html`): a clicked
//! name is resolved through the file's `package` and `import` lines to a fully qualified class
//! name, which is looked up as `<source root>/<package path>/<Class>.java` in the project's
//! `src/<set>/java` folders, then in sibling repositories (a local clone of a library, such as
//! core-ng next to the project). The declaration inside the file comes from its outline.

use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use language::LibraryProvider;
use language::LibraryRoot;
use language::Location;
use language::ToOffset as _;
use text::PointUtf16;
use util::rel_path::RelPath;

use crate::Event;
use crate::LocationLink;
use crate::Project;
use crate::ProjectPath;

/// What a click on a name in Java source refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reference {
    /// A type, by its candidate fully qualified names in priority order.
    Type(Vec<String>),
    /// A member (method, field, enum constant) of a type given by candidate names.
    Member { types: Vec<String>, member: String },
    /// A name declared in this file: a member of one of its types (found through the file's
    /// outline, then its supertypes), or a local variable or parameter declared at `local`.
    InFile { member: String, local: Option<Range<usize>> },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Header {
    pub package: Option<String>,
    /// `a.b.C` imports, and `a.b.C.member` for static ones.
    pub imports: Vec<String>,
    pub static_imports: Vec<String>,
    /// `a.b` for `import a.b.*;`.
    pub wildcards: Vec<String>,
}

/// The `package` and `import` declarations; they are simple enough to read line by line.
pub(crate) fn parse_header(source: &str) -> Header {
    let mut header = Header::default();
    for line in source.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("package ") {
            header.package = Some(rest.trim_end_matches(';').trim().to_string());
        } else if let Some(rest) = line.strip_prefix("import ") {
            let rest = rest.trim_end_matches(';').trim();
            let (is_static, path) = match rest.strip_prefix("static ") {
                Some(path) => (true, path.trim()),
                None => (false, rest),
            };
            match (is_static, path.strip_suffix(".*")) {
                (false, Some(package)) => header.wildcards.push(package.to_string()),
                (true, Some(class)) => header.wildcards.push(class.to_string()),
                (true, None) => header.static_imports.push(path.to_string()),
                (false, None) => header.imports.push(path.to_string()),
            }
        }
    }
    header
}

fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn starts_upper(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_uppercase)
}

/// The identifier at `offset` with the dotted names before it (`a.b.C`, `Outer.Inner`,
/// `Type.member`), its byte range, and whether it is on an `import` line.
pub(crate) fn name_at(source: &str, offset: usize) -> Option<(Vec<String>, Range<usize>, bool)> {
    let offset = offset.min(source.len());
    let before = |at: usize| -> usize {
        source[..at].chars().rev().take_while(|c| is_identifier_char(*c)).map(char::len_utf8).sum()
    };
    let start = offset - before(offset);
    let end =
        offset + source[offset..].chars().take_while(|c| is_identifier_char(*c)).map(char::len_utf8).sum::<usize>();
    if start == end || source[start..].starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut segments = vec![source[start..end].to_string()];
    let mut cursor = start;
    while cursor > 0 && source[..cursor].ends_with('.') {
        let length = before(cursor - 1);
        if length == 0 {
            break;
        }
        segments.insert(0, source[cursor - 1 - length..cursor - 1].to_string());
        cursor = cursor - 1 - length;
    }
    let line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let on_import = source[line_start..].trim_start().starts_with("import ");
    Some((segments, start..end, on_import))
}

/// Type names declared in `source` (`class Foo`, `enum Bar`, …), in source order.
fn declared_types(source: &str) -> Vec<&str> {
    let mut types = Vec::new();
    for keyword in ["class ", "interface ", "enum ", "record ", "@interface "] {
        let mut start = 0;
        while let Some(index) = source[start..].find(keyword).map(|index| start + index) {
            let before_ok = index == 0 || !source[..index].ends_with(is_identifier_char);
            let after = &source[index + keyword.len()..];
            let name_len = after.find(|c| !is_identifier_char(c)).unwrap_or(after.len());
            if before_ok && name_len > 0 && starts_upper(&after[..name_len]) {
                types.push((index, &after[..name_len]));
            }
            start = index + keyword.len() + name_len;
        }
    }
    types.sort();
    types.into_iter().map(|(_, name)| name).collect()
}

/// Candidate fully qualified names for a simple type `name` used in a file, best first:
/// an explicit import, a type in the same package, then each wildcard import.
pub(crate) fn type_candidates(header: &Header, source: &str, name: &str) -> Vec<String> {
    if let Some(import) = header.imports.iter().find(|import| import.rsplit('.').next() == Some(name)) {
        return vec![import.clone()];
    }
    let mut candidates = Vec::new();
    let package = header.package.as_deref().map_or(String::new(), |package| format!("{package}."));
    // A type nested in this file is a member of the file's first (top-level) type.
    let declared = declared_types(source);
    if let Some(top) = declared.first()
        && *top != name
        && declared.contains(&name)
    {
        candidates.push(format!("{package}{top}.{name}"));
    }
    candidates.push(format!("{package}{name}"));
    candidates.extend(header.wildcards.iter().map(|wildcard| format!("{wildcard}.{name}")));
    candidates.dedup();
    candidates
}

/// What the dotted `segments` (the last one clicked) refer to in a file with `header`.
pub(crate) fn reference(
    header: &Header,
    source: &str,
    segments: &[String],
    on_import: bool,
    name_range: Range<usize>,
) -> Option<Reference> {
    let (clicked, qualifier) = segments.split_last()?;
    if on_import {
        let path = segments.join(".");
        if starts_upper(clicked) {
            return Some(Reference::Type(vec![path]));
        }
        // `import static a.b.C.member;`
        let (class, member) = path.rsplit_once('.')?;
        return starts_upper(class.rsplit('.').next()?)
            .then(|| Reference::Member { types: vec![class.to_string()], member: member.to_string() });
    }
    let qualifier_types = || -> Option<Vec<String>> {
        let first = qualifier.first()?;
        if starts_upper(first) {
            let rest = if qualifier.len() > 1 { format!(".{}", qualifier[1..].join(".")) } else { String::new() };
            Some(type_candidates(header, source, first).into_iter().map(|fqcn| format!("{fqcn}{rest}")).collect())
        } else {
            // A fully qualified name, `core.framework.web.Request`.
            Some(vec![qualifier.join(".")])
        }
    };
    if starts_upper(clicked) {
        if qualifier.is_empty() {
            return Some(Reference::Type(type_candidates(header, source, clicked)));
        }
        if qualifier.iter().all(|segment| !starts_upper(segment)) {
            return Some(Reference::Type(vec![segments.join(".")]));
        }
        let types = qualifier_types()?;
        return Some(Reference::Type(types.into_iter().map(|fqcn| format!("{fqcn}.{clicked}")).collect()));
    }
    // `Type.member` (a static call, a constant or an enum constant).
    if qualifier.last().is_some_and(|segment| starts_upper(segment)) {
        return Some(Reference::Member { types: qualifier_types()?, member: clicked.clone() });
    }
    // A statically imported member.
    if qualifier.is_empty()
        && let Some(import) =
            header.static_imports.iter().find(|import| import.rsplit('.').next() == Some(clicked.as_str()))
    {
        let (class, member) = import.rsplit_once('.')?;
        return Some(Reference::Member { types: vec![class.to_string()], member: member.to_string() });
    }
    match qualifier {
        // `this.field`, `this.method()`.
        [this] if this == "this" => Some(Reference::InFile { member: clicked.clone(), local: None }),
        // A method or field of this class, or a local variable / parameter.
        [] => {
            let is_call = source[name_range.end..].trim_start().starts_with('(');
            let local = (!is_call)
                .then(|| declared_type_of(source, clicked, name_range.start))
                .flatten()
                .map(|(_, declaration)| declaration)
                .filter(|declaration| *declaration != name_range);
            Some(Reference::InFile { member: clicked.clone(), local })
        }
        // `variable.member`, through the variable's declared type.
        [variable] => {
            let (type_name, _) = declared_type_of(source, variable, name_range.start)?;
            let types = if type_name.contains('.') && !starts_upper(&type_name) {
                vec![type_name]
            } else {
                let (first, rest) =
                    type_name.split_once('.').map_or((type_name.as_str(), ""), |(first, rest)| (first, rest));
                let rest = if rest.is_empty() { String::new() } else { format!(".{rest}") };
                type_candidates(header, source, first).into_iter().map(|fqcn| format!("{fqcn}{rest}")).collect()
            };
            Some(Reference::Member { types, member: clicked.clone() })
        }
        // Chained calls (`a.b().c`) need type inference.
        _ => None,
    }
}

const NOT_TYPES: [&str; 12] =
    ["return", "new", "else", "throw", "case", "yield", "assert", "do", "this", "super", "package", "import"];

/// The declared type of variable `name` (field, parameter, local, for-each or catch variable,
/// pattern) and the range of the name in its declaration: the nearest declaration before
/// `before`, else the first one after it (a field declared below its use). Generics and array
/// brackets are dropped; `var x = new Foo<>()` gives `Foo`.
pub(crate) fn declared_type_of(source: &str, name: &str, before: usize) -> Option<(String, Range<usize>)> {
    let mut best: Option<(String, Range<usize>)> = None;
    let mut start = 0;
    while let Some(index) = source[start..].find(name).map(|index| start + index) {
        start = index + name.len();
        let whole_word = !source[..index].ends_with(is_identifier_char)
            && !source[index + name.len()..].starts_with(is_identifier_char);
        let after = source[index + name.len()..].trim_start();
        let ends_declaration = after.starts_with(['=', ';', ',', ')', ':']) && !after.starts_with("==");
        if !whole_word || !ends_declaration {
            continue;
        }
        let Some(type_name) = type_before(&source[..index]) else {
            continue;
        };
        let type_name = if type_name == "var" {
            let Some(created) = after.strip_prefix('=').map(str::trim_start).and_then(|rest| rest.strip_prefix("new "))
            else {
                continue;
            };
            created.trim_start().split(|c: char| !(is_identifier_char(c) || c == '.')).next()?.to_string()
        } else {
            type_name
        };
        let found = (type_name, index..index + name.len());
        if index < before {
            best = Some(found);
        } else if best.is_none() {
            return Some(found);
        } else {
            break;
        }
    }
    best
}

/// The type written right before a declared name: `Map<String, List<Foo>> ` → `Map`,
/// `core.framework.Foo[] ` → `core.framework.Foo`; `None` when it isn't a type.
fn type_before(prefix: &str) -> Option<String> {
    let mut text = prefix.trim_end();
    if !prefix.ends_with(char::is_whitespace) {
        return None;
    }
    loop {
        if let Some(rest) = text.strip_suffix("[]").or_else(|| text.strip_suffix("...")) {
            text = rest.trim_end();
        } else if text.ends_with('>') {
            let mut depth = 0;
            let mut cut = None;
            for (index, c) in text.char_indices().rev() {
                match c {
                    '>' => depth += 1,
                    '<' => {
                        depth -= 1;
                        if depth == 0 {
                            cut = Some(index);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            text = text[..cut?].trim_end();
        } else {
            break;
        }
    }
    let length: usize =
        text.chars().rev().take_while(|c| is_identifier_char(*c) || *c == '.').map(char::len_utf8).sum();
    let type_name = &text[text.len() - length..];
    let simple = type_name.rsplit('.').next()?;
    (!type_name.is_empty() && !NOT_TYPES.contains(&type_name) && (starts_upper(simple) || type_name == "var"))
        .then(|| type_name.to_string())
}

/// The types `type_name` extends or implements, as written (`Repository<Order>` → `Repository`).
pub(crate) fn supertypes(source: &str, type_name: &str) -> Vec<String> {
    let declaration = ["class ", "interface ", "enum ", "record "].iter().find_map(|keyword| {
        let pattern = format!("{keyword}{type_name}");
        let mut start = 0;
        while let Some(index) = source[start..].find(&pattern).map(|index| start + index) {
            start = index + pattern.len();
            if !source[start..].starts_with(is_identifier_char) {
                return Some(start);
            }
        }
        None
    });
    let Some(start) = declaration else {
        return Vec::new();
    };
    let Some(header) = source[start..].find('{').map(|end| &source[start..start + end]) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for keyword in ["extends", "implements"] {
        let Some(index) = header.find(&format!(" {keyword} ")) else {
            continue;
        };
        let list = &header[index + keyword.len() + 2..];
        let list = ["implements", "permits"]
            .iter()
            .filter(|next| **next != keyword)
            .filter_map(|next| list.find(&format!(" {next} ")))
            .min()
            .map_or(list, |end| &list[..end]);
        let mut depth = 0;
        let mut current = String::new();
        for c in list.chars() {
            match c {
                '<' => depth += 1,
                '>' => depth -= 1,
                ',' if depth == 0 => names.push(std::mem::take(&mut current)),
                c if depth == 0 => current.push(c),
                _ => {}
            }
        }
        names.push(current);
    }
    names.into_iter().map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).collect()
}

/// Where a fully qualified name may live: `a/b/Outer/Inner.java` is never a file, so each split
/// at an upper-case segment gives the file and the nested types inside it.
pub(crate) fn file_candidates(fqcn: &str) -> Vec<(String, Vec<String>)> {
    let segments: Vec<&str> = fqcn.split('.').collect();
    (1..=segments.len())
        .rev()
        .filter(|&end| starts_upper(segments[end - 1]))
        .map(|end| {
            let path = format!("{}.java", segments[..end].join("/"));
            (path, segments[end..].iter().map(|segment| segment.to_string()).collect())
        })
        .collect()
}

/// Whether `path` (relative, with `/`) is a Java source root: `…/src/<set>/java`.
pub(crate) fn is_source_root(path: &str) -> bool {
    let components: Vec<&str> = path.split('/').collect();
    matches!(components.as_slice(), [.., "src", _, "java"])
}

/// Packages that have no source anywhere a project would keep it.
fn is_platform_package(fqcn: &str) -> bool {
    ["java.", "javax.", "jdk.", "sun."].iter().any(|prefix| fqcn.starts_with(prefix))
}

/// Sibling repositories' source roots that resolved a class: files under them open as a
/// read-only library named after the repository.
static LIBRARY_ROOTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub struct JavaSourcesLibraryProvider;

impl LibraryProvider for JavaSourcesLibraryProvider {
    fn library_root(&self, abs_path: &Path) -> Option<LibraryRoot> {
        let roots = LIBRARY_ROOTS.lock().ok()?;
        let root = roots.iter().find(|root| abs_path.starts_with(root))?;
        Some(LibraryRoot { path: root.clone(), name: root.file_name()?.to_string_lossy().into_owned() })
    }
}

/// A sibling repository's file for `relative` (`a/b/C.java`): `<sibling>/<module>/src/main/java/…`
/// or a single-module `<sibling>/src/main/java/…`. Returns the repository and the file.
fn find_in_siblings(parents: &[PathBuf], skip: &[PathBuf], relative: &str) -> Vec<(PathBuf, PathBuf)> {
    let mut found = Vec::new();
    for parent in parents {
        let Ok(siblings) = std::fs::read_dir(parent) else {
            continue;
        };
        for sibling in siblings.flatten().map(|entry| entry.path()) {
            let hidden = sibling.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'));
            if hidden || !sibling.is_dir() || skip.contains(&sibling) {
                continue;
            }
            let single = sibling.join("src/main/java").join(relative);
            if single.is_file() {
                found.push((sibling, single));
                continue;
            }
            let Ok(modules) = std::fs::read_dir(&sibling) else {
                continue;
            };
            for module in modules.flatten().map(|entry| entry.path()) {
                let file = module.join("src/main/java").join(relative);
                if file.is_file() {
                    found.push((sibling.clone(), file));
                }
            }
        }
    }
    found
}

/// The version a project pins for `artifact` in `gradle/libs.versions.toml`
/// (`module = "group:artifact"` with `version.ref` or `version`).
pub(crate) fn pinned_version(catalog: &str, artifact: &str) -> Option<String> {
    let line = catalog.lines().find(|line| line.contains(&format!(":{artifact}\"")))?;
    let value = |key: &str| -> Option<String> {
        let rest = &line[line.find(key)? + key.len()..];
        let rest = rest.trim_start().strip_prefix('=')?.trim_start().strip_prefix('"')?;
        Some(rest[..rest.find('"')?].to_string())
    };
    if let Some(reference) = value("version.ref") {
        let declaration = catalog.lines().find(|line| line.trim_start().starts_with(&format!("{reference} ")))?;
        let rest = &declaration[declaration.find('"')? + 1..];
        return Some(rest[..rest.find('"')?].to_string());
    }
    value("version")
}

/// The warning for a clone whose latest tag isn't the version the project pins, if they differ.
pub(crate) fn version_mismatch(repo: &str, artifact: &str, pinned: &str, tag: &str) -> Option<String> {
    let tag = tag.trim();
    (!tag.is_empty() && tag.trim_start_matches('v') != pinned.trim_start_matches('v'))
        .then(|| format!("{repo} is at {tag}, but this project uses {artifact} {pinned}: its code may differ."))
}

/// Sibling repositories already checked for a version mismatch this session.
static VERSION_CHECKED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// One step of a lookup: a type by candidate names, or a buffer already known to hold the member.
enum Lookup {
    Types { types: Vec<String>, member: Option<String> },
    InFile { buffer: Entity<Buffer>, member: String },
}

/// Candidate fully qualified names for a type written as `name` (`Foo`, `Outer.Inner`,
/// `core.framework.Foo`) in a file.
fn resolve_type_name(header: &Header, source: &str, name: &str) -> Vec<String> {
    let (first, rest) = name.split_once('.').map_or((name, ""), |(first, rest)| (first, rest));
    if !starts_upper(first) {
        return vec![name.to_string()];
    }
    let rest = if rest.is_empty() { String::new() } else { format!(".{rest}") };
    type_candidates(header, source, first).into_iter().map(|fqcn| format!("{fqcn}{rest}")).collect()
}

/// How many types a member lookup may visit through supertypes before giving up.
const MAX_LOOKUPS: usize = 16;

impl Project {
    /// Go to definition in a Java buffer, by name resolution instead of a language server.
    pub(crate) fn java_definitions(
        &self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &Context<Self>,
    ) -> Task<Result<Option<Vec<LocationLink>>>> {
        let snapshot = buffer.read(cx).snapshot();
        let source = snapshot.text();
        let offset = position.to_offset(&snapshot);
        let Some((segments, range, on_import)) = name_at(&source, offset) else {
            return Task::ready(Ok(None));
        };
        let header = parse_header(&source);
        let Some(reference) = reference(&header, &source, &segments, on_import, range.clone()) else {
            return Task::ready(Ok(None));
        };
        let origin = Location {
            buffer: buffer.clone(),
            range: snapshot.anchor_after(range.start)..snapshot.anchor_before(range.end),
        };
        let first = match reference {
            Reference::InFile { local: Some(local), .. } => {
                let target = snapshot.anchor_after(local.start)..snapshot.anchor_before(local.end);
                let target = Location { buffer: buffer.clone(), range: target };
                return Task::ready(Ok(Some(vec![LocationLink { origin: Some(origin), target }])));
            }
            Reference::InFile { member, local: None } => Lookup::InFile { buffer: buffer.clone(), member },
            Reference::Type(types) => Lookup::Types { types, member: None },
            Reference::Member { types, member } => Lookup::Types { types, member: Some(member) },
        };

        // The project's `src/<set>/java` folders, from the worktrees. Files under them are checked
        // on disk: folders deep outside a git repository are only scanned once expanded.
        let source_roots: Vec<SourceRoot> = self
            .visible_worktrees(cx)
            .flat_map(|worktree| {
                let worktree = worktree.read(cx);
                let roots: Vec<_> = worktree
                    .entries(false, 0)
                    .filter(|entry| entry.is_dir() && is_source_root(&entry.path.as_std_path().to_string_lossy()))
                    .map(|entry| SourceRoot {
                        worktree_id: worktree.id(),
                        path: entry.path.clone(),
                        abs_path: worktree.absolutize(&entry.path),
                    })
                    .collect();
                roots
            })
            .collect();
        let roots: Vec<PathBuf> =
            self.visible_worktrees(cx).map(|worktree| worktree.read(cx).abs_path().to_path_buf()).collect();
        let parents: Vec<PathBuf> = roots.iter().filter_map(|root| root.parent().map(Path::to_path_buf)).collect();
        let catalogs: Vec<PathBuf> = roots.iter().map(|root| root.join("gradle/libs.versions.toml")).collect();

        cx.spawn(async move |this, cx| {
            let mut pending = std::collections::VecDeque::from([first]);
            let mut visited = std::collections::HashSet::new();
            let mut links = Vec::new();
            let mut lookups = 0;
            while let Some(lookup) = pending.pop_front() {
                lookups += 1;
                if lookups > MAX_LOOKUPS {
                    break;
                }
                let (buffers, member, in_file) = match lookup {
                    Lookup::InFile { buffer, member } => (vec![(buffer, Vec::new())], Some(member), true),
                    Lookup::Types { types, member } => {
                        let targets = {
                            let (source_roots, types) = (source_roots.clone(), types.clone());
                            cx.background_spawn(async move { project_targets(&source_roots, &types) }).await
                        };
                        let targets = if targets.is_empty() {
                            sibling_targets(&types, &parents, &roots, &catalogs, &this, cx).await
                        } else {
                            targets
                        };
                        let mut buffers = Vec::new();
                        for (target, nested) in targets {
                            let opened = this
                                .update(cx, |project, cx| match target {
                                    Target::Project(path) => project.open_buffer(path, cx),
                                    Target::External(path) => project.open_local_buffer(path, cx),
                                })?
                                .await?;
                            buffers.push((opened, nested));
                        }
                        (buffers, member, false)
                    }
                };
                for (target, nested) in buffers {
                    // A buffer that was just opened gets its language later; the outline needs it now.
                    if target.read_with(cx, |buffer, _| buffer.language().is_none()) {
                        let languages = this.read_with(cx, |project, _| project.languages().clone())?;
                        let java = languages.language_for_name("Java").await?;
                        target.update(cx, |buffer, cx| buffer.set_language(Some(java), cx));
                    }
                    // Buffers opened outside an editor defer parsing until shown.
                    target.update(cx, |buffer, cx| buffer.ensure_parsed(cx));
                    target.read_with(cx, |buffer, _| buffer.parsing_idle()).await;
                    let ranges = target
                        .read_with(cx, |buffer, _| declaration_ranges(buffer, &nested, member.as_deref(), in_file));
                    if !ranges.is_empty() {
                        links.extend(ranges.into_iter().map(|range| LocationLink {
                            origin: Some(origin.clone()),
                            target: Location { buffer: target.clone(), range },
                        }));
                        continue;
                    }
                    // Not declared here: look in the types this one extends or implements.
                    let Some(member) = &member else {
                        continue;
                    };
                    let text = target.read_with(cx, |buffer, _| buffer.text());
                    let header = parse_header(&text);
                    let type_name = match nested.last() {
                        Some(name) => name.clone(),
                        None => declared_types(&text).first().map(|name| name.to_string()).unwrap_or_default(),
                    };
                    for supertype in supertypes(&text, &type_name) {
                        let types = resolve_type_name(&header, &text, &supertype);
                        if visited.insert(types.clone()) {
                            pending.push_back(Lookup::Types { types, member: Some(member.clone()) });
                        }
                    }
                }
                // The nearest declarations win over ones further up the type hierarchy.
                if !links.is_empty() {
                    break;
                }
            }
            Ok((!links.is_empty()).then_some(links))
        })
    }
}

#[derive(Clone)]
struct SourceRoot {
    worktree_id: worktree::WorktreeId,
    path: std::sync::Arc<RelPath>,
    abs_path: PathBuf,
}

/// Project files for the first of `types` found under a source root, with nested type names.
fn project_targets(source_roots: &[SourceRoot], types: &[String]) -> Vec<(Target, Vec<String>)> {
    let mut targets = Vec::new();
    for fqcn in types {
        for (relative, nested) in file_candidates(fqcn) {
            let Ok(file) = RelPath::from_unix_str(&relative) else {
                continue;
            };
            for root in source_roots {
                if root.abs_path.join(&relative).is_file() {
                    let path = root.path.join(file).into_arc();
                    targets
                        .push((Target::Project(ProjectPath { worktree_id: root.worktree_id, path }), nested.clone()));
                }
            }
        }
        if !targets.is_empty() {
            break;
        }
    }
    targets
}

/// Files for `types` in sibling repositories (local clones of dependencies). Each repository that
/// resolves a name becomes a read-only library and gets its version checked once.
async fn sibling_targets(
    types: &[String],
    parents: &[PathBuf],
    roots: &[PathBuf],
    catalogs: &[PathBuf],
    this: &gpui::WeakEntity<Project>,
    cx: &mut gpui::AsyncApp,
) -> Vec<(Target, Vec<String>)> {
    let lookups: Vec<(String, Vec<String>)> =
        types.iter().filter(|fqcn| !is_platform_package(fqcn)).flat_map(|fqcn| file_candidates(fqcn)).collect();
    let (parents, roots) = (parents.to_vec(), roots.to_vec());
    let found: Vec<(PathBuf, PathBuf, Vec<String>)> = cx
        .background_spawn(async move {
            for (relative, nested) in lookups {
                let found = find_in_siblings(&parents, &roots, &relative);
                if !found.is_empty() {
                    return found.into_iter().map(|(repo, file)| (repo, file, nested.clone())).collect();
                }
            }
            Vec::new()
        })
        .await;
    let mut targets = Vec::new();
    for (repo, file, nested) in found {
        if let Ok(mut known) = LIBRARY_ROOTS.lock()
            && !known.contains(&repo)
        {
            known.push(repo.clone());
        }
        this.update(cx, |_, cx| check_version(&repo, &file, catalogs, cx)).ok();
        targets.push((Target::External(file), nested));
    }
    targets
}

enum Target {
    Project(ProjectPath),
    External(PathBuf),
}

/// Where `nested` types and then `member` are declared in a parsed Java buffer, by its outline.
/// A type with no nested names is its file's first type; a missing member resolves to nothing.
fn declaration_ranges(
    buffer: &Buffer,
    nested: &[String],
    member: Option<&str>,
    in_file: bool,
) -> Vec<Range<text::Anchor>> {
    let outline = buffer.snapshot().outline(None);
    let name = |item: &language::OutlineItem<text::Anchor>| -> String {
        let range = item.name_ranges.first().cloned().unwrap_or(0..item.text.len());
        item.text[range].split('(').next().unwrap_or_default().to_string()
    };
    let items = &outline.items;
    // A name used in this file: declared by any of its types, nested ones included.
    if in_file {
        return items
            .iter()
            .filter(|item| member.is_some_and(|member| name(item) == member))
            .map(|item| item.selection_range.clone())
            .collect();
    }
    // The type: the first top-level type, then each nested one below it.
    let Some(mut index) = items.iter().position(|item| item.depth == 0) else {
        // No outline (an empty or unparsable file): its start.
        let start = buffer.anchor_before(0);
        return vec![start..start];
    };
    for nested in nested {
        let depth = items[index].depth;
        let Some(found) = items[index + 1..]
            .iter()
            .take_while(|item| item.depth > depth)
            .position(|item| item.depth == depth + 1 && name(item) == *nested)
        else {
            return Vec::new();
        };
        index += 1 + found;
    }
    let type_item = &items[index];
    let Some(member) = member else {
        return vec![type_item.selection_range.clone()];
    };
    items[index + 1..]
        .iter()
        .take_while(|item| item.depth > type_item.depth)
        .filter(|item| item.depth == type_item.depth + 1 && name(item) == member)
        .map(|item| item.selection_range.clone())
        .collect()
}

/// Warns once per session when a sibling clone's latest tag differs from the version the project
/// pins for that module (`core-ng-project` at 9.7.0 while `gradle/libs.versions.toml` says 9.6.7).
fn check_version(repo: &Path, file: &Path, catalogs: &[PathBuf], cx: &Context<Project>) {
    if let Ok(mut checked) = VERSION_CHECKED.lock() {
        if checked.iter().any(|path| path == repo) {
            return;
        }
        checked.push(repo.to_path_buf());
    }
    // The module is the directory above `src/main/java`, named like its artifact.
    let Some(module) = file.strip_prefix(repo).ok().and_then(|path| path.components().next()) else {
        return;
    };
    let artifact = module.as_os_str().to_string_lossy().into_owned();
    let (repo, catalogs) = (repo.to_path_buf(), catalogs.to_vec());
    cx.spawn(async move |this, cx| {
        let checked = cx
            .background_spawn(async move {
                let pinned = catalogs
                    .iter()
                    .filter_map(|catalog| std::fs::read_to_string(catalog).ok())
                    .find_map(|catalog| pinned_version(&catalog, &artifact))?;
                let output = async_macos::command::new_command("git")
                    .args(["describe", "--tags", "--abbrev=0"])
                    .current_dir(&repo)
                    .output()
                    .await
                    .ok()?;
                let tag = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let name = repo.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                output.status.success().then(|| version_mismatch(&name, &artifact, &pinned, &tag)).flatten()
            })
            .await;
        if let Some(message) = checked {
            this.update(cx, |_, cx| {
                cx.emit(Event::Toast { notification_id: "java-sources-version".into(), message, link: None })
            })
            .ok();
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "package app.order.web;\n\nimport app.order.api.OrderWebService;\nimport \
                          core.framework.inject.Inject;\nimport app.sync.SyncOrderLog.OrderStatus;\nimport \
                          app.common.*;\nimport static core.framework.util.Strings.format;\n\npublic class OrderWebServiceImpl \
                          implements OrderWebService {\n    @Inject\n    Dates dates;\n    enum Kind { A }\n}\n";

    fn header() -> Header {
        parse_header(SOURCE)
    }

    fn segments(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn test_parse_header() {
        let header = header();
        assert_eq!(header.package.as_deref(), Some("app.order.web"));
        assert_eq!(
            header.imports,
            ["app.order.api.OrderWebService", "core.framework.inject.Inject", "app.sync.SyncOrderLog.OrderStatus"]
        );
        assert_eq!(header.wildcards, ["app.common"]);
        assert_eq!(header.static_imports, ["core.framework.util.Strings.format"]);
    }

    #[test]
    fn test_name_at() {
        let source = "x = core.framework.web.Request.class; Dates.chinaToday();";
        let request = source.find("Request").unwrap() + 2;
        let (names, range, on_import) = name_at(source, request).unwrap();
        assert_eq!(names, ["core", "framework", "web", "Request"]);
        assert_eq!(&source[range], "Request");
        assert!(!on_import);
        let today = source.find("chinaToday").unwrap();
        assert_eq!(name_at(source, today).unwrap().0, ["Dates", "chinaToday"]);
        // The end of a name still counts, as when the cursor sits right after it.
        assert_eq!(name_at(source, source.find("Dates").unwrap() + 5).unwrap().0, ["Dates"]);
        assert!(name_at(source, source.find(" = ").unwrap() + 1).is_none());
        let import = "import core.framework.inject.Inject;";
        assert!(name_at(import, import.len() - 3).unwrap().2);
    }

    #[test]
    fn test_reference_resolves_types() {
        let header = header();
        let resolve = |names: &[&str]| reference(&header, SOURCE, &segments(names), false, 0..0);
        assert_eq!(resolve(&["OrderWebService"]), Some(Reference::Type(vec!["app.order.api.OrderWebService".into()])));
        assert_eq!(resolve(&["Inject"]), Some(Reference::Type(vec!["core.framework.inject.Inject".into()])));
        // Same package first, then wildcard imports.
        assert_eq!(
            resolve(&["Dates"]),
            Some(Reference::Type(vec!["app.order.web.Dates".into(), "app.common.Dates".into()]))
        );
        // A nested type through an import of its outer type, and a fully qualified name.
        assert_eq!(
            resolve(&["OrderWebService", "Status"]),
            Some(Reference::Type(vec!["app.order.api.OrderWebService.Status".into()]))
        );
        assert_eq!(
            resolve(&["core", "framework", "web", "Request"]),
            Some(Reference::Type(vec!["core.framework.web.Request".into()]))
        );
    }

    #[test]
    fn test_reference_resolves_members() {
        let header = header();
        let resolve = |names: &[&str], on_import| reference(&header, SOURCE, &segments(names), on_import, 0..0);
        assert_eq!(
            resolve(&["Dates", "chinaToday"], false),
            Some(Reference::Member {
                types: vec!["app.order.web.Dates".into(), "app.common.Dates".into()],
                member: "chinaToday".into()
            })
        );
        assert_eq!(
            resolve(&["format"], false),
            Some(Reference::Member { types: vec!["core.framework.util.Strings".into()], member: "format".into() })
        );
        assert_eq!(
            resolve(&["core", "framework", "util", "Strings", "format"], true),
            Some(Reference::Member { types: vec!["core.framework.util.Strings".into()], member: "format".into() })
        );
        // A package segment of an import is not a declaration.
        assert_eq!(resolve(&["core", "framework"], true), None);
    }

    #[test]
    fn test_reference_through_variables_and_this() {
        let source = "package app.order;\nimport core.framework.db.Repository;\nclass OrderService {\n    \
                      Repository<Order> orderRepository;\n    void create(OrderRequest request) {\n        \
                      var order = new Order();\n        orderRepository.insert(order);\n        \
                      request.validate();\n        order.id = 1;\n        this.orderRepository.get(1);\n        \
                      validate();\n        log(order);\n    }\n}\n";
        let header = parse_header(source);
        let at = |names: &[&str], text: &str| {
            let start = source.find(text).unwrap();
            reference(&header, source, &segments(names), false, start..start + names.last().unwrap().len())
        };
        assert_eq!(
            at(&["orderRepository", "insert"], "insert"),
            Some(Reference::Member { types: vec!["core.framework.db.Repository".into()], member: "insert".into() })
        );
        assert_eq!(
            at(&["request", "validate"], "validate();\n        order"),
            Some(Reference::Member { types: vec!["app.order.OrderRequest".into()], member: "validate".into() })
        );
        // `var x = new Foo()` takes the created type.
        assert_eq!(
            at(&["order", "id"], "id = 1"),
            Some(Reference::Member { types: vec!["app.order.Order".into()], member: "id".into() })
        );
        assert_eq!(
            at(&["this", "orderRepository"], "orderRepository.get"),
            Some(Reference::InFile { member: "orderRepository".into(), local: None })
        );
        // A call of this class's method, and a local variable used later.
        assert_eq!(
            at(&["validate"], "validate();\n        log"),
            Some(Reference::InFile { member: "validate".into(), local: None })
        );
        let declaration = source.find("order = new").unwrap();
        assert_eq!(
            at(&["order"], "order);"),
            Some(Reference::InFile { member: "order".into(), local: Some(declaration..declaration + 5) })
        );
        // Chains need type inference.
        assert_eq!(at(&["a", "b", "c"], "insert"), None);
    }

    #[test]
    fn test_declared_type_of() {
        let source = "class A {\n  Map<String, List<Foo>> cache;\n  void run(core.framework.Bar bar, int[] counts, \
                      String... names) {\n    for (Item item : items) {}\n    try {} catch (IOException e) {}\n    \
                      return cache;\n  }\n  Late late;\n}\n";
        let ty = |name: &str| declared_type_of(source, name, source.find("return").unwrap()).map(|(ty, _)| ty);
        assert_eq!(ty("cache").as_deref(), Some("Map"));
        assert_eq!(ty("bar").as_deref(), Some("core.framework.Bar"));
        assert_eq!(ty("item").as_deref(), Some("Item"));
        assert_eq!(ty("e").as_deref(), Some("IOException"));
        assert_eq!(ty("names").as_deref(), Some("String"));
        // A field declared after its use.
        assert_eq!(ty("late").as_deref(), Some("Late"));
        // A primitive has no type to look into, and `return cache;` is not a declaration.
        assert_eq!(ty("counts"), None);
        assert_eq!(declared_type_of("x = 1; return y;", "y", 0), None);
    }

    #[test]
    fn test_supertypes() {
        let source = "public class OrderRepository extends AbstractRepository<Order, Map<String, Long>> implements \
                      Repository<Order>, core.framework.Closeable {\n}\ninterface Api extends Base, Other {}\n";
        assert_eq!(
            supertypes(source, "OrderRepository"),
            ["AbstractRepository", "Repository", "core.framework.Closeable"]
        );
        assert_eq!(supertypes(source, "Api"), ["Base", "Other"]);
        assert!(supertypes(source, "Missing").is_empty());
        assert!(supertypes("enum Kind { A }", "Kind").is_empty());
    }

    #[test]
    fn test_resolve_type_name() {
        let header = header();
        assert_eq!(resolve_type_name(&header, SOURCE, "OrderWebService"), ["app.order.api.OrderWebService"]);
        assert_eq!(
            resolve_type_name(&header, SOURCE, "OrderWebService.Status"),
            ["app.order.api.OrderWebService.Status"]
        );
        assert_eq!(resolve_type_name(&header, SOURCE, "core.framework.Closeable"), ["core.framework.Closeable"]);
    }

    #[test]
    fn test_file_candidates() {
        assert_eq!(file_candidates("a.b.C"), [("a/b/C.java".to_string(), vec![])]);
        assert_eq!(
            file_candidates("app.sync.SyncOrderLog.OrderStatus"),
            [
                ("app/sync/SyncOrderLog/OrderStatus.java".to_string(), vec![]),
                ("app/sync/SyncOrderLog.java".to_string(), vec!["OrderStatus".to_string()]),
            ]
        );
    }

    #[test]
    fn test_is_source_root() {
        assert!(is_source_root("backend/order-service/src/main/java"));
        assert!(is_source_root("src/test/java"));
        assert!(!is_source_root("backend/order-service/src/main/resources"));
        assert!(!is_source_root("java"));
    }

    #[test]
    fn test_pinned_version() {
        let catalog = "[versions]\ncoreng = \"9.6.7\"\n\n[libraries]\ncoreng = { module = \"core.framework:core-ng\", \
                       version.ref = \"coreng\" }\njunit = { module = \"org.junit:junit\", version = \"4.13\" }\n";
        assert_eq!(pinned_version(catalog, "core-ng").as_deref(), Some("9.6.7"));
        assert_eq!(pinned_version(catalog, "junit").as_deref(), Some("4.13"));
        assert_eq!(pinned_version(catalog, "core-ng-api"), None);
    }

    #[test]
    fn test_version_mismatch() {
        assert_eq!(version_mismatch("core-ng-project", "core-ng", "9.6.7", "9.6.7"), None);
        assert_eq!(version_mismatch("core-ng-project", "core-ng", "9.6.7", "v9.6.7"), None);
        assert_eq!(version_mismatch("core-ng-project", "core-ng", "9.6.7", ""), None);
        assert_eq!(
            version_mismatch("core-ng-project", "core-ng", "9.6.7", "9.7.0").as_deref(),
            Some("core-ng-project is at 9.7.0, but this project uses core-ng 9.6.7: its code may differ.")
        );
    }

    #[test]
    fn test_library_provider_only_knows_resolved_roots() {
        let root = PathBuf::from("/tmp/java-nav-test/core-ng-project");
        let file = root.join("core-ng/src/main/java/core/framework/web/Request.java");
        assert_eq!(JavaSourcesLibraryProvider.library_root(&file), None);
        LIBRARY_ROOTS.lock().unwrap().push(root.clone());
        let library = JavaSourcesLibraryProvider.library_root(&file).unwrap();
        assert_eq!((library.path, library.name.as_str()), (root, "core-ng-project"));
    }

    #[test]
    fn test_project_targets_checks_source_roots_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app/src/main/java");
        std::fs::create_dir_all(root.join("app/base")).unwrap();
        std::fs::write(root.join("app/base/BaseService.java"), "").unwrap();
        let roots = [SourceRoot {
            worktree_id: worktree::WorktreeId::from_usize(1),
            path: RelPath::from_unix_str("app/src/main/java").unwrap().into_arc(),
            abs_path: root,
        }];
        let targets = project_targets(&roots, &["app.svc.BaseService".into(), "app.base.BaseService.Inner".into()]);
        let [(Target::Project(path), nested)] = targets.as_slice() else {
            panic!("expected one project file");
        };
        assert_eq!(path.path.as_std_path(), Path::new("app/src/main/java/app/base/BaseService.java"));
        assert_eq!(nested, &["Inner".to_string()]);
        assert!(project_targets(&roots, &["app.Missing".into()]).is_empty());
    }

    #[test]
    fn test_find_in_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("ub-project");
        let clone = dir.path().join("core-ng-project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(clone.join("core-ng/src/main/java/core/framework/web")).unwrap();
        std::fs::write(clone.join("core-ng/src/main/java/core/framework/web/Request.java"), "").unwrap();
        let found = find_in_siblings(&[dir.path().to_path_buf()], &[project], "core/framework/web/Request.java");
        assert_eq!(found, [(clone.clone(), clone.join("core-ng/src/main/java/core/framework/web/Request.java"))]);
        assert!(find_in_siblings(&[dir.path().to_path_buf()], &[], "core/framework/Missing.java").is_empty());
    }
}
