//! Jars that are kept in the project, with their sources next to them: `implementation(files("lib/a-1.0.jar"))` in a
//! module's build file, and `lib/a-1.0-sources.jar`. Only the modules that name one see its classes.

use std::collections::BTreeSet;
use std::hash::Hash as _;
use std::hash::Hasher as _;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::OnceLock;

use rustc_hash::FxHashMap as HashMap;
use rustc_hash::FxHashSet as HashSet;
use rustc_hash::FxHasher;

use crate::java_archive::Archive;
use crate::java_index::module_of;
use crate::java_index::read_source;
use crate::java_maven::Missing;
use crate::java_maven::WhyMissing;
use crate::java_maven::take_out;
use crate::java_navigation::blank_comments;

/// Those of one project, for one lookup.
#[derive(Default)]
pub(crate) struct ProjectJars {
    taken_out: PathBuf,
    build_files: Vec<PathBuf>,
    jars: OnceLock<Vec<ProjectJar>>,
    /// Those that have a class that was asked for, but no source of it.
    missing: Mutex<BTreeSet<Missing>>,
}

struct ProjectJar {
    /// The folder of the module that names it.
    module: String,
    /// Modules that depend on that one see it as well.
    is_api: bool,
    jar: PathBuf,
    sources: Option<PathBuf>,
    /// Where its files are taken out to.
    folder: PathBuf,
    /// The files in both, listed when they are needed.
    source_files: OnceLock<HashSet<String>>,
    classes: OnceLock<HashSet<String>>,
}

fn names(archive: Option<&PathBuf>) -> HashSet<String> {
    let archive = archive.and_then(|path| Archive::open(path));
    archive.iter().flat_map(Archive::names).map(str::to_string).collect()
}

impl ProjectJar {
    /// `taken_out`: files of a jar that was replaced aren't taken for those of the new one.
    fn new(module: &Path, jar: PathBuf, is_api: bool, taken_out: &Path) -> Option<Self> {
        let name = jar.file_stem()?.to_string_lossy().into_owned();
        let sources = Some(jar.with_file_name(format!("{name}-sources.jar"))).filter(|path| path.is_file());
        let mut hasher = FxHasher::default();
        jar.hash(&mut hasher);
        if let Some(file) = sources.as_ref().and_then(|path| path.metadata().ok()) {
            (file.len(), file.modified().ok()).hash(&mut hasher);
        }
        let folder = taken_out.join(format!("project-{:016x}", hasher.finish())).join(name);
        let module = module.to_string_lossy().into_owned();
        let (source_files, classes) = Default::default();
        Some(Self { module, is_api, jar, sources, folder, source_files, classes })
    }

    fn has_source(&self, relative: &str) -> bool {
        self.source_files.get_or_init(|| names(self.sources.as_ref())).contains(relative)
    }

    fn has_class(&self, relative: &str) -> bool {
        let class = relative.trim_end_matches("java").to_string() + "class";
        self.classes.get_or_init(|| names(Some(&self.jar))).contains(&class)
    }
}

impl ProjectJars {
    pub(crate) fn new(build_files: Vec<PathBuf>, taken_out: PathBuf) -> Self {
        Self { taken_out, build_files, ..Self::default() }
    }

    fn all(&self) -> &[ProjectJar] {
        self.jars.get_or_init(|| {
            let mut found: Vec<ProjectJar> = Vec::new();
            for file in &self.build_files {
                let (Some(module), Some(build)) = (file.parent(), read_source(file)) else { continue };
                for (jar, is_api) in named_jars(&blank_comments(&build), module) {
                    found.extend(ProjectJar::new(module, jar, is_api, &self.taken_out));
                }
            }
            found
        })
    }

    /// The jars whose classes code in the file `from` sees, which may be in one itself.
    fn seen_from<'s>(
        &'s self,
        from: &'s str,
        dependencies: &'s HashMap<String, HashSet<String>>,
    ) -> impl Iterator<Item = &'s ProjectJar> {
        let own: Vec<&ProjectJar> = self.all().iter().filter(|jar| Path::new(from).starts_with(&jar.folder)).collect();
        let module = module_of(from);
        let is_seen = move |jar: &&ProjectJar| {
            let named_by = |module: &str| {
                let depends = || dependencies.get(module).is_some_and(|all| all.contains(&jar.module));
                jar.module == module || jar.is_api && depends()
            };
            if own.is_empty() { named_by(module) } else { own.iter().any(|own| named_by(&own.module)) }
        };
        let mut seen: Vec<_> = self.all().iter().filter(is_seen).collect();
        seen.sort_by_key(|jar| !(Path::new(from).starts_with(&jar.folder) || jar.module == module));
        seen.into_iter()
    }

    /// Whether a jar that code in `from` sees has the class of `relative` (`a/b/C.java`).
    pub(crate) fn has(&self, from: &str, relative: &str, dependencies: &HashMap<String, HashSet<String>>) -> bool {
        self.seen_from(from, dependencies).any(|jar| jar.has_source(relative) || jar.has_class(relative))
    }

    /// The file of that class, taken out of its jar the first time.
    pub(crate) fn source(
        &self,
        from: &str,
        relative: &str,
        dependencies: &HashMap<String, HashSet<String>>,
    ) -> Option<PathBuf> {
        for jar in self.seen_from(from, dependencies) {
            if jar.has_source(relative) {
                return take_out(jar.sources.as_ref()?, &jar.folder, relative);
            }
            if jar.has_class(relative) {
                let library = jar.folder.file_name()?.to_string_lossy().into_owned();
                let why = if jar.sources.is_some() { WhyMissing::NotInSource } else { WhyMissing::NoSourceJar };
                self.missing.lock().ok()?.insert(Missing { library, why });
                return None;
            }
        }
        None
    }

    /// Whether `file` was taken out of one.
    pub(crate) fn is_in_jar(&self, file: &Path) -> bool {
        self.all().iter().any(|jar| file.starts_with(&jar.folder))
    }

    /// Their source jars, and where files of each are taken out to.
    pub(crate) fn sources(&self) -> Vec<(PathBuf, PathBuf)> {
        self.all().iter().filter_map(|jar| Some((jar.sources.clone()?, jar.folder.clone()))).collect()
    }

    /// The jars with classes that code in `from` sees.
    pub(crate) fn jars(&self, from: &str, dependencies: &HashMap<String, HashSet<String>>) -> Vec<PathBuf> {
        self.seen_from(from, dependencies).map(|jar| jar.jar.clone()).collect()
    }

    pub(crate) fn missing(&self) -> Vec<Missing> {
        self.missing.lock().map(|missing| missing.iter().cloned().collect()).unwrap_or_default()
    }
}

/// The jars that the build file of `module` names as dependencies with `files(…)`, or with `fileTree(…)` for all in a
/// folder, and whether modules that depend on it see them too.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
fn named_jars(build: &str, module: &Path) -> Vec<(PathBuf, bool)> {
    let is_jar = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        name.ends_with(".jar") && !name.ends_with("-sources.jar") && path.is_file()
    };
    let mut found = Vec::new();
    for call in ["files(", "fileTree("] {
        for (at, _) in build.match_indices(call) {
            let before = build[..at].trim_end().trim_end_matches('(').trim_end();
            let configuration = before.rsplit(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
            let configuration = configuration.to_ascii_lowercase();
            let is_api = configuration.ends_with("api");
            let is_dependency =
                is_api || ["implementation", "compileonly"].iter().any(|it| configuration.ends_with(it));
            if !is_dependency {
                continue;
            }
            let arguments = build[at + call.len()..].split(')').next().unwrap_or_default();
            let named = arguments.split(['"', '\'']).skip(1).step_by(2).map(|name| module.join(name));
            for path in named {
                let mut jars = vec![path];
                if call != "files(" {
                    jars = jars[0].read_dir().into_iter().flatten().flatten().map(|entry| entry.path()).collect();
                    jars.sort();
                }
                found.extend(jars.into_iter().filter(|path| is_jar(path)).map(|path| (path, is_api)));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_maven::tests::write_jar;

    /// Modules `pay` with the jar `one-1.0`, `shop` with `two-2.0` as `api`, `app` that depends on `shop`, and `bare` with
    /// `bare-1` that has no source.
    fn project() -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let jar = |path: &str, files: &[(&str, &str)]| {
            let classes: Vec<_> = files.iter().map(|(path, _)| path.replace(".java", ".class")).collect();
            write_jar(
                &root.join(format!("{path}.jar")),
                &classes.iter().map(|it| (it.as_str(), "")).collect::<Vec<_>>(),
            );
            if !path.contains("bare") {
                write_jar(&root.join(format!("{path}-sources.jar")), files);
            }
        };
        jar("pay/lib/one-1.0", &[("lib/Shape.java", "one"), ("lib/One.java", "")]);
        jar("shop/lib/two-2.0", &[("lib/Shape.java", "two"), ("lib/Two.java", "")]);
        jar("bare/lib/bare-1", &[("lib/Shape.java", "")]);
        let build = |module: &str, text: &str| {
            crate::java_archive::write_file(&root.join(module).join("build.gradle.kts"), text.as_bytes()).unwrap();
        };
        build("pay", "dependencies {\n    implementation(files(\"lib/one-1.0.jar\"))\n}");
        build("shop", "dependencies {\n    api(fileTree(\"lib\") { include(\"*.jar\") })\n}");
        build("app", "dependencies {\n    implementation(project(\":shop\"))\n}");
        build("bare", "dependencies {\n    implementation(files(\"lib/bare-1.jar\"))\n}");
        directory
    }

    fn jars(root: &Path) -> ProjectJars {
        let builds = ["pay", "shop", "app", "bare"].map(|module| root.join(module).join("build.gradle.kts"));
        ProjectJars::new(builds.to_vec(), root.join("taken"))
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_modules_see_the_jars_that_they_name() {
        let directory = project();
        let root = directory.path();
        let jars = jars(root);
        let path = |module: &str| root.join(module).to_string_lossy().into_owned();
        let on = |module: &str| HashSet::from_iter([path(module)]);
        let dependencies =
            HashMap::from_iter([(path("app"), on("shop")), (path("other"), on("pay")), (path("bare"), on("shop"))]);
        let source = |module: &str, relative: &str| {
            let from = path(module) + "/src/main/java/A.java";
            let file = jars.source(&from, relative, &dependencies)?;
            assert!(jars.has(&from, relative, &dependencies) && jars.is_in_jar(&file));
            let library = file.ancestors().nth(2).unwrap().file_name().unwrap().to_string_lossy().into_owned();
            Some((library, std::fs::read_to_string(file).unwrap()))
        };
        let found = |library: &str, text: &str| Some((library.to_string(), text.to_string()));
        assert_eq!(source("pay", "lib/Shape.java"), found("one-1.0", "one"));
        assert_eq!(source("shop", "lib/Shape.java"), found("two-2.0", "two"));
        assert_eq!(source("app", "lib/Shape.java"), found("two-2.0", "two"));
        assert_eq!(source("pay", "lib/Two.java"), None);
        // `implementation` is only for the module itself.
        assert_eq!(source("other", "lib/Shape.java"), None);
        assert_eq!(source("none", "lib/Shape.java"), None);
        assert!(jars.missing().is_empty());
        // It has the class, so that of another library isn't shown instead.
        assert!(jars.has(&(path("bare") + "/src/main/java/A.java"), "lib/Shape.java", &dependencies));
        assert_eq!(source("bare", "lib/Shape.java"), None);
        let why = "The source of bare-1 is missing: the project has its jar, but no bare-1-sources.jar next to it";
        assert_eq!(jars.missing().iter().map(ToString::to_string).collect::<Vec<_>>(), [why]);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_from_a_file_of_a_jar() {
        let directory = project();
        let root = directory.path();
        let jars = jars(root);
        let none = HashMap::default();
        let pay = root.join("pay/src/main/java/A.java").to_string_lossy().into_owned();
        let one = jars.source(&pay, "lib/One.java", &none).unwrap();
        let shape = jars.source(&one.to_string_lossy(), "lib/Shape.java", &none).unwrap();
        assert_eq!(std::fs::read_to_string(&shape).unwrap(), "one");
        assert_eq!(jars.jars(&pay, &none), [root.join("pay/lib/one-1.0.jar")]);
        let sources = jars.sources();
        assert_eq!(sources[0], (root.join("pay/lib/one-1.0-sources.jar"), shape.ancestors().nth(2).unwrap().into()));
        assert_eq!(sources.len(), 2);
        assert!(!jars.is_in_jar(Path::new(&pay)));
        // Another jar with the same name has a folder of its own.
        write_jar(&root.join("pay/lib/one-1.0-sources.jar"), &[("lib/One.java", "a new one, which is longer")]);
        assert_ne!(super::tests::jars(root).source(&pay, "lib/One.java", &none), Some(one));
    }

    #[test]
    fn test_named_jars() {
        let directory = project();
        let named = |build: &str| {
            let found = named_jars(&blank_comments(build), &directory.path().join("shop"));
            found.into_iter().map(|(path, is_api)| (path.file_name().unwrap().to_owned(), is_api)).collect::<Vec<_>>()
        };
        let two = |is_api| vec![("two-2.0.jar".into(), is_api)];
        for (build, is_api) in [
            ("implementation(files(\"lib/two-2.0.jar\"))", false),
            ("testImplementation(\n  files(\"lib/none.jar\", \"lib/two-2.0.jar\"))", false),
            ("compileOnly files('lib/two-2.0.jar')", false),
            ("api files('lib/two-2.0.jar')", true),
            ("implementation(fileTree(mapOf(\"dir\" to \"lib\", \"include\" to listOf(\"*.jar\"))))", false),
            ("api fileTree(dir: 'lib', include: ['*.jar'])", true),
        ] {
            assert_eq!(named(build), two(is_api), "{build}");
        }
        for build in [
            "inputs.files(\"lib/two-2.0.jar\")",
            "source = fileTree(\"lib\")",
            "// implementation(files(\"lib/two-2.0.jar\"))",
            "implementation(files(\"lib/two-2.0-sources.jar\", \"build.gradle.kts\"))",
        ] {
            assert!(named(build).is_empty(), "{build}");
        }
    }
}
