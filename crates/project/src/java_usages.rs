//! Find usages for Java without a language server, on `java_index`. Usages that aren't certain are
//! kept apart.

use std::fmt;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use language::Location;
use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use text::PointUtf16;
use util::ResultExt as _;

use crate::Project;
use crate::References;
use crate::Usage;
use crate::UsageKind;
use crate::java_index::FileId;
use crate::java_index::Gap;
use crate::java_index::Index;
use crate::java_index::Kind;
use crate::java_index::MethodId;
use crate::java_index::Res;
use crate::java_index::Sources;
use crate::java_index::Sure;
use crate::java_index::TypeId;
use crate::java_index::constructor_call;
use crate::java_index::field;
use crate::java_index::node_at;
use crate::java_libraries::Libraries;
use crate::java_maven::Missing;
use crate::java_search::Belongs;
use crate::java_search::Effort;
use crate::java_search::JavaQuery;
use crate::java_search::Place;
use crate::java_search::Role;
use crate::java_search::Scan;
use crate::java_search::Scope;
use crate::java_search::SymbolKind;
use crate::java_search::accessor;
use crate::java_search::belongs;
use crate::java_search::dependencies;
use crate::java_search::heirs;
use crate::java_search::name_at_caret;
use crate::java_search::occurrences;
use crate::java_search::scan;
use crate::java_search::with_deep_stack;
use crate::java_usage_kinds::has_initial_value;

pub(crate) type Ranges = Vec<(PathBuf, Vec<Range<usize>>)>;

/// Ranges with the kind of each, in the same order.
type KindedRanges = (Ranges, Vec<UsageKind>);

#[derive(Debug, Default, PartialEq, Eq)]
struct Found {
    name: String,
    declaration: Option<Place>,
    initial_value: Option<Place>,
    declared_at: Vec<Place>,
    usages: KindedRanges,
    unsure: KindedRanges,
    imports: Ranges,
    called_by_library: bool,
}

/// A name whose declaration isn't known, or isn't in the project.
#[derive(Debug)]
pub struct Undeclared {
    name: String,
    in_library: bool,
    /// Libraries without source that were in the way.
    missing: Vec<Missing>,
}

impl Undeclared {
    pub(crate) fn new(name: &str, in_library: bool) -> Undeclared {
        Undeclared { name: name.to_string(), in_library, missing: Vec::new() }
    }

    /// Why a click on the name goes nowhere.
    pub fn why_no_definition(&self) -> String {
        let name = &self.name;
        let missing: Vec<_> = self.missing.iter().map(ToString::to_string).collect();
        let missing = missing.join(". ");
        if !missing.is_empty() && self.in_library {
            format!("{name} can't be shown. {missing}")
        } else if !missing.is_empty() {
            format!("It isn't certain what {name} means here. {missing}")
        } else if self.in_library {
            format!("The source of {name} wasn't found in the project, the JDK or a library")
        } else {
            format!("It isn't certain what {name} means here. The source of a library may be missing")
        }
    }
}

impl fmt::Display for Undeclared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = &self.name;
        if !self.missing.is_empty() {
            f.write_str(&self.why_no_definition())
        } else if self.in_library {
            write!(f, "{name} is declared in a library. Only names of the project can be looked up")
        } else {
            write!(f, "It isn't certain what {name} means here. Try it at its declaration")
        }
    }
}

impl std::error::Error for Undeclared {}

/// What usages are searched of.
pub(crate) struct Target {
    kind: SymbolKind,
    /// The declaration. For a method also those that it overrides: calls of them may run it.
    pub(crate) places: HashSet<Place>,
    arities: Vec<(usize, bool)>,
    names: Vec<String>,
    /// The only file that can have usages.
    file: Option<String>,
    /// It overrides a library's method, so there may be more calls than are found.
    pub(crate) called_by_library: bool,
}

impl Project {
    /// What the name at `position` is declared as, if that is certain.
    pub(crate) fn java_declarations(
        &self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &Context<Self>,
    ) -> Task<Option<Vec<Location>>> {
        let position = buffer.read(cx).anchor_before(position);
        let Some(query) = self.java_query(buffer, position, Scope::Everywhere, cx) else {
            return Task::ready(None);
        };
        let found = cx.background_spawn(async move { with_deep_stack(|| declarations(&query())) });
        cx.spawn(async move |this, cx| {
            // Why there is none is told when usages are looked for instead.
            let (name, places) = found.await.ok()?;
            this.update(cx, |project, cx| {
                for (path, _) in &places {
                    project.register_java_library(path, cx);
                }
            })
            .ok()?;
            let opened = Self::open_java_places(&this, places, &[&name], cx).await.log_err()?;
            let all = opened.into_iter().flat_map(|(buffer, ranges)| {
                ranges.into_iter().map(move |range| Location { buffer: buffer.clone(), range })
            });
            Some(all.collect())
        })
    }

    /// The usages of the name at `position`. The declaration, imports and comments aren't usages.
    pub(crate) fn java_references(
        &self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &Context<Self>,
    ) -> Task<Result<Option<References>>> {
        let position = buffer.read(cx).anchor_before(position);
        let Some(query) = self.java_query(buffer, position, Scope::Repositories, cx) else {
            let query = self.java_query(buffer, position, Scope::Everywhere, cx);
            return cx.background_spawn(async move {
                let query = query.context("This text isn't in a file")?;
                let (name, _) = with_deep_stack(|| declarations(&query()))?;
                bail!(not_searched(&name))
            });
        };
        let found = cx.background_spawn(async move {
            with_deep_stack(|| {
                let query = query();
                find(&query).map_err(|error| {
                    let because = error.is::<Undeclared>().then(|| declarations(&query).err()).flatten();
                    because.unwrap_or(error)
                })
            })
        });
        cx.spawn(async move |this, cx| {
            let Found { name, declaration, initial_value, declared_at, usages, unsure, imports, called_by_library } =
                found.await?;
            let names = [name.as_str(), "this", "super"];
            let declared = |places: Vec<Place>| {
                by_file(places.into_iter().map(|(path, at)| (path, at..at + name.len())).collect())
            };
            let mut opened: [Vec<Location>; 6] = Default::default();
            let [declaration, initial_value] =
                [declaration, initial_value].map(|place| declared(place.into_iter().collect()));
            let places = [declaration, initial_value, declared(declared_at), usages.0, unsure.0, imports];
            // Files of the repository open as a library, which can't be changed.
            this.update(cx, |project, cx| {
                for (path, _) in places.iter().flatten() {
                    project.register_java_library(path, cx);
                }
            })?;
            for (places, opened) in places.into_iter().zip(&mut opened) {
                for (buffer, ranges) in Self::open_java_places(&this, places, &names, cx).await? {
                    opened.extend(ranges.into_iter().map(|range| Location { buffer: buffer.clone(), range }));
                }
            }
            let [declaration, initial_value, declared_at, used, maybe_used, imports] = opened;
            let with_kinds = |locations: Vec<Location>, kinds: Vec<UsageKind>| {
                locations.into_iter().zip(kinds).map(|(location, kind)| Usage { location, kind: Some(kind) }).collect()
            };
            Ok(Some(References {
                is_cut_off: false,
                usages: with_kinds(used, usages.1),
                unsure: with_kinds(maybe_used, unsure.1),
                initial_value: initial_value.into_iter().next(),
                called_by_library,
                declaration: declaration.into_iter().next(),
                declared_at,
                imports,
            }))
        })
    }
}

/// Why the usages of a name in the JDK, a Maven library or any other file aren't found.
fn not_searched(name: &str) -> String {
    format!(
        "Usages of {name} can't be looked up here. That works in files of the project and of repositories next to it, \
         not in the JDK or in jars of libraries"
    )
}

/// The declarations that the name at the caret certainly means, also in libraries.
pub(crate) fn declarations(query: &JavaQuery) -> Result<(String, Ranges)> {
    let name = name_at_caret(query).context("There is no name at the caret")?;
    let places = with_libraries(query, |index, file| {
        let found = declarations_at(index, file, name.range.start, &name.name)?;
        let places =
            found.into_iter().map(|(_, (file, at))| (index.files[file].path.clone(), at..at + name.name.len()));
        Ok(by_file(places.collect()))
    })?;
    Ok((name.name, places))
}

/// Looks something up in the query's file with names that may mean declarations in libraries.
pub(crate) fn with_libraries<T>(query: &JavaQuery, look_up: impl FnOnce(&mut Index, FileId) -> Result<T>) -> Result<T> {
    let text = |path: &PathBuf| path.to_string_lossy().into_owned();
    let mut project: HashMap<String, Vec<String>> = HashMap::default();
    for path in query.files.iter().map(text) {
        if let Some(relative) = package_path(&path) {
            project.entry(relative.to_string()).or_default().push(path.clone());
        }
    }
    let (library, maven) = (query.library.clone(), query.maven.clone());
    let sources = Sources {
        project,
        unsaved: query.unsaved.iter().map(|(path, source)| (text(path), source.clone())).collect(),
        dependencies: dependencies(query),
        library: Arc::new(move |relative| library(relative).or_else(|| maven.source(relative))),
        archived: Libraries::default(),
        jars: query.jars.clone(),
    };
    let mut index = Index::new(&sources);
    let file = index.load(&text(&query.path), true).context("This file can't be read")?;
    index.into_libraries = true;
    look_up(&mut index, file).map_err(|error| match error.downcast::<Undeclared>() {
        Ok(undeclared) => Undeclared { missing: query.missing(), ..undeclared }.into(),
        Err(error) => error,
    })
}

/// `a/b/C.java`, from the source folder that Gradle projects have: `src/<set>/java`.
fn package_path(path: &str) -> Option<&str> {
    let (_, set) = path.rsplit_once("/src/")?;
    let (_, source) = set.split_once('/')?;
    source.strip_prefix("java/")
}

/// Reads files, so not for the main thread.
fn find(query: &JavaQuery) -> Result<Found> {
    let start = name_at_caret(query).context("There is no name to find usages of at the caret")?;
    let name = start.name;
    let scan = scan(query, &HashSet::from_iter([name.as_str()]));
    let mut index = Index::new(&scan.sources);
    let path = query.path.to_string_lossy().into_owned();
    let file = index.load(&path, true).context("This file can't be read")?;
    let mut known_heirs = Heirs::default();
    let declared = declarations_at(&mut index, file, start.range.start, &name)?;
    let mut targets = Vec::new();
    for symbol in &declared {
        targets.push(target(&mut index, &scan, &mut known_heirs, &name, *symbol));
    }
    let on_declaration = declared.iter().any(|(_, symbol)| *symbol == (file, start.range.start));
    let declaration = (!on_declaration).then(|| {
        let (_, (file, at)) = declared[0];
        (index.files[file].path.clone(), at)
    });
    let initial_value = match declared[..] {
        [(_, (file, at))] if has_initial_value(node_at(&index.files[file], at)) => {
            Some((index.files[file].path.clone(), at))
        }
        _ => None,
    };
    let declared_at = declared.iter().map(|(_, (file, at))| (index.files[*file].path.clone(), *at)).collect();
    drop(index);
    let mut usages = Vec::new();
    let mut unsure = Vec::new();
    let mut imports = Vec::new();
    for found in search(&query.effort, &scan, &targets) {
        usages.extend(found.usages);
        unsure.extend(found.unsure);
        imports.extend(found.imports);
    }
    unsure.retain(|place| !usages.contains(place));
    let called_by_library = targets.iter().any(|target| target.called_by_library);
    let (usages, unsure, imports) = (with_kinds(usages), with_kinds(unsure), by_file(imports));
    Ok(Found { name, declaration, initial_value, declared_at, usages, unsure, imports, called_by_library })
}

fn with_kinds(mut places: Vec<(String, Range<usize>, UsageKind)>) -> KindedRanges {
    places.sort_by(|a, b| (&a.0, a.1.start).cmp(&(&b.0, b.1.start)));
    places.dedup_by(|a, b| (&a.0, &a.1) == (&b.0, &b.1));
    let kinds = places.iter().map(|(_, _, kind)| *kind).collect();
    (by_file(places.into_iter().map(|(path, range, _)| (path, range)).collect()), kinds)
}

pub(crate) fn by_file(mut places: Vec<(String, Range<usize>)>) -> Ranges {
    places.sort_by(|a, b| (&a.0, a.1.start).cmp(&(&b.0, b.1.start)));
    places.dedup();
    let mut files: Ranges = Vec::new();
    for (path, range) in places {
        match files.last_mut().filter(|(last, _)| last.as_os_str() == path.as_str()) {
            Some((_, ranges)) => ranges.push(range),
            None => files.push((path.into(), vec![range])),
        }
    }
    files
}

pub(crate) type Declared = (Option<SymbolKind>, (FileId, usize));

/// What the name at `at` declares or means. `new Name()` means the constructor if there is one.
pub(crate) fn declarations_at(index: &mut Index, file: FileId, at: usize, name: &str) -> Result<Vec<Declared>> {
    let parsed = index.files[file].clone();
    let node = node_at(&parsed, at);
    if is_constructor_name(node) {
        return Ok(vec![(Some(SymbolKind::Constructor), (file, at))]);
    }
    let created = constructor_call(node).filter(|(call, _)| call.kind() != "enum_constant");
    if let Some((call, _)) = created
        && let Res::Sym(found, Sure::All | Sure::OneOf) = index.constructor(file, call)
    {
        return Ok(found.into_iter().map(|symbol| (Some(SymbolKind::Constructor), symbol)).collect());
    }
    match index.resolve(file, at) {
        Res::Sym(found, sure) if sure != Sure::No && !found.is_empty() => {
            Ok(found.into_iter().map(|symbol| (None, symbol)).collect())
        }
        Res::Sym(..) | Res::Unknown => {
            bail!(Undeclared::new(name, false))
        }
        Res::Lib => bail!(Undeclared::new(name, true)),
        Res::Other => bail!("Only classes, methods, fields, variables and type parameters can be looked up"),
    }
}

pub(crate) fn is_constructor_name(node: tree_sitter::Node) -> bool {
    node.parent().is_some_and(|parent| {
        parent.kind() == "constructor_declaration" && field(parent, "name").is_some_and(|name| name.id() == node.id())
    })
}

pub(crate) type Heirs = HashMap<TypeId, Vec<TypeId>>;

/// `id` and every project type below it, looked for once.
pub(crate) fn heirs_of(index: &mut Index, scan: &Scan, known: &mut Heirs, id: TypeId) -> Vec<TypeId> {
    known.entry(id).or_insert_with(|| heirs(index, scan, id)).clone()
}

pub(crate) fn target(
    index: &mut Index,
    scan: &Scan,
    known_heirs: &mut Heirs,
    name: &str,
    (kind, (file, at)): Declared,
) -> Target {
    let path = index.files[file].path.clone();
    let types = index.files[file].types.clone();
    let mut target = Target {
        kind: SymbolKind::Local,
        places: HashSet::from_iter([(path.clone(), at)]),
        arities: Vec::new(),
        names: vec![name.to_string()],
        file: None,
        called_by_library: false,
    };
    let method = types.iter().find_map(|id| {
        let method = index.types[*id].methods.iter().position(|method| method.at == at)?;
        Some((*id, method))
    });
    if kind == Some(SymbolKind::Constructor)
        && let Some((owner, constructor)) = method
    {
        let ty = index.types[owner].clone();
        let constructor = &ty.methods[constructor];
        target.kind = SymbolKind::Constructor;
        target.arities.push((constructor.params.len(), constructor.varargs));
        target.names.extend(["this".to_string(), "super".to_string()]);
        target.names.extend(ty.fields.iter().filter(|field| field.constant).map(|field| field.name.clone()));
        return target;
    }
    if types.iter().any(|id| index.types[*id].at == at && index.types[*id].kind != Kind::Anonymous) {
        target.kind = SymbolKind::Type;
        return target;
    }
    let component = types.iter().find_map(|id| index.types[*id].fields.iter().find(|field| field.at == at));
    let component = component.map(|field| field.component);
    // A component's accessor may be written out.
    let method = if component == Some(true) {
        types
            .iter()
            .find(|id| index.types[**id].fields.iter().any(|field| field.at == at))
            .and_then(|id| accessor(index, *id, name))
    } else {
        method
    };
    if let Some(method) = method {
        let (runs, called_by_library) = runs_through(index, scan, known_heirs, name, method);
        target.kind = SymbolKind::Method;
        target.called_by_library = called_by_library;
        for (owner, method) in runs {
            let ty = index.types[owner].clone();
            let path = index.files[ty.file].path.clone();
            let method = &ty.methods[method];
            target.places.insert((path.clone(), method.at));
            target.arities.push((method.params.len(), method.varargs));
            let component = ty.fields.iter().find(|field| field.component && field.name == name);
            if let Some(component) = component.filter(|_| method.params.is_empty()) {
                target.kind = SymbolKind::Component;
                target.places.insert((path, component.at));
            }
        }
        return target;
    }
    if component.is_some() {
        target.kind = SymbolKind::Field;
        return target;
    }
    target.file = Some(path);
    let parsed = index.files[file].clone();
    if node_at(&parsed, at).parent().is_some_and(|parent| parent.kind() == "type_parameter") {
        target.kind = SymbolKind::TypeParameter;
    }
    target
}

/// `id` and the methods that it overrides or implements, also where only a subclass brings it
/// together with an interface. `true` if some of them are, or may be, a library's.
fn runs_through(
    index: &mut Index,
    scan: &Scan,
    known_heirs: &mut Heirs,
    name: &str,
    id: MethodId,
) -> (Vec<MethodId>, bool) {
    let mut runs = vec![id];
    let mut called_by_library = false;
    let owner = index.types[id.0].clone();
    let method = &owner.methods[id.1];
    if method.is_static || method.is_private {
        return (runs, false);
    }
    let heirs = if matches!(owner.kind, Kind::Class | Kind::Enum) {
        heirs_of(index, scan, known_heirs, id.0)
    } else {
        vec![id.0]
    };
    for heir in &heirs {
        let mut inherited = Vec::new();
        let gap = index.find_methods(*heir, name, &mut HashSet::default(), &mut inherited);
        if *heir == id.0 {
            called_by_library |= gap != Gap::None && is_marked_override(index, id);
        } else if !inherited.contains(&id) || inherited.iter().any(|other| other.0 != id.0 && heirs.contains(&other.0))
        {
            // It is overridden there, or inherited by nothing.
            continue;
        }
        for other in inherited {
            let declared = &index.types[other.0].methods[other.1];
            if runs.contains(&other) || declared.is_static || declared.is_private {
                continue;
            }
            match index.same_signature(*heir, id, other) {
                Some(true) if index.files[index.types[other.0].file].project => runs.push(other),
                Some(false) => {}
                _ => called_by_library = true,
            }
        }
    }
    (runs, called_by_library)
}

fn is_marked_override(index: &Index, (owner, method): MethodId) -> bool {
    let ty = &index.types[owner];
    let parsed = &index.files[ty.file];
    let declaration = node_at(parsed, ty.methods[method].at).parent();
    declaration.is_some_and(|declaration| annotations(parsed, declaration).any(|name| name == "Override"))
}

/// The simple names of a declaration's annotations.
pub(crate) fn annotations<'t>(
    file: &'t crate::java_index::File,
    declaration: tree_sitter::Node<'t>,
) -> impl Iterator<Item = &'t str> {
    let modifiers = crate::java_index::child(declaration, "modifiers");
    let all = modifiers.map(crate::java_index::kids).unwrap_or_default().into_iter();
    let all = all.filter(|node| matches!(node.kind(), "annotation" | "marker_annotation"));
    all.filter_map(|node| field(node, "name"))
        .map(|name| crate::java_index::text(file, name))
        .map(|name| name.rsplit('.').next().unwrap_or(name))
}

#[derive(Default)]
pub(crate) struct Places {
    pub(crate) usages: Vec<(String, Range<usize>, UsageKind)>,
    pub(crate) unsure: Vec<(String, Range<usize>, UsageKind)>,
    /// They are no usages.
    pub(crate) imports: Vec<(String, Range<usize>)>,
}

/// The syntax doesn't tell a type from a variable in `Name.member`, nor a record's accessor from other methods.
const fn kind_for(target: SymbolKind, kind: UsageKind) -> UsageKind {
    match (target, kind) {
        (SymbolKind::Type, UsageKind::Read) => UsageKind::Other,
        (SymbolKind::Component, UsageKind::Call | UsageKind::Reference) => UsageKind::Read,
        _ => kind,
    }
}

/// The usages of each target.
pub(crate) fn search(effort: &Effort, scan: &Scan, targets: &[Target]) -> Vec<Places> {
    let mut names: Vec<&str> = targets.iter().flat_map(|target| target.names.iter().map(String::as_str)).collect();
    names.sort_unstable();
    names.dedup();
    let mut files: Vec<String> = Vec::new();
    for target in targets {
        match &target.file {
            Some(file) => files.push(file.clone()),
            None => files.extend(scan.with.get(&target.names[0]).into_iter().flatten().cloned()),
        }
    }
    files.sort_unstable();
    files.dedup();
    let mut named: Vec<Vec<usize>> = vec![Vec::new(); names.len()];
    for (number, target) in targets.iter().enumerate() {
        for name in &target.names {
            if let Ok(name) = names.binary_search(&name.as_str()) {
                named[name].push(number);
            }
        }
    }
    let constructors = targets.iter().any(|target| target.kind == SymbolKind::Constructor);
    let mut found: Vec<Places> = targets.iter().map(|_| Places::default()).collect();
    for (path, occurrences) in occurrences(effort, &scan.sources, &files, &names, constructors) {
        for occurrence in occurrences.into_iter().filter(|it| !it.only_named || it.is_import) {
            let place = (path.clone(), occurrence.range.start);
            for number in &named[occurrence.name] {
                let target = &targets[*number];
                if target.places.contains(&place) && !matches!(occurrence.role, Role::Constructor(_))
                    || target.file.as_ref().is_some_and(|file| *file != path)
                {
                    continue;
                }
                let place = || (path.clone(), occurrence.range.clone(), kind_for(target.kind, occurrence.kind));
                match belongs(target.kind, &target.places, &target.arities, occurrence.role, &occurrence.meaning) {
                    Belongs::Yes | Belongs::Shared if occurrence.is_import => {
                        found[*number].imports.push((path.clone(), occurrence.range.clone()));
                    }
                    _ if occurrence.is_import => {}
                    Belongs::Yes => found[*number].usages.push(place()),
                    Belongs::Maybe | Belongs::Shared => found[*number].unsure.push(place()),
                    Belongs::No => {}
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_maven::WhyMissing;
    use crate::java_maven::tests::add_jar_with;
    use crate::java_maven::tests::write_jar;
    use crate::java_search::short;
    use crate::java_search::tests::project;
    use crate::java_search::tests::project_and_repository;

    struct Lines {
        /// `File.java:line`, once for every usage.
        usages: Vec<String>,
        unsure: Vec<String>,
        declaration: Option<String>,
        declared_at: Vec<String>,
        imports: Vec<String>,
    }

    /// Finds the usages of what `^` is in front of.
    fn usages(files: &[(&str, &str)]) -> Result<Lines> {
        let (_directory, query) = project(files)?;
        usages_of(&query)
    }

    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn usages_of(query: &JavaQuery) -> Result<Lines> {
        let line = |path: &str, at: usize| {
            let source = std::fs::read_to_string(path).unwrap();
            format!("{}:{}", short(path), source[..at].matches('\n').count() + 1)
        };
        let lines = |found: Ranges| {
            let all = found.iter().flat_map(|(path, ranges)| ranges.iter().map(move |range| (path, range.start)));
            all.map(|(path, at)| line(&path.to_string_lossy(), at)).collect()
        };
        let found = find(query)?;
        Ok(Lines {
            usages: lines(found.usages.0),
            unsure: lines(found.unsure.0),
            declaration: found.declaration.map(|(path, at)| line(&path, at)),
            declared_at: found.declared_at.iter().map(|(path, at)| line(path, *at)).collect(),
            imports: lines(found.imports),
        })
    }

    /// The lines of the usages in one file, `A.java`.
    fn lines_in(source: &str) -> Vec<usize> {
        let found = usages(&[("src/main/java/A.java", source)]).unwrap();
        assert!(found.unsure.is_empty());
        found.usages.iter().map(|line| line.split(':').nth(1).unwrap().parse().unwrap()).collect()
    }

    const LIBRARY: [(&str, &str); 2] = [
        (
            "core/src/main/java/core/QueryImpl.java",
            "package core;\nclass QueryImpl<T> implements Query<T> {\n  public Query<T> skip(int n) { return this; }\n  void run() { skip(1); }\n}",
        ),
        (
            "core/src/test/java/core/QueryTest.java",
            "package core;\nclass QueryTest {\n  void test(Query<String> q) { q.skip(2); }\n}",
        ),
    ];

    #[test]
    fn test_usages_from_a_repository_next_to_the_project() -> Result<()> {
        let query = (
            "core/src/main/java/core/Query.java",
            "package core;\npublic interface Query<T> {\n  Query<T> ^skip(int n);\n}",
        );
        let user = (
            "app/src/main/java/app/User.java",
            "package app;\nimport core.Query;\nclass User {\n  void a(Query<User> q) { q.skip(3).skip(4); }\n  int skip(int n) { return skip(n); }\n}",
        );
        let (_directory, query) = project_and_repository(&[user], &[&LIBRARY[..], &[query]].concat())?;
        let found = usages_of(&query)?;
        assert_eq!(found.usages, ["User.java:4", "User.java:4", "QueryTest.java:3"]);
        assert!(found.unsure.is_empty());
        assert_eq!(found.declaration, None);
        Ok(())
    }

    #[test]
    fn test_usages_from_a_usage_in_a_repository() -> Result<()> {
        let query = (
            "core/src/main/java/core/Query.java",
            "package core;\npublic interface Query<T> { Query<T> skip(int n); }",
        );
        let caret = ("core/src/main/java/core/All.java", "package core;\nclass All { ^Query<String> all; }");
        let (_directory, query) = project_and_repository(&[], &[&LIBRARY[..], &[query, caret]].concat())?;
        assert_eq!(usages_of(&query)?.declaration.as_deref(), Some("Query.java:2"));
        Ok(())
    }

    #[test]
    fn test_imports_and_the_declaration_are_found_but_are_no_usages() -> Result<()> {
        let tool = "package a;\npublic class ^Tool {\n  Tool() {}\n  public static void run(int n) {}\n  public static void run() {}\n}";
        let user =
            "package b;\nimport a.Tool;\nimport static a.Tool.run;\nclass User { Tool tool; void b() { run(1); } }";
        let star = "package b;\nimport a.*;\nclass Star { Tool tool; }";
        let files = |tool| {
            [
                ("src/main/java/a/Tool.java", tool),
                ("src/main/java/b/User.java", user),
                ("src/main/java/b/Star.java", star),
            ]
        };
        let found = usages(&files(tool))?;
        assert_eq!(found.usages, ["Star.java:3", "User.java:4"]);
        assert_eq!(found.imports, ["User.java:2", "User.java:3"]);
        assert_eq!((found.declaration, found.declared_at), (None, vec!["Tool.java:2".to_string()]));
        // One import names both methods.
        let method = tool.replace('^', "").replace("run(int", "^run(int");
        let found = usages(&files(&method))?;
        assert_eq!((found.usages, found.imports), (vec!["User.java:4".to_string()], vec!["User.java:3".to_string()]));
        assert!(found.unsure.is_empty());
        Ok(())
    }

    #[test]
    fn test_not_searched() {
        assert!(not_searched("size").starts_with("Usages of size can't be looked up here"));
    }

    fn error(files: &[(&str, &str)]) -> String {
        usages(files).map(|_| ()).unwrap_err().to_string()
    }

    const SHAPES: [(&str, &str); 3] = [
        (
            "src/main/java/Shape.java",
            "interface Shape {\n  int area();\n  default int twice() { return area() * 2; }\n}",
        ),
        (
            "src/main/java/Circle.java",
            "class Circle implements Shape {\n  public int area() { return 1; }\n  int area(int scale) { return area() * scale; }\n}",
        ),
        ("src/main/java/Square.java", "class Square implements Shape {\n  public int area() { return 2; }\n}"),
    ];

    fn shapes(caret_in: &str, name: &str, user: &str) -> Lines {
        let mut files: Vec<(&str, String)> = SHAPES.iter().map(|(path, source)| (*path, source.to_string())).collect();
        files.push(("src/main/java/User.java", user.to_string()));
        for (path, source) in &mut files {
            if path.ends_with(caret_in) {
                let at = source.find(name).unwrap();
                source.insert(at, '^');
            }
        }
        usages(&files.iter().map(|(path, source)| (*path, source.as_str())).collect::<Vec<_>>()).unwrap()
    }

    const USER: &str = "class User {\n  int a(Shape s) { return s.area(); }\n  int b(Circle c) { return c.area(); }\n  int c(Square q) { return q.area(); }\n  int d(Circle c) { return c.area(3); }\n}";

    #[test]
    fn test_method_usages_include_calls_through_what_it_implements() {
        let circle = shapes("Circle.java", "area()", USER);
        assert_eq!(circle.usages, ["Circle.java:3", "Shape.java:3", "User.java:2", "User.java:3"]);
        assert_eq!((circle.unsure.len(), circle.declaration), (0, None));
        // A call of an implementation can't run what it implements.
        assert_eq!(shapes("Shape.java", "area()", USER).usages, ["Shape.java:3", "User.java:2"]);
        assert_eq!(shapes("Circle.java", "area(int", USER).usages, ["User.java:5"]);
    }

    #[test]
    fn test_usages_from_a_usage_name_the_declaration() {
        let found = shapes("User.java", "area(3)", USER);
        assert_eq!((found.usages, found.declaration), (vec!["User.java:5".into()], Some("Circle.java:3".into())));
    }

    #[test]
    fn test_method_that_a_subclass_brings_to_an_interface() {
        let found = usages(&[
            ("src/main/java/Base.java", "class Base {\n  public void ^run() {}\n}"),
            ("src/main/java/Job.java", "interface Job {\n  void run();\n}"),
            ("src/main/java/Both.java", "class Both extends Base implements Job {\n}"),
            ("src/main/java/Own.java", "class Own extends Base implements Job {\n  public void run() {}\n}"),
            ("src/main/java/User.java", "class User {\n  void a(Job j) { j.run(); }\n  void b(Own o) { o.run(); }\n}"),
        ]);
        assert_eq!(found.unwrap().usages, ["User.java:2"]);
    }

    #[test]
    fn test_uncertain_usages_are_apart() {
        let user =
            "class User {\n  int a(Unknown u) { return u.area(); }\n  int b(Unknown u) { return u.area(1, 2); }\n}";
        let found = shapes("Circle.java", "area()", user);
        assert_eq!(found.usages, ["Circle.java:3", "Shape.java:3"]);
        assert_eq!(found.unsure, ["User.java:2"]);
    }

    #[test]
    fn test_field_and_variable_usages() {
        let field = "class A {\n  int ^a;\n  int b(int a) { return a + this.a; }\n  int c() { return a; }\n}";
        assert_eq!(lines_in(field), [3, 4]);
        let local = "class A {\n  int a;\n  int b(int ^a) {\n    return a + this.a;\n  }\n}";
        assert_eq!(lines_in(local), [4]);
        let type_parameter = "class A<^T> {\n  T a;\n  <T> T b(T t) { return t; }\n  T c() { return a; }\n}";
        assert_eq!(lines_in(type_parameter), [2, 4]);
        assert_eq!(lines_in("enum A {\n  ^X, Y;\n  A a = X;\n  A b = A.Y;\n}"), [3]);
    }

    #[test]
    fn test_record_component_usages_are_those_of_the_accessor_too() {
        let source = "record A(int ^x) {\n  int a() { return x; }\n  int b(A o) { return o.x(); }\n}";
        assert_eq!(lines_in(source), [2, 3]);
        assert_eq!(
            lines_in("record A(int x) {\n  public int ^x() { return x; }\n  int b(A o) { return o.x(); }\n}"),
            [2, 3]
        );
    }

    #[test]
    fn test_type_usages_without_imports_and_constructors() {
        let files = |caret: &str| {
            let circle =
                "package a;\npublic class Circle {\n  public Circle(int r) {}\n  public Circle() { this(1); }\n}";
            let user = "package b;\nimport a.Circle;\nclass User extends Circle {\n  User() { super(2); }\n  Circle a = new Circle();\n  Circle b = new Circle(3);\n}";
            let sources = [("src/main/java/a/Circle.java", circle), ("src/main/java/b/User.java", user)];
            let sources = sources.map(|(path, source)| (path, source.replacen(caret, &format!("^{caret}"), 1)));
            let sources: Vec<_> = sources.iter().map(|(path, source)| (*path, source.as_str())).collect();
            usages(&sources).unwrap()
        };
        let class = files("Circle {");
        assert_eq!(class.usages, ["User.java:3", "User.java:5", "User.java:5", "User.java:6", "User.java:6"]);
        assert_eq!(files("Circle(int").usages, ["Circle.java:4", "User.java:4", "User.java:6"]);
        assert_eq!(files("Circle() {").usages, ["User.java:5"]);
        let created = files("Circle(3)");
        assert_eq!((created.usages.len(), created.declaration.as_deref()), (3, Some("Circle.java:3")));
    }

    #[test]
    fn test_constructor_usages_by_constants_and_references() {
        assert_eq!(lines_in("enum A {\n  X(1),\n  Y;\n  ^A(int a) {}\n  A() {}\n}"), [2]);
        let source = "class A {\n  ^A(String s) {}\n  java.util.function.Function<String, A> f = A::new;\n  Object o = new A(\"\") {};\n}";
        assert_eq!(lines_in(source), [3, 4]);
        // `new A(1)` may run the constructor that isn't written out.
        let found =
            usages(&[("src/main/java/A.java", "record A(int x) {\n  ^A(String s) { this(1); }\n  A a = new A(1);\n}")]);
        let found = found.unwrap();
        assert_eq!((found.usages.len(), found.unsure.len()), (0, 2));
    }

    #[test]
    fn test_kinds_fit_what_is_searched() {
        let kinds = |source: &str| {
            let (_directory, query) = project(&[("src/main/java/A.java", source)]).unwrap();
            let found = find(&query).unwrap();
            (found.usages.1, found.initial_value.is_some())
        };
        use UsageKind::*;
        let field = "class A {\n  int ^a = 1;\n  int b() { this.a += 2; return a; }\n}";
        assert_eq!(kinds(field), (vec![Write, Read], true));
        // `A.b` names the type, `x.a()` reads the component.
        assert_eq!(
            kinds("class ^A {\n  static int b;\n  int c = A.b;\n  A d = new A();\n}").0,
            [Other, Declaration, New]
        );
        let component = "record A(int ^a) {\n  A { a = 1; }\n  int b(A x) { return x.a(); }\n}";
        assert!(kinds(component).0.ends_with(&[Read]));
        assert_eq!(
            kinds("class A {\n  void ^a() {}\n  Runnable b = this::a;\n  void c() { a(); }\n}").0,
            [Reference, Call]
        );
    }

    #[test]
    fn test_uncertain_usages_have_kinds_too() {
        let (_directory, query) =
            project(&[("src/main/java/A.java", "class A {\n  int ^a;\n  void b(Unknown u) { u.a = 1; a = u.a; }\n}")])
                .unwrap();
        let found = find(&query).unwrap();
        assert_eq!(found.usages.1, [UsageKind::Write]);
        assert_eq!(found.unsure.1, [UsageKind::Write, UsageKind::Read]);
    }

    #[test]
    fn test_methods_that_a_library_may_call() {
        let called = |source: &str| {
            let (_directory, query) = project(&[("src/main/java/A.java", source)]).unwrap();
            find(&query).unwrap().called_by_library
        };
        assert!(called("class A { public String ^toString() { return null; } }"));
        assert!(called("class A implements Runnable { public void ^run() {} }"));
        assert!(called("class A extends lib.Unknown { @Override void ^start() {} }"));
        assert!(!called("class A extends lib.Unknown { void ^start() {} }"));
        assert!(!called("class A implements Runnable { public void run() {} void ^run(int a) {} }"));
        assert!(!called("class A { static void ^toString(int a) {} }"));
    }

    #[test]
    fn test_declarations_without_reading_the_whole_project() {
        let declared = |caret: &str, from: &str| {
            let user = USER.replacen(
                "}\n}",
                "}\n  int area;\n  Circle one() { return new Circle(); }\n  int e() { return one().area(); }\n}",
                1,
            );
            let mut files: Vec<_> = SHAPES.iter().map(|(path, source)| (*path, source.to_string())).collect();
            files.push((
                "src/main/java/User.java",
                user.replacen(from, &from.replacen(caret, &format!("^{caret}"), 1), 1),
            ));
            let files: Vec<_> = files.iter().map(|(path, source)| (*path, source.as_str())).collect();
            let (_directory, query) = project(&files).unwrap();
            let (_, places) = declarations(&query).ok()?;
            Some(places.iter().map(|(path, _)| short(&path.to_string_lossy()).to_string()).collect::<Vec<_>>())
        };
        assert_eq!(declared("area", "one().area").unwrap(), ["Circle.java"]);
        assert_eq!(declared("Circle", "new Circle").unwrap(), ["Circle.java"]);
        assert_eq!(declared("return", "return"), None);
    }

    #[test]
    fn test_package_path() {
        assert_eq!(package_path("/p/one/src/main/java/a/b/C.java"), Some("a/b/C.java"));
        assert_eq!(package_path("/src/p/src/test/java/C.java"), Some("C.java"));
        assert_eq!(package_path("/p/one/C.java"), None);
    }

    #[test]
    fn test_says_why_there_are_none() {
        let one = |source: &str| error(&[("src/main/java/A.java", source)]);
        assert!(one("class A { ^ }").starts_with("There is no name"));
        assert!(one("class A { ^String s; }").contains("declared in a library"));
        assert!(
            one("class A { Object o = a.^b; }").contains("certain")
                || one("class A { Object o = a.^b; }").contains("library")
        );
    }

    /// What the name after `^` is declared as: `Day.java: plus(int days)`.
    fn declared(source: &str) -> Vec<String> {
        let other = "package a; import java.time.Day; public class Other { public static final Day START = null; public Day day; public Other next() { return this; } }";
        let files = [("src/main/java/a/Other.java", other), ("src/main/java/a/A.java", source)];
        declared_in(&files)
    }

    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn declared_in(files: &[(&str, &str)]) -> Vec<String> {
        let (_directory, query) = project(files).unwrap();
        let Ok((_, found)) = declarations(&query) else { return Vec::new() };
        let places = found.iter().flat_map(|(path, ranges)| ranges.iter().map(move |range| (path, range.start)));
        let shown = places.map(|(path, at)| {
            let source = std::fs::read_to_string(path).unwrap();
            let end = source[at..].find([')', ';', '{']).unwrap();
            let file = path.file_name().unwrap().to_string_lossy();
            format!("{file}: {}", &source[at..at + end])
        });
        shown.collect()
    }

    #[test]
    fn test_declarations_in_libraries() {
        let body = |code: &str| {
            declared(&format!(
                "package a; import java.time.Day; import java.util.List; import static a.Other.START;\n\
                 class A extends B {{\n  static final Day FIRST = Day.parse(\"\");\n  Day lower;\n  Day day(int i) {{ return null; }}\n  \
                 void m(Day given, Other other, List<Day> days) {{\n    {code}\n  }}\n}}\nclass B {{ Day inherited; }}"
            ))
        };
        for code in [
            "FIRST.^plus(1);",
            "m(FIRST, null, null, FIRST.^plus(1));",
            "Other.START.^plus(1);",
            "START.^plus(1);",
            "lower.^plus(1);",
            "this.lower.^plus(1);",
            "inherited.^plus(1);",
            "Day local = given; local.^plus(1);",
            "given.^plus(1);",
            "var first = Day.parse(\"\"); first.^plus(1);",
        ] {
            assert_eq!(body(code), ["Day.java: plus(int days"], "{code}");
        }
        assert_eq!(body("Day.^parse(\"\");"), ["Day.java: parse(String s"]);
        assert_eq!(body("^Day.parse(\"\");"), ["Day.java: Day implements Moment "]);
        // Inherited by the library's class.
        assert_eq!(body("FIRST.^text();"), ["Day.java: text("]);
    }

    #[test]
    fn test_declarations_behind_calls() {
        let body = |code: &str| {
            declared(&format!(
                "package a; import java.time.Day; import java.util.List; import org.none.Gone;\n\
                 class A {{\n  static final Day FIRST = null;\n  Day day(int i) {{ return null; }}\n  \
                 void m(Other other, List<Other> others, Gone gone) {{\n    {code}\n  }}\n}}"
            ))
        };
        for code in [
            "FIRST.plus(1).^at(0);",
            "FIRST\n      .plus(1) // next\n      .plus(2)\n      .^at(0);",
            "day(3).^at(0);",
            "this.day(3).plus(1).^at(0);",
            "Day.parse(\"\").plus(1).^at(0);",
            "new Other().day.^at(0);",
            "new Other().next().day.plus(1).^at(0);",
            "other.next().next().day.^at(0);",
            "others.get(0).day.^at(0);",
            "others.map(o -> o.next().day).get(0).^at(0);",
            "others.map(Other::next).get(0).day.^at(0);",
            "others.forEach(o -> o.next().day.^at(0));",
            "var day = other.next().day.plus(1); day.^at(0);",
        ] {
            assert_eq!(body(code), ["Day.java: at(int hour"], "{code}");
        }
        assert_eq!(body("FIRST.plus(1).^at(\"\");"), ["Day.java: at(String hour"]);
        assert_eq!(body("other.next().^next();"), ["Other.java: next("]);
        // Either overload is possible.
        assert_eq!(body("FIRST.plus(1).^at(gone.b());").len(), 2);
        // Never a guess behind something unknown.
        assert!(body("gone.b().^at(0);").is_empty());
        assert!(body("gone.b().^day(0);").is_empty());
    }

    /// Asks what the name at `^` in a test of a project with a library means: the declarations' lines, or why
    /// there is none.
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn declared_with_library(source: &str) -> Result<Vec<String>, String> {
        const ASSERTIONS: &str = "package org.check;
import java.util.function.Consumer;
public class Assertions {
  public static BooleanAssert that(boolean actual) { return null; }
  public static BooleanAssert that(boolean[] actual) { return null; }
  public static IntAssert that(int actual) { return null; }
  public static IntAssert that(long actual) { return null; }
  public static IntAssert that(int[] actual) { return null; }
  public static IntAssert that(java.time.Day actual) { return null; }
  public static IntAssert that(Integer actual) { return null; }
  public static <T> ObjectAssert<T> that(T actual) { return null; }
  public static <T> ObjectAssert<T> that(T[] actual) { return null; }
}
class BooleanAssert { public void isTrue() {} }
class IntAssert {
  public IntAssert isBetween(int a, int b) { return this; }
}
class ObjectAssert<T> {
  public ObjectAssert<T> satisfies(Consumer<? super T>... all) { return this; }
  public ObjectAssert<T> satisfies(ThrowingConsumer<? super T>... all) { return this; }
}
interface ThrowingConsumer<I> extends Consumer<I> {
  default void accept(I input) {}
  void acceptThrows(I input) throws Throwable;
}
";
        let (_directory, query) = project(&[("src/test/java/ATest.java", source)]).unwrap();
        let cache = query.roots[0].join("gradle");
        let add = add_jar_with;
        add(&cache, "org.check/check", "1.0", "", &[("org/check/Assertions.class", "")]);
        add(&cache, "org.check/check", "1.0", "-sources", &[("org/check/Assertions.java", ASSERTIONS)]);
        add(&cache, "org.gone/gone", "2.0", "", &[("org/gone/Gone.class", "")]);
        match declarations(&query) {
            Ok((_, places)) => {
                let places = places.iter().flat_map(|(path, ranges)| ranges.iter().map(move |range| (path, range)));
                let line = |(path, range): (&PathBuf, &Range<usize>)| {
                    let text = std::fs::read_to_string(path).unwrap();
                    text[..range.start].rsplit('\n').next().unwrap().trim_start().to_string()
                        + text[range.start..].split(['{', ';']).next().unwrap().trim()
                };
                Ok(places.map(line).collect())
            }
            Err(error) => Err(error.downcast::<Undeclared>().unwrap().why_no_definition()),
        }
    }

    #[test]
    fn test_declarations_in_maven_libraries() {
        let declared = |statement: &str| {
            let source = "import static org.check.Assertions.that; import org.gone.Gone; class ATest { boolean flag; \
                          int count() { return 1; } int[] all; String[] names; Gone gone; void test() { STATEMENT } }";
            declared_with_library(&source.replace("STATEMENT", statement))
        };
        let one = |line: &str| Ok(vec![line.to_string()]);
        assert_eq!(declared("^that(flag).isTrue();"), one("public static BooleanAssert that(boolean actual)"));
        assert_eq!(declared("^that(count());"), one("public static IntAssert that(int actual)"));
        let day = "public static IntAssert that(java.time.Day actual)";
        assert_eq!(declared("^that(java.time.Day.parse(null));"), one(day));
        assert_eq!(declared("^that(all);"), one("public static IntAssert that(int[] actual)"));
        assert_eq!(declared("^that(\"text\");"), one("public static <T> ObjectAssert<T> that(T actual)"));
        assert_eq!(declared("^that(names);"), one("public static <T> ObjectAssert<T> that(T[] actual)"));
        assert_eq!(
            declared("that(count()).isBetween(1, 2).^isBetween(1, 3);"),
            one("public IntAssert isBetween(int a, int b)")
        );
        // The more specific of two functional interfaces, whose parameter tells what a lambda gets.
        assert_eq!(
            declared("that(this).^satisfies(it -> it.count());"),
            one("public ObjectAssert<T> satisfies(ThrowingConsumer<? super T>... all)")
        );
        assert_eq!(
            declared("that(this).satisfies(it -> it.^count());").unwrap(),
            ["import static org.check.Assertions.that; import org.gone.Gone; class ATest { boolean flag; int count()"]
        );

        assert_eq!(
            declared("gone.^go();").unwrap_err(),
            "go can't be shown. The source of gone 2.0 isn't on this Mac and has to be downloaded first (about 10 KB)"
        );
        assert!(declared("that(gone.go()).^any();").unwrap_err().contains("The source of gone 2.0"));
    }

    /// The jar `lib/one-1.0.jar` that the module `pay` keeps has `a.Shape` and `a.Dot`.
    fn declared_with_jar(files: &[(&str, &str)], sources: bool) -> Result<Vec<String>, String> {
        let build = ("pay/build.gradle", "dependencies { implementation files('lib/one-1.0.jar') }");
        let (directory, query) = project(&[files, &[build]].concat()).unwrap();
        let lib = directory.path().join("project/pay/lib");
        write_jar(&lib.join("one-1.0.jar"), &[("a/Shape.class", ""), ("a/Dot.class", "")]);
        if sources {
            let shape = ("a/Shape.java", "package a; public interface Shape { int size(); }");
            let dot =
                ("a/Dot.java", "package a; public class Dot implements Shape { public int size() { return 1; } }");
            write_jar(&lib.join("one-1.0-sources.jar"), &[shape, dot]);
        }
        let (_, places) = declarations(&query).map_err(|error| error.to_string())?;
        let places = places.iter().map(|(path, _)| {
            let path = path.to_str().unwrap();
            path.rsplit_once("project/").map_or_else(|| path.split("one-1.0/").nth(1), |(_, path)| Some(path))
        });
        Ok(places.map(|path| path.unwrap().to_string()).collect())
    }

    #[test]
    fn test_declarations_in_a_jar_of_the_module() {
        let declared = |files: &[(&str, &str)]| declared_with_jar(files, true).unwrap_or_default();
        let source = "import a.Dot; class A { int b = new Dot().^size(); }";
        let (pay, other) = (("pay/src/main/java/A.java", source), ("other/src/main/java/A.java", source));
        assert_eq!(declared(&[pay]), ["a/Dot.java"]);
        // Another module doesn't see it.
        assert!(declared(&[other]).is_empty());
        let same = "package a; public class Dot { public int size() { return 2; } }";
        // A class of the project is only meant where the module can see it.
        let in_other = ("other/src/main/java/a/Dot.java", same);
        assert_eq!(declared(&[pay, in_other]), ["a/Dot.java"]);
        assert_eq!(declared(&[other, in_other]), ["other/src/main/java/a/Dot.java"]);
        let in_pay = ("pay/src/main/java/a/Dot.java", same);
        assert_eq!(declared(&[pay, in_pay]), ["pay/src/main/java/a/Dot.java"]);
        assert_eq!(declared(&[pay, in_pay, in_other]), ["pay/src/main/java/a/Dot.java"]);

        let why = declared_with_jar(&[pay], false).unwrap_err();
        assert!(why.contains("The source of one-1.0 is missing"), "{why}");
        // Nor is that of another module shown instead.
        declared_with_jar(&[pay, in_other], false).unwrap_err();
    }

    #[test]
    fn test_why_no_definition() {
        let undeclared = |in_library| Undeclared { name: "at".into(), in_library, missing: Vec::new() };
        assert!(undeclared(true).why_no_definition().starts_with("The source of at wasn't found"));
        assert!(undeclared(false).why_no_definition().starts_with("It isn't certain what at means"));
        let missing = |library: &str| Missing { library: library.into(), why: WhyMissing::NotInSource };
        let without =
            |in_library| Undeclared { missing: vec![missing("a 1"), missing("b 2")], ..undeclared(in_library) };
        let why = without(true).why_no_definition();
        assert!(why.starts_with("at can't be shown. The source of a 1 has") && why.contains(". The source of b 2 has"));
        assert_eq!(without(true).to_string(), why);
        assert!(without(false).why_no_definition().starts_with("It isn't certain what at means here. The source of a"));
        assert!(undeclared(true).to_string().contains("declared in a library"));
        assert!(undeclared(false).to_string().contains("It isn't certain"));
    }
}
