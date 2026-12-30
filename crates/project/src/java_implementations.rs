//! What implements or overrides a Java type or method, and what a method itself implements or
//! overrides. Lambdas and method references aren't looked for.

use std::ops::Range;
use std::path::Path;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::anyhow;
use anyhow::bail;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use language::Location;
use rustc_hash::FxHashSet as HashSet;
use text::Anchor;

use crate::Project;
use crate::References;
use crate::Usage;
use crate::java_counts::StopOnDrop;
use crate::java_index::Index;
use crate::java_index::Kind;
use crate::java_index::MethodId;
use crate::java_index::Ty;
use crate::java_index::TypeId;
use crate::java_index::has_mod;
use crate::java_index::node_at;
use crate::java_search::Effort;
use crate::java_search::JavaQuery;
use crate::java_search::Scan;
use crate::java_search::Scope;
use crate::java_search::SymbolKind;
use crate::java_search::name_at_caret;
use crate::java_search::scan;
use crate::java_search::with_deep_stack;
use crate::java_usages::Heirs;
use crate::java_usages::Undeclared;
use crate::java_usages::by_file;
use crate::java_usages::declarations;
use crate::java_usages::declarations_at;
use crate::java_usages::heirs_of;

/// Which way to go from a declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// To what implements, extends or overrides it.
    Down,
    /// To what it implements or overrides.
    Up,
}

/// An icon beside a declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relation {
    pub direction: Direction,
    /// Of an interface or an abstract method. Else a class is extended or a method overridden.
    pub is_implementation: bool,
    /// Such as "Implemented in Circle" or "3 implementations".
    pub text: String,
}

/// What a relation leads to.
#[derive(Debug, Default)]
pub(crate) struct Related<T> {
    pub(crate) certain: Vec<T>,
    pub(crate) unsure: Vec<T>,
    is_cut_off: bool,
}

impl<T: PartialEq + Copy> Related<T> {
    fn add(&mut self, found: T, is_certain: bool) {
        let list = if is_certain { &mut self.certain } else { &mut self.unsure };
        if !list.contains(&found) {
            list.push(found);
        }
    }
}

struct Found {
    name: String,
    in_library: bool,
    is_cut_off: bool,
    certain: Vec<Place>,
    unsure: Vec<Place>,
}

/// A name with its file and position.
type Place = (String, Range<usize>, String);

impl Project {
    /// What implements or overrides the type or method at `position`, or what the method there
    /// implements or overrides.
    pub fn java_related(
        &self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        direction: Direction,
        cx: &Context<Self>,
    ) -> Task<Result<References>> {
        let Some(query) = self.java_query(buffer, position, Scope::Everywhere, cx) else {
            return Task::ready(Err(anyhow!("This text isn't in a file")));
        };
        let effort = Effort::default();
        let stop = StopOnDrop(effort.stopped.clone());
        let found =
            cx.background_spawn(async move { with_deep_stack(|| find(JavaQuery { effort, ..query() }, direction)) });
        cx.spawn(async move |this, cx| {
            let Found { name, in_library, is_cut_off, certain, unsure } = found.await?;
            drop(stop);
            if certain.is_empty() && unsure.is_empty() {
                match direction {
                    Direction::Down if in_library => {
                        bail!("{name} has no implementations in the project or the libraries that it uses")
                    }
                    Direction::Down => bail!("{name} has no implementations in the project"),
                    Direction::Up => bail!("{name} implements and overrides nothing"),
                }
            }
            // Files of repositories open as libraries, which can't be changed.
            this.update(cx, |project, cx| {
                for (path, ..) in certain.iter().chain(&unsure) {
                    project.register_java_library(Path::new(path), cx);
                }
            })?;
            let mut opened: [Vec<Usage>; 2] = Default::default();
            for (places, opened) in [certain, unsure].into_iter().zip(&mut opened) {
                let names: Vec<String> = places.iter().map(|(.., name)| name.clone()).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let places = places.into_iter().map(|(path, range, _)| (path, range)).collect();
                for (buffer, ranges) in Self::open_java_places(&this, by_file(places), &names, cx).await? {
                    opened.extend(ranges.into_iter().map(|range| Location { buffer: buffer.clone(), range }.into()));
                }
            }
            let [usages, unsure] = opened;
            Ok(References { usages, unsure, is_cut_off, ..References::default() })
        })
    }
}

/// Reads files, so not for the main thread.
fn find(mut query: JavaQuery, direction: Direction) -> Result<Found> {
    let start = name_at_caret(&query).context("There is no name at the caret")?;
    let declared = declarations(&query);
    let library = declared
        .as_ref()
        .ok()
        .and_then(|(_, places)| places.iter().map(|(path, _)| path.clone()).find(|path| !query.is_in_project(path)));
    let archived = library.as_ref().map(|library| query.add_library(library));
    let mut scan = scan(&query, &HashSet::default());
    scan.sources.archived = archived.unwrap_or_default();
    let mut index = Index::new(&scan.sources);
    index.into_libraries = library.is_some();
    let file = index.load(&query.path.to_string_lossy(), true).context("This file can't be read")?;
    let found_here = declarations_at(&mut index, file, start.range.start, &start.name);
    // Why there is none is only known from looking into libraries.
    let all =
        found_here.map_err(|error| if error.is::<Undeclared>() { declared.err().unwrap_or(error) } else { error })?;
    let mut heirs = Heirs::default();
    let (certain, unsure) = (Vec::new(), Vec::new());
    let mut found = Found { name: start.name, in_library: library.is_some(), is_cut_off: false, certain, unsure };
    for (kind, (declared_in, at)) in all {
        let is_here = (declared_in, at) == (file, start.range.start);
        let types = index.files[declared_in].types.clone();
        let method = types.iter().find_map(|id| {
            let method = index.types[*id].methods.iter().position(|method| method.at == at)?;
            Some((*id, method))
        });
        let mut add = |place: Option<Place>, is_certain: bool| {
            let list = if is_certain { &mut found.certain } else { &mut found.unsure };
            list.extend(place);
        };
        match method {
            Some(method) if kind != Some(SymbolKind::Constructor) => {
                let related = match direction {
                    Direction::Down => overriding(&mut index, &scan, &mut heirs, method),
                    Direction::Up => overridden(&mut index, &scan, &mut heirs, method),
                };
                // From a call, the code that it names may run as well.
                if direction == Direction::Down && !is_here && index.types[method.0].methods[method.1].has_body {
                    add(Some(method_place(&index, method)), true);
                }
                for (methods, is_certain) in [(related.certain, true), (related.unsure, false)] {
                    for id in methods {
                        add(Some(method_place(&index, id)), is_certain);
                    }
                }
            }
            _ => {
                let own = method.map(|(owner, _)| owner);
                let named = types.iter().copied().find(|id| index.types[*id].at == at);
                let Some(id) = own.or(named).filter(|_| direction == Direction::Down) else {
                    bail!("Implementations are found for classes, interfaces and methods");
                };
                if !is_here && !is_abstract(&index, id) {
                    add(type_place(&index, id), true);
                }
                let related = subtypes(&mut index, &scan, &mut heirs, id);
                for (types, is_certain) in [(related.certain, true), (related.unsure, false)] {
                    for id in types {
                        add(type_place(&index, id), is_certain);
                    }
                }
            }
        }
    }
    found.unsure.retain(|place| !found.certain.contains(place));
    found.is_cut_off = scan.is_cut_off();
    for (path, ..) in found.certain.iter().chain(&found.unsure) {
        scan.sources.archived.take_out(Path::new(path));
    }
    Ok(found)
}

fn method_place(index: &Index, (owner, method): MethodId) -> Place {
    let ty = &index.types[owner];
    let method = &ty.methods[method];
    (index.files[ty.file].path.clone(), method.at..method.at + method.name.len(), method.name.clone())
}

/// For an anonymous class, the name after `new` or the enum constant.
fn type_place(index: &Index, id: TypeId) -> Option<Place> {
    let ty = &index.types[id];
    let file = &index.files[ty.file];
    let range = if ty.kind == Kind::Anonymous {
        let name = node_at(file, ty.at);
        let body = std::iter::successors(Some(name), |node| node.parent()).find(|node| node.kind() == "class_body")?;
        let created = body.parent()?;
        let name = created.child_by_field_name("type").or_else(|| created.child_by_field_name("name"))?;
        let name = if name.kind() == "generic_type" { name.named_child(0)? } else { name };
        name.byte_range()
    } else {
        ty.at..ty.at + ty.name.len()
    };
    let name = file.text[range.clone()].to_string();
    Some((file.path.clone(), range, name))
}

fn is_abstract(index: &Index, id: TypeId) -> bool {
    let ty = &index.types[id];
    let file = &index.files[ty.file];
    let is_marked = |id: TypeId| {
        let declaration = node_at(file, index.types[id].at).parent();
        declaration.is_some_and(|declaration| has_mod(file, declaration, "abstract"))
    };
    matches!(ty.kind, Kind::Interface | Kind::Annotation) || ty.kind == Kind::Class && is_marked(id)
}

/// The classes below a type, at any depth.
pub(crate) fn subtypes(index: &mut Index, scan: &Scan, heirs: &mut Heirs, id: TypeId) -> Related<TypeId> {
    let mut related = Related::default();
    if matches!(index.types[id].kind, Kind::Annotation | Kind::Enum | Kind::Record) {
        return related;
    }
    let below = heirs_of(index, scan, heirs, id);
    let is_class = |index: &Index, id: TypeId| !matches!(index.types[id].kind, Kind::Interface | Kind::Annotation);
    for heir in below.iter().copied().filter(|heir| *heir != id) {
        if is_class(index, heir) {
            related.add(heir, true);
        }
    }
    for heir in unsure_heirs(index, scan, &below) {
        if is_class(index, heir) {
            related.add(heir, false);
        }
    }
    related.is_cut_off = scan.is_cut_off();
    related
}

/// Types that name one of `types` as their supertype, but where it isn't certain which type that is.
fn unsure_heirs(index: &mut Index, scan: &Scan, types: &[TypeId]) -> Vec<TypeId> {
    let mut found = Vec::new();
    for id in types {
        let name = index.types[*id].name.clone();
        for path in scan.heirs(&name) {
            // One that was too many before.
            if !index.is_loaded(&path) && scan.sources.archived.has(&path) {
                continue;
            }
            let Some(file) = index.load(&path, true) else {
                continue;
            };
            for candidate in index.files[file].types.clone() {
                if !index.supertype_names(candidate).any(|written| written == name) {
                    continue;
                }
                let supers = index.supers(candidate);
                let is_ambiguous = index.is_ambiguous(file);
                let is_unsure = index
                    .supertype_names(candidate)
                    .zip(supers.iter())
                    .any(|(written, ty)| written == name && (*ty == Ty::Unknown || *ty == Ty::Lib && is_ambiguous));
                if is_unsure && !types.contains(&candidate) && !found.contains(&candidate) {
                    found.push(candidate);
                }
            }
        }
    }
    found
}

fn can_be_overridden(index: &Index, (owner, method): MethodId) -> bool {
    let method = &index.types[owner].methods[method];
    !method.is_static && !method.is_private && !method.ctor
}

/// The methods with code that run instead of `id` in types below, also where a class inherits
/// one from a class that doesn't know the interface.
pub(crate) fn overriding(index: &mut Index, scan: &Scan, heirs: &mut Heirs, id: MethodId) -> Related<MethodId> {
    let mut related = Related::default();
    let owner = index.types[id.0].clone();
    if !can_be_overridden(index, id) || matches!(owner.kind, Kind::Annotation | Kind::Record | Kind::Anonymous) {
        return related;
    }
    let name = &owner.methods[id.1].name;
    let below = heirs_of(index, scan, heirs, id.0);
    for heir in below.iter().copied().filter(|heir| *heir != id.0) {
        let ty = index.types[heir].clone();
        let mut has_own = false;
        for (number, method) in ty.methods.iter().enumerate().filter(|(_, method)| method.name == *name) {
            let own = (heir, number);
            if !can_be_overridden(index, own) {
                continue;
            }
            let same = index.same_signature(heir, own, id);
            has_own |= same != Some(false);
            if same != Some(false) && method.has_body {
                related.add(own, same == Some(true));
            }
        }
        if has_own || owner.kind != Kind::Interface || ty.kind == Kind::Interface {
            continue;
        }
        let mut inherited = Vec::new();
        index.find_methods(heir, name, &mut HashSet::default(), &mut inherited);
        inherited.retain(|other| {
            *other != id
                && can_be_overridden(index, *other)
                && index.types[other.0].kind != Kind::Interface
                && index.same_signature(heir, *other, id) == Some(true)
        });
        // The nearest class wins.
        if let Some(other) = inherited.first().copied()
            && !below.contains(&other.0)
            && (index.into_libraries || index.files[index.types[other.0].file].project)
            && index.types[other.0].methods[other.1].has_body
        {
            related.add(other, true);
        }
    }
    for heir in unsure_heirs(index, scan, &below) {
        let methods = index.types[heir].methods.iter().enumerate();
        let same = methods.filter(|(_, method)| {
            method.name == *name && method.params.len() == owner.methods[id.1].params.len() && method.has_body
        });
        for number in same.map(|(number, _)| number).collect::<Vec<_>>() {
            related.add((heir, number), false);
        }
    }
    related.is_cut_off = scan.is_cut_off();
    related
}

/// The nearest methods that `id` implements or overrides, also in libraries whose source is known,
/// and also where only a subclass brings it together with an interface.
pub(crate) fn overridden(index: &mut Index, scan: &Scan, heirs: &mut Heirs, id: MethodId) -> Related<MethodId> {
    let mut found = Vec::new();
    if can_be_overridden(index, id) {
        let owner = index.types[id.0].clone();
        let name = &owner.methods[id.1].name;
        let below = match owner.kind {
            Kind::Class => heirs_of(index, scan, heirs, id.0),
            _ => vec![id.0],
        };
        for heir in &below {
            let mut inherited = Vec::new();
            index.find_methods(*heir, name, &mut HashSet::default(), &mut inherited);
            let is_inherited = inherited.first() == Some(&id);
            if *heir != id.0 && !is_inherited {
                continue;
            }
            for other in inherited {
                let is_above = *heir == id.0 || index.types[other.0].kind == Kind::Interface;
                if other != id
                    && is_above
                    && can_be_overridden(index, other)
                    && !found.contains(&other)
                    && index.same_signature(*heir, id, other) == Some(true)
                {
                    found.push(other);
                }
            }
        }
    }
    let all = found.clone();
    found.retain(|farther| !all.iter().any(|nearer| nearer != farther && index.overrides(*nearer, *farther)));
    Related { certain: found, ..Related::default() }
}

fn type_name(index: &Index, id: TypeId) -> String {
    let ty = &index.types[id];
    if ty.kind != Kind::Anonymous {
        return ty.name.clone();
    }
    let outer = std::iter::successors(ty.outer, |id| index.types[*id].outer);
    let outer = outer.map(|id| &index.types[id].name).find(|name| !name.is_empty());
    format!("an anonymous class in {}", outer.map_or("this file", |name| name.as_str()))
}

/// `text` with what else there is or may be.
fn with_unsure<T>(text: String, related: &Related<T>) -> String {
    let text = if related.is_cut_off { format!("{text}, and maybe more") } else { text };
    if related.unsure.is_empty() { text } else { format!("{text}, {} uncertain", related.unsure.len()) }
}

/// The icon of a type with classes below it.
pub(crate) fn subtypes_relation(index: &Index, id: TypeId, related: &Related<TypeId>) -> Option<Relation> {
    let is_implementation = index.types[id].kind == Kind::Interface;
    let text = match &related.certain[..] {
        [] => return None,
        [only] if is_implementation => format!("Implemented in {}", type_name(index, *only)),
        [only] => format!("Extended by {}", type_name(index, *only)),
        all if is_implementation => format!("{} implementations", all.len()),
        all => format!("{} subclasses", all.len()),
    };
    Some(Relation { direction: Direction::Down, is_implementation, text: with_unsure(text, related) })
}

/// The icon of a method that others implement or override.
pub(crate) fn overriding_relation(index: &Index, id: MethodId, related: &Related<MethodId>) -> Option<Relation> {
    let is_implementation = !index.types[id.0].methods[id.1].has_body;
    let text = match &related.certain[..] {
        [] => return None,
        [(owner, _)] => {
            let verb = if is_implementation { "Implemented" } else { "Overridden" };
            format!("{verb} in {}", type_name(index, *owner))
        }
        all if is_implementation => format!("{} implementations", all.len()),
        all => format!("Overridden in {} classes", all.len()),
    };
    Some(Relation { direction: Direction::Down, is_implementation, text: with_unsure(text, related) })
}

/// The icon of a method that implements or overrides others.
pub(crate) fn overridden_relation(index: &Index, related: &Related<MethodId>) -> Option<Relation> {
    let first = related.certain.first()?;
    let is_implementation = !index.types[first.0].methods[first.1].has_body;
    let name = &index.types[first.0].methods[first.1].name;
    let owners: Vec<String> = related.certain.iter().map(|(owner, _)| type_name(index, *owner)).collect();
    let verb = if is_implementation { "Implements" } else { "Overrides" };
    let text = format!("{verb} {name} in {}", owners.join(" and "));
    Some(Relation { direction: Direction::Up, is_implementation, text })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_maven::tests::write_jar;
    use crate::java_search::tests::project;
    use crate::java_search::tests::project_with_library;

    /// `Type.name` by the line that a place is on: its text up to the brace, uncertain ones with a `?`.
    fn found(direction: Direction, files: &[(&str, &str)]) -> Vec<String> {
        let (_directory, query) = project(files).unwrap();
        let found = find(query, direction).unwrap();
        let line = |(path, range, name): &Place| {
            let source = files.iter().find(|(file, _)| path.ends_with(file)).unwrap().1.replacen('^', "", 1);
            assert_eq!(source[range.clone()], *name);
            let start = source[..range.start].rfind('\n').map_or(0, |at| at + 1);
            source[start..].lines().next().unwrap().split('{').next().unwrap().trim().to_string()
        };
        let certain = found.certain.iter().map(line);
        let mut lines: Vec<String> = certain.chain(found.unsure.iter().map(|place| line(place) + " ?")).collect();
        lines.sort();
        lines
    }

    const SHAPES: &str = "package a;
        interface Solid extends Shape {
            default String label() { return null; }
        }
        class Circle implements Shape {
            public int area() { return 3; }
        }
        class Ring extends Circle {
            public int area() { return 2; }
            public int area(int scale) { return scale; }
        }
        record Square(int side) implements Solid {
            public int area() { return side; }
        }
        enum Known implements Shape {
            UNIT {
                public int area() { return 1; }
            };
        }
        abstract class Later implements Shape {
            public abstract int area();
        }
        class Sizes {
            public int area() { return 9; }
        }
        class Late extends Sizes implements Shape { }
        class Page {
            Shape shape = new Shape() {
                public int area() { return 0; }
            };
        }
        ";

    fn with_shape(shape: &str) -> [(&str, &str); 2] {
        [("src/main/java/a/Shape.java", shape), ("src/main/java/a/Shapes.java", SHAPES)]
    }

    #[test]
    fn test_implementations_of_a_method() {
        let files = with_shape("package a; public interface Shape { int ^area(); }");
        assert_eq!(
            found(Direction::Down, &files),
            [
                // Of the anonymous class, the circle, the ring, the square, the enum constant, and
                // the class that `Late` inherits it from.
                "public int area()",
                "public int area()",
                "public int area()",
                "public int area()",
                "public int area()",
                "public int area()",
            ]
        );
    }

    #[test]
    fn test_overridden_default_method() {
        let files = with_shape(
            "package a; public interface Shape { int area();
            default String ^label() { return null; } }",
        );
        assert_eq!(found(Direction::Down, &files), ["default String label()"]);
    }

    #[test]
    fn test_implementations_of_a_type() {
        let files = with_shape("package a; public interface ^Shape { int area(); }");
        assert_eq!(
            found(Direction::Down, &files),
            [
                "Shape shape = new Shape()",
                "UNIT",
                "abstract class Later implements Shape",
                "class Circle implements Shape",
                "class Late extends Sizes implements Shape",
                "class Ring extends Circle",
                "enum Known implements Shape",
                "record Square(int side) implements Solid",
            ]
        );
    }

    #[test]
    fn test_from_where_it_is_used() {
        let shape = "package a; public interface Shape { int area(); }";
        let circle = "package a; public class Circle implements Shape {
            public int area() { return 3; }
        }";
        let from =
            |page| found(Direction::Down, &[("a/Shape.java", shape), ("a/Circle.java", circle), ("a/Page.java", page)]);
        let call = "package a; class Page { int size(Shape shape) { return shape.^area(); } }";
        assert_eq!(from(call), ["public int area()"]);
        assert_eq!(
            from("package a; class Page { ^Shape shape; }"),
            ["package a; public class Circle implements Shape"]
        );
        // The code that is named may be what runs.
        assert_eq!(
            from("package a; class Page { ^Circle circle; }"),
            ["package a; public class Circle implements Shape"]
        );
        let call = "package a; class Page { int size(Circle circle) { return circle.^area(); } }";
        assert_eq!(from(call), ["public int area()"]);
    }

    #[test]
    fn test_what_a_method_implements() {
        let source = "interface Shape {
            int area();
        }
        interface Named extends Shape {
            int area();
        }
        class Base implements Named {
            public int area() { return 0; }
        }
        class Circle extends Base {
            public int ^area() { return 3; }
        }";
        let files = |source| [("A.java", source)];
        // Only the nearest.
        assert_eq!(found(Direction::Up, &files(source)), ["public int area()"]);
        let named =
            source.replacen('^', "", 1).replacen("public int area() { return 0", "public int ^area() { return 0", 1);
        assert_eq!(found(Direction::Up, &files(&named)), ["int area();"]);
    }

    #[test]
    fn test_a_method_that_only_a_subclass_brings_together_with_an_interface() {
        let source = "interface Shape {
            int area();
        }
        class Sizes {
            public int ^area() { return 9; }
        }
        class Late extends Sizes implements Shape { }";
        assert_eq!(found(Direction::Up, &[("A.java", source)]), ["int area();"]);
    }

    #[test]
    fn test_uncertain_implementations() {
        let shape = "package a; public interface Shape { int ^area(); }";
        let sure = "package a; class Circle implements Shape {
            public int area() { return 3; }
        }";
        let other = "package b; import missing.*; class Other implements Shape {
            public int area() { return 1; } // other
        }";
        let files = [("a/Shape.java", shape), ("a/Circle.java", sure), ("b/Other.java", other)];
        assert_eq!(found(Direction::Down, &files), ["public int area()", "public int area() ?"]);
    }

    #[test]
    fn test_nothing_is_found_for_what_cannot_be_overridden() {
        let source = "class A { static void ^run() { } } class B extends A { static void run() { } }";
        assert!(found(Direction::Down, &[("A.java", source)]).is_empty());
        let source = "class A { void ^run() { } void run(int times) { } }";
        assert!(found(Direction::Down, &[("A.java", source)]).is_empty());
        assert!(found(Direction::Up, &[("A.java", source)]).is_empty());
    }

    #[test]
    fn test_record_components_implement_methods() {
        let source = "interface Named { String ^name(); }
        record Person(String name) implements Named { }";
        assert_eq!(found(Direction::Down, &[("A.java", source)]), ["record Person(String name) implements Named"]);
    }

    #[test]
    fn test_with_unsure() {
        let text = |unsure: Vec<i32>, is_cut_off| {
            with_unsure("Implemented in A".into(), &Related { certain: vec![0], unsure, is_cut_off })
        };
        assert_eq!(text(vec![], false), "Implemented in A");
        assert_eq!(text(vec![1, 2], false), "Implemented in A, 2 uncertain");
        assert_eq!(text(vec![1], true), "Implemented in A, and maybe more, 1 uncertain");
    }

    const LIBRARY: [(&str, &str); 3] = [
        ("org/a/Shape.java", "package org.a; public interface Shape { int area(); }"),
        ("org/a/Dot.java", "package org.a; class Dot implements Shape { public int area() { return 0; } }"),
        ("org/a/Other.java", "package org.a; class Other { int area() { return 0; } }"),
    ];

    /// The files of what is found from the caret in a file that uses the library, or up from a method in the library.
    fn found_with_library(direction: Direction, source: &str) -> Vec<String> {
        let (directory, mut query) = project_with_library(&[("src/main/java/b/B.java", source)], &LIBRARY).unwrap();
        if direction == Direction::Up {
            query.path = query.maven.source("org/a/Dot.java").unwrap();
            query.offset = LIBRARY[1].1.find("area").unwrap();
        }
        let found = find(query, direction).unwrap();
        assert!(found.unsure.is_empty() && !found.is_cut_off);
        let file = |(path, range, name): &Place| {
            // What isn't on disk couldn't be opened.
            let source = crate::java_index::read_source(Path::new(path)).unwrap();
            assert_eq!(source[range.clone()], *name);
            let path = Path::new(path).strip_prefix(directory.path()).unwrap();
            format!("{} {name}", path.display())
        };
        let mut files: Vec<_> = found.certain.iter().map(file).collect();
        files.sort();
        files
    }

    #[test]
    fn test_implementations_of_a_library() {
        let source = "package b; import org.a.Shape;
            class B implements ^Shape { public int area() { return 1; } }";
        let expected = ["project/src/main/java/b/B.java B", "taken/org.a/a-1.0/org/a/Dot.java Dot"];
        assert_eq!(found_with_library(Direction::Down, source), expected);
        let source = "package b; import org.a.Shape;
            class B implements Shape { public int area() { return 1; } int twice(Shape s) { return s.^area(); } }";
        let expected = ["project/src/main/java/b/B.java area", "taken/org.a/a-1.0/org/a/Dot.java area"];
        assert_eq!(found_with_library(Direction::Down, source), expected);
        assert_eq!(found_with_library(Direction::Up, "class ^B {}"), ["taken/org.a/a-1.0/org/a/Shape.java area"]);
    }

    #[test]
    fn test_implementations_of_a_jar_in_the_project() {
        let source = "import org.a.Shape; class B implements ^Shape { public int area() { return 1; } }";
        let build = ("pay/build.gradle", "dependencies { implementation files('lib/a-1.0.jar') }");
        let other = ("other/src/main/java/C.java", "import org.a.Shape; class C implements Shape {}");
        let (directory, query) = project(&[("pay/src/main/java/B.java", source), build, other]).unwrap();
        let lib = directory.path().join("project/pay/lib");
        write_jar(&lib.join("a-1.0.jar"), &[("org/a/Shape.class", "")]);
        write_jar(&lib.join("a-1.0-sources.jar"), &LIBRARY);
        let found = find(query, Direction::Down).unwrap();
        let mut names: Vec<_> =
            found.certain.iter().map(|(path, _, name)| (Path::new(path).is_file(), name.as_str())).collect();
        names.sort_unstable();
        // The other module doesn't see the jar, so its `Shape` is an unknown one.
        assert_eq!(names, [(true, "B"), (true, "Dot")]);
    }
}
