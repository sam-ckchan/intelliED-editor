//! What running a piece of Java code may do and depend on, and what runs between two places. It tells
//! whether an expression means the same somewhere else.

use rustc_hash::FxHashMap as HashMap;
use tree_sitter::Node;

use crate::UsageKind;
use crate::java_index::FileId;
use crate::java_index::Index;
use crate::java_index::Kind;
use crate::java_index::Res;
use crate::java_index::Sure;
use crate::java_index::Ty;
use crate::java_index::TypeId;
use crate::java_index::child;
use crate::java_index::field;
use crate::java_index::has_mod;
use crate::java_index::is_type_node;
use crate::java_index::kids;
use crate::java_index::node_at;
use crate::java_index::text;
use crate::java_search::role;
use crate::java_search::words;
use crate::java_usage_kinds::usage_kind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Effects {
    /// It may do something, or gives another result each time.
    pub(crate) runs: bool,
    /// It depends on something that other code may change.
    pub(crate) reads: bool,
    /// It may throw for some values.
    pub(crate) fails: bool,
    /// It makes an object that can be changed or compared by identity.
    pub(crate) creates: bool,
    /// It isn't made of constants only.
    pub(crate) varies: bool,
    /// It returns, throws or jumps.
    pub(crate) leaves: bool,
}

impl Effects {
    const NONE: Self = Self { runs: false, reads: false, fails: false, creates: false, varies: false, leaves: false };
    const RUNS: Self = Self { runs: true, varies: true, ..Self::NONE };
    const READS: Self = Self { reads: true, varies: true, ..Self::NONE };
    const VARIES: Self = Self { varies: true, ..Self::NONE };

    const fn and(self, other: Self) -> Self {
        Self {
            runs: self.runs || other.runs,
            reads: self.reads || other.reads,
            fails: self.fails || other.fails,
            creates: self.creates || other.creates,
            varies: self.varies || other.varies,
            leaves: self.leaves || other.leaves,
        }
    }
}

/// What is between a declaration and a place where its variable is used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Way {
    pub(crate) before: Effects,
    /// The place isn't always reached.
    pub(crate) sometimes: bool,
    /// The place may be reached several times, or at any later time.
    pub(crate) again: bool,
    /// Exceptions are caught there that weren't at the declaration.
    pub(crate) caught: bool,
    /// Inside of a lambda or a class that the declaration isn't in.
    pub(crate) captured: bool,
}

/// Library methods that give another result each time.
const VARYING: [&str; 4] = ["now", "random", "randomUUID", "systemDefault"];
/// Methods of `is_value` types that don't throw, except for `null`.
const SAFE: [&str; 24] = [
    "compareTo",
    "concat",
    "contains",
    "endsWith",
    "equals",
    "equalsIgnoreCase",
    "hashCode",
    "indexOf",
    "isAfter",
    "isBefore",
    "isBlank",
    "isEmpty",
    "isEqual",
    "isNegative",
    "isZero",
    "length",
    "name",
    "replace",
    "startsWith",
    "strip",
    "toLowerCase",
    "toString",
    "toUpperCase",
    "trim",
];

pub(crate) struct EffectsReader<'i, 's> {
    pub(crate) index: &'i mut Index<'s>,
    pub(crate) file: FileId,
    writes: HashMap<usize, Vec<usize>>,
}

impl<'i, 's> EffectsReader<'i, 's> {
    pub(crate) fn new(index: &'i mut Index<'s>, file: FileId) -> Self {
        Self { index, file, writes: HashMap::default() }
    }

    /// Where the variable or field that is declared at `at` in this file may be written.
    pub(crate) fn writes(&mut self, at: usize) -> Vec<usize> {
        if let Some(writes) = self.writes.get(&at) {
            return writes.clone();
        }
        let file = self.index.files[self.file].clone();
        let name = text(&file, node_at(&file, at));
        let mut writes = Vec::new();
        for place in words(&file.text, name) {
            let node = node_at(&file, place);
            if node.kind() != "identifier"
                || !matches!(usage_kind(node, role(node)), UsageKind::Write | UsageKind::Unknown)
            {
                continue;
            }
            let is_other = matches!(self.index.resolve(self.file, place), Res::Sym(found, sure) if sure != Sure::No && !found.contains(&(self.file, at)));
            if !is_other {
                writes.push(place);
            }
        }
        self.writes.insert(at, writes.clone());
        writes
    }

    pub(crate) fn effects(&mut self, node: Node) -> Effects {
        let file = self.index.files[self.file].clone();
        match node.kind() {
            "this"
            | "super"
            | "class_literal"
            | "class_body"
            | "class_declaration"
            | "record_declaration"
            | "enum_declaration"
            | "interface_declaration"
            | "switch_label" => Effects::NONE,
            "identifier" => self.name(node),
            "field_access" => {
                let (Some(object), Some(name)) = (field(node, "object"), field(node, "field")) else {
                    return Effects::RUNS;
                };
                if name.kind() == "this" || self.is_type(name) {
                    return Effects::NONE;
                }
                let own = self.name(name);
                if self.is_type(object) { own } else { self.effects(object).and(own) }
            }
            "method_invocation" => self.call(node),
            "lambda_expression" => Effects { creates: true, ..Effects::VARIES },
            "method_reference" => {
                let object = kids(node)[0];
                let own = Effects { creates: true, ..Effects::NONE };
                if is_type_node(object.kind()) || self.is_type(object) { own } else { own.and(self.effects(object)) }
            }
            "object_creation_expression" => {
                let parts = self.all(&parts(node));
                match self.index.ty(self.file, node) {
                    _ if child(node, "class_body").is_some() => Effects::RUNS,
                    Ty::Class(id, _) if self.is_value(id) => {
                        parts.and(Effects { fails: parts.varies, ..Effects::NONE })
                    }
                    Ty::Class(id, _) if self.is_only_made(id) => parts.and(Effects { creates: true, ..Effects::NONE }),
                    _ => Effects::RUNS,
                }
            }
            "array_creation_expression" | "array_initializer" => {
                self.all(&parts(node)).and(Effects { creates: true, ..Effects::NONE })
            }
            "array_access" => self.all(&parts(node)).and(Effects { fails: true, ..Effects::READS }),
            "assignment_expression" | "update_expression" => Effects::RUNS,
            "cast_expression" => {
                let is_primitive = field(node, "type")
                    .is_some_and(|ty| matches!(ty.kind(), "integral_type" | "floating_point_type" | "boolean_type"));
                let value = self.all(&parts(node));
                value.and(Effects { fails: !is_primitive && value.varies, ..Effects::NONE })
            }
            "binary_expression" => {
                let parts = parts(node);
                let mut all = self.all(&parts);
                match field(node, "operator").map(|operator| operator.kind()) {
                    Some("/" | "%") => all.fails |= all.varies,
                    // It may call `toString()`.
                    Some("+") => {
                        for part in parts {
                            let ty = self.index.ty(self.file, part);
                            all.reads |= !self.is_value_ty(&ty);
                        }
                    }
                    _ => {}
                }
                all
            }
            "enhanced_for_statement" => {
                let value = field(node, "value").map(|value| self.index.ty(self.file, value));
                let own = if matches!(value, Some(Ty::Array(_))) { Effects::READS } else { Effects::RUNS };
                self.all(&parts(node)).and(own)
            }
            "return_statement" | "break_statement" | "continue_statement" | "yield_statement" => {
                self.all(&parts(node)).and(Effects { leaves: true, ..Effects::NONE })
            }
            "throw_statement" => Effects { leaves: true, ..Effects::RUNS },
            "explicit_constructor_invocation"
            | "synchronized_statement"
            | "try_with_resources_statement"
            | "assert_statement"
            | "template_expression"
            | "ERROR" => Effects::RUNS,
            _ if is_type_node(node.kind()) || file.text[node.byte_range()].is_empty() => Effects::NONE,
            _ => self.all(&parts(node)),
        }
    }

    fn all(&mut self, nodes: &[Node]) -> Effects {
        nodes.iter().fold(Effects::NONE, |all, node| all.and(self.effects(*node)))
    }

    /// Whether the name at the end of an expression is one of a type or package.
    pub(crate) fn is_type(&mut self, node: Node) -> bool {
        let name = if node.kind() == "field_access" { field(node, "field") } else { Some(node) };
        let Some(name) = name.filter(|name| name.kind() == "identifier") else {
            return is_type_node(node.kind()) || node.kind() == "scoped_identifier";
        };
        match self.index.resolve(self.file, name.start_byte()) {
            Res::Sym(found, _) => found.iter().all(|(file, at)| {
                let types = &self.index.files[*file].types;
                types.iter().any(|id| self.index.types[*id].at == *at)
            }),
            // Without its source: by the way names are written.
            Res::Lib | Res::Unknown => {
                let file = self.index.files[self.file].clone();
                let name = text(&file, name);
                name.starts_with(char::is_uppercase) && name.contains(char::is_lowercase)
            }
            Res::Other => false,
        }
    }

    fn name(&mut self, name: Node) -> Effects {
        let (file, at) = match self.index.resolve(self.file, name.start_byte()) {
            Res::Sym(found, sure) if sure != Sure::No && found.len() == 1 => found[0],
            Res::Lib if text(&self.index.files[self.file].clone(), name) == "length" => return Effects::VARIES,
            _ if self.is_type(name) => return Effects::NONE,
            _ => return Effects::READS,
        };
        let types = self.index.files[file].types.clone();
        for id in types {
            let ty = &self.index.types[id];
            if ty.at == at {
                return Effects::NONE;
            }
            let Some(found) = ty.fields.iter().find(|field| field.at == at) else { continue };
            if found.constant {
                return Effects::NONE;
            }
            if found.component {
                return Effects::VARIES;
            }
            let parsed = self.index.files[file].clone();
            let Some(statement) = node_at(&parsed, at).parent().and_then(|declarator| declarator.parent()) else {
                return Effects::READS;
            };
            let is = |modifier| has_mod(&parsed, statement, modifier);
            if statement.kind() == "constant_declaration" || is("static") && is("final") {
                return Effects::NONE;
            }
            // Set once, when the object is made.
            let is_injected = child(statement, "modifiers").is_some_and(|modifiers| {
                kids(modifiers).iter().any(|it| it.kind() == "marker_annotation" && text(&parsed, *it) == "@Inject")
            });
            if is("final") || file == self.file && (is("private") || is_injected) && self.writes(at).is_empty() {
                return Effects::VARIES;
            }
            return Effects::READS;
        }
        // A local variable changes nothing any more when it was last written before.
        let is_set = self.writes(at).iter().all(|write| *write < name.start_byte());
        if is_set { Effects::VARIES } else { Effects::READS }
    }

    fn call(&mut self, node: Node) -> Effects {
        let file = self.index.files[self.file].clone();
        let Some(name) = field(node, "name") else { return Effects::RUNS };
        let object = field(node, "object");
        let arguments = field(node, "arguments").map(kids).unwrap_or_default();
        let mut all = match object {
            Some(object) if !self.is_type(object) => self.effects(object),
            _ => Effects::NONE,
        };
        if arguments.iter().any(|it| matches!(it.kind(), "lambda_expression" | "method_reference")) {
            return Effects::RUNS;
        }
        all = all.and(self.all(&arguments));
        let Res::Sym(found, sure) = self.index.resolve(self.file, name.start_byte()) else { return Effects::RUNS };
        if sure == Sure::No || found.is_empty() {
            return Effects::RUNS;
        }
        let owner = |index: &Index, (file, at): (FileId, usize)| {
            let mut types = index.files[file].types.iter().copied();
            types.find(|id| index.types[*id].methods.iter().any(|method| method.at == at))
        };
        let name = text(&file, name);
        let mut is_collection = true;
        for place in found {
            let Some(id) = owner(self.index, place) else { return Effects::RUNS };
            // What a record gives back is what it was made with.
            if self.index.types[id].fields.iter().any(|field| field.component && field.at == place.1) {
                return all.and(Effects::VARIES);
            }
            let (package, ty) = self.library_type(id);
            let makes_collection = package == "java.util"
                && match ty.as_str() {
                    "List" | "Set" => name == "of",
                    "Map" => matches!(name, "of" | "entry"),
                    "Optional" => matches!(name, "of" | "empty" | "ofNullable"),
                    _ => false,
                };
            is_collection &= makes_collection;
            if !makes_collection && (!self.is_value(id) || VARYING.contains(&name)) {
                return Effects::RUNS;
            }
        }
        if !is_collection {
            let ty = self.index.ty(self.file, node);
            if !self.is_value_ty(&ty) {
                return Effects::RUNS;
            }
            for argument in arguments {
                let ty = self.index.ty(self.file, argument);
                all.reads |= !self.is_value_ty(&ty);
            }
        }
        all.fails |= all.varies && !SAFE.contains(&name);
        all
    }

    /// The package and name of a type that isn't the project's.
    fn library_type(&self, id: TypeId) -> (String, String) {
        let ty = &self.index.types[id];
        let file = &self.index.files[ty.file];
        if file.project { Default::default() } else { (file.package.clone(), ty.name.clone()) }
    }

    /// Whether the objects of a type never change, and its methods only work with them.
    fn is_value(&self, id: TypeId) -> bool {
        let (package, name) = self.library_type(id);
        match package.as_str() {
            "java.lang" => {
                self.index.lang_primitive(id).is_some() || matches!(name.as_str(), "String" | "Math" | "Enum")
            }
            "java.math" => true,
            _ => (package == "java.time" || package.starts_with("java.time.")) && !name.contains("Clock"),
        }
    }

    /// Whether `new` of a class of the project runs no code: no constructor is written, and fields
    /// have no values but literals.
    fn is_only_made(&self, id: TypeId) -> bool {
        let ty = &self.index.types[id];
        let file = &self.index.files[ty.file];
        let Some(declaration) = node_at(file, ty.at).parent().filter(|_| file.project) else { return false };
        let is_plain = |member: &Node| match member.kind() {
            "constructor_declaration" | "compact_constructor_declaration" | "block" => false,
            "field_declaration" if !has_mod(file, *member, "static") => {
                let values = kids(*member).into_iter().filter_map(|declarator| field(declarator, "value"));
                values.into_iter().all(|value| value.kind().ends_with("_literal") || value.child_count() == 0)
            }
            _ => true,
        };
        matches!(ty.kind, Kind::Class | Kind::Record)
            && field(declaration, "superclass").is_none()
            && field(declaration, "body").is_some_and(|body| kids(body).iter().all(is_plain))
    }

    fn is_value_ty(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Prim(_) | Ty::Null => true,
            Ty::Class(id, _) => self.is_value(*id) || self.index.types[*id].kind == Kind::Enum,
            _ => false,
        }
    }

    /// What runs from the end of `declaration`, a statement or a field, until `place` is reached.
    pub(crate) fn way(&mut self, declaration: Node, place: Node) -> Way {
        let file = self.index.files[self.file].clone();
        let mut way = Way::default();
        let block = declaration.parent().map(|parent| parent.id());
        let is_field = declaration.kind() != "local_variable_declaration";
        let is_static = has_mod(&file, declaration, "static") || declaration.kind() == "constant_declaration";
        let mut child = place;
        while let Some(parent) = child.parent() {
            let earlier = parts_before(parent, child);
            if parent.id() == declaration.id() {
                way.before = way.before.and(self.all(&earlier));
                return way;
            }
            if Some(parent.id()) == block {
                let is_same_time = |member: Node| match member.kind() {
                    "field_declaration" | "static_initializer" | "block" | "constant_declaration" => {
                        let member_is_static = has_mod(&file, member, "static")
                            || matches!(member.kind(), "static_initializer" | "constant_declaration");
                        member_is_static == is_static
                    }
                    _ => false,
                };
                let between = earlier.into_iter().filter(|part| part.start_byte() >= declaration.end_byte());
                let between: Vec<_> = between.filter(|part| !is_field || is_same_time(*part)).collect();
                way.before = way.before.and(self.all(&between));
                way.again |= is_field && !is_same_time(child);
                way.sometimes |= way.before.leaves;
                return way;
            }
            self.step(&mut way, parent, child);
            child = parent;
        }
        way
    }

    /// What runs from the start of `statement` until `place` in it is reached.
    pub(crate) fn way_in(&mut self, statement: Node, place: Node) -> Way {
        let mut way = Way::default();
        let mut child = place;
        while child.id() != statement.id()
            && let Some(parent) = child.parent()
        {
            self.step(&mut way, parent, child);
            child = parent;
        }
        way
    }

    /// Adds what `parent` does before `child` to the way.
    fn step(&mut self, way: &mut Way, parent: Node, child: Node) {
        let is = |name: &str| field(parent, name).is_some_and(|part| part.id() == child.id());
        let earlier = parts_before(parent, child);
        match parent.kind() {
            "lambda_expression"
            | "class_body"
            | "enum_body"
            | "interface_body"
            | "enum_body_declarations"
            | "annotation_type_body" => {
                way.again = true;
                way.captured = true;
            }
            "method_declaration" | "constructor_declaration" | "compact_constructor_declaration" => {
                way.again = true;
            }
            "if_statement" | "ternary_expression" => {
                if !is("condition") {
                    let condition = field(parent, "condition").map(|it| self.effects(it));
                    way.before = way.before.and(condition.unwrap_or_default());
                    way.sometimes = true;
                }
            }
            "binary_expression" => {
                way.before = way.before.and(self.all(&earlier));
                let operator = field(parent, "operator").map(|operator| operator.kind());
                way.sometimes |= is("right") && matches!(operator, Some("&&" | "||"));
            }
            "while_statement" | "do_statement" => {
                way.sometimes = true;
                way.again = true;
            }
            "for_statement" => {
                if is("init") {
                    way.before = way.before.and(self.all(&earlier));
                } else {
                    way.sometimes = true;
                    way.again = true;
                }
            }
            "enhanced_for_statement" => {
                if !is("value") {
                    way.sometimes = true;
                    way.again = true;
                }
            }
            "switch_expression" => {
                if !is("condition") {
                    way.before = way.before.and(self.all(&earlier));
                    way.sometimes = true;
                }
            }
            "catch_clause" | "finally_clause" | "synchronized_statement" => {
                way.before = way.before.and(Effects::RUNS);
                way.sometimes = true;
            }
            "try_statement" | "try_with_resources_statement" => {
                way.before = way.before.and(self.all(&earlier));
                way.caught = true;
            }
            "assignment_expression" => {
                let left = field(parent, "left").filter(|left| left.id() != child.id());
                if let Some(left) = left {
                    let is_compound = field(parent, "operator").is_none_or(|operator| operator.kind() != "=");
                    let target = match left.kind() {
                        _ if is_compound => self.effects(left),
                        "identifier" => Effects::NONE,
                        _ => self.all(&parts(left)),
                    };
                    way.before = way.before.and(target);
                }
            }
            "block"
            | "constructor_body"
            | "switch_block"
            | "switch_block_statement_group"
            | "switch_rule"
            | "expression_statement"
            | "labeled_statement"
            | "parenthesized_expression"
            | "argument_list"
            | "variable_declarator"
            | "local_variable_declaration"
            | "field_declaration"
            | "constant_declaration"
            | "return_statement"
            | "throw_statement"
            | "yield_statement"
            | "array_initializer"
            | "array_access"
            | "array_creation_expression"
            | "dimensions_expr"
            | "unary_expression"
            | "cast_expression"
            | "instanceof_expression"
            | "method_invocation"
            | "object_creation_expression"
            | "field_access"
            | "method_reference"
            | "explicit_constructor_invocation" => {
                way.before = way.before.and(self.all(&earlier));
                way.sometimes |= way.before.leaves;
            }
            _ => {
                way.sometimes = true;
                way.again = true;
            }
        }
    }
}

/// The parts of a node that run: no types, modifiers and names of what is declared or called.
fn parts(node: Node<'_>) -> Vec<Node<'_>> {
    if matches!(node.kind(), "break_statement" | "continue_statement") {
        return Vec::new();
    }
    let names = ["name", "field"].map(|name| field(node, name).map(|name| name.id()));
    let is_label = node.kind() == "labeled_statement";
    let parts = kids(node).into_iter().skip(usize::from(is_label));
    parts
        .filter(|part| {
            !is_type_node(part.kind())
                && !names.contains(&Some(part.id()))
                && !matches!(
                    part.kind(),
                    "modifiers"
                        | "type_arguments"
                        | "dimensions"
                        | "method_declaration"
                        | "constructor_declaration"
                        | "catch_formal_parameter"
                )
        })
        .collect()
}

fn parts_before<'t>(parent: Node<'t>, child: Node) -> Vec<Node<'t>> {
    parts(parent).into_iter().filter(|part| part.end_byte() <= child.start_byte()).collect()
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use rustc_hash::FxHashSet as HashSet;

    use super::*;
    use crate::java_search::scan;
    use crate::java_search::tests::project;

    /// The effects of `value` in a method.
    fn effects(value: &str) -> Result<Effects> {
        let source = format!(
            "import java.util.*; enum E {{ ONE }} record R(int part) {{}} class Plain {{ int a = 1; }} class Busy {{ int a = Busy.b(); static int b() {{ return 1; }} }}\nclass A {{ static final int MAX = 1; final int fixed = 1; private int still = 1; private int moving = 1; int open;\nObject m(int id, String s, Object o, R r, int[] array) {{ int set = 1; set = 2; moving = 2; Object ^x = {value}; return x; }} A get() {{ return null; }} }}"
        );
        let (_directory, query) = project(&[("src/main/java/A.java", &source)])?;
        let scan = scan(&query, &HashSet::default());
        let mut index = Index::new(&scan.sources);
        index.into_libraries = true;
        let file = index.load(&query.path.to_string_lossy(), true).unwrap();
        let parsed = index.files[file].clone();
        let value = field(node_at(&parsed, query.offset).parent().unwrap(), "value").unwrap();
        Ok(EffectsReader::new(&mut index, file).effects(value))
    }

    #[test]
    fn test_effects() -> Result<()> {
        for value in ["1", "\"a\" + 1", "MAX * 2", "A.MAX", "E.ONE", "String.class", "id > 1 ? 1 : 2"] {
            let effects = effects(value)?;
            assert_eq!(Effects { varies: false, ..effects }, Effects::NONE, "{value}");
        }
        for value in ["id", "s", "fixed", "still", "set", "r.part()", "s.length()", "array.length", "this"] {
            let effects = effects(value)?;
            assert_eq!(Effects { varies: false, ..effects }, Effects::NONE, "{value}");
        }
        for value in ["moving", "open", "get().open", "s + o", "array[0]"] {
            assert!(effects(value)?.reads, "{value}");
        }
        for value in [
            "get()",
            "new Busy()",
            "new Plain() {}",
            "new R(open++)",
            "open++",
            "o.toString()",
            "java.time.Day.now()",
            "id = 2",
        ] {
            assert!(effects(value)?.runs, "{value}");
        }
        for value in ["1 / id", "(String) o", "java.time.Day.parse(s)"] {
            let effects = effects(value)?;
            assert!(effects.fails && !effects.runs, "{value}");
        }
        assert!(!effects("1 / 2")?.fails);
        for value in ["new int[2]", "new Plain()", "new R(1)", "() -> 1", "E::valueOf"] {
            let effects = effects(value)?;
            assert!(effects.creates && !effects.runs, "{value}");
        }
        Ok(())
    }
}
