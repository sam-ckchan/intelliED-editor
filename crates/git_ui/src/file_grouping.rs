//! How changed files are grouped, in the Commit window and in a commit, and the modules they belong to.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;

use git::repository::RepoPath;
use gpui::App;
use gpui::AppContext as _;
use gpui::SharedString;
use gpui::Window;
use ui::Tooltip;
use ui::prelude::ButtonCommon as _;
use ui::prelude::Clickable as _;
use ui::prelude::IconButton;
use ui::prelude::IconName;
use ui::prelude::IconSize;
use util::ResultExt as _;

/// A folder with one of these is a module.
const BUILD_FILES: [&str; 5] = ["build.gradle", "build.gradle.kts", "pom.xml", "Cargo.toml", "go.mod"];
/// `src/<source set>/<one of these>` makes a source set, in a module that is gone by now too.
const SOURCE_SET_FOLDERS: [&str; 6] = ["java", "kotlin", "groovy", "scala", "resources", "proto"];

/// One choice for every changed files list, kept across restarts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum FileGrouping {
    /// By module, then by folder, as in IntelliJ.
    #[default]
    Module,
    Directory,
    Flat,
}

pub(crate) struct GlobalFileGrouping(FileGrouping);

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

/// IntelliJ's Expand All and Collapse All of a changed files tree; `on_click` gets whether to expand.
pub(crate) fn expand_collapse_buttons(on_click: impl Fn(bool, &mut Window, &mut App) + 'static) -> [IconButton; 2] {
    let on_click = Rc::new(on_click);
    [
        ("expand-all-folders", IconName::ChevronUpDown, "Expand All", true),
        ("collapse-all-folders", IconName::ChevronDownUp, "Collapse All", false),
    ]
    .map(|(id, icon, tooltip, expand)| {
        let on_click = on_click.clone();
        IconButton::new(id, icon)
            .icon_size(IconSize::Small)
            .tooltip(Tooltip::text(tooltip))
            .on_click(move |_, window, cx| on_click(expand, window, cx))
    })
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

pub(crate) trait ChangedFile {
    fn repo_path(&self) -> &RepoPath;
}

/// A module or folder with the changed files in it. A folder's row stands for exactly these: files of a
/// module inside another are only in the inner one.
#[derive(Debug)]
pub(crate) struct FileGroup<T> {
    pub(crate) path: RepoPath,
    /// Folders with nothing else in them are joined: `java/app`.
    pub(crate) name: SharedString,
    pub(crate) is_module: bool,
    pub(crate) groups: Vec<FileGroup<T>>,
    pub(crate) files: Vec<T>,
}

impl<T: Clone> FileGroup<T> {
    /// Every file in the group, in the order they are listed.
    pub(crate) fn all_files(&self) -> Vec<T> {
        self.groups.iter().flat_map(Self::all_files).chain(self.files.iter().cloned()).collect()
    }
}

impl<T> FileGroup<T> {
    pub(crate) fn file_count(&self) -> usize {
        self.files.len() + self.groups.iter().map(Self::file_count).sum::<usize>()
    }
}

struct FolderNode<T> {
    folders: BTreeMap<String, FolderNode<T>>,
    files: Vec<T>,
}

impl<T> Default for FolderNode<T> {
    fn default() -> Self {
        Self { folders: BTreeMap::new(), files: Vec::new() }
    }
}

impl<T> FolderNode<T> {
    fn into_groups(self, base: &str) -> (Vec<FileGroup<T>>, Vec<T>) {
        let groups = self.folders.into_iter().filter_map(|(mut name, mut node)| {
            while node.files.is_empty()
                && node.folders.len() == 1
                && let Some((child_name, child)) = node.folders.pop_first()
            {
                name = format!("{name}/{child_name}");
                node = child;
            }
            let path = if base.is_empty() { name.clone() } else { format!("{base}/{name}") };
            let (groups, files) = node.into_groups(&path);
            Some(FileGroup {
                path: RepoPath::new(&path).log_err()?,
                name: name.into(),
                is_module: false,
                groups,
                files,
            })
        });
        (groups.collect(), self.files)
    }
}

/// The files by module, where `modules` has any, then by folder; and the files in none.
pub(crate) fn group_files<T: ChangedFile>(mut files: Vec<T>, modules: &Modules) -> (Vec<FileGroup<T>>, Vec<T>) {
    files.sort_by(|a, b| a.repo_path().cmp(b.repo_path()));
    if modules.is_empty() {
        return folder_tree(files, "").into_groups("");
    }
    let mut files_by_module: BTreeMap<String, Vec<T>> = BTreeMap::new();
    for file in files {
        let module = module_of(file.repo_path().as_unix_str(), modules).unwrap_or_default().to_string();
        files_by_module.entry(module).or_default().push(file);
    }
    let groups = files_by_module.into_iter().filter_map(|(module, files)| {
        let (groups, files) = folder_tree(files, &module).into_groups(&module);
        let name = modules.get(&module).cloned().unwrap_or_default();
        Some(FileGroup { path: RepoPath::new(&module).log_err()?, name, is_module: true, groups, files })
    });
    (groups.collect(), Vec::new())
}

/// The folders of `files`, which are all in `base`, from there on.
fn folder_tree<T: ChangedFile>(files: Vec<T>, base: &str) -> FolderNode<T> {
    let base_depth = base.split('/').filter(|part| !part.is_empty()).count();
    let mut root = FolderNode::default();
    for file in files {
        let components: Vec<String> = file.repo_path().components().skip(base_depth).map(String::from).collect();
        let mut node = &mut root;
        for folder in &components[..components.len().saturating_sub(1)] {
            node = node.folders.entry(folder.clone()).or_default();
        }
        node.files.push(file);
    }
    root
}

pub(crate) fn file_count_label(count: usize) -> String {
    if count == 1 { "1 file".to_string() } else { format!("{count} files") }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl ChangedFile for RepoPath {
        fn repo_path(&self) -> &RepoPath {
            self
        }
    }

    fn describe(groups: &[FileGroup<RepoPath>], files: &[RepoPath], depth: usize) -> Vec<String> {
        let indent = "  ".repeat(depth);
        let groups = groups.iter().flat_map(|group| {
            let header = format!("{indent}{} ({}) {}", group.name, group.path.as_unix_str(), group.file_count());
            std::iter::once(header).chain(describe(&group.groups, &group.files, depth + 1))
        });
        groups.chain(files.iter().map(|file| format!("{indent}{}", file.file_name().unwrap()))).collect()
    }

    #[test]
    fn test_group_files() {
        let files: Vec<RepoPath> = [
            "web/index.ts",
            "pay/src/main/java/app/B.java",
            "pay/build.gradle",
            "pay/src/main/java/app/A.java",
            "a.md",
        ]
        .map(|path| RepoPath::new(path).unwrap())
        .to_vec();

        let (groups, rest) = group_files(files.clone(), &Modules::new());
        assert_eq!(
            describe(&groups, &rest, 0),
            [
                "pay (pay) 3",
                "  src/main/java/app (pay/src/main/java/app) 2",
                "    A.java",
                "    B.java",
                "  build.gradle",
                "web (web) 1",
                "  index.ts",
                "a.md",
            ]
        );

        let modules = [("", "shop"), ("pay", "shop.pay"), ("pay/src/main", "shop.pay.main")];
        let modules = Modules::from(modules.map(|(folder, name)| (folder.to_string(), name.into())));
        let (groups, rest) = group_files(files.clone(), &modules);
        assert_eq!(
            describe(&groups, &rest, 0),
            [
                "shop () 2",
                "  web (web) 1",
                "    index.ts",
                "  a.md",
                "shop.pay (pay) 1",
                "  build.gradle",
                "shop.pay.main (pay/src/main) 2",
                "  java/app (pay/src/main/java/app) 2",
                "    A.java",
                "    B.java",
            ]
        );
        // Each file is in one module only, though the root's folder holds them all.
        let mut grouped: Vec<RepoPath> = groups.iter().flat_map(FileGroup::all_files).collect();
        grouped.sort();
        let mut files = files;
        files.sort();
        assert_eq!(grouped, files);
        assert_eq!(groups[0].all_files().len(), 2);
    }

    #[test]
    fn test_file_count_label() {
        assert_eq!(file_count_label(1), "1 file");
        assert_eq!(file_count_label(2), "2 files");
    }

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
