//! The sources of Maven libraries, from the `-sources.jar` files that Gradle already has in its cache. Nothing is
//! downloaded and nothing is written there: only the class that is asked for is taken out, to the app's own cache.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::hash::Hash as _;
use std::hash::Hasher as _;
use std::io::BufReader;
use std::io::Read as _;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::SystemTime;

use aho_corasick::AhoCorasick;
use language::LibraryRoot;

use crate::java_archive::Archive;
use crate::java_archive::write_file;

/// Versions by `group/artifact`, and how often they are named.
type Versions = HashMap<String, BTreeMap<String, usize>>;

/// Which version of an artifact is shown, and why that isn't certain.
#[derive(Debug, PartialEq, Eq)]
struct Choice {
    version: String,
    doubt: Option<String>,
}

/// Finds classes of libraries for one lookup of a project.
pub(crate) struct MavenSources {
    /// Gradle's, `<cache>/<group>/<artifact>/<version>/<hash>/<jar>`.
    cache: PathBuf,
    taken_out: PathBuf,
    roots: Vec<PathBuf>,
    gradle_files: Vec<PathBuf>,
    index: OnceLock<Arc<Index>>,
    project: OnceLock<ProjectVersions>,
    found: Mutex<HashMap<String, Option<PathBuf>>>,
    /// Libraries that have a class that was asked for, but no source of it.
    missing: Mutex<BTreeSet<Missing>>,
}

/// A library that has a class, but no source of it to show.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Missing {
    /// `gson 2.14.0`
    pub(crate) library: String,
    pub(crate) why: WhyMissing,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum WhyMissing {
    /// It isn't in Gradle's cache.
    NotDownloaded {
        /// Roughly, in bytes.
        size: Option<u64>,
        /// The versions that have it.
        others: Vec<String>,
    },
    /// The library's source has no such Java file.
    NotInSource,
    /// The project keeps the library's jar, but without its source.
    NoSourceJar,
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let library = &self.library;
        match &self.why {
            WhyMissing::NotDownloaded { size, others } => {
                write!(f, "The source of {library} isn't on this Mac and has to be downloaded first")?;
                if let Some(size) = size {
                    write!(f, " (about {})", rounded(*size))?;
                }
                if others.is_empty() { Ok(()) } else { write!(f, ". Only that of {} is there", others.join(", ")) }
            }
            WhyMissing::NoSourceJar => {
                write!(
                    f,
                    "The source of {library} is missing: the project has its jar, but no {library}-sources.jar next to it"
                )
            }
            WhyMissing::NotInSource => {
                write!(f, "The source of {library} has no Java file for it. It may be generated or in another language")
            }
        }
    }
}

/// A source jar compared to the jar with the classes: the median of about 480 libraries. Four of five large ones are
/// within half and double of it.
const fn size_of_source(jar: u64) -> u64 {
    jar * 7 / 10
}

fn rounded(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        size if size >= 9.5 => format!("{size:.0} MB"),
        size if size >= 0.95 => format!("{size:.1} MB"),
        size => format!("{:.0} KB", (size * 100.).ceil() * 10.),
    }
}

struct ProjectVersions {
    /// Written in the build files.
    pinned: Versions,
    /// Those of the last builds.
    used: Arc<Versions>,
}

/// Which artifacts have classes in a package.
struct Index {
    stamp: u64,
    /// `group/artifact`
    artifacts: Vec<Box<str>>,
    packages: HashMap<Box<str>, Vec<u32>>,
}

/// Why the version of an opened library isn't certain, by the folder its classes are taken out to.
static DOUBTS: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);

/// Where classes are taken out to: `<dir>/<group>/<artifact>-<version>/…`.
pub(crate) fn maven_sources_dir() -> PathBuf {
    paths::temp_dir().join("maven-sources")
}

/// The library that a taken out class belongs to.
pub(crate) fn maven_library(abs_path: &Path) -> Option<LibraryRoot> {
    let dir = maven_sources_dir();
    let mut parts = abs_path.strip_prefix(&dir).ok()?.components();
    let (group, name) = (parts.next()?, parts.next()?);
    Some(LibraryRoot { path: dir.join(group).join(name), name: name.as_os_str().to_string_lossy().into_owned() })
}

/// What to say when a class of a library is opened whose version isn't certain.
pub fn version_doubt(abs_path: &Path) -> Option<String> {
    let library = maven_library(abs_path)?;
    DOUBTS.lock().ok()?.as_ref()?.get(&library.path).cloned()
}

impl MavenSources {
    pub(crate) fn new(roots: Vec<PathBuf>, gradle_files: Vec<PathBuf>) -> Self {
        let home = std::env::var_os("GRADLE_USER_HOME").map(PathBuf::from);
        let home = home.unwrap_or_else(|| paths::home_dir().join(".gradle"));
        Self::with_cache(home.join("caches/modules-2/files-2.1"), maven_sources_dir(), roots, gradle_files)
    }

    pub(crate) fn with_cache(
        cache: PathBuf,
        taken_out: PathBuf,
        roots: Vec<PathBuf>,
        gradle_files: Vec<PathBuf>,
    ) -> Self {
        Self {
            cache,
            taken_out,
            roots,
            gradle_files,
            index: OnceLock::new(),
            project: OnceLock::new(),
            found: Mutex::default(),
            missing: Mutex::default(),
        }
    }

    /// The file of `relative` (`org/slf4j/Logger.java`), taken out of its library the first time.
    pub(crate) fn source(&self, relative: &str) -> Option<PathBuf> {
        // Held during the lookup, so that no one reads a file that is just being taken out.
        let mut found = self.found.lock().ok()?;
        if let Some(file) = found.get(relative) {
            return file.clone();
        }
        let file = self.find(relative);
        found.insert(relative.to_string(), file.clone());
        file
    }

    fn versions(&self) -> &ProjectVersions {
        self.project.get_or_init(|| ProjectVersions {
            pinned: pinned_versions(&self.roots, &self.gradle_files),
            used: used_versions(&self.roots),
        })
    }

    /// What a source set (`main`) of a module, by its folder below the project's, was last compiled with.
    pub(crate) fn class_path(&self, module: &str, set: &str) -> Option<ClassPath> {
        let recorded = self.class_paths();
        let output = format!("/{module}");
        let mut found: Option<ClassPath> = None;
        for class_path in recorded.iter() {
            let is_module = class_path.output.trim_end_matches("/build").ends_with(&output);
            let is_set = class_path.set.eq_ignore_ascii_case(if set == "main" { "" } else { set });
            if (is_module || class_path.output.ends_with(&output)) && is_set {
                let found = found.get_or_insert_default();
                found.jars.extend(class_path.jars.iter().cloned());
                found.folders.extend(class_path.folders.iter().cloned());
            }
        }
        found
    }

    /// The public classes with this name in the libraries of `class_path`, or in all that the project uses: the full
    /// name, and whether it is an annotation.
    pub(crate) fn classes_named(&self, name: &str, class_path: Option<&ClassPath>) -> Vec<(String, bool)> {
        let used = class_path.map(|class_path| class_path.jars.iter().cloned().collect::<Vec<_>>());
        let used = used.unwrap_or_else(|| {
            let project = self.versions();
            let artifacts: BTreeSet<_> = project.pinned.keys().chain(project.used.keys()).collect();
            let chosen = artifacts.into_iter().filter_map(|artifact| {
                let cached = names(&self.cache.join(artifact));
                let choice = choose(artifact, &cached, project.used.get(artifact), project.pinned.get(artifact))?;
                Some((artifact.clone(), choice.version))
            });
            chosen.collect()
        });
        let jars = used.into_iter().flat_map(|(artifact, version)| self.jars_of(&artifact, &version).classes);
        let mut found: Vec<_> = jars.flat_map(|jar| public_classes(&jar, name)).collect();
        found.sort();
        found.dedup();
        found
    }

    /// The libraries that a source was asked from in vain.
    pub(crate) fn missing(&self) -> Vec<Missing> {
        self.missing.lock().map(|missing| missing.iter().cloned().collect()).unwrap_or_default()
    }

    fn jars_of(&self, artifact: &str, version: &str) -> Jars {
        jars(&self.cache.join(artifact).join(version))
    }

    fn class_paths(&self) -> Arc<Vec<ClassPath>> {
        static LAST: Mutex<Option<Recorded<Vec<ClassPath>>>> = Mutex::new(None);
        from_record(&self.roots, &LAST, recorded_class_paths)
    }

    /// The source jars of the libraries that the project's code is compiled with, and where classes of each are taken
    /// out to. Without a record of a build, those that the build files name.
    pub(crate) fn used_sources(&self) -> Vec<(PathBuf, PathBuf)> {
        let project = self.versions();
        let class_paths = self.class_paths();
        let mut artifacts: BTreeSet<&String> =
            class_paths.iter().flat_map(|class_path| &class_path.jars).map(|(artifact, _)| artifact).collect();
        if artifacts.is_empty() {
            artifacts = project.pinned.keys().collect();
        }
        let mut found = Vec::new();
        for artifact in artifacts {
            let cached = names(&self.cache.join(artifact));
            let choice = choose(artifact, &cached, project.used.get(artifact), project.pinned.get(artifact));
            let (Some(choice), Some((group, name))) = (choice, artifact.split_once('/')) else { continue };
            let folder = self.taken_out.join(group).join(format!("{name}-{}", choice.version));
            let sources = self.jars_of(artifact, &choice.version).sources;
            found.extend(sources.into_iter().map(|jar| (jar, folder.clone())));
        }
        found
    }

    /// The modules of repositories next to the project that its code is compiled with: the repository and the name.
    pub(crate) fn used_modules(&self, modules: Vec<(PathBuf, String, String)>) -> Vec<(PathBuf, String)> {
        modules_in(&self.class_paths(), modules)
    }

    /// The source jars that the class in `file` was taken out of.
    pub(crate) fn sources_of(&self, file: &Path) -> Vec<(PathBuf, PathBuf)> {
        let Ok(relative) = file.strip_prefix(&self.taken_out) else { return Vec::new() };
        let mut folders = relative.iter().filter_map(|folder| folder.to_str());
        let (Some(group), Some(library)) = (folders.next(), folders.next()) else { return Vec::new() };
        let folder = self.taken_out.join(group).join(library);
        let artifacts = names(&self.cache.join(group)).into_iter().filter_map(|name| {
            let version = library.strip_prefix(&name)?.strip_prefix('-')?;
            Some(self.jars_of(&format!("{group}/{name}"), version).sources)
        });
        artifacts.flatten().map(|jar| (jar, folder.clone())).collect()
    }

    fn find(&self, relative: &str) -> Option<PathBuf> {
        let class = relative.strip_suffix(".java")?;
        let (package, _) = class.rsplit_once('/')?;
        let index = self.index.get_or_init(|| index(&self.cache));
        let artifacts = index.packages.get(package)?;
        let project = self.versions();
        let class = format!("{class}.class");
        let mut having = Vec::new();
        for artifact in artifacts {
            let artifact = &*index.artifacts[*artifact as usize];
            let cached: Vec<String> = names(&self.cache.join(artifact));
            let (pinned, used) = (project.pinned.get(artifact), project.used.get(artifact));
            let known = pinned.is_some() || used.is_some();
            let Some(choice) = choose(artifact, &cached, used, pinned) else { continue };
            let folder = self.cache.join(artifact).join(&choice.version);
            let jars = jars(&folder);
            let has_class = |jar: &PathBuf| Archive::open(jar).is_some_and(|it| it.names().any(|entry| entry == class));
            // A version that isn't in the cache can't be looked into; the others have the package.
            if jars.classes.is_empty() || jars.classes.iter().any(has_class) {
                having.push((known, artifact, choice, jars));
            }
        }
        // Tools of the build have libraries too, which the project itself doesn't use.
        if having.iter().any(|(known, ..)| *known) {
            having.retain(|(known, ..)| *known);
        }
        let mut unseen = Vec::new();
        for at in 0..having.len() {
            let (_, artifact, choice, jars) = &having[at];
            let cached = names(&self.cache.join(artifact));
            let (group, name) = artifact.split_once('/')?;
            let library = format!("{name} {}", choice.version);
            let folder = self.taken_out.join(group).join(format!("{name}-{}", choice.version));
            let Some(file) = jars.sources.iter().find_map(|jar| take_out(jar, &folder, relative)) else {
                let why = if jars.sources.is_empty() {
                    let versions = cached.iter().filter(|version| !self.jars_of(artifact, version).sources.is_empty());
                    let sizes = jars.classes.iter().filter_map(|jar| Some(jar.metadata().ok()?.len()));
                    let size = sizes.sum::<u64>();
                    WhyMissing::NotDownloaded {
                        size: (size > 0).then(|| size_of_source(size)),
                        others: versions.cloned().collect(),
                    }
                } else {
                    WhyMissing::NotInSource
                };
                unseen.push(Missing { library, why });
                continue;
            };
            let others = having.iter().enumerate().filter(|(other, _)| *other != at);
            let others: Vec<_> = others.map(|(_, (_, artifact, ..))| artifact.replace('/', ":")).collect();
            let doubt = choice.doubt.clone().or_else(|| {
                let others = others.join(", ");
                (!others.is_empty()).then(|| format!("This is {library}. The same class is also in {others}"))
            });
            if let Ok(mut doubts) = DOUBTS.lock() {
                let doubts = doubts.get_or_insert_default();
                match doubt {
                    Some(doubt) => doubts.insert(folder, doubt),
                    None => doubts.remove(&folder),
                };
            }
            return Some(file);
        }
        if let Ok(mut missing) = self.missing.lock() {
            missing.extend(unseen);
        }
        None
    }
}

/// The full names of those with this simple name in a jar, and whether each is an annotation.
pub(crate) fn public_classes(jar: &Path, name: &str) -> Vec<(String, bool)> {
    let Some(archive) = Archive::open(jar) else { return Vec::new() };
    let class = format!("/{name}.class");
    let entries = archive.names().filter(|entry| entry.ends_with(&class) && !entry.contains('-'));
    let found = entries.filter_map(|entry| {
        let flags = class_flags(&archive.read_named(entry)?)?;
        (flags & PUBLIC != 0).then(|| (entry.trim_end_matches(".class").replace('/', "."), flags & ANNOTATION != 0))
    });
    found.collect()
}

/// The version of `artifact` that the project uses: the one on most class paths of the last builds, as a pinned one
/// may be raised by a library that asks for a higher one. Modules may differ, and tools of the build have their own.
fn choose(
    artifact: &str,
    cached: &[String],
    used: Option<&BTreeMap<String, usize>>,
    pinned: Option<&BTreeMap<String, usize>>,
) -> Option<Choice> {
    let pin = pinned.and_then(|pinned| pinned.keys().max_by(|a, b| compare(a, b)));
    let not_below = |version: &&String| pin.is_none_or(|pin| compare(version, pin) != Ordering::Less);
    let mut used: Vec<_> = used.into_iter().flatten().filter(|(version, _)| not_below(version)).collect();
    used.sort_by(|(a, count_a), (b, count_b)| count_b.cmp(count_a).then_with(|| compare(b, a)));
    let used: Vec<&String> = used.into_iter().map(|(version, _)| version).collect();
    let mut cached: Vec<&String> = cached.iter().filter(not_below).collect();
    cached.sort_by(|a, b| compare(b, a));
    let (version, why, others) = match (used.first(), pin) {
        (Some(version), _) => (*version, "Most builds of the project use it, but some use", used),
        (None, Some(pin)) => (pin, "The build files name it, but without a record of a build it could also be", cached),
        (None, None) => (
            *cached.first()?,
            "Which one the project uses isn't known. It is the highest in Gradle's cache, which also has",
            cached,
        ),
    };
    let name = artifact.rsplit('/').next()?;
    let others: Vec<_> = others.into_iter().filter(|other| *other != version).map(String::as_str).collect();
    let doubt = (!others.is_empty()).then(|| format!("This is {name} {version}. {why} {}", others.join(", ")));
    Some(Choice { version: version.clone(), doubt })
}

/// Compares versions as Gradle does, for what is common: numbers by value and above words, and `1.0-rc` below `1.0`.
fn compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (version_parts(a), version_parts(b));
    for at in 0..a.len().max(b.len()) {
        let order = match (a.get(at), b.get(at)) {
            (Some(a), Some(b)) => match (a.parse::<u64>(), b.parse::<u64>()) {
                (Ok(a), Ok(b)) => a.cmp(&b),
                (Ok(_), Err(_)) => Ordering::Greater,
                (Err(_), Ok(_)) => Ordering::Less,
                (Err(_), Err(_)) => a.cmp(b),
            },
            (Some(more), None) => {
                if more.parse::<u64>().is_ok() {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
            (None, Some(more)) => {
                if more.parse::<u64>().is_ok() {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            (None, None) => Ordering::Equal,
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

/// `2.0-rc1` is `2`, `0`, `rc`, `1`.
fn version_parts(version: &str) -> Vec<&str> {
    let words = version.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    words
        .flat_map(|word| word.as_bytes().chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit()))
        .filter_map(|part| std::str::from_utf8(part).ok())
        .collect()
}

/// The versions that the version catalogs and build files of the project name.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn pinned_versions(roots: &[PathBuf], gradle_files: &[PathBuf]) -> Versions {
    let catalogs = roots.iter().flat_map(|root| files_in(&root.join("gradle")));
    let catalogs = catalogs.filter(|file| file.to_string_lossy().ends_with(".versions.toml"));
    let mut versions = Versions::new();
    for file in catalogs.chain(gradle_files.iter().cloned()) {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        for (artifact, version) in pins(&text) {
            *versions.entry(artifact).or_default().entry(version).or_default() += 1;
        }
    }
    versions
}

/// `"group:artifact:version"`, and a catalog's `{ module = "group:artifact", version.ref = "name" }`.
fn pins(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in text.lines().filter(|line| !line.trim_start().starts_with(['#', '/', '*'])) {
        if let Some((artifact, version)) = catalog_library(text, line) {
            found.push((artifact, version));
            continue;
        }
        for quoted in line.split(['"', '\'']).skip(1).step_by(2) {
            let parts: Vec<&str> = quoted.split(':').collect();
            let is_word = |part: &&str| {
                !part.is_empty()
                    && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
            };
            if let [group, artifact, version, ..] = parts[..]
                && [group, artifact, version].iter().all(is_word)
                && version.starts_with(|c: char| c.is_ascii_digit() || c == 'v')
            {
                found.push((format!("{group}/{artifact}"), version.to_string()));
            }
        }
    }
    found
}

fn catalog_library(catalog: &str, line: &str) -> Option<(String, String)> {
    let value = |key: &str| {
        let at = line.match_indices(key).map(|(at, _)| at).find(|at| line[..*at].ends_with([' ', '{', ',']))?;
        let rest = line[at + key.len()..].trim_start().strip_prefix('=')?.trim_start().strip_prefix('"')?;
        Some(&rest[..rest.find('"')?])
    };
    let artifact = match value("module") {
        Some(module) => module.replacen(':', "/", 1),
        None => format!("{}/{}", value("group")?, value("name")?),
    };
    let version = match value("version.ref") {
        Some(name) => catalog.lines().find_map(|line| {
            let version = line.trim_start().strip_prefix(name)?.trim_start().strip_prefix('=')?.trim();
            Some(version.strip_prefix('"')?.split('"').next()?.to_string())
        })?,
        None => value("version")?.to_string(),
    };
    Some((artifact, version))
}

/// The versions on the class paths of the project's last builds.
fn used_versions(roots: &[PathBuf]) -> Arc<Versions> {
    static LAST: Mutex<Option<Recorded<Versions>>> = Mutex::new(None);
    from_record(roots, &LAST, recorded_versions)
}

/// What was read from a record of Gradle, which it changed last at that time.
type Recorded<T> = (PathBuf, SystemTime, Arc<T>);

/// Reads the record of the last builds that Gradle keeps in the project's folder, unless `last` is of the same.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn from_record<T: Default>(roots: &[PathBuf], last: &Mutex<Option<Recorded<T>>>, read: fn(File) -> T) -> Arc<T> {
    // The folder that is open may be a module of the project.
    let records = roots.iter().flat_map(|root| root.ancestors()).flat_map(|folder| files_in(&folder.join(".gradle")));
    let records = records.map(|gradle| gradle.join("executionHistory/executionHistory.bin"));
    let records = records.filter_map(|record| Some((record.metadata().ok()?.modified().ok()?, record)));
    let (Some((modified, record)), Ok(mut last)) = (records.max(), last.lock()) else {
        return Arc::default();
    };
    if let Some((path, time, found)) = &*last
        && (path, time) == (&record, &modified)
    {
        return found.clone();
    }
    let found = Arc::new(File::open(&record).map(read).unwrap_or_default());
    *last = Some((record, modified, found.clone()));
    found
}

const JARS: &str = "/files-2.1/";
/// The longest path that is looked at.
const LONGEST: usize = 512;

/// Calls `found` with the number of the text and its place, for every one of `texts` in a binary file, which can be
/// large and is read bit by bit. The bytes are those up to the place and those from it on.
fn find_in(file: impl std::io::Read, texts: &[&str], mut found: impl FnMut(usize, usize, &[u8], &[u8])) {
    let Ok(searcher) = AhoCorasick::new(texts) else { return };
    let mut file = BufReader::new(file);
    let (mut bytes, mut start, mut searched) = (Vec::new(), 0, 0);
    loop {
        let read = file.by_ref().take(1 << 20).read_to_end(&mut bytes).unwrap_or(0);
        // A path at the end may go on in the next part.
        let complete = if read == 0 { bytes.len() } else { bytes.len().saturating_sub(LONGEST).max(searched) };
        for text in searcher.find_iter(&bytes[searched..]) {
            let at = searched + text.start();
            if at >= complete {
                break;
            }
            let (before, after) = (&bytes[at.saturating_sub(LONGEST)..at], &bytes[at..bytes.len().min(at + LONGEST)]);
            found(text.pattern().as_usize(), start + at, before, after);
        }
        if read == 0 {
            return;
        }
        let dropped = complete.saturating_sub(LONGEST);
        searched = complete - dropped;
        start += dropped;
        bytes.drain(..dropped);
    }
}

/// The artifact and version in `/files-2.1/<group>/<artifact>/<version>/…`.
fn jar_at(path: &[u8]) -> Option<(String, String)> {
    let mut parts = path.get(JARS.len()..)?.split(|byte| *byte == b'/').map(std::str::from_utf8);
    let (Some(Ok(group)), Some(Ok(artifact)), Some(Ok(version)), Some(_)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    Some((format!("{group}/{artifact}"), version.to_string()))
}

fn recorded_versions(file: impl std::io::Read) -> Versions {
    let mut class_paths = ClassPaths::default();
    find_in(file, &[JARS], |_, at, _, path| {
        if let Some((artifact, version)) = jar_at(path) {
            class_paths.add(at, artifact, &version);
        }
    });
    class_paths.versions()
}

/// What the Java code of a module was last compiled with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClassPath {
    /// The module's build folder, and the name of the compiled source set: `Test`, or empty for the main one.
    output: String,
    set: String,
    /// `group/artifact` and version.
    pub(crate) jars: BTreeSet<(String, String)>,
    /// Where other modules are compiled to: `…/classes/java/main`, or `…/libs/` for their jars.
    folders: BTreeSet<String>,
}

impl ClassPath {
    /// Whether it has the module `module` of the repository in the folder `repository`, compiled or as a library.
    pub(crate) fn has_module(&self, repository: &str, module: &str) -> bool {
        let (repository, module) = (format!("/{repository}/"), format!("/{module}/"));
        self.folders.iter().any(|folder| folder.contains(&repository) && folder.contains(&module))
            || self.jars.iter().any(|(artifact, _)| format!("/{artifact}/").ends_with(&module))
    }
}

/// Gradle's record of a compilation starts with the class of the task. The class path follows, then what it made.
fn recorded_class_paths(file: impl std::io::Read) -> Vec<ClassPath> {
    const TEXTS: [&str; 5] = ["api.tasks.compile.JavaCompile", JARS, "/classes/java/", "/tmp/compile", "/libs/"];
    let mut all: Vec<ClassPath> = Vec::new();
    let mut current: Option<ClassPath> = None;
    let start_of_path = |before: &[u8]| {
        let is_in_path = |byte: &u8| byte.is_ascii_graphic() || *byte == b' ' || *byte >= 0x80;
        let start = before.iter().rposition(|byte| !is_in_path(byte)).map_or(0, |at| at + 1);
        String::from_utf8_lossy(&before[start..]).into_owned()
    };
    find_in(file, &TEXTS, |text, _, before, after| match (text, &mut current) {
        (0, _) => current = Some(ClassPath::default()),
        (1, Some(class_path)) => class_path.jars.extend(jar_at(after)),
        (2, Some(class_path)) if after[TEXTS[2].len()..].starts_with(b"main") && after.get(18) != Some(&b'/') => {
            class_path.folders.insert(format!("{}{}main", start_of_path(before), TEXTS[2]));
        }
        (4, Some(class_path)) => {
            class_path.folders.insert(format!("{}{}", start_of_path(before), TEXTS[4]));
        }
        (3, Some(class_path)) => {
            let rest = &after[TEXTS[3].len()..];
            let set = rest.windows(5).position(|part| part == b"Java/").map(|end| &rest[..end]);
            let Some(set) = set.filter(|set| set.iter().all(u8::is_ascii_alphanumeric)) else { return };
            class_path.set = String::from_utf8_lossy(set).into_owned();
            class_path.output = start_of_path(before);
            all.extend(current.take());
        }
        _ => {}
    });
    all
}

/// Tells the class paths in Gradle's record apart: the jars of one are close to each other.
#[derive(Default)]
struct ClassPaths {
    last: usize,
    current: HashMap<String, BTreeSet<String>>,
    /// The only version on a class path.
    alone: Versions,
    /// Several on what looks like one class path, such as that of a tool next to that of the code it checks.
    together: Versions,
}

impl ClassPaths {
    const APART: usize = 600;

    fn add(&mut self, at: usize, artifact: String, version: &str) {
        if at > self.last + Self::APART {
            self.finish();
        }
        self.last = at;
        let versions = self.current.entry(artifact).or_default();
        if !versions.contains(version) {
            versions.insert(version.to_string());
        }
    }

    fn finish(&mut self) {
        for (artifact, found) in self.current.drain() {
            let versions = if found.len() == 1 { &mut self.alone } else { &mut self.together };
            let versions = versions.entry(artifact).or_default();
            for version in found {
                *versions.entry(version).or_default() += 1;
            }
        }
    }

    fn versions(mut self) -> Versions {
        self.finish();
        for (artifact, versions) in self.together {
            self.alone.entry(artifact).or_insert(versions);
        }
        self.alone
    }
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).ok().into_iter().flatten().flatten();
    entries.map(|entry| entry.path()).collect()
}

fn names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).ok().into_iter().flatten().flatten();
    entries.filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| !name.starts_with('.')).collect()
}

struct Jars {
    classes: Vec<PathBuf>,
    sources: Vec<PathBuf>,
}

/// The jars of a version: `<version>/<hash>/<jar>`.
fn jars(version: &Path) -> Jars {
    let files = files_in(version).into_iter().flat_map(|hash| files_in(&hash));
    let jars = files.filter(|file| file.extension().is_some_and(|extension| extension == "jar"));
    let is_kind = |jar: &PathBuf, kind: &str| jar.to_string_lossy().ends_with(kind);
    let jars = jars.filter(|jar| !is_kind(jar, "-javadoc.jar"));
    let (sources, classes) = jars.partition(|jar| is_kind(jar, "-sources.jar"));
    Jars { classes, sources }
}

/// The index of Gradle's cache, made again when an artifact was added.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn index(cache: &Path) -> Arc<Index> {
    static LAST: Mutex<Option<Arc<Index>>> = Mutex::new(None);
    let groups = files_in(cache);
    let mut stamp = std::hash::DefaultHasher::new();
    for group in &groups {
        (group, group.metadata().and_then(|it| it.modified()).ok()).hash(&mut stamp);
    }
    let stamp = stamp.finish();
    let last = LAST.lock();
    if let Ok(Some(index)) = last.as_deref()
        && index.stamp == stamp
    {
        return index.clone();
    }
    let index = Arc::new(make_index(&groups, stamp));
    if let Ok(mut last) = last {
        *last = Some(index.clone());
    }
    index
}

fn make_index(groups: &[PathBuf], stamp: u64) -> Index {
    let artifacts: Vec<PathBuf> = groups.iter().flat_map(|group| files_in(group)).collect();
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(4));
    let part = artifacts.len().div_ceil(threads).max(1);
    let packages: Vec<HashSet<Box<str>>> = std::thread::scope(|scope| {
        let parts = artifacts.chunks(part);
        let parts: Vec<_> =
            parts.map(|part| scope.spawn(|| part.iter().map(|it| packages(it)).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap_or_default()).collect()
    });
    let mut index = Index { stamp, artifacts: Vec::new(), packages: HashMap::new() };
    for (artifact, packages) in artifacts.iter().zip(packages) {
        let at = index.artifacts.len() as u32;
        let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        index.artifacts.push(format!("{}/{}", name(artifact.parent().unwrap_or(artifact)), name(artifact)).into());
        for package in packages {
            index.packages.entry(package).or_default().push(at);
        }
    }
    index
}

/// The packages with classes in any version of an artifact.
fn packages(artifact: &Path) -> HashSet<Box<str>> {
    let mut packages = HashSet::new();
    for jar in files_in(artifact).iter().flat_map(|version| jars(version).classes) {
        let Some(archive) = Archive::open(&jar) else { continue };
        for entry in archive.names().filter(|entry| entry.ends_with(".class")) {
            if let Some((package, _)) = entry.rsplit_once('/')
                && !packages.contains(package)
            {
                packages.insert(package.into());
            }
        }
    }
    packages
}

const PUBLIC: usize = 0x0001;
const ANNOTATION: usize = 0x2000;

/// The access flags of a class file, which follow its constants.
fn class_flags(class: &[u8]) -> Option<usize> {
    let number = |at: usize, length: usize| {
        Some(class.get(at..at + length)?.iter().fold(0, |number, byte| number << 8 | usize::from(*byte)))
    };
    if number(0, 4)? != 0xCAFE_BABE {
        return None;
    }
    let count = number(8, 2)?;
    let (mut constant, mut at) = (1, 10);
    while constant < count {
        let tag = number(at, 1)?;
        at += 1 + match tag {
            1 => 2 + number(at + 1, 2)?,
            7 | 8 | 16 | 19 | 20 => 2,
            15 => 3,
            3 | 4 | 9..=12 | 17 | 18 => 4,
            5 | 6 => 8,
            _ => return None,
        };
        // These two count twice.
        constant += if matches!(tag, 5 | 6) { 2 } else { 1 };
    }
    number(at, 2)
}

fn modules_in(class_paths: &[ClassPath], modules: Vec<(PathBuf, String, String)>) -> Vec<(PathBuf, String)> {
    let used = modules.into_iter().filter_map(|(source_root, repository, module)| {
        let is_used = class_paths.iter().any(|class_path| class_path.has_module(&repository, &module));
        let folder = source_root.ancestors().find(|folder| folder.ends_with(&repository))?.to_path_buf();
        is_used.then_some((folder, module))
    });
    used.collect()
}

/// The file of `relative` in `folder`, taken out of `archive` the first time.
pub(crate) fn take_out(archive: &Path, folder: &Path, relative: &str) -> Option<PathBuf> {
    let file = folder.join(relative);
    if !file.is_file() {
        write_file(&file, &Archive::open(archive)?.read_named(relative)?).ok()?;
    }
    Some(file)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::process::Command;

    use super::*;

    fn versions(versions: &[(&str, usize)]) -> BTreeMap<String, usize> {
        versions.iter().map(|(version, count)| (version.to_string(), *count)).collect()
    }

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    /// Puts a jar with `files`, each a path and its text, into a cache like Gradle's.
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    pub(crate) fn add_jar_with(
        cache: &Path,
        artifact: &str,
        version: &str,
        kind: &str,
        files: &[(&str, &str)],
    ) -> PathBuf {
        let name = artifact.rsplit('/').next().unwrap();
        let folder = cache.join(artifact).join(version).join(format!("hash{kind}"));
        let jar = folder.join(format!("{name}-{version}{kind}.jar"));
        write_jar(&jar, files);
        jar
    }

    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    pub(crate) fn write_jar(jar: &Path, files: &[(&str, impl AsRef<[u8]>)]) {
        let content = jar.with_file_name("content");
        for (file, text) in files {
            std::fs::create_dir_all(content.join(file).parent().unwrap()).unwrap();
            std::fs::write(content.join(file), text).unwrap();
        }
        let output = Command::new("/usr/bin/zip").args(["-q", "-r"]).arg(jar).arg(".").current_dir(&content).output();
        assert!(output.unwrap().status.success());
        std::fs::remove_dir_all(content).unwrap();
    }

    fn add_jar(cache: &Path, artifact: &str, version: &str, kind: &str, files: &[&str]) -> PathBuf {
        let text = format!("{artifact} {version}");
        let files: Vec<_> = files.iter().map(|file| (*file, text.as_str())).collect();
        add_jar_with(cache, artifact, version, kind, &files)
    }

    fn sources(folder: &Path) -> MavenSources {
        MavenSources::with_cache(folder.join("cache"), folder.join("out"), vec![folder.join("project")], Vec::new())
    }

    #[test]
    fn test_rounded() {
        assert_eq!(size_of_source(10_000_000), 7_000_000);
        let sizes = [1, 71_000, 940_000, 950_000, 4_040_000, 9_600_000, 34_400_000];
        assert_eq!(sizes.map(rounded), ["10 KB", "80 KB", "940 KB", "0.9 MB", "4.0 MB", "10 MB", "34 MB"]);
    }

    #[test]
    fn test_missing_says_why() {
        let others = vec!["1.0".to_string(), "1.1".to_string()];
        let missing =
            Missing { library: "a 2.0".into(), why: WhyMissing::NotDownloaded { size: Some(2_000_000), others } };
        let text = "The source of a 2.0 isn't on this Mac and has to be downloaded first (about 2.0 MB). \
                    Only that of 1.0, 1.1 is there";
        assert_eq!(missing.to_string(), text);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_used_sources() {
        let dir = tempfile::tempdir().unwrap();
        let (cache, project) = (dir.path().join("cache"), dir.path().join("project"));
        let jar = add_jar(&cache, "org.a/a-core", "2.0", "-sources", &["org/a/A.java"]);
        add_jar(&cache, "org.b/b", "3.1", "-sources", &["org/b/B.java"]);
        std::fs::create_dir_all(project.join("gradle")).unwrap();
        std::fs::write(project.join("gradle/libs.versions.toml"), "a = \"org.a:a-core:2.0\"\n").unwrap();
        let maven = sources(dir.path());
        let folder = dir.path().join("out/org.a/a-core-2.0");
        assert_eq!(maven.used_sources(), [(jar.clone(), folder.clone())]);
        assert_eq!(maven.sources_of(&folder.join("org/a/A.java")), [(jar, folder)]);
        assert!(maven.sources_of(&dir.path().join("out/org.a/a-core-3.0/org/a/A.java")).is_empty());
        assert!(maven.sources_of(&project.join("A.java")).is_empty());
    }

    #[test]
    fn test_modules_in() {
        let folders = ["/code/repository/one/src/main".to_string()];
        let class_path = ClassPath { folders: folders.into_iter().collect(), ..ClassPath::default() };
        let module =
            |name: &str| (format!("/code/repository/{name}/src/main/java").into(), "repository".into(), name.into());
        let found = modules_in(&[class_path], vec![module("one"), module("two")]);
        assert_eq!(found, [(PathBuf::from("/code/repository"), "one".to_string())]);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_source_of_the_version_that_the_project_uses() {
        let dir = tempfile::tempdir().unwrap();
        let (cache, project) = (dir.path().join("cache"), dir.path().join("project"));
        for version in ["1.0", "2.0"] {
            add_jar(&cache, "org.a/a-core", version, "", &["org/a/A.class", "org/a/Generated.class"]);
            add_jar(&cache, "org.a/a-core", version, "-sources", &["org/a/A.java"]);
        }
        add_jar(&cache, "org.b/b", "3.1", "", &["org/b/B.class"]);
        std::fs::create_dir_all(project.join("gradle")).unwrap();
        std::fs::write(project.join("gradle/libs.versions.toml"), "a = \"org.a:a-core:2.0\"\n").unwrap();

        let maven = sources(dir.path());
        let file = dir.path().join("out/org.a/a-core-2.0/org/a/A.java");
        assert_eq!(maven.source("org/a/A.java"), Some(file.clone()));
        assert_eq!(std::fs::read_to_string(file).unwrap(), "org.a/a-core 2.0");
        assert_eq!(maven.source("org/a/Missing.java"), None);
        assert_eq!(maven.source("org/unknown/A.java"), None);
        assert!(maven.missing().is_empty());
        assert_eq!(maven.source("org/b/B.java"), None);
        assert_eq!(maven.source("org/a/Generated.java"), None);
        let missing: Vec<_> = maven.missing().iter().map(ToString::to_string).collect();
        assert!(missing[0].starts_with("The source of a-core 2.0 has no Java file for it"), "{missing:?}");
        assert!(missing[1].starts_with("The source of b 3.1 isn't on this Mac"), "{missing:?}");
        assert!(missing[1].contains("downloaded first (about 10 KB)"), "{missing:?}");
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_pinned_version_without_source_opens_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let (cache, project) = (dir.path().join("cache"), dir.path().join("project"));
        add_jar(&cache, "org.a/a", "1.0", "", &["org/a/A.class"]);
        add_jar(&cache, "org.a/a", "1.0", "-sources", &["org/a/A.java"]);
        std::fs::create_dir_all(project.join("gradle")).unwrap();
        std::fs::write(project.join("gradle/libs.versions.toml"), "a = \"org.a:a:2.0\"\n").unwrap();
        let maven = sources(dir.path());
        assert_eq!(maven.source("org/a/A.java"), None);
        let why = WhyMissing::NotDownloaded { size: None, others: vec!["1.0".into()] };
        assert_eq!(maven.missing(), [Missing { library: "a 2.0".into(), why }]);
    }

    #[test]
    fn test_class_in_two_libraries_leaves_a_doubt() {
        let dir = tempfile::tempdir().unwrap();
        for artifact in ["org.a/a", "org.a/copy"] {
            add_jar(&dir.path().join("cache"), artifact, "1", "", &["org/a/A.class"]);
            add_jar(&dir.path().join("cache"), artifact, "1", "-sources", &["org/a/A.java"]);
        }
        assert!(sources(dir.path()).source("org/a/A.java").is_some());
        let doubts = DOUBTS.lock().unwrap();
        let doubt = doubts.iter().flatten().find(|(folder, _)| folder.starts_with(dir.path())).unwrap().1.clone();
        assert!(doubt.contains(". The same class is also in org.a:"), "{doubt}");
    }

    #[test]
    fn test_choose() {
        let choice = |cached: &[&str], used: Option<&[(&str, usize)]>, pinned: Option<&[(&str, usize)]>| {
            let (used, pinned) = (used.map(versions), pinned.map(versions));
            let choice = choose("org.a/a", &list(cached), used.as_ref(), pinned.as_ref()).unwrap();
            (choice.version, choice.doubt)
        };
        let certain = |version: &str| (version.to_string(), None);
        assert_eq!(choice(&["1.9"], None, None), certain("1.9"));
        assert_eq!(choice(&["1.9", "1.10"], Some(&[("1.9", 3)]), None), certain("1.9"));
        // A library asks for a higher version than the project does.
        assert_eq!(choice(&["1.9", "1.10"], Some(&[("1.10", 3)]), Some(&[("1.9", 1)])), certain("1.10"));
        // Raised since the last build.
        assert_eq!(choice(&["1.9"], Some(&[("1.9", 3)]), Some(&[("2.0", 1)])), certain("2.0"));
        assert_eq!(choice(&["1.8", "1.9"], None, Some(&[("1.9", 1)])), certain("1.9"));

        let (version, doubt) = choice(&["1", "2", "3"], Some(&[("2", 1), ("1", 5), ("3", 2)]), None);
        assert_eq!(version, "1");
        assert_eq!(doubt.unwrap(), "This is a 1. Most builds of the project use it, but some use 3, 2");
        let (version, doubt) = choice(&["1", "2"], None, Some(&[("1", 1)]));
        assert!(version == "1" && doubt.unwrap().ends_with("it could also be 2"));
        let (version, doubt) = choice(&["1.9", "1.10"], None, None);
        assert!(version == "1.10" && doubt.unwrap().ends_with("which also has 1.9"));
        assert_eq!(choose("org.a/a", &[], None, None), None);
    }

    #[test]
    fn test_compare() {
        assert_eq!(version_parts("33.4.0-jre"), ["33", "4", "0", "jre"]);
        assert_eq!(version_parts("2.0-rc1"), ["2", "0", "rc", "1"]);
        let ascending = ["1.0-rc", "1.0", "1.0.1", "1.9", "1.10", "2.0.0.Final", "33.4.0-jre", "33.5.0-android"];
        for (at, version) in ascending.iter().enumerate() {
            assert_eq!(compare(version, version), Ordering::Equal);
            for higher in &ascending[at + 1..] {
                assert_eq!((compare(version, higher), compare(higher, version)), (Ordering::Less, Ordering::Greater));
            }
        }
    }

    #[test]
    fn test_pins() {
        let catalog = r#"
[versions]
jackson = "3.2.4"

[libraries]
databind = { module = "tools.jackson.core:jackson-databind", version.ref = "jackson" }
junit = { group = "org.junit", name = "junit", version = "4.13" }
bom = { module = "org.b:bom" }
# old = "org.old:old:1"
jsoup = "org.jsoup:jsoup:1.20.1"
"#;
        let pin = |artifact: &str, version: &str| (artifact.to_string(), version.to_string());
        let expected = [
            ("tools.jackson.core/jackson-databind", "3.2.4"),
            ("org.junit/junit", "4.13"),
            ("org.jsoup/jsoup", "1.20.1"),
        ];
        assert_eq!(pins(catalog), expected.map(|(artifact, version)| pin(artifact, version)));
        let build = "// testImplementation(\"a:old:1\")\n implementation(\"com.b:b:2.14.0\")\n runtimeOnly 'c:c:8:x86'\n\
                     implementation(project(\":backend:common:1\"))\n url = \"http://a:b:80\"\n";
        assert_eq!(pins(build), [pin("com.b/b", "2.14.0"), pin("c/c", "8")]);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_pinned_versions() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("gradle")).unwrap();
        std::fs::write(dir.path().join("gradle/libs.versions.toml"), "a = \"a:a:1\"\n").unwrap();
        std::fs::write(dir.path().join("build.gradle"), "api 'a:a:2'\napi 'b:b:1'\n").unwrap();
        let found = pinned_versions(&[dir.path().to_path_buf()], &[dir.path().join("build.gradle")]);
        assert_eq!(
            found,
            Versions::from([("a/a".into(), versions(&[("1", 1), ("2", 1)])), ("b/b".into(), versions(&[("1", 1)]))])
        );
    }

    #[test]
    fn test_recorded_versions() {
        let jar = |artifact: &str, version: &str| {
            format!("\u{1}/home/.gradle/files-2.1/{artifact}/{version}/12ab/x.jar\u{2}")
        };
        let apart = "-".repeat(1000);
        let code = jar("org.a/a", "1") + &jar("org.b/b", "1");
        // A tool's class path right next to that of the code.
        let checked = code.clone() + &jar("org.a/a", "2") + &jar("org.t/t", "1") + &jar("org.t/t", "2");
        let expected = Versions::from([
            ("org.a/a".into(), versions(&[("1", 1)])),
            ("org.b/b".into(), versions(&[("1", 2)])),
            ("org.t/t".into(), versions(&[("1", 1), ("2", 1)])),
        ]);
        assert_eq!(recorded_versions((code.clone() + &apart + &checked).as_bytes()), expected);
        // Read in parts, with a path across two of them.
        for shift in [0, 20, 40, 60, 500, 530] {
            let before = "-".repeat((1 << 20) - shift);
            assert_eq!(recorded_versions((before + &code + &apart + &checked).as_bytes()), expected, "{shift}");
        }
        assert!(recorded_versions("/files-2.1/cut/off".as_bytes()).is_empty());
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_used_versions_of_a_module() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join(".gradle/9.9/executionHistory");
        std::fs::create_dir_all(&record).unwrap();
        std::fs::write(record.join("executionHistory.bin"), "/files-2.1/org.a/a/1/12ab/a.jar").unwrap();
        let found = used_versions(&[dir.path().join("backend/module")]);
        assert_eq!(*found, Versions::from([("org.a/a".into(), versions(&[("1", 1)]))]));
    }

    #[test]
    fn test_index() {
        let dir = tempfile::tempdir().unwrap();
        add_jar(dir.path(), "org.a/a", "1", "", &["org/a/A.class", "org/a/old/B.class", "META-INF/x.txt"]);
        add_jar(dir.path(), "org.a/a", "2", "", &["org/a/A.class"]);
        let found = packages(&dir.path().join("org.a/a"));
        assert_eq!(found, HashSet::from(["org/a".into(), "org/a/old".into()]));
        let first = index(dir.path());
        assert_eq!((&*first.artifacts[0], first.packages["org/a"].as_slice()), ("org.a/a", [0].as_slice()));
        assert_eq!(first.stamp, index(dir.path()).stamp);
        add_jar(dir.path(), "org.b/b", "1", "", &["org/b/B.class"]);
        assert!(index(dir.path()).packages.contains_key("org/b"));
        assert_eq!(make_index(&[], 7).stamp, 7);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_reads_jars() {
        let dir = tempfile::tempdir().unwrap();
        let jar = add_jar(dir.path(), "org.a/a", "1", "", &["org/a/A.class"]);
        let sources = add_jar(dir.path(), "org.a/a", "1", "-sources", &["org/a/A.java"]);
        add_jar(dir.path(), "org.a/a", "1", "-javadoc", &["index.html"]);
        let found = jars(&dir.path().join("org.a/a/1"));
        assert_eq!((found.classes, found.sources), (vec![jar], vec![sources.clone()]));
        assert_eq!(names(&dir.path().join("org.a")), ["a"]);
        assert_eq!(files_in(&dir.path().join("org.a")), [dir.path().join("org.a/a")]);

        let out = dir.path().join("out");
        assert_eq!(take_out(&sources, &out, "org/a/A.java"), Some(out.join("org/a/A.java")));
        assert_eq!(take_out(&sources, &out, "org/a/B.java"), None);
    }

    #[test]
    fn test_recorded_class_paths() {
        let jar = "\u{1}/Users/x/.gradle/caches/modules-2/files-2.1/org.a/tool/1.2/hash/tool-1.2.jar\u{2}";
        let folder = "\u{5}/x/lib-project/build/api/classes/java/main";
        let record = [
            "\u{3}/x/files-2.1/org.b/other/3/h/o.jar\u{3}",
            "org.gradle.api.tasks.compile.JavaCompile_Decorated\u{4}",
            &format!("{folder}/a/A.class{jar}{folder}\u{0}\u{9}/x/lib-project/build/base/libs/base-1.jar"),
            &"-".repeat(2 << 20),
            "\u{7}/x/p/build/backend/shop/tmp/compileTestJava/previous-compilation-data.bin",
        ]
        .concat();
        let found = recorded_class_paths(record.as_bytes());
        let expected = ClassPath {
            output: found[0].output.clone(),
            set: "Test".to_string(),
            jars: [("org.a/tool".to_string(), "1.2".to_string())].into(),
            folders: ["/x/lib-project/build/api/classes/java/main", "/x/lib-project/build/base/libs/"]
                .map(str::to_string)
                .into(),
        };
        assert_eq!(found, [expected]);
        assert!(found[0].output.ends_with("/x/p/build/backend/shop"));
        assert!(found[0].has_module("lib-project", "api") && found[0].has_module("lib-project", "base"));
        assert!(found[0].has_module("any", "tool"));
        assert!(!found[0].has_module("lib-project", "lib") && !found[0].has_module("x", "shop"));
    }

    #[test]
    fn test_class_flags() {
        let mut class = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 69];
        // A text, a class and a long number, which counts twice.
        class.extend([0, 5, 1, 0, 1, b'A', 7, 0, 1, 5, 0, 0, 0, 0, 0, 0, 0, 9]);
        class.extend([0x20, 0x01]);
        assert_eq!(class_flags(&class), Some(PUBLIC | ANNOTATION));
        assert_eq!(class_flags(&class[..12]), None);
        assert_eq!(class_flags(b"no class"), None);
        // Without the bit for public ones.
        let mut hidden = class.clone();
        *hidden.last_mut().unwrap() = 0;
        let directory = tempfile::tempdir().unwrap();
        let jar = directory.path().join("lib/a.jar");
        let files = [("a/Mark.class", &class), ("b/Mark.class", &hidden), ("a/Bookmark.class", &class)];
        write_jar(&jar, &files);
        assert_eq!(public_classes(&jar, "Mark"), [("a.Mark".to_string(), true)]);
        assert!(public_classes(&directory.path().join("none.jar"), "Mark").is_empty());
    }

    #[test]
    fn test_maven_library() {
        let folder = maven_sources_dir().join("org.a/a-core-1.2");
        let library = maven_library(&folder.join("org/a/A.java")).unwrap();
        assert_eq!((library.path, library.name.as_str()), (folder.clone(), "a-core-1.2"));
        assert!(maven_library(Path::new("/tmp/org/a/A.java")).is_none());

        assert_eq!(version_doubt(&folder.join("org/a/A.java")), None);
        DOUBTS.lock().unwrap().get_or_insert_default().insert(folder.clone(), "This is it".into());
        assert_eq!(version_doubt(&folder.join("org/a/A.java")).as_deref(), Some("This is it"));
    }
}
