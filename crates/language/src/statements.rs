//! Whole statements, members and items by their lines, from the syntax tree: what Move Statement
//! swaps, and the methods to jump between.

use std::ops::Range;

use tree_sitter::Node;
use tree_sitter::Tree;

use crate::Language;
use crate::with_parser;

/// Languages whose statements and members are nodes on lines of their own.
const LANGUAGES: [&str; 10] =
    ["Java", "Rust", "Go", "JavaScript", "TypeScript", "TSX", "JSON", "JSONC", "CSS", "Python"];

/// Parses the text as it is now: a buffer's own tree may be behind when a key is held down.
pub fn parse(language: &Language, text: &str) -> Option<Tree> {
    let grammar = language.grammar().filter(|_| LANGUAGES.contains(&language.name().as_ref()))?;
    with_parser(|parser| {
        parser.set_language(&grammar.ts_language).ok()?;
        parser.parse(text, None)
    })
}

/// Two neighbours that change places: `above` and `below` are line ranges (end exclusive) and
/// `text` is what replaces everything from the first line of one to the last line of the other.
#[derive(Debug, PartialEq, Eq)]
pub struct Swap {
    pub above: Range<usize>,
    pub below: Range<usize>,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MoveStatement {
    Swap(Swap),
    /// The first or last of its block, or a neighbour it can't change places with.
    Stays,
}

/// One statement, member, item or list element with what belongs to it.
#[derive(Clone, Debug)]
struct Unit {
    rows: Range<usize>,
    /// Only neighbours of one kind change places: not a class with an import.
    kind: UnitKind,
    /// Where its code ends (line and column), and the comma that follows there, or the semicolon
    /// after a Java enum's last constant.
    end: (usize, usize),
    separator: Option<char>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnitKind {
    Package,
    Import,
    EnumConstant,
    /// Has its comma inside, which it needs unless it ends with a block or is the last.
    MatchArm,
    Other,
    /// A block's value, `x + 1` without `;`: it has to stay last.
    Fixed,
}

/// Moves the statement on `rows` (end inclusive) past its neighbour above or below. `None` where
/// the tree has nothing to say, so that the plain line should move.
pub fn move_statement(root: Node, text: &str, rows: Range<usize>, down: bool) -> Option<MoveStatement> {
    let lines: Vec<&str> = text.split('\n').collect();
    let line_start = |row: usize| lines[..row].iter().map(|line| line.len() + 1).sum::<usize>();
    let (first, last) = (lines.get(rows.start)?, lines.get(rows.end)?);
    if first.trim().is_empty() || last.trim().is_empty() {
        return None;
    }
    let start = line_start(rows.start) + first.len() - first.trim_start().len();
    let end = line_start(rows.end) + last.trim_end().len();
    let mut container = root.descendant_for_byte_range(start, end)?;
    loop {
        if is_list(container) {
            let units = units(container, &lines);
            let at = |row| units.iter().position(|unit| unit.rows.contains(&row));
            if let (Some(from), Some(to)) = (at(rows.start), at(rows.end)) {
                return Some(swap(&units, from..to + 1, down, &lines));
            }
        }
        container = container.parent()?;
    }
}

fn swap(units: &[Unit], moved: Range<usize>, down: bool, lines: &[&str]) -> MoveStatement {
    let neighbour = if down { Some(moved.end) } else { moved.start.checked_sub(1) };
    let Some(neighbour) = neighbour.and_then(|index| units.get(index)) else {
        return MoveStatement::Stays;
    };
    let units = &units[moved];
    if neighbour.kind == UnitKind::Fixed || units.iter().any(|unit| unit.kind != neighbour.kind) {
        return MoveStatement::Stays;
    }
    let (first, last) = (&units[0], &units[units.len() - 1]);
    let rows = first.rows.start..last.rows.end;
    let (above, below, above_end, below_end) = if down {
        (rows, neighbour.rows.clone(), last, neighbour)
    } else {
        (neighbour.rows.clone(), rows, neighbour, last)
    };
    let (mut above_separator, mut below_separator) = (below_end.separator, above_end.separator);
    if neighbour.kind == UnitKind::MatchArm {
        let (row, column) = below_end.end;
        above_separator = above_end.separator;
        below_separator = below_end.separator.or((!lines[row][..column].ends_with('}')).then_some(','));
    }
    // The separators of list elements stay where they are; the last element may not have one.
    let block = |rows: &Range<usize>, unit: &Unit, separator: Option<char>| -> Vec<String> {
        let mut block: Vec<_> = lines[rows.clone()].iter().map(|line| line.to_string()).collect();
        if unit.separator != separator {
            let (row, column) = unit.end;
            let old = column..column + usize::from(unit.separator.is_some());
            block[row - rows.start].replace_range(old, &separator.map_or(String::new(), String::from));
        }
        block
    };
    let mut text = block(&below, below_end, below_separator);
    text.extend(lines[above.end..below.start].iter().map(|line| line.to_string()));
    text.extend(block(&above, above_end, above_separator));
    MoveStatement::Swap(Swap { above, below, text: text.join("\n") })
}

/// Whether the children of `node` are statements, members or elements that can change places.
fn is_list(node: Node) -> bool {
    node.parent().is_none()
        || matches!(node.kind(), "block" | "statement_list" | "array")
        || node.child(0).is_some_and(|child| child.kind() == "{")
}

fn units(container: Node, lines: &[&str]) -> Vec<Unit> {
    let mut nodes = Vec::new();
    let mut cursor = container.walk();
    for child in container.children(&mut cursor) {
        // Java puts the members after an enum's constants one level down.
        if child.kind() == "enum_body_declarations" {
            nodes.extend(child.children(&mut child.walk()));
        } else {
            nodes.push(child);
        }
    }
    let braces = |node: &Node| matches!(node.kind(), "{" | "}" | "[" | "]");
    let edges: Vec<usize> = if container.parent().is_some() {
        nodes.iter().filter(|node| braces(node)).map(|node| node.start_position().row).collect()
    } else {
        Vec::new()
    };
    let last = nodes.iter().rfind(|node| node.is_named() && !is_comment(node)).copied();

    let mut units: Vec<Unit> = Vec::new();
    // Comments and attributes that belong to the next unit, from this row on.
    let mut attached: Option<Range<usize>> = None;
    for node in nodes {
        if braces(&node) {
            continue;
        }
        let rows = node_rows(node);
        // What starts on the line where the previous unit ends is part of its line: a trailing
        // comment, a separator, a second statement.
        if attached.is_none()
            && let Some(previous) = units.last_mut()
            && rows.start < previous.rows.end
        {
            let is_separator = node.kind() == "," || node.kind() == ";" && previous.kind == UnitKind::EnumConstant;
            if is_separator {
                previous.separator = node.kind().chars().next();
                previous.end = (node.start_position().row, node.start_position().column);
            } else if node.is_named() && !is_comment(&node) {
                previous.end = (node.end_position().row, node.end_position().column);
                previous.separator = None;
            }
            previous.rows.end = previous.rows.end.max(rows.end);
            continue;
        }
        if !node.is_named() {
            continue;
        }
        let leads = attached.take().filter(|attached| attached.end == rows.start || attached.contains(&rows.start));
        let start = leads.map_or(rows.start, |attached| attached.start);
        if is_attribute(node) || is_comment(&node) && belongs_to_next(node) {
            attached = Some(start..rows.end);
            continue;
        }
        // A Rust match arm has its comma inside.
        let comma = node.child(node.child_count().saturating_sub(1)).filter(|child| child.kind() == ",");
        let end = comma.map_or(node.end_position(), |comma| comma.start_position());
        units.push(Unit {
            rows: start..rows.end,
            kind: unit_kind(node, last == Some(node)),
            end: (end.row, end.column),
            separator: comma.map(|_| ','),
        });
    }
    // Nothing moves out of, or past, a line that it shares with the block's own braces.
    units.retain(|unit| !edges.iter().any(|row| unit.rows.contains(row)) && unit.rows.end <= lines.len());
    units
}

/// Lines of a node, without a line break that the grammar counts to it.
fn node_rows(node: Node) -> Range<usize> {
    let (start, end) = (node.start_position(), node.end_position());
    let end_row = if end.column == 0 && end.row > start.row { end.row } else { end.row + 1 };
    start.row..end_row
}

fn is_comment(node: &Node) -> bool {
    node.kind().contains("comment")
}

fn is_attribute(node: Node) -> bool {
    node.kind() == "attribute_item" || node.kind() == "decorator"
}

/// A comment right above a declaration moves with it, one above a statement is a line of its own.
fn belongs_to_next(node: Node) -> bool {
    let mut next = node.next_sibling();
    let mut row = node_rows(node).end;
    while let Some(sibling) = next {
        if node_rows(sibling).start != row {
            return false;
        }
        if !is_comment(&sibling) && !is_attribute(sibling) {
            let kind = sibling.kind();
            let is_local = matches!(kind, "local_variable_declaration" | "let_declaration" | "lexical_declaration");
            return sibling.is_named() && !is_local && !kind.ends_with("statement") && !kind.ends_with("expression");
        }
        row = node_rows(sibling).end;
        next = sibling.next_sibling();
    }
    false
}

fn unit_kind(node: Node, is_last: bool) -> UnitKind {
    match node.kind() {
        "package_declaration" | "package_clause" | "inner_attribute_item" | "shebang" => UnitKind::Package,
        "import_declaration" | "import_statement" => UnitKind::Import,
        "enum_constant" => UnitKind::EnumConstant,
        "match_arm" => UnitKind::MatchArm,
        _ if is_last && is_block_value(node) => UnitKind::Fixed,
        _ => UnitKind::Other,
    }
}

/// Rust: the last expression without `;` is what the block gives, unless nothing takes it.
fn is_block_value(node: Node) -> bool {
    let is_rust = std::iter::successors(Some(node), Node::parent).any(|node| node.kind() == "function_item");
    let Some(block) = node.parent().filter(|parent| is_rust && parent.kind() == "block") else {
        return false;
    };
    let kind = node.kind();
    if kind == "expression_statement" {
        return is_open_branch(node) && gives_value(block);
    }
    !kind.ends_with("_item") && !kind.ends_with("_declaration")
}

/// An `if`, `match` or plain block without `;`, which may be a value.
fn is_open_branch(statement: Node) -> bool {
    statement.child_count() == 1
        && statement.child(0).is_some_and(|child| !matches!(child.kind(), "for_expression" | "while_expression"))
}

fn gives_value(block: Node) -> bool {
    let Some(parent) = block.parent() else {
        return false;
    };
    match parent.kind() {
        "function_item" => parent.child_by_field_name("return_type").is_some(),
        "for_expression" | "while_expression" | "loop_expression" => false,
        "expression_statement" => {
            let mut next = std::iter::successors(parent.next_named_sibling(), Node::next_named_sibling);
            is_open_branch(parent) && next.all(|next| is_comment(&next)) && parent.parent().is_some_and(gives_value)
        }
        "if_expression" | "else_clause" | "match_arm" | "match_block" | "match_expression" | "unsafe_block" => {
            gives_value(parent)
        }
        _ => true,
    }
}

const METHODS: [&str; 13] = [
    "method_declaration",
    "constructor_declaration",
    "compact_constructor_declaration",
    "annotation_type_element_declaration",
    "function_item",
    "function_signature_item",
    "function_declaration",
    "generator_function_declaration",
    "function_definition",
    "method_definition",
    "method_signature",
    "abstract_method_signature",
    "method_elem",
];

/// Where the name of the next (or previous) method or function starts, seen from `offset`.
pub fn neighbouring_method(root: Node, offset: usize, next: bool) -> Option<usize> {
    let mut previous = None;
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        // Nodes come in the order of their start, so the first name after `offset` is the next one.
        if METHODS.contains(&node.kind())
            && let Some(name) = node.child_by_field_name("name")
        {
            let start = name.start_byte();
            if next && start > offset {
                return Some(start);
            }
            if !next && start < offset {
                previous = Some(start);
            }
        }
        let skip = if next { node.end_byte() <= offset } else { node.start_byte() >= offset };
        if !skip && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return previous;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LanguageConfig;
    use crate::LanguageName;

    fn tree(language: tree_sitter::Language, text: &str) -> tree_sitter::Tree {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&language).unwrap();
        parser.parse(text, None).unwrap()
    }

    /// Moves what is on the line containing `caret`, and gives the whole text after it.
    fn moved(language: tree_sitter::Language, text: &str, caret: &str, down: bool) -> Option<String> {
        let row = text.lines().position(|line| line.contains(caret)).unwrap();
        let tree = tree(language, text);
        match move_statement(tree.root_node(), text, row..row, down)? {
            MoveStatement::Stays => Some("stays".into()),
            MoveStatement::Swap(swap) => {
                let lines: Vec<_> = text.split('\n').collect();
                let mut result = lines[..swap.above.start].join("\n");
                if swap.above.start > 0 {
                    result.push('\n');
                }
                result += &swap.text;
                for line in &lines[swap.below.end..] {
                    result.push('\n');
                    result += line;
                }
                Some(result)
            }
        }
    }

    fn java(text: &str, caret: &str, down: bool) -> Option<String> {
        moved(tree_sitter_java::LANGUAGE.into(), text, caret, down)
    }

    fn rust(text: &str, caret: &str, down: bool) -> Option<String> {
        moved(tree_sitter_rust::LANGUAGE.into(), text, caret, down)
    }

    const CLASS: &str = "package a;

import b.C;
import b.D;

/** Doc. */
class A {
    int first;

    /** Says one. */
    @Override
    public int one() {
        int x = 1;
        // about y
        int y = 2; // two
        if (x > y) {
            return x;
        } else {
            y++;
        }

        return y;
    } // end of one

    // two lines
    // about two
    void two(int a,
             int b) {
        one();
    }
}
";

    #[test]
    fn test_java_method_moves_whole_with_its_comments() {
        let expected = CLASS.replace("    /** Says one. */", "@1").replace("    // two lines", "@2");
        let (head, rest) = expected.split_once("@1").unwrap();
        let (one, two) = rest.split_once("@2").unwrap();
        let (one, two) = (one.trim_end(), two.trim_end().trim_end_matches('}').trim_end());
        let expected = format!("{head}    // two lines{two}\n\n    /** Says one. */{one}\n}}\n");
        for caret in ["public int one()", "/** Says one. */", "@Override", "// end of one"] {
            assert_eq!(java(CLASS, caret, true).as_deref(), Some(expected.as_str()), "{caret}");
        }
        // From the second method's signature, on either of its lines, or its comment.
        for caret in ["void two(int a,", "int b) {", "// about two"] {
            assert_eq!(java(CLASS, caret, false).as_deref(), Some(expected.as_str()), "{caret}");
        }
        assert_eq!(java(CLASS, "void two", true).as_deref(), Some("stays"));
    }

    #[test]
    fn test_java_statements_stay_inside_their_block() {
        let swapped = |a: &str, b: &str| CLASS.replace(a, "\0").replace(b, a).replace('\0', b);
        assert_eq!(java(CLASS, "int x = 1;", false).as_deref(), Some("stays"));
        assert_eq!(java(CLASS, "return x;", true).as_deref(), Some("stays"));
        assert_eq!(java(CLASS, "one();", true).as_deref(), Some("stays"));
        assert_eq!(java(CLASS, "int x = 1;", true), Some(swapped("int x = 1;", "// about y")));
        let branch = "if (x > y) {
            return x;
        } else {
            y++;
        }";
        assert_eq!(java(CLASS, "} else {", false), Some(swapped("int y = 2; // two", branch)));
        assert_eq!(java(CLASS, "return y;", false), Some(swapped(branch, "return y;")));
        // A blank line is a plain line.
        assert_eq!(
            java("class A {\n    int a;\n\n    int b;\n}\n", "int b", false).unwrap(),
            "class A {\n    int b;\n\n    int a;\n}\n"
        );
        let tree = tree(tree_sitter_java::LANGUAGE.into(), CLASS);
        assert_eq!(move_statement(tree.root_node(), CLASS, 1..1, true), None);
    }

    #[test]
    fn test_java_imports_and_types_do_not_mix() {
        assert_eq!(java(CLASS, "import b.D", false), Some(CLASS.replace("b.C;\nimport b.D", "b.D;\nimport b.C")));
        assert_eq!(java(CLASS, "import b.D", true).as_deref(), Some("stays"));
        assert_eq!(java(CLASS, "class A", false).as_deref(), Some("stays"));
        let two = "class A {\n}\n\nrecord B(int x) {\n}\n";
        assert_eq!(java(two, "record B", false).unwrap(), "record B(int x) {\n}\n\nclass A {\n}\n");
    }

    #[test]
    fn test_java_enum_constants_keep_their_separators() {
        let text = "enum E {\n    A(1), // one\n    B(2);\n\n    final int n;\n\n    E(int n) {\n    }\n}\n";
        assert_eq!(
            java(text, "A(1)", true).unwrap(),
            text.replace("A(1), // one\n    B(2);", "B(2),\n    A(1); // one")
        );
        assert_eq!(java(text, "B(2)", true).as_deref(), Some("stays"));
        assert_eq!(java(text, "final int n", false).as_deref(), Some("stays"));
    }

    #[test]
    fn test_selection_of_several_statements_moves_together() {
        let text = "class A {\n    int a;\n    int b;\n    int c;\n}\n";
        let tree = tree(tree_sitter_java::LANGUAGE.into(), text);
        let moved = move_statement(tree.root_node(), text, 1..2, true);
        let swap = Swap { above: 1..3, below: 3..4, text: "    int c;\n    int a;\n    int b;".into() };
        assert_eq!(moved, Some(MoveStatement::Swap(swap)));
    }

    #[test]
    fn test_rust_items_statements_and_arms() {
        let text = "use a::b;

/// One.
#[inline]
fn one() -> u32 {
    let a = 1;
    let b = 2;
    a + b
}

impl S {
    fn two(&self) {
        match self.x {
            // zero
            0 => {}
            _ => self.y(),
        }
        self.z();
    }
}

struct S {
    a: u32,
    b: u32
}
";
        let one = "/// One.
#[inline]
fn one() -> u32 {
    let a = 1;
    let b = 2;
    a + b
}";
        let implementation = &text[text.find("impl S").unwrap()..text.find("\n\nstruct S").unwrap()];
        let swapped = text.replace(one, "@").replace(implementation, one).replace('@', implementation);
        for caret in ["fn one()", "#[inline]", "/// One."] {
            assert_eq!(rust(text, caret, true).as_deref(), Some(swapped.as_str()), "{caret}");
        }
        assert_eq!(
            rust(text, "let b = 2", false).unwrap(),
            text.replace("let a = 1;\n    let b = 2;", "let b = 2;\n    let a = 1;")
        );
        // The value of a block stays last.
        assert_eq!(rust(text, "let b = 2", true).as_deref(), Some("stays"));
        assert_eq!(rust(text, "    a + b", false).as_deref(), Some("stays"));
        assert_eq!(
            rust(text, "_ => self.y()", false).unwrap(),
            text.replace(
                "            // zero\n            0 => {}\n            _ => self.y(),",
                "            _ => self.y(),\n            // zero\n            0 => {}"
            )
        );
        assert_eq!(
            rust(text, "    a: u32,", true).unwrap(),
            text.replace("a: u32,\n    b: u32", "b: u32,\n    a: u32")
        );
    }

    #[test]
    fn test_rust_branch_at_the_end_is_a_value_only_where_one_is_taken() {
        let body = "    let a = 1;\n    match a {\n        1 => b(),\n        _ => c(),\n    }\n}\n";
        let moves = |head: &str| rust(&format!("{head}{body}"), "let a", true).unwrap() != "stays";
        assert!(!moves("fn f() -> i32 {\n"));
        assert!(moves("fn f() {\n"));

        let nested = |head: &str, tail: &str| {
            let text = format!("{head}\n    if x {{\n        d();\n        if y {{\n        }}\n    }}\n{tail}}}\n");
            rust(&text, "d();", true).unwrap() != "stays"
        };
        assert!(!nested("fn f() -> i32 {", ""));
        assert!(!nested("fn f() -> i32 {", "    // end\n"));
        assert!(nested("fn f() -> i32 {", "    1\n"));
        assert!(nested("fn f() {", ""));
        assert!(!nested("fn f() {\n let z = {", "    };\n"));

        let text = "fn f() -> i32 {\n    loop {\n        a();\n        if x {\n        }\n    }\n}\n";
        assert_ne!(rust(text, "a();", true).unwrap(), "stays");
        assert_eq!(rust("fn f() -> S {\n    a();\n    S { x: 1 }\n}\n", "a();", true).unwrap(), "stays");
        assert_ne!(rust("fn f() -> i32 {\n    a();\n    return 1;\n}\n", "a();", true).unwrap(), "stays");
        assert_ne!(rust("fn f() {\n    a();\n    fn b() {}\n}\n", "a();", true).unwrap(), "stays");
    }

    #[test]
    fn test_json_elements_keep_their_commas() {
        let text = "{\n  \"a\": \"http://x\",\n  \"b\": [\n    1,\n    2\n  ]\n}\n";
        let json = |caret, down| moved(tree_sitter_json::LANGUAGE.into(), text, caret, down).unwrap();
        assert_eq!(json("\"a\"", true), "{\n  \"b\": [\n    1,\n    2\n  ],\n  \"a\": \"http://x\"\n}\n");
        assert_eq!(json("    2", false), text.replace("1,\n    2", "2,\n    1"));
    }

    #[test]
    fn test_neighbouring_method() {
        let tree = tree(tree_sitter_java::LANGUAGE.into(), CLASS);
        let jump = |from: &str, next| {
            let name = neighbouring_method(tree.root_node(), CLASS.find(from).unwrap(), next);
            name.map(|start| CLASS[start..].split('(').next().unwrap())
        };
        assert_eq!(jump("package", true), Some("one"));
        assert_eq!(jump("int x", true), Some("two"));
        // From inside a method first to its own name.
        assert_eq!(jump("int x", false), Some("one"));
        assert_eq!(jump("two(int a", false), Some("one"));
        assert_eq!(jump("two(int a", true), None);
        assert_eq!(jump("int first", false), None);
    }

    #[test]
    fn test_parse_only_languages_with_statements() {
        let language = |name: &str| {
            let config = LanguageConfig { name: LanguageName::new(name), ..Default::default() };
            Language::new(config, Some(tree_sitter_java::LANGUAGE.into()))
        };
        assert_eq!(parse(&language("Java"), "class A {}").unwrap().root_node().child_count(), 1);
        assert!(parse(&language("Markdown"), "class A {}").is_none());
    }

    #[test]
    fn test_other_languages() {
        let go = "package a\n\n// F.\nfunc F() {\n\ta()\n\tb()\n}\n\nfunc G() {\n}\n";
        let down = moved(tree_sitter_go::LANGUAGE.into(), go, "func F", true).unwrap();
        assert_eq!(down, "package a\n\nfunc G() {\n}\n\n// F.\nfunc F() {\n\ta()\n\tb()\n}\n");
        assert_eq!(
            moved(tree_sitter_go::LANGUAGE.into(), go, "\ta()", true).unwrap(),
            go.replace("a()\n\tb()", "b()\n\ta()")
        );

        let python = "class A:\n    @x\n    def f(self):\n        a()\n        b()\n\n    def g(self):\n        pass\n";
        let down = moved(tree_sitter_python::LANGUAGE.into(), python, "def f", true).unwrap();
        assert_eq!(
            down,
            "class A:\n    def g(self):\n        pass\n\n    @x\n    def f(self):\n        a()\n        b()\n"
        );
        assert_eq!(moved(tree_sitter_python::LANGUAGE.into(), python, "b()", true).unwrap(), "stays");

        let typescript = "class A {\n  x = 1;\n  @I() y: B;\n\n  f(): void {\n    a();\n  }\n}\n";
        let up = moved(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), typescript, "f(): void", false).unwrap();
        assert_eq!(up, "class A {\n  x = 1;\n  f(): void {\n    a();\n  }\n\n  @I() y: B;\n}\n");

        let css = "a {\n  color: red;\n  top: 0;\n}\n\nb {\n}\n";
        let up = moved(tree_sitter_css::LANGUAGE.into(), css, "top", false).unwrap();
        assert_eq!(up, "a {\n  top: 0;\n  color: red;\n}\n\nb {\n}\n");
        assert_eq!(
            moved(tree_sitter_css::LANGUAGE.into(), css, "b {", false).unwrap(),
            "b {\n}\n\na {\n  color: red;\n  top: 0;\n}\n"
        );
    }
}
