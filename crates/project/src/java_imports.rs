//! The imports of a Java file: which ones nothing uses, and where a new one goes.

use std::ops::Range;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::anyhow;
use anyhow::bail;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use text::Anchor;
use tree_sitter::Node;

use crate::Project;
pub use crate::java_classes::FoundClass;
use crate::java_classes::find_classes;
use crate::java_classes::unknown_name;
use crate::java_index::File;
use crate::java_index::FileId;
use crate::java_index::Index;
use crate::java_index::Sources;
use crate::java_index::child;
use crate::java_index::field;
use crate::java_index::kids;
use crate::java_index::text;
use crate::java_libraries::Libraries;
use crate::java_navigation::is_in_java_lang;
use crate::java_navigation::look_into_jdk;
use crate::java_search::Scope;
use crate::java_search::package_of;
use crate::java_search::with_deep_stack;

pub(crate) type Edits = Vec<(Range<usize>, String)>;

struct Import<'t> {
    node: Node<'t>,
    path: String,
    is_static: bool,
    is_wildcard: bool,
}

fn imports(file: &File) -> Vec<Import<'_>> {
    let declarations = kids(file.tree.root_node()).into_iter().filter(|node| node.kind() == "import_declaration");
    let imports = declarations.filter_map(|node| {
        let name = kids(node).into_iter().find(|kid| matches!(kid.kind(), "identifier" | "scoped_identifier"))?;
        let mut cursor = node.walk();
        let is_static = node.children(&mut cursor).any(|kid| kid.kind() == "static");
        let path = text(file, name).split_whitespace().collect();
        Some(Import { node, path, is_static, is_wildcard: child(node, "asterisk").is_some() })
    });
    imports.collect()
}

// ---- unused imports

/// Every simple name in the code and in the Javadoc's references. A name after a dot never comes from
/// an import.
fn used_names(file: &File) -> HashSet<&str> {
    let mut used = HashSet::default();
    let mut stack = vec![file.tree.root_node()];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "import_declaration" => continue,
            "identifier" | "type_identifier" if !is_after_dot(node) => {
                used.insert(text(file, node));
            }
            "block_comment" | "line_comment" => used.extend(documented_names(text(file, node))),
            _ => {}
        }
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
    }
    used
}

/// `b` in `a.b`, `a.b()`, `a::b` and `a.b.C`.
pub(crate) fn is_after_dot(node: Node) -> bool {
    let Some(parent) = node.parent() else { return false };
    let is = |name: &str| field(parent, name).is_some_and(|it| it.id() == node.id());
    match parent.kind() {
        "field_access" => is("field"),
        "method_invocation" => is("name") && field(parent, "object").is_some(),
        "method_reference" | "scoped_type_identifier" | "scoped_identifier" => {
            kids(parent).first().is_some_and(|first| first.id() != node.id())
        }
        _ => false,
    }
}

/// The names in `{@link …}`, `@see …` and the like. All words of a `///` comment, whose links are `[…]`.
fn documented_names(comment: &str) -> Vec<&str> {
    let is_name_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let mut references = Vec::new();
    if comment.starts_with("///") {
        references.push(comment);
    } else if comment.starts_with("/**") {
        for (at, _) in comment.match_indices('@') {
            let rest = &comment[at + 1..];
            let tag = &rest[..rest.find(|c: char| !c.is_alphabetic()).unwrap_or(rest.len())];
            if matches!(tag, "link" | "linkplain" | "see" | "throws" | "exception" | "value") {
                let end = if comment[..at].ends_with('{') { rest.find('}') } else { rest.find('\n') };
                references.push(&rest[tag.len()..end.unwrap_or(rest.len())]);
            }
        }
    }
    let mut names = Vec::new();
    for reference in references {
        let mut before = ' ';
        let mut rest = reference;
        while let Some(start) = rest.find(is_name_char) {
            before = rest[..start].chars().next_back().unwrap_or(before);
            let end = rest[start..].find(|c| !is_name_char(c)).map_or(rest.len(), |end| start + end);
            if !matches!(before, '.' | '#') {
                names.push(&rest[start..end]);
            }
            before = ' ';
            rest = &rest[end..];
        }
    }
    names
}

/// The imports that are certainly unused. Wildcard imports never are, as nobody knows what they stand for.
fn unused_imports(file: &File) -> Vec<Import<'_>> {
    let used = used_names(file);
    let is_unused = |import: &Import| {
        let name = import.path.rsplit('.').next().unwrap_or_default();
        !import.is_wildcard && !used.contains(name)
    };
    imports(file).into_iter().filter(is_unused).collect()
}

/// Whole lines, and the empty line after a group of which nothing stays.
fn removed_lines(source: &str, removed: &[Range<usize>]) -> Edits {
    let mut lines: Vec<Range<usize>> = Vec::new();
    for range in removed {
        let start = source[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let end = source[range.end..].find('\n').map_or(source.len(), |at| range.end + at + 1);
        let rest = source[range.end..end].trim();
        let is_alone = source[start..range.start].trim().is_empty() && (rest.is_empty() || rest.starts_with("//"));
        let line = if is_alone { start..end } else { range.clone() };
        match lines.last_mut().filter(|last| last.end == line.start) {
            Some(last) => last.end = line.end,
            None => lines.push(line),
        }
    }
    for line in &mut lines {
        let before = source[..line.start].trim_end_matches([' ', '\t']);
        if before.is_empty() || before.ends_with("\n\n") {
            while let Some(next) = source[line.end..].split_inclusive('\n').next().filter(|it| it.trim().is_empty()) {
                line.end += next.len();
            }
        }
    }
    lines.into_iter().map(|line| (line, String::new())).collect()
}

/// Reads one text, without any other file.
pub(crate) fn with_file<T: Send>(source: &str, read: impl FnOnce(&File) -> T + Send) -> Result<T> {
    with_index(source, |index, file| read(&index.files[file].clone()))
}

/// The same with an index of only this file.
pub(crate) fn with_index<T: Send>(source: &str, read: impl FnOnce(&mut Index, FileId) -> T + Send) -> Result<T> {
    const PATH: &str = "/A.java";
    let sources = Sources {
        project: HashMap::default(),
        unsaved: HashMap::from_iter([(PATH.to_string(), source.to_string())]),
        dependencies: HashMap::default(),
        library: std::sync::Arc::new(|_| None),
        archived: Libraries::default(),
        jars: std::sync::Arc::default(),
    };
    with_deep_stack(|| {
        let mut index = Index::new(&sources);
        let file = index.load(PATH, true).context("This file can't be read")?;
        Ok(read(&mut index, file))
    })
}

/// The edits that remove what isn't used, and how many imports these are.
fn remove_unused(source: &str) -> Result<(Edits, usize)> {
    with_file(source, |file| {
        if file.has_error() {
            bail!("The file has a syntax error, so it isn't certain what is used");
        }
        let unused: Vec<_> = unused_imports(file).iter().map(|import| import.node.byte_range()).collect();
        Ok((removed_lines(&file.text, &unused), unused.len()))
    })?
}

/// The edits for imports that were used before `edits`, which come after all imports, and aren't any more.
pub(crate) fn remove_left_over(file: &File, edits: &Edits) -> Result<Edits> {
    let mut changed = file.text.clone();
    for (range, text) in edits.iter().rev() {
        changed.replace_range(range.clone(), text);
    }
    let unused = |file: &File| unused_imports(file).iter().map(|it| it.node.byte_range()).collect::<Vec<_>>();
    let before = unused(file);
    let mut left_over = with_file(&changed, |file| if file.has_error() { Vec::new() } else { unused(file) })?;
    left_over.retain(|range| !before.contains(range));
    Ok(removed_lines(&file.text, &left_over))
}

// ---- a new import

/// IntelliJ's order: others, then `javax` and `java`, then static ones, with an empty line between these.
const fn group(rank: u8) -> u8 {
    if rank == 2 { 1 } else { rank }
}

fn rank(path: &str, is_static: bool) -> u8 {
    match path {
        _ if is_static => 3,
        _ if path.starts_with("javax.") => 1,
        _ if path.starts_with("java.") => 2,
        _ => 0,
    }
}

/// Where `import path;` goes in the order that the file has.
pub(crate) fn added_import(file: &File, path: &str) -> (Range<usize>, String) {
    let source = &file.text;
    let imports = imports(file);
    let own = rank(path, false);
    let ranks: Vec<u8> = imports.iter().map(|import| rank(&import.path, import.is_static)).collect();
    let line = format!("import {path};\n");
    let line_start = |at: usize| source[..at].rfind('\n').map_or(0, |at| at + 1);
    let next_line = |at: usize| source[at..].find('\n').map_or(source.len(), |found| at + found + 1);
    let after = |import: &Import, gap: &str| {
        let at = next_line(import.node.end_byte());
        let is_last_line = !source[..at].ends_with('\n');
        (at..at, format!("{}{gap}{line}", if is_last_line { "\n" } else { "" }))
    };
    let before = |import: &Import, gap: &str| {
        let at = line_start(import.node.start_byte());
        (at..at, format!("{line}{gap}"))
    };
    let of = |wanted: &dyn Fn(u8) -> bool| {
        imports.iter().zip(&ranks).filter(|(_, rank)| wanted(**rank)).map(|(import, _)| import).collect::<Vec<_>>()
    };

    let same = of(&|rank| rank == own);
    if let Some(first) = same.first() {
        let smaller = same.iter().rfind(|import| import.path.as_str() < path);
        return smaller.map_or_else(|| before(first, ""), |import| after(import, ""));
    }
    let same_group = of(&|rank| group(rank) == group(own));
    if let (Some(first), Some(last)) = (same_group.first(), same_group.last()) {
        return if own == 2 { after(last, "") } else { before(first, "") };
    }
    if let Some(last) = of(&|rank| rank < own).last() {
        return after(last, "\n");
    }
    if let Some(first) = imports.first() {
        return before(first, "\n");
    }
    let package = kids(file.tree.root_node()).into_iter().find(|node| node.kind() == "package_declaration");
    let at = package.map_or(0, |package| next_line(package.end_byte()));
    let is_followed_by_gap = at == source.len() || source[at..].starts_with('\n');
    let start = match package {
        Some(_) if !source[..at].ends_with('\n') => "\n\n",
        Some(_) => "\n",
        None => "",
    };
    (at..at, format!("{start}{line}{}", if is_followed_by_gap { "" } else { "\n" }))
}

impl Project {
    /// The number of imports in the file that nothing uses.
    pub fn unused_java_imports(&self, buffer: &Entity<Buffer>, cx: &App) -> Task<usize> {
        let source = self.java_source(buffer, cx);
        cx.background_spawn(async move {
            source.and_then(|source| remove_unused(&source).ok()).map_or(0, |(_, count)| count)
        })
    }

    /// Whether `position` is in the imports and one of them is unused, for a menu that is about to open.
    pub fn is_at_unused_java_imports(&self, buffer: &Entity<Buffer>, position: Anchor, cx: &App) -> bool {
        use language::ToOffset as _;
        let Some(source) = self.java_source(buffer, cx) else { return false };
        let offset = position.to_offset(&buffer.read(cx).snapshot());
        let start = source[..offset].rfind('\n').map_or(0, |at| at + 1);
        source[start..].starts_with("import ") && remove_unused(&source).is_ok_and(|(_, count)| count > 0)
    }

    /// Removes the imports that nothing uses and tells how many.
    pub fn remove_unused_java_imports(&self, buffer: Entity<Buffer>, cx: &Context<Self>) -> Task<Result<usize>> {
        let Some(source) = self.java_source(&buffer, cx) else {
            return Task::ready(Err(anyhow!("Only files of the project can be changed")));
        };
        let version = buffer.read(cx).version();
        let planned = cx.background_spawn(async move { remove_unused(&source) });
        cx.spawn(async move |_, cx| {
            let (edits, count) = planned.await?;
            buffer.update(cx, |buffer, cx| apply(buffer, &version, edits, cx))?;
            Ok(count)
        })
    }

    /// The class at `position` that seems to need an import, for a menu that is about to open.
    pub fn unknown_java_class(&self, buffer: &Entity<Buffer>, position: Anchor, cx: &App) -> Option<String> {
        use language::ToOffset as _;
        let source = self.java_source(buffer, cx)?;
        let offset = position.to_offset(&buffer.read(cx).snapshot());
        let name = with_index(&source, |index, file| unknown_name(index, file, offset)).ok()??.name;
        // Classes of the same package need none.
        let own = format!("/{}/{name}.java", package_of(&source).replace('.', "/")).replace("//", "/");
        let mut worktrees = self.visible_worktrees(cx).map(|worktree| worktree.read(cx));
        let is_own = worktrees.any(|worktree| {
            let mut files = worktree.files(false, 0);
            files.any(|file| file.path.as_unix_str().ends_with(&own))
        });
        (!is_own && is_in_java_lang(&name) == Some(false)).then_some(name)
    }

    /// The classes that the unknown name at `position` may mean, the likeliest first.
    pub fn java_classes_to_import(
        &self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        cx: &App,
    ) -> Task<Result<Vec<FoundClass>>> {
        let query = self.java_source(buffer, cx).and_then(|_| self.java_query(buffer, position, Scope::Project, cx));
        cx.background_spawn(async move {
            let Some(query) = query else { return Ok(Vec::new()) };
            look_into_jdk();
            find_classes(&query())
        })
    }

    pub fn import_java_class(&self, buffer: Entity<Buffer>, path: String, cx: &Context<Self>) -> Task<Result<()>> {
        let Some(source) = self.java_source(&buffer, cx) else {
            return Task::ready(Err(anyhow!("Only files of the project can be changed")));
        };
        let version = buffer.read(cx).version();
        let planned = cx.background_spawn(async move { with_file(&source, |file| added_import(file, &path)) });
        cx.spawn(async move |_, cx| {
            let edit = planned.await?;
            buffer.update(cx, |buffer, cx| apply(buffer, &version, vec![edit], cx))
        })
    }

    /// The text of a Java file in one of the project's folders.
    pub(crate) fn java_source(&self, buffer: &Entity<Buffer>, cx: &App) -> Option<String> {
        if !Self::is_java(buffer, cx) {
            return None;
        }
        let buffer = buffer.read(cx);
        let path = self.absolute_path(&crate::ProjectPath::from_file(buffer.file()?.as_ref(), cx), cx)?;
        self.visible_worktrees(cx).find(|worktree| path.starts_with(worktree.read(cx).abs_path()))?;
        Some(buffer.text())
    }
}

/// Makes the edits one undo step, if the text is still the one that they were worked out for.
pub(crate) fn apply(
    buffer: &mut Buffer,
    version: &clock::Global,
    edits: Edits,
    cx: &mut Context<Buffer>,
) -> Result<()> {
    if buffer.version() != *version {
        bail!("The file was changed meanwhile. Try again");
    }
    buffer.finalize_last_transaction();
    buffer.start_transaction();
    buffer.edit(edits, None, cx);
    buffer.end_transaction(cx);
    buffer.finalize_last_transaction();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(source: &str, edits: Edits) -> String {
        let mut source = source.to_string();
        for (range, text) in edits.into_iter().rev() {
            source.replace_range(range, &text);
        }
        source
    }

    fn cleaned(source: &str) -> String {
        applied(source, remove_unused(source).unwrap().0)
    }

    fn unused(code: &str, names: &[&str]) -> Vec<String> {
        let imports: Vec<_> = names.iter().map(|name| format!("import {name};\n")).collect();
        let source = format!("{}\n{code}", imports.concat());
        let paths = |file: &File| unused_imports(file).into_iter().map(|import| import.path).collect();
        with_file(&source, paths).unwrap()
    }

    #[test]
    fn test_removes_groups_with_their_gaps() {
        let source = "package a;\n\nimport b.B;\nimport b.C;\n\nimport java.util.List;\n\nclass A { B b; }\n";
        assert_eq!(cleaned(source), "package a;\n\nimport b.B;\n\nclass A { B b; }\n");
        assert_eq!(cleaned("package a;\n\nimport b.B;\n\nimport c.C;\n\nclass A { }\n"), "package a;\n\nclass A { }\n");
        assert_eq!(cleaned("import b.B;\n\nclass A { }\n"), "class A { }\n");
        assert_eq!(
            cleaned("import b.B; // why\nimport b.C; import b.D;\nclass A { D d; }"),
            "import b.D;\nclass A { D d; }".replace("import b.D", " import b.D")
        );
        let nothing = "import b.*;\n\nclass A { }\n";
        assert_eq!(cleaned(nothing), nothing);
        remove_unused("import b.B;\nclass A { void m( }").unwrap_err();
    }

    #[test]
    fn test_what_uses_an_import() {
        let code = "@Note class A extends Base<Arg> { Object m() { Tool.run(); return a.After.b + Fun::new; } }";
        let names = ["x.Note", "x.Base", "x.Arg", "x.Tool", "x.After", "x.Fun", "x.run"];
        assert_eq!(unused(code, &names), ["x.After", "x.run"]);
        let code = "class A { int m() { return LIMIT + size(); } }";
        assert_eq!(unused(code, &["static x.LIMIT", "static x.size", "static x.other"]), ["x.other"]);
        assert_eq!(unused("class A { String s = \"Text\"; // Text\n }", &["x.Text"]), ["x.Text"]);
    }

    #[test]
    fn test_names_in_javadoc() {
        let names = ["x.A", "x.B", "x.C", "x.D", "x.E", "x.F"];
        let code = "/** A word. {@link B#m(C, x.D)}\n * @throws E if\n * @param F */\nclass Z { }";
        assert_eq!(unused(code, &names), ["x.A", "x.D", "x.F"]);
        assert_eq!(unused("/* {@link A} */ class Z { }", &["x.A"]), ["x.A"]);
        assert_eq!(unused("/// See [A].\nclass Z { }", &["x.A"]), Vec::<String>::new());
    }

    #[test]
    fn test_what_edits_leave_over() {
        let source = "import x.A;\nimport x.B;\nimport x.C;\n\nclass Z { A a; B b; }\n";
        let at = source.find("A a; ").unwrap();
        let edits = vec![(at..at + 5, String::new())];
        // `C` wasn't used before either.
        let left_over = with_file(source, |file| remove_left_over(file, &edits)).unwrap().unwrap();
        assert_eq!(applied(source, left_over), source.replace("import x.A;\n", ""));
    }

    fn added(source: &str, path: &str) -> String {
        applied(source, vec![with_file(source, |file| added_import(file, path)).unwrap()])
    }

    #[test]
    fn test_order_of_a_new_import() {
        let source = "package a;\n\nimport app.B;\nimport app.D;\n\nimport java.util.List;\nimport java.util.Set;\n\nimport static x.y;\n\nclass A { }\n";
        let line = |path: &str| {
            let changed = added(source, path);
            let at = changed.lines().position(|line| line == format!("import {path};")).unwrap();
            assert_eq!(changed.replacen(&format!("import {path};\n"), "", 1), source);
            at + 1
        };
        assert_eq!(["app.A", "app.C", "app.b.A", "org.Z"].map(line), [3, 4, 5, 5]);
        assert_eq!(["java.time.Day", "java.util.Map", "java.util.UUID", "javax.x.Y"].map(line), [6, 7, 8, 6]);
    }

    #[test]
    fn test_a_new_group_of_imports() {
        let rest = "\nclass A { }\n";
        assert_eq!(added(&format!("package a;\n{rest}"), "b.B"), format!("package a;\n\nimport b.B;\n{rest}"));
        assert_eq!(added("package a;\nclass A { }", "b.B"), "package a;\n\nimport b.B;\n\nclass A { }");
        assert_eq!(added("class A { }\n", "b.B"), "import b.B;\n\nclass A { }\n");
        assert_eq!(added("@B\npackage a;", "b.B"), "@B\npackage a;\n\nimport b.B;\n");
        assert_eq!(added("@B\npackage a;\n", "b.B"), "@B\npackage a;\n\nimport b.B;\n");
        let java = "import java.util.List;\n";
        assert_eq!(added(&format!("{java}{rest}"), "b.B"), format!("import b.B;\n\n{java}{rest}"));
        assert_eq!(added(&format!("import b.B;\n{rest}"), "java.util.List"), format!("import b.B;\n\n{java}{rest}"));
        let fixed = "import static b.B.c;\n";
        assert_eq!(added(&format!("{fixed}{rest}"), "java.util.List"), format!("{java}\n{fixed}{rest}"));
        let javax = "import javax.a.B;\n";
        assert_eq!(added(&format!("{javax}{rest}"), "java.util.List"), format!("{javax}{java}{rest}"));
        assert_eq!(added(&format!("{java}{rest}"), "javax.a.B"), format!("{javax}{java}{rest}"));
    }
}
