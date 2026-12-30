//! How often the classes, methods and fields of a Java file are used in the project, and which of
//! them implement, extend or override each other.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use anyhow::Result;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use text::Anchor;

use crate::Project;
use crate::java_implementations::Relation;
use crate::java_implementations::overridden;
use crate::java_implementations::overridden_relation;
use crate::java_implementations::overriding;
use crate::java_implementations::overriding_relation;
use crate::java_implementations::subtypes;
use crate::java_implementations::subtypes_relation;
use crate::java_index::FileId;
use crate::java_index::Index;
use crate::java_index::Kind;
use crate::java_index::Method;
use crate::java_index::Sources;
use crate::java_index::Ty;
use crate::java_index::Type;
use crate::java_index::TypeId;
use crate::java_index::node_at;
use crate::java_libraries::Libraries;
use crate::java_search::Effort;
use crate::java_search::JavaQuery;
use crate::java_search::Place;
use crate::java_search::Scan;
use crate::java_search::Scope;
use crate::java_search::SymbolKind;
use crate::java_search::read;
use crate::java_search::scan;
use crate::java_search::with_deep_stack;
use crate::java_usages::Heirs;
use crate::java_usages::annotations;
use crate::java_usages::search;
use crate::java_usages::target;

/// Annotations that say nothing about who uses what they are on.
const PLAIN_ANNOTATIONS: [&str; 5] =
    ["Override", "Deprecated", "SuppressWarnings", "SafeVarargs", "FunctionalInterface"];

/// How often something that a file declares is used.
#[derive(Clone, Debug)]
pub struct UsageCount {
    /// The name in the declaration.
    pub name: Range<Anchor>,
    /// `None` if a number would say too much: nothing was found, but that isn't sure.
    pub text: Option<String>,
}

/// What is shown at the declarations of a file.
#[derive(Clone, Debug, Default)]
pub struct DeclarationMarks {
    pub counts: Vec<UsageCount>,
    /// With the names in the declarations.
    pub relations: Vec<(Range<Anchor>, Relation)>,
}

#[derive(Debug, PartialEq, Eq)]
struct Count {
    name: Range<usize>,
    usages: usize,
    /// There are places that may be usages too.
    uncertain: bool,
    /// It may be used without its name in the source: by a framework, a library or the JVM.
    reachable: bool,
}

impl Count {
    fn text(&self) -> Option<String> {
        match (self.usages, self.uncertain) {
            (0, false) if !self.reachable => Some("no usages".to_string()),
            (0, _) => None,
            (1, false) => Some("1 usage".to_string()),
            (usages, false) => Some(format!("{usages} usages")),
            (usages, true) => Some(format!("{usages}+ usages")),
        }
    }
}

/// Stops a search when nothing waits for its result any more.
pub(crate) struct StopOnDrop(pub(crate) Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Project {
    /// The usages and relations of the classes, methods and fields in a Java file, `None` for other files. In a
    /// library only the relations. Dropping the task stops the search.
    pub fn java_declaration_marks(
        &self,
        buffer: &Entity<Buffer>,
        cx: &Context<Self>,
    ) -> Option<Task<Result<DeclarationMarks>>> {
        if !Self::is_java(buffer, cx) {
            return None;
        }
        // Without all files the numbers would be too low.
        let scanned = self.worktree_store.read(cx).wait_for_initial_scan();
        let buffer = buffer.clone();
        Some(cx.spawn(async move |this, cx| {
            scanned.await;
            let (query, snapshot) = this.read_with(cx, |project, cx| {
                let snapshot = buffer.read(cx).snapshot();
                (
                    project.java_query(&buffer, Anchor::min_for_buffer(snapshot.buffer_id()), Scope::Everywhere, cx),
                    snapshot,
                )
            })?;
            let Some(query) = query else {
                return Ok(DeclarationMarks::default());
            };
            let effort = Effort { in_background: true, ..Effort::default() };
            let _stop = StopOnDrop(effort.stopped.clone());
            cx.background_spawn(async move {
                with_deep_stack(|| {
                    let query = JavaQuery { effort, ..query() };
                    let (counts, relations) = if query.is_in_project(&query.path) {
                        marks(&query).unwrap_or_default()
                    } else {
                        (Vec::new(), library_marks(query).unwrap_or_default())
                    };
                    let anchored =
                        |name: Range<usize>| snapshot.anchor_after(name.start)..snapshot.anchor_before(name.end);
                    let count = |count: Count| UsageCount { text: count.text(), name: anchored(count.name) };
                    Ok(DeclarationMarks {
                        counts: counts.into_iter().map(count).collect(),
                        relations: relations.into_iter().map(|(name, relation)| (anchored(name), relation)).collect(),
                    })
                })
            })
            .await
        }))
    }
}

struct Declared {
    name: String,
    at: usize,
    owner: TypeId,
    kind: DeclaredKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeclaredKind {
    Type,
    Method,
    Constructor,
    Field,
}

type Icons = Vec<(Range<usize>, Relation)>;

type Marks = (Vec<Count>, Icons);

fn marks(query: &JavaQuery) -> Option<Marks> {
    let path = query.path.to_string_lossy().into_owned();
    let alone = Sources {
        project: HashMap::default(),
        unsaved: read(query, &query.path).map(|source| (path.clone(), source)).into_iter().collect(),
        dependencies: HashMap::default(),
        library: query.library.clone(),
        archived: Libraries::default(),
        jars: query.jars.clone(),
    };
    let mut index = Index::new(&alone);
    let file = index.load(&path, true)?;
    let declared = declared(&index, file);
    let names: HashSet<&str> = declared.iter().map(|it| it.name.as_str()).collect();
    let scan = scan(query, &names);
    let mut index = Index::new(&scan.sources);
    // The first file of an index, so the types have the same numbers as in the other one.
    let file = index.load(&path, true)?;
    let mut heirs = Heirs::default();
    let relations = relations(&mut index, &scan, &mut heirs, file);
    let mut targets = Vec::new();
    let mut reachable = Vec::new();
    for it in &declared {
        let kind = (it.kind == DeclaredKind::Constructor).then_some(SymbolKind::Constructor);
        let target = target(&mut index, &scan, &mut heirs, &it.name, (kind, (file, it.at)));
        reachable.push(target.called_by_library || is_reachable(&mut index, it, &target.places));
        targets.push(target);
    }
    drop(index);
    let found = search(&query.effort, &scan, &targets);
    let all = declared.iter().zip(reachable).zip(found);
    let counts = all.map(|((it, reachable), found)| Count {
        name: it.at..it.at + it.name.len(),
        usages: found.usages.len(),
        uncertain: !found.unsure.is_empty(),
        reachable,
    });
    Some((counts.collect(), relations))
}

/// The relations of a library's file, to the project and the libraries that it uses.
fn library_marks(mut query: JavaQuery) -> Option<Icons> {
    let path = query.path.clone();
    let archived = query.add_library(&path);
    let mut scan = scan(&query, &HashSet::default());
    scan.sources.archived = archived;
    let mut index = Index::new(&scan.sources);
    index.into_libraries = true;
    let file = index.load(&path.to_string_lossy(), true)?;
    Some(relations(&mut index, &scan, &mut Heirs::default(), file))
}

/// Of the types and methods of `file`, also those in anonymous classes.
fn relations(index: &mut Index, scan: &Scan, heirs: &mut Heirs, file: FileId) -> Icons {
    let mut found = Vec::new();
    for owner in index.files[file].types.clone() {
        let ty = index.types[owner].clone();
        let below = subtypes(index, scan, heirs, owner);
        let relation = subtypes_relation(index, owner, &below);
        found.extend(relation.map(|relation| (ty.at..ty.at + ty.name.len(), relation)));
        for (number, method) in ty.methods.iter().enumerate().filter(|(_, method)| method.at != usize::MAX) {
            let id = (owner, number);
            let below = overriding(index, scan, heirs, id);
            let above = overridden(index, scan, heirs, id);
            let both = [overriding_relation(index, id, &below), overridden_relation(index, &above)];
            let name = method.at..method.at + method.name.len();
            found.extend(both.into_iter().flatten().map(|relation| (name.clone(), relation)));
        }
    }
    found.sort_by_key(|(name, _)| name.start);
    found
}

/// The classes, methods and fields of `file`.
fn declared(index: &Index, file: FileId) -> Vec<Declared> {
    let mut found = Vec::new();
    for owner in index.files[file].types.iter().copied() {
        let ty = &index.types[owner];
        if ty.kind == Kind::Anonymous {
            continue;
        }
        let mut add = |name: &String, at, kind| found.push(Declared { name: name.clone(), at, owner, kind });
        add(&ty.name, ty.at, DeclaredKind::Type);
        for method in written_methods(ty) {
            add(&method.name, method.at, if method.ctor { DeclaredKind::Constructor } else { DeclaredKind::Method });
        }
        for field in ty.fields.iter().filter(|field| !field.component && !field.constant) {
            add(&field.name, field.at, DeclaredKind::Field);
        }
    }
    found.sort_by_key(|it| it.at);
    found
}

/// Without those that enums and records have by themselves.
fn written_methods(ty: &Type) -> impl Iterator<Item = &Method> {
    let is_component = |at| ty.fields.iter().any(|field| field.component && field.at == at);
    ty.methods.iter().filter(move |method| method.at != usize::MAX && !is_component(method.at))
}

/// Whether something else than the project's source may use it, going by annotations and names.
/// `runs`: where a method and those that it overrides are declared.
fn is_reachable(index: &mut Index, declared: &Declared, runs: &HashSet<Place>) -> bool {
    let ty = index.types[declared.owner].clone();
    let is_type_marked = is_marked(index, ty.file, ty.at);
    match declared.kind {
        DeclaredKind::Constructor => true,
        DeclaredKind::Field => {
            is_type_marked
                || declared.name == "serialVersionUID"
                || ty.fields.iter().any(|field| is_marked(index, ty.file, field.at))
        }
        DeclaredKind::Method => {
            is_type_marked
                || declared.name == "main"
                || runs.iter().any(|(path, at)| {
                    let file = index.load(path, true);
                    file.is_none_or(|file| {
                        let mut types = index.files[file].types.iter().map(|id| &index.types[*id]);
                        let owner = types.find(|ty| ty.methods.iter().any(|method| method.at == *at));
                        is_marked(index, file, *at) || owner.is_some_and(|owner| is_marked(index, file, owner.at))
                    })
                })
        }
        DeclaredKind::Type => {
            let mut members = written_methods(&ty).map(|it| it.at).chain(ty.fields.iter().map(|it| it.at));
            is_type_marked
                || ty.methods.iter().any(|method| method.name == "main")
                || members.any(|at| is_marked(index, ty.file, at))
                || has_library_supertype(index, declared.owner)
        }
    }
}

fn is_marked(index: &Index, file: FileId, at: usize) -> bool {
    let file = &index.files[file];
    let mut declaration = node_at(file, at).parent();
    if declaration.is_some_and(|node| node.kind() == "variable_declarator") {
        declaration = declaration.and_then(|node| node.parent());
    }
    declaration.is_some_and(|node| annotations(file, node).any(|name| !PLAIN_ANNOTATIONS.contains(&name)))
}

/// Whether a library may know the type through what it extends or implements.
fn has_library_supertype(index: &mut Index, id: TypeId) -> bool {
    let supers = index.supers(id);
    supers.iter().any(|ty| match ty {
        Ty::Class(id, _) => {
            let ty = &index.types[*id];
            if index.files[ty.file].project {
                has_library_supertype(index, *id)
            } else {
                !matches!(ty.name.as_str(), "Object" | "Enum" | "Record" | "Annotation")
            }
        }
        _ => true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_search::tests::project;
    use crate::java_search::tests::project_with_library;

    /// `name text` for every declaration in the file with a `^`; `-` stands for no text.
    fn texts(files: &[(&str, &str)]) -> Vec<String> {
        let (_directory, query) = project(files).unwrap();
        let source = read(&query, &query.path).unwrap();
        let line = |count: &Count| format!("{} {}", &source[count.name.clone()], count.text().unwrap_or("-".into()));
        marks(&query).unwrap().0.iter().map(line).collect()
    }

    #[test]
    fn test_icons_of_a_library() {
        let in_project = [("src/main/java/b/B.java", "package b; class ^B implements org.a.Shape { }")];
        let shape = "package org.a; public interface Shape { int area(); }";
        let dot = "package org.a; class Dot implements Shape { public int area() { return 0; } }";
        let files = [("org/a/Shape.java", shape), ("org/a/Dot.java", dot)];
        for (path, source, expected) in [
            (files[0].0, shape, ["Shape: 2 implementations", "area: Implemented in Dot"]),
            (files[1].0, dot, ["area: Implements area in Shape"].repeat(2).try_into().unwrap()),
        ] {
            let (_directory, mut query) = project_with_library(&in_project, &files).unwrap();
            query.path = query.maven.source(path).unwrap();
            assert!(!query.is_in_project(&query.path));
            let line =
                |(name, relation): &(Range<usize>, Relation)| format!("{}: {}", &source[name.clone()], relation.text);
            let mut found: Vec<_> = library_marks(query).unwrap().iter().map(line).collect();
            found.dedup();
            let mut expected = expected.to_vec();
            expected.dedup();
            assert_eq!(found, expected);
        }
    }

    /// The texts of the icons in the file with a `^`, with the names that they are beside.
    fn icons(files: &[(&str, &str)]) -> Vec<String> {
        let (_directory, query) = project(files).unwrap();
        let source = read(&query, &query.path).unwrap();
        let line =
            |(name, relation): &(Range<usize>, Relation)| format!("{}: {}", &source[name.clone()], relation.text);
        marks(&query).unwrap().1.iter().map(line).collect()
    }

    #[test]
    fn test_icons() {
        let shape =
            "package a; public interface ^Shape { int area(); default String label() { return null; } int no(); }";
        let circle = "package a; public class Circle implements Shape { public int area() { return 3; } }";
        let page = "package a; class Page {
            Shape shape = new Shape() { public int area() { return 0; } public String label() { return null; } };
        }";
        let files =
            |shape, circle, page| icons(&[("a/Shape.java", shape), ("a/Circle.java", circle), ("a/Page.java", page)]);
        assert_eq!(
            files(shape, circle, page),
            ["Shape: 2 implementations", "area: 2 implementations", "label: Overridden in an anonymous class in Page",]
        );
        let shape = "package a; public interface Shape { int area(); default String label() { return null; } }";
        let (marked_circle, marked_page) = (format!("^{circle}"), format!("^{page}"));
        assert_eq!(files(shape, &marked_circle, page), ["area: Implements area in Shape"]);
        // Methods of anonymous classes have icons too, but no usage counts.
        assert_eq!(
            files(shape, circle, &marked_page),
            ["area: Implements area in Shape", "label: Overrides label in Shape"]
        );
        let classes = "^class Base { int size() { return 0; } } class Wide extends Base { int size() { return 1; } }";
        assert_eq!(
            icons(&[("Base.java", classes)]),
            ["Base: Extended by Wide", "size: Overridden in Wide", "size: Overrides size in Base",]
        );
    }

    #[test]
    fn test_count_text() {
        let text = |usages, uncertain, reachable| Count { name: 0..1, usages, uncertain, reachable }.text();
        assert_eq!(text(1, false, false).as_deref(), Some("1 usage"));
        assert_eq!(text(5, false, true).as_deref(), Some("5 usages"));
        assert_eq!(text(5, true, false).as_deref(), Some("5+ usages"));
        assert_eq!(text(0, false, false).as_deref(), Some("no usages"));
        // Nothing was found, but it may be used all the same.
        assert_eq!([text(0, true, false), text(0, false, true)], [None, None]);
    }

    #[test]
    fn test_counts_across_files() {
        let shape = "package a; public interface Shape { int area(); }";
        let circle = "package a; public class ^Circle implements Shape {
            private int radius;
            private int unused;
            public Circle(int radius) { this.radius = radius; }
            public int area() { return radius * radius; }
            int half() { return area() / 2; }
            void forgotten() { }
        }";
        let page = "package b; import a.Circle; import a.Shape; class Page {
            Shape shape = new Circle(1);
            int size() { return shape.area(); }
        }";
        let files = [
            ("src/main/java/a/Shape.java", shape),
            ("src/main/java/a/Circle.java", circle),
            ("src/main/java/b/Page.java", page),
        ];
        assert_eq!(
            texts(&files),
            [
                "Circle 1 usage",
                "radius 3 usages",
                "unused no usages",
                "Circle 1 usage",
                // The call through the interface counts.
                "area 2 usages",
                "half no usages",
                "forgotten no usages",
            ]
        );
    }

    #[test]
    fn test_nothing_is_called_unused_that_others_may_use() {
        let lines = |source| texts(&[("src/main/java/A.java", source)]);
        assert_eq!(lines("class ^A { public static void main(String[] args) { } }"), ["A -", "main -"]);
        assert_eq!(
            lines("class ^A { @Test void works() { } void plain() { } }"),
            ["A -", "works -", "plain no usages"]
        );
        assert_eq!(lines("class ^A { @Override public String toString() { return null; } }")[1], "toString -");
        assert_eq!(lines("class ^A implements Runnable { public void run() { } }"), ["A -", "run -"]);
        assert_eq!(lines("class ^A { @Inject String a; String b; }"), ["A -", "a -", "b -"]);
        assert_eq!(lines("@Entity class ^A { String a; void b() { } }"), ["A -", "a -", "b -"]);
        assert_eq!(
            lines("class ^A { A() { } static final long serialVersionUID = 1; }")[1..],
            ["A -", "serialVersionUID -"]
        );
        assert_eq!(
            lines("@Deprecated class ^A { @SuppressWarnings(\"a\") void b() { } }"),
            ["A no usages", "b no usages"]
        );
    }

    #[test]
    fn test_a_method_of_an_annotated_interface_method_may_be_called() {
        let api = "package a; public interface Api { @Get void load(); void plain(); }";
        let service = "package a; class ^Service implements Api { public void load() { } public void plain() { } }";
        let files = [("src/main/java/a/Api.java", api), ("src/main/java/a/Service.java", service)];
        assert_eq!(texts(&files), ["Service no usages", "load -", "plain no usages"]);
    }

    #[test]
    fn test_uncertain_places_are_marked() {
        let maker = "import org.unknown.Maker; class ^A { int size; int a() { return size + Maker.make().size; } }";
        assert_eq!(texts(&[("src/main/java/A.java", maker)])[1], "size 1+ usages");
    }

    #[test]
    fn test_enum_constants_and_record_components_are_left_out() {
        assert_eq!(texts(&[("src/main/java/E.java", "enum ^E { ONE, TWO; int a; }")]), ["E no usages", "a no usages"]);
        assert_eq!(texts(&[("src/main/java/R.java", "record ^R(int a, int b) { }")]), ["R no usages"]);
    }
}
