//! What a name in Java code does there, as far as its syntax tells.

use tree_sitter::Node;

use crate::UsageKind;
use crate::java_index::constructor_call;
use crate::java_index::field;
use crate::java_search::Role;

pub(crate) fn usage_kind(name: Node, role: Role) -> UsageKind {
    match role {
        Role::Method(_) => match name.parent().map(|parent| parent.kind()) {
            Some("method_reference") => UsageKind::Reference,
            Some("element_value_pair") => UsageKind::Write,
            _ => UsageKind::Call,
        },
        Role::Constructor(_) => constructor_kind(name),
        Role::Type => type_kind(name),
        Role::Variable => variable_kind(name),
    }
}

fn is_field(parent: Node, name: &str, node: Node) -> bool {
    field(parent, name).is_some_and(|child| child.id() == node.id())
}

fn constructor_kind(name: Node) -> UsageKind {
    match constructor_call(name).map(|(call, _)| call.kind()) {
        Some("explicit_constructor_invocation") => UsageKind::Call,
        _ => UsageKind::New,
    }
}

/// `x = 1`, `this.x += 1` and `(x)++` write. `x[0] = 1` and `x.y = 1` read `x`.
fn variable_kind(name: Node) -> UsageKind {
    let mut variable = name;
    while let Some(parent) = variable.parent() {
        match parent.kind() {
            "parenthesized_expression" => variable = parent,
            "field_access" if is_field(parent, "field", variable) => variable = parent,
            "assignment_expression" if is_field(parent, "left", variable) => return UsageKind::Write,
            "update_expression" => return UsageKind::Write,
            "ERROR" => return UsageKind::Unknown,
            // A type that is named in an expression: `Name.member`, `Name::new`.
            "method_reference" if constructor_call(variable).is_some() => return UsageKind::New,
            _ => break,
        }
    }
    UsageKind::Read
}

fn type_kind(name: Node) -> UsageKind {
    // `new Name()`, but neither `new List<Name>()` nor `new Name.Inner()`.
    if constructor_call(name).is_some() {
        return UsageKind::New;
    }
    let mut part = name;
    while let Some(parent) = part.parent() {
        match parent.kind() {
            "scoped_type_identifier"
            | "generic_type"
            | "type_arguments"
            | "wildcard"
            | "array_type"
            | "annotated_type"
            | "type_list"
            | "type_bound"
            | "type_parameter"
            | "type_parameters"
            | "catch_type"
            | "superclass"
            | "super_interfaces"
            | "extends_interfaces"
            | "permits"
            | "throws" => part = parent,
            "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "field_declaration"
            | "constant_declaration"
            | "local_variable_declaration"
            | "method_declaration"
            | "constructor_declaration"
            | "compact_constructor_declaration"
            | "annotation_type_element_declaration"
            | "formal_parameter"
            | "spread_parameter"
            | "receiver_parameter"
            | "catch_formal_parameter"
            | "enhanced_for_statement"
            | "resource" => return UsageKind::Declaration,
            "ERROR" => return UsageKind::Unknown,
            _ => break,
        }
    }
    UsageKind::Other
}

/// Whether the declaration of a variable or field, by its name, gives it a value.
pub(crate) fn has_initial_value(declared: Node) -> bool {
    declared.parent().is_some_and(|parent| {
        matches!(parent.kind(), "variable_declarator" | "resource")
            && is_field(parent, "name", declared)
            && field(parent, "value").is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_search::role;
    use crate::java_search::words;

    fn parse(source: &str) -> tree_sitter::Tree {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_java::LANGUAGE.into()).unwrap();
        parser.parse(source, None).unwrap()
    }

    fn name_at(tree: &tree_sitter::Tree, at: usize) -> Node<'_> {
        tree.root_node().named_descendant_for_byte_range(at, at + 1).unwrap()
    }

    /// What `name` is at every place in the statements or members.
    fn kinds(source: &str, name: &str) -> Vec<UsageKind> {
        let tree = parse(source);
        words(source, name)
            .map(|at| {
                let node = name_at(&tree, at);
                let role = if constructor_call(node).is_some() && node.kind() != "identifier" {
                    Role::Constructor(None)
                } else {
                    role(node)
                };
                usage_kind(node, role)
            })
            .collect()
    }

    fn in_method(statements: &str) -> Vec<UsageKind> {
        kinds(&format!("class A {{ void m() {{ {statements} }} }}"), "x")
    }

    use UsageKind::*;

    #[test]
    fn test_writes() {
        for statement in
            ["x = 1;", "x += 1;", "x <<= 1;", "x++;", "--x;", "this.x = 1;", "a.b.x = 1;", "(x)++;", "a[x = 1] = 2;"]
        {
            assert_eq!(in_method(statement), [Write], "{statement}");
        }
        assert_eq!(in_method("x = x + 1;"), [Write, Read]);
        assert_eq!(in_method("a = b = x = 1;"), [Write]);
        assert_eq!(in_method("for (x = 0; x < 9; x++) {}"), [Write, Read, Write]);
        assert_eq!(in_method("run(() -> x = 1);"), [Write]);
    }

    #[test]
    fn test_reads() {
        for statement in [
            "a = x;",
            "a += this.x;",
            "x[0] = 1;",
            "x[0]++;",
            "x.y = 1;",
            "this.x.y++;",
            "x.add(1);",
            "a[x] = 1;",
            "return x;",
            "a = -x;",
            "a = !x;",
            "switch (a) { case x -> {} }",
            "x::run;",
        ] {
            assert_eq!(in_method(statement), [Read], "{statement}");
        }
    }

    #[test]
    fn test_type_in_declarations() {
        for source in [
            "class A extends T {}",
            "class A implements B, T {}",
            "interface A extends T {}",
            "sealed interface A permits T {}",
            "class A<B extends T> {}",
            "record A(T a) {}",
            "class A { T a; }",
            "class A { java.util.List<Map<String, ? extends T[]>> a; }",
            "class A { T a() { return null; } }",
            "class A { void a(T... a) {} }",
            "class A { void a() throws T {} }",
            "class A { <B extends T> void a() {} }",
            "class A { A(@Nullable T a) {} }",
            "class A { void a() { T a = null; } }",
            "class A { void a() { for (T a : b) {} } }",
            "class A { void a() { try {} catch (B | T a) {} } }",
            "class A { void a() { try (T a = b()) {} } }",
            "class A { void a() { b((T a) -> {}); } }",
            "@interface A { T a(); }",
            "interface A { T a = b(); }",
        ] {
            assert_eq!(kinds(source, "T"), [Declaration], "{source}");
        }
    }

    #[test]
    fn test_type_in_code() {
        let kind = |expression: &str| kinds(&format!("class A {{ Object a = {expression}; }}"), "T");
        for created in ["new T()", "new T<>(1)", "new a.T()", "new T() {}", "T::new"] {
            assert_eq!(kind(created), [New], "{created}");
        }
        for other in
            ["(T) b", "b instanceof T", "b instanceof T c", "T.class", "new T[1]", "new List<T>()", "new T.B()"]
        {
            assert_eq!(kind(other), [Other], "{other}");
        }
    }

    #[test]
    fn test_calls() {
        assert_eq!(in_method("x();"), [Call]);
        assert_eq!(in_method("a.b().x(1);"), [Call]);
        assert_eq!(in_method("run(this::x);"), [Reference]);
        assert_eq!(kinds("class A { @B(x = 1) int a; }", "x"), [Write]);
        let kind = |source: &str, name: &str| {
            let tree = parse(source);
            usage_kind(name_at(&tree, source.rfind(name).unwrap()), Role::Constructor(None))
        };
        assert_eq!(kind("class A { A() { this(1); } }", "this"), Call);
        assert_eq!(kind("enum A { B(1); }", "B"), New);
    }

    #[test]
    fn test_code_that_cannot_be_parsed() {
        assert_eq!(kinds("class A { void m() { x ", "x"), [Unknown]);
    }

    #[test]
    fn test_has_initial_value() {
        let initial = |source: &str| has_initial_value(name_at(&parse(source), words(source, "x").next().unwrap()));
        assert!(initial("class A { int x = 1; }"));
        assert!(initial("class A { int a = 1, x[] = {}; }"));
        assert!(initial("class A { void a() { var x = b(); } }"));
        assert!(initial("class A { void a() { try (var x = b()) {} } }"));
        assert!(!initial("class A { int x; }"));
        assert!(!initial("class A { int a = x; }"));
        assert!(!initial("class A { void a(int x) { for (var b : c) {} } }"));
    }
}
