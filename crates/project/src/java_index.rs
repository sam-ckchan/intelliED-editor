//! What a name in Java source means, worked out on syntax trees without a language server: types,
//! members through inheritance and generics, overloads, locals and the parameters of lambdas. Files
//! are read only when a name leads there. What can't be told is `Unknown`, never a guess.

use std::cell::Cell;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use tree_sitter::Node;
use tree_sitter::Tree;

use crate::java_jars::ProjectJars;
use crate::java_libraries::Libraries;
use crate::java_search::Effort;

pub(crate) type TypeId = usize;
pub(crate) type FileId = usize;
pub(crate) type Sym = (FileId, usize);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Ty {
    Class(TypeId, Vec<Ty>),
    Var(FileId, usize),
    Prim(&'static str),
    Array(Box<Ty>),
    Null,
    Void,
    Lib,
    Unknown,
}

pub(crate) struct File {
    pub(crate) path: String,
    pub(crate) text: String,
    pub(crate) tree: Tree,
    pub(crate) project: bool,
    pub(crate) package: String,
    imports: Vec<Import>,
    pub(crate) top: Vec<TypeId>,
    /// All types that the file declares.
    pub(crate) types: Vec<TypeId>,
    by_node: HashMap<usize, TypeId>,
}
struct Import {
    path: String,
    is_static: bool,
    wildcard: bool,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Span(pub(crate) usize, pub(crate) usize);
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Kind {
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
    Anonymous,
}
#[derive(Debug)]
pub(crate) struct Type {
    pub(crate) file: FileId,
    pub(crate) name: String,
    pub(crate) at: usize,
    pub(crate) outer: Option<TypeId>,
    pub(crate) kind: Kind,
    pub(crate) params: Vec<usize>,
    pub(crate) supers: Vec<Span>,
    pub(crate) fields: Vec<Field>,
    pub(crate) methods: Vec<Method>,
    nested: Vec<(String, TypeId)>,
}
#[derive(Debug)]
pub(crate) struct Field {
    pub(crate) name: String,
    pub(crate) at: usize,
    ty: Option<Span>,
    dims: usize,
    pub(crate) component: bool,
    pub(crate) constant: bool,
}
#[derive(Debug)]
pub(crate) struct Method {
    pub(crate) name: String,
    pub(crate) at: usize,
    pub(crate) params: Vec<(Option<Span>, usize)>,
    pub(crate) varargs: bool,
    pub(crate) ret: Option<Span>,
    dims: usize,
    pub(crate) vars: Vec<usize>,
    pub(crate) is_static: bool,
    pub(crate) has_body: bool,
    pub(crate) is_private: bool,
    pub(crate) ctor: bool,
    values: bool,
}
pub(crate) type MethodId = (TypeId, usize);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Res {
    Sym(Vec<Sym>, Sure),
    Lib,
    Unknown,
    Other,
}
/// Whether the name means all of the found declarations (an import does), surely one of them, or
/// maybe something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sure {
    All,
    OneOf,
    No,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Gap {
    None,
    Lib,
    Unknown,
}

#[derive(Clone, Debug)]
pub(crate) enum TypeName {
    Type(TypeId),
    Var(FileId, usize),
    Lib,
    None,
}
#[derive(Clone, Debug)]
enum Recv {
    Value(Ty),
    Static(TypeId),
    LibStatic,
    Package(String),
    Unknown,
}
#[derive(Clone, Debug)]
pub(crate) enum Variable {
    Local(usize),
    Field(TypeId, usize),
    Lib,
    None,
    Unknown,
}
#[derive(Clone, Debug)]
struct Call {
    found: Vec<MethodId>,
    recv: Ty,
    exact: bool,
    gap: Gap,
}

type Map = HashMap<(FileId, usize), Ty>;

pub(crate) type Library = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// Where source files are found.
pub(crate) struct Sources {
    /// The project's files by package path, `a/b/C.java`. Several modules may have the same one.
    pub(crate) project: HashMap<String, Vec<String>>,
    /// Texts that differ from what is on disk.
    pub(crate) unsaved: HashMap<String, String>,
    /// The modules that a module depends on, by directory.
    pub(crate) dependencies: HashMap<String, HashSet<String>>,
    /// The file of a library's or the JDK's `a/b/C.java`.
    pub(crate) library: Library,
    /// Those that are read from their archives.
    pub(crate) archived: Libraries,
    /// Those that modules keep themselves.
    pub(crate) jars: Arc<ProjectJars>,
}

/// A file's text with the line ends that buffers have.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
pub(crate) fn read_source(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(with_unix_line_ends)
}

pub(crate) fn with_unix_line_ends(text: String) -> String {
    if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n") } else { text }
}

impl Sources {
    pub(crate) fn read(&self, path: &str) -> Option<String> {
        let saved = || self.archived.read(path).or_else(|| read_source(path.as_ref()));
        self.unsaved.get(path).cloned().or_else(saved)
    }

    /// The file of a package path that code in `from` sees: its own source set's, its module's or
    /// that of a module it depends on.
    fn visible_from<'s>(&'s self, from: &str, relative: &str) -> Visible<'s> {
        let Some(paths) = self.project.get(relative) else { return Visible::None };
        if let [path] = &paths[..] {
            return Visible::One(path);
        }
        let root = |path: &str| path.strip_suffix(relative).map(str::to_string);
        let from_root = paths.iter().filter_map(|path| root(path)).find(|root| from.starts_with(root.as_str()));
        let module = module_of(from);
        let depends = |path: &&String| self.dependencies.get(module).is_some_and(|all| all.contains(module_of(path)));
        let nearest = paths.iter().find(|path| from_root.is_some() && root(path) == from_root);
        if let Some(path) = nearest.or_else(|| paths.iter().find(|path| module_of(path) == module)) {
            return Visible::One(path);
        }
        match paths.iter().filter(depends).collect::<Vec<_>>()[..] {
            [path] => Visible::One(path),
            _ => Visible::Ambiguous,
        }
    }

    /// Whether the module of `from` or one that it depends on has a file with this package path.
    pub(crate) fn is_own(&self, from: &str, relative: &str) -> bool {
        let module = module_of(from);
        let is_seen = |other| other == module || self.dependencies.get(module).is_some_and(|all| all.contains(other));
        self.project.get(relative).is_some_and(|paths| paths.iter().any(|path| is_seen(module_of(path))))
    }

    /// Whether code in `from` means a class of a jar that its module keeps.
    fn is_in_jar(&self, from: &str, relative: &str) -> bool {
        self.jars.has(from, relative, &self.dependencies) && !self.is_own(from, relative)
    }
}

enum Visible<'s> {
    One(&'s str),
    Ambiguous,
    None,
}

impl File {
    pub(crate) fn has_error(&self) -> bool {
        self.tree.root_node().has_error()
    }

    /// The full name that an import has for a class.
    pub(crate) fn imported(&self, name: &str) -> Option<String> {
        let mut imports = self.imports.iter().filter(|import| !import.wildcard && !import.is_static);
        imports.find(|import| import.path.rsplit('.').next() == Some(name)).map(|import| import.path.clone())
    }

    /// The smallest node from `start` to `end`.
    pub(crate) fn node_between(&self, start: usize, end: usize) -> Node<'_> {
        node(self, Span(start, end))
    }
}

/// The module's directory: what is above `src`.
pub(crate) fn module_of(path: &str) -> &str {
    path.rfind("/src/").map_or("", |end| &path[..end])
}

pub(crate) struct Index<'a> {
    src: &'a Sources,
    pub(crate) files: Vec<Rc<File>>,
    pub(crate) types: Vec<Rc<Type>>,
    by_path: HashMap<String, Option<FileId>>,
    names: HashMap<(FileId, String), TypeName>,
    supers: HashMap<TypeId, Rc<Vec<Ty>>>,
    tys: HashMap<(FileId, usize), Ty>,
    calls: HashMap<(FileId, usize), Rc<Call>>,
    lib_paths: HashMap<String, Option<String>>,
    /// Package paths that several modules have, and it isn't clear which one is meant.
    pub(crate) ambiguous: HashSet<(FileId, String)>,
    busy: HashSet<(u8, FileId, usize)>,
    guard_hits: Cell<usize>,
    parser: tree_sitter::Parser,
    /// Files that were parsed before they are needed.
    parsed: HashMap<String, (String, Tree)>,
    /// Names may mean declarations in libraries, not only `Res::Lib`.
    pub(crate) into_libraries: bool,
    /// How many `? extends A` were taken for an `A` so far.
    pub(crate) wildcards: usize,
}

pub(crate) fn text<'t>(f: &'t File, n: Node) -> &'t str {
    &f.text[n.byte_range()]
}
pub(crate) fn kids(n: Node<'_>) -> Vec<Node<'_>> {
    let mut c = n.walk();
    n.named_children(&mut c).filter(|k| !k.is_extra()).collect()
}
pub(crate) fn child<'t>(n: Node<'t>, kind: &str) -> Option<Node<'t>> {
    kids(n).into_iter().find(|k| k.kind() == kind)
}
pub(crate) fn field<'t>(n: Node<'t>, name: &str) -> Option<Node<'t>> {
    n.child_by_field_name(name)
}
fn span(n: Node) -> Span {
    Span(n.start_byte(), n.end_byte())
}
/// The smallest node at `at`.
pub(crate) fn node_at(f: &File, at: usize) -> Node<'_> {
    node(f, Span(at, at + 1))
}
fn node(f: &File, s: Span) -> Node<'_> {
    f.tree.root_node().named_descendant_for_byte_range(s.0, s.1).unwrap()
}
fn type_kind(k: &str) -> Option<Kind> {
    Some(match k {
        "class_declaration" => Kind::Class,
        "interface_declaration" => Kind::Interface,
        "enum_declaration" => Kind::Enum,
        "record_declaration" => Kind::Record,
        "annotation_type_declaration" => Kind::Annotation,
        _ => return None,
    })
}
fn is_body(k: &str) -> bool {
    matches!(k, "class_body" | "interface_body" | "enum_body" | "annotation_type_body" | "enum_body_declarations")
}
fn dims(n: Node) -> usize {
    field(n, "dimensions").map_or(0, |d| {
        let mut c = d.walk();
        d.children(&mut c).filter(|k| k.kind() == "[").count()
    })
}
pub(crate) fn is_type_node(k: &str) -> bool {
    matches!(
        k,
        "type_identifier"
            | "scoped_type_identifier"
            | "generic_type"
            | "array_type"
            | "integral_type"
            | "floating_point_type"
            | "boolean_type"
            | "void_type"
            | "annotated_type"
    )
}
pub(crate) fn dotted(f: &File, n: Node) -> String {
    text(f, n).chars().filter(|c| !c.is_whitespace()).collect()
}
pub(crate) fn has_mod(f: &File, n: Node, m: &str) -> bool {
    child(n, "modifiers").is_some_and(|k| {
        let mut c = k.walk();
        k.children(&mut c).any(|x| text(f, x) == m)
    })
}
const NUMS: [&str; 7] = ["byte", "short", "char", "int", "long", "float", "double"];
fn boxed(p: &str) -> &'static str {
    match p {
        "int" => "Integer",
        "long" => "Long",
        "double" => "Double",
        "boolean" => "Boolean",
        "char" => "Character",
        "byte" => "Byte",
        "short" => "Short",
        _ => "Float",
    }
}
fn unboxed(n: &str) -> Option<&'static str> {
    Some(match n {
        "Integer" => "int",
        "Long" => "long",
        "Double" => "double",
        "Boolean" => "boolean",
        "Character" => "char",
        "Byte" => "byte",
        "Short" => "short",
        "Float" => "float",
        _ => return None,
    })
}
fn patterns(f: &File, n: Node<'_>, name: &str) -> Option<usize> {
    match n.kind() {
        "lambda_expression" | "class_body" => return None,
        "type_pattern" | "record_pattern_component" => {
            if let Some(id) = kids(n).into_iter().rfind(|k| k.kind() == "identifier")
                && text(f, id) == name
            {
                return Some(id.start_byte());
            }
        }
        "instanceof_expression" => {
            if let Some(id) = field(n, "name")
                && text(f, id) == name
            {
                return Some(id.start_byte());
            }
        }
        _ => {}
    }
    kids(n).into_iter().find_map(|k| patterns(f, k, name))
}

/// Whether the node is the name in a declaration.
pub(crate) fn is_declared_name(name: Node) -> bool {
    let Some(parent) = name.parent() else { return false };
    let declares = matches!(
        parent.kind(),
        "method_declaration"
            | "constructor_declaration"
            | "compact_constructor_declaration"
            | "annotation_type_element_declaration"
            | "variable_declarator"
            | "enum_constant"
            | "formal_parameter"
    );
    (declares || type_kind(parent.kind()).is_some())
        && field(parent, "name").is_some_and(|declared| declared.id() == name.id())
}

/// The call that a name in `new Name(…)`, `Name::new`, `this(…)`, `super(…)` or an enum constant is
/// part of, with the number of arguments.
pub(crate) fn constructor_call(name: Node<'_>) -> Option<(Node<'_>, Option<usize>)> {
    let mut part = name;
    let mut call = part.parent()?;
    let is = |call: Node, part: Node, name: &str| field(call, name).is_some_and(|child| child.id() == part.id());
    // `new a.Name<B>(…)`.
    while matches!(call.kind(), "generic_type" | "scoped_type_identifier" | "annotated_type") {
        let edge = if call.kind() == "generic_type" { kids(call).first().copied() } else { kids(call).last().copied() };
        if edge.is_none_or(|edge| edge.id() != part.id()) {
            return None;
        }
        part = call;
        call = part.parent()?;
    }
    let calls = match call.kind() {
        "object_creation_expression" => is(call, part, "type"),
        "explicit_constructor_invocation" => is(call, part, "constructor"),
        "enum_constant" => is(call, part, "name"),
        "method_reference" => {
            let last = call.child(call.child_count().checked_sub(1)?)?;
            return (last.kind() == "new" && kids(call)[0].id() == part.id()).then_some((call, None));
        }
        _ => false,
    };
    calls.then(|| (call, Some(field(call, "arguments").map_or(0, |arguments| kids(arguments).len()))))
}

fn java_parser() -> tree_sitter::Parser {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).expect("the grammar matches the library");
    parser
}

impl<'a> Index<'a> {
    pub(crate) fn new(src: &'a Sources) -> Self {
        Index {
            src,
            files: vec![],
            types: vec![],
            by_path: HashMap::default(),
            names: HashMap::default(),
            supers: HashMap::default(),
            tys: HashMap::default(),
            calls: HashMap::default(),
            lib_paths: HashMap::default(),
            ambiguous: HashSet::default(),
            busy: HashSet::default(),
            guard_hits: Cell::new(0),
            parser: java_parser(),
            parsed: HashMap::default(),
            into_libraries: false,
            wildcards: 0,
        }
    }

    // ---- files and declarations

    pub(crate) fn is_loaded(&self, path: &str) -> bool {
        self.by_path.contains_key(path)
    }

    /// Parses files that will be loaded next on several threads.
    pub(crate) fn parse_ahead(&mut self, paths: Vec<String>, effort: &Effort) {
        let next = AtomicUsize::new(0);
        let work = || {
            let (mut parser, mut parsed) = (java_parser(), Vec::new());
            while !effort.is_stopped()
                && let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed))
            {
                if let Some(text) = self.src.read(path)
                    && let Some(tree) = parser.parse(&text, None)
                {
                    parsed.push((path.clone(), (text, tree)));
                }
            }
            parsed
        };
        let workers = effort.workers().min(paths.len().div_ceil(8));
        let parsed: Vec<_> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
            workers.into_iter().flat_map(|worker| worker.join().unwrap_or_default()).collect()
        });
        self.parsed.extend(parsed);
    }

    pub(crate) fn load(&mut self, path: &str, project: bool) -> Option<FileId> {
        if let Some(id) = self.by_path.get(path) {
            return *id;
        }
        let (text, tree) = match self.parsed.remove(path) {
            Some(parsed) => parsed,
            None => {
                let Some(text) = self.src.read(path) else {
                    self.by_path.insert(path.into(), None);
                    return None;
                };
                let tree = self.parser.parse(&text, None)?;
                (text, tree)
            }
        };
        let id = self.files.len();
        let mut file = File {
            path: path.into(),
            text,
            tree,
            project,
            package: String::new(),
            imports: vec![],
            top: vec![],
            types: vec![],
            by_node: HashMap::default(),
        };
        let tree = file.tree.clone();
        let mut types = vec![];
        for n in kids(tree.root_node()) {
            match n.kind() {
                "package_declaration" => file.package = kids(n).last().map(|k| dotted(&file, *k)).unwrap_or_default(),
                "import_declaration" => {
                    let mut c = n.walk();
                    let is_static = n.children(&mut c).any(|k| k.kind() == "static");
                    let wildcard = child(n, "asterisk").is_some();
                    if let Some(p) = kids(n).into_iter().find(|k| k.kind() != "asterisk") {
                        file.imports.push(Import { path: dotted(&file, p), is_static, wildcard })
                    }
                }
                _ => {}
            }
        }
        self.collect(&mut file, id, tree.root_node(), None, false, &mut types);
        file.types = (self.types.len()..self.types.len() + types.len()).collect();
        self.by_path.insert(path.into(), Some(id));
        self.types.extend(types.into_iter().map(Rc::new));
        self.files.push(Rc::new(file));
        Some(id)
    }

    fn collect(&self, file: &mut File, id: FileId, n: Node, outer: Option<TypeId>, in_code: bool, out: &mut Vec<Type>) {
        let base = self.types.len();
        for k in kids(n) {
            let kind = type_kind(k.kind()).or_else(|| {
                (k.kind() == "class_body" && matches!(n.kind(), "object_creation_expression" | "enum_constant"))
                    .then_some(Kind::Anonymous)
            });
            let Some(kind) = kind else {
                let code = in_code
                    || matches!(
                        k.kind(),
                        "block" | "constructor_body" | "lambda_expression" | "variable_declarator" | "argument_list"
                    );
                self.collect(file, id, k, outer, code, out);
                continue;
            };
            let tid = base + out.len();
            let name = field(k, "name");
            let mut supers = vec![];
            if kind == Kind::Anonymous
                && let Some(t) = field(n, "type")
            {
                supers.push(span(t))
            }
            for s in kids(k) {
                if matches!(s.kind(), "superclass" | "super_interfaces" | "extends_interfaces") {
                    for t in kids(s) {
                        if t.kind() == "type_list" {
                            supers.extend(kids(t).into_iter().map(span))
                        } else {
                            supers.push(span(t))
                        }
                    }
                }
            }
            let params = field(k, "type_parameters")
                .map(|p| kids(p).iter().map(|p| p.start_byte()).collect())
                .unwrap_or_default();
            let name_text = name.map(|n| text(file, n).to_string()).unwrap_or_default();
            let mut ty = Type {
                file: id,
                at: name.map_or(k.start_byte(), |n| n.start_byte()),
                name: name_text.clone(),
                outer,
                kind,
                params,
                supers,
                fields: vec![],
                methods: vec![],
                nested: vec![],
            };
            if kind == Kind::Record
                && let Some(ps) = field(k, "parameters")
            {
                for p in kids(ps) {
                    let id =
                        field(p, "name").or_else(|| child(p, "variable_declarator").and_then(|v| field(v, "name")));
                    let t = field(p, "type").or_else(|| kids(p).into_iter().find(|t| is_type_node(t.kind())));
                    if let (Some(id), Some(t)) = (id, t) {
                        ty.fields.push(Field {
                            name: text(file, id).into(),
                            at: id.start_byte(),
                            ty: Some(span(t)),
                            dims: usize::from(p.kind() == "spread_parameter"),
                            component: true,
                            constant: false,
                        })
                    }
                }
            }
            let body = if kind == Kind::Anonymous { Some(k) } else { field(k, "body") };
            if let Some(b) = body {
                self.members(file, b, &mut ty)
            }
            for f in &ty.fields {
                if f.component && !ty.methods.iter().any(|m| m.name == f.name && m.params.is_empty()) {
                    ty.methods.push(Method {
                        name: f.name.clone(),
                        at: f.at,
                        params: vec![],
                        varargs: false,
                        ret: f.ty,
                        dims: f.dims,
                        vars: vec![],
                        is_static: false,
                        has_body: true,
                        is_private: false,
                        ctor: false,
                        values: false,
                    });
                }
            }
            if kind == Kind::Enum {
                for (name, n) in [("values", 0), ("valueOf", 1)] {
                    ty.methods.push(Method {
                        name: name.into(),
                        at: usize::MAX,
                        params: vec![(None, 0); n],
                        varargs: false,
                        ret: None,
                        dims: 0,
                        vars: vec![],
                        is_static: true,
                        has_body: true,
                        is_private: false,
                        ctor: false,
                        values: true,
                    });
                }
            }
            file.by_node.insert(k.id(), tid);
            if outer.is_none() && !in_code {
                file.top.push(tid)
            } else if !in_code && kind != Kind::Anonymous {
                let o = &mut out[outer.unwrap() - base];
                o.nested.push((name_text, tid))
            }
            out.push(ty);
            // Members of the body, not the header.
            if let Some(b) = body {
                self.collect(file, id, b, Some(tid), false, out)
            }
        }
    }

    fn members(&self, f: &File, body: Node, ty: &mut Type) {
        for m in kids(body) {
            match m.kind() {
                "enum_body_declarations" => self.members(f, m, ty),
                "enum_constant" => {
                    if let Some(n) = field(m, "name") {
                        ty.fields.push(Field {
                            name: text(f, n).into(),
                            at: n.start_byte(),
                            ty: None,
                            dims: 0,
                            component: false,
                            constant: true,
                        })
                    }
                }
                "field_declaration" | "constant_declaration" => {
                    for d in kids(m) {
                        if d.kind() == "variable_declarator"
                            && let (Some(n), Some(t)) = (field(d, "name"), field(m, "type"))
                        {
                            ty.fields.push(Field {
                                name: text(f, n).into(),
                                at: n.start_byte(),
                                ty: Some(span(t)),
                                dims: dims(d),
                                component: false,
                                constant: false,
                            })
                        }
                    }
                }
                "method_declaration" | "annotation_type_element_declaration" | "constructor_declaration" => {
                    let Some(n) = field(m, "name") else { continue };
                    let mut params = vec![];
                    let mut varargs = false;
                    for p in field(m, "parameters").map(kids).unwrap_or_default() {
                        if p.kind() == "formal_parameter" {
                            params.push((field(p, "type").map(span), dims(p)))
                        }
                        if p.kind() == "spread_parameter" {
                            varargs = true;
                            params.push((kids(p).into_iter().find(|t| is_type_node(t.kind())).map(span), 0))
                        }
                    }
                    let vars = field(m, "type_parameters")
                        .map(|p| kids(p).iter().map(|p| p.start_byte()).collect())
                        .unwrap_or_default();
                    let interface = matches!(ty.kind, Kind::Interface | Kind::Annotation);
                    ty.methods.push(Method {
                        name: text(f, n).into(),
                        at: n.start_byte(),
                        params,
                        varargs,
                        ret: field(m, "type").map(span),
                        dims: dims(m),
                        vars,
                        is_static: has_mod(f, m, "static"),
                        has_body: if interface { field(m, "body").is_some() } else { !has_mod(f, m, "abstract") },
                        is_private: has_mod(f, m, "private"),
                        ctor: m.kind() == "constructor_declaration",
                        values: false,
                    });
                }
                _ => {}
            }
        }
    }

    // ---- types by name

    /// `a.b.C.D`: which leading part is the package is not known.
    fn by_fqn(&mut self, from: FileId, fqn: &str) -> Option<TypeId> {
        let segs: Vec<&str> = fqn.split('.').collect();
        for split in (0..segs.len()).rev() {
            let class = segs[split];
            let rel =
                if split == 0 { format!("{class}.java") } else { format!("{}/{class}.java", segs[..split].join("/")) };
            let Some(file) = self.find_file(from, &rel) else { continue };
            let f = self.files[file].clone();
            let Some(mut t) = f.top.iter().copied().find(|t| self.types[*t].name == class) else { continue };
            if segs[split + 1..].iter().all(|s| match self.member_type(t, s) {
                Some(n) => {
                    t = n;
                    true
                }
                None => false,
            }) {
                return Some(t);
            }
        }
        None
    }

    fn find_file(&mut self, from: FileId, rel: &str) -> Option<FileId> {
        let src = self.src;
        if src.is_in_jar(&self.files[from].path, rel) {
            let path = src.jars.source(&self.files[from].path, rel, &src.dependencies)?;
            return self.load(&path.to_string_lossy(), false);
        }
        match src.visible_from(&self.files[from].path, rel) {
            Visible::One(path) => return self.load(path, true),
            Visible::Ambiguous => {
                self.ambiguous.insert((from, rel.to_string()));
                return None;
            }
            Visible::None => {}
        }
        if !self.lib_paths.contains_key(rel) {
            let found = src.archived.source(&self.files[from].path, rel).filter(|path| !src.jars.is_in_jar(path));
            let found = found.or_else(|| (src.library)(rel));
            let found = found.map(|path| path.to_string_lossy().into_owned());
            self.lib_paths.insert(rel.into(), found);
        }
        let p = self.lib_paths[rel].clone()?;
        self.load(&p, false)
    }

    pub(crate) fn member_type(&mut self, t: TypeId, name: &str) -> Option<TypeId> {
        let ty = self.types[t].clone();
        if let Some((_, id)) = ty.nested.iter().find(|(n, _)| n == name) {
            return Some(*id);
        }
        self.supers(t).iter().find_map(|s| match s {
            Ty::Class(s, _) => self.member_type(*s, name),
            _ => None,
        })
    }

    pub(crate) fn type_name(&mut self, fid: FileId, at: Node, name: &str) -> TypeName {
        let f = self.files[fid].clone();
        let mut prev = at;
        let mut cur = at.parent();
        while let Some(n) = cur {
            match n.kind() {
                "block" | "switch_block_statement_group" | "constructor_body" => {
                    for k in kids(n) {
                        if type_kind(k.kind()).is_some() && field(k, "name").is_some_and(|x| text(&f, x) == name) {
                            return TypeName::Type(f.by_node[&k.id()]);
                        }
                    }
                }
                "method_declaration" | "constructor_declaration" => {
                    if let Some(v) = self.type_var(&f, n, name) {
                        return TypeName::Var(fid, v);
                    }
                }
                _ => {
                    if let Some(t) = f.by_node.get(&n.id()).copied() {
                        if let Some(v) = self.type_var(&f, n, name) {
                            return TypeName::Var(fid, v);
                        }
                        let header = matches!(
                            prev.kind(),
                            "superclass"
                                | "super_interfaces"
                                | "extends_interfaces"
                                | "type_parameters"
                                | "permits"
                                | "modifiers"
                        );
                        if self.types[t].name == name {
                            return TypeName::Type(t);
                        }
                        if !header && let Some(m) = self.member_type(t, name) {
                            return TypeName::Type(m);
                        }
                    }
                }
            }
            prev = n;
            cur = n.parent();
        }
        let key = (fid, name.to_string());
        if let Some(r) = self.names.get(&key) {
            return r.clone();
        }
        let r = self.top_name(fid, &f, name);
        self.names.insert(key, r.clone());
        r
    }

    fn type_var(&self, f: &File, n: Node, name: &str) -> Option<usize> {
        kids(field(n, "type_parameters")?)
            .into_iter()
            .find(|p| child(*p, "type_identifier").is_some_and(|x| text(f, x) == name))
            .map(|p| p.start_byte())
    }

    fn top_name(&mut self, fid: FileId, f: &File, name: &str) -> TypeName {
        for i in &f.imports {
            if !i.wildcard && i.path.rsplit('.').next() == Some(name) {
                if let Some(t) = self.by_fqn(fid, &i.path) {
                    return TypeName::Type(t);
                }
                if !i.is_static {
                    return TypeName::Lib;
                }
            }
        }
        if let Some(t) = f.top.iter().find(|t| self.types[**t].name == name) {
            return TypeName::Type(*t);
        }
        let qualified = |p: &str| if p.is_empty() { name.to_string() } else { format!("{p}.{name}") };
        if let Some(t) = self.by_fqn(fid, &qualified(&f.package)) {
            return TypeName::Type(t);
        }
        for i in &f.imports {
            if i.wildcard
                && let Some(t) = self.by_fqn(fid, &qualified(&i.path))
            {
                return TypeName::Type(t);
            }
        }
        if let Some(t) = self.by_fqn(fid, &format!("java.lang.{name}")) {
            return TypeName::Type(t);
        }
        TypeName::None
    }

    pub(crate) fn lang(&mut self, name: &str) -> Ty {
        match self.by_fqn(0, &format!("java.lang.{name}")) {
            Some(t) => Ty::Class(t, vec![]),
            None => Ty::Lib,
        }
    }

    fn ty_of_node(&mut self, fid: FileId, n: Node) -> Ty {
        let f = self.files[fid].clone();
        match n.kind() {
            "type_identifier" | "identifier" => match self.type_name(fid, n, text(&f, n)) {
                TypeName::Type(t) => Ty::Class(t, vec![]),
                TypeName::Var(f, o) => Ty::Var(f, o),
                TypeName::Lib => Ty::Lib,
                TypeName::None => Ty::Unknown,
            },
            "scoped_type_identifier" | "scoped_identifier" | "field_access" => match self.scoped_type(fid, &f, n) {
                Recv::Static(t) => Ty::Class(t, vec![]),
                Recv::LibStatic | Recv::Package(_) => Ty::Lib,
                _ => Ty::Unknown,
            },
            "generic_type" => {
                let k = kids(n);
                let base = self.ty_of_node(fid, k[0]);
                let args: Vec<Ty> = k
                    .iter()
                    .find(|a| a.kind() == "type_arguments")
                    .map(|a| kids(*a))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|a| self.ty_of_node(fid, a))
                    .collect();
                match base {
                    Ty::Class(t, _) => Ty::Class(t, args),
                    b => b,
                }
            }
            "wildcard" => {
                self.wildcards += 1;
                match kids(n).into_iter().rfind(|k| is_type_node(k.kind())) {
                    Some(k) => self.ty_of_node(fid, k),
                    None => self.lang("Object"),
                }
            }
            "array_type" => {
                let e = field(n, "element").map(|e| self.ty_of_node(fid, e)).unwrap_or(Ty::Unknown);
                (0..dims(n).max(1)).fold(e, |t, _| Ty::Array(Box::new(t)))
            }
            "annotated_type" => kids(n).last().map(|k| self.ty_of_node(fid, *k)).unwrap_or(Ty::Unknown),
            "integral_type" | "floating_point_type" => {
                NUMS.iter().find(|p| **p == text(&f, n)).map_or(Ty::Unknown, |p| Ty::Prim(p))
            }
            "boolean_type" => Ty::Prim("boolean"),
            "void_type" => Ty::Void,
            _ => Ty::Unknown,
        }
    }

    fn scoped_type(&mut self, fid: FileId, f: &File, n: Node) -> Recv {
        match n.kind() {
            "type_identifier" | "identifier" => match self.type_name(fid, n, text(f, n)) {
                TypeName::Type(t) => Recv::Static(t),
                TypeName::Lib => Recv::LibStatic,
                TypeName::Var(..) => Recv::Unknown,
                TypeName::None => Recv::Package(text(f, n).into()),
            },
            "generic_type" => self.scoped_type(fid, f, kids(n)[0]),
            _ => {
                let k: Vec<_> = kids(n).into_iter().filter(|k| !k.kind().contains("annotation")).collect();
                if k.len() < 2 {
                    return Recv::Unknown;
                }
                let last = text(f, k[k.len() - 1]).to_string();
                match self.scoped_type(fid, f, k[0]) {
                    Recv::Static(t) => self.member_type(t, &last).map_or(Recv::Unknown, Recv::Static),
                    Recv::Package(p) => self.in_package(fid, p, &last),
                    r => r,
                }
            }
        }
    }
    fn in_package(&mut self, fid: FileId, p: String, name: &str) -> Recv {
        let q = format!("{p}.{name}");
        match self.by_fqn(fid, &q) {
            Some(t) => Recv::Static(t),
            None => Recv::Package(q),
        }
    }

    // ---- type relations

    pub(crate) fn supers(&mut self, t: TypeId) -> Rc<Vec<Ty>> {
        if let Some(s) = self.supers.get(&t) {
            return s.clone();
        }
        self.supers.insert(t, Rc::new(vec![]));
        let ty = self.types[t].clone();
        let f = self.files[ty.file].clone();
        let mut out: Vec<Ty> = vec![];
        if ty.kind == Kind::Anonymous && ty.supers.is_empty() {
            out.push(Ty::Class(ty.outer.unwrap(), vec![]))
        }
        for s in &ty.supers {
            let n = node(&f, *s);
            let mut st = self.ty_of_node(ty.file, n);
            if ty.kind == Kind::Anonymous
                && let Ty::Class(id, args) = &st
                && args.is_empty()
                && !self.types[*id].params.is_empty()
            {
                // `new Foo<>() {}` takes its arguments from the target.
                if let Some(o) =
                    n.parent().and_then(|p| if p.kind() == "object_creation_expression" { Some(p) } else { p.parent() })
                    && let Ty::Class(tid, targs) = self.target(ty.file, o)
                    && tid == *id
                {
                    st = Ty::Class(tid, targs)
                }
            }
            out.push(st);
        }
        let own = self.this_ty(t);
        match ty.kind {
            Kind::Enum => {
                if let Ty::Class(e, _) = self.lang("Enum") {
                    out.push(Ty::Class(e, vec![own]))
                } else {
                    out.push(Ty::Lib)
                }
            }
            Kind::Record => {
                let r = self.lang("Record");
                out.push(r)
            }
            Kind::Annotation => {
                let r = self.by_fqn(ty.file, "java.lang.annotation.Annotation");
                out.push(r.map_or(Ty::Lib, |t| Ty::Class(t, vec![])))
            }
            _ => {}
        }
        let object = self.lang("Object");
        let no_class = !out.iter().any(|s| {
            matches!(s, Ty::Class(c, _) if !matches!(self.types[*c].kind, Kind::Interface | Kind::Annotation))
                || matches!(s, Ty::Lib | Ty::Unknown)
        });
        if no_class && !matches!(&object, Ty::Class(o, _) if *o == t) {
            out.push(object)
        }
        let out = Rc::new(out);
        self.supers.insert(t, out.clone());
        out
    }

    fn this_ty(&self, t: TypeId) -> Ty {
        let ty = &self.types[t];
        Ty::Class(t, ty.params.iter().map(|p| Ty::Var(ty.file, *p)).collect())
    }
    fn map_of(&self, t: TypeId, args: &[Ty]) -> Map {
        let ty = &self.types[t];
        ty.params
            .iter()
            .enumerate()
            .map(|(i, p)| ((ty.file, *p), args.get(i).cloned().unwrap_or(Ty::Unknown)))
            .collect()
    }
    fn subst(&self, t: &Ty, m: &Map) -> Ty {
        match t {
            Ty::Var(f, o) => m.get(&(*f, *o)).cloned().unwrap_or_else(|| t.clone()),
            Ty::Class(c, a) => Ty::Class(*c, a.iter().map(|a| self.subst(a, m)).collect()),
            Ty::Array(e) => Ty::Array(Box::new(self.subst(e, m))),
            _ => t.clone(),
        }
    }
    fn bound(&mut self, t: &Ty) -> Ty {
        let mut t = t.clone();
        for _ in 0..8 {
            let Ty::Var(f, o) = t else { return t };
            let file = self.files[f].clone();
            let mut p = node(&file, Span(o, o + 1));
            while p.kind() != "type_parameter" {
                let Some(q) = p.parent() else { return Ty::Unknown };
                p = q
            }
            t = match child(p, "type_bound") {
                Some(b) => self.ty_of_node(f, kids(b)[0]),
                None => self.lang("Object"),
            };
        }
        t
    }
    /// `t` seen as its supertype `target`; the gap says what is unknown above it.
    fn as_super(&mut self, t: &Ty, target: TypeId) -> (Option<Vec<Ty>>, Gap) {
        self.as_super_in(t, target, 0)
    }
    fn as_super_in(&mut self, t: &Ty, target: TypeId, depth: usize) -> (Option<Vec<Ty>>, Gap) {
        let t = self.bound(t);
        let Ty::Class(c, args) = &t else {
            return (
                None,
                match t {
                    Ty::Lib => Gap::Lib,
                    Ty::Unknown => Gap::Unknown,
                    _ => Gap::None,
                },
            );
        };
        if *c == target {
            return (Some(args.clone()), Gap::None);
        }
        if depth > 20 {
            return (None, Gap::Unknown);
        }
        let map = self.map_of(*c, args);
        let mut gap = Gap::None;
        for s in self.supers(*c).iter() {
            let s = self.subst(s, &map);
            let (r, g) = self.as_super_in(&s, target, depth + 1);
            if r.is_some() {
                return (r, Gap::None);
            }
            if g != Gap::None && gap != Gap::Unknown {
                gap = g
            }
        }
        (None, gap)
    }

    pub(crate) fn find_field(&mut self, t: TypeId, name: &str) -> Result<(TypeId, usize), Gap> {
        let ty = self.types[t].clone();
        if let Some(i) = ty.fields.iter().position(|f| f.name == name) {
            return Ok((t, i));
        }
        let mut gap = Gap::None;
        for s in self.supers(t).iter() {
            match s {
                Ty::Class(s, _) => match self.find_field(*s, name) {
                    Ok(r) => return Ok(r),
                    Err(g) => {
                        if g != Gap::None && gap != Gap::Unknown {
                            gap = g
                        }
                    }
                },
                Ty::Lib => {
                    if gap == Gap::None {
                        gap = Gap::Lib
                    }
                }
                _ => gap = Gap::Unknown,
            }
        }
        Err(gap)
    }
    fn field_ty(&mut self, recv: &Ty, (t, i): (TypeId, usize)) -> Ty {
        let ty = self.types[t].clone();
        let f = &ty.fields[i];
        if f.constant {
            return Ty::Class(t, vec![]);
        }
        let file = self.files[ty.file].clone();
        let base = self.ty_of_node(ty.file, node(&file, f.ty.unwrap()));
        let base = (0..f.dims).fold(base, |t, _| Ty::Array(Box::new(t)));
        let args = self.as_super(recv, t).0.unwrap_or_default();
        let m = self.map_of(t, &args);
        self.subst(&base, &m)
    }

    pub(crate) fn find_methods(
        &mut self,
        t: TypeId,
        name: &str,
        seen: &mut HashSet<TypeId>,
        out: &mut Vec<MethodId>,
    ) -> Gap {
        if !seen.insert(t) {
            return Gap::None;
        }
        let ty = self.types[t].clone();
        out.extend(ty.methods.iter().enumerate().filter(|(_, m)| m.name == name && !m.ctor).map(|(i, _)| (t, i)));
        let mut gap = Gap::None;
        for s in self.supers(t).iter() {
            let g = match s {
                Ty::Class(s, _) => self.find_methods(*s, name, seen, out),
                Ty::Lib => Gap::Lib,
                _ => Gap::Unknown,
            };
            if g != Gap::None && gap != Gap::Unknown {
                gap = g
            }
        }
        gap
    }

    pub(crate) fn param_ty(&mut self, (t, i): MethodId, p: usize) -> Ty {
        let ty = self.types[t].clone();
        let m = &ty.methods[i];
        let Some((sp, d)) = m.params.get(p) else { return Ty::Unknown };
        let Some(sp) = sp else { return self.lang("String") };
        let file = self.files[ty.file].clone();
        let base = self.ty_of_node(ty.file, node(&file, *sp));
        (0..*d).fold(base, |t, _| Ty::Array(Box::new(t)))
    }
    /// The type of argument `p` of `n`: the element type for a variable argument.
    fn arg_param(&mut self, id: MethodId, p: usize, spread: bool) -> Ty {
        let (count, varargs) = {
            let m = &self.types[id.0].methods[id.1];
            (m.params.len(), m.varargs)
        };
        if varargs && p + 1 >= count {
            let t = self.param_ty(id, count - 1);
            return if spread { t } else { Ty::Array(Box::new(t)) };
        }
        self.param_ty(id, p)
    }
    fn ret_ty(&mut self, (t, i): MethodId) -> Ty {
        let ty = self.types[t].clone();
        let m = &ty.methods[i];
        if m.values {
            let e = Ty::Class(t, vec![]);
            return if m.params.is_empty() { Ty::Array(Box::new(e)) } else { e };
        }
        let Some(sp) = m.ret else { return Ty::Void };
        let file = self.files[ty.file].clone();
        let base = self.ty_of_node(ty.file, node(&file, sp));
        (0..m.dims).fold(base, |t, _| Ty::Array(Box::new(t)))
    }

    fn erased_eq(&mut self, a: &Ty, b: &Ty) -> bool {
        match (self.bound(a), self.bound(b)) {
            (Ty::Class(a, _), Ty::Class(b, _)) => a == b,
            (Ty::Array(a), Ty::Array(b)) => self.erased_eq(&a, &b),
            (Ty::Unknown | Ty::Lib, _) | (_, Ty::Unknown | Ty::Lib) => true,
            (a, b) => a == b,
        }
    }
    /// Whether `m` overrides or is the same as `o`, seen from `recv`.
    pub(crate) fn overrides(&mut self, m: MethodId, o: MethodId) -> bool {
        if m == o {
            return true;
        }
        let (a, b) = (self.types[m.0].clone(), self.types[o.0].clone());
        let (ma, mb) = (&a.methods[m.1], &b.methods[o.1]);
        if ma.name != mb.name || ma.params.len() != mb.params.len() || ma.is_static || mb.is_static || mb.is_private {
            return false;
        }
        let own = self.this_ty(m.0);
        let Some(args) = self.as_super(&own, o.0).0 else { return false };
        let map = self.map_of(o.0, &args);
        (0..ma.params.len()).all(|p| {
            let (x, y) = (self.param_ty(m, p), self.param_ty(o, p));
            let y = self.subst(&y, &map);
            self.erased_eq(&x, &y)
        })
    }

    /// Whether `id` names `of` as its supertype.
    /// The simple names of what a type extends and implements, as it is written.
    pub(crate) fn supertype_names(&self, id: TypeId) -> impl Iterator<Item = &str> {
        let ty = &self.types[id];
        let text = &self.files[ty.file].text;
        ty.supers.iter().map(|span| {
            let written = text[span.0..span.1].split('<').next().unwrap_or_default();
            written.rsplit('.').next().unwrap_or_default().trim()
        })
    }

    pub(crate) fn extends(&mut self, id: TypeId, of: TypeId) -> bool {
        // Finding out what the names mean may lead to many files.
        let name = &self.types[of].name;
        let is_named = self.supertype_names(id).any(|written| written.ends_with(name.as_str()));
        (is_named || self.types[id].supers.is_empty())
            && self.supers(id).iter().any(|ty| matches!(ty, Ty::Class(found, _) if *found == of))
    }

    /// Whether code in the file met a package path that several modules have.
    pub(crate) fn is_ambiguous(&self, file: FileId) -> bool {
        self.ambiguous.iter().any(|(from, _)| *from == file)
    }

    /// Whether `a` and `b` have the same name and parameters in `seen_from`, which inherits both.
    pub(crate) fn same_signature(&mut self, seen_from: TypeId, a: MethodId, b: MethodId) -> Option<bool> {
        if self.types[a.0].methods[a.1].name != self.types[b.0].methods[b.1].name {
            return Some(false);
        }
        self.same_parameters(seen_from, a, b)
    }
    pub(crate) fn same_parameters(&mut self, seen_from: TypeId, a: MethodId, b: MethodId) -> Option<bool> {
        let (ta, tb) = (self.types[a.0].clone(), self.types[b.0].clone());
        let (ma, mb) = (&ta.methods[a.1], &tb.methods[b.1]);
        if ma.params.len() != mb.params.len() {
            return Some(false);
        }
        let own = self.this_ty(seen_from);
        let mut maps = vec![];
        for id in [a, b] {
            let args = self.as_super(&own, id.0).0?;
            maps.push(self.map_of(id.0, &args))
        }
        let mut same = Some(true);
        for p in 0..ma.params.len() {
            let (x, y) = (self.param_ty(a, p), self.param_ty(b, p));
            let (x, y) = (self.subst(&x, &maps[0]), self.subst(&y, &maps[1]));
            let known =
                !matches!(self.bound(&x), Ty::Unknown | Ty::Lib) && !matches!(self.bound(&y), Ty::Unknown | Ty::Lib);
            // Types without sources: the same name is the same type.
            let written = |ty: &Type, m: &Method| {
                m.params[p]
                    .0
                    .map(|sp| self.files[ty.file].text[sp.0..sp.1].split('<').next().unwrap_or_default().to_string())
            };
            if known {
                if !self.erased_eq(&x, &y) {
                    return Some(false);
                }
            } else if x == Ty::Lib && y == Ty::Lib {
                if written(&ta, ma) != written(&tb, mb) {
                    return Some(false);
                }
            } else {
                same = None
            }
        }
        same
    }

    /// The one abstract method of a functional interface: what it takes and gives.
    fn functional(&mut self, t: &Ty) -> Option<(Vec<Ty>, Ty)> {
        let Ty::Class(c, args) = self.bound(t) else { return None };
        if self.types[c].kind != Kind::Interface {
            return None;
        }
        let mut queue = vec![Ty::Class(c, args)];
        let mut seen = HashSet::default();
        let mut found: Vec<(MethodId, Map)> = vec![];
        // Methods that an interface below has, maybe with a default body.
        let mut overridden: HashSet<(String, usize)> = HashSet::default();
        while let Some(q) = queue.pop() {
            let Ty::Class(c, args) = q else {
                if matches!(q, Ty::Lib | Ty::Unknown) {
                    return None;
                }
                continue;
            };
            let ty = self.types[c].clone();
            if ty.kind != Kind::Interface || !seen.insert(c) {
                continue;
            }
            let map = self.map_of(c, &args);
            for (i, m) in ty.methods.iter().enumerate() {
                let of_object =
                    matches!((m.name.as_str(), m.params.len()), ("equals", 1) | ("hashCode" | "toString", 0));
                if !m.has_body && !m.is_static && !of_object && !overridden.contains(&(m.name.clone(), m.params.len()))
                {
                    found.push(((c, i), map.clone()))
                }
            }
            let instance = ty.methods.iter().filter(|m| !m.is_static);
            overridden.extend(instance.map(|m| (m.name.clone(), m.params.len())));
            for s in self.supers(c).iter() {
                queue.push(self.subst(s, &map))
            }
        }
        let [(id, map)] = &found[..] else { return None };
        let n = self.types[id.0].methods[id.1].params.len();
        let params = (0..n)
            .map(|p| {
                let t = self.param_ty(*id, p);
                self.subst(&t, map)
            })
            .collect();
        let ret = self.ret_ty(*id);
        Some((params, self.subst(&ret, map)))
    }

    /// The simple names of the class of an argument and of everything above it, if all of it is known.
    fn names_above(&mut self, t: &Ty) -> Option<HashSet<String>> {
        let object = || ["Object", "Cloneable", "Serializable"].map(String::from).into_iter().collect();
        let mut queue = match self.bound(t) {
            Ty::Prim(name) => vec![self.lang(boxed(name))],
            Ty::Array(_) => return Some(object()),
            class @ Ty::Class(..) => vec![class],
            _ => return None,
        };
        let mut seen = HashSet::default();
        let mut names = HashSet::from_iter(["Object".to_string()]);
        while let Some(ty) = queue.pop() {
            let Ty::Class(id, _) = ty else { return None };
            if seen.insert(id) {
                names.insert(self.types[id].name.clone());
                queue.extend(self.supers(id).iter().cloned());
            }
        }
        Some(names)
    }

    /// The class that parameter `p` is written as, if it is one: no type parameter, array or variable argument.
    fn written_class(&self, (t, i): MethodId, p: usize) -> Option<String> {
        let ty = &self.types[t];
        let method = &ty.methods[i];
        let (Some(span), 0) = method.params.get(p)? else { return None };
        if method.varargs && p + 1 == method.params.len() {
            return None;
        }
        let file = &self.files[ty.file];
        let mut written = node(file, *span);
        while matches!(written.kind(), "annotated_type" | "generic_type" | "scoped_type_identifier") {
            let parts = kids(written);
            let is_name = |part: &&Node| matches!(part.kind(), "type_identifier" | "scoped_type_identifier");
            written = match written.kind() {
                "scoped_type_identifier" => *parts.iter().rfind(is_name)?,
                "generic_type" => *parts.iter().find(is_name)?,
                _ => *parts.last()?,
            };
        }
        if written.kind() != "type_identifier" {
            return None;
        }
        let name = text(file, written);
        let mut around = written.parent();
        while let Some(node) = around {
            let parameters = child(node, "type_parameters").map(kids).unwrap_or_default();
            if parameters.into_iter().any(|parameter| kids(parameter).iter().any(|it| text(file, *it) == name)) {
                return None;
            }
            around = node.parent();
        }
        Some(name.to_string())
    }

    /// Whether a lambda or method reference that fits one of two functional interfaces also fits the other.
    fn same_function(&mut self, a: &Ty, b: &Ty) -> bool {
        let (Some((params_a, ret_a)), Some((params_b, ret_b))) = (self.functional(a), self.functional(b)) else {
            return false;
        };
        let known = |ty: &Ty| !matches!(ty, Ty::Unknown | Ty::Lib);
        let same = |index: &mut Self, a: &Ty, b: &Ty| known(a) && known(b) && index.erased_eq(a, b);
        params_a.len() == params_b.len()
            && params_a.iter().zip(&params_b).all(|(a, b)| same(self, a, b))
            && same(self, &ret_a, &ret_b)
    }

    /// Some(true) if an argument of type `a` fits, None if it is not known.
    fn fits(&mut self, p: &Ty, a: &Ty, strict: bool) -> Option<bool> {
        match (p, a) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => None,
            (_, Ty::Void) => Some(false),
            (Ty::Prim(_), Ty::Null) => Some(false),
            (_, Ty::Null) => Some(true),
            (Ty::Prim(p), Ty::Prim(a)) => Some(
                p == a || {
                    let r = |x: &str| NUMS.iter().position(|n| *n == x);
                    match (r(p), r(a)) {
                        (Some(p), Some(a)) => p > a && !(NUMS[p] == "char") && !(NUMS[a] == "char" && p < 3),
                        _ => false,
                    }
                },
            ),
            (Ty::Var(..), Ty::Prim(b)) => {
                if strict {
                    return Some(false);
                }
                let b = self.lang(boxed(b));
                self.fits(p, &b, true)
            }
            (Ty::Var(..), _) => {
                let b = self.bound(p);
                if b == *p {
                    return None;
                }
                match b {
                    Ty::Class(c, _) => self.fits(&Ty::Class(c, vec![]), a, strict),
                    _ => None,
                }
            }
            (Ty::Class(..) | Ty::Lib, Ty::Prim(x)) => {
                if strict {
                    return Some(false);
                }
                let b = self.lang(boxed(x));
                self.fits(p, &b, true)
            }
            (Ty::Prim(_), Ty::Class(c, _)) => {
                if strict {
                    return Some(false);
                }
                match unboxed(&self.types[*c].name.clone()) {
                    Some(u) => self.fits(p, &Ty::Prim(u), true),
                    None => Some(false),
                }
            }
            (Ty::Prim(_), Ty::Array(_)) | (Ty::Array(_), Ty::Prim(_)) => Some(false),
            (Ty::Prim(_), _) => None,
            // An `int[]` is no `long[]`.
            (Ty::Array(p), Ty::Array(a)) if matches!((&**p, &**a), (Ty::Prim(_), Ty::Prim(_))) => Some(p == a),
            (Ty::Array(p), Ty::Array(a)) => self.fits(p, a, true),
            (Ty::Array(_), Ty::Class(..)) => Some(false),
            (Ty::Class(c, _), Ty::Array(_)) => {
                Some(matches!(self.types[*c].name.as_str(), "Object" | "Cloneable" | "Serializable"))
            }
            (Ty::Class(c, _), _) => {
                let (r, g) = self.as_super(a, *c);
                if r.is_some() {
                    Some(true)
                } else if g == Gap::None {
                    Some(false)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn is_functional_arg(n: Node) -> bool {
        matches!(n.kind(), "lambda_expression" | "method_reference")
    }
    fn lambda_fits(&mut self, fid: FileId, p: &Ty, n: Node) -> Option<bool> {
        if matches!(p, Ty::Var(..) | Ty::Unknown | Ty::Lib) {
            return None;
        }
        let Some((params, ret)) = self.functional(p) else {
            return if matches!(p, Ty::Class(c, _) if self.types[*c].kind != Kind::Interface)
                || matches!(p, Ty::Prim(_) | Ty::Array(_))
            {
                Some(false)
            } else {
                None
            };
        };
        if n.kind() != "lambda_expression" {
            return None;
        }
        let f = self.files[fid].clone();
        let ps = field(n, "parameters")?;
        let count = if ps.kind() == "identifier" { 1 } else { kids(ps).len() };
        if count != params.len() {
            return Some(false);
        }
        let body = field(n, "body")?;
        if body.kind() == "block" {
            fn returns(n: Node) -> Option<bool> {
                if n.kind() == "return_statement" {
                    return Some(!kids(n).is_empty());
                }
                if matches!(n.kind(), "lambda_expression" | "class_body") {
                    return None;
                }
                kids(n).into_iter().find_map(returns)
            }
            match returns(body) {
                Some(true) if ret == Ty::Void => return Some(false),
                Some(false) if ret != Ty::Void => return Some(false),
                None if ret != Ty::Void
                    && !kids(body).last().is_some_and(|l| {
                        matches!(
                            l.kind(),
                            "throw_statement"
                                | "while_statement"
                                | "try_statement"
                                | "switch_expression"
                                | "expression_statement"
                                | "if_statement"
                        )
                    }) =>
                {
                    return Some(false);
                }
                None if ret != Ty::Void && !text(&f, body).contains("throw ") => return Some(false),
                _ => {}
            }
        } else if ret == Ty::Void
            && !matches!(
                body.kind(),
                "method_invocation" | "object_creation_expression" | "assignment_expression" | "update_expression"
            )
        {
            return Some(false);
        }
        None
    }

    /// Which of `found` a call with these arguments means.
    fn select(&mut self, fid: FileId, found: Vec<MethodId>, recv: &Ty, args: &[Node]) -> (Vec<MethodId>, bool, bool) {
        let n = args.len();
        let count = |s: &Self, id: MethodId| {
            let m = &s.types[id.0].methods[id.1];
            (m.params.len(), m.varargs)
        };
        let fixed: Vec<_> = found.iter().copied().filter(|id| count(self, *id).0 == n).collect();
        let spread: Vec<_> = found
            .iter()
            .copied()
            .filter(|id| {
                let (c, v) = count(self, *id);
                v && n + 1 >= c
            })
            .collect();
        let known: Vec<Option<HashSet<String>>> = args
            .iter()
            .map(|arg| {
                if found.len() == 1 || Self::is_functional_arg(*arg) {
                    return None;
                }
                let ty = self.ty(fid, *arg);
                self.names_above(&ty)
            })
            .collect();
        // Tells without reading what every overload of a method such as `assertThat` takes.
        let cannot_fit = |s: &Self, id: MethodId| {
            let written = |(i, names): (usize, &Option<HashSet<String>>)| {
                Some(!names.as_ref()?.contains(&s.written_class(id, i)?))
            };
            known.iter().enumerate().any(|it| written(it) == Some(true))
        };
        let fixed: Vec<_> = fixed.into_iter().filter(|id| !cannot_fit(self, *id)).collect();
        let spread: Vec<_> = spread.into_iter().filter(|id| !cannot_fit(self, *id)).collect();
        for (phase, cands) in [(0, &fixed), (1, &fixed), (2, &spread)] {
            let cands = self.without_overridden(cands);
            if cands.is_empty() {
                continue;
            }
            if phase < 2 && cands.len() == 1 && spread.iter().all(|s| cands.contains(s)) {
                return (cands, true, false);
            }
            let mut yes = vec![];
            let mut maybe = vec![];
            // Only whether lambdas and method references fit isn't known.
            let mut only_functional = true;
            for id in cands {
                let args_of = self.as_super(recv, id.0).0.unwrap_or_default();
                let map = self.map_of(id.0, &args_of);
                let mut all = Some(true);
                let mut functional = true;
                for (i, a) in args.iter().enumerate() {
                    let p = self.arg_param(id, i, phase == 2);
                    let p = self.subst(&p, &map);
                    let fit = if Self::is_functional_arg(*a) {
                        self.lambda_fits(fid, &p, *a)
                    } else {
                        let t = self.ty(fid, *a);
                        self.fits(&p, &t, phase == 0)
                    };
                    match fit {
                        Some(false) => {
                            all = Some(false);
                            break;
                        }
                        None => {
                            all = None;
                            functional &= Self::is_functional_arg(*a);
                        }
                        _ => {}
                    }
                }
                match all {
                    Some(true) => yes.push(id),
                    None => {
                        maybe.push(id);
                        only_functional &= functional;
                    }
                    _ => {}
                }
            }
            if yes.is_empty() && maybe.is_empty() {
                continue;
            }
            if yes.len() + maybe.len() == 1 {
                let exact = !yes.is_empty()
                    || phase == 2
                    || (phase == 1 && spread.is_empty())
                    || (phase == 0 && spread.is_empty())
                    || found.len() == 1;
                return (if yes.is_empty() { maybe } else { yes }, exact, phase == 2);
            }
            let all: Vec<_> = yes.iter().chain(&maybe).copied().collect();
            // The one whose parameters all fit the others'.
            let best: Vec<_> = all
                .iter()
                .copied()
                .filter(|a| {
                    all.iter().all(|b| {
                        a == b
                            || (0..n).all(|i| {
                                let (x, y) = (self.arg_param(*a, i, phase == 2), self.arg_param(*b, i, phase == 2));
                                if x == y {
                                    return true;
                                }
                                let (x, y) = (
                                    if let Ty::Var(..) = x { self.bound(&x) } else { x },
                                    if let Ty::Var(..) = y { self.bound(&y) } else { y },
                                );
                                self.fits(&y, &x, true) == Some(true)
                                    && (!Self::is_functional_arg(args[i]) || self.same_function(&x, &y))
                            })
                    })
                })
                .collect();
            if (maybe.is_empty() || only_functional) && best.len() == 1 {
                return (best, true, phase == 2);
            }
            return (all, false, phase == 2);
        }
        (found, false, false)
    }
    fn without_overridden(&mut self, c: &[MethodId]) -> Vec<MethodId> {
        let mut out: Vec<MethodId> = vec![];
        for id in c {
            if !out.iter().any(|o| self.overrides(*o, *id))
                && !c.iter().any(|o| o != id && self.overrides(*o, *id) && !self.overrides(*id, *o))
            {
                out.push(*id)
            }
        }
        out
    }

    // ---- expressions

    fn enclosing(&self, f: &File, n: Node) -> Vec<TypeId> {
        let mut out = vec![];
        let mut cur = Some(n);
        let mut prev: Option<Node> = None;
        while let Some(n) = cur {
            // The arguments of `new Foo(..) { }` and a type's header are outside of it.
            if let Some(t) = f.by_node.get(&n.id())
                && prev.is_some_and(|p| self.types[*t].kind == Kind::Anonymous || is_body(p.kind()))
            {
                out.push(*t)
            }
            prev = Some(n);
            cur = n.parent();
        }
        out
    }

    pub(crate) fn variable(&mut self, fid: FileId, at: Node, name: &str) -> Variable {
        let f = self.files[fid].clone();
        let named = |n: Node| field(n, "name").filter(|x| text(&f, *x) == name).map(|x| x.start_byte());
        let declared = |n: Node, before: usize| {
            kids(n).into_iter().filter(|d| d.kind() == "variable_declarator" && d.start_byte() < before).find_map(named)
        };
        let param = |ps: Node| -> Option<usize> {
            if ps.kind() == "identifier" {
                return (text(&f, ps) == name).then_some(ps.start_byte());
            }
            kids(ps).into_iter().find_map(|p| match p.kind() {
                "identifier" => (text(&f, p) == name).then_some(p.start_byte()),
                "spread_parameter" => child(p, "variable_declarator").and_then(named),
                _ => named(p),
            })
        };
        let mut prev = at;
        let mut cur = at.parent();
        let mut gap = Gap::None;
        while let Some(n) = cur {
            let is = |x: &str| field(n, x).is_some_and(|c| c.id() == prev.id());
            let hit: Option<usize> = match n.kind() {
                "block" | "constructor_body" | "switch_block_statement_group" | "switch_block" => {
                    let mut hit = None;
                    for k in kids(n) {
                        if k.start_byte() >= prev.start_byte() {
                            break;
                        }
                        match k.kind() {
                            "local_variable_declaration" => {
                                if let Some(o) = declared(k, usize::MAX) {
                                    hit = Some(o)
                                }
                            }
                            "switch_block_statement_group" => {
                                for s in kids(k) {
                                    if s.kind() == "local_variable_declaration"
                                        && let Some(o) = declared(s, usize::MAX)
                                    {
                                        hit = Some(o)
                                    }
                                }
                            }
                            "if_statement" | "while_statement" => {
                                if hit.is_none()
                                    && let Some(c) = field(k, "condition")
                                {
                                    hit = patterns(&f, c, name)
                                }
                            }
                            "switch_label" if hit.is_none() => hit = patterns(&f, k, name),
                            _ => {}
                        }
                    }
                    hit
                }
                "local_variable_declaration" => declared(n, prev.start_byte() + 1),
                "for_statement" => {
                    let mut c = n.walk();
                    n.children_by_field_name("init", &mut c)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .find_map(
                            |i| if i.kind() == "local_variable_declaration" { declared(i, usize::MAX) } else { None },
                        )
                        .or_else(|| {
                            if is("body") || is("update") { patterns(&f, field(n, "condition")?, name) } else { None }
                        })
                }
                "enhanced_for_statement" => {
                    if is("body") {
                        named(n)
                    } else {
                        None
                    }
                }
                "try_with_resources_statement" => {
                    if prev.kind() != "catch_clause" && prev.kind() != "finally_clause" && !is("resources") {
                        field(n, "resources").and_then(|r| kids(r).into_iter().find_map(named))
                    } else {
                        None
                    }
                }
                "resource_specification" => {
                    kids(n).into_iter().filter(|r| r.start_byte() < prev.start_byte()).find_map(named)
                }
                "catch_clause" => child(n, "catch_formal_parameter").and_then(named),
                "lambda_expression" => {
                    if is("body") {
                        field(n, "parameters").and_then(param)
                    } else {
                        None
                    }
                }
                "method_declaration" | "constructor_declaration" => {
                    if is("body") {
                        field(n, "parameters").and_then(param)
                    } else {
                        None
                    }
                }
                "if_statement" | "while_statement" | "ternary_expression" => {
                    if !is("condition") {
                        field(n, "condition").and_then(|c| patterns(&f, c, name))
                    } else {
                        None
                    }
                }
                "binary_expression" => {
                    if is("right") {
                        field(n, "left").and_then(|c| patterns(&f, c, name))
                    } else {
                        None
                    }
                }
                "switch_rule" | "switch_label" => {
                    let mut c = n.walk();
                    n.named_children(&mut c)
                        .filter(|k| k.id() != prev.id() && (k.kind() == "switch_label" || k.kind().contains("pattern")))
                        .collect::<Vec<_>>()
                        .into_iter()
                        .find_map(|k| patterns(&f, k, name))
                }
                _ => None,
            };
            if let Some(o) = hit {
                return Variable::Local(o);
            }
            if let Some(t) = f.by_node.get(&n.id()).copied()
                && (is_body(prev.kind()) || self.types[t].kind == Kind::Anonymous)
            {
                match self.find_field(t, name) {
                    Ok((t, i)) => return if gap == Gap::Unknown { Variable::Unknown } else { Variable::Field(t, i) },
                    Err(g) => {
                        if g != Gap::None && gap != Gap::Unknown {
                            gap = g
                        }
                    }
                }
            }
            prev = n;
            cur = n.parent();
        }
        for i in f.imports.iter().filter(|i| i.is_static) {
            let class = if i.wildcard {
                i.path.as_str()
            } else {
                let Some((c, m)) = i.path.rsplit_once('.') else { continue };
                if m != name {
                    continue;
                }
                c
            };
            match self.by_fqn(fid, class) {
                Some(t) => {
                    if let Ok((t, i)) = self.find_field(t, name) {
                        return Variable::Field(t, i);
                    }
                }
                None => {
                    if !i.wildcard {
                        return Variable::Lib;
                    }
                }
            }
        }
        match gap {
            Gap::None => Variable::None,
            Gap::Lib => Variable::Lib,
            Gap::Unknown => Variable::Unknown,
        }
    }

    /// The type of the variable declared at `at`.
    fn local_ty(&mut self, fid: FileId, at: usize) -> Ty {
        let f = self.files[fid].clone();
        let id = node(&f, Span(at, at + 1));
        let id = if id.kind() == "identifier" { id } else { return Ty::Unknown };
        let p = id.parent().unwrap();
        let of = |s: &mut Self, t: Option<Node>, d: usize| {
            t.map(|t| {
                let b = s.ty_of_node(fid, t);
                (0..d).fold(b, |t, _| Ty::Array(Box::new(t)))
            })
            .unwrap_or(Ty::Unknown)
        };
        let is_var = |t: Option<Node>| t.is_some_and(|t| text(&f, t) == "var");
        match p.kind() {
            "variable_declarator" => {
                let d = p.parent().unwrap();
                if d.kind() == "spread_parameter" {
                    let t = kids(d).into_iter().find(|t| is_type_node(t.kind()));
                    return Ty::Array(Box::new(of(self, t, 0)));
                }
                if is_var(field(d, "type")) {
                    return field(p, "value").map(|v| self.ty(fid, v)).unwrap_or(Ty::Unknown);
                }
                of(self, field(d, "type"), dims(p))
            }
            "formal_parameter" => {
                if is_var(field(p, "type")) {
                    return self.lambda_param(fid, id, p.parent().unwrap());
                }
                of(self, field(p, "type"), dims(p))
            }
            "resource" => {
                if is_var(field(p, "type")) {
                    return field(p, "value").map(|v| self.ty(fid, v)).unwrap_or(Ty::Unknown);
                }
                of(self, field(p, "type"), 0)
            }
            "enhanced_for_statement" => {
                if !is_var(field(p, "type")) {
                    return of(self, field(p, "type"), dims(p));
                }
                let v = field(p, "value").map(|v| self.ty(fid, v)).unwrap_or(Ty::Unknown);
                if let Ty::Array(e) = v {
                    return *e;
                }
                let Some(it) = self.by_fqn(fid, "java.lang.Iterable") else { return Ty::Unknown };
                self.as_super(&v, it).0.and_then(|a| a.into_iter().next()).unwrap_or(Ty::Unknown)
            }
            "catch_formal_parameter" => {
                let t = child(p, "catch_type").map(kids).unwrap_or_default();
                if t.len() == 1 {
                    of(self, Some(t[0]), 0)
                } else {
                    match self.by_fqn(fid, "java.lang.Exception") {
                        Some(t) => Ty::Class(t, vec![]),
                        None => Ty::Lib,
                    }
                }
            }
            "instanceof_expression" => of(self, field(p, "right"), 0),
            "type_pattern" | "record_pattern_component" => {
                let t = kids(p).into_iter().find(|t| is_type_node(t.kind()));
                if !is_var(t) {
                    return of(self, t, 0);
                }
                let (Some(body), true) = (p.parent(), p.kind() == "record_pattern_component") else {
                    return Ty::Unknown;
                };
                let i = kids(body).iter().position(|k| k.id() == p.id()).unwrap();
                let Some(rt) = body.parent().and_then(|r| kids(r).into_iter().next()) else { return Ty::Unknown };
                let r = self.ty_of_node(fid, rt);
                let Ty::Class(c, _) = r else { return Ty::Unknown };
                if self.types[c].fields.get(i).is_some_and(|f| f.component) {
                    self.field_ty(&r, (c, i))
                } else {
                    Ty::Unknown
                }
            }
            "lambda_expression" => self.lambda_param(fid, id, p),
            "inferred_parameters" => self.lambda_param(fid, id, p),
            _ => Ty::Unknown,
        }
    }
    fn lambda_param(&mut self, fid: FileId, id: Node, list: Node) -> Ty {
        let (l, i) = if list.kind() == "lambda_expression" {
            (list, 0)
        } else {
            (
                list.parent().unwrap(),
                kids(list)
                    .iter()
                    .position(|k| k.start_byte() <= id.start_byte() && id.end_byte() <= k.end_byte())
                    .unwrap_or(0),
            )
        };
        if l.kind() != "lambda_expression" {
            return Ty::Unknown;
        }
        let t = self.target(fid, l);
        self.functional(&t).and_then(|(p, _)| p.get(i).cloned()).unwrap_or(Ty::Unknown)
    }

    fn receiver(&mut self, fid: FileId, n: Node) -> Recv {
        let f = self.files[fid].clone();
        match n.kind() {
            "identifier" => {
                let name = text(&f, n);
                match self.variable(fid, n, name) {
                    Variable::Local(_) | Variable::Field(..) => Recv::Value(self.ty(fid, n)),
                    Variable::Unknown => Recv::Unknown,
                    v => match self.type_name(fid, n, name) {
                        TypeName::Type(t) => Recv::Static(t),
                        TypeName::Lib => Recv::LibStatic,
                        TypeName::Var(..) => Recv::Unknown,
                        TypeName::None => {
                            if matches!(v, Variable::Lib) {
                                Recv::Unknown
                            } else {
                                Recv::Package(name.into())
                            }
                        }
                    },
                }
            }
            "field_access" => {
                let (Some(o), Some(x)) = (field(n, "object"), field(n, "field")) else { return Recv::Unknown };
                if x.kind() == "this" {
                    return Recv::Value(match self.scoped_type(fid, &f, o) {
                        Recv::Static(t) => self.this_ty(t),
                        _ => Ty::Unknown,
                    });
                }
                let name = text(&f, x);
                match self.receiver(fid, o) {
                    Recv::Package(p) => self.in_package(fid, p, name),
                    Recv::Static(t) => {
                        if self.find_field(t, name).is_ok() {
                            Recv::Value(self.ty(fid, n))
                        } else if let Some(m) = self.member_type(t, name) {
                            Recv::Static(m)
                        } else {
                            Recv::Value(self.ty(fid, n))
                        }
                    }
                    Recv::LibStatic => Recv::Unknown,
                    Recv::Unknown => Recv::Unknown,
                    Recv::Value(_) => Recv::Value(self.ty(fid, n)),
                }
            }
            "scoped_type_identifier" | "type_identifier" | "generic_type" | "scoped_identifier" => {
                self.scoped_type(fid, &f, n)
            }
            "array_type" => Recv::Value(self.ty_of_node(fid, n)),
            _ => Recv::Value(self.ty(fid, n)),
        }
    }

    pub(crate) fn ty(&mut self, fid: FileId, n: Node) -> Ty {
        let key = (fid, n.id());
        if let Some(t) = self.tys.get(&key) {
            return t.clone();
        }
        if self.busy.len() > 200 || !self.busy.insert((0, fid, n.id())) {
            self.guard_hits.set(self.guard_hits.get() + 1);
            return Ty::Unknown;
        }
        let hits = self.guard_hits.get();
        let t = self.ty_inner(fid, n);
        self.busy.remove(&(0, fid, n.id()));
        if self.guard_hits.get() == hits || self.busy.is_empty() {
            self.tys.insert(key, t.clone());
        }
        t
    }

    fn ty_inner(&mut self, fid: FileId, n: Node) -> Ty {
        let f = self.files[fid].clone();
        match n.kind() {
            "string_literal" | "text_block" => self.lang("String"),
            "decimal_integer_literal" | "hex_integer_literal" | "octal_integer_literal" | "binary_integer_literal" => {
                Ty::Prim(if text(&f, n).ends_with(['l', 'L']) { "long" } else { "int" })
            }
            "decimal_floating_point_literal" | "hex_floating_point_literal" => {
                Ty::Prim(if text(&f, n).ends_with(['f', 'F']) { "float" } else { "double" })
            }
            "true" | "false" | "instanceof_expression" => Ty::Prim("boolean"),
            "character_literal" => Ty::Prim("char"),
            "null_literal" => Ty::Null,
            "parenthesized_expression" => kids(n).first().map(|k| self.ty(fid, *k)).unwrap_or(Ty::Unknown),
            "this" => self.enclosing(&f, n).first().map(|t| self.this_ty(*t)).unwrap_or(Ty::Unknown),
            "super" => {
                let Some(t) = self.enclosing(&f, n).first().copied() else { return Ty::Unknown };
                let s = self.supers(t);
                s.iter()
                    .find(|s| !matches!(s, Ty::Class(c, _) if self.types[*c].kind == Kind::Interface))
                    .or(s.first())
                    .cloned()
                    .unwrap_or(Ty::Unknown)
            }
            "class_literal" => {
                let a = kids(n).first().map(|k| self.ty_of_node(fid, *k)).unwrap_or(Ty::Unknown);
                let a = if let Ty::Prim(p) = a { self.lang(boxed(p)) } else { a };
                match self.lang("Class") {
                    Ty::Class(c, _) => Ty::Class(c, vec![a]),
                    t => t,
                }
            }
            "identifier" => match self.variable(fid, n, text(&f, n)) {
                Variable::Local(o) => self.local_ty(fid, o),
                Variable::Field(t, i) => {
                    let recv = self
                        .enclosing(&f, n)
                        .into_iter()
                        .find(|e| {
                            let e = self.this_ty(*e);
                            self.as_super(&e, t).0.is_some()
                        })
                        .map(|e| self.this_ty(e))
                        .unwrap_or(Ty::Unknown);
                    self.field_ty(&recv, (t, i))
                }
                _ => Ty::Unknown,
            },
            "field_access" => {
                let (Some(o), Some(x)) = (field(n, "object"), field(n, "field")) else { return Ty::Unknown };
                if x.kind() == "this" {
                    return match self.receiver(fid, n) {
                        Recv::Value(t) => t,
                        _ => Ty::Unknown,
                    };
                }
                let name = text(&f, x);
                let recv = match self.receiver(fid, o) {
                    Recv::Value(t) => t,
                    Recv::Static(t) => Ty::Class(t, vec![]),
                    _ => return Ty::Unknown,
                };
                match self.bound(&recv) {
                    Ty::Class(c, _) => match self.find_field(c, name) {
                        Ok(id) => self.field_ty(&recv, id),
                        _ => Ty::Unknown,
                    },
                    Ty::Array(_) => Ty::Prim("int"),
                    _ => Ty::Unknown,
                }
            }
            "method_invocation" => self.call_ty(fid, n),
            "object_creation_expression" => {
                if let Some(b) = child(n, "class_body") {
                    return Ty::Class(f.by_node[&b.id()], vec![]);
                }
                let Some(tn) = field(n, "type") else { return Ty::Unknown };
                let t = self.ty_of_node(fid, tn);
                if let Ty::Class(c, a) = &t
                    && a.is_empty()
                    && !self.types[*c].params.is_empty()
                {
                    let id = *c;
                    // `new Foo<>(x)`: from the constructor's arguments, else from the target.
                    let ty = self.types[id].clone();
                    let args = field(n, "arguments").map(kids).unwrap_or_default();
                    let ctors: Vec<_> = ty
                        .methods
                        .iter()
                        .enumerate()
                        .filter(|(_, m)| m.ctor && m.params.len() == args.len())
                        .map(|(i, _)| (id, i))
                        .collect();
                    let mut map = Map::default();
                    if let [ctor] = ctors[..] {
                        for (i, a) in args.iter().enumerate() {
                            if !Self::is_functional_arg(*a) {
                                let p = self.param_ty(ctor, i);
                                let a = self.ty(fid, *a);
                                self.unify(&p, &a, &mut map, 0)
                            }
                        }
                    }
                    if ty.params.iter().all(|p| map.contains_key(&(ty.file, *p))) {
                        return Ty::Class(id, ty.params.iter().map(|p| map[&(ty.file, *p)].clone()).collect());
                    }
                    if let Ty::Class(tc, targs) = self.target(fid, n)
                        && !targs.is_empty()
                    {
                        let own = self.this_ty(id);
                        if let Some(sup) = self.as_super(&own, tc).0 {
                            for (s, t) in sup.iter().zip(&targs) {
                                self.unify(s, t, &mut map, 0)
                            }
                        }
                    }
                    return Ty::Class(
                        id,
                        ty.params.iter().map(|p| map.get(&(ty.file, *p)).cloned().unwrap_or(Ty::Unknown)).collect(),
                    );
                }
                t
            }
            "cast_expression" => field(n, "type").map(|t| self.ty_of_node(fid, t)).unwrap_or(Ty::Unknown),
            "array_creation_expression" => {
                let mut c = n.walk();
                let d = n
                    .children(&mut c)
                    .map(|k| match k.kind() {
                        "dimensions_expr" => 1,
                        "dimensions" => text(&f, k).matches('[').count(),
                        _ => 0,
                    })
                    .sum();
                field(n, "type")
                    .map(|t| {
                        let b = self.ty_of_node(fid, t);
                        (0..d).fold(b, |t, _| Ty::Array(Box::new(t)))
                    })
                    .unwrap_or(Ty::Unknown)
            }
            "array_access" => match field(n, "array").map(|a| self.ty(fid, a)) {
                Some(Ty::Array(e)) => *e,
                Some(Ty::Lib) => Ty::Lib,
                _ => Ty::Unknown,
            },
            "assignment_expression" => field(n, "left").map(|l| self.ty(fid, l)).unwrap_or(Ty::Unknown),
            "update_expression" => kids(n).first().map(|k| self.ty(fid, *k)).unwrap_or(Ty::Unknown),
            "unary_expression" => {
                let op = field(n, "operator").map(|o| text(&f, o)).unwrap_or("");
                if op == "!" {
                    return Ty::Prim("boolean");
                }
                let t = field(n, "operand").map(|o| self.ty(fid, o)).unwrap_or(Ty::Unknown);
                self.promote(t, Ty::Prim("int"))
            }
            "ternary_expression" => {
                let (Some(a), Some(b)) = (field(n, "consequence"), field(n, "alternative")) else { return Ty::Unknown };
                let (a, b) = (self.ty(fid, a), self.ty(fid, b));
                if a == Ty::Null || a == Ty::Unknown {
                    return b;
                }
                if b == Ty::Null || b == Ty::Unknown || a == b {
                    return a;
                }
                if let (Ty::Class(..), Ty::Class(..)) = (&a, &b) {
                    if self.fits(&a, &b, true) == Some(true) {
                        return a;
                    }
                    if self.fits(&b, &a, true) == Some(true) {
                        return b;
                    }
                    return Ty::Unknown;
                }
                self.promote(a, b)
            }
            "binary_expression" => {
                let op = field(n, "operator").map(|o| o.kind().to_string()).unwrap_or_default();
                if matches!(op.as_str(), "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||") {
                    return Ty::Prim("boolean");
                }
                let (Some(l), Some(r)) = (field(n, "left"), field(n, "right")) else { return Ty::Unknown };
                let (l, r) = (self.ty(fid, l), self.ty(fid, r));
                if op == "+" {
                    let s = self.lang("String");
                    if l == s || r == s {
                        return s;
                    }
                }
                if op.starts_with("<<") || op.starts_with(">>") {
                    return self.promote(l, Ty::Prim("int"));
                }
                self.promote(l, r)
            }
            "switch_expression" => {
                let mut stack = field(n, "body").map(kids).unwrap_or_default();
                stack.reverse();
                let mut steps = 0;
                while let Some(k) = stack.pop() {
                    steps += 1;
                    if steps > 400 {
                        break;
                    }
                    if k.kind() == "switch_rule"
                        && let Some(e) = kids(k).into_iter().find(|e| e.kind() == "expression_statement")
                    {
                        let t = self.ty(fid, kids(e)[0]);
                        if !matches!(t, Ty::Null | Ty::Unknown) {
                            return t;
                        }
                    }
                    if k.kind() == "yield_statement" {
                        let t = kids(k).first().map(|e| self.ty(fid, *e)).unwrap_or(Ty::Unknown);
                        if !matches!(t, Ty::Null | Ty::Unknown) {
                            return t;
                        }
                    }
                    if !matches!(k.kind(), "lambda_expression" | "class_body") {
                        let mut c = kids(k);
                        c.reverse();
                        stack.extend(c)
                    }
                }
                Ty::Unknown
            }
            _ => Ty::Unknown,
        }
    }
    pub(crate) fn declared_ty(&mut self, file: FileId, ty: Node) -> Ty {
        self.ty_of_node(file, ty)
    }

    /// Whether the type parameters of `id` are those of its superclass or interface `of`, in this order.
    pub(crate) fn has_same_parameters(&mut self, id: TypeId, of: TypeId) -> bool {
        let own = self.this_ty(id);
        let Ty::Class(_, parameters) = &own else { return false };
        !parameters.is_empty() && self.as_super(&own, of).0.as_ref() == Some(parameters)
    }

    /// The same text for the same type in another index, where files may have changed.
    pub(crate) fn type_label(&self, ty: &Ty) -> String {
        match ty {
            Ty::Class(id, arguments) => {
                let ty = &self.types[*id];
                let name = if ty.name.is_empty() { "class" } else { &ty.name };
                let arguments: Vec<_> = arguments.iter().map(|ty| self.type_label(ty)).collect();
                format!("{}:{name}<{}>", self.files[ty.file].path, arguments.join(","))
            }
            Ty::Var(file, at) => {
                let at = self.type_var_name(*file, *at);
                let file = &self.files[*file];
                format!("{}:{}", file.path, text(file, node_at(file, at)))
            }
            Ty::Array(of) => format!("{}[]", self.type_label(of)),
            other => format!("{other:?}"),
        }
    }

    /// The primitive type that a class of `java.lang` boxes.
    pub(crate) fn lang_primitive(&self, id: TypeId) -> Option<&'static str> {
        let ty = &self.types[id];
        if self.files[ty.file].package == "java.lang" { unboxed(&ty.name) } else { None }
    }
    fn promote(&self, a: Ty, b: Ty) -> Ty {
        let prim = |s: &Self, t: &Ty| match t {
            Ty::Prim(p) => Some(*p),
            Ty::Class(c, _) => unboxed(&s.types[*c].name),
            _ => None,
        };
        let (Some(a), Some(b)) = (prim(self, &a), prim(self, &b)) else { return Ty::Unknown };
        if a == "boolean" {
            return Ty::Prim("boolean");
        }
        for p in ["double", "float", "long"] {
            if a == p || b == p {
                return Ty::Prim(p);
            }
        }
        Ty::Prim("int")
    }

    fn unify(&mut self, p: &Ty, a: &Ty, map: &mut Map, depth: usize) {
        if depth > 12 {
            return;
        }
        match (p, a) {
            (Ty::Var(f, o), a) => {
                if matches!(a, Ty::Unknown | Ty::Null | Ty::Void) || p == a {
                    return;
                }
                let a = if let Ty::Prim(b) = a { self.lang(boxed(b)) } else { a.clone() };
                let better = match map.get(&(*f, *o)) {
                    None => true,
                    Some(old) => has_unknown(old) && !has_unknown(&a),
                };
                if better {
                    map.insert((*f, *o), a);
                }
            }
            (Ty::Class(c, pa), a) if !pa.is_empty() => {
                let aa = match a {
                    Ty::Class(d, aa) if d == c => Some(aa.clone()),
                    _ => self.as_super(a, *c).0,
                };
                if let Some(aa) = aa {
                    for (p, a) in pa.iter().zip(&aa) {
                        self.unify(p, a, map, depth + 1)
                    }
                }
            }
            (Ty::Array(p), Ty::Array(a)) => self.unify(p, a, map, depth + 1),
            _ => {}
        }
    }

    fn call(&mut self, fid: FileId, n: Node) -> Rc<Call> {
        let key = (fid, n.id());
        if let Some(c) = self.calls.get(&key) {
            return c.clone();
        }
        if self.busy.len() > 200 || !self.busy.insert((1, fid, n.id())) {
            self.guard_hits.set(self.guard_hits.get() + 1);
            return Rc::new(Call { found: vec![], recv: Ty::Unknown, exact: false, gap: Gap::Unknown });
        }
        let hits = self.guard_hits.get();
        let c = Rc::new(self.call_inner(fid, n));
        self.busy.remove(&(1, fid, n.id()));
        if self.guard_hits.get() == hits || self.busy.is_empty() {
            self.calls.insert(key, c.clone());
        }
        c
    }

    fn call_inner(&mut self, fid: FileId, n: Node) -> Call {
        let f = self.files[fid].clone();
        let none = |gap| Call { found: vec![], recv: Ty::Unknown, exact: false, gap };
        let Some(x) = field(n, "name") else { return none(Gap::Unknown) };
        let name = text(&f, x);
        let args = field(n, "arguments").map(kids).unwrap_or_default();
        let (found, recv, gap) = if let Some(o) = field(n, "object") {
            let recv = if o.kind() == "super"
                && let Some(t) = self.enclosing(&f, n).first().copied()
            {
                // Any supertype may have it.
                let mut found = vec![];
                let mut gap = Gap::None;
                let mut seen = HashSet::default();
                for s in self.supers(t).iter() {
                    let g = match s {
                        Ty::Class(s, _) => self.find_methods(*s, name, &mut seen, &mut found),
                        Ty::Lib => Gap::Lib,
                        _ => Gap::Unknown,
                    };
                    if g != Gap::None {
                        gap = g
                    }
                }
                let recv = self.this_ty(t);
                return self.pick(fid, found, recv, gap, &args);
            } else {
                match self.receiver(fid, o) {
                    Recv::Value(t) => t,
                    Recv::Static(t) => Ty::Class(t, vec![]),
                    Recv::LibStatic => Ty::Lib,
                    Recv::Package(_) => return none(Gap::Lib),
                    Recv::Unknown => Ty::Unknown,
                }
            };
            let recv = if let Ty::Var(..) = recv { self.bound(&recv) } else { recv };
            let t = match &recv {
                Ty::Class(t, _) => *t,
                Ty::Array(_) => match self.lang("Object") {
                    Ty::Class(t, _) => t,
                    _ => return none(Gap::Lib),
                },
                Ty::Lib => return none(Gap::Lib),
                _ => return none(Gap::Unknown),
            };
            let mut found = vec![];
            let gap = self.find_methods(t, name, &mut HashSet::default(), &mut found);
            (found, recv, gap)
        } else {
            let mut gap = Gap::None;
            for t in self.enclosing(&f, n) {
                let mut found = vec![];
                let g = self.find_methods(t, name, &mut HashSet::default(), &mut found);
                if g != Gap::None && gap != Gap::Unknown {
                    gap = g
                }
                if !found.is_empty() {
                    let recv = self.this_ty(t);
                    return self.pick(fid, found, recv, gap, &args);
                }
            }
            let mut found = vec![];
            for i in f.imports.iter().filter(|i| i.is_static) {
                let class = if i.wildcard {
                    i.path.as_str()
                } else {
                    let Some((c, m)) = i.path.rsplit_once('.') else { continue };
                    if m != name {
                        continue;
                    }
                    c
                };
                match self.by_fqn(fid, class) {
                    Some(t) => {
                        self.find_methods(t, name, &mut HashSet::default(), &mut found);
                    }
                    None => {
                        if !i.wildcard {
                            gap = Gap::Lib
                        }
                    }
                }
            }
            (found, Ty::Unknown, gap)
        };
        self.pick(fid, found, recv, gap, &args)
    }
    fn pick(&mut self, fid: FileId, found: Vec<MethodId>, recv: Ty, gap: Gap, args: &[Node]) -> Call {
        if found.is_empty() {
            return Call { found, recv, exact: false, gap };
        }
        let (found, exact, _) = self.select(fid, found, &recv, args);
        Call { found, recv, exact: exact && gap == Gap::None, gap }
    }

    /// Type variables of a call's method, from its arguments but `skip`, and from the target.
    fn infer(&mut self, fid: FileId, n: Node, id: MethodId, recv: &Ty, skip: Option<usize>) -> Map {
        let args = field(n, "arguments").map(kids).unwrap_or_default();
        let recv_args = self.as_super(recv, id.0).0.unwrap_or_default();
        let is_static = self.types[id.0].methods[id.1].is_static;
        let base = if is_static { Map::default() } else { self.map_of(id.0, &recv_args) };
        let mut map = Map::default();
        let vars = self.types[id.0].methods[id.1].vars.clone();
        if !vars.is_empty() {
            let count = self.types[id.0].methods[id.1].params.len();
            let mut params = vec![];
            for (i, a) in args.iter().enumerate() {
                let array =
                    args.len() == count && !Self::is_functional_arg(*a) && matches!(self.ty(fid, *a), Ty::Array(_));
                let p = self.arg_param(id, i, !array);
                params.push(self.subst(&p, &base));
            }
            for (i, a) in args.iter().enumerate() {
                if Some(i) != skip && !Self::is_functional_arg(*a) {
                    let t = self.ty(fid, *a);
                    self.unify(&params[i], &t, &mut map, 0)
                }
            }
            let file = self.types[id.0].file;
            for (i, a) in args.iter().enumerate() {
                if Some(i) == skip || !Self::is_functional_arg(*a) || skip.is_some_and(|s| i > s) {
                    continue;
                }
                let Some((ps, ret)) = self.functional(&params[i]) else { continue };
                let t = match a.kind() {
                    "lambda_expression" => field(*a, "body")
                        .map(|b| if b.kind() == "block" { self.returned(fid, b) } else { self.ty(fid, b) })
                        .unwrap_or(Ty::Unknown),
                    _ => {
                        let ps: Vec<_> = ps.iter().map(|p| self.subst(p, &map)).collect();
                        self.reference_ty(fid, *a, &ps)
                    }
                };
                self.unify(&ret, &t, &mut map, 0);
            }
            if vars.iter().any(|v| map.get(&(file, *v)).is_none_or(has_unknown)) {
                let target = self.target(fid, n);
                let ret = self.ret_ty(id);
                let ret = self.subst(&ret, &base);
                if let (Ty::Class(rc, _), Ty::Class(tc, targs)) = (&ret, &target) {
                    if rc != tc {
                        if let Some(up) = self.as_super(&ret, *tc).0 {
                            for (u, t) in up.iter().zip(targs) {
                                self.unify(u, t, &mut map, 0)
                            }
                        }
                    } else {
                        self.unify(&ret, &target, &mut map, 0)
                    }
                } else {
                    self.unify(&ret, &target, &mut map, 0)
                }
            }
            for v in vars {
                map.entry((file, v)).or_insert(Ty::Unknown);
            }
        }
        map.extend(base);
        map
    }
    fn returned(&mut self, fid: FileId, block: Node) -> Ty {
        let mut stack = kids(block);
        let mut best = Ty::Unknown;
        while let Some(k) = stack.pop() {
            if k.kind() == "return_statement"
                && let Some(e) = kids(k).first()
            {
                let t = self.ty(fid, *e);
                if !matches!(t, Ty::Unknown | Ty::Null) {
                    best = t;
                    break;
                }
            }
            if !matches!(k.kind(), "lambda_expression" | "class_body") {
                stack.extend(kids(k))
            }
        }
        best
    }

    fn call_ty(&mut self, fid: FileId, n: Node) -> Ty {
        let c = self.call(fid, n);
        // What a library's method gives may still be one of the project's types.
        if c.found.is_empty() {
            return Ty::Unknown;
        }
        let mut out: Option<Ty> = None;
        for id in &c.found {
            let ret = self.ret_ty(*id);
            let map = self.infer(fid, n, *id, &c.recv, None);
            let t = self.subst(&ret, &map);
            match &out {
                None => out = Some(t),
                Some(o) if *o == t => {}
                _ => return Ty::Unknown,
            }
        }
        out.unwrap()
    }

    fn referenced(&mut self, fid: FileId, n: Node, params: Option<&[Ty]>) -> Call {
        let f = self.files[fid].clone();
        let k = kids(n);
        let mut c = n.walk();
        let last = n.children(&mut c).last().unwrap();
        let none = |gap| Call { found: vec![], recv: Ty::Unknown, exact: false, gap };
        if last.kind() == "new" {
            return none(Gap::Lib);
        }
        let name = text(&f, last).to_string();
        let (recv, is_type) = match self.receiver(fid, k[0]) {
            Recv::Value(t) => (t, false),
            Recv::Static(t) => {
                let t = if k[0].kind() == "generic_type" { self.ty_of_node(fid, k[0]) } else { Ty::Class(t, vec![]) };
                (t, true)
            }
            Recv::LibStatic | Recv::Package(_) => (Ty::Lib, true),
            _ => (Ty::Unknown, true),
        };
        let recv = if k[0].kind() == "super" { self.ty(fid, k[0]) } else { self.bound(&recv) };
        let t = match &recv {
            Ty::Class(t, _) => *t,
            Ty::Lib => return none(Gap::Lib),
            Ty::Array(_) => return none(Gap::Lib),
            _ => return none(Gap::Unknown),
        };
        let mut found = vec![];
        let gap = self.find_methods(t, &name, &mut HashSet::default(), &mut found);
        let mut found = self.without_overridden(&found);
        if found.len() > 1
            && let Some(ps) = params
        {
            let fit: Vec<_> = found
                .iter()
                .copied()
                .filter(|id| {
                    let m = &self.types[id.0].methods[id.1];
                    let (st, np, va) = (m.is_static, m.params.len(), m.varargs);
                    let args = if is_type && !st {
                        if ps.is_empty() {
                            return false;
                        }
                        &ps[1..]
                    } else {
                        ps
                    };
                    (np == args.len() || va)
                        && (0..np.min(args.len())).all(|i| {
                            let p = self.param_ty(*id, i);
                            va || self.fits(&p, &args[i], false) != Some(false)
                        })
                })
                .collect();
            if !fit.is_empty() {
                found = fit
            }
        }
        let exact = found.len() == 1 && gap == Gap::None;
        Call { found, recv, exact, gap }
    }
    fn reference_ty(&mut self, fid: FileId, n: Node, params: &[Ty]) -> Ty {
        let k = kids(n);
        let mut c = n.walk();
        if n.children(&mut c).last().unwrap().kind() == "new" {
            return match self.ty_of_node(fid, k[0]) {
                Ty::Class(c, a) if a.is_empty() && !self.types[c].params.is_empty() => {
                    Ty::Class(c, vec![Ty::Unknown; self.types[c].params.len()])
                }
                t => t,
            };
        }
        let c = self.referenced(fid, n, Some(params));
        let mut out: Option<Ty> = None;
        for id in &c.found {
            let ret = self.ret_ty(*id);
            // `Foo::get` on a generic type: the first parameter says which.
            let recv = match &c.recv {
                Ty::Class(_, a)
                    if a.is_empty() && !params.is_empty() && self.as_super(&params[0], id.0).0.is_some() =>
                {
                    params[0].clone()
                }
                r => r.clone(),
            };
            let args = self.as_super(&recv, id.0).0.unwrap_or_default();
            let mut map = self.map_of(id.0, &args);
            let m = &self.types[id.0].methods[id.1];
            let (vars, file, st, np) = (m.vars.clone(), self.types[id.0].file, m.is_static, m.params.len());
            if !vars.is_empty() {
                let off = usize::from(!st && np + 1 == params.len());
                for i in 0..np {
                    let p = self.param_ty(*id, i);
                    if let Some(a) = params.get(i + off) {
                        self.unify(&p, a, &mut map, 0)
                    }
                }
                for v in vars {
                    map.entry((file, v)).or_insert(Ty::Unknown);
                }
            }
            let t = self.subst(&ret, &map);
            match &out {
                None => out = Some(t),
                Some(o) if *o == t => {}
                _ => return Ty::Unknown,
            }
        }
        out.unwrap_or(Ty::Unknown)
    }

    /// The type that the place of expression `n` wants.
    pub(crate) fn target(&mut self, fid: FileId, n: Node) -> Ty {
        if self.busy.len() > 200 || !self.busy.insert((2, fid, n.id())) {
            self.guard_hits.set(self.guard_hits.get() + 1);
            return Ty::Unknown;
        }
        let t = self.target_inner(fid, n);
        self.busy.remove(&(2, fid, n.id()));
        t
    }
    fn target_inner(&mut self, fid: FileId, n: Node) -> Ty {
        let f = self.files[fid].clone();
        let Some(p) = n.parent() else { return Ty::Unknown };
        match p.kind() {
            "parenthesized_expression" => self.target(fid, p),
            "ternary_expression" => {
                if field(p, "condition").is_some_and(|c| c.id() == n.id()) {
                    Ty::Prim("boolean")
                } else {
                    self.target(fid, p)
                }
            }
            "variable_declarator" => {
                let d = p.parent().unwrap();
                match field(d, "type") {
                    Some(t) if text(&f, t) != "var" => {
                        let b = self.ty_of_node(fid, t);
                        (0..dims(p)).fold(b, |t, _| Ty::Array(Box::new(t)))
                    }
                    _ => Ty::Unknown,
                }
            }
            "assignment_expression" => {
                if field(p, "right").is_some_and(|c| c.id() == n.id()) {
                    field(p, "left").map(|l| self.ty(fid, l)).unwrap_or(Ty::Unknown)
                } else {
                    Ty::Unknown
                }
            }
            "cast_expression" => field(p, "type").map(|t| self.ty_of_node(fid, t)).unwrap_or(Ty::Unknown),
            "array_initializer" => {
                let q = p.parent().unwrap();
                let t = if q.kind() == "array_creation_expression" { self.ty(fid, q) } else { self.target(fid, p) };
                if let Ty::Array(e) = t { *e } else { Ty::Unknown }
            }
            "lambda_expression" => {
                let t = self.target(fid, p);
                self.functional(&t).map_or(Ty::Unknown, |r| r.1)
            }
            "expression_statement" => {
                if p.parent().is_some_and(|q| q.kind() == "switch_rule") {
                    p.parent()
                        .and_then(|q| q.parent())
                        .and_then(|b| b.parent())
                        .map(|s| self.target(fid, s))
                        .unwrap_or(Ty::Unknown)
                } else {
                    Ty::Unknown
                }
            }
            "yield_statement" => {
                let mut c = p;
                while c.kind() != "switch_expression" {
                    let Some(q) = c.parent() else { return Ty::Unknown };
                    c = q
                }
                self.target(fid, c)
            }
            "return_statement" => {
                let mut c = p;
                loop {
                    let Some(q) = c.parent() else { return Ty::Unknown };
                    c = q;
                    if c.kind() == "lambda_expression" {
                        let t = self.target(fid, c);
                        return self.functional(&t).map_or(Ty::Unknown, |r| r.1);
                    }
                    if c.kind() == "method_declaration" {
                        return field(c, "type").map(|t| self.ty_of_node(fid, t)).unwrap_or(Ty::Unknown);
                    }
                    if c.kind() == "class_body" {
                        return Ty::Unknown;
                    }
                }
            }
            "argument_list" => {
                let i = kids(p).iter().position(|k| k.id() == n.id()).unwrap_or(0);
                let count = kids(p).len();
                let call = p.parent().unwrap();
                match call.kind() {
                    "method_invocation" => {
                        let c = self.call(fid, call);
                        let mut out: Option<Ty> = None;
                        for id in &c.found {
                            let np = self.types[id.0].methods[id.1].params.len();
                            if np == 0 {
                                continue;
                            }
                            let t = self.arg_param(*id, i, true);
                            let map = self.infer(fid, call, *id, &c.recv, Some(i));
                            let t = self.subst(&t, &map);
                            match &out {
                                None => out = Some(t),
                                Some(o) if *o == t => {}
                                Some(o) => {
                                    // Overloads that give a lambda the same parameters.
                                    if n.kind() == "lambda_expression"
                                        && let (Some(a), Some(b)) = (self.functional(o), self.functional(&t))
                                    {
                                        if a.0 == b.0 {
                                            continue;
                                        }
                                        let k = field(n, "parameters")
                                            .map_or(0, |ps| if ps.kind() == "identifier" { 1 } else { kids(ps).len() });
                                        if a.0.len() == k && b.0.len() != k {
                                            continue;
                                        }
                                        if b.0.len() == k && a.0.len() != k {
                                            out = Some(t);
                                            continue;
                                        }
                                    }
                                    return Ty::Unknown;
                                }
                            }
                        }
                        out.unwrap_or(Ty::Unknown)
                    }
                    "object_creation_expression" | "explicit_constructor_invocation" | "enum_constant" => {
                        let t = match call.kind() {
                            "object_creation_expression" => {
                                field(call, "type").map(|t| self.ty_of_node(fid, t)).unwrap_or(Ty::Unknown)
                            }
                            "enum_constant" => {
                                let mut e = call;
                                while !f.by_node.contains_key(&e.id()) {
                                    e = e.parent().unwrap()
                                }
                                Ty::Class(f.by_node[&e.id()], vec![])
                            }
                            _ => {
                                let c = field(call, "constructor").map(|c| c.kind());
                                let own = self.enclosing(&f, call).first().copied();
                                match (c, own) {
                                    (Some("this"), Some(o)) => self.this_ty(o),
                                    (_, Some(_)) => {
                                        let k = field(call, "constructor").unwrap();
                                        self.ty(fid, k)
                                    }
                                    _ => Ty::Unknown,
                                }
                            }
                        };
                        let Ty::Class(c, targs) = &t else { return Ty::Unknown };
                        let ty = self.types[*c].clone();
                        let args = kids(p);
                        let map = self.map_of(*c, targs);
                        if ty.kind == Kind::Record
                            && !ty.methods.iter().any(|m| m.ctor && m.params.len() == count)
                            && ty.fields.get(i).is_some_and(|f| f.component)
                        {
                            return self.field_ty(&t, (*c, i));
                        }
                        let ctors: Vec<_> =
                            ty.methods.iter().enumerate().filter(|(_, m)| m.ctor).map(|(i, _)| (*c, i)).collect();
                        if ctors.is_empty() {
                            return Ty::Unknown;
                        }
                        let (found, _, spread) = self.select(fid, ctors, &t, &args);
                        let mut out: Option<Ty> = None;
                        for id in found {
                            if self.types[id.0].methods[id.1].params.is_empty() {
                                continue;
                            }
                            let t = self.arg_param(id, i, spread);
                            let t = self.subst(&t, &map);
                            match &out {
                                None => out = Some(t),
                                Some(o) if *o == t => {}
                                _ => return Ty::Unknown,
                            }
                        }
                        out.unwrap_or(Ty::Unknown)
                    }
                    _ => Ty::Unknown,
                }
            }
            _ => Ty::Unknown,
        }
    }

    // ---- what a name in the code means

    fn is_reachable(&self, file: FileId) -> bool {
        self.files[file].project || self.into_libraries
    }
    fn field_sym(&self, (t, i): (TypeId, usize)) -> Res {
        let ty = &self.types[t];
        if self.is_reachable(ty.file) { Res::Sym(vec![(ty.file, ty.fields[i].at)], Sure::All) } else { Res::Lib }
    }
    fn type_sym(&self, t: TypeId) -> Res {
        let ty = &self.types[t];
        if self.is_reachable(ty.file) { Res::Sym(vec![(ty.file, ty.at)], Sure::All) } else { Res::Lib }
    }
    fn call_res(&self, c: &Call) -> Res {
        if c.found.is_empty() {
            return if c.gap == Gap::Lib { Res::Lib } else { Res::Unknown };
        }
        let mut syms = vec![];
        let mut libs = false;
        for (t, i) in &c.found {
            let ty = &self.types[*t];
            let m = &ty.methods[*i];
            if self.is_reachable(ty.file) && !m.values { syms.push((ty.file, m.at)) } else { libs = true }
        }
        if syms.is_empty() {
            return Res::Lib;
        }
        Res::Sym(
            syms,
            if libs || c.gap != Gap::None {
                Sure::No
            } else if c.exact {
                Sure::All
            } else {
                Sure::OneOf
            },
        )
    }
    fn var_res(&self, fid: FileId, v: Variable) -> Option<Res> {
        match v {
            Variable::Local(o) => Some(Res::Sym(vec![(fid, o)], Sure::All)),
            Variable::Field(t, i) => Some(self.field_sym((t, i))),
            Variable::Unknown => Some(Res::Unknown),
            Variable::Lib => Some(Res::Lib),
            Variable::None => None,
        }
    }
    fn name_res(&mut self, fid: FileId, n: Node, name: &str) -> Res {
        match self.type_name(fid, n, name) {
            TypeName::Type(t) => self.type_sym(t),
            TypeName::Lib => Res::Lib,
            TypeName::Var(file, at) => Res::Sym(vec![(file, self.type_var_name(file, at))], Sure::All),
            TypeName::None => Res::Unknown,
        }
    }
    /// Where the name of the type parameter that starts at `at` is.
    pub(crate) fn type_var_name(&self, file: FileId, at: usize) -> usize {
        let mut n = node(&self.files[file], Span(at, at + 1));
        while n.kind() != "type_parameter" {
            let Some(p) = n.parent() else { return at };
            n = p
        }
        child(n, "type_identifier").map_or(at, |name| name.start_byte())
    }
    fn recv_res(&self, r: Recv) -> Res {
        match r {
            Recv::Static(t) => self.type_sym(t),
            Recv::LibStatic => Res::Lib,
            Recv::Package(_) => Res::Lib,
            _ => Res::Unknown,
        }
    }

    /// The constructor that a `constructor_call` runs. `Other` if the class writes none.
    pub(crate) fn constructor(&mut self, fid: FileId, call: Node) -> Res {
        let f = self.files[fid].clone();
        let created = match call.kind() {
            "object_creation_expression" => field(call, "type").map(|t| self.ty_of_node(fid, t)),
            "enum_constant" => {
                let mut e = call;
                while !f.by_node.contains_key(&e.id()) {
                    let Some(p) = e.parent() else { return Res::Other };
                    e = p
                }
                Some(Ty::Class(f.by_node[&e.id()], vec![]))
            }
            "explicit_constructor_invocation" => field(call, "constructor").and_then(|k| match k.kind() {
                "this" => self.enclosing(&f, call).first().map(|t| self.this_ty(*t)),
                _ => Some(self.ty(fid, k)),
            }),
            _ => match self.receiver(fid, kids(call)[0]) {
                Recv::Static(t) => Some(Ty::Class(t, vec![])),
                Recv::Unknown => Some(Ty::Unknown),
                _ => return Res::Lib,
            },
        };
        let recv = created.unwrap_or(Ty::Unknown);
        let Ty::Class(c, _) = &recv else {
            return if recv == Ty::Unknown { Res::Unknown } else { Res::Lib };
        };
        let ty = self.types[*c].clone();
        if !self.is_reachable(ty.file) {
            return Res::Lib;
        }
        let ctors: Vec<_> = ty.methods.iter().enumerate().filter(|(_, m)| m.ctor).map(|(i, _)| (*c, i)).collect();
        if ctors.is_empty() {
            return Res::Other;
        }
        let components = ty.fields.iter().filter(|f| f.component).count();
        let (found, exact, count) = if call.kind() == "method_reference" {
            let target = self.target(fid, call);
            let params = self.functional(&target).map(|x| x.0);
            let mut found = ctors;
            if found.len() > 1
                && let Some(params) = &params
            {
                found.retain(|id| {
                    let m = &self.types[id.0].methods[id.1];
                    let (count, varargs) = (m.params.len(), m.varargs);
                    varargs
                        || count == params.len()
                            && (0..count).all(|i| {
                                let p = self.param_ty(*id, i);
                                self.fits(&p, &params[i], false) != Some(false)
                            })
                });
            }
            let exact = found.len() == 1;
            (found, exact, params.map(|params| params.len()))
        } else {
            let args = field(call, "arguments").map(kids).unwrap_or_default();
            let (found, exact, _) = self.select(fid, ctors, &recv, &args);
            (found, exact, Some(args.len()))
        };
        // A record's own constructor may be meant, which isn't written out.
        if ty.kind == Kind::Record && count.is_none_or(|count| count == components) {
            let written = |id: &MethodId| ty.methods[id.1].params.len() == components;
            if !found.iter().any(written) {
                return Res::Other;
            }
            let syms = found.iter().map(|id| (ty.file, ty.methods[id.1].at)).collect();
            return Res::Sym(syms, if self.is_canonical(&ty, &found) { Sure::All } else { Sure::No });
        }
        if found.is_empty() {
            return Res::Unknown;
        }
        self.call_res(&Call { found, recv, exact, gap: Gap::None })
    }
    /// Whether the only one of `found` takes just the record's components.
    fn is_canonical(&self, ty: &Type, found: &[MethodId]) -> bool {
        let [id] = found else { return false };
        let source = &self.files[ty.file].text;
        let written = |t: Option<Span>| t.map(|t| &source[t.0..t.1]);
        let components = ty.fields.iter().filter(|f| f.component);
        ty.methods[id.1].params.iter().zip(components).all(|(p, f)| written(p.0) == written(f.ty))
    }

    pub(crate) fn resolve(&mut self, fid: FileId, at: usize) -> Res {
        let f = self.files[fid].clone();
        let n = node(&f, Span(at, at + 1));
        if !matches!(n.kind(), "identifier" | "type_identifier") {
            return Res::Other;
        }
        let name = text(&f, n);
        let p = n.parent().unwrap();
        let is = |x: &str| field(p, x).is_some_and(|c| c.id() == n.id());
        let within_import = {
            let mut q = p;
            while q.kind() == "scoped_identifier" {
                let Some(r) = q.parent() else { break };
                q = r
            }
            (q.kind() == "import_declaration").then_some(q)
        };
        if let Some(import) = within_import {
            let mut c = import.walk();
            let is_static = import.children(&mut c).any(|k| k.kind() == "static");
            let wildcard = child(import, "asterisk").is_some();
            let last = p.parent().is_some_and(|q| q.id() == import.id()) && (is("name") || p.id() == import.id());
            if is_static && last && !wildcard {
                let class = field(p, "scope").map(|s| dotted(&f, s)).unwrap_or_default();
                let Some(t) = self.by_fqn(fid, &class) else { return Res::Lib };
                let mut syms = vec![];
                if let Ok((t, i)) = self.find_field(t, name)
                    && self.is_reachable(self.types[t].file)
                {
                    syms.push((self.types[t].file, self.types[t].fields[i].at))
                }
                let mut found = vec![];
                self.find_methods(t, name, &mut HashSet::default(), &mut found);
                for (t, i) in found {
                    if self.is_reachable(self.types[t].file) {
                        syms.push((self.types[t].file, self.types[t].methods[i].at))
                    }
                }
                if let Some(m) = self.member_type(t, name)
                    && self.is_reachable(self.types[m].file)
                {
                    syms.push((self.types[m].file, self.types[m].at))
                }
                return if syms.is_empty() { Res::Lib } else { Res::Sym(syms, Sure::All) };
            }
            let path = if p.kind() == "scoped_identifier" && is("name") { dotted(&f, p) } else { name.to_string() };
            return self.by_fqn(fid, &path).map_or(Res::Lib, |t| self.type_sym(t));
        }
        match p.kind() {
            "package_declaration" | "labeled_statement" | "break_statement" | "continue_statement" => {
                return Res::Other;
            }
            "variable_declarator"
            | "formal_parameter"
            | "catch_formal_parameter"
            | "resource"
            | "enhanced_for_statement"
            | "enum_constant"
                if is("name") =>
            {
                return Res::Sym(vec![(fid, at)], Sure::All);
            }
            "type_pattern" | "record_pattern_component" | "inferred_parameters" if n.kind() == "identifier" => {
                return Res::Sym(vec![(fid, at)], Sure::All);
            }
            "lambda_expression" if is("parameters") => return Res::Sym(vec![(fid, at)], Sure::All),
            "instanceof_expression" if is("name") => return Res::Sym(vec![(fid, at)], Sure::All),
            "method_declaration" | "annotation_type_element_declaration" if is("name") => {
                return Res::Sym(vec![(fid, at)], Sure::All);
            }
            "constructor_declaration" | "compact_constructor_declaration" if is("name") => {
                let t = self.enclosing(&f, n)[0];
                return self.type_sym(t);
            }
            k if type_kind(k).is_some() && is("name") => return Res::Sym(vec![(fid, at)], Sure::All),
            "method_invocation" if is("name") => {
                let c = self.call(fid, p);
                return self.call_res(&c);
            }
            "field_access" if is("field") => {
                let Some(o) = field(p, "object") else { return Res::Unknown };
                let recv = match self.receiver(fid, o) {
                    Recv::Value(t) => t,
                    Recv::Static(t) => {
                        if let Err(g) = self.find_field(t, name) {
                            if let Some(m) = self.member_type(t, name) {
                                return self.type_sym(m);
                            }
                            if g != Gap::None {
                                return Res::Unknown;
                            }
                        }
                        Ty::Class(t, vec![])
                    }
                    Recv::LibStatic => return Res::Lib,
                    Recv::Package(q) => {
                        let r = self.in_package(fid, q, name);
                        return self.recv_res(r);
                    }
                    Recv::Unknown => return Res::Unknown,
                };
                return match self.bound(&recv) {
                    Ty::Class(c, _) => match self.find_field(c, name) {
                        Ok(id) => self.field_sym(id),
                        Err(Gap::Lib) => Res::Lib,
                        _ => Res::Unknown,
                    },
                    Ty::Array(_) | Ty::Lib => Res::Lib,
                    _ => Res::Unknown,
                };
            }
            "method_reference" => {
                if kids(p)[0].id() != n.id() {
                    let t = self.target(fid, p);
                    let ps = self.functional(&t).map(|x| x.0);
                    let c = self.referenced(fid, p, ps.as_deref());
                    return self.call_res(&c);
                }
            }
            "element_value_pair" if is("key") => {
                let mut a = p;
                while !matches!(a.kind(), "annotation" | "marker_annotation") {
                    a = a.parent().unwrap()
                }
                return match field(a, "name").map(|x| self.ty_of_node(fid, x)) {
                    Some(Ty::Class(t, _)) => {
                        let ty = self.types[t].clone();
                        if !self.is_reachable(ty.file) {
                            return Res::Lib;
                        }
                        ty.methods
                            .iter()
                            .find(|m| m.name == name)
                            .map_or(Res::Unknown, |m| Res::Sym(vec![(ty.file, m.at)], Sure::All))
                    }
                    Some(Ty::Lib) => Res::Lib,
                    _ => Res::Unknown,
                };
            }
            "annotation" | "marker_annotation" if is("name") => return self.name_res(fid, n, name),
            "switch_label" => {
                let mut s = p;
                while s.kind() != "switch_expression" {
                    s = s.parent().unwrap()
                }
                let t = field(s, "condition").map(|c| self.ty(fid, c)).unwrap_or(Ty::Unknown);
                match t {
                    Ty::Class(c, _) if self.types[c].kind == Kind::Enum => {
                        return match self.find_field(c, name) {
                            Ok(id) => self.field_sym(id),
                            _ => Res::Unknown,
                        };
                    }
                    Ty::Unknown => return Res::Unknown,
                    _ => {}
                }
            }
            "scoped_type_identifier" | "scoped_identifier" if kids(p).first().is_none_or(|k| k.id() != n.id()) => {
                let r = self.scoped_type(fid, &f, p);
                return self.recv_res(r);
            }
            _ => {}
        }
        if n.kind() == "type_identifier" {
            if name == "var" {
                return Res::Other;
            }
            return self.name_res(fid, n, name);
        }
        let v = self.variable(fid, n, name);
        if let (Variable::Lib, TypeName::Type(t)) = (&v, self.type_name(fid, n, name)) {
            return self.type_sym(t);
        }
        match self.var_res(fid, v) {
            Some(r) => r,
            None => self.name_res(fid, n, name),
        }
    }
}
pub(crate) fn has_unknown(t: &Ty) -> bool {
    match t {
        Ty::Unknown => true,
        Ty::Class(_, a) => a.iter().any(has_unknown),
        Ty::Array(e) => has_unknown(e),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_parse_ahead() {
        let directory = tempfile::tempdir().unwrap();
        let write = |name: &str, source: &str| {
            let path = directory.path().join(name);
            std::fs::write(&path, source).unwrap();
            path.to_string_lossy().into_owned()
        };
        let source = "class A extends b.B<C.D> implements E {}\r\n";
        let (first, none) =
            (write("A.java", source), directory.path().join("None.java").to_string_lossy().into_owned());
        let sources = Sources {
            project: HashMap::default(),
            unsaved: HashMap::default(),
            dependencies: HashMap::default(),
            library: Arc::new(|_| None),
            archived: Libraries::default(),
            jars: Arc::default(),
        };
        let mut index = Index::new(&sources);
        index.parse_ahead(vec![first.clone(), none.clone()], &Effort::default());
        assert!(!index.is_loaded(&first));
        // Read before.
        std::fs::remove_file(&first).unwrap();
        let file = index.load(&first, true).unwrap();
        assert!(index.is_loaded(&first) && index.load(&none, true).is_none());
        assert_eq!(index.files[file].text, with_unix_line_ends(source.to_string()));
        let ty = index.files[file].types[0];
        assert_eq!(index.supertype_names(ty).collect::<Vec<_>>(), ["B", "E"]);
    }

    #[test]
    fn test_with_unix_line_ends() {
        assert_eq!(with_unix_line_ends("a\r\nb\rc\n".to_string()), "a\nb\nc\n");
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test may block")]
    fn test_read_source_has_the_line_ends_of_buffers() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("A.java");
        std::fs::write(&file, "a\r\nb\rc\n").unwrap();
        assert_eq!(read_source(&file).as_deref(), Some("a\nb\nc\n"));
        assert_eq!(read_source(&directory.path().join("B.java")), None);
    }

    #[test]
    fn test_visible_from_prefers_the_own_module_then_its_dependency() {
        let in_module = |module: &str| format!("/p/{module}/src/main/java/a/B.java");
        let paths = ["one", "two", "three"].map(in_module).to_vec();
        let depends = |on: &[&str]| on.iter().map(|module| format!("/p/{module}")).collect();
        let sources = Sources {
            project: [("a/B.java".to_string(), paths), ("a/C.java".to_string(), vec![in_module("one")])]
                .into_iter()
                .collect(),
            unsaved: HashMap::default(),
            dependencies: [
                ("/p/app".to_string(), depends(&["two"])),
                ("/p/both".to_string(), depends(&["one", "two"])),
            ]
            .into_iter()
            .collect(),
            library: Arc::new(|_| None),
            archived: Libraries::default(),
            jars: Arc::default(),
        };
        let seen = |from: &str, relative: &str| match sources.visible_from(from, relative) {
            Visible::One(path) => module_of(path).to_string(),
            Visible::Ambiguous => "ambiguous".to_string(),
            Visible::None => "none".to_string(),
        };
        assert_eq!(seen("/p/three/src/test/java/a/T.java", "a/B.java"), "/p/three");
        assert_eq!(seen("/p/app/src/main/java/x/T.java", "a/B.java"), "/p/two");
        assert_eq!(seen("/p/both/src/main/java/x/T.java", "a/B.java"), "ambiguous");
        assert_eq!(seen("/p/both/src/main/java/x/T.java", "a/C.java"), "/p/one");
        assert_eq!(seen("/p/app/src/main/java/x/T.java", "a/D.java"), "none");
    }
}
