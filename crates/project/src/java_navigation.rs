//! Go to definition for Java without a language server (`research/java-support.html`): a clicked
//! name is resolved through the file's `package` and `import` lines to a fully qualified class
//! name, which is looked up as `<source root>/<package path>/<Class>.java` in the project's
//! `src/<set>/java` folders, then in sibling repositories (a local clone of a library, such as
//! core-ng next to the project), then in the installed JDK's `lib/src.zip`, then in the source jars that Gradle has in
//! its cache (`java_maven`). The declaration inside the file comes from its outline.

use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;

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
use crate::java_index::Library;
use crate::java_index::is_declared_name;
use crate::java_index::module_of;
use crate::java_maven::MavenSources;
use crate::java_maven::maven_library;
use crate::java_search::JavaQuery;
use crate::java_search::Scope;
use crate::java_search::dependencies;

/// What a click on a name in Java source refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reference {
    /// A type, by its candidate fully qualified names in priority order.
    Type(Vec<String>),
    /// A member (method, field, enum constant) of a type given by candidate names.
    Member { types: Vec<String>, member: String },
    /// A name declared in this file: a member of one of its types (found through the file's
    /// outline, then `otherwise`, then its supertypes), or a local variable or parameter declared
    /// at `local`.
    InFile { member: String, local: Option<Range<usize>>, otherwise: Vec<Lookup> },
}

/// One step of a lookup: a type by its candidate names, or that type's `member`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lookup {
    pub types: Vec<String>,
    pub member: Option<String>,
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

/// How many arguments or parameters the parenthesised list at the start of `text` has, or `None`
/// if there is no list. `generics`: `<A, B>` is one type, as in a declaration.
fn list_length(text: &str, generics: bool) -> Option<usize> {
    let mut depth = 0;
    let mut commas = 0;
    let mut empty = true;
    let mut quote = None;
    let mut chars = text.trim_start().strip_prefix('(')?.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quote.is_some() => _ = chars.next(),
            _ if quote.is_some() => quote = quote.filter(|quote| *quote != c),
            '"' | '\'' => quote = Some(c),
            ')' if depth == 0 => return Some(if empty { 0 } else { commas + 1 }),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '<' if generics => depth += 1,
            '>' if generics => depth -= 1,
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
        empty &= c.is_whitespace();
    }
    None
}

/// `ID`, `MAX_VALUE`: a constant by convention, though also a type's name at times (`UUID`).
fn is_all_caps(name: &str) -> bool {
    starts_upper(name) && !name.contains(char::is_lowercase)
}

/// `source` with its comments blanked by spaces, so that every offset stays the same: prose such as
/// "the class String" must not read as a declaration.
pub(crate) fn blank_comments(source: &str) -> String {
    let mut text = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        let quoted = |quote: &str| {
            let mut from = quote.len();
            loop {
                let Some(index) = rest[from..].find(['\\', '"', '\'', '\n']).map(|index| from + index) else {
                    return rest.len();
                };
                if rest[index..].starts_with(quote) {
                    return index + quote.len();
                }
                match rest.as_bytes()[index] {
                    b'\\' => from = index + 1 + rest[index + 1..].chars().next().map_or(0, char::len_utf8),
                    // An unterminated literal ends with its line; a text block spans lines.
                    b'\n' if quote.len() == 1 => return index,
                    _ => from = index + 1,
                }
            }
        };
        let (length, is_comment) = if rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), true)
        } else if let Some(comment) = rest.strip_prefix("/*") {
            (comment.find("*/").map_or(rest.len(), |end| end + 4), true)
        } else if rest.starts_with("\"\"\"") {
            (quoted("\"\"\""), false)
        } else if c == '"' {
            (quoted("\""), false)
        } else if c == '\'' {
            (quoted("'"), false)
        } else {
            (c.len_utf8(), false)
        };
        let (token, after) = rest.split_at(length);
        if is_comment {
            text.extend(token.bytes().map(|byte| if byte == b'\n' { '\n' } else { ' ' }));
        } else {
            text.push_str(token);
        }
        rest = after;
    }
    text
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

/// Whether something other than names is before the dot of `segments`, whose last one starts at `at`: `a.b().c`.
fn is_member_of_expression(source: &str, segments: &[String], at: usize) -> bool {
    let qualifiers = segments.iter().rev().skip(1).map(|name| name.len() + 1);
    source[..at - qualifiers.sum::<usize>()].trim_end().ends_with('.')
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
/// an explicit import, a type in the same package, then each wildcard import and `java.lang`.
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
    candidates.push(format!("java.lang.{name}"));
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
    if starts_upper(clicked) && !qualifier.is_empty() && qualifier.iter().all(|segment| !starts_upper(segment)) {
        // A fully qualified name, or `this.CONSTANT` / `variable.CONSTANT`.
        if qualifier.len() > 1 || !is_all_caps(clicked) {
            return Some(Reference::Type(vec![segments.join(".")]));
        }
    }
    // `Type.member`: a static call, a constant, an enum constant or a nested type. In `START.plusDays()` a
    // variable is meant, whatever its case.
    let is_variable = |name: &str| declared_type_of(source, name, name_range.start).is_some();
    if qualifier.last().is_some_and(|segment| starts_upper(segment))
        && !matches!(qualifier, [name] if is_variable(name))
    {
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
    let imported = header.imports.iter().any(|import| import.rsplit('.').next() == Some(clicked.as_str()));
    if qualifier.is_empty() && starts_upper(clicked) && (imported || !is_all_caps(clicked)) {
        return Some(Reference::Type(type_candidates(header, source, clicked)));
    }
    match qualifier {
        // `this.field`, `this.method()`.
        [this] if this == "this" => {
            Some(Reference::InFile { member: clicked.clone(), local: None, otherwise: Vec::new() })
        }
        // A method or field of this class, or a local variable / parameter.
        [] => {
            let is_call = source[name_range.end..].trim_start().starts_with('(');
            let local = (!is_call)
                .then(|| declared_type_of(source, clicked, name_range.start))
                .flatten()
                .map(|(_, declaration)| declaration)
                .filter(|declaration| *declaration != name_range);
            let mut otherwise = Vec::new();
            if starts_upper(clicked) {
                otherwise.push(Lookup { types: type_candidates(header, source, clicked), member: None });
            }
            // `import static a.b.C.*;`
            let classes = header.wildcards.iter().filter(|name| starts_upper(name.rsplit('.').next().unwrap_or(name)));
            otherwise.extend(classes.map(|class| Lookup { types: vec![class.clone()], member: Some(clicked.clone()) }));
            Some(Reference::InFile { member: clicked.clone(), local, otherwise })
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

/// The types `type_name` extends or implements, as written (`Repository<Order>` → `Repository`),
/// and `java.lang.Enum` / `java.lang.Record` for an enum or a record.
pub(crate) fn supertypes(source: &str, type_name: &str) -> Vec<String> {
    let declaration = ["class ", "interface ", "enum ", "record "].iter().find_map(|keyword| {
        let pattern = format!("{keyword}{type_name}");
        let mut start = 0;
        while let Some(index) = source[start..].find(&pattern).map(|index| start + index) {
            start = index + pattern.len();
            if !source[start..].starts_with(is_identifier_char) {
                return Some((*keyword, start));
            }
        }
        None
    });
    let Some((keyword, start)) = declaration else {
        return Vec::new();
    };
    let Some(end) = source[start..].find('{') else {
        return Vec::new();
    };
    // Without type parameters and arguments (`<T extends Comparable<T>>`) and record components.
    let mut depth = 0;
    let mut header = String::new();
    for c in source[start..start + end].chars() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            ',' if depth == 0 => header.push_str(" , "),
            c if depth == 0 => header.push(c),
            _ => {}
        }
    }
    let mut names = Vec::new();
    let mut in_list = false;
    for word in header.split_whitespace() {
        match word {
            "extends" | "implements" => in_list = true,
            "permits" => in_list = false,
            "," => {}
            _ if in_list && !word.starts_with('@') => names.push(word.to_string()),
            _ => {}
        }
    }
    match keyword {
        "enum " => names.push("java.lang.Enum".to_string()),
        "record " => names.push("java.lang.Record".to_string()),
        _ => {}
    }
    names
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

/// Packages of the JDK, which no repository next to the project has.
fn is_platform_package(fqcn: &str) -> bool {
    ["java.", "javax.", "jdk.", "sun.", "com.sun.", "org.w3c.dom.", "org.xml.sax."]
        .iter()
        .any(|prefix| fqcn.starts_with(prefix))
}

/// The JDK whose sources are shown: `JAVA_HOME`, else macOS's default one, else any installed one
/// that has a `lib/src.zip`.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn find_jdk() -> Option<PathBuf> {
    let has_sources = |home: &PathBuf| home.join("lib/src.zip").is_file();
    if let Some(home) = std::env::var_os("JAVA_HOME").map(PathBuf::from).filter(has_sources) {
        return Some(home);
    }
    let output = std::process::Command::new("/usr/libexec/java_home").output().ok()?;
    let default = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    if has_sources(&default) {
        return Some(default);
    }
    let installed =
        [paths::home_dir().join("Library/Java/JavaVirtualMachines"), "/Library/Java/JavaVirtualMachines".into()];
    installed
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("Contents/Home"))
        .find(has_sources)
}

/// `jdk-<version>`, from a JDK's `release` file.
fn jdk_name(release: &str) -> Option<String> {
    let value = |key: &str| {
        let line = release.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('='))?;
        let value = line.trim().trim_matches('"');
        (!value.is_empty() && !value.contains('/')).then(|| format!("jdk-{value}"))
    };
    value("JAVA_RUNTIME_VERSION").or_else(|| value("JAVA_VERSION"))
}

/// Where classes taken out of a JDK's `src.zip` are kept: `<dir>/jdk-<version>/<module>/…`.
fn jdk_sources_dir() -> PathBuf {
    paths::temp_dir().join("jdk-sources")
}

/// The file of `relative` (`java/util/List.java`) in `sources`, taken out of `archive` the first
/// time. The JDK's 60 MB archive is never unpacked as a whole.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn jdk_source(archive: &Path, sources: &Path, relative: &str) -> Option<PathBuf> {
    let extracted = || {
        let modules = std::fs::read_dir(sources).ok()?;
        modules.flatten().map(|module| module.path().join(relative)).find(|file| file.is_file())
    };
    if let Some(file) = extracted() {
        return Some(file);
    }
    std::fs::create_dir_all(sources).ok()?;
    let output = std::process::Command::new("/usr/bin/unzip")
        .args(["-n", "-q"])
        .arg(archive)
        .arg(format!("*/{relative}"))
        .arg("-d")
        .arg(sources)
        .output()
        .ok()?;
    if output.status.success() { extracted() } else { None }
}

/// The JDK's `src.zip` and where its classes are taken out to.
pub(crate) fn jdk() -> Option<&'static (PathBuf, PathBuf)> {
    static JDK: OnceLock<Option<(PathBuf, PathBuf)>> = OnceLock::new();
    JDK.get_or_init(|| {
        let home = find_jdk()?;
        let name = jdk_name(&std::fs::read_to_string(home.join("release")).ok()?)?;
        Some((home.join("lib/src.zip"), jdk_sources_dir().join(name)))
    })
    .as_ref()
}

/// Finds the sources of libraries and the JDK for one rename, which asks for many classes, most of
/// them several times or not there: the folders and the archive are listed once.
pub(crate) fn library_sources(parents: Vec<PathBuf>, skip: Vec<PathBuf>) -> Library {
    let siblings = OnceLock::new();
    let jdk_files = OnceLock::new();
    let found: Mutex<HashMap<String, Option<PathBuf>>> = Mutex::new(HashMap::new());
    Arc::new(move |relative| {
        // Held during the lookup, so that no one reads a file that is just being taken out.
        let mut found = found.lock().ok()?;
        if let Some(file) = found.get(relative) {
            return file.clone();
        }
        let file = if is_platform_package(&relative.replace('/', ".")) {
            jdk().and_then(|(archive, sources)| {
                let files: &HashSet<String> = jdk_files.get_or_init(|| archived_files(archive));
                files.contains(relative).then(|| jdk_source(archive, sources, relative)).flatten()
            })
        } else {
            let roots: &Vec<PathBuf> = siblings.get_or_init(|| sibling_source_roots(&parents, &skip));
            roots.iter().map(|root| root.join(relative)).find(|file| file.is_file())
        };
        found.insert(relative.to_string(), file.clone());
        file
    })
}

/// The Java files in `archive`, without the module that each is in.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn archived_files(archive: &Path) -> HashSet<String> {
    let Ok(output) = std::process::Command::new("/usr/bin/unzip").arg("-Z1").arg(archive).output() else {
        return HashSet::new();
    };
    let list = String::from_utf8_lossy(&output.stdout);
    let files = list.lines().filter(|file| file.ends_with(".java")).filter_map(|file| file.split_once('/'));
    files.map(|(_, relative)| relative.to_string()).collect()
}

static JDK_FILES: OnceLock<HashSet<String>> = OnceLock::new();

/// Lists the JDK's files, for `is_in_java_lang`.
pub(crate) fn look_into_jdk() {
    if let Some((archive, _)) = jdk() {
        JDK_FILES.get_or_init(|| archived_files(archive));
    }
}

/// Whether `java.lang` has the class, or `None` before `look_into_jdk`.
pub(crate) fn is_in_java_lang(name: &str) -> Option<bool> {
    JDK_FILES.get().map(|files| files.contains(&format!("java/lang/{name}.java")))
}

/// The Java files of the JDK with the class `name` that are in packages for everyone.
pub(crate) fn jdk_classes_named(name: &str) -> Vec<String> {
    static EXPORTED: OnceLock<HashSet<String>> = OnceLock::new();
    let Some((archive, _)) = jdk() else { return Vec::new() };
    let file = format!("/{name}.java");
    let files = JDK_FILES.get_or_init(|| archived_files(archive)).iter().filter(|path| path.ends_with(&file));
    let exported = EXPORTED.get_or_init(|| exported_packages(archive));
    let mut found: Vec<_> = files.filter(|path| exported.contains(&path[..path.len() - file.len()])).cloned().collect();
    found.sort();
    found
}

/// The packages that the modules in the JDK's `archive` export to all others, `java/util`.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn exported_packages(archive: &Path) -> HashSet<String> {
    let mut unzip = std::process::Command::new("/usr/bin/unzip");
    let output = unzip.arg("-p").arg(archive).arg("*/module-info.java").output();
    let modules = output.map(|output| String::from_utf8_lossy(&output.stdout).into_owned()).unwrap_or_default();
    let exports = modules.lines().filter_map(|line| line.trim().strip_prefix("exports ")?.strip_suffix(';'));
    exports.filter(|package| !package.contains(' ')).map(|package| package.replace('.', "/")).collect()
}

/// The source folders of the repositories next to `roots`, with the folder of the repository and of the module.
pub(crate) fn sibling_modules(roots: &[PathBuf]) -> Vec<(PathBuf, String, String)> {
    let parents: Vec<_> = roots.iter().filter_map(|root| root.parent().map(Path::to_path_buf)).collect();
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let modules = sibling_source_roots(&parents, roots).into_iter().filter_map(|source_root| {
        let module = source_root.ancestors().nth(3)?.to_path_buf();
        let parent = module.parent()?;
        let repository = if parents.iter().any(|it| it == parent) { &module } else { parent };
        Some((source_root, name(repository), name(&module)))
    });
    modules.collect()
}

/// The first of `types` that the JDK declares, with nested type names.
fn jdk_target(types: &[String]) -> Option<(Target, Vec<String>)> {
    let types: Vec<_> = types.iter().filter(|fqcn| is_platform_package(fqcn)).collect();
    if types.is_empty() {
        return None;
    }
    let (archive, sources) = jdk()?;
    types
        .into_iter()
        .flat_map(|fqcn| file_candidates(fqcn))
        .find_map(|(relative, nested)| Some((Target::External(jdk_source(archive, sources, &relative)?), nested)))
}

/// The first of `types` that a Maven library declares, with nested type names.
fn maven_target(maven: &MavenSources, types: &[String]) -> Option<(Target, Vec<String>)> {
    let files = types.iter().flat_map(|fqcn| file_candidates(fqcn));
    let mut files = files.map(|(relative, nested)| Some((Target::External(maven.source(&relative)?), nested)));
    files.find_map(|target| target)
}

/// The first of `types` that a jar declares which the module of `from` keeps, unless the module or one that it depends on
/// has it as well. Empty if the jar's source is missing.
fn jar_targets(query: &JavaQuery, from: &Path, types: &[String]) -> Option<Vec<(Target, Vec<String>)>> {
    let from = from.to_string_lossy();
    let dependencies = dependencies(query);
    let candidates = types.iter().flat_map(|fqcn| file_candidates(fqcn));
    let mut jar_files = candidates.filter(|(relative, _)| query.jars.has(&from, relative, &dependencies));
    let (relative, nested) = jar_files.next()?;
    let is_own = |path: &PathBuf| {
        let (path, module) = (path.to_string_lossy(), module_of(&from));
        let is_seen = |other| other == module || dependencies.get(module).is_some_and(|all| all.contains(other));
        path.ends_with(&format!("/{relative}")) && is_seen(module_of(&path))
    };
    if query.files.iter().any(is_own) {
        return None;
    }
    let file = query.jars.source(&from, &relative, &dependencies);
    Some(file.into_iter().map(|file| (Target::External(file), nested.clone())).collect())
}

/// Sibling repositories' source roots that resolved a class: files under them open as a
/// read-only library named after the repository.
static LIBRARY_ROOTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub struct JavaSourcesLibraryProvider;

impl LibraryProvider for JavaSourcesLibraryProvider {
    fn library_root(&self, abs_path: &Path) -> Option<LibraryRoot> {
        let jdk_sources = jdk_sources_dir();
        if let Ok(path) = abs_path.strip_prefix(&jdk_sources) {
            let name = path.components().next()?.as_os_str();
            return Some(LibraryRoot { path: jdk_sources.join(name), name: name.to_string_lossy().into_owned() });
        }
        if let Some(library) = maven_library(abs_path) {
            return Some(library);
        }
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

#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn visible_in(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).ok().into_iter().flatten().flatten();
    let visible = entries.filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'));
    let mut visible: Vec<_> = visible.map(|entry| entry.path()).collect();
    visible.sort();
    visible
}

/// Where a repository can have a `src` folder: in its own folder and in those of its modules.
pub(crate) fn modules_in(repository: &Path) -> Vec<PathBuf> {
    [vec![repository.to_path_buf()], visible_in(repository)].concat()
}

/// `src/main/java` of every module of the repositories in `parents`.
fn sibling_source_roots(parents: &[PathBuf], skip: &[PathBuf]) -> Vec<PathBuf> {
    let siblings = parents.iter().flat_map(|parent| visible_in(parent)).filter(|sibling| !skip.contains(sibling));
    let modules = siblings.flat_map(|sibling| modules_in(&sibling));
    modules.map(|module| module.join("src/main/java")).filter(|root| root.is_dir()).collect()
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
const MAX_LOOKUPS: usize = 24;

impl Project {
    /// Go to definition in a Java buffer, without a language server. Names that can't be resolved
    /// for certain, and those of libraries, are looked up by their text.
    pub(crate) fn java_definitions(
        &self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &Context<Self>,
    ) -> Task<Result<Option<Vec<LocationLink>>>> {
        let snapshot = buffer.read(cx).snapshot();
        let Some((_, range, _)) = name_at(&snapshot.text(), position.to_offset(&snapshot)) else {
            return Task::ready(Ok(None));
        };
        let origin = Location {
            buffer: buffer.clone(),
            range: snapshot.anchor_after(range.start)..snapshot.anchor_before(range.end),
        };
        let named = snapshot.syntax_ancestor(range.clone());
        let named = named.and_then(|node| node.named_descendant_for_byte_range(range.start, range.end));
        if named.is_some_and(is_declared_name) {
            return Task::ready(Ok(Some(vec![LocationLink { origin: Some(origin.clone()), target: origin }])));
        }
        let declarations = self.java_declarations(buffer, position, cx);
        let buffer = buffer.clone();
        cx.spawn(async move |this, cx| {
            if let Some(found) = declarations.await {
                let links = found.into_iter().map(|target| LocationLink { origin: Some(origin.clone()), target });
                return Ok(Some(links.collect()));
            }
            this.update(cx, |project, cx| project.java_definitions_by_text(&buffer, position, cx))?.await
        })
    }

    /// A file of a repository next to the project belongs to a library named after the repository.
    pub(crate) fn register_java_library(&self, file: &Path, cx: &Context<Self>) {
        let roots: Vec<PathBuf> =
            self.visible_worktrees(cx).map(|worktree| worktree.read(cx).abs_path().to_path_buf()).collect();
        if let Some(repo) = sibling_repository(&roots, file) {
            let catalogs: Vec<PathBuf> = roots.iter().map(|root| root.join("gradle/libs.versions.toml")).collect();
            register_library(&repo, file, &catalogs, cx);
        }
    }

    fn java_definitions_by_text(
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
        let source = blank_comments(&source);
        let header = parse_header(&source);
        let Some(reference) = reference(&header, &source, &segments, on_import, range.clone()) else {
            return Task::ready(Ok(None));
        };
        // A member of what a call or another expression returns: its name alone could mean anything.
        if is_member_of_expression(&source, &segments, range.start) {
            return Task::ready(Ok(None));
        }
        let arguments = list_length(&source[range.end..], false);
        let origin = Location {
            buffer: buffer.clone(),
            range: snapshot.anchor_after(range.start)..snapshot.anchor_before(range.end),
        };
        let mut pending = VecDeque::new();
        let mut in_file = None;
        match reference {
            Reference::InFile { local: Some(local), .. } => {
                let target = snapshot.anchor_after(local.start)..snapshot.anchor_before(local.end);
                let target = Location { buffer: buffer.clone(), range: target };
                return Task::ready(Ok(Some(vec![LocationLink { origin: Some(origin), target }])));
            }
            Reference::InFile { member, local: None, otherwise } => {
                in_file = Some((buffer.clone(), member));
                pending.extend(otherwise);
            }
            Reference::Type(types) => pending.push_back(Lookup { types, member: None }),
            Reference::Member { types, member } => pending.push_back(Lookup { types, member: Some(member) }),
        }

        // Every type inherits `Object`'s members; tried last.
        let member = in_file.as_ref().map(|(_, member)| member.clone());
        let member = member.or_else(|| pending.front().and_then(|lookup| lookup.member.clone()));
        let object = member.map(|member| Lookup { types: vec!["java.lang.Object".to_string()], member: Some(member) });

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

        let query = self.java_query(buffer, snapshot.anchor_before(position), Scope::Everywhere, cx);

        cx.spawn(async move |this, cx| {
            let query = cx.background_spawn(async move { query.map(|query| Arc::new(query())) }).await;
            // With the file that each is looked up from.
            let from = query.as_ref().map(|query| query.path.clone()).unwrap_or_default();
            let mut pending: VecDeque<_> = pending.into_iter().map(|lookup| (from.clone(), lookup)).collect();
            let mut object = object.map(|lookup| (from, lookup));
            let mut visited = HashSet::new();
            let mut links = Vec::new();
            let mut lookups = 0;
            while lookups < MAX_LOOKUPS {
                lookups += 1;
                let (buffers, member, in_file) = match in_file.take() {
                    Some((buffer, member)) => (vec![(buffer, Vec::new())], Some(member), true),
                    None => {
                        let Some((from, Lookup { types, member })) = pending.pop_front().or_else(|| object.take())
                        else {
                            break;
                        };
                        let (targets, is_in_jar) = {
                            let (source_roots, types, query) = (source_roots.clone(), types.clone(), query.clone());
                            cx.background_spawn(async move {
                                let in_jar = query.and_then(|query| jar_targets(&query, &from, &types));
                                let is_in_jar = in_jar.is_some();
                                (in_jar.unwrap_or_else(|| project_targets(&source_roots, &types)), is_in_jar)
                            })
                            .await
                        };
                        let targets = if targets.is_empty() && !is_in_jar {
                            sibling_targets(&types, &parents, &roots, &catalogs, &this, cx).await
                        } else {
                            targets
                        };
                        let targets = if targets.is_empty() && !is_in_jar {
                            let query = query.clone();
                            let target =
                                move || jdk_target(&types).or_else(|| maven_target(&query.as_ref()?.maven, &types));
                            cx.background_spawn(async move { target() }).await.into_iter().collect()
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
                    let ranges = target.read_with(cx, |buffer, _| {
                        declaration_ranges(buffer, &nested, member.as_deref(), arguments, in_file)
                    });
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
                    let text = blank_comments(&target.read_with(cx, |buffer, _| buffer.text()));
                    let header = parse_header(&text);
                    let type_name = match nested.last() {
                        Some(name) => name.clone(),
                        None => declared_types(&text).first().map(|name| name.to_string()).unwrap_or_default(),
                    };
                    let path = target.read_with(cx, |buffer, cx| {
                        let file = buffer.file().and_then(|file| file.as_local());
                        file.map(|file| file.abs_path(cx)).unwrap_or_default()
                    });
                    for supertype in supertypes(&text, &type_name) {
                        let types = resolve_type_name(&header, &text, &supertype);
                        if visited.insert(types.clone()) {
                            pending.push_back((path.clone(), Lookup { types, member: Some(member.clone()) }));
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
        this.update(cx, |_, cx| register_library(&repo, &file, catalogs, cx)).ok();
        targets.push((Target::External(file), nested));
    }
    targets
}

fn register_library(repo: &Path, file: &Path, catalogs: &[PathBuf], cx: &Context<Project>) {
    if let Ok(mut known) = LIBRARY_ROOTS.lock()
        && !known.iter().any(|root| root == repo)
    {
        known.push(repo.to_path_buf());
    }
    check_version(repo, file, catalogs, cx);
}

/// The folder next to one of `roots` that has `file`, if that isn't one of them itself. Classes taken out of
/// libraries aren't in any.
pub(crate) fn sibling_repository(roots: &[PathBuf], file: &Path) -> Option<PathBuf> {
    let is_taken_out = file.starts_with(jdk_sources_dir()) || maven_library(file).is_some();
    if is_taken_out || roots.iter().any(|root| file.starts_with(root)) {
        return None;
    }
    roots.iter().filter_map(|root| root.parent()).find_map(|parent| {
        let repo = file.strip_prefix(parent).ok()?.components().next()?;
        Some(parent.join(repo))
    })
}

enum Target {
    Project(ProjectPath),
    External(PathBuf),
}

/// Where `nested` types and then `member` are declared in a parsed Java buffer, by its outline.
/// A type with no nested names is its file's first type; a missing member resolves to nothing.
/// `arguments` is their number when the member is called.
fn declaration_ranges(
    buffer: &Buffer,
    nested: &[String],
    member: Option<&str>,
    arguments: Option<usize>,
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
        return best_overloads(
            items.iter().filter(|item| member.is_some_and(|member| name(item) == member)).collect(),
            arguments,
        );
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
    let members = items[index + 1..]
        .iter()
        .take_while(|item| item.depth > type_item.depth)
        .filter(|item| item.depth == type_item.depth + 1 && name(item) == member)
        .collect();
    best_overloads(members, arguments)
}

/// Among declarations of one name: the methods with as many parameters as the call has
/// `arguments`, else any method; the fields and types when it isn't a call. All of them if none fits.
fn best_overloads(
    items: Vec<&language::OutlineItem<text::Anchor>>,
    arguments: Option<usize>,
) -> Vec<Range<text::Anchor>> {
    let parameters = |item: &language::OutlineItem<text::Anchor>| {
        item.text.find('(').and_then(|start| list_length(&item.text[start..], true))
    };
    let kinds: [&dyn Fn(Option<usize>) -> bool; 3] =
        [&|count| count == arguments, &|count| count.is_some() == arguments.is_some(), &|_| true];
    kinds
        .iter()
        .map(|fits| {
            items.iter().filter(|item| fits(parameters(item))).map(|item| item.selection_range.clone()).collect()
        })
        .find(|ranges: &Vec<_>| !ranges.is_empty())
        .unwrap_or_default()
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
    use crate::java_maven::tests::add_jar_with;
    use crate::java_maven::tests::write_jar;
    use crate::java_search::tests::project;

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
            Some(Reference::Type(vec![
                "app.order.web.Dates".into(),
                "app.common.Dates".into(),
                "java.lang.Dates".into()
            ]))
        );
        // A nested type through an import of its outer type, and a fully qualified name.
        assert_eq!(
            resolve(&["OrderWebService", "Status"]),
            Some(Reference::Member { types: vec!["app.order.api.OrderWebService".into()], member: "Status".into() })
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
                types: vec!["app.order.web.Dates".into(), "app.common.Dates".into(), "java.lang.Dates".into()],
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
            Some(Reference::Member {
                types: vec!["app.order.OrderRequest".into(), "java.lang.OrderRequest".into()],
                member: "validate".into()
            })
        );
        // `var x = new Foo()` takes the created type.
        assert_eq!(
            at(&["order", "id"], "id = 1"),
            Some(Reference::Member {
                types: vec!["app.order.Order".into(), "java.lang.Order".into()],
                member: "id".into()
            })
        );
        assert_eq!(
            at(&["this", "orderRepository"], "orderRepository.get"),
            Some(Reference::InFile { member: "orderRepository".into(), local: None, otherwise: vec![] })
        );
        // A call of this class's method, and a local variable used later.
        assert_eq!(
            at(&["validate"], "validate();\n        log"),
            Some(Reference::InFile { member: "validate".into(), local: None, otherwise: vec![] })
        );
        let declaration = source.find("order = new").unwrap();
        assert_eq!(
            at(&["order"], "order);"),
            Some(Reference::InFile {
                member: "order".into(),
                local: Some(declaration..declaration + 5),
                otherwise: vec![]
            })
        );
        // Chains need type inference.
        assert_eq!(at(&["a", "b", "c"], "insert"), None);
    }

    #[test]
    fn test_reference_through_a_constant() {
        let source = "package app;\nimport java.time.Day;\nclass Order {\n    static final Day START = Day.parse(\"\");\n    \
                      Day next = START.plus(1);\n}\n";
        let at = |names: &[&str], text: &str| {
            let start = source.find(text).unwrap();
            let name = start..start + names.last().unwrap().len();
            reference(&parse_header(source), source, &segments(names), false, name)
        };
        let day = |member: &str| Some(Reference::Member { types: vec!["java.time.Day".into()], member: member.into() });
        assert_eq!(at(&["START", "plus"], "plus"), day("plus"));
        assert_eq!(at(&["Day", "parse"], "parse"), day("parse"));
    }

    #[test]
    fn test_is_member_of_expression() {
        let is_member = |source: &str| {
            let (names, range, _) = name_at(source, source.len()).unwrap();
            is_member_of_expression(source, &names, range.start)
        };
        for source in ["a.b().c", "a.b()\n  .c", "a.b().c.d", "a[0].b", "(a).b", "a\n  .b"] {
            assert!(is_member(source), "{source}");
        }
        for source in ["a", "a.b", "a.b.c", "f(a.b", "x = this.a"] {
            assert!(!is_member(source), "{source}");
        }
    }

    #[test]
    fn test_sibling_repository() {
        let roots = [PathBuf::from("/work/shop"), PathBuf::from("/work/api")];
        let sibling = |file: &str| sibling_repository(&roots, Path::new(file));
        assert_eq!(sibling("/work/core/src/main/java/A.java"), Some("/work/core".into()));
        assert_eq!(sibling("/work/api/src/main/java/A.java"), None);
        assert_eq!(sibling("/home/A.java"), None);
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
        assert_eq!(supertypes("enum Kind { A }", "Kind"), ["java.lang.Enum"]);
        assert_eq!(supertypes("record Id(List<String> ids) implements Key {}", "Id"), ["Key", "java.lang.Record"]);
        // Bounds of type parameters are not supertypes, and the clauses may be on their own lines.
        let source = "public class Heap<E extends Comparable<E>> extends AbstractList<E>\nimplements List<E>,\n    \
                      Cloneable\n{}\nsealed interface Shape permits Circle, Square {}";
        assert_eq!(supertypes(source, "Heap"), ["AbstractList", "List", "Cloneable"]);
        assert!(supertypes(source, "Shape").is_empty());
    }

    #[test]
    fn test_reference_resolves_constants() {
        let source = "package app;\nimport java.util.UUID;\nimport static java.math.RoundingMode.HALF_UP;\nimport \
                      static app.Limits.*;\nclass Order {\n    static final int MAX = 1;\n    static final String NAME = \
                      \"a\";\n    Object[] all = {MAX, NAME, HALF_UP, UUID.randomUUID(), URL};\n}\n";
        let header = parse_header(source);
        let at = |names: &[&str]| {
            let start = source.rfind(names.last().unwrap()).unwrap();
            reference(&header, source, &segments(names), false, start..start + names.last().unwrap().len())
        };
        let limits = |member: &str| Lookup { types: vec!["app.Limits".into()], member: Some(member.into()) };
        let types = |name: &str| Lookup {
            types: vec![format!("app.{name}"), format!("app.Limits.{name}"), format!("java.lang.{name}")],
            member: None,
        };
        // This class's constant, else a type of that name, else a constant of the static import.
        assert_eq!(
            at(&["MAX"]),
            Some(Reference::InFile { member: "MAX".into(), local: None, otherwise: vec![types("MAX"), limits("MAX")] })
        );
        let name = source.find("NAME").unwrap();
        assert!(
            matches!(at(&["NAME"]), Some(Reference::InFile { local: Some(local), .. }) if local == (name..name + 4))
        );
        assert_eq!(
            at(&["HALF_UP"]),
            Some(Reference::Member { types: vec!["java.math.RoundingMode".into()], member: "HALF_UP".into() })
        );
        assert_eq!(
            at(&["Limits", "MAX"]),
            Some(Reference::Member {
                types: vec!["app.Limits".into(), "app.Limits.Limits".into(), "java.lang.Limits".into()],
                member: "MAX".into()
            })
        );
        assert_eq!(
            at(&["this", "MAX"]),
            Some(Reference::InFile { member: "MAX".into(), local: None, otherwise: vec![] })
        );
        // An imported type with an all-caps name stays a type.
        assert_eq!(at(&["UUID"]), Some(Reference::Type(vec!["java.util.UUID".into()])));
    }

    #[test]
    fn test_list_length() {
        assert_eq!(list_length("()", false), Some(0));
        assert_eq!(list_length(" ( ) ;", false), Some(0));
        assert_eq!(list_length("(a, f(b, c), \"x, )\", ',')", false), Some(4));
        assert_eq!(list_length("(i < 3, j > 2)", false), Some(2));
        assert_eq!(list_length("(Map<K, V> map, int... rest)", true), Some(2));
        assert_eq!(list_length(".length", false), None);
        assert_eq!(list_length("(unfinished", false), None);
    }

    #[test]
    fn test_best_overloads() {
        let buffer = text::Buffer::new(text::BufferId::new(1).unwrap(), "0123456789");
        let items: Vec<_> = ["add(E e)", "add(int index, Map<K, V> map)", "add"]
            .iter()
            .enumerate()
            .map(|(ix, text)| {
                let range = buffer.anchor_before(ix)..buffer.anchor_before(ix);
                language::OutlineItem {
                    depth: 1,
                    range: range.clone(),
                    selection_range: range,
                    source_range_for_text: buffer.anchor_before(ix)..buffer.anchor_before(ix),
                    text: (*text).into(),
                    highlight_ranges: Vec::new(),
                    name_ranges: Vec::new(),
                    body_range: None,
                    annotation_range: None,
                }
            })
            .collect();
        let offsets = |arguments| {
            use text::ToOffset as _;
            let found = best_overloads(items.iter().collect(), arguments);
            found.into_iter().map(|range| range.start.to_offset(&buffer)).collect::<Vec<_>>()
        };
        assert_eq!(offsets(Some(1)), [0]);
        assert_eq!(offsets(Some(2)), [1]);
        // No overload takes three: a varargs method perhaps, so all methods.
        assert_eq!(offsets(Some(3)), [0, 1]);
        assert_eq!(offsets(None), [2]);
    }

    #[test]
    fn test_is_all_caps() {
        assert!(is_all_caps("MAX_VALUE") && is_all_caps("ID") && is_all_caps("SHA_256"));
        assert!(!is_all_caps("ArrayList") && !is_all_caps("max") && !is_all_caps("_X"));
    }

    #[test]
    fn test_blank_comments() {
        let source = "/** the class String é\n */ class A { // enum B\n  String s = \"// no \\\" /* \"; char c = '\"'; /* x */ \
                      int i;\n  String t = \"\"\"\n    // \"kept\"\n    \"\"\"; } /* open";
        let blanked = blank_comments(source);
        assert_eq!(blanked.len(), source.len());
        assert_eq!(blanked.lines().count(), source.lines().count());
        assert!(!blanked.contains("the class") && !blanked.contains("enum B") && !blanked.contains("open"));
        assert!(blanked.contains("\"// no \\\" /* \"; char c = '\"';") && blanked.contains("// \"kept\""));
        assert_eq!(blanked.find("int i"), source.find("int i"));
    }

    #[test]
    fn test_jdk_name() {
        let release = "IMPLEMENTOR=\"Eclipse Adoptium\"\nJAVA_RUNTIME_VERSION=\"25+36-LTS\"\nJAVA_VERSION=\"25\"\n";
        assert_eq!(jdk_name(release).as_deref(), Some("jdk-25+36-LTS"));
        assert_eq!(jdk_name("JAVA_VERSION=\"21.0.10\"\n").as_deref(), Some("jdk-21.0.10"));
        assert_eq!(jdk_name("JAVA_VERSION=\"../x\"\n"), None);
        assert_eq!(jdk_name(""), None);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test may block")]
    fn test_jdk_source_takes_one_class_out_of_the_archive() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("src/java.base/java/util");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("List.java"), "interface List {}").unwrap();
        std::fs::write(package.join("Map.java"), "interface Map {}").unwrap();
        let archive = dir.path().join("src.zip");
        let zipped = std::process::Command::new("/usr/bin/zip")
            .args(["-q", "-r"])
            .arg(&archive)
            .arg("java.base")
            .current_dir(dir.path().join("src"))
            .status()
            .unwrap();
        assert!(zipped.success());
        let files = ["java/util/List.java", "java/util/Map.java"].map(String::from);
        assert_eq!(archived_files(&archive), HashSet::from(files));
        let sources = dir.path().join("jdk-1");
        let list = sources.join("java.base/java/util/List.java");
        assert_eq!(jdk_source(&archive, &sources, "java/util/List.java"), Some(list.clone()));
        assert!(!sources.join("java.base/java/util/Map.java").exists());
        assert_eq!(jdk_source(&archive, &sources, "java/util/Missing.java"), None);
        // The next time it comes from the folder.
        std::fs::remove_file(&archive).unwrap();
        assert_eq!(jdk_source(&archive, &sources, "java/util/List.java"), Some(list));
    }

    #[test]
    fn test_library_sources_lists_the_modules_next_to_the_project() {
        let directory = tempfile::tempdir().unwrap();
        let parent = directory.path().to_path_buf();
        for file in ["lib/core/src/main/java/a/B.java", "single/src/main/java/a/C.java", "own/src/main/java/a/D.java"] {
            std::fs::create_dir_all(parent.join(file).parent().unwrap()).unwrap();
            std::fs::write(parent.join(file), "").unwrap();
        }
        let roots = sibling_source_roots(std::slice::from_ref(&parent), &[parent.join("own")]);
        assert_eq!(roots, [parent.join("lib/core/src/main/java"), parent.join("single/src/main/java")]);
        let sources = library_sources(vec![parent.clone()], vec![parent.join("own")]);
        assert_eq!(sources("a/B.java"), Some(parent.join("lib/core/src/main/java/a/B.java")));
        assert_eq!((sources("a/D.java"), sources("a/B.java").is_some()), (None, true));
    }

    #[test]
    fn test_jdk_target_only_for_platform_packages() {
        assert!(jdk_target(&["app.order.Order".into()]).is_none());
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
        let jdk = jdk_sources_dir().join("jdk-25");
        let library = JavaSourcesLibraryProvider.library_root(&jdk.join("java.base/java/util/List.java")).unwrap();
        assert_eq!((library.path, library.name.as_str()), (jdk, "jdk-25"));
        let maven = crate::java_maven::maven_sources_dir().join("org.a/a-1.0");
        let library = JavaSourcesLibraryProvider.library_root(&maven.join("org/a/A.java")).unwrap();
        assert_eq!((library.path, library.name.as_str()), (maven, "a-1.0"));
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
    fn test_maven_target() {
        let dir = tempfile::tempdir().unwrap();
        let add = add_jar_with;
        add(dir.path(), "org.a/a", "1.0", "", &[("org/a/A.class", "")]);
        add(dir.path(), "org.a/a", "1.0", "-sources", &[("org/a/A.java", "")]);
        let maven = MavenSources::with_cache(dir.path().into(), dir.path().join("out"), Vec::new(), Vec::new());
        let (target, nested) = maven_target(&maven, &["app.A".into(), "org.a.A.Inner".into()]).unwrap();
        assert!(matches!(target, Target::External(path) if path.ends_with("org.a/a-1.0/org/a/A.java")));
        assert_eq!(nested, ["Inner"]);
        assert!(maven_target(&maven, &["org.a.B".into()]).is_none());
    }

    #[test]
    fn test_jar_targets() {
        let build = ("pay/build.gradle", "dependencies { implementation files('lib/one-1.0.jar') }");
        let own = ("pay/src/main/java/a/Own.java", "package a; class Own {}");
        let files = [build, own, ("pay/src/main/java/A.java", "class ^A {}")];
        let (directory, query) = project(&files).unwrap();
        let lib = directory.path().join("project/pay/lib");
        let classes = [("a/Dot.class", ""), ("a/Own.class", ""), ("a/Made.class", "")];
        write_jar(&lib.join("one-1.0.jar"), &classes);
        let sources = [("a/Dot.java", "class Dot {}"), ("a/Own.java", "class Own {}")];
        write_jar(&lib.join("one-1.0-sources.jar"), &sources);
        let targets = |from: &Path, name: &str| {
            let found = jar_targets(&query, from, &["b.None".to_string(), name.to_string()])?;
            let found = found.into_iter().map(|(target, nested)| match target {
                Target::External(path) => (path.ends_with("one-1.0/a/Dot.java"), nested),
                Target::Project(_) => (false, nested),
            });
            Some(found.collect::<Vec<_>>())
        };
        assert_eq!(targets(&query.path, "a.Dot.Inner"), Some(vec![(true, vec!["Inner".to_string()])]));
        assert_eq!(targets(&directory.path().join("project/other/src/main/java/A.java"), "a.Dot"), None);
        assert_eq!(targets(&query.path, "a.Own"), None);
        // Its source has no such file.
        assert_eq!(targets(&query.path, "a.Made"), Some(Vec::new()));
        assert_eq!(query.missing().len(), 1);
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
