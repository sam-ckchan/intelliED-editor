//! Finds the classes that an unknown name in a Java file may mean: those of the project, of the repositories next to
//! it, of the JDK and of the libraries that the module is compiled with.

use std::ops::Range;
use std::path::Path;

use anyhow::Context as _;
use anyhow::Result;
use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use tree_sitter::Node;

use crate::java_imports::is_after_dot;
use crate::java_imports::with_index;
use crate::java_index::FileId;
use crate::java_index::Index;
use crate::java_index::Kind;
use crate::java_index::TypeId;
use crate::java_index::TypeName;
use crate::java_index::Variable;
use crate::java_index::field;
use crate::java_index::has_mod;
use crate::java_index::is_declared_name;
use crate::java_index::kids;
use crate::java_index::module_of;
use crate::java_index::node_at;
use crate::java_maven::ClassPath;
use crate::java_maven::public_classes;
use crate::java_navigation::jdk_classes_named;
use crate::java_navigation::sibling_modules;
use crate::java_search::JavaQuery;
use crate::java_search::files_below;
use crate::java_search::name_at;
use crate::java_search::package_of;
use crate::java_search::read;
use crate::java_search::scan;
use crate::java_search::with_deep_stack;
use crate::java_search::words;

/// A class that can be imported by its full name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundClass {
    pub path: String,
}

/// A name that no declaration or import in the file explains.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UnknownName {
    pub(crate) name: String,
    pub(crate) range: Range<usize>,
    is_annotation: bool,
    has_arguments: bool,
}

/// By a look at the file alone, so it may still be a class of the same package or an inherited one.
pub(crate) fn unknown_name(index: &mut Index, file: FileId, offset: usize) -> Option<UnknownName> {
    let parsed = index.files[file].clone();
    let found = name_at(&parsed.text, offset)?;
    let node = node_at(&parsed, found.range.start);
    let parent = node.parent()?;
    let is_annotation = matches!(parent.kind(), "annotation" | "marker_annotation");
    let can_be_type = match node.kind() {
        "type_identifier" => found.name != "var",
        "identifier" => {
            let is_first = kids(parent).first().is_some_and(|first| first.id() == node.id());
            let is_owner = match parent.kind() {
                "field_access" | "method_reference" | "scoped_identifier" => is_first,
                "method_invocation" => field(parent, "object").is_some_and(|object| object.id() == node.id()),
                _ => is_annotation,
            };
            is_owner && found.name.starts_with(char::is_uppercase) && !is_in_header(node)
        }
        _ => false,
    };
    if !can_be_type || is_after_dot(node) || is_declared_name(node) {
        return None;
    }
    let is_unknown = matches!(index.type_name(file, node, &found.name), TypeName::None)
        && (node.kind() == "type_identifier"
            || !matches!(index.variable(file, node, &found.name), Variable::Local(_) | Variable::Field(..)));
    is_unknown.then_some(UnknownName {
        name: found.name,
        range: found.range,
        is_annotation,
        has_arguments: parent.kind() == "generic_type",
    })
}

/// In the package or an import.
fn is_in_header(node: Node) -> bool {
    let mut parent = node.parent();
    while let Some(outer) = parent.filter(|parent| parent.kind() == "scoped_identifier") {
        parent = outer.parent();
    }
    parent.is_some_and(|parent| matches!(parent.kind(), "import_declaration" | "package_declaration"))
}

/// The classes that the unknown name at the caret may mean, the likeliest first. Empty if it is known after all.
pub(crate) fn find_classes(query: &JavaQuery) -> Result<Vec<FoundClass>> {
    let source = read(query, &query.path).context("This file can't be read")?;
    let Some(unknown) = with_index(&source, |index, file| unknown_name(index, file, query.offset))? else {
        return Ok(Vec::new());
    };
    let name = unknown.name.as_str();
    let package = package_of(&source);
    // The cheap look comes first, as this is asked wherever the caret rests.
    let own = if package.is_empty() {
        query.path.with_file_name(format!("{name}.java"))
    } else {
        format!("{}/{name}.java", package.replace('.', "/")).into()
    };
    if query.files.iter().any(|path| path.ends_with(&own))
        || (query.library)(&format!("java/lang/{name}.java")).is_some()
    {
        return Ok(Vec::new());
    }
    with_deep_stack(|| {
        let mut scan = scan(query, &HashSet::from_iter([name]));
        let (library, maven) = (query.library.clone(), query.maven.clone());
        scan.sources.library =
            std::sync::Arc::new(move |relative| library(relative).or_else(|| maven.source(relative)));
        let mut index = Index::new(&scan.sources);
        let path = query.path.to_string_lossy().into_owned();
        let file = index.load(&path, true).context("This file can't be read")?;
        let parsed = index.files[file].clone();
        let place = node_at(&parsed, unknown.range.start);
        let is_known = !matches!(index.type_name(file, place, name), TypeName::None)
            || place.kind() == "identifier"
                && !matches!(index.variable(file, place, name), Variable::None | Variable::Unknown);
        if is_known {
            return Ok(Vec::new());
        }
        let used = imported(query, scan.with(name), name);
        let mut search = Search { query, index, path: &path, package, unknown: &unknown, found: Vec::new() };
        search.project(scan.with(name), &scan.sources.dependencies);
        let class_path = search.class_path();
        search.siblings(class_path.as_ref());
        search.jdk();
        search.libraries(class_path.as_ref(), &scan.sources.dependencies);
        search.nested(&used);
        let mut found = search.found;
        // A wildcard import would already give it.
        let is_wildcard = |class: &String| {
            let package = class.rsplit_once('.').map_or("", |(package, _)| package);
            words(&source, "import").any(|at| source[at..].starts_with(&format!("import {package}.*;")))
        };
        if found.iter().any(is_wildcard) {
            return Ok(Vec::new());
        }
        let mut seen = HashSet::default();
        found.retain(|class| seen.insert(class.clone()));
        let is_internal =
            |class: &str| ["internal", "shaded", "impl"].iter().any(|part| class.split('.').any(|it| it == *part));
        // In the order they were found where nothing tells them apart.
        found
            .sort_by_key(|class| (std::cmp::Reverse(used.get(class).map_or(0, |used| used.count)), is_internal(class)));
        Ok(found.into_iter().map(|path| FoundClass { path }).collect())
    })
}

/// How often the project imports a class, and whether files of these modules do.
#[derive(Default)]
struct Imported {
    count: usize,
    by: HashSet<(String, String)>,
}

/// The classes with this name that the project's files import, nested ones too.
fn imported(query: &JavaQuery, files: &[String], name: &str) -> HashMap<String, Imported> {
    /// Enough to tell which one is common.
    const MOST: usize = 500;
    let mut all: HashMap<String, Imported> = HashMap::default();
    let end = format!(".{name};");
    // Every module gets its share.
    let step = files.len().div_ceil(MOST).max(1);
    for path in files.iter().step_by(step) {
        let source = read(query, Path::new(path)).unwrap_or_default();
        for line in source.lines().take_while(|line| !line.contains('{')) {
            if let Some(class) = line.strip_prefix("import ").filter(|rest| rest.ends_with(&end)) {
                let imported = all.entry(class.trim_end_matches(';').trim().to_string()).or_default();
                imported.count += 1;
                imported.by.insert((module_of(path).to_string(), source_set(path).to_string()));
            }
        }
    }
    all.retain(|class, _| !class.starts_with("static "));
    all
}

/// `main` in `a/src/main/java/b/C.java`.
fn source_set(path: &str) -> &str {
    path.rfind("/src/").and_then(|at| path[at + 5..].split('/').next()).unwrap_or_default()
}

/// A class and those around it, from the outermost. `None` for one in code, which has no full name.
fn from_outermost(index: &Index, id: TypeId) -> Option<Vec<TypeId>> {
    let file = &index.files[index.types[id].file];
    let mut types = Vec::new();
    let mut current = Some(id);
    while let Some(id) = current {
        let place = node_at(file, index.types[id].at).parent()?.parent()?;
        let is_member = matches!(
            place.kind(),
            "program" | "class_body" | "interface_body" | "enum_body_declarations" | "annotation_type_body"
        );
        if !is_member || index.types[id].kind == Kind::Anonymous {
            return None;
        }
        types.push(id);
        current = index.types[id].outer;
    }
    types.reverse();
    Some(types)
}

/// `a.b.Outer.Inner`.
pub(crate) fn full_name(index: &Index, id: TypeId) -> Option<String> {
    let package = &index.files[index.types[id].file].package;
    let types = from_outermost(index, id)?;
    let names = types.iter().map(|id| index.types[*id].name.as_str());
    let package = Some(package.as_str()).filter(|package| !package.is_empty());
    Some(package.into_iter().chain(names).collect::<Vec<_>>().join("."))
}

/// The full name of a class, if code in `package` may use it.
pub(crate) fn visible_name(index: &Index, id: TypeId, package: &str) -> Option<String> {
    let file = &index.files[index.types[id].file];
    for id in from_outermost(index, id)? {
        let ty = &index.types[id];
        let declaration = node_at(file, ty.at).parent()?;
        let outer = ty.outer.map(|outer| index.types[outer].kind);
        let is_public =
            has_mod(file, declaration, "public") || matches!(outer, Some(Kind::Interface | Kind::Annotation));
        if !is_public && (file.package != package || has_mod(file, declaration, "private")) {
            return None;
        }
    }
    // Classes without a package can't be imported.
    if file.package.is_empty() { None } else { full_name(index, id) }
}

struct Search<'q, 's> {
    query: &'q JavaQuery,
    index: Index<'s>,
    path: &'q str,
    package: &'q str,
    unknown: &'q UnknownName,
    found: Vec<String>,
}

impl Search<'_, '_> {
    /// Takes the classes with the name in a source file.
    fn file(&mut self, path: &str, is_project: bool) {
        let Some(file) = self.index.load(path, is_project) else { return };
        for id in self.index.files[file].types.clone() {
            let ty = &self.index.types[id];
            if ty.name != self.unknown.name
                || self.unknown.is_annotation && ty.kind != Kind::Annotation
                || self.unknown.has_arguments && ty.params.is_empty()
            {
                continue;
            }
            self.found.extend(visible_name(&self.index, id, self.package));
        }
    }

    fn declares(&self, source: &str) -> bool {
        words(source, &self.unknown.name).any(|at| {
            let before = source[..at].trim_end();
            ["class", "interface", "enum", "record"].iter().any(|kind| before.ends_with(kind))
        })
    }

    fn project(&mut self, files: &[String], dependencies: &HashMap<String, HashSet<String>>) {
        let (module, set) = (module_of(self.path), source_set(self.path));
        // They were found by several threads. Those of the own module come first.
        let mut files: Vec<_> = files.iter().collect();
        files.sort_by_key(|path| (module_of(path) != module, path.as_str()));
        for path in files {
            let is_own = module_of(path) == module;
            let is_seen = dependencies.get(module).is_none_or(|all| is_own || all.contains(module_of(path)));
            let is_test = !matches!(source_set(path), "main" | "") && !(is_own && source_set(path) == set);
            let is_fixture = source_set(path) == "testFixtures" && set == "test";
            if !is_seen || is_test && !is_fixture || path == self.path {
                continue;
            }
            if self.declares(&read(self.query, Path::new(path)).unwrap_or_default()) {
                self.file(path, true);
            }
        }
        let path = self.path.to_string();
        self.file(&path, true);
    }

    /// What the module was last compiled with. Tests also see what the main code does.
    fn class_path(&self) -> Option<ClassPath> {
        let module = module_of(self.path);
        let root = self.query.roots.iter().find(|root| self.path.starts_with(&*root.to_string_lossy()))?;
        let module = Path::new(module).strip_prefix(root).ok()?.to_string_lossy().into_owned();
        let module = if module.is_empty() { root.file_name()?.to_string_lossy().into_owned() } else { module };
        self.query.maven.class_path(&module, source_set(self.path))
    }

    fn siblings(&mut self, class_path: Option<&ClassPath>) {
        let file = format!("{}.java", self.unknown.name);
        for (source_root, repository, module) in sibling_modules(&self.query.roots) {
            if class_path.is_some_and(|class_path| !class_path.has_module(&repository, &module)) {
                continue;
            }
            for path in files_below(&source_root) {
                let is_named = path.file_name().is_some_and(|name| name == file.as_str());
                if is_named
                    || path.extension().is_some_and(|it| it == "java") && {
                        self.declares(&read(self.query, &path).unwrap_or_default())
                    }
                {
                    self.file(&path.to_string_lossy(), false);
                }
            }
        }
    }

    fn jdk(&mut self) {
        for relative in jdk_classes_named(&self.unknown.name) {
            if let Some(path) = (self.query.library)(&relative) {
                self.file(&path.to_string_lossy(), false);
            }
        }
    }

    fn libraries(&mut self, class_path: Option<&ClassPath>, dependencies: &HashMap<String, HashSet<String>>) {
        let name = &self.unknown.name;
        let jars = self.query.jars.jars(self.path, dependencies);
        let in_jars = jars.iter().flat_map(|jar| public_classes(jar, name));
        for (class, is_annotation) in in_jars.chain(self.query.maven.classes_named(name, class_path)) {
            if is_annotation || !self.unknown.is_annotation {
                self.found.push(class);
            }
        }
    }

    /// Nested classes of the JDK and of libraries, if code of the same module imports them.
    fn nested(&mut self, imported: &HashMap<String, Imported>) {
        let own = (module_of(self.path).to_string(), source_set(self.path).to_string());
        let is_nested =
            |class: &str| class.rsplit('.').nth(1).is_some_and(|outer| outer.starts_with(char::is_uppercase));
        let nested = imported.iter().filter(|(class, imported)| is_nested(class) && imported.by.contains(&own));
        let mut nested: Vec<_> = nested.map(|(class, _)| class.clone()).collect();
        nested.sort();
        self.found.extend(nested);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_search::tests::project;

    fn found(files: &[(&str, &str)]) -> Vec<String> {
        let (_directory, query) = project(files).unwrap();
        find_classes(&query).unwrap().into_iter().map(|class| class.path).collect()
    }

    fn unknown(source: &str) -> Option<String> {
        let at = source.find('^').unwrap();
        let read = |index: &mut Index, file| unknown_name(index, file, at).map(|unknown| unknown.name);
        with_index(&source.replacen('^', "", 1), read).unwrap()
    }

    #[test]
    fn test_unknown_name() {
        let names = [
            "class A { ^Tool t; }",
            "class A { void m() { ^Tool.run(); } }",
            "class A { Object o = ^Tool::run; }",
            "class A { int i = ^Tool.LIMIT; }",
            "@^Tool class A { }",
            "class A extends ^Tool<String> { }",
        ];
        assert!(names.iter().all(|source| unknown(source).as_deref() == Some("Tool")));
        let known = [
            "import a.Tool; class A { ^Tool t; }",
            "import a.^Tool; class A { }",
            "class A { ^Tool t; } class Tool { }",
            "class A<Tool> { ^Tool t; }",
            "class A { a.^Tool t; }",
            "class A { void m() { ^tool.run(); } }",
            "class A { Object Tool; void m() { ^Tool.run(); } }",
            "class A { void m() { ^Tool(); } }",
            "class A { ^var a; }",
        ];
        assert!(known.iter().all(|source| unknown(source).is_none()));
    }

    #[test]
    fn test_classes_of_the_project() {
        let tool = "public class Tool { }";
        let of = |package: &str| format!("package {package};\n{tool}");
        let files = [
            ("a/build.gradle", "implementation(project(':b'))".to_string()),
            ("a/src/main/java/a/A.java", "package a;\nclass A { ^Tool t; }".to_string()),
            ("a/src/main/java/x/Tool.java", of("x")),
            ("a/src/test/java/t/Tool.java", of("t")),
            ("b/src/main/java/y/Tool.java", of("y")),
            ("b/src/main/java/z/Tool.java", "package z;\nclass Tool { }".to_string()),
            ("b/src/main/java/n/Outer.java", format!("package n;\npublic interface Outer {{ {tool} }}")),
            (
                "b/src/main/java/n/Other.java",
                "package n;\nimport y.Tool;\nclass Other { private class Tool { } }".into(),
            ),
            ("c/src/main/java/c/Tool.java", of("c")),
        ];
        let files = files.iter().map(|(path, source)| (*path, source.as_str())).collect::<Vec<_>>();
        // The imported one is the likeliest.
        assert_eq!(found(&files), ["y.Tool", "x.Tool", "n.Outer.Tool"]);
    }

    #[test]
    fn test_known_after_all() {
        let tool = ("src/main/java/a/Tool.java", "package a; public class Tool { }");
        assert!(found(&[("src/main/java/a/A.java", "package a; class A { ^Tool t; }"), tool]).is_empty());
        assert!(found(&[("src/main/java/b/A.java", "package b;\nimport a.*;\nclass A { ^Tool t; }"), tool]).is_empty());
        assert!(found(&[("src/main/java/b/A.java", "package b; class A { ^String t; }")]).is_empty());
        let source = "class A { ^Tool t; }";
        assert_eq!(found(&[("src/main/java/A.java", source), tool]), ["a.Tool"]);
        assert!(
            found(&[("src/main/java/A.java", source), tool, ("src/main/java/Tool.java", "class Tool { }")]).is_empty()
        );
        let base = ("src/main/java/b/Base.java", "package b; class Base { static class Tool { } }");
        assert!(
            found(&[("src/main/java/b/A.java", "package b; class A extends Base { ^Tool t; }"), base, tool]).is_empty()
        );
    }

    #[test]
    fn test_only_what_fits() {
        let note = ("src/main/java/x/Tool.java", "package x; public @interface Tool { }");
        let class = ("src/main/java/y/Tool.java", "package y; public class Tool { }");
        let list = ("src/main/java/z/Tool.java", "package z; public class Tool<T> { }");
        let found = |source| found(&[("src/main/java/a/A.java", source), note, class, list]);
        assert_eq!(found("package a; @^Tool class A { }"), ["x.Tool"]);
        assert_eq!(found("package a; class A { ^Tool<String> t; }"), ["z.Tool"]);
        assert_eq!(found("package a; class A { ^Tool t; }").len(), 3);
    }
}
