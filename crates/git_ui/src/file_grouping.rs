//! How a commit's changed files are grouped, and the modules they belong to.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;

use gpui::App;
use gpui::AppContext as _;
use gpui::SharedString;
use util::ResultExt as _;

/// A folder with one of these is a module.
const BUILD_FILES: [&str; 5] = ["build.gradle", "build.gradle.kts", "pom.xml", "Cargo.toml", "go.mod"];
/// `src/<source set>/<one of these>` makes a source set, in a module that is gone by now too.
const SOURCE_SET_FOLDERS: [&str; 6] = ["java", "kotlin", "groovy", "scala", "resources", "proto"];

/// One choice for every changed files list, kept across restarts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FileGrouping {
    /// By module, then by folder, as in IntelliJ.
    #[default]
    Module,
    Directory,
    Flat,
}

struct GlobalFileGrouping(FileGrouping);

impl gpui::Global for GlobalFileGrouping {}

impl FileGrouping {
    pub(crate) const ALL: [Self; 3] = [Self::Module, Self::Directory, Self::Flat];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Module => "Module",
            Self::Directory => "Directory",
            Self::Flat => "None (Flat List)",
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Directory => "directory",
            Self::Flat => "flat",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|grouping| grouping.name() == name.trim())
    }

    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Module => Self::Directory,
            Self::Directory => Self::Flat,
            Self::Flat => Self::Module,
        }
    }

    pub(crate) fn get(cx: &App) -> Self {
        cx.try_global::<GlobalFileGrouping>().map(|grouping| grouping.0).unwrap_or_default()
    }

    pub(crate) fn set(self, cx: &mut App) {
        cx.set_global(GlobalFileGrouping(self));
        cx.background_spawn(async move { std::fs::write(grouping_file(), self.name()).log_err() }).detach();
        cx.refresh_windows();
    }
}

fn grouping_file() -> PathBuf {
    paths::data_dir().join("changed-files-grouping")
}

pub(crate) fn init(cx: &mut App) {
    let saved = std::fs::read_to_string(grouping_file()).ok();
    cx.set_global(GlobalFileGrouping(saved.and_then(|name| FileGrouping::from_name(&name)).unwrap_or_default()));
}

/// Module names by folder: `backend/shop/src/main` is `project.backend.shop.main`.
pub(crate) type Modules = BTreeMap<String, SharedString>;

/// The modules `paths` are in, going by the build files on disk; none in a project without any.
/// The repository's own folder is the module of what is in no other.
pub(crate) fn find_modules<'a>(paths: impl Iterator<Item = &'a str> + Clone, work_dir: &Path) -> Modules {
    let project = work_dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let folders: BTreeSet<&str> = paths.clone().flat_map(ancestors).collect();
    let mut modules: Modules = folders
        .into_iter()
        .filter(|folder| BUILD_FILES.iter().any(|file| work_dir.join(folder).join(file).is_file()))
        .map(|folder| (folder.to_string(), module_name(&project, folder, None)))
        .collect();
    for path in paths {
        if let Some((module, source_set)) = source_set(path, &modules) {
            let folder =
                if module.is_empty() { format!("src/{source_set}") } else { format!("{module}/src/{source_set}") };
            let name = module_name(&project, module, Some(source_set));
            modules.insert(folder, name);
        }
    }
    if !modules.is_empty() {
        modules.entry(String::new()).or_insert_with(|| module_name(&project, "", None));
    }
    modules
}

/// The folders `path` is in, innermost first, down to the root as "".
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(path);
    std::iter::from_fn(move || {
        let path = rest.filter(|path| !path.is_empty())?;
        let parent = path.rfind('/').map_or("", |slash| &path[..slash]);
        rest = Some(parent);
        Some(parent)
    })
}

fn module_name(project: &str, folder: &str, source_set: Option<&str>) -> SharedString {
    let folders = folder.split('/').filter(|part| !part.is_empty());
    std::iter::once(project).chain(folders).chain(source_set).collect::<Vec<_>>().join(".").into()
}

/// The module folder and source set of a path like `backend/shop/src/main/java/A.java`.
fn source_set<'a>(path: &'a str, modules: &Modules) -> Option<(&'a str, &'a str)> {
    let (module, rest) = match path.strip_prefix("src/") {
        Some(rest) => ("", rest),
        None => path.split_once("/src/")?,
    };
    let (source_set, rest) = rest.split_once('/')?;
    let is_source_set = match rest.split_once('/') {
        Some((folder, _)) if SOURCE_SET_FOLDERS.contains(&folder) => true,
        _ => matches!(source_set, "main" | "test") && modules.contains_key(module),
    };
    is_source_set.then_some((module, source_set))
}

/// The folder of the innermost module `path` is in.
pub(crate) fn module_of<'a>(path: &'a str, modules: &Modules) -> Option<&'a str> {
    ancestors(path).find(|folder| modules.contains_key(*folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modules(build_files: &[&str], paths: &[&str]) -> Vec<(String, String)> {
        let dir = tempfile::tempdir().unwrap();
        let work_dir = dir.path().join("shop");
        for file in build_files {
            let file = work_dir.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let modules = find_modules(paths.iter().copied(), &work_dir);
        modules.into_iter().map(|(folder, name)| (folder, name.to_string())).collect()
    }

    fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(folder, name)| (folder.to_string(), name.to_string())).collect()
    }

    #[test]
    fn test_find_modules() {
        assert_eq!(
            modules(
                &["build.gradle.kts", "backend/pay/build.gradle.kts"],
                &["backend/pay/src/main/java/A.java", "backend/pay/conf/a.yaml", "web/src/module/b/index.ts"],
            ),
            pairs(&[
                ("", "shop"),
                ("backend/pay", "shop.backend.pay"),
                ("backend/pay/src/main", "shop.backend.pay.main")
            ])
        );
        // A module that was removed since is told by its source set.
        assert_eq!(
            modules(&[], &["gone/src/test/java/A.java"]),
            pairs(&[("", "shop"), ("gone/src/test", "shop.gone.test")])
        );
        assert_eq!(modules(&["crates/a/Cargo.toml"], &["crates/a/src/lib.rs"]).last().unwrap().1, "shop.crates.a");
        assert_eq!(modules(&[], &["docs/a.md", "src/main/a.js"]), []);
    }

    #[test]
    fn test_source_set() {
        let modules = Modules::from([("".to_string(), "shop".into())]);
        assert_eq!(source_set("a/src/main/java/A.java", &modules), Some(("a", "main")));
        assert_eq!(source_set("src/dev/resources/a.yaml", &modules), Some(("", "dev")));
        assert_eq!(source_set("src/main/webapp/a.html", &modules), Some(("", "main")));
        assert_eq!(source_set("a/src/main/webapp/a.html", &modules), None);
        assert_eq!(source_set("web/src/module/wallet/index.ts", &modules), None);
        assert_eq!(source_set("README.md", &modules), None);
    }

    #[test]
    fn test_module_of() {
        let modules = Modules::from(["", "a", "a/src/main"].map(|folder| (folder.to_string(), "".into())));
        assert_eq!(module_of("a/src/main/java/A.java", &modules), Some("a/src/main"));
        assert_eq!(module_of("a/conf/b.yaml", &modules), Some("a"));
        assert_eq!(module_of("ab/c.md", &modules), Some(""));
        assert_eq!(module_of("c.md", &modules), Some(""));
        assert_eq!(module_of("c.md", &Modules::new()), None);
    }

    #[test]
    fn test_ancestors() {
        assert_eq!(ancestors("a/b/c.txt").collect::<Vec<_>>(), ["a/b", "a", ""]);
        assert_eq!(ancestors("c.txt").collect::<Vec<_>>(), [""]);
    }

    #[test]
    fn test_module_name() {
        assert_eq!(module_name("shop", "", None), "shop");
        assert_eq!(module_name("shop", "a/b", Some("main")), "shop.a.b.main");
    }

    #[test]
    fn test_grouping_names_and_order() {
        for grouping in FileGrouping::ALL {
            assert_eq!(FileGrouping::from_name(grouping.name()), Some(grouping));
            assert_eq!(grouping.next().next().next(), grouping);
        }
        assert_eq!(FileGrouping::from_name("flat\n"), Some(FileGrouping::Flat));
        assert_eq!(FileGrouping::from_name("other"), None);
    }
}
