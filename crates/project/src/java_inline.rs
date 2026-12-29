//! Inline for Java variables and constants, on `java_index`. The value is only moved when that is
//! certain not to change what the code does. The result is checked by resolving the names around it
//! again as if the change were made: whatever would then mean something else refuses it.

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
use crate::ProjectPath;
use crate::UsageKind;
use crate::java_effects::EffectsReader;
use crate::java_index::File;
use crate::java_index::FileId;
use crate::java_index::Index;
use crate::java_index::Res;
use crate::java_index::Sources;
use crate::java_index::Sure;
use crate::java_index::Ty;
use crate::java_index::Variable;
use crate::java_index::child;
use crate::java_index::field;
use crate::java_index::has_mod;
use crate::java_index::has_unknown;
use crate::java_index::kids;
use crate::java_index::node_at;
use crate::java_index::text;
use crate::java_search::Belongs;
use crate::java_search::JavaQuery;
use crate::java_search::NameAtCaret;
use crate::java_search::Role;
use crate::java_search::Scan;
use crate::java_search::SymbolKind;
use crate::java_search::belongs;
use crate::java_search::name_at;
use crate::java_search::occurrences;
use crate::java_search::read;
use crate::java_search::role;
use crate::java_search::scan;
use crate::java_search::short;
use crate::java_search::with_deep_stack;
use crate::java_search::words;

/// A variable or constant with a value that the caret is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaInline {
    pub name: String,
    pub kind: &'static str,
    /// The caret is at a place where it is used, and there are others.
    pub has_other_uses: bool,
}

type Edits = Vec<(Range<usize>, String)>;

impl Project {
    /// What can be asked to be inlined at `position`, by a look at the file alone.
    pub fn java_inline_at(&self, buffer: &Entity<Buffer>, position: Anchor, cx: &App) -> Task<Option<JavaInline>> {
        let looked_at = self.inline_source(buffer, position, cx);
        cx.background_spawn(async move { looked_at.and_then(|(source, offset)| inline_at(source, offset)) })
    }

    /// The same at once, for a menu that is about to open.
    pub fn java_inline_now(&self, buffer: &Entity<Buffer>, position: Anchor, cx: &App) -> Option<JavaInline> {
        self.inline_source(buffer, position, cx).and_then(|(source, offset)| inline_at(source, offset))
    }

    fn inline_source(&self, buffer: &Entity<Buffer>, position: Anchor, cx: &App) -> Option<(String, usize)> {
        use language::ToOffset as _;
        if !Self::is_java(buffer, cx) {
            return None;
        }
        let buffer = buffer.read(cx);
        let path = self.absolute_path(&ProjectPath::from_file(buffer.file()?.as_ref(), cx), cx)?;
        self.visible_worktrees(cx).find(|worktree| path.starts_with(worktree.read(cx).abs_path()))?;
        Some((buffer.text(), position.to_offset(&buffer.snapshot())))
    }

    /// Replaces the variable or constant at `position` with its value: only there, or everywhere
    /// together with its declaration.
    pub fn inline_java(
        &self,
        buffer: Entity<Buffer>,
        position: Anchor,
        only_here: bool,
        cx: &Context<Self>,
    ) -> Task<Result<()>> {
        let Some(query) = self.java_query(&buffer, position, false, cx) else {
            return Task::ready(Err(anyhow!("Only files of the project can be changed")));
        };
        let version = buffer.read(cx).version();
        let planned = cx.background_spawn(async move { plan(&query(), only_here) });
        cx.spawn(async move |_, cx| {
            let edits = planned.await?;
            buffer.update(cx, |buffer, cx| {
                if buffer.version() != version {
                    bail!("The file was changed meanwhile. Try again");
                }
                buffer.finalize_last_transaction();
                buffer.start_transaction();
                buffer.edit(edits, None, cx);
                buffer.end_transaction(cx);
                buffer.finalize_last_transaction();
                Ok(())
            })
        })
    }
}

/// Reads no other file, so names that may come from one are taken for those of this file.
fn inline_at(source: String, offset: usize) -> Option<JavaInline> {
    const PATH: &str = "/A.java";
    let start = name_at(&source, offset)?;
    let places: Vec<_> = words(&source, &start.name).collect();
    let sources = Sources {
        project: HashMap::default(),
        unsaved: HashMap::from_iter([(PATH.to_string(), source)]),
        dependencies: HashMap::default(),
        library: std::sync::Arc::new(|_| None),
    };
    let found = with_deep_stack(|| {
        let mut index = Index::new(&sources);
        let file = index.load(PATH, true).context("It has a text")?;
        let parsed = index.files[file].clone();
        let mut meaning = |at: usize| {
            let node = node_at(&parsed, at);
            if node.kind() != "identifier" || role(node) != Role::Variable {
                return None;
            }
            match index.resolve(file, at) {
                Res::Sym(found, _) if found.len() == 1 => Some(found[0].1),
                Res::Lib | Res::Unknown if node.parent().is_none_or(|parent| parent.kind() != "field_access") => {
                    let mut declared = places.iter().copied().filter(|at| {
                        let declared = Declared::at(&parsed, *at);
                        let body = declared.filter(|it| it.is_field).and_then(|it| it.statement.parent());
                        body.is_some_and(|body| body.byte_range().contains(&node.start_byte()))
                    });
                    declared.next_back()
                }
                _ => None,
            }
        };
        let Some(at) = meaning(start.range.start) else { return Ok(None) };
        let Some(declared) = Declared::at(&parsed, at).filter(|declared| declared.is_inlined(&parsed)) else {
            return Ok(None);
        };
        let has_other_uses = start.range.start != at
            && places.iter().any(|place| *place != at && *place != start.range.start && meaning(*place) == Some(at));
        Ok(Some(JavaInline { name: start.name.clone(), kind: declared.kind(&parsed), has_other_uses }))
    });
    found.ok().flatten()
}

/// A variable that is declared with a value.
struct Declared<'t> {
    declarator: Node<'t>,
    /// The declaration with its type, modifiers and semicolon.
    statement: Node<'t>,
    ty: Node<'t>,
    value: Node<'t>,
    is_field: bool,
}

impl<'t> Declared<'t> {
    fn at(file: &'t File, at: usize) -> Option<Self> {
        let name = node_at(file, at);
        let declarator = name.parent().filter(|parent| parent.kind() == "variable_declarator")?;
        field(declarator, "name").filter(|declared| declared.id() == name.id())?;
        let statement = declarator.parent()?;
        let is_field = matches!(statement.kind(), "field_declaration" | "constant_declaration");
        if !is_field && statement.kind() != "local_variable_declaration" {
            return None;
        }
        let (ty, value) = (field(statement, "type")?, field(declarator, "value")?);
        Some(Self { declarator, statement, ty, value, is_field })
    }

    fn is_constant(&self, file: &File) -> bool {
        self.statement.kind() == "constant_declaration"
            || self.is_field && has_mod(file, self.statement, "static") && has_mod(file, self.statement, "final")
    }

    fn is_inlined(&self, file: &File) -> bool {
        if self.is_field {
            self.is_constant(file) || has_mod(file, self.statement, "private")
        } else {
            self.statement.parent().is_some_and(|parent| {
                matches!(parent.kind(), "block" | "constructor_body" | "switch_block_statement_group")
            })
        }
    }

    fn kind(&self, file: &File) -> &'static str {
        match self.is_field {
            _ if self.is_constant(file) => "Constant",
            true => "Field",
            false => "Variable",
        }
    }

    /// The declared type, with the brackets of `int a[]`. `None` for `var`.
    fn type_text(&self, file: &File) -> Option<String> {
        let brackets = field(self.declarator, "dimensions").map_or("", |dimensions| text(file, dimensions));
        let ty = text(file, self.ty);
        (ty != "var").then(|| format!("{ty}{brackets}"))
    }
}

// ---- the plan

/// Works out the edits. Reads files, so not for the main thread.
fn plan(query: &JavaQuery, only_here: bool) -> Result<Edits> {
    with_deep_stack(|| {
        let source = read(query, &query.path).context("This file can't be read")?;
        let start = name_at(&source, query.offset).context("There is no variable or constant at the caret")?;
        let scan = scan(query, &HashSet::from_iter([start.name.as_str()]));
        plan_inner(query, &scan, &start, only_here)
    })
}

fn plan_inner(query: &JavaQuery, scan: &Scan, start: &NameAtCaret, only_here: bool) -> Result<Edits> {
    let name = start.name.as_str();
    let path = query.path.to_string_lossy().into_owned();
    let mut index = Index::new(&scan.sources);
    index.into_libraries = true;
    let file = index.load(&path, true).context("This file can't be read")?;
    let parsed = index.files[file].clone();
    let line = |at: usize| parsed.text[..at].matches('\n').count() + 1;

    let at = match index.resolve(file, start.range.start) {
        Res::Sym(found, sure) if sure != Sure::No && found.len() == 1 => found[0],
        Res::Other => bail!("Only variables and constants can be inlined"),
        _ => bail!("It isn't certain what {name} means here"),
    };
    if at.0 != file {
        bail!("{name} is declared in {}. Inline works in the file of the declaration", short(&index.files[at.0].path));
    }
    let at = at.1;
    let declared = Declared::at(&parsed, at).context("Only variables and constants with a value can be inlined")?;
    if !declared.is_inlined(&parsed) {
        if declared.is_field {
            bail!("Only private fields and constants can be inlined, as {name} may be written elsewhere");
        }
        bail!("{name} is declared in a for statement");
    }
    if only_here && start.range.start == at {
        bail!("The caret is at the declaration");
    }

    let is_private = !declared.is_field || has_mod(&parsed, declared.statement, "private");
    let symbol = if declared.is_field { SymbolKind::Field } else { SymbolKind::Local };
    let own_places = HashSet::from_iter([(path.clone(), at)]);
    let mut uses = Vec::new();
    let files = if is_private || only_here { vec![path.clone()] } else { scan.with(name).to_vec() };
    let mut found = occurrences(&query.effort, &scan.sources, &files, &[name], false);
    found.sort_by(|a, b| a.0.cmp(&b.0));
    for (other, found) in found {
        for occurrence in found {
            let is_own = other == path;
            let place = occurrence.range.start;
            match belongs(symbol, &own_places, &[], occurrence.role, &occurrence.meaning) {
                Belongs::No => continue,
                Belongs::Yes if is_own => {}
                Belongs::Maybe if is_own => bail!("It isn't certain what {name} means in line {}", line(place)),
                Belongs::Shared if is_own => bail!("{name} is imported together with others"),
                Belongs::Yes | Belongs::Shared => {
                    bail!("{name} is also used in {}, so its declaration has to stay", short(&other))
                }
                Belongs::Maybe => bail!("{name} may also be used in {}", short(&other)),
            }
            if place == at {
                continue;
            }
            match occurrence.kind {
                UsageKind::Write => bail!("{name} is assigned again in line {}", line(place)),
                UsageKind::Unknown => bail!("The code in line {} can't be read", line(place)),
                _ if occurrence.only_named => bail!("{name} is imported in line {}", line(place)),
                _ => uses.push(place),
            }
        }
    }
    if uses.is_empty() {
        bail!("{name} isn't used");
    }
    uses.sort_unstable();
    if only_here {
        uses.retain(|place| *place == start.range.start);
        uses.first().context("The caret isn't at a place where it is used")?;
    } else {
        let has_annotation = child(declared.statement, "modifiers")
            .is_some_and(|modifiers| kids(modifiers).iter().any(|it| it.kind().contains("annotation")));
        if has_annotation {
            bail!("The declaration of {name} has an annotation");
        }
    }

    let mut inline = Inline { index: &mut index, file, parsed: &parsed, declared: &declared, only_here };
    let uses = uses.into_iter().map(|at| inline.usage(at)).collect::<Result<Vec<_>>>()?;
    inline.check_effects(&uses)?;
    inline.check_names(&uses)?;
    // A cast to the declared type keeps what depends on it, so it is the second try.
    let copies = inline.copies(&uses, false)?;
    let edits = inline.edits(&copies);
    let first = inline.check_result(&scan.sources, &uses, &copies, &edits);
    let Err(error) = first else { return Ok(edits) };
    let Ok(copies) = inline.copies(&uses, true) else { return Err(error) };
    let edits = inline.edits(&copies);
    inline.check_result(&scan.sources, &uses, &copies, &edits)?;
    Ok(edits)
}

/// A place where the variable is used.
struct Use<'t> {
    /// `x`, or all of `this.x` and `Type.x`.
    whole: Node<'t>,
}

/// What a use is replaced with.
struct Copy {
    range: Range<usize>,
    text: String,
    /// Where the value starts in `text`, and what was added in it: at an offset, this many bytes.
    value: usize,
    added: Option<(usize, usize)>,
    /// Where the type of a cast is in `text`.
    ty: Option<usize>,
    is_new_literal: bool,
}

struct Inline<'i, 's, 't> {
    index: &'i mut Index<'s>,
    file: FileId,
    parsed: &'t File,
    declared: &'i Declared<'t>,
    only_here: bool,
}

impl<'t> Inline<'_, '_, 't> {
    fn line(&self, node: Node) -> usize {
        node.start_position().row + 1
    }

    /// The value for a message.
    fn label(&self) -> String {
        let value = text(self.parsed, self.declared.value).split_whitespace().collect::<Vec<_>>().join(" ");
        if value.chars().count() > 50 { format!("{}…", value.chars().take(49).collect::<String>()) } else { value }
    }

    /// The names in the value, with whether each stands alone: not `b` in `a.b`.
    fn names(&self, node: Node<'t>) -> Vec<(Node<'t>, bool)> {
        let mut found = Vec::new();
        let mut stack = vec![node];
        while let Some(node) = stack.pop() {
            if matches!(node.kind(), "identifier" | "type_identifier") {
                let is_part = node.parent().is_some_and(|parent| match parent.kind() {
                    "field_access" => field(parent, "field").is_some_and(|it| it.id() == node.id()),
                    "method_invocation" => {
                        field(parent, "object").is_some()
                            && field(parent, "name").is_some_and(|it| it.id() == node.id())
                    }
                    "method_reference" | "scoped_type_identifier" | "scoped_identifier" => {
                        kids(parent).first().is_some_and(|first| first.id() != node.id())
                    }
                    _ => false,
                });
                found.push((node, !is_part));
            }
            stack.extend(kids(node));
        }
        found.sort_by_key(|(node, _)| node.start_byte());
        found
    }

    fn usage(&mut self, at: usize) -> Result<Use<'t>> {
        let node = node_at(self.parsed, at);
        let Some(access) = node.parent().filter(|parent| {
            parent.kind() == "field_access" && field(*parent, "field").is_some_and(|name| name.id() == node.id())
        }) else {
            return Ok(Use { whole: node });
        };
        let object = field(access, "object").context("It has an object")?;
        let is_this = object.kind() == "this"
            || object.kind() == "field_access" && field(object, "field").is_some_and(|it| it.kind() == "this");
        let mut reader = EffectsReader::new(self.index, self.file);
        if !is_this && !reader.is_type(object) {
            let effects = reader.effects(object);
            if effects.runs || effects.fails {
                bail!("{} in line {} would not run any more", text(self.parsed, object), self.line(object));
            }
            if self.uses_this() {
                bail!("The value belongs to another object in line {}", self.line(object));
            }
        }
        Ok(Use { whole: access })
    }

    /// Whether the value is one of an object, not the same for all.
    fn uses_this(&mut self) -> bool {
        let mut stack = vec![self.declared.value];
        while let Some(node) = stack.pop() {
            if matches!(node.kind(), "this" | "super") {
                return true;
            }
            stack.extend(kids(node));
        }
        let names = self.names(self.declared.value);
        names.into_iter().filter(|(_, alone)| *alone).any(|(name, _)| {
            let Res::Sym(found, _) = self.index.resolve(self.file, name.start_byte()) else {
                return name.kind() == "identifier" && !EffectsReader::new(self.index, self.file).is_type(name);
            };
            found.iter().any(|(file, at)| {
                let types = &self.index.files[*file].types;
                types.iter().any(|id| {
                    let ty = &self.index.types[*id];
                    let declaration = |at| {
                        let parent = node_at(&self.index.files[*file], at).parent()?;
                        if parent.kind() == "variable_declarator" { parent.parent() } else { Some(parent) }
                    };
                    let is_static = |at| {
                        declaration(at).is_some_and(|it| {
                            it.kind() == "constant_declaration" || has_mod(&self.index.files[*file], it, "static")
                        })
                    };
                    ty.fields.iter().any(|field| field.at == *at && !field.constant && !is_static(*at))
                        || ty.methods.iter().any(|method| method.at == *at && !method.is_static && !method.ctor)
                })
            })
        })
    }

    // ---- what the code does

    fn check_effects(&mut self, uses: &[Use]) -> Result<()> {
        let label = self.label();
        let declared = self.declared;
        let (mut effects, ways) = {
            let mut reader = EffectsReader::new(self.index, self.file);
            let effects = reader.effects(declared.value);
            let ways: Vec<_> = uses.iter().map(|usage| reader.way(declared.statement, usage.whole)).collect();
            (effects, ways)
        };
        let is_function = is_function(peeled(declared.value));
        if effects.creates && uses.iter().all(|usage| is_only_read(usage.whole)) {
            effects.creates = false;
        }
        let times = uses.len() + usize::from(self.only_here);
        if times > 1 && effects.runs {
            bail!("{label} would run {times} times");
        }
        if times > 1 && effects.creates {
            bail!("Each place would get an object of its own from {label}");
        }
        if kids(declared.statement).iter().filter(|it| it.kind() == "variable_declarator").count() > 1
            && (effects.runs || effects.fails)
        {
            bail!("{label} is declared together with others");
        }
        for (number, (usage, way)) in uses.iter().zip(&ways).enumerate() {
            let line = self.line(usage.whole);
            // It has thrown already, if it does.
            let fails = effects.fails && number == 0 && !self.only_here;
            let creates = effects.creates && !is_function;
            if way.again && (effects.runs || effects.reads || creates || fails) {
                bail!("{label} would run later or several times in line {line}");
            }
            if way.sometimes && (effects.runs || fails) {
                bail!("{label} would not always run in line {line}");
            }
            if way.caught && (effects.runs || fails) {
                bail!("{label} would run in the try statement around line {line}");
            }
            let depends = effects.runs || effects.reads || fails;
            if depends && way.before.runs || effects.runs && (way.before.reads || way.before.fails) {
                bail!("{label} would run after other code that may matter, in line {line}");
            }
        }
        if ways.iter().any(|way| way.captured) {
            self.check_captured()?;
        }
        Ok(())
    }

    /// Lambdas and inner classes only see variables that are never written again.
    fn check_captured(&mut self) -> Result<()> {
        for (name, _) in self.names(self.declared.value) {
            let Res::Sym(found, _) = self.index.resolve(self.file, name.start_byte()) else { continue };
            for (file, at) in found {
                let is_local = file == self.file
                    && matches!(self.index.variable(self.file, name, text(self.parsed, name)), Variable::Local(local) if local == at);
                if is_local && !EffectsReader::new(self.index, self.file).writes(at).is_empty() {
                    bail!("{} is written, so a lambda or inner class can't use it", text(self.parsed, name));
                }
            }
        }
        Ok(())
    }

    // ---- what the names mean

    /// What `check_result` can't see: `this`, names without a known meaning and new variables.
    fn check_names(&mut self, uses: &[Use]) -> Result<()> {
        let value = self.declared.value;
        let uses_this = {
            let mut stack = vec![value];
            let mut found = false;
            while let Some(node) = stack.pop() {
                found |= matches!(node.kind(), "this" | "super");
                stack.extend(kids(node).into_iter().filter(|kid| kid.kind() != "class_body"));
            }
            found
        };
        let mut unclear = None;
        let mut new_names = Vec::new();
        for (name, alone) in self.names(value) {
            match self.index.resolve(self.file, name.start_byte()) {
                Res::Sym(found, _) if found == [(self.file, name.start_byte())] => new_names.push(name),
                Res::Lib | Res::Unknown if alone && name.kind() == "identifier" => unclear = Some(name),
                _ => {}
            }
        }
        for usage in uses {
            let line = self.line(usage.whole);
            if body_around(usage.whole).map(|it| it.id()) != body_around(value).map(|it| it.id()) {
                if uses_this {
                    bail!("this means another object in line {line}");
                }
                if let Some(name) = unclear {
                    bail!("It isn't certain what {} means in line {line}", text(self.parsed, name));
                }
            }
            for name in &new_names {
                let name = text(self.parsed, *name);
                if matches!(self.index.variable(self.file, usage.whole, name), Variable::Local(_)) {
                    bail!("There is already a variable {name} in line {line}");
                }
            }
            self.check_condition(usage.whole)?;
        }
        let has_pattern = {
            let mut stack = vec![value];
            let mut found = false;
            while let Some(node) = stack.pop() {
                found |= node.kind() == "instanceof_expression"
                    && (field(node, "name").is_some() || field(node, "pattern").is_some());
                stack.extend(kids(node));
            }
            found
        };
        if has_pattern {
            bail!("The value declares a variable");
        }
        Ok(())
    }

    /// `while (go)` with `go = true` ends for the compiler, `while (true)` doesn't.
    fn check_condition(&mut self, usage: Node) -> Result<()> {
        if self.declared.is_constant(self.parsed) || has_mod(self.parsed, self.declared.statement, "final") {
            return Ok(());
        }
        let mut child = usage;
        while let Some(parent) = child.parent() {
            let is_condition = field(parent, "condition").is_some_and(|it| it.id() == child.id());
            if is_condition && matches!(parent.kind(), "while_statement" | "do_statement" | "for_statement") {
                if !EffectsReader::new(self.index, self.file).effects(self.declared.value).varies {
                    bail!("The loop in line {} would get a constant condition", self.line(usage));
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

    // ---- the new text

    fn copies(&mut self, uses: &[Use<'t>], cast_all: bool) -> Result<Vec<Copy>> {
        uses.iter().map(|usage| self.copy(usage.whole, cast_all)).collect()
    }

    fn copy(&mut self, usage: Node<'t>, cast_all: bool) -> Result<Copy> {
        let value = peeled(self.declared.value);
        let source = text(self.parsed, value);
        let declared_ty = self.declared.type_text(self.parsed);
        let mut copy = Copy {
            range: usage.byte_range(),
            text: source.to_string(),
            value: 0,
            added: None,
            ty: None,
            is_new_literal: false,
        };
        let mut precedence = precedence(value);
        let ty = self.index.ty(self.file, usage);
        if value.kind() == "array_initializer" {
            let declared_ty = declared_ty.context("var has no array initializer")?;
            copy.value = "new ".len() + declared_ty.len() + 1;
            copy.text = format!("new {declared_ty} {source}");
            copy.ty = Some("new ".len());
            precedence = PRIMARY - 1;
        } else if let Some(diamond) = diamond(value) {
            // Without its variable it would be made of `Object`s, except where the same type is wanted.
            let target = self.index.target(self.file, usage);
            if has_unknown(&target) || target != ty {
                let arguments = self.type_arguments(value).context("The type of the value is needed here")?;
                let at = diamond.start_byte() + 1 - value.start_byte();
                copy.text.insert_str(at, &arguments);
                copy.added = Some((at, arguments.len()));
            }
        } else if self.needs_type(usage, value, &ty) || cast_all && self.has_other_type(value, &ty) {
            self.check_cast(value, &ty)?;
            if let Some(literal) = typed_literal(source, &ty) {
                copy.text = literal;
                copy.is_new_literal = true;
            } else {
                let declared_ty = declared_ty.context("The type of the variable is needed here")?;
                let is_primary =
                    value.kind() == "lambda_expression" || precedence >= UNARY && !source.starts_with(['+', '-']);
                let (open, close) = if is_primary { ("", "") } else { ("(", ")") };
                copy.text = format!("({declared_ty}) {open}{source}{close}");
                copy.value = declared_ty.len() + 3 + open.len();
                copy.ty = Some(1);
                precedence = UNARY;
            }
        }
        let before = self.parsed.text[..usage.start_byte()].trim_end();
        let joins_sign = copy.text.starts_with(['+', '-']) && before.ends_with(copy.text.chars().next().unwrap_or(' '));
        if precedence < needed_precedence(usage) || joins_sign {
            copy.text = format!("({})", copy.text);
            copy.value += 1;
            copy.ty = copy.ty.map(|ty| ty + 1);
        }
        // `return(x)`, `case(x)`.
        let is_glued = before.len() == usage.start_byte() && before.ends_with(|c: char| c.is_alphanumeric());
        if is_glued && copy.text.starts_with(|c: char| c.is_alphanumeric()) {
            copy.text.insert(0, ' ');
            copy.value += 1;
            copy.ty = copy.ty.map(|ty| ty + 1);
        }
        Ok(copy)
    }

    /// The type arguments that `<>` in the value stands for, by the declared type.
    fn type_arguments(&mut self, value: Node) -> Option<String> {
        let created = field(value, "type")?;
        let declared = kids(self.declared.ty);
        let arguments = declared.iter().find(|it| it.kind() == "type_arguments").copied()?;
        if kids(arguments).iter().any(|it| it.kind() == "wildcard") {
            return None;
        }
        let (Ty::Class(id, _), Ty::Class(declared, wanted)) =
            (self.index.ty(self.file, value), self.index.declared_ty(self.file, self.declared.ty))
        else {
            return None;
        };
        // Those of `ArrayList<E>` are those of `List<E>`, in this order.
        if !self.index.has_same_parameters(id, declared) || wanted.len() != kids(arguments).len() {
            return None;
        }
        kids(created).iter().any(|it| it.kind() == "type_arguments").then_some(())?;
        let arguments = text(self.parsed, arguments);
        Some(arguments[1..arguments.len() - 1].to_string())
    }

    fn has_other_type(&mut self, value: Node, ty: &Ty) -> bool {
        let own = self.index.ty(self.file, value);
        is_function(value) || !has_unknown(&own) && own != *ty
    }

    /// Refuses casts that the compiler warns about: to the type that the value may have anyway, and
    /// to one that isn't checked when the code runs.
    fn check_cast(&mut self, value: Node, ty: &Ty) -> Result<()> {
        let own = self.index.ty(self.file, value);
        if !is_function(value) && has_unknown(&own) {
            bail!("The type of {} isn't certain", self.label());
        }
        let has_arguments = matches!(ty, Ty::Class(_, arguments) if !arguments.is_empty());
        if matches!(ty, Ty::Var(..)) || has_arguments && is_generic_call(self.index, self.file, value) {
            bail!("The type of the variable is needed for {}", self.label());
        }
        Ok(())
    }

    /// Whether the value means something else, or can't be compiled, without the declared type `ty`.
    fn needs_type(&mut self, usage: Node, value: Node, ty: &Ty) -> bool {
        let mut place = usage;
        while let Some(parent) = place.parent().filter(|parent| parent.kind() == "parenthesized_expression") {
            place = parent;
        }
        let Some(parent) = place.parent() else { return true };
        let target = self.index.target(self.file, place);
        let is_target = !has_unknown(&target) && target == *ty;
        if is_function(value) {
            return !is_target;
        }
        if self.declared.type_text(self.parsed).is_none() {
            return false;
        }
        let own = self.index.ty(self.file, value);
        let is_same_class = matches!((&own, ty), (Ty::Class(own, _), Ty::Class(ty, _)) if own == ty);
        if !has_unknown(&own) && own == *ty || has_unknown(&own) && is_same_class {
            return false;
        }
        let created =
            matches!(value.kind(), "object_creation_expression" | "cast_expression" | "array_creation_expression")
                .then(|| field(value, "type"))
                .flatten();
        let is_same_text =
            |created: Node| Some(text(self.parsed, created)) == self.declared.type_text(self.parsed).as_deref();
        if created.is_some_and(is_same_text) && child(value, "class_body").is_none() {
            return false;
        }
        let is_primitive = |ty: &Ty| matches!(ty, Ty::Prim(_));
        let boxes = |boxed: &Ty, primitive: &Ty| match (boxed, primitive) {
            (Ty::Class(id, _), Ty::Prim(primitive)) => self.index.lang_primitive(*id) == Some(*primitive),
            _ => false,
        };
        let is_boxed = boxes(ty, &own) || boxes(&own, ty);
        let is_part = |name: &str| field(parent, name).is_some_and(|it| it.id() == place.id());
        let has_primitive = is_primitive(ty) || is_primitive(&own);
        let is_unboxed = is_boxed && is_primitive(ty);
        match parent.kind() {
            "argument_list" if own == Ty::Null => true,
            "method_invocation" | "field_access" | "method_reference" | "array_access" if !is_part("index") => {
                has_primitive || has_unknown(&own) || own == Ty::Null
            }
            "if_statement" | "while_statement" | "do_statement" => false,
            "ternary_expression" if is_part("condition") => false,
            "binary_expression" => match field(parent, "operator").map(|operator| operator.kind()) {
                Some("&&" | "||") => false,
                Some("==" | "!=") => true,
                Some("+") if !has_primitive => own == Ty::Null,
                // `null` would become a part of the text.
                Some("+") if is_unboxed && !is_primitive(&self.index.ty(self.file, parent)) => true,
                _ => !is_boxed,
            },
            _ if is_target => false,
            _ if has_unknown(&target) || matches!(target, Ty::Var(..) | Ty::Lib) => {
                parent.kind() != "enhanced_for_statement"
            }
            _ => has_primitive && (!is_boxed || is_unboxed && !is_primitive(&target)),
        }
    }

    fn edits(&self, copies: &[Copy]) -> Edits {
        let mut edits: Edits = copies.iter().map(|copy| (copy.range.clone(), copy.text.clone())).collect();
        if !self.only_here {
            edits.push((removed_range(&self.parsed.text, self.declared), String::new()));
        }
        edits.sort_by_key(|(range, _)| range.start);
        edits
    }

    // ---- the result

    /// Resolves the names around every place again and compares what they mean.
    fn check_result(&mut self, sources: &Sources, uses: &[Use<'t>], copies: &[Copy], edits: &Edits) -> Result<()> {
        let path = self.parsed.path.clone();
        let mut changed = self.parsed.text.clone();
        for (range, text) in edits.iter().rev() {
            changed.replace_range(range.clone(), text);
        }
        let moved = |at: usize| {
            let before = edits.iter().filter(|(range, _)| range.end <= at);
            before.fold(at, |at, (range, text)| at + text.len() - range.len())
        };
        let mut sources = Sources {
            project: sources.project.clone(),
            unsaved: sources.unsaved.clone(),
            dependencies: sources.dependencies.clone(),
            library: sources.library.clone(),
        };
        sources.unsaved.insert(path.clone(), changed);
        let mut after = Index::new(&sources);
        after.into_libraries = true;
        let file = after.load(&path, true).context("This file can't be read")?;
        let result = after.files[file].clone();
        if result.has_error() && !self.parsed.has_error() {
            bail!("The result could not be compiled");
        }

        let value = peeled(self.declared.value);
        let value_names = self.names(value);
        let type_names = self.names(self.declared.ty);
        for (usage, copy) in uses.iter().zip(copies) {
            let line = self.line(usage.whole);
            let start = moved(copy.range.start);
            let place = |at: usize| {
                let at = at - value.start_byte();
                let added = copy.added.filter(|(added, _)| *added <= at).map_or(0, |(_, length)| length);
                start + copy.value + at + added
            };
            let end = place(value.end_byte());
            let node = result.node_between(place(value.start_byte()), end);
            let is_whole = copy.is_new_literal || node.kind() == value.kind() && node.end_byte() == end;
            if !is_whole {
                bail!("The value would be read in another way in line {line}");
            }
            let in_copy = |at: usize| {
                if value.byte_range().contains(&at) { place(at) } else { moved(at) }
            };
            for (name, _) in &value_names {
                let before = meaning(self.index, self.file, name.start_byte(), &in_copy);
                if before != meaning(&mut after, file, place(name.start_byte()), &|at| at) {
                    bail!("{} means something else in line {line}", text(self.parsed, *name));
                }
            }
            for (name, _) in copy.ty.iter().flat_map(|_| &type_names) {
                let at = start + copy.ty.unwrap_or_default() + name.start_byte() - self.declared.ty.start_byte();
                let before = meaning(self.index, self.file, name.start_byte(), &moved);
                if before != meaning(&mut after, file, at, &|at| at) {
                    bail!("{} means something else in line {line}", text(self.parsed, *name));
                }
            }
            if is_generic_call(self.index, self.file, value) {
                let (before, now) = (self.index.ty(self.file, value), after.ty(file, node));
                if self.index.type_label(&before) != after.type_label(&now) {
                    bail!("The type of {} depends on the variable in line {line}", self.label());
                }
            }
        }

        // Everything in the methods and fields that changed.
        let mut seen = HashSet::default();
        for usage in uses {
            let member = member_around(usage.whole);
            if !seen.insert(member.id()) {
                continue;
            }
            for (name, _) in self.names(member) {
                let at = name.start_byte();
                if edits.iter().any(|(range, _)| range.contains(&at)) {
                    continue;
                }
                let before = meaning(self.index, self.file, at, &moved);
                if before != meaning(&mut after, file, moved(at), &|at| at) {
                    bail!("{} would mean something else in line {}", text(self.parsed, name), self.line(name));
                }
            }
            let mut stack = vec![member];
            while let Some(node) = stack.pop() {
                let is_around = uses.iter().any(|usage| {
                    let range = usage.whole.byte_range();
                    node.start_byte() <= range.start && range.end <= node.end_byte() && node.id() != usage.whole.id()
                });
                if !is_around {
                    continue;
                }
                stack.extend(kids(node));
                if !matches!(
                    node.kind(),
                    "method_invocation" | "field_access" | "binary_expression" | "ternary_expression"
                ) {
                    continue;
                }
                let end = edits.iter().find(|(range, _)| range.end == node.end_byte());
                let end = end.map_or_else(|| moved(node.end_byte()), |(range, text)| moved(range.start) + text.len());
                let now = result.node_between(moved(node.start_byte()), end);
                if now.kind() != node.kind() {
                    bail!("The code would be read in another way in line {}", self.line(node));
                }
                let (before, now) = (self.index.ty(self.file, node), after.ty(file, now));
                if self.index.type_label(&before) != after.type_label(&now) {
                    bail!("The type of the variable matters in line {}", self.line(node));
                }
            }
        }
        Ok(())
    }
}

/// What a name means, with the places in its own file `moved`.
fn meaning(
    index: &mut Index,
    file: FileId,
    at: usize,
    moved: &dyn Fn(usize) -> usize,
) -> (&'static str, Vec<(String, usize)>) {
    match index.resolve(file, at) {
        Res::Sym(found, sure) => {
            let places = found
                .into_iter()
                .map(|(other, at)| (index.files[other].path.clone(), if other == file { moved(at) } else { at }));
            let mut places: Vec<_> = places.collect();
            places.sort();
            (if sure == Sure::No { "maybe" } else { "sure" }, places)
        }
        Res::Lib => ("library", Vec::new()),
        Res::Unknown => ("unknown", Vec::new()),
        Res::Other => ("other", Vec::new()),
    }
}

/// `x[0]`, `x.length` and `for (y : x)`, which don't depend on which object it is.
fn is_only_read(usage: Node) -> bool {
    let Some(parent) = usage.parent() else { return false };
    let is = |name: &str| field(parent, name).is_some_and(|it| it.id() == usage.id());
    match parent.kind() {
        "enhanced_for_statement" => is("value"),
        "field_access" => is("object"),
        "array_access" if is("array") => parent.parent().is_some_and(|outer| {
            let is_target = field(outer, "left").is_some_and(|left| left.id() == parent.id());
            !matches!(outer.kind(), "update_expression" | "array_access")
                && !(outer.kind() == "assignment_expression" && is_target)
        }),
        _ => false,
    }
}

/// A call whose result has a type that the place where it is used may decide.
fn is_generic_call(index: &mut Index, file: FileId, value: Node) -> bool {
    let parsed = index.files[file].clone();
    let Some(name) = field(value, "name").filter(|_| value.kind() == "method_invocation") else {
        return matches!(value.kind(), "ternary_expression" | "switch_expression")
            && kids(value).into_iter().any(|part| is_generic_call(index, file, part));
    };
    if field(value, "type_arguments").is_some() {
        return false;
    }
    let Res::Sym(found, _) = index.resolve(file, name.start_byte()) else { return false };
    let name = text(&parsed, name);
    found.iter().any(|(file, at)| {
        let types = &index.files[*file].types;
        let mut methods = types.iter().flat_map(|id| &index.types[*id].methods);
        methods.any(|method| method.at == *at && method.name == name && !method.vars.is_empty())
    })
}

fn is_function(value: Node) -> bool {
    matches!(value.kind(), "lambda_expression" | "method_reference")
}

fn peeled(mut node: Node) -> Node {
    while node.kind() == "parenthesized_expression"
        && let [inner] = kids(node)[..]
        && node.named_child_count() == 1
    {
        node = inner;
    }
    node
}

/// The `<>` of `new ArrayList<>()`.
fn diamond(value: Node<'_>) -> Option<Node<'_>> {
    let created = field(value, "type").filter(|_| value.kind() == "object_creation_expression")?;
    let arguments = child(created, "type_arguments").filter(|_| created.kind() == "generic_type")?;
    kids(arguments).is_empty().then_some(arguments)
}

fn body_around(node: Node<'_>) -> Option<Node<'_>> {
    let mut parent = node.parent();
    while let Some(node) = parent {
        if matches!(node.kind(), "class_body" | "interface_body" | "enum_body" | "annotation_type_body") {
            return Some(node);
        }
        parent = node.parent();
    }
    None
}

/// The outermost method, field or initializer around a place that is still in a class.
fn member_around(node: Node<'_>) -> Node<'_> {
    let (mut child, mut member) = (node, node);
    while let Some(parent) = child.parent() {
        if matches!(parent.kind(), "class_body" | "interface_body" | "enum_body" | "enum_body_declarations")
            && !matches!(
                child.kind(),
                "class_declaration"
                    | "interface_declaration"
                    | "enum_declaration"
                    | "record_declaration"
                    | "enum_body_declarations"
            )
        {
            member = child;
        }
        child = parent;
    }
    if member.id() == node.id() { child } else { member }
}

/// `5` as a `long`, `double` or `float`: `5L`, `5.0`, `5f`.
fn typed_literal(source: &str, ty: &Ty) -> Option<String> {
    let digits = source.strip_prefix('-').unwrap_or(source);
    let is_decimal = digits.chars().all(|c| c.is_ascii_digit()) && (digits == "0" || !digits.starts_with('0'));
    let suffix = match ty {
        _ if !is_decimal || digits.is_empty() => return None,
        Ty::Prim("long") => "L",
        Ty::Prim("double") => ".0",
        Ty::Prim("float") => "f",
        _ => return None,
    };
    Some(format!("{source}{suffix}"))
}

// ---- parentheses

const UNARY: u8 = 13;
const PRIMARY: u8 = 16;

fn operator_precedence(operator: &str) -> u8 {
    match operator {
        "||" => 3,
        "&&" => 4,
        "|" => 5,
        "^" => 6,
        "&" => 7,
        "==" | "!=" => 8,
        "<" | ">" | "<=" | ">=" => 9,
        "<<" | ">>" | ">>>" => 10,
        "+" | "-" => 11,
        _ => 12,
    }
}

fn precedence(node: Node) -> u8 {
    match node.kind() {
        "lambda_expression" => 0,
        "assignment_expression" => 1,
        "ternary_expression" => 2,
        "binary_expression" => field(node, "operator").map_or(0, |operator| operator_precedence(operator.kind())),
        "instanceof_expression" => 9,
        "unary_expression" | "cast_expression" | "switch_expression" => UNARY,
        "update_expression" => 14,
        "array_creation_expression" => PRIMARY - 1,
        _ => PRIMARY,
    }
}

/// What the expression at `usage` has to bind as tightly as, to stay one.
fn needed_precedence(usage: Node) -> u8 {
    let Some(parent) = usage.parent() else { return 0 };
    let is = |name: &str| field(parent, name).is_some_and(|it| it.id() == usage.id());
    match parent.kind() {
        "ternary_expression" if is("condition") => 3,
        "ternary_expression" if is("alternative") => 2,
        "binary_expression" => {
            let operator = field(parent, "operator").map_or("", |operator| operator.kind());
            let own = operator_precedence(operator);
            if is("left") || matches!(operator, "&&" | "||") { own } else { own + 1 }
        }
        "instanceof_expression" => 9,
        "unary_expression" | "cast_expression" => UNARY,
        "method_invocation" | "field_access" | "method_reference" => PRIMARY,
        "array_access" if is("array") => PRIMARY,
        "template_expression" | "update_expression" => PRIMARY,
        _ => 0,
    }
}

// ---- the declaration

/// The declaration with its doc comment and lines, or one of several variables with its comma.
fn removed_range(source: &str, declared: &Declared) -> Range<usize> {
    let all = kids(declared.statement);
    let all: Vec<_> = all.into_iter().filter(|it| it.kind() == "variable_declarator").collect();
    if let Some(number) = all.iter().position(|it| it.id() == declared.declarator.id())
        && all.len() > 1
    {
        return match all.get(number + 1) {
            Some(next) => declared.declarator.start_byte()..next.start_byte(),
            None => all[number - 1].end_byte()..declared.declarator.end_byte(),
        };
    }
    let mut start = declared.statement.start_byte();
    let mut end = declared.statement.end_byte();
    if let Some(comment) = declared.statement.prev_sibling().filter(|it| it.kind() == "block_comment")
        && source[comment.byte_range()].starts_with("/**")
        && source[comment.end_byte()..start].trim().is_empty()
    {
        start = comment.start_byte();
    }
    let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = source[end..].find('\n').map_or(source.len(), |at| end + at + 1);
    let rest = source[end..line_end].trim();
    let is_alone = source[line_start..start].trim().is_empty();
    if !is_alone || !(rest.is_empty() || rest.starts_with("//")) {
        end += source[end..].len() - source[end..].trim_start_matches(' ').len();
        return start..end;
    }
    // Not two empty lines, nor one at the start or end of a block.
    let before = source[..line_start].trim_end_matches([' ', '\t']);
    let is_after_gap = before.ends_with("\n\n") || before.trim_end().ends_with('{');
    let next = source[line_end..].split_inclusive('\n').next().unwrap_or_default();
    if is_after_gap && next.trim().is_empty() {
        return line_start..line_end + next.len();
    }
    if before.ends_with("\n\n") && next.trim_start().starts_with('}') {
        return line_start - 1..line_end;
    }
    line_start..line_end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_search::tests::project;

    fn changed(files: &[(&str, &str)], only_here: bool) -> Result<String> {
        let (_directory, query) = project(files)?;
        let mut source = read(&query, &query.path).unwrap();
        for (range, text) in plan(&query, only_here)?.into_iter().rev() {
            source.replace_range(range, &text);
        }
        Ok(source)
    }

    fn members(source: &str, only_here: bool) -> Result<String> {
        let source = format!("import java.util.*;\nclass A {{\n{source}\n}}\n");
        let changed = changed(&[("src/main/java/A.java", &source)], only_here)?;
        Ok(changed[changed.find('{').unwrap() + 2..changed.rfind('}').unwrap() - 1].to_string())
    }

    const OTHERS: &str = "\nint number; String text; Object thing; Runnable job; A next;\nstatic A get(int id) { return null; } void use(Object o) {} void take(long l) {} void take(int l) {} void run(Runnable r) {} Integer boxed() { return 1; }\n";

    /// The statements of a method after the inline.
    fn body(statements: &str) -> Result<String> {
        body_with(statements, false)
    }

    fn body_with(statements: &str, only_here: bool) -> Result<String> {
        let changed = members(&format!("void m(int id, String s) {{\n{statements}\n}}{OTHERS}"), only_here)?;
        let (_, rest) = changed.split_once("{\n").unwrap();
        Ok(rest.split_once("\n}\n").unwrap().0.split_whitespace().collect::<Vec<_>>().join(" "))
    }

    fn refusal(statements: &str) -> String {
        body(statements).unwrap_err().to_string()
    }

    #[test]
    fn test_a_call_that_is_used_next() -> Result<()> {
        assert_eq!(body("A ^a = get(id);\nuse(a);")?, "use(get(id));");
        assert_eq!(body("A a = get(id);\nuse(^a);")?, "use(get(id));");
        assert_eq!(body("A ^a = get(id);\nint two = 2;\na.use(two);")?, "int two = 2; get(id).use(two);");
        assert_eq!(body("A ^a = get(id);\nif (a == null) use(s);")?, "if (get(id) == null) use(s);");
        assert_eq!(body("var ^a = get(id);\nuse(a);")?, "use(get(id));");
        Ok(())
    }

    #[test]
    fn test_a_call_is_not_moved_or_repeated() {
        assert_eq!(refusal("A ^a = get(id);\nuse(a); use(a);"), "get(id) would run 2 times");
        assert!(refusal("A ^a = get(id);\nuse(s); use(a);").contains("after other code"));
        assert!(refusal("A ^a = get(id);\nget(2).use(a);").contains("after other code"));
        assert!(refusal("A ^a = get(id);\nif (id > 1) use(a);").contains("not always run"));
        assert!(refusal("A ^a = get(id);\nif (id > 1) return; use(a);").contains("not always run"));
        assert!(refusal("A ^a = get(id);\nwhile (id > 1) use(a);").contains("several times"));
        assert!(refusal("A ^a = get(id);\nrun(() -> use(a));").contains("several times"));
        assert!(refusal("A ^a = get(id);\ntry { use(a); } finally { }").contains("try statement"));
        assert!(refusal("A ^a = get(id);\nuse(s + (id > 1 && a == null));").contains("not always run"));
        assert!(refusal("int ^n = number;\nuse(s); use(n);").contains("after other code"));
        assert!(refusal("java.time.Day ^n = java.time.Day.now();\nuse(n); use(n);").contains("2 times"));
    }

    #[test]
    fn test_the_same_everywhere() -> Result<()> {
        assert_eq!(
            body("int ^n = id * 2;\nuse(s); while (n > 1) { use(n); }")?,
            "use(s); while (id * 2 > 1) { use(id * 2); }"
        );
        assert_eq!(body("String ^n = s;\nuse(1); run(() -> use(n));")?, "use(1); run(() -> use(s));");
        assert!(refusal("int ^n = id;\nid = 3; use(n);").contains("after other code"));
        assert_eq!(body("id = 3; int ^n = id;\nuse(1); use(n);")?, "id = 3; use(1); use(id);");
        assert!(refusal("id = 3; int ^n = id;\nrun(() -> use(n));").contains("a lambda or inner class can't use it"));
        Ok(())
    }

    #[test]
    fn test_parentheses() -> Result<()> {
        assert_eq!(body("int ^n = id + 1;\nuse(n * 2);")?, "use((id + 1) * 2);");
        assert_eq!(body("int ^n = id + 1;\nuse(n + 2);")?, "use(id + 1 + 2);");
        assert_eq!(body("int ^n = id + 1;\nuse(2 - n);")?, "use(2 - (id + 1));");
        assert_eq!(body("int ^n = id + 1;\nuse(\"\" + n);")?, "use(\"\" + (id + 1));");
        assert_eq!(body("int ^n = -id;\nuse(-n);")?, "use(-(-id));");
        assert_eq!(body("int ^n = -id;\nuse(1-n);")?, "use(1-(-id));");
        assert_eq!(body("String ^n = id > 1 ? s : text;\nuse(n.length());")?, "use((id > 1 ? s : text).length());");
        assert_eq!(body("boolean ^n = (id > 1 || id < 0);\nuse(!n);")?, "use(!(id > 1 || id < 0));");
        assert_eq!(body("int ^n = id;\nreturn(n);")?, "return(id);");
        Ok(())
    }

    #[test]
    fn test_types_that_matter() -> Result<()> {
        assert_eq!(body("long ^n = 5;\ntake(n);")?, "take(5L);");
        assert_eq!(body("long ^n = id * id;\ntake(n);")?, "take((long) (id * id));");
        assert_eq!(body("double ^n = 1;\nuse(n / 2);")?, "use(1.0 / 2);");
        assert_eq!(body("char ^n = 65;\nuse(\"a\" + n);")?, "use(\"a\" + (char) 65);");
        assert_eq!(body("int ^n = boxed();\nuse(\"a\" + n);")?, "use(\"a\" + (int) boxed());");
        assert_eq!(body("int ^n = boxed();\nuse(n);")?, "use((int) boxed());");
        assert_eq!(body("int ^n = boxed();\nuse(n + 1);")?, "use(boxed() + 1);");
        assert_eq!(body("Runnable ^r = () -> use(s);\nr.run();")?, "((Runnable) () -> use(s)).run();");
        assert_eq!(body("Runnable ^r = () -> use(s);\nrun(r);")?, "run(() -> use(s));");
        assert_eq!(body("Runnable ^r = () -> use(s);\nvar other = r;")?, "var other = (Runnable) () -> use(s);");
        assert_eq!(body("int[] ^n = {1, 2};\nuse(n);")?, "use(new int[] {1, 2});");
        assert_eq!(
            body("int ^n[] = {1, 2};\nuse(n[0] + n[1]);")?,
            "use((new int[] {1, 2})[0] + (new int[] {1, 2})[1]);"
        );
        assert_eq!(
            body("Object ^n = s;\nif (n instanceof Integer) use(s);")?,
            "if ((Object) s instanceof Integer) use(s);"
        );
        assert!(refusal("int[] ^n = {1, 2};\nuse(n); use(n);").contains("an object of its own"));
        Ok(())
    }

    #[test]
    fn test_casts_with_a_warning_are_refused() {
        let error = |source| members(source, false).unwrap_err().to_string();
        let made = "<T> T made() { return null; } void m() { List<String> ^l = made(); l.get(0); }";
        assert_eq!(error(made), "The type of made() depends on the variable in line 3");
        let unknown = "void m() { String ^s = Missing.text(); s.length(); }";
        assert_eq!(error(unknown), "The type of Missing.text() isn't certain");
    }

    #[test]
    fn test_names_that_change_their_meaning() {
        assert!(
            refusal("String ^a = s;\nrun(new Runnable() { String s; public void run() { use(a); } });")
                .contains("s means something else")
        );
        assert!(
            refusal("Object ^o = this;\nrun(new Runnable() { public void run() { use(o); } });")
                .contains("another object")
        );
        assert!(
            refusal("Runnable ^r = () -> { int k = 1; use(k); };\nint k = 2; run(r);").contains("already a variable k")
        );
    }

    #[test]
    fn test_what_is_refused() {
        assert_eq!(refusal("int ^n = 1;\nn = 2; use(n);"), "n is assigned again in line 5");
        assert_eq!(refusal("int ^n = 1;"), "n isn't used");
        assert!(refusal("int ^n;\nn = 2; use(n);").contains("with a value"));
        assert!(refusal("for (int ^i = 0; i < 2;) { }").contains("for statement"));
        assert!(refusal("boolean ^go = true;\nwhile (go) { }").contains("constant condition"));
        assert!(refusal("^use(1);").contains("Only variables and constants"));
    }

    #[test]
    fn test_only_here() -> Result<()> {
        assert_eq!(body_with("int n = id;\nuse(n); use(^n + 1);", true)?, "int n = id; use(n); use(id + 1);");
        let error = body_with("A a = get(id);\nuse(a); use(^a);", true).unwrap_err();
        assert_eq!(error.to_string(), "get(id) would run 2 times");
        Ok(())
    }

    #[test]
    fn test_fields_and_constants() -> Result<()> {
        let constant = "int a;\n\n/** Of it. */\nprivate static final int ^MAX = 2 * 3;\n\nint b = MAX + 1;\nint m() { return A.MAX * 2; }";
        assert_eq!(members(constant, false)?, "int a;\n\nint b = 2 * 3 + 1;\nint m() { return 2 * 3 * 2; }");
        assert_eq!(members("private int ^n = 4;\nint m() { return this.n; }", false)?, "int m() { return 4; }");
        assert_eq!(members("int a = 1;\nprivate final int ^n = a;\nint c = n;", false)?, "int a = 1;\nint c = a;");
        let error = |source| members(source, false).unwrap_err().to_string();
        assert!(error("private A ^n = new A();\nA m() { return n; }").contains("later or several times"));
        assert!(error("private int ^n = 4;\nvoid m() { n++; }").contains("assigned again"));
        assert!(error("int ^n = 4;\nint m() { return n; }").contains("private fields and constants"));
        assert!(error("@Deprecated private int ^n = 4;\nint m() { return n; }").contains("annotation"));
        assert!(
            error("final int a = 1;\nprivate final int ^n = a;\nint m(A o) { return o.n; }").contains("another object")
        );
        Ok(())
    }

    #[test]
    fn test_constants_that_other_files_use() -> Result<()> {
        let own = "class A { static final int ^MAX = 2; int a = MAX; }";
        let files = [("src/main/java/A.java", own), ("src/main/java/B.java", "class B { int b = A.MAX; }")];
        let error = changed(&files, false).unwrap_err().to_string();
        assert_eq!(error, "MAX is also used in B.java, so its declaration has to stay");
        let own = "class A { static final int MAX = 2; int a = ^MAX; }";
        let files = [("src/main/java/A.java", own), files[1]];
        assert_eq!(changed(&files, true)?, "class A { static final int MAX = 2; int a = 2; }");
        Ok(())
    }

    #[test]
    fn test_one_of_several_variables() -> Result<()> {
        assert_eq!(body("int ^a = 1, b = a, c;\nuse(b);")?, "int b = 1, c; use(b);");
        assert_eq!(body("int a = 1, ^b = a;\nuse(b);")?, "int a = 1; use(a);");
        Ok(())
    }

    #[test]
    fn test_type_arguments() -> Result<()> {
        let list = ("src/main/java/Items.java", "class Items<T> implements java.util.List<T> { Items() {} }");
        let source =
            "import java.util.*;\nclass A { void m() { List<String> ^l = new Items<>(); l.get(0).length(); } }";
        let changed = changed(&[("src/main/java/A.java", source), list], false)?;
        assert!(changed.contains("{ new Items<String>().get(0).length(); }"), "{changed}");
        Ok(())
    }

    fn at_caret(source: &str) -> Option<JavaInline> {
        let at = source.find('^').unwrap();
        inline_at(source.replacen('^', "", 1), at)
    }

    #[test]
    fn test_inline_at() {
        let inline = |name: &str, kind, has_other_uses| Some(JavaInline { name: name.into(), kind, has_other_uses });
        assert_eq!(at_caret("class A { void m() { int ^a = 1; a(a); } }"), inline("a", "Variable", false));
        assert_eq!(at_caret("class A { void m() { int a = 1; a(^a); } }"), inline("a", "Variable", false));
        assert_eq!(at_caret("class A { void m() { int a = 1; a(^a, a); } }"), inline("a", "Variable", true));
        assert_eq!(at_caret("class A { void m() { int a = 1; ^a(a); } }"), None);
        assert_eq!(at_caret("class A { private B a = b(); void m() { this.^a.c(); } }"), inline("a", "Field", false));
        let inner = "class A { static final int N = 1; Object o = new Unknown() { int n = ^N; }; }";
        assert_eq!(at_caret(inner), inline("N", "Constant", false));
        for source in [
            "class A { int ^a = 1; }",
            "class A { private int ^a; }",
            "class A { void m(int ^a) { } }",
            "class A { void m() { for (int ^i = 0;;) { } } }",
            "class ^A { }",
            "class A { int a = B.^C; }",
        ] {
            assert_eq!(at_caret(source), None, "{source}");
        }
    }

    #[test]
    fn test_typed_literal() {
        let typed = |source, ty| typed_literal(source, &Ty::Prim(ty));
        assert_eq!(typed("5", "long").as_deref(), Some("5L"));
        assert_eq!(typed("-5", "float").as_deref(), Some("-5f"));
        assert_eq!(
            [typed("010", "double"), typed("5L", "double"), typed("5", "byte"), typed("a", "long")],
            [None, None, None, None]
        );
    }
}
