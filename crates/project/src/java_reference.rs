//! The full name of what a name in Java source means, as IntelliJ's Copy Reference has it.

use anyhow::Result;
use anyhow::bail;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use rustc_hash::FxHashSet as HashSet;
use text::Anchor;
use tree_sitter::Node;

use crate::Project;
use crate::java_classes::full_name;
use crate::java_index::File;
use crate::java_index::FileId;
use crate::java_index::Gap;
use crate::java_index::Index;
use crate::java_index::MethodId;
use crate::java_index::Res;
use crate::java_index::Span;
use crate::java_index::Sure;
use crate::java_index::Sym;
use crate::java_index::Ty;
use crate::java_index::TypeName;
use crate::java_index::Variable;
use crate::java_index::dotted;
use crate::java_index::field;
use crate::java_index::node_at;
use crate::java_index::text;
use crate::java_search::JavaQuery;
use crate::java_search::Scope;
use crate::java_search::name_at_caret;
use crate::java_search::with_deep_stack;
use crate::java_usages::Undeclared;
use crate::java_usages::is_constructor_name;
use crate::java_usages::with_libraries;

/// `a.b.Class`, and what follows it for a member: `#name`, and the types of the parameters if the
/// class has several methods with the name.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FullName {
    class: String,
    member: String,
    parameters: String,
}

impl Project {
    /// The full name of what is at `position`: a class, method or field. `None` where nothing with
    /// a full name is, such as at a local variable or in another language. An error says why it isn't certain.
    pub fn java_reference(
        &self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        cx: &Context<Self>,
    ) -> Task<Result<Option<String>>> {
        let query =
            Self::is_java(buffer, cx).then(|| self.java_query(buffer, position, Scope::Everywhere, cx)).flatten();
        match query {
            Some(query) => cx.background_spawn(async move { with_deep_stack(|| reference(&query())) }),
            None => Task::ready(Ok(None)),
        }
    }
}

fn reference(query: &JavaQuery) -> Result<Option<String>> {
    let Some(name) = name_at_caret(query) else { return Ok(None) };
    with_libraries(query, |index, file| {
        let parsed = index.files[file].clone();
        let node = node_at(&parsed, name.range.start);
        if node.kind() != "identifier" && node.kind() != "type_identifier" {
            return Ok(None);
        }
        if let Some(package) = package(&parsed, node) {
            return Ok(Some(package));
        }
        if is_constructor_name(node) {
            return Ok(full_name_of(index, (file, node.start_byte())).map(|name| name.with_parameters()));
        }
        match index.resolve(file, node.start_byte()) {
            Res::Sym(found, sure) if sure != Sure::No && !found.is_empty() => {
                let names: Vec<_> = found.into_iter().map(|symbol| full_name_of(index, symbol)).collect();
                one_name(&names).map_err(|()| Undeclared::new(&name.name, false).into())
            }
            Res::Sym(..) | Res::Unknown => bail!(Undeclared::new(&name.name, false)),
            Res::Lib => match written_name(index, file, &parsed, node) {
                Some(name) => Ok(Some(name)),
                None => bail!(Undeclared::new(&name.name, true)),
            },
            Res::Other => Ok(None),
        }
    })
}

/// The name that all of the possible meanings have. The class and the name of a method are certain
/// also where the overload isn't.
fn one_name(names: &[Option<FullName>]) -> Result<Option<String>, ()> {
    let Some((first, others)) = names.split_first() else { return Err(()) };
    let Some(first) = first else {
        return if others.iter().all(Option::is_none) { Ok(None) } else { Err(()) };
    };
    let mut parameters = first.parameters.as_str();
    for other in others {
        let Some(other) = other.as_ref().filter(|other| (&other.class, &other.member) == (&first.class, &first.member))
        else {
            return Err(());
        };
        if other.parameters != parameters {
            parameters = "";
        }
    }
    Ok(Some(format!("{}{}{parameters}", first.class, first.member)))
}

impl FullName {
    fn with_parameters(&self) -> String {
        format!("{}{}{}", self.class, self.member, self.parameters)
    }
}

/// `None` for what has no full name: local variables, type parameters, and all that is declared in code.
fn full_name_of(index: &mut Index, (file, at): Sym) -> Option<FullName> {
    for id in index.files[file].types.clone() {
        let ty = index.types[id].clone();
        let name = |class: String, member: String, parameters: String| Some(FullName { class, member, parameters });
        if ty.at == at {
            return name(full_name(index, id)?, String::new(), String::new());
        }
        // First, as the method of a record's component is declared by it.
        if let Some(field) = ty.fields.iter().find(|field| field.at == at) {
            return name(full_name(index, id)?, format!("#{}", field.name), String::new());
        }
        if let Some(found) = ty.methods.iter().position(|method| method.at == at) {
            let method = &ty.methods[found];
            let is_same = |other: &&_| {
                let other: &crate::java_index::Method = other;
                other.name == method.name && other.ctor == method.ctor
            };
            let has_overloads = ty.methods.iter().filter(is_same).count() > 1;
            let class = full_name(index, id)?;
            let parameters = if has_overloads { parameters(index, (id, found)) } else { String::new() };
            return name(class, format!("#{}", if method.ctor { &ty.name } else { &method.name }), parameters);
        }
    }
    None
}

/// `(int, java.lang.String...)`, without type arguments.
fn parameters(index: &mut Index, (id, method): MethodId) -> String {
    let ty = index.types[id].clone();
    let file = index.files[ty.file].clone();
    let declared = &ty.methods[method];
    let mut labels = Vec::new();
    for (parameter, (written, _)) in declared.params.iter().enumerate() {
        let written = written.map_or("", |Span(start, end)| &file.text[start..end]);
        let of = index.param_ty((id, method), parameter);
        let mut label = type_name(index, &of, written);
        if declared.varargs && parameter + 1 == declared.params.len() {
            label.push_str("...");
        }
        labels.push(label);
    }
    format!("({})", labels.join(", "))
}

/// The full name of a type, or as it is `written` if it isn't known.
fn type_name(index: &Index, ty: &Ty, written: &str) -> String {
    match ty {
        Ty::Class(id, _) => full_name(index, *id).unwrap_or_else(|| index.types[*id].name.clone()),
        Ty::Prim(name) => (*name).to_string(),
        Ty::Var(file, at) => {
            let file_of = &index.files[*file];
            text(file_of, node_at(file_of, index.type_var_name(*file, *at))).to_string()
        }
        Ty::Array(of) => format!("{}[]", type_name(index, of, written.trim_end_matches(['[', ']', ' ']))),
        _ => written.split('<').next().unwrap_or_default().trim().to_string(),
    }
}

/// The full name as the file itself has it, for a class whose source is missing: from an import.
fn written_name(index: &mut Index, file: FileId, parsed: &File, node: Node) -> Option<String> {
    let parent = node.parent()?;
    if let Some(import) = ancestor(node, "import_declaration") {
        let mut cursor = import.walk();
        let is_static = import.children(&mut cursor).any(|part| part.kind() == "static");
        let is_whole = !matches!(parent.parent()?.kind(), "scoped_identifier");
        // Which class declares a static member isn't written.
        return (!is_static || !is_whole).then(|| up_to(parsed, node));
    }
    let is_used_name = match parent.kind() {
        "method_invocation" => field(parent, "object").is_some_and(|object| object.id() == node.id()),
        "field_access" => field(parent, "object").is_some_and(|object| object.id() == node.id()),
        "scoped_type_identifier" | "scoped_identifier" => parent.child(0).is_some_and(|first| first.id() == node.id()),
        "element_value_pair" => false,
        _ => true,
    };
    let name = text(parsed, node);
    let is_class = is_used_name
        && matches!(index.type_name(file, node, name), TypeName::Lib)
        && (node.kind() == "type_identifier" || matches!(index.variable(file, node, name), Variable::None));
    if !is_class || may_inherit_a_class(index, parsed, node) {
        return None;
    }
    parsed.imported(name)
}

/// Whether a class around `node` extends something whose source is missing, which may have a class
/// with the name that is imported.
fn may_inherit_a_class(index: &mut Index, parsed: &File, node: Node) -> bool {
    parsed.types.iter().any(|id| {
        let at = index.types[*id].at;
        let body = node_at(parsed, at).parent().and_then(|declaration| field(declaration, "body"));
        let is_around = body.is_some_and(|body| body.byte_range().contains(&node.start_byte()));
        is_around && index.find_methods(*id, "", &mut HashSet::default(), &mut Vec::new()) != Gap::None
    })
}

fn ancestor<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    std::iter::successors(node.parent(), Node::parent).find(|parent| parent.kind() == kind)
}

/// `a.b` in the package's declaration.
fn package(parsed: &File, node: Node) -> Option<String> {
    ancestor(node, "package_declaration").map(|_| up_to(parsed, node))
}

/// The dotted name that ends with `node`.
fn up_to(parsed: &File, node: Node) -> String {
    let scoped = node.parent().filter(|parent| {
        parent.kind() == "scoped_identifier" && field(*parent, "name").is_some_and(|name| name.id() == node.id())
    });
    dotted(parsed, scoped.unwrap_or(node))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_search::tests::project;

    /// The full name of what `^` is in front of.
    fn copied(source: &str) -> Result<Option<String>> {
        let other = "package a; public class Other { public static final int MAX = 1; static class In { int deep; } \
                     int one() { return 1; } int two(int i) { return i; } int two(String s, In... in) { return 2; } }";
        let (_directory, query) =
            project(&[("src/main/java/a/A.java", source), ("src/main/java/a/Other.java", other)])?;
        reference(&query)
    }

    fn in_method(code: &str) -> String {
        let source = format!(
            "package a; import java.time.Day; import org.none.Gone;\n\
             class A {{\n  Day day;\n  <T> void m(int given, T other) {{\n    {code}\n  }}\n}}"
        );
        match copied(&source) {
            Ok(name) => name.unwrap_or_else(|| "line".into()),
            Err(error) => format!("error: {}", error.downcast::<Undeclared>().unwrap().why_no_definition()),
        }
    }

    #[test]
    fn test_reference_of_uses() {
        for (code, name) in [
            ("new ^Other();", "a.Other"),
            ("new Other().^one();", "a.Other#one"),
            ("new Other().^two(1);", "a.Other#two(int)"),
            ("new Other().^two(\"\");", "a.Other#two(java.lang.String, a.Other.In...)"),
            ("int i = Other.^MAX;", "a.Other#MAX"),
            ("new Other.^In();", "a.Other.In"),
            ("new Other.In().^deep++;", "a.Other.In#deep"),
            ("^day.plus(1);", "a.A#day"),
            ("day.^plus(1);", "java.time.Day#plus"),
            ("day.^at(1);", "java.time.Day#at(int)"),
            ("^Day.parse(null);", "java.time.Day"),
            ("^m(1, day);", "a.A#m"),
            // Declared by the interface that the library's class has it from.
            ("day.^text();", "java.time.Moment#text"),
        ] {
            assert_eq!(in_method(code), name, "{code}");
        }
    }

    #[test]
    fn test_what_has_no_full_name() {
        for code in [
            "int ^i = given;",
            "int i = ^given;",
            "^T t = other;",
            "^return;",
            "// a ^comment",
            "String s = \"^text\";",
            "Runnable r = new Runnable() { int ^in; public void run() {} };",
            "class ^Local { }",
        ] {
            assert_eq!(in_method(code), "line", "{code}");
        }
    }

    #[test]
    fn test_what_is_not_certain() {
        assert!(in_method("^missing();").starts_with("error: It isn't certain what missing means"));
        assert!(in_method("Gone g = null; g.^go();").starts_with("error: "));
        // The import tells the class, though its source is missing.
        assert_eq!(in_method("^Gone g = null;"), "org.none.Gone");
        assert_eq!(in_method("^Gone.go();"), "org.none.Gone");
        let inherits = "package a; import org.none.*; import org.none.Gone; class A extends Gone { ^Gone g; }";
        copied(inherits).unwrap_err();
        assert_eq!(
            copied(&inherits.replace('^', "").replace("extends ", "extends ^")).unwrap().unwrap(),
            "org.none.Gone"
        );
    }

    #[test]
    fn test_reference_of_declarations() {
        for (source, name) in [
            ("package a; class ^A { }", "a.A"),
            ("class ^A { }", "A"),
            ("package a; class A { enum E { ONE, ^TWO } }", "a.A.E#TWO"),
            ("package a; class A { ^A() { } }", "a.A#A"),
            (
                "package a; class A { A() { } ^A(int[] i, java.util.List<String> l) { } }",
                "a.A#A(int[], java.util.List)",
            ),
            ("package a; record A(int ^i) { }", "a.A#i"),
            ("package a; record A(int i) { int j() { return ^i(); } }", "a.A#i"),
            ("package a; interface A { void ^m(); }", "a.A#m"),
            ("package a; class A { <T> void ^m(T t, Nope n) { } void m() { } }", "a.A#m(T, Nope)"),
            ("package a; import static a.Other.^two; class A { }", "a.Other#two"),
            ("package a; import a.Other.^In; class A { }", "a.Other.In"),
            ("package a; import org.^none.Gone; class A { }", "org.none"),
            ("package a.^b.c; class A { }", "a.b"),
        ] {
            assert_eq!(copied(source).unwrap().as_deref(), Some(name), "{source}");
        }
        copied("package a; import static org.none.Gone.^go; class A { }").unwrap_err();
    }

    #[test]
    fn test_one_name() {
        let name = |class: &str, parameters: &str| {
            Some(FullName { class: class.into(), member: "#m".into(), parameters: parameters.into() })
        };
        assert_eq!(one_name(&[name("A", "(int)")]), Ok(Some("A#m(int)".into())));
        assert_eq!(one_name(&[name("A", "(int)"), name("A", "(long)")]), Ok(Some("A#m".into())));
        assert_eq!(one_name(&[name("A", ""), name("B", "")]), Err(()));
        assert_eq!(one_name(&[name("A", ""), None]), Err(()));
        assert_eq!(one_name(&[None]), Ok(None));
        assert_eq!(one_name(&[]), Err(()));
    }
}
