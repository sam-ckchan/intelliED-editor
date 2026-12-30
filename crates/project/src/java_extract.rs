//! Extracts a Java expression to a variable or a constant, on `java_index`. The expression only moves when that is
//! certain not to change what the code does, and the result is checked by resolving the names around it again.

use std::ops::Range;
use std::sync::Arc;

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
use serde::Deserialize;
use serde::Serialize;
use text::Anchor;
use text::TransactionId;
use tree_sitter::Node;

use crate::Project;
use crate::java_classes::visible_name;
use crate::java_effects::Effects;
use crate::java_effects::EffectsReader;
use crate::java_imports::Edits;
use crate::java_imports::added_import;
use crate::java_imports::apply;
use crate::java_imports::is_after_dot;
use crate::java_imports::with_file;
use crate::java_imports::with_index;
use crate::java_index::File;
use crate::java_index::FileId;
use crate::java_index::Index;
use crate::java_index::Res;
use crate::java_index::Sources;
use crate::java_index::Ty;
use crate::java_index::TypeId;
use crate::java_index::TypeName;
use crate::java_index::child;
use crate::java_index::field;
use crate::java_index::has_mod;
use crate::java_index::has_unknown;
use crate::java_index::is_declared_name;
use crate::java_index::kids;
use crate::java_index::node_at;
use crate::java_index::text;
use crate::java_inline::body_around;
use crate::java_inline::diamond;
use crate::java_inline::is_function;
use crate::java_inline::is_generic_call;
use crate::java_inline::meaning;
use crate::java_inline::member_around;
use crate::java_inline::names_in;
use crate::java_inline::peeled;
use crate::java_libraries::Libraries;
use crate::java_search::JavaQuery;
use crate::java_search::Scope;
use crate::java_search::check_name;
use crate::java_search::scan;
use crate::java_search::with_deep_stack;
use crate::java_search::words;

/// What a selected expression can be asked to become.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JavaExtract {
    pub is_in_method: bool,
    pub may_be_constant: bool,
    /// The same expression is there again in the block, and gives the same as it seems.
    pub is_again_in_block: bool,
    /// The same expression is there again in the class.
    pub is_again_in_class: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractTo {
    pub constant: bool,
    /// Equal expressions are replaced too, where that is certain to be the same.
    pub all: bool,
}

impl Project {
    /// What can be asked for the selection, by a look at the file alone.
    pub fn java_extract_at(&self, buffer: &Entity<Buffer>, range: &Range<Anchor>, cx: &App) -> Task<JavaExtract> {
        let looked_at = self.extract_source(buffer, range, cx);
        cx.background_spawn(async move {
            looked_at.and_then(|(source, range)| extract_at(&source, range)).unwrap_or_default()
        })
    }

    /// The same at once, for a menu that is about to open.
    pub fn java_extract_now(&self, buffer: &Entity<Buffer>, range: &Range<Anchor>, cx: &App) -> JavaExtract {
        let looked_at = self.extract_source(buffer, range, cx);
        looked_at.and_then(|(source, range)| extract_at(&source, range)).unwrap_or_default()
    }

    fn extract_source(
        &self,
        buffer: &Entity<Buffer>,
        range: &Range<Anchor>,
        cx: &App,
    ) -> Option<(String, Range<usize>)> {
        use language::ToOffset as _;
        let snapshot = buffer.read(cx).snapshot();
        let range = range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot);
        // Without a selection there is nothing to parse the file for.
        Some((self.java_source(buffer, cx).filter(|_| !range.is_empty())?, range))
    }

    /// Why the name that was typed at `places`, the declaration first, can't stay.
    pub fn java_name_refusal(buffer: &Entity<Buffer>, places: &[Range<Anchor>], cx: &App) -> Option<String> {
        use language::ToOffset as _;
        let snapshot = buffer.read(cx).snapshot();
        let places = places.iter().map(|place| place.start.to_offset(&snapshot)..place.end.to_offset(&snapshot));
        name_refusal(&snapshot.text(), &places.collect::<Vec<_>>())
    }

    /// Extracts the selected expression. The result is the undo step, and where its new name is, the declaration first.
    pub fn extract_java(
        &self,
        buffer: Entity<Buffer>,
        range: Range<Anchor>,
        to: ExtractTo,
        cx: &Context<Self>,
    ) -> Task<Result<(TransactionId, Vec<Range<Anchor>>)>> {
        use language::ToOffset as _;
        let Some(query) =
            self.java_source(&buffer, cx).and_then(|_| self.java_query(&buffer, range.start, Scope::Project, cx))
        else {
            return Task::ready(Err(anyhow!("Only files of the project can be changed")));
        };
        let version = buffer.read(cx).version();
        let end = range.end.to_offset(&buffer.read(cx).snapshot());
        let planned = cx.background_spawn(async move { plan(&query(), end, to) });
        cx.spawn(async move |_, cx| {
            let Extracted { edits, name, places } = planned.await?;
            buffer.update(cx, |buffer, cx| {
                apply(buffer, &version, edits, cx)?;
                let anchored = |at: usize| buffer.anchor_before(at)..buffer.anchor_after(at + name.len());
                let step = buffer.peek_undo_stack().context("The change can be undone")?.transaction_id();
                Ok((step, places.into_iter().map(anchored).collect()))
            })
        })
    }
}

pub(crate) struct Extracted {
    pub(crate) edits: Edits,
    pub(crate) name: String,
    /// Where the name is in the result, the declaration first.
    pub(crate) places: Vec<usize>,
}

// ---- what is selected

fn extract_at(source: &str, range: Range<usize>) -> Option<JavaExtract> {
    with_index(source, |index, file| {
        let parsed = index.files[file].clone();
        let node = selected(&parsed, range).ok().filter(|node| node.kind() != "null_literal")?;
        // A class, as it seems.
        if matches!(node.kind(), "identifier" | "field_access") && EffectsReader::new(index, file).is_type(node) {
            return None;
        }
        let statement = statement_around(node).ok();
        let class = class_around(node).ok().map(|(body, _)| body);
        let again = |scope: Option<Node>, from: usize| {
            scope.is_some_and(|scope| equal_ones(&parsed, node, scope).iter().any(|other| other.start_byte() >= from))
        };
        Some(JavaExtract {
            is_in_method: statement.is_some() && !is_whole_value(node),
            may_be_constant: class.is_some() && may_be_constant(&parsed, node),
            is_again_in_block: !may_vary(&parsed, node)
                && statement.is_some_and(|(statement, _)| again(statement.parent(), statement.start_byte())),
            is_again_in_class: again(class, 0),
        })
    })
    .ok()?
}

/// The expression with exactly this range, but for spaces and the semicolon after it.
fn selected(file: &File, range: Range<usize>) -> Result<Node<'_>> {
    let chosen = file.text.get(range.clone()).context("The selection can't be read")?;
    let start = range.start + chosen.len() - chosen.trim_start().len();
    let chosen = chosen.trim();
    let chosen = chosen.strip_suffix(';').unwrap_or(chosen).trim_end();
    if chosen.is_empty() {
        bail!("Select an expression first");
    }
    let node = file.node_between(start, start + chosen.len());
    if node.byte_range() != (start..start + chosen.len()) || !is_expression(node) || node.has_error() {
        bail!("The selection isn't a whole expression");
    }
    Ok(node)
}

fn is_expression(node: Node) -> bool {
    let kind = node.kind();
    let is_kind = kind.ends_with("_literal")
        || matches!(
            kind,
            "identifier"
                | "field_access"
                | "method_invocation"
                | "object_creation_expression"
                | "array_creation_expression"
                | "array_access"
                | "binary_expression"
                | "unary_expression"
                | "ternary_expression"
                | "cast_expression"
                | "instanceof_expression"
                | "parenthesized_expression"
                | "lambda_expression"
                | "method_reference"
                | "switch_expression"
                | "true"
                | "false"
                | "text_block"
        );
    let Some(parent) = node.parent().filter(|_| is_kind) else { return false };
    let is = |name: &str| field(parent, name).is_some_and(|it| it.id() == node.id());
    match parent.kind() {
        // The place that is written, not a value.
        "assignment_expression" => is("right"),
        "update_expression" | "string_literal" => false,
        // A switch statement.
        "expression_statement" => kind != "switch_expression",
        _ if kind != "identifier" => kind != "switch_expression" || !matches!(parent.kind(), "block"),
        "lambda_expression" => is("body"),
        "enhanced_for_statement" | "resource" | "variable_declarator" => is("value"),
        "instanceof_expression" => is("left"),
        "method_invocation" => is("object"),
        "element_value_pair" => is("value"),
        "annotation"
        | "marker_annotation"
        | "labeled_statement"
        | "break_statement"
        | "continue_statement"
        | "inferred_parameters"
        | "catch_formal_parameter"
        | "scoped_identifier"
        | "import_declaration"
        | "package_declaration"
        | "type_pattern"
        | "record_pattern_component"
        | "formal_parameter"
        | "switch_label" => false,
        _ => !is_declared_name(node) && !is_after_dot(node),
    }
}

/// `x` in `Type a = x;`, which has a name already.
fn is_whole_value(node: Node) -> bool {
    let is_value = |parent: Node| {
        parent.kind() == "variable_declarator" && field(parent, "value").is_some_and(|it| it.id() == node.id())
    };
    node.parent().is_some_and(is_value)
}

/// The parentheses that belong to an `if`.
fn is_condition(node: Node) -> bool {
    node.kind() == "parenthesized_expression"
        && node.parent().is_some_and(|it| {
            matches!(
                it.kind(),
                "if_statement" | "while_statement" | "do_statement" | "switch_expression" | "synchronized_statement"
            ) && field(it, "body").is_none_or(|body| body.id() != node.id())
        })
}

/// Whether it may give something else each time, as it seems: calls, new objects, and fields that aren't constants.
fn may_vary(file: &File, node: Node) -> bool {
    let is_field = || field(node, "field").is_some_and(|name| !text(file, name).starts_with(char::is_uppercase));
    matches!(
        node.kind(),
        "method_invocation"
            | "object_creation_expression"
            | "array_creation_expression"
            | "array_access"
            | "lambda_expression"
            | "method_reference"
    ) || node.kind() == "field_access" && is_field()
        || kids(node).into_iter().any(|part| may_vary(file, part))
}

/// Why the name at `places`, the declaration first, can't stay there.
fn name_refusal(source: &str, places: &[Range<usize>]) -> Option<String> {
    let declared = places.first()?.clone();
    let name = &source[declared.clone()];
    if let Err(error) = check_name(name) {
        return Some(error.to_string());
    }
    let is_taken = with_index(source, |index, file| {
        let parsed = index.files[file].clone();
        let node = node_at(&parsed, declared.start);
        let is_field = node.parent().and_then(|it| it.parent()).is_some_and(|it| it.kind() == "field_declaration");
        let scope = if is_field { 0..source.len() } else { member_around(node).byte_range() };
        words(source, name).filter(|at| scope.contains(at) && places.iter().all(|place| place.start != *at)).any(|at| {
            let node = node_at(&parsed, at);
            let is_method = node.parent().is_some_and(|it| {
                matches!(it.kind(), "method_invocation" | "method_declaration")
                    && field(it, "name").is_some_and(|it| it.id() == node.id())
            });
            node.kind() == "identifier" && !is_method && !is_after_dot(node)
        })
    });
    is_taken.is_ok_and(|taken| taken).then(|| format!("{name} is used there already"))
}

/// Names of variables start in lower case, those of constants and classes don't.
fn may_be_constant(file: &File, node: Node) -> bool {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if matches!(
            node.kind(),
            "this"
                | "super"
                | "lambda_expression"
                | "method_reference"
                | "update_expression"
                | "assignment_expression"
                | "array_creation_expression"
                | "array_access"
                | "switch_expression"
                | "instanceof_expression"
        ) {
            return false;
        }
        stack.extend(kids(node));
    }
    names_in(node).into_iter().all(|(name, alone)| !alone || text(file, name).starts_with(char::is_uppercase))
}

/// Where a declaration goes so that `node` can use it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    /// Before the statement.
    Block,
    /// The statement is all of a branch or loop and needs braces.
    Body,
    /// `case A -> statement`, which needs braces.
    Rule,
    /// `case A -> value;`, which needs braces and a `yield`.
    Value,
}

/// The statement that `node` is part of.
fn statement_around(node: Node<'_>) -> Result<(Node<'_>, Spot)> {
    let mut child = node;
    while let Some(parent) = child.parent() {
        let is = |name: &str| field(parent, name).is_some_and(|it| it.id() == child.id());
        match parent.kind() {
            "switch_label" => bail!("A case needs a constant"),
            "annotation" | "marker_annotation" => bail!("An annotation needs a constant"),
            "constructor_body" | "block" if child.kind() == "explicit_constructor_invocation" => {
                bail!(
                    "Nothing can be declared before {}(…)",
                    if child.child(0).is_some_and(|it| it.kind() == "super") { "super" } else { "this" }
                )
            }
            "block" | "constructor_body" | "switch_block_statement_group" => return Ok((child, Spot::Block)),
            "switch_rule" => {
                let switch = parent.parent().and_then(|block| block.parent());
                let is_statement = switch.and_then(|switch| switch.parent()).is_some_and(|it| {
                    matches!(
                        it.kind(),
                        "expression_statement" | "block" | "constructor_body" | "switch_block_statement_group"
                    )
                });
                let is_value = child.kind() == "expression_statement" && !is_statement;
                return Ok((child, if is_value { Spot::Value } else { Spot::Rule }));
            }
            "if_statement" if is("alternative") && child.kind() == "if_statement" => {
                bail!("It is in an else if, where nothing can be declared")
            }
            "if_statement" if is("consequence") || is("alternative") => return Ok((child, Spot::Body)),
            "while_statement" | "do_statement" | "for_statement" | "enhanced_for_statement" if is("body") => {
                return Ok((child, Spot::Body));
            }
            "class_body"
            | "interface_body"
            | "enum_body"
            | "enum_body_declarations"
            | "annotation_type_body"
            | "program" => break,
            _ => {}
        }
        child = parent;
    }
    bail!("It isn't in a method")
}

/// The body of the class that a constant for `node` goes into, and the member of it that `node` is in.
fn class_around(node: Node<'_>) -> Result<(Node<'_>, Node<'_>)> {
    let mut child = node;
    while let Some(parent) = child.parent() {
        let is_named = parent
            .parent()
            .is_some_and(|owner| owner.kind() != "object_creation_expression" && owner.kind() != "enum_constant");
        // A class in a method is left for the one around it.
        let is_local = parent.parent().and_then(|owner| owner.parent()).is_some_and(|it| it.kind() == "block");
        match parent.kind() {
            "class_body" | "enum_body_declarations" if is_named && !is_local => return Ok((parent, child)),
            "interface_body" | "annotation_type_body" => bail!("An interface can't have a private constant"),
            "enum_body" if child.kind() == "enum_constant" => {
                bail!("The constants of an enum can't use one that is declared after them")
            }
            _ => {}
        }
        child = parent;
    }
    bail!("It isn't in a class")
}

/// The other expressions in `scope` that are written the same.
fn equal_ones<'t>(file: &File, node: Node, scope: Node<'t>) -> Vec<Node<'t>> {
    let same = |other: Node| text(file, other).split_whitespace().eq(text(file, node).split_whitespace());
    let mut found = Vec::new();
    let mut stack = vec![scope];
    while let Some(other) = stack.pop() {
        if other.kind() == node.kind() && other.id() != node.id() && same(other) {
            if is_expression(other) && !is_whole_value(other) {
                found.push(other);
            }
            continue;
        }
        stack.extend(kids(other));
    }
    found.sort_by_key(|node| node.start_byte());
    found
}

// ---- the plan

/// Works out the edits. Reads files, so not for the main thread.
pub(crate) fn plan(query: &JavaQuery, end: usize, to: ExtractTo) -> Result<Extracted> {
    with_deep_stack(|| {
        let mut scan = scan(query, &HashSet::default());
        let (library, maven) = (query.library.clone(), query.maven.clone());
        scan.sources.library = Arc::new(move |relative| library(relative).or_else(|| maven.source(relative)));
        plan_inner(query, &scan.sources, end, to)
    })
}

pub(crate) fn plan_inner(query: &JavaQuery, sources: &Sources, end: usize, to: ExtractTo) -> Result<Extracted> {
    let path = query.path.to_string_lossy().into_owned();
    let mut index = Index::new(sources);
    index.into_libraries = true;
    let file = index.load(&path, true).context("This file can't be read")?;
    let parsed = index.files[file].clone();
    let mut selection = selected(&parsed, query.offset..end)?;
    let value = peeled(selection);
    if is_condition(selection) {
        selection = value;
    }
    if parsed.has_error() {
        bail!("The file has a syntax error");
    }
    let mut extract = Extract { index: &mut index, sources, file, parsed: &parsed, value, all: to.all };
    extract.check_value()?;
    if to.constant { extract.constant(selection) } else { extract.variable(selection) }
}

/// One change of the text, and where the new name is in it.
struct Change {
    range: Range<usize>,
    text: String,
    name: Option<usize>,
}

struct Extract<'i, 's, 't> {
    index: &'i mut Index<'s>,
    sources: &'s Sources,
    file: FileId,
    parsed: &'t File,
    value: Node<'t>,
    all: bool,
}

/// The type in a declaration, and the classes to import for it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TypeText {
    text: String,
    imports: Vec<String>,
}

impl<'t> Extract<'_, '_, 't> {
    fn text(&self, node: Node) -> &'t str {
        text(self.parsed, node)
    }

    /// The value for a message.
    fn label(&self) -> String {
        let value = self.text(self.value).split_whitespace().collect::<Vec<_>>().join(" ");
        if value.chars().count() > 50 { format!("{}…", value.chars().take(49).collect::<String>()) } else { value }
    }

    fn check_value(&mut self) -> Result<()> {
        let value = self.value;
        if matches!(value.kind(), "null_literal" | "this" | "super") {
            bail!("{} needs no name", self.text(value));
        }
        if matches!(value.kind(), "identifier" | "field_access")
            && EffectsReader::new(self.index, self.file).is_type(value)
        {
            bail!("{} is a class or package", self.text(value));
        }
        if self.index.ty(self.file, value) == Ty::Void {
            bail!("{} has no result", self.label());
        }
        Ok(())
    }

    // ---- a variable

    fn variable(&mut self, selection: Node<'t>) -> Result<Extracted> {
        let value = self.value;
        if is_whole_value(selection) {
            bail!("It is the value of a variable already");
        }
        let (statement, spot) = statement_around(selection)?;
        self.check_moves(statement)?;
        let source = &self.parsed.text;
        let member = member_around(selection);
        let fields: Vec<_> = self.parsed.types.iter().flat_map(|id| &self.index.types[*id].fields).collect();
        let fields: HashSet<_> = fields.into_iter().map(|field| field.name.clone()).collect();
        let name = self.name_for_variable();
        let name = unused_name(&name, |name| !fields.contains(name) && !is_used(self.text(member), name));
        let is_statement = statement.kind() == "expression_statement"
            && kids(statement).first().is_some_and(|it| it.id() == selection.id())
            && spot != Spot::Value;
        let others = if self.all && !is_statement { self.equal_after(statement, spot) } else { Vec::new() };
        if self.all && others.is_empty() {
            bail!("It isn't certain that the equal expressions have the same value. Extract only this one");
        }
        let mut uses = vec![selection];
        uses.extend(others);
        uses.sort_by_key(|node| node.start_byte());

        if is_statement && spot != Spot::Block {
            bail!("It is all of a branch without braces, where nothing can use the variable");
        }

        let mut refusal = anyhow!("The type of {} isn't certain", self.label());
        for ty in self.type_choices(statement) {
            let TypeText { text: ty, imports } = ty;
            let line_start = source[..statement.start_byte()].rfind('\n').map_or(0, |at| at + 1);
            let before = &source[line_start..statement.start_byte()];
            let indent = &before[..before.len() - before.trim_start().len()];
            let mut changes = Vec::new();
            if is_statement {
                let at = value.start_byte();
                // `(foo());`
                changes.push(Change {
                    range: selection.start_byte()..at,
                    text: format!("{ty} {name} = "),
                    name: Some(ty.len() + 1),
                });
                changes.push(Change { range: value.end_byte()..selection.end_byte(), text: String::new(), name: None });
            } else {
                let at = statement.start_byte();
                let inner = if spot == Spot::Block { indent.to_string() } else { format!("{indent}    ") };
                let declaration = format!("{ty} {name} = {};", self.moved_value(&inner));
                let place = Some(ty.len() + 1);
                match spot {
                    Spot::Block => {
                        let is_first = before.trim().is_empty();
                        let gap = if is_first { format!("\n{indent}") } else { " ".into() };
                        changes.push(Change { range: at..at, text: format!("{declaration}{gap}"), name: place });
                    }
                    Spot::Body | Spot::Rule | Spot::Value => {
                        // `if (a)` with the statement on a line of its own.
                        let is_own_line = before.trim().is_empty();
                        let head = source[..at].trim_end();
                        // The line of the `case`, which may go on over several.
                        let owner = statement.parent().filter(|_| spot != Spot::Body);
                        let outer = line_indent(source, owner.map_or(head.len(), |owner| owner.start_byte()));
                        let inner = format!("{outer}    ");
                        let declaration = format!("{ty} {name} = {};", self.moved_value(&inner));
                        let open = format!(" {{\n{inner}");
                        let end = if spot == Spot::Value { "yield " } else { "" };
                        let text = format!("{open}{declaration}\n{inner}{end}");
                        changes.push(Change { range: head.len()..at, text, name: Some(open.len() + ty.len() + 1) });
                        let rest = &source[statement.end_byte()..];
                        let next = rest.trim_start();
                        // `} else` and `} while` go on in the same line.
                        let joins = spot == Spot::Body
                            && (next.starts_with("else") || next.starts_with("while"))
                            && statement.next_sibling().is_some_and(|it| matches!(it.kind(), "else" | "while"));
                        let end = statement.end_byte();
                        let range = if joins { end..end + rest.len() - next.len() } else { end..end };
                        if !is_own_line && !self.text(statement).contains("\"\"\"") {
                            let lines =
                                source[statement.byte_range()].match_indices('\n').map(|(line, _)| at + line + 1);
                            let is_moved = |line: &usize| {
                                !source[*line..].starts_with('\n')
                                    && !uses.iter().any(|it| it.byte_range().contains(line))
                            };
                            changes.extend(lines.filter(is_moved).map(|line| Change {
                                range: line..line,
                                text: "    ".into(),
                                name: None,
                            }));
                        }
                        changes.push(Change {
                            range,
                            text: format!("\n{outer}}}{}", if joins { " " } else { "" }),
                            name: None,
                        });
                    }
                }
                changes.extend(uses.iter().map(|usage| self.replaced(*usage, &name)));
            }
            match self.finish(changes, &imports, &name, if is_statement { &[] } else { &uses }) {
                Ok(extracted) => return Ok(extracted),
                Err(error) => refusal = error,
            }
        }
        Err(refusal)
    }

    /// The value with its lines as far to the right as they were from the line that it starts in.
    fn moved_value(&self, indent: &str) -> String {
        let value = self.text(self.value);
        let own = line_indent(&self.parsed.text, self.value.start_byte());
        if own == indent || !value.contains('\n') || value.contains("\"\"\"") {
            return value.to_string();
        }
        let lines = value.split('\n').enumerate().map(|(number, line)| match line.strip_prefix(&own) {
            Some(rest) if number > 0 => format!("{indent}{rest}"),
            _ => line.to_string(),
        });
        lines.collect::<Vec<_>>().join("\n")
    }

    /// `name` instead of the expression, without parentheses that it doesn't need.
    fn replaced(&self, usage: Node, name: &str) -> Change {
        let mut whole = usage;
        while let Some(parent) = whole.parent().filter(|parent| parent.kind() == "parenthesized_expression") {
            if is_condition(parent) {
                break;
            }
            whole = parent;
        }
        let is_glued = self.parsed.text[..whole.start_byte()].ends_with(|c: char| c.is_alphanumeric());
        let gap = if is_glued { " " } else { "" };
        Change { range: whole.byte_range(), text: format!("{gap}{name}"), name: Some(gap.len()) }
    }

    /// Refuses what would run at another time, or in another order.
    fn check_moves(&mut self, statement: Node<'t>) -> Result<()> {
        let value = self.value;
        let label = self.label();
        for (name, _) in names_in(value) {
            let Res::Sym(found, _) = self.index.resolve(self.file, name.start_byte()) else { continue };
            for (file, at) in found {
                if file != self.file || value.byte_range().contains(&at) {
                    continue;
                }
                if statement.byte_range().contains(&at) && matches!(node_at(self.parsed, at).kind(), "identifier") {
                    bail!("{} is only declared in the same statement", self.text(name));
                }
            }
        }
        let (mut effects, way) = {
            let mut reader = EffectsReader::new(self.index, self.file);
            (reader.effects(value), reader.way_in(statement, value))
        };
        effects.fails |= self.may_meet_null(value);
        let is_function = is_function(value);
        if way.again && (effects.runs || effects.reads || effects.fails || effects.creates && !is_function) {
            bail!("{label} would no longer run each time, or at another time");
        }
        if way.sometimes && (effects.runs || effects.fails) {
            bail!("{label} would also run when it doesn't now");
        }
        if way.caught && (effects.runs || effects.fails) {
            bail!("{label} would run outside of the try");
        }
        let before = way.before;
        if effects.runs && (before.runs || before.reads || before.fails)
            || (effects.reads || effects.fails) && before.runs
        {
            bail!("{label} would run before other code that comes first now");
        }
        for (name, _) in names_in(value) {
            let Res::Sym(found, _) = self.index.resolve(self.file, name.start_byte()) else { continue };
            for (_, at) in found.into_iter().filter(|(file, at)| *file == self.file && !value.byte_range().contains(at))
            {
                let writes = EffectsReader::new(self.index, self.file).writes(at);
                let is_before = |write: &usize| {
                    statement.byte_range().contains(write) && (way.again || *write < value.start_byte())
                };
                if writes.iter().any(is_before) {
                    bail!("{} is changed in the same statement", self.text(name));
                }
            }
        }
        self.check_condition()?;
        self.check_declared()
    }

    /// `while (true)` ends nowhere for the compiler, `while (go)` may.
    fn check_condition(&mut self) -> Result<()> {
        let mut child = self.value;
        while let Some(parent) = child.parent() {
            let is_condition = field(parent, "condition").is_some_and(|it| it.id() == child.id());
            if is_condition && matches!(parent.kind(), "while_statement" | "do_statement" | "for_statement") {
                if !EffectsReader::new(self.index, self.file).effects(self.value).varies {
                    bail!("The loop would not have a constant condition any more");
                }
                return Ok(());
            }
            if !parent.kind().ends_with("_expression") {
                return Ok(());
            }
            child = parent;
        }
        Ok(())
    }

    /// `x instanceof A a` declares a variable for the code after it.
    fn check_declared(&mut self) -> Result<()> {
        let value = self.value;
        let declared: HashSet<usize> = names_in(value)
            .into_iter()
            .map(|(name, _)| name.start_byte())
            .filter(
                |at| matches!(self.index.resolve(self.file, *at), Res::Sym(found, _) if found == [(self.file, *at)]),
            )
            .collect();
        for at in &declared {
            let name = self.text(node_at(self.parsed, *at));
            let member = member_around(value).byte_range();
            let places = words(&self.parsed.text, name)
                .filter(|place| member.contains(place) && !value.byte_range().contains(place));
            for place in places {
                if matches!(self.index.resolve(self.file, place), Res::Sym(found, _) if found.contains(&(self.file, *at)))
                {
                    bail!("It declares {name}, which is used after it");
                }
            }
        }
        Ok(())
    }

    /// Whether running it can end with a `NullPointerException`, other than in the methods that it calls.
    fn may_meet_null(&mut self, value: Node) -> bool {
        let mut stack = vec![value];
        while let Some(node) = stack.pop() {
            if matches!(node.kind(), "lambda_expression" | "class_body") {
                continue;
            }
            let object = match node.kind() {
                "field_access" | "method_invocation" => field(node, "object"),
                "array_access" => return true,
                "method_reference" => kids(node).first().copied(),
                _ => None,
            };
            if let Some(object) = object
                && !matches!(
                    object.kind(),
                    "this" | "super" | "string_literal" | "object_creation_expression" | "class_literal"
                )
                && !EffectsReader::new(self.index, self.file).is_type(object)
            {
                return true;
            }
            let unboxes = match node.kind() {
                "binary_expression" => {
                    !matches!(field(node, "operator").map(|it| it.kind()), Some("==" | "!=" | "+")) || {
                        // Of two objects nothing is unboxed.
                        let operands =
                            ["left", "right"].map(|side| field(node, side).map(|it| self.index.ty(self.file, it)));
                        operands.iter().any(|ty| matches!(ty, Some(Ty::Prim(_))))
                            && self.index.ty(self.file, node) != self.string()
                    }
                }
                "unary_expression" | "ternary_expression" | "cast_expression" | "switch_expression" => true,
                _ => false,
            };
            if unboxes {
                for part in kids(node) {
                    let ty = self.index.ty(self.file, part);
                    if matches!(&ty, Ty::Class(id, _) if self.index.lang_primitive(*id).is_some()) || ty == Ty::Lib {
                        return true;
                    }
                }
            }
            stack.extend(kids(node));
        }
        false
    }

    fn string(&mut self) -> Ty {
        self.index.lang("String")
    }

    /// The equal expressions after the first one in the same block, if nothing can make them differ.
    fn equal_after(&mut self, statement: Node<'t>, spot: Spot) -> Vec<Node<'t>> {
        let value = self.value;
        let effects = EffectsReader::new(self.index, self.file).effects(value);
        if effects.runs || effects.reads || effects.creates || effects.fails {
            return Vec::new();
        }
        let Some(block) = statement.parent().filter(|_| spot == Spot::Block) else { return Vec::new() };
        let region = statement.start_byte()..block.end_byte();
        let others = equal_ones(self.parsed, value, block);
        let others = others.into_iter().filter(|other| region.start <= other.start_byte());
        let others: Vec<_> = others
            .filter(|other| {
                body_around(*other).map(|it| it.id()) == body_around(value).map(|it| it.id())
                    && statement_around(*other).is_ok()
                    && self.means_the_same(*other)
            })
            .collect();
        for (name, _) in names_in(value) {
            let Res::Sym(found, _) = self.index.resolve(self.file, name.start_byte()) else { continue };
            for (_, at) in found.into_iter().filter(|(file, _)| *file == self.file) {
                if EffectsReader::new(self.index, self.file).writes(at).iter().any(|write| region.contains(write)) {
                    return Vec::new();
                }
            }
        }
        others
    }

    fn means_the_same(&mut self, other: Node<'t>) -> bool {
        let value = self.value;
        // `Optional.empty()` is of the type that its place asks for.
        let types = [value, other].map(|it| {
            let (ty, target) = (self.type_of(it), self.index.target(self.file, it));
            (
                self.index.type_label(&ty),
                if self.is_independent(it) { None } else { Some(self.index.type_label(&target)) },
            )
        });
        if types[0] != types[1] {
            return false;
        }
        let (own, others) = (names_in(value), names_in(other));
        own.len() == others.len()
            && own.iter().zip(&others).all(|((a, _), (b, _))| {
                let still = |at: usize| at;
                meaning(self.index, self.file, a.start_byte(), &still)
                    == meaning(self.index, self.file, b.start_byte(), &still)
            })
    }

    // ---- the type

    /// What the declared type may be, the best first. `var` is for new objects, as the project writes it, and for
    /// types that can't be written with certainty.
    fn type_choices(&mut self, place: Node<'t>) -> Vec<TypeText> {
        let value = self.value;
        let var = TypeText { text: "var".into(), imports: Vec::new() };
        let written = |ty: Node| TypeText { text: self.text(ty).into(), imports: Vec::new() };
        if value.kind() == "object_creation_expression" {
            let created = field(value, "type");
            if diamond(value).is_none() {
                return match created.filter(|_| child(value, "class_body").is_some()) {
                    Some(ty) => vec![written(ty)],
                    None => vec![var],
                };
            }
        }
        if value.kind() == "cast_expression" {
            return field(value, "type").map(written).into_iter().collect();
        }
        if is_function(value) {
            let target = self.index.target(self.file, value);
            return self.type_text(&target, place).into_iter().collect();
        }
        let ty = self.type_of(self.value);
        let mut fresh = Index::new(self.sources);
        fresh.into_libraries = true;
        let has_wildcard = matches!(&ty, Ty::Class(_, arguments) if !arguments.is_empty())
            && fresh.load(&self.parsed.path, true).is_none_or(|file| {
                let node = fresh.files[file].clone();
                fresh.ty(file, node.node_between(value.start_byte(), value.end_byte()));
                fresh.wildcards > 0
            });
        let explicit = if has_wildcard { None } else { self.type_text(&ty, place) };
        let mut choices: Vec<_> = explicit.into_iter().collect();
        if self.is_independent(value) {
            choices.push(var);
        }
        choices
    }

    /// The type of the value. A small number that the place takes as a `byte` stays one.
    fn type_of(&mut self, value: Node) -> Ty {
        let ty = self.index.ty(self.file, value);
        let is_cast = value.parent().is_some_and(|it| it.kind() == "cast_expression");
        if matches!(ty, Ty::Prim("int" | "char" | "short"))
            && !is_cast
            && !EffectsReader::new(self.index, self.file).effects(value).varies
        {
            let target = self.index.target(self.file, value);
            if matches!(target, Ty::Prim("byte" | "short" | "char")) {
                return target;
            }
        }
        ty
    }

    /// Whether the type of an expression doesn't depend on where it is.
    fn is_independent(&mut self, value: Node<'t>) -> bool {
        match value.kind() {
            "parenthesized_expression" => kids(value).into_iter().all(|part| self.is_independent(part)),
            "ternary_expression" => ["consequence", "alternative"].iter().all(|name| {
                field(value, name).is_some_and(|part| part.kind() != "null_literal" && self.is_independent(part))
            }),
            "method_invocation" => {
                let name = field(value, "name").map(|name| name.start_byte());
                let is_found = name.is_some_and(|name| matches!(self.index.resolve(self.file, name), Res::Sym(..)));
                is_found && !is_generic_call(self.index, self.file, value)
            }
            "object_creation_expression" => diamond(value).is_none(),
            "lambda_expression" | "method_reference" | "switch_expression" | "null_literal" | "array_initializer" => {
                false
            }
            _ => true,
        }
    }

    /// The type as code at `place` can write it, if all of it is known.
    fn type_text(&mut self, ty: &Ty, place: Node<'t>) -> Option<TypeText> {
        let mut imports = Vec::new();
        let text = self.write_type(ty, place, &mut imports)?;
        imports.sort();
        imports.dedup();
        Some(TypeText { text, imports })
    }

    fn write_type(&mut self, ty: &Ty, place: Node<'t>, imports: &mut Vec<String>) -> Option<String> {
        match ty {
            Ty::Prim(name) => Some(name.to_string()),
            Ty::Array(of) => Some(format!("{}[]", self.write_type(of, place, imports)?)),
            Ty::Var(file, at) if *file == self.file => {
                let name = self.text(node_at(self.parsed, *at));
                let is_seen = matches!(self.index.type_name(self.file, place, name), TypeName::Var(file, found) if (file, found) == (self.file, *at));
                is_seen.then(|| name.to_string())
            }
            Ty::Class(id, arguments) => {
                let name = self.write_class(*id, place, imports)?;
                // A raw type is a warning.
                if arguments.len() != self.index.types[*id].params.len() {
                    return None;
                }
                if arguments.is_empty() {
                    return Some(name);
                }
                let arguments = arguments.iter().map(|ty| match ty {
                    Ty::Prim(_) => None,
                    _ => self.write_type(ty, place, imports),
                });
                Some(format!("{name}<{}>", arguments.collect::<Option<Vec<_>>>()?.join(", ")))
            }
            _ => None,
        }
    }

    fn write_class(&mut self, id: TypeId, place: Node<'t>, imports: &mut Vec<String>) -> Option<String> {
        let ty = self.index.types[id].clone();
        if ty.name.is_empty() {
            return None;
        }
        match self.index.type_name(self.file, place, &ty.name) {
            TypeName::Type(found) if found == id => return Some(ty.name.clone()),
            TypeName::None if ty.outer.is_none() => {
                imports.push(visible_name(self.index, id, &self.parsed.package)?);
                return Some(ty.name.clone());
            }
            _ => {}
        }
        visible_name(self.index, id, &self.parsed.package)?;
        Some(format!("{}.{}", self.write_class(ty.outer?, place, imports)?, ty.name))
    }

    // ---- a constant

    fn constant(&mut self, selection: Node<'t>) -> Result<Extracted> {
        let (body, member) = class_around(selection)?;
        self.check_constant()?;
        let value = self.value;
        let source = &self.parsed.text;
        let ty = self.type_of(self.value);
        let ty = match value.kind() {
            "cast_expression" => {
                field(value, "type").map(|ty| TypeText { text: self.text(ty).into(), imports: Vec::new() })
            }
            _ => self.type_text(&ty, member),
        };
        let TypeText { text: ty, imports } =
            ty.with_context(|| format!("The type of {} isn't certain", self.label()))?;
        let name = unused_name(&self.name_for_constant(), |name| !is_used(source, name));
        let mut uses = vec![selection];
        if self.all {
            let others = equal_ones(self.parsed, value, body);
            // A constant above the new one can't use it.
            let is_static_field = |node: Node| {
                let (_, member) = class_around(node).unwrap_or((node, node));
                member.kind() == "field_declaration" && has_mod(self.parsed, member, "static")
            };
            uses.extend(others.into_iter().filter(|other| {
                !is_static_field(*other)
                    && class_around(*other).is_ok_and(|(found, _)| found.id() == body.id())
                    && self.means_the_same(*other)
            }));
            uses.sort_by_key(|node| node.start_byte());
        }
        let is_plain = matches!(
            ty.as_str(),
            "String" | "boolean" | "byte" | "char" | "short" | "int" | "long" | "float" | "double"
        );
        let is_enum_constructor = body.kind() == "enum_body_declarations"
            && matches!(member.kind(), "constructor_declaration" | "block" | "field_declaration")
            && !has_mod(self.parsed, member, "static");
        let is_in_annotation =
            |usage: &Node| std::iter::successors(Some(*usage), Node::parent).any(|it| it.kind() == "annotation");
        if !is_plain && uses.iter().any(is_in_annotation) {
            bail!("An annotation can't use a constant of the type {ty}");
        }
        if is_enum_constructor && !is_plain {
            bail!("The constants of an enum are made before {} would be", self.label());
        }
        let (next_to, is_before) = self.place_of_constant(body, member, is_plain);
        let indent = line_indent(source, next_to.start_byte());
        let at = if is_before { with_comments(next_to) } else { next_to.end_byte() };
        let head = format!("private static final {ty} ");
        let declaration = format!("{head}{name} = {};", self.moved_value(&indent));
        let change = if is_before {
            // Fields stay together, methods get an empty line.
            let next = kids(body).into_iter().find(|it| it.start_byte() >= at && !it.kind().ends_with("comment"));
            let gap = if next.is_some_and(|it| it.kind() == "field_declaration") { "\n" } else { "\n\n" };
            Change { range: at..at, text: format!("{declaration}{gap}{indent}"), name: Some(head.len()) }
        } else {
            let start = format!("\n{indent}");
            Change { range: at..at, text: format!("{start}{declaration}"), name: Some(start.len() + head.len()) }
        };
        let mut changes = vec![change];
        changes.extend(uses.iter().map(|usage| self.replaced(*usage, &name)));
        self.finish(changes, &imports, &name, &uses)
    }

    /// The member that the constant goes after, or before if `true`. That is after the constants at the top of the
    /// class, or before its first member. A static field only sees what is
    /// above it, and so does code that it calls.
    fn place_of_constant<'n>(&mut self, body: Node<'n>, member: Node<'n>, is_plain: bool) -> (Node<'n>, bool) {
        let members: Vec<_> = kids(body).into_iter().filter(|it| !it.kind().ends_with("comment")).collect();
        let is_static = |it: &Node| {
            it.kind() == "static_initializer" || it.kind() == "field_declaration" && has_mod(self.parsed, *it, "static")
        };
        if is_static(&member) {
            return (member, true);
        }
        let mut leading: Vec<_> =
            members.iter().take_while(|it| it.kind() == "field_declaration" && is_static(it)).copied().collect();
        if !is_plain && let Some(at) = leading.iter().position(|it| self.runs_own_code(*it)) {
            leading.truncate(at);
        }
        let used: Vec<_> = names_in(self.value)
            .into_iter()
            .filter_map(|(name, _)| match self.index.resolve(self.file, name.start_byte()) {
                Res::Sym(found, _) => found.first().filter(|(file, _)| *file == self.file).map(|(_, at)| *at),
                _ => None,
            })
            .collect();
        let is_used =
            |it: &&Node| it.kind() == "field_declaration" && used.iter().any(|at| it.byte_range().contains(at));
        let last = members.iter().filter(is_used).chain(&leading).max_by_key(|it| it.start_byte());
        match last {
            Some(last) => (*last, false),
            None => (*members.first().unwrap_or(&member), true),
        }
    }

    /// Whether the value of a field uses methods or constructors of this file.
    fn runs_own_code(&mut self, declaration: Node) -> bool {
        names_in(declaration).into_iter().any(|(name, _)| {
            let is_class = name.parent().is_some_and(|it| it.kind() == "class_literal");
            let Res::Sym(found, _) = self.index.resolve(self.file, name.start_byte()) else { return false };
            let is_own = |(file, at): &(FileId, usize)| {
                *file == self.file
                    && node_at(self.parsed, *at).parent().is_some_and(|it| it.kind() != "variable_declarator")
            };
            !is_class && found.iter().any(is_own)
        })
    }

    fn check_constant(&mut self) -> Result<()> {
        let label = self.label();
        let value = self.value;
        for (name, alone) in names_in(value) {
            let is_method = name.parent().is_some_and(|it| field(it, "name").is_some_and(|it| it.id() == name.id()));
            if !alone || name.kind() != "identifier" || is_method {
                continue;
            }
            let mut reader = EffectsReader::new(self.index, self.file);
            // `java.time.Day`: neither are parts of a package.
            let owners = std::iter::successors(Some(name), |it| it.parent().filter(|it| it.kind() == "field_access"));
            let is_type = owners.into_iter().any(|it| reader.is_type(it));
            if !is_type && reader.effects(name).varies {
                bail!("{} isn't a constant", self.text(name));
            }
        }
        if matches!(value.kind(), "identifier" | "field_access") {
            bail!("{label} is a constant already");
        }
        let effects = if self.is_known_constant() {
            Effects::default()
        } else {
            EffectsReader::new(self.index, self.file).effects(value)
        };
        if effects.creates {
            bail!("{label} may be changed, and all would share the one object");
        }
        if effects.runs || effects.reads || effects.varies || effects.leaves {
            bail!("It isn't certain that {label} is always the same");
        }
        Ok(())
    }

    /// Objects of the JDK that never change, made of constants, which `java_effects` doesn't tell of.
    fn is_known_constant(&mut self) -> bool {
        let value = self.value;
        let (Some(object), Some(name), Some(arguments)) =
            (field(value, "object"), field(value, "name"), field(value, "arguments"))
        else {
            return false;
        };
        let Res::Sym(found, _) = self.index.resolve(self.file, name.start_byte()) else { return false };
        let is_jdk = |package: &str| {
            found.iter().all(|(file, _)| self.index.files[*file].package == package && !self.index.files[*file].project)
        };
        let is_one = match (self.text(object), self.text(name)) {
            ("Pattern", "compile") => is_jdk("java.util.regex"),
            ("Charset", "forName") => is_jdk("java.nio.charset"),
            ("UUID", "fromString") | ("Locale", "of" | "forLanguageTag") | ("Currency", "getInstance") => {
                is_jdk("java.util")
            }
            _ => false,
        };
        is_one
            && kids(arguments).into_iter().all(|argument| {
                let effects = EffectsReader::new(self.index, self.file).effects(argument);
                !(effects.runs || effects.reads || effects.varies || effects.creates)
            })
    }

    // ---- the name

    fn name_for_variable(&mut self) -> String {
        let value = self.value;
        let ty = self.index.ty(self.file, value);
        let class = match &ty {
            Ty::Class(id, _) => Some(self.index.types[*id].clone()),
            _ => None,
        };
        let own = class.as_ref().filter(|class| self.index.files[class.file].project && !class.name.is_empty());
        let own = own.map(|class| lower_first(&class.name));
        let called = field(value, "name").map(|name| self.text(name));
        let name = match value.kind() {
            "field_access" => field(value, "field").map(|name| self.text(name).to_string()),
            "object_creation_expression" => field(value, "type").map(|ty| {
                let ty = self.text(ty).split('<').next().unwrap_or_default();
                lower_first(ty.rsplit('.').next().unwrap_or_default())
            }),
            "method_invocation" => {
                let property = called
                    .and_then(|name| name.strip_prefix("get"))
                    .filter(|rest| rest.starts_with(char::is_uppercase));
                // `get(0)` and `ofSeconds(2)` tell less than where it goes to and its type.
                let is_telling = |name: &&str| {
                    let word = name.split(char::is_uppercase).next().unwrap_or_default();
                    !matches!(word, "get" | "of" | "from" | "value" | "parse" | "or" | "apply")
                };
                let name = property.map(lower_first).or(own);
                name.or_else(|| called.filter(is_telling).map(str::to_string)).or_else(|| self.name_of_place())
            }
            _ => self.name_of_place().or(own),
        };
        let name = name.map(|name| if name.contains('_') { camel(&name) } else { name });
        let name = name.map(|name| lower_first(&name)).filter(|name| check_name(name).is_ok());
        name.unwrap_or_else(|| match (&ty, class) {
            (Ty::Prim("boolean"), _) => "result".into(),
            (Ty::Prim(_), _) => "number".into(),
            (_, Some(class)) if class.name == "String" => "text".into(),
            (_, Some(class)) if check_name(&lower_first(&class.name)).is_ok() => lower_first(&class.name),
            _ => "value".into(),
        })
    }

    fn name_for_constant(&mut self) -> String {
        let value = self.value;
        let words: Vec<String> = match value.kind() {
            "string_literal" => {
                let content = self.text(value).trim_matches('"');
                let words = content.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
                words.map(str::to_string).collect()
            }
            _ => Vec::new(),
        };
        let from_text = upper(&words.join("_"));
        if (1..=4).contains(&words.len())
            && from_text.starts_with(|c: char| c.is_ascii_uppercase())
            && from_text.len() <= 40
        {
            return from_text;
        }
        let name = self
            .name_of_place()
            .map(|name| upper(&name))
            .filter(|name| name.starts_with(|c: char| c.is_ascii_uppercase()));
        name.unwrap_or_else(|| match self.index.ty(self.file, value) {
            Ty::Class(id, _) if self.index.types[id].name == "String" => "TEXT".into(),
            Ty::Class(id, _) => upper(&self.index.types[id].name),
            _ => "VALUE".into(),
        })
    }

    /// The name of the parameter, variable or field that the expression is given to.
    fn name_of_place(&mut self) -> Option<String> {
        let mut place = self.value;
        while let Some(parent) = place.parent().filter(|parent| parent.kind() == "parenthesized_expression") {
            place = parent;
        }
        let parent = place.parent()?;
        let name = match parent.kind() {
            "variable_declarator" => self.text(field(parent, "name")?),
            "element_value_pair" => self.text(field(parent, "key")?),
            "assignment_expression" => {
                let left = field(parent, "left")?;
                self.text(field(left, "field").unwrap_or(left))
            }
            "argument_list" => {
                let number = kids(parent).iter().position(|it| it.id() == place.id())?;
                let call = parent.parent()?;
                let found = match call.kind() {
                    "method_invocation" => self.index.resolve(self.file, field(call, "name")?.start_byte()),
                    _ => self.index.constructor(self.file, call),
                };
                let Res::Sym(found, _) = found else { return None };
                let (file, at) = *found.first()?;
                let file = self.index.files[file].clone();
                let method = node_at(&file, at).parent()?;
                let parameters = kids(field(method, "parameters")?);
                let parameter = parameters.into_iter().filter(|it| it.kind() == "formal_parameter").nth(number)?;
                let name = text(&file, field(parameter, "name")?).to_string();
                // `a`, `s1`: such names tell nothing.
                return (name.len() > 2).then_some(name);
            }
            _ => return None,
        };
        name.chars().all(|c| c.is_alphanumeric() || c == '_').then(|| name.to_string())
    }

    // ---- the result

    fn finish(
        &mut self,
        mut changes: Vec<Change>,
        imports: &[String],
        name: &str,
        uses: &[Node<'t>],
    ) -> Result<Extracted> {
        let declaration = changes.first().map(|change| change.range.clone());
        changes.extend(self.import_change(imports)?);
        changes.retain(|change| !change.range.is_empty() || !change.text.is_empty());
        changes.sort_by_key(|change| (change.range.start, change.range.end));
        let mut places = Vec::new();
        let (mut added, mut removed) = (0, 0);
        for change in &changes {
            if let Some(name) = change.name {
                let place = change.range.start + added - removed + name;
                // The declaration first, also where it is below.
                places.insert(if Some(&change.range) == declaration.as_ref() { 0 } else { places.len() }, place);
            }
            added += change.text.len();
            removed += change.range.len();
        }
        let edits: Edits = changes.into_iter().map(|change| (change.range, change.text)).collect();
        self.check_result(&edits, name, &places, uses)?;
        Ok(Extracted { edits, name: name.to_string(), places })
    }

    fn import_change(&self, imports: &[String]) -> Result<Option<Change>> {
        if imports.is_empty() {
            return Ok(None);
        }
        let source = &self.parsed.text;
        let mut changed = source.clone();
        for class in imports {
            let (range, text) = with_file(&changed, |file| added_import(file, class))?;
            changed.replace_range(range, &text);
        }
        let start = source.bytes().zip(changed.bytes()).take_while(|(a, b)| a == b).count();
        let start = source[..start.min(source.len())].rfind('\n').map_or(0, |at| at + 1);
        let same_end = source.bytes().rev().zip(changed.bytes().rev()).take_while(|(a, b)| a == b).count();
        let same_end = same_end.min(source.len() - start).min(changed.len() - start);
        let text = changed[start..changed.len() - same_end].to_string();
        Ok(Some(Change { range: start..source.len() - same_end, text, name: None }))
    }

    /// Resolves the names in and around the changed places again and compares what they mean.
    fn check_result(&mut self, edits: &Edits, name: &str, places: &[usize], uses: &[Node<'t>]) -> Result<()> {
        let mut changed = self.parsed.text.clone();
        for (range, text) in edits.iter().rev() {
            changed.replace_range(range.clone(), text);
        }
        let mut sources = Sources {
            project: self.sources.project.clone(),
            unsaved: HashMap::default(),
            dependencies: self.sources.dependencies.clone(),
            library: self.sources.library.clone(),
            archived: Libraries::default(),
            jars: self.sources.jars.clone(),
        };
        sources.unsaved.extend(self.sources.unsaved.iter().map(|(path, text)| (path.clone(), text.clone())));
        sources.unsaved.insert(self.parsed.path.clone(), changed);
        let mut after = Index::new(&sources);
        after.into_libraries = true;
        let file = after.load(&self.parsed.path, true).context("This file can't be read")?;
        let result = after.files[file].clone();
        if result.has_error() {
            bail!("The result could not be compiled");
        }
        let declared = *places.first().context("It has a declaration")?;
        for place in places {
            let found = after.resolve(file, *place);
            if !matches!(&found, Res::Sym(found, _) if *found == [(file, declared)]) {
                bail!("{name} would mean something else in line {}", result.text[..*place].matches('\n').count() + 1);
            }
        }

        let value = self.value;
        let new_value =
            node_at(&result, declared).parent().and_then(|it| field(it, "value")).context("It has a value")?;
        let moved = |at: usize| {
            let before = edits.iter().filter(|(range, _)| range.end <= at);
            before.fold(at, |at, (range, text)| at + text.len() - range.len())
        };
        let own_names = names_in(value);
        let new_names = names_in(new_value);
        let new_of: HashMap<usize, usize> =
            own_names.iter().zip(&new_names).map(|((old, _), (new, _))| (old.start_byte(), new.start_byte())).collect();
        if own_names.len() != new_names.len() {
            bail!("The value would be read in another way");
        }
        let to_new = |at: usize| new_of.get(&at).copied().unwrap_or_else(|| moved(at));
        for (old, new) in &new_of {
            if meaning(self.index, self.file, *old, &to_new) != meaning(&mut after, file, *new, &|at| at) {
                bail!("{} would mean something else", self.text(node_at(self.parsed, *old)));
            }
        }

        let own_ty = self.type_of(self.value);
        if !uses.is_empty() && !is_function(value) {
            let new_ty = after.ty(file, node_at(&result, declared));
            let is_same = self.index.type_label(&own_ty) == after.type_label(&new_ty);
            let is_unknown = has_unknown(&own_ty) || has_unknown(&new_ty) || own_ty == Ty::Lib;
            if !is_same && !is_unknown || is_unknown && !self.is_independent(value) {
                bail!("The type of {} isn't certain", self.label());
            }
        }

        let is_replaced =
            |at: usize| edits.iter().any(|(range, _)| range.contains(&at)) || value.byte_range().contains(&at);
        let mut seen = HashSet::default();
        for usage in uses {
            let member = member_around(*usage);
            if seen.insert(member.id()) {
                for (other, _) in names_in(member) {
                    let at = other.start_byte();
                    if is_replaced(at) {
                        continue;
                    }
                    if meaning(self.index, self.file, at, &to_new) != meaning(&mut after, file, moved(at), &|at| at) {
                        bail!(
                            "{} would mean something else in line {}",
                            self.text(other),
                            other.start_position().row + 1
                        );
                    }
                }
            }
            // The types of what the expression is part of.
            let mut place = *usage;
            while let Some(parent) =
                place.parent().filter(|it| !it.kind().ends_with("_statement") && it.kind() != "block")
            {
                place = parent;
                if !matches!(
                    place.kind(),
                    "method_invocation"
                        | "field_access"
                        | "binary_expression"
                        | "ternary_expression"
                        | "unary_expression"
                ) {
                    continue;
                }
                let end = edits.iter().find(|(range, _)| range.end == place.end_byte() && !range.is_empty());
                let end = end.map_or_else(|| moved(place.end_byte()), |(range, text)| moved(range.start) + text.len());
                let start = edits.iter().find(|(range, _)| range.start == place.start_byte() && !range.is_empty());
                let start = start.map_or_else(
                    || moved(place.start_byte()),
                    |(range, text)| moved(range.start) + text.len() - text.trim_start().len(),
                );
                let now = result.node_between(start, end);
                if now.kind() != place.kind() {
                    bail!("The code would be read in another way in line {}", place.start_position().row + 1);
                }
                let (before, now) = (self.index.ty(self.file, place), after.ty(file, now));
                if self.index.type_label(&before) != after.type_label(&now) {
                    bail!("The place of {} decides about its type", self.label());
                }
            }
        }
        Ok(())
    }
}

// ---- names and lines

fn line_indent(source: &str, at: usize) -> String {
    let start = source[..at].rfind('\n').map_or(0, |at| at + 1);
    let line = &source[start..];
    line[..line.len() - line.trim_start_matches([' ', '\t']).len()].to_string()
}

/// The start of the comments that belong to a member.
fn with_comments(member: Node) -> usize {
    let mut start = member;
    while let Some(comment) = start.prev_sibling().filter(|it| it.kind().ends_with("comment"))
        && comment.end_position().row + 1 >= start.start_position().row
        && comment.prev_sibling().is_none_or(|before| before.end_position().row < comment.start_position().row)
    {
        start = comment;
    }
    start.start_byte()
}

/// Whether something has the name that isn't a method or part of an object.
fn is_used(code: &str, name: &str) -> bool {
    words(code, name).any(|at| {
        let before = code[..at].trim_end();
        let is_part = before.ends_with('.') && !before.ends_with("..") && !before.ends_with("this.");
        !is_part && !code[at + name.len()..].trim_start().starts_with('(')
    })
}

fn unused_name(name: &str, is_free: impl Fn(&str) -> bool) -> String {
    let numbered = (2..).map(|number| format!("{name}{number}"));
    std::iter::once(name.to_string()).chain(numbered).find(|name| is_free(name)).unwrap_or_default()
}

/// `URLParser` to `urlParser`.
fn lower_first(name: &str) -> String {
    let count = name.chars().take_while(|c| c.is_uppercase()).count();
    let lowered = if count > 1 && count < name.chars().count() { count - 1 } else { count.max(1) };
    name.chars().enumerate().map(|(at, c)| if at < lowered { c.to_ascii_lowercase() } else { c }).collect()
}

/// `MAX_SIZE` to `maxSize`.
fn camel(name: &str) -> String {
    let parts = name.split('_').filter(|part| !part.is_empty()).map(str::to_lowercase);
    let parts = parts.enumerate().map(|(number, part)| {
        let mut chars = part.chars();
        let first = chars.next().map(|c| if number > 0 { c.to_ascii_uppercase() } else { c });
        first.into_iter().chain(chars).collect::<String>()
    });
    parts.collect()
}

/// `maxSize` to `MAX_SIZE`.
fn upper(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut found = String::new();
    for (at, c) in chars.iter().enumerate() {
        let before = at.checked_sub(1).map(|at| chars[at]);
        let is_start = c.is_uppercase()
            && before.is_some_and(|before| {
                before.is_lowercase()
                    || before.is_ascii_digit()
                    || before.is_uppercase() && chars.get(at + 1).is_some_and(|next| next.is_lowercase())
            });
        if is_start && !found.ends_with('_') {
            found.push('_');
        }
        found.push(c.to_ascii_uppercase());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_search::read;
    use crate::java_search::tests::project;

    const VARIABLE: ExtractTo = ExtractTo { constant: false, all: false };
    const CONSTANT: ExtractTo = ExtractTo { constant: true, all: false };

    /// The file after the extraction of what is between `^` and `#`, with the new name in `[]`.
    fn changed(source: &str, to: ExtractTo) -> Result<String> {
        let end = source.find('#').unwrap() - 1;
        let source = source.replacen('#', "", 1);
        let (_directory, query) = project(&[("src/main/java/A.java", source.as_str())])?;
        let mut changed = read(&query, &query.path).unwrap();
        let Extracted { edits, name, places } = plan(&query, end, to)?;
        for (range, text) in edits.into_iter().rev() {
            changed.replace_range(range, &text);
        }
        let mut places = places;
        places.sort_unstable();
        for place in places.into_iter().rev() {
            assert!(changed[place..].starts_with(&name));
            changed.replace_range(place..place + name.len(), &format!("[{name}]"));
        }
        Ok(changed)
    }

    const OTHERS: &str = "\nint number; int[] numbers; String text; A next; final String kept = \"\"; static final int MAX = 3;\nstatic A get(int id) { return null; } A getOther() { return null; } void use(Object o) {} void use(Object o, Object p) {} void take(long wait) {} void small(byte b) {} void run(Runnable job) {} Integer boxed() { return 1; } boolean is(Object o) { return true; } List<String> names() { return null; } List<? extends A> some() { return null; }\n";

    fn in_class(members: &str, to: ExtractTo) -> Result<String> {
        let changed = changed(&format!("import java.util.*;\nclass A {{\n{members}\n}}\n"), to)?;
        Ok(changed[changed.find('{').unwrap() + 2..changed.rfind('}').unwrap() - 1].to_string())
    }

    fn body_with(statements: &str, to: ExtractTo) -> Result<String> {
        let changed = in_class(&format!("void m(int id, String s, Object o) {{\n{statements}\n}}{OTHERS}"), to)?;
        let (_, rest) = changed.split_once("{\n").unwrap();
        Ok(rest.split_once("\n}\n").unwrap().0.to_string())
    }

    fn body(statements: &str) -> Result<String> {
        body_with(statements, VARIABLE)
    }

    fn refusal(statements: &str) -> String {
        body(statements).unwrap_err().to_string()
    }

    #[test]
    fn test_selected() {
        let found = |source: &str| {
            let source = format!("class A {{ int f; void m(int a) {{ {source} }} }}");
            let range = source.find('^').unwrap()..source.find('#').unwrap() - 1;
            extract_at(&source.replace(['^', '#'], ""), range).is_some()
        };
        for source in
            ["int b = ^a + 1#;", "int b = ^ a + 1; #", "use(^\"a\"#);", "^use(a);#", "use(^a#);", "^(a)#.b();"]
        {
            assert!(found(source), "{source}");
        }
        for source in [
            "int ^b# = a;",
            "^int# b = a;",
            "int b = a ^+ 1#;",
            "int b = ^a +# 1;",
            "^a# = 1;",
            "^a#++;",
            "^use#(a);",
            "b.^c#();",
            "^b: #while (true) break b;",
            "use(^#a);",
            "use(^null#);",
            "^if (a > 1) use(a);#",
            "use(1 + ^2 * 3#4);",
        ] {
            assert!(!found(source), "{source}");
        }
    }

    #[test]
    fn test_what_is_offered() {
        let found = |source: &str| {
            let range = source.find('^').unwrap()..source.find('#').unwrap() - 1;
            let found = extract_at(&source.replace(['^', '#'], ""), range)?;
            Some((found.is_in_method, found.may_be_constant, found.is_again_in_block))
        };
        assert_eq!(found("class A { void m() { use(^\"a\"#); use(\"a\"); } }"), Some((true, true, true)));
        assert_eq!(found("class A { void m(int a) { use(^a + 1#); } }"), Some((true, false, false)));
        assert_eq!(found("class A { void m(int a) { int b = ^a + 1#; } }"), Some((false, false, false)));
        // Those before it can't use the variable, and fields may have changed.
        let again = |source: &str| found(source).unwrap().2;
        assert!(!again("class A { void m() { use(1 + 1); use(^1 + 1#); } }"));
        assert!(!again("class A { void m(B b) { use(^b.c#); use(b.c); } }"));
        assert!(again("class A { void m(B b) { use(^B.C#); use(B.C); } }"));
        assert_eq!(found("class A { int a = ^1 + 1#; }"), Some((false, true, false)));
        assert_eq!(found("interface A { int a = ^1 + 1#; }"), Some((false, false, false)));
        assert_eq!(found("import a.Bar; class A { void m() { ^Bar#.run(); } }"), None);
    }

    #[test]
    fn test_variable_of_a_call() -> Result<()> {
        assert_eq!(body("  use(^get(id)#);")?, "  A [a] = get(id);\n  use([a]);");
        assert_eq!(body("  use(^getOther()#);")?, "  A [other] = getOther();\n  use([other]);");
        assert_eq!(body("  use(^names()#);")?, "  List<String> [names] = names();\n  use([names]);");
        assert_eq!(body("  use(^java.time.Day.parse(s)#);")?, "  Day [day] = java.time.Day.parse(s);\n  use([day]);");
        assert_eq!(body("  ^get(id)#;")?, "  A [a] = get(id);");
        assert_eq!(body("  ^get(id);#")?, "  A [a] = get(id);");
        assert_eq!(body("  ^get(id)#.use(s);")?, "  A [a] = get(id);\n  [a].use(s);");
        assert_eq!(body("  use(s); use(^get(id)#);")?, "  use(s); A [a] = get(id); use([a]);");
        assert_eq!(body("  if (^is(o)# && id > 1) use(s);")?, "  boolean [is] = is(o);\n  if ([is] && id > 1) use(s);");
        assert_eq!(
            body("  A a = get(1);\n  use(a, ^get(id)#);")?,
            "  A a = get(1);\n  A [a2] = get(id);\n  use(a, [a2]);"
        );
        Ok(())
    }

    #[test]
    fn test_type_of_a_variable() -> Result<()> {
        assert_eq!(body("  use(^new A()#);")?, "  var [a] = new A();\n  use([a]);");
        assert_eq!(body("  use(^id * 2#);")?, "  int [number2] = id * 2;\n  use([number2]);");
        assert_eq!(body("  use(^(long) id#);")?, "  long [number2] = (long) id;\n  use([number2]);");
        assert_eq!(body("  take(^5#);")?, "  int [wait] = 5;\n  take([wait]);");
        assert_eq!(body("  run(^() -> use(s)#);")?, "  Runnable [job] = () -> use(s);\n  run([job]);");
        assert_eq!(body("  use(^some()#);")?, "  var [some] = some();\n  use([some]);");
        assert_eq!(body("  use(^boxed()#);")?, "  Integer [boxed] = boxed();\n  use([boxed]);");
        assert!(refusal("  use(^null#);").contains("needs no name"));
        assert!(refusal("  ^use(s)#;").contains("no result"));
        assert!(refusal("  use(^unknown(id)#);").contains("isn't certain"));
        assert!(refusal("  use(^Math#.abs(id));").contains("class or package"));
        Ok(())
    }

    #[test]
    fn test_the_class_of_a_variable_is_imported() -> Result<()> {
        let source = "class A {\n    void m(B b) {\n        b.use(^b.time()#);\n    }\n}\n\nclass B {\n    java.time.Day time() { return null; }\n    void use(Object o) {}\n}\n";
        let changed = changed(source, VARIABLE)?;
        assert!(changed.starts_with("import java.time.Day;\n\nclass A {"), "{changed}");
        assert!(changed.contains("        Day [time] = b.time();\n        b.use([time]);\n"), "{changed}");
        Ok(())
    }

    #[test]
    fn test_places_that_need_braces() -> Result<()> {
        assert_eq!(
            body("  if (id > 1) use(^get(id)#);\n  else use(s);")?,
            "  if (id > 1) {\n      A [a] = get(id);\n      use([a]);\n  } else use(s);"
        );
        assert_eq!(
            body("  while (id > 1)\n    use(^get(id)#);\n  use(s);")?,
            "  while (id > 1) {\n      A [a] = get(id);\n      use([a]);\n  }\n  use(s);"
        );
        assert_eq!(
            body("  switch (id) {\n    case 1 -> use(^get(id)#);\n    default -> use(s);\n  }")?,
            "  switch (id) {\n    case 1 -> {\n        A [a] = get(id);\n        use([a]);\n    }\n    default -> use(s);\n  }"
        );
        assert_eq!(
            body("  Object x = switch (id) {\n    case 1 -> get(^id + 1#);\n    default -> s;\n  };")?,
            "  Object x = switch (id) {\n    case 1 -> {\n        int [number2] = id + 1;\n        yield get([number2]);\n    }\n    default -> s;\n  };"
        );
        assert_eq!(
            body("  switch (id) {\n    case 1,\n      2 -> use(^get(id)#,\n        s);\n    default -> use(s);\n  }")?,
            "  switch (id) {\n    case 1,\n      2 -> {\n        A [a] = get(id);\n        use([a],\n            s);\n    }\n    default -> use(s);\n  }"
        );
        assert!(refusal("  if (id > 1) use(s); else if (^is(o)#) use(o);").contains("else if"));
        assert!(refusal("  switch (id) { case ^1#: use(s); }").contains("A case needs a constant"));
        Ok(())
    }

    #[test]
    fn test_the_order_of_calls_stays() {
        assert!(refusal("  use(get(1), ^get(id)#);").contains("before other code"));
        assert!(refusal("  use(number, ^get(id)#);").contains("before other code"));
        assert!(refusal("  get(1).use(^get(id)#);").contains("before other code"));
        assert!(refusal("  if (id > 1 && ^is(o)#) use(s);").contains("when it doesn't now"));
        assert!(refusal("  if (next != null && ^next.kept#.isEmpty()) use(s);").contains("when it doesn't now"));
        assert!(refusal("  while (^is(o)#) use(s);").contains("each time"));
        assert!(refusal("  for (int i = 0; ^is(o)#; i++) use(s);").contains("each time"));
        assert!(refusal("  run(() -> use(^get(id)#));").contains("each time"));
        assert!(refusal("  for (int i = 0; ^i < id#; i++) use(s);").contains("only declared in the same"));
        assert!(refusal("  use(id = 2, ^id + 1#);").contains("changed in the same"));
        assert!(refusal("  while (^MAX > 2#) use(s);").contains("constant condition"));
        assert!(refusal("  if (^o instanceof String t#) use(t);").contains("used after it"));
        assert!(refusal("  if (id > 1) ^get(id)#;").contains("without braces"));
        assert!(refusal("  A a = ^get(id)#;").contains("value of a variable already"));
    }

    #[test]
    fn test_a_value_goes_out_of_a_loop_or_lambda() -> Result<()> {
        assert_eq!(body("  run(() -> use(^id + 1#));")?, "  int [number2] = id + 1;\n  run(() -> use([number2]));");
        assert_eq!(
            body("  while (number > ^id * 2#) use(s);")?,
            "  int [number2] = id * 2;\n  while (number > [number2]) use(s);"
        );
        assert_eq!(
            body("  if (^o instanceof String t && is(t)#) use(s);")?,
            "  boolean [result] = o instanceof String t && is(t);\n  if ([result]) use(s);"
        );
        Ok(())
    }

    #[test]
    fn test_parentheses_and_lines() -> Result<()> {
        assert_eq!(body("  use(2 * (^id + 1#));")?, "  int [number2] = id + 1;\n  use(2 * [number2]);");
        assert_eq!(body("  use(2 * ^(id + 1)#);")?, "  int [number2] = id + 1;\n  use(2 * [number2]);");
        assert_eq!(body("  if (^id > 1#) use(s);")?, "  boolean [result] = id > 1;\n  if ([result]) use(s);");
        assert_eq!(body("  if ^(id > 1)# use(s);")?, "  boolean [result] = id > 1;\n  if ([result]) use(s);");
        assert_eq!(body("  use(\n      ^get(\n        id)#);")?, "  A [a] = get(\n    id);\n  use(\n      [a]);");
        Ok(())
    }

    #[test]
    fn test_equal_expressions() -> Result<()> {
        let all = ExtractTo { constant: false, all: true };
        assert_eq!(
            body_with("  use(^id + 1#);\n  if (id > 1) use(id  +  1);", all)?,
            "  int [number2] = id + 1;\n  use([number2]);\n  if (id > 1) use([number2]);"
        );
        // Each call may give something else, and so may a variable that is written.
        body_with("  use(^get(id)#);\n  use(get(id));", all).unwrap_err();
        let error = body_with("  use(^id + 1#);\n  id = 2;\n  use(id + 1);", all).unwrap_err().to_string();
        assert!(error.contains("same value"), "{error}");
        Ok(())
    }

    #[test]
    fn test_constant() -> Result<()> {
        assert_eq!(
            in_class("    void m() {\n        use(^\"not found\"#);\n    }\n    void use(Object o) {}", CONSTANT)?,
            "    private static final String [NOT_FOUND] = \"not found\";\n\n    void m() {\n        use([NOT_FOUND]);\n    }\n    void use(Object o) {}"
        );
        assert_eq!(
            in_class(
                "    static final int MAX = 3;\n    int size;\n\n    void m() {\n        wait(^MAX * 60#);\n    }\n    void wait(int seconds) {}",
                CONSTANT
            )?,
            "    static final int MAX = 3;\n    private static final int [SECONDS] = MAX * 60;\n    int size;\n\n    void m() {\n        wait([SECONDS]);\n    }\n    void wait(int seconds) {}"
        );
        assert_eq!(
            in_class("    // the size\n    static int size = ^60 * 60#;", CONSTANT)?,
            "    private static final int [SIZE] = 60 * 60;\n    // the size\n    static int size = [SIZE];"
        );
        let both = ExtractTo { constant: true, all: true };
        assert_eq!(
            in_class("    String a() { return ^\"x\"#; }\n    String b() { return \"x\"; }", both)?,
            "    private static final String [X] = \"x\";\n\n    String a() { return [X]; }\n    String b() { return [X]; }"
        );
        Ok(())
    }

    #[test]
    fn test_only_constants_become_constants() {
        let refusal = |statements: &str| body_with(statements, CONSTANT).unwrap_err().to_string();
        assert_eq!(refusal("  use(^id + 1#);"), "id isn't a constant");
        assert_eq!(refusal("  use(^number + 1#);"), "number isn't a constant");
        assert_eq!(refusal("  use(^MAX#);"), "MAX is a constant already");
        assert!(refusal("  use(^get(1)#);").contains("always the same"));
        assert!(refusal("  use(^java.time.Day.now()#);").contains("always the same"));
        assert!(refusal("  use(^new int[] {1}#);").contains("may be changed"));
        assert!(refusal("  use(^new A()#);").contains("may be changed"));
        let source = "interface A { int a = ^1 + 1#; }";
        assert!(changed(source, CONSTANT).err().unwrap().to_string().contains("private constant"));
    }

    #[test]
    fn test_places_of_a_constant() -> Result<()> {
        // What `ONE` calls must find the constant made.
        assert_eq!(
            in_class("    static final A ONE = new A();\n\n    Object m() { return ^List.of(\"a\")#; }", CONSTANT)?,
            "    private static final List<String> [LIST] = List.of(\"a\");\n    static final A ONE = new A();\n\n    Object m() { return [LIST]; }"
        );
        assert_eq!(
            in_class("    int m() { return ^MAX + 1#; }\n\n    static final int MAX = 3;", CONSTANT)?,
            "    int m() { return [VALUE]; }\n\n    static final int MAX = 3;\n    private static final int [VALUE] = MAX + 1;"
        );
        assert_eq!(
            in_class(
                "    static final String[] ALL = {\n        \"a\"\n        };\n    static final byte[] B = {(byte) ^0x89#};",
                CONSTANT
            )?,
            "    static final String[] ALL = {\n        \"a\"\n        };\n    private static final int [VALUE] = 0x89;\n    static final byte[] B = {(byte) [VALUE]};"
        );
        assert_eq!(
            in_class(
                "    static final String[] ALL = {\n        \"a\"\n        };\n    int m() { return ^7#; }",
                CONSTANT
            )?,
            "    static final String[] ALL = {\n        \"a\"\n        };\n    private static final int [VALUE] = 7;\n    int m() { return [VALUE]; }"
        );
        let refused = in_class("    @Uses(^A.class#) void m() {}", CONSTANT).err().unwrap().to_string();
        assert!(refused.contains("nnotation") || refused.contains("A.class"), "{refused}");
        Ok(())
    }

    #[test]
    fn test_equal_text_of_another_type() -> Result<()> {
        let both = ExtractTo { constant: true, all: true };
        let source = "    List<String> a() { return ^List.of()#; }\n    List<A> b() { return List.of(); }";
        let changed = in_class(source, both)?;
        assert!(
            changed.ends_with("    List<String> a() { return [LIST]; }\n    List<A> b() { return List.of(); }"),
            "{changed}"
        );
        Ok(())
    }

    #[test]
    fn test_a_typed_name() {
        let source = "class A { int f; void m(int a) { int ~ = 1; use(~, a, b.c); d(); } void n(int e) { } }";
        let refusal = |name: &str| {
            let places =
                source.match_indices('~').enumerate().map(|(number, (at, _))| at + number * name.len() - number);
            let places: Vec<_> = places.map(|at| at..at + name.len()).collect();
            name_refusal(&source.replace('~', name), &places)
        };
        assert_eq!(["c", "d", "e", "f", "other"].map(refusal), [None, None, None, None, None]);
        assert_eq!(refusal("a").unwrap(), "a is used there already");
        assert!(refusal("").is_some() && refusal("1").is_some() && refusal("int").is_some());
    }

    #[test]
    fn test_names() {
        assert_eq!([lower_first("URLParser"), lower_first("Order"), lower_first("ID")], ["urlParser", "order", "id"]);
        assert_eq!([camel("MAX_SIZE"), camel("A")], ["maxSize", "a"]);
        assert_eq!(
            [upper("maxSize"), upper("not_found"), upper("URLParser2")],
            ["MAX_SIZE", "NOT_FOUND", "URL_PARSER2"]
        );
        assert_eq!(["a", "b", "c", "e"].map(|name| is_used("a(b, d.c(), d.e)", name)), [false, true, false, false]);
        assert_eq!(unused_name("a", |name| name != "a" && name != "a2"), "a3");
    }
}
