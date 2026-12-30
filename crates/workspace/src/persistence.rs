use std::fs as std_fs;
use std::time::Duration;

use futures::future;
use futures::lock;
use project::git_store;
pub mod model;

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context as _;
use fs::Fs;
use gpui::App;
use gpui::AppContext as _;
use gpui::AsyncApp;
use gpui::Global;
use gpui::Task;
use parking_lot::Mutex;
use rustc_hash::FxHashSet;
use serde::Deserialize;
use serde::Serialize;
use time::OffsetDateTime;
use util::ResultExt;

use self::model::SessionWorkspace;
use crate::Workspace;
use crate::path_list::PathList;

/// Name of the global file, under the data dir, that lists recent projects,
/// marking the ones open when ed last quit.
const PROJECTS_FILE_NAME: &str = "projects.json";
const MAX_RECENT_PROJECTS: usize = 100;

/// Where a project lives: its root folders, in the order the window lists them.
/// The same folders in another order are the same project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectLocation {
    pub paths: Vec<PathBuf>,
}

impl PartialEq for ProjectLocation {
    fn eq(&self, other: &ProjectLocation) -> bool {
        self.path_list() == other.path_list()
    }
}

impl Eq for ProjectLocation {}

impl ProjectLocation {
    pub fn new(paths: &PathList) -> ProjectLocation {
        ProjectLocation { paths: paths.ordered_paths().cloned().collect() }
    }

    pub fn path_list(&self) -> PathList {
        PathList::new(&self.paths)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProject {
    #[serde(flatten)]
    pub location: ProjectLocation,
    /// Unix time, in seconds, the project was last opened or focused.
    #[serde(default)]
    pub opened_at: i64,
    /// Whether the project is open in a window. Kept across quitting so the
    /// next launch can reopen it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Files last active in the project, most recent first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
    /// The folder marked as the main project: listed first, and active when the window opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<PathBuf>,
}

/// Contents of `projects.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectsFile {
    /// Most recent first.
    #[serde(default)]
    pub recent: Vec<RecentProject>,
}

impl ProjectsFile {
    /// Parses `projects.json`, treating unreadable contents as an empty file.
    /// Entries of remote projects, written by older versions, are dropped.
    pub fn parse(text: &str) -> ProjectsFile {
        #[derive(Default, Deserialize)]
        struct Raw {
            #[serde(default)]
            recent: Vec<serde_json::Value>,
        }
        let raw: Raw = serde_json::from_str(text).unwrap_or_default();
        let mut file = ProjectsFile::default();
        for project in raw.recent {
            if project.get("remote").is_none_or(serde_json::Value::is_null)
                && let Ok(project) = serde_json::from_value(project)
            {
                file.add_older(project);
            }
        }
        file
    }

    /// Older versions listed the same folders once per order, and sorted them by
    /// name when reopening, so the oldest entry has the order they were opened in.
    fn add_older(&mut self, project: RecentProject) {
        match self.recent.iter_mut().find(|newer| newer.location == project.location) {
            Some(newer) => newer.location = project.location,
            None => self.recent.push(project),
        }
    }

    /// Moves `location` to the front of the recent list, keeping its open
    /// flag. Returns whether the order of the list or of the project's folders
    /// changed, which is when the file needs rewriting.
    pub fn record_recent(&mut self, location: ProjectLocation, now: i64) -> bool {
        if location.paths.is_empty() {
            return false;
        }
        let existing = self.recent.iter().position(|project| project.location == location);
        if existing == Some(0) {
            let project = &mut self.recent[0];
            project.opened_at = now;
            let reordered = project.location.paths != location.paths;
            project.location = location;
            return reordered;
        }
        let mut project = match existing {
            Some(index) => RecentProject { location, ..self.recent.remove(index) },
            None => RecentProject { location, opened_at: 0, open: false, files: Vec::new(), main: None },
        };
        project.opened_at = now;
        self.recent.insert(0, project);
        self.recent.truncate(MAX_RECENT_PROJECTS);
        true
    }

    /// Drops every recent entry `remove` matches. Returns whether any was dropped.
    pub fn remove_recent(&mut self, mut remove: impl FnMut(&ProjectLocation) -> bool) -> bool {
        let len = self.recent.len();
        self.recent.retain(|project| !remove(&project.location));
        self.recent.len() != len
    }

    /// Marks exactly the recent entries in `open` as open. Returns whether
    /// any flag changed.
    pub fn set_open(&mut self, open: &[ProjectLocation]) -> bool {
        let mut changed = false;
        for project in &mut self.recent {
            let is_open = open.contains(&project.location);
            changed |= project.open != is_open;
            project.open = is_open;
        }
        changed
    }

    /// Returns whether the files of the project changed. A project that isn't
    /// in the recent list has none.
    pub fn set_files(&mut self, location: &ProjectLocation, files: &[PathBuf]) -> bool {
        let Some(project) = self.recent.iter_mut().find(|project| project.location == *location) else {
            return false;
        };
        let changed = project.files != files;
        if changed {
            project.files = files.to_vec();
        }
        changed
    }

    pub fn files(&self, location: &ProjectLocation) -> &[PathBuf] {
        self.recent.iter().find(|project| project.location == *location).map_or(&[], |project| &project.files)
    }

    /// The project's main folder, when one is marked.
    pub fn main_folder(&self, location: &ProjectLocation) -> Option<&PathBuf> {
        self.recent.iter().find(|project| project.location == *location)?.main.as_ref()
    }

    /// Returns whether the main folder of the project changed.
    pub fn set_main_folder(&mut self, location: &ProjectLocation, main: Option<PathBuf>) -> bool {
        let Some(project) = self.recent.iter_mut().find(|project| project.location == *location) else {
            return false;
        };
        let changed = project.main != main;
        project.main = main;
        changed
    }

    /// `paths` in the order the project with these folders was last listed in,
    /// its main folder first. Unknown projects keep the order given.
    pub fn in_known_order(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let location = ProjectLocation { paths };
        let Some(project) = self.recent.iter().find(|project| project.location == location) else {
            return location.paths;
        };
        let mut paths = project.location.paths.clone();
        paths.sort_by_key(|path| project.main.as_ref() != Some(path));
        paths
    }

    /// Locations of the projects marked open, most recent first.
    pub fn open_projects(&self) -> Vec<ProjectLocation> {
        self.recent.iter().filter(|project| project.open).map(|project| project.location.clone()).collect()
    }
}

/// In-memory copy of `projects.json`, rewritten in full on every change.
pub struct ProjectsStore {
    fs: Arc<dyn Fs>,
    path: PathBuf,
    state: Arc<Mutex<ProjectsFile>>,
    /// Projects marked open at launch, before restored windows update the flags.
    last_session: Vec<ProjectLocation>,
    write_lock: Arc<lock::Mutex<()>>,
}

struct GlobalProjectsStore(Arc<ProjectsStore>);

impl Global for GlobalProjectsStore {}

impl ProjectsStore {
    fn load(fs: Arc<dyn Fs>, path: PathBuf) -> ProjectsStore {
        let file = std_fs::read_to_string(&path).map(|text| ProjectsFile::parse(&text)).unwrap_or_default();
        ProjectsStore {
            fs,
            path,
            last_session: file.open_projects(),
            state: Arc::new(Mutex::new(file)),
            write_lock: Arc::default(),
        }
    }

    pub fn global(cx: &App) -> Arc<ProjectsStore> {
        cx.global::<GlobalProjectsStore>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Arc<ProjectsStore>> {
        cx.try_global::<GlobalProjectsStore>().map(|store| store.0.clone())
    }

    pub fn recent(&self) -> Vec<RecentProject> {
        self.state.lock().recent.clone()
    }

    pub fn last_session(&self) -> Vec<ProjectLocation> {
        self.last_session.clone()
    }

    pub fn record_recent(&self, location: ProjectLocation, cx: &App) {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        if self.state.lock().record_recent(location, now) {
            self.save(cx).detach();
        }
    }

    pub fn remove_recent(&self, remove: impl FnMut(&ProjectLocation) -> bool, cx: &App) -> Task<()> {
        if self.state.lock().remove_recent(remove) { self.save(cx) } else { Task::ready(()) }
    }

    /// Files last active in the project that still exist, most recent first.
    pub fn recent_files(&self, location: &ProjectLocation) -> Vec<PathBuf> {
        let mut files = self.state.lock().files(location).to_vec();
        files.retain(|path| path.is_file());
        files
    }

    pub fn set_recent_files(&self, location: &ProjectLocation, files: &[PathBuf], cx: &App) {
        if self.state.lock().set_files(location, files) {
            self.save(cx).detach();
        }
    }

    pub fn main_folder(&self, location: &ProjectLocation) -> Option<PathBuf> {
        self.state.lock().main_folder(location).cloned()
    }

    pub fn set_main_folder(&self, location: &ProjectLocation, main: Option<PathBuf>, cx: &App) {
        if self.state.lock().set_main_folder(location, main) {
            self.save(cx).detach();
        }
    }

    pub fn in_known_order(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        self.state.lock().in_known_order(paths)
    }

    fn set_open(&self, open: &[ProjectLocation], cx: &App) -> Task<()> {
        if self.state.lock().set_open(open) { self.save(cx) } else { Task::ready(()) }
    }

    fn save(&self, cx: &App) -> Task<()> {
        let fs = self.fs.clone();
        let path = self.path.clone();
        let state = self.state.clone();
        let write_lock = self.write_lock.clone();
        cx.background_spawn(async move {
            // Writes run one at a time, each taking the latest state, so the
            // file always ends up with the newest contents.
            let _guard = write_lock.lock().await;
            let result = async {
                let json = serde_json::to_string_pretty(&*state.lock())?;
                if let Some(parent) = path.parent() {
                    fs.create_dir(parent).await?;
                }
                fs.atomic_write(path.clone(), json).await
            }
            .await;
            result.with_context(|| format!("writing {path:?}")).log_err();
        })
    }
}

pub fn init(fs: Arc<dyn Fs>, cx: &mut App) {
    let store = ProjectsStore::load(fs, paths::data_dir().join(PROJECTS_FILE_NAME));
    cx.set_global(GlobalProjectsStore(Arc::new(store)));
    track_session(cx);
}

/// Keeps the open flags in `projects.json` matching the open windows. Closing a
/// window clears its project's flag; quitting keeps everything that was open.
fn track_session(cx: &App) {
    cx.spawn(async move |cx| {
        loop {
            cx.update(|cx| {
                if let Some(open) = open_project_locations(cx) {
                    ProjectsStore::global(cx).set_open(&open, cx).detach();
                }
            });
            cx.background_executor().timer(Duration::from_millis(500)).await;
        }
    })
    .detach();

    cx.on_app_quit(|cx| {
        let store = ProjectsStore::global(cx);
        if let Some(open) = open_project_locations(cx) {
            store.state.lock().set_open(&open);
        }
        // Always, as a detached write may not have finished.
        store.save(cx)
    })
    .detach();
}

/// Project locations of the open workspace windows. `None` while no workspace
/// window is open, so the last window closing while quitting doesn't clear the
/// open flags.
fn open_project_locations(cx: &App) -> Option<Vec<ProjectLocation>> {
    let workspaces = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<Workspace>()?.entity(cx).ok())
        .collect::<Vec<_>>();
    if workspaces.is_empty() {
        return None;
    }
    Some(workspaces.iter().filter_map(|workspace| workspace.read(cx).project_location(cx)).collect())
}

/// Projects that were open when ed last quit, in the order to reopen them
/// (most recent last, so it ends up on top).
pub fn last_session_workspaces(cx: &App) -> Vec<SessionWorkspace> {
    let mut session = ProjectsStore::global(cx)
        .last_session()
        .into_iter()
        .map(|location| SessionWorkspace { paths: location.path_list() })
        .collect::<Vec<_>>();
    session.reverse();
    session
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecentWorkspace {
    pub paths: PathList,
    pub identity_paths: PathList,
    pub timestamp: OffsetDateTime,
}

async fn all_paths_exist_with_a_directory(paths: &[PathBuf], fs: &dyn Fs) -> bool {
    let mut any_dir = false;
    for path in paths {
        match fs.metadata(path).await.ok().flatten() {
            None => return false,
            Some(meta) => {
                if meta.is_dir {
                    any_dir = true;
                }
            }
        }
    }
    any_dir
}

/// Recent projects for recent-project UIs, most recent first. Local projects
/// whose folders are gone are skipped, and git worktrees of one repository are
/// grouped under the repository's main worktree.
pub async fn recent_project_workspaces(recent: Vec<RecentProject>, fs: &dyn Fs) -> Vec<RecentWorkspace> {
    let mut result = Vec::new();
    for project in recent {
        let paths = project.location.path_list();
        let timestamp = OffsetDateTime::from_unix_timestamp(project.opened_at).unwrap_or(OffsetDateTime::UNIX_EPOCH);
        if all_paths_exist_with_a_directory(paths.paths(), fs).await {
            let identity_paths = resolve_local_workspace_identity(fs, &paths).await.unwrap_or_else(|| paths.clone());
            result.push(RecentWorkspace { paths, identity_paths, timestamp });
        }
    }
    dedupe_recent_workspaces(result)
}

/// Removes every recent entry grouped with `target`.
pub async fn delete_recent_workspace_group(target: &RecentWorkspace, fs: &dyn Fs, cx: &mut AsyncApp) {
    let store = cx.update(|cx| ProjectsStore::global(cx));
    let mut doomed = Vec::new();
    for workspace in recent_project_workspaces_ungrouped(store.recent(), fs).await {
        if same_group(&workspace, target) {
            doomed.push(ProjectLocation::new(&workspace.paths));
        }
    }
    cx.update(|cx| store.remove_recent(|location| doomed.contains(location), cx)).await;
}

async fn recent_project_workspaces_ungrouped(recent: Vec<RecentProject>, fs: &dyn Fs) -> Vec<RecentWorkspace> {
    let mut result = Vec::new();
    for project in recent {
        let paths = project.location.path_list();
        let identity_paths = resolve_local_workspace_identity(fs, &paths).await.unwrap_or_else(|| paths.clone());
        result.push(RecentWorkspace { paths, identity_paths, timestamp: OffsetDateTime::UNIX_EPOCH });
    }
    result
}

fn same_group(left: &RecentWorkspace, right: &RecentWorkspace) -> bool {
    left.identity_paths == right.identity_paths
}

async fn resolve_local_workspace_identity(fs: &dyn Fs, paths: &PathList) -> Option<PathList> {
    let raw_paths: Vec<&PathBuf> = paths.ordered_paths().collect();
    let resolved_paths =
        future::join_all(raw_paths.iter().map(|path| git_store::resolve_git_worktree_to_main_repo(fs, path))).await;

    if resolved_paths.iter().all(|resolved| resolved.is_none()) {
        return None;
    }

    let resolved_paths: Vec<PathBuf> = raw_paths
        .iter()
        .zip(resolved_paths.iter())
        .map(|(original, resolved)| resolved.as_ref().cloned().unwrap_or_else(|| (*original).clone()))
        .collect();
    let resolved_path_refs: Vec<&Path> = resolved_paths.iter().map(PathBuf::as_path).collect();
    Some(PathList::new(&resolved_path_refs))
}

/// Keeps the first, most recent, workspace of each group.
fn dedupe_recent_workspaces(workspaces: impl IntoIterator<Item = RecentWorkspace>) -> Vec<RecentWorkspace> {
    let mut seen = FxHashSet::default();
    workspaces.into_iter().filter(|workspace| seen.insert(workspace.identity_paths.paths().to_vec())).collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use time::OffsetDateTime;
    use util::path_list::PathList;

    use super::ProjectLocation;
    use super::ProjectsFile;
    use super::RecentProject;
    use super::RecentWorkspace;
    use super::dedupe_recent_workspaces;

    fn local(paths: &[&str]) -> ProjectLocation {
        ProjectLocation { paths: paths.iter().map(PathBuf::from).collect() }
    }

    #[test]
    fn test_projects_file_parse_ignores_invalid_contents() {
        assert_eq!(ProjectsFile::parse("not json"), ProjectsFile::default());
        assert_eq!(ProjectsFile::parse(r#"{"recent": 3}"#), ProjectsFile::default());
        assert_eq!(ProjectsFile::parse("{}"), ProjectsFile::default());
    }

    #[test]
    fn test_projects_file_round_trip() {
        let file = ProjectsFile {
            recent: vec![
                RecentProject {
                    location: local(&["/b", "/a"]),
                    opened_at: 7,
                    open: true,
                    files: vec![PathBuf::from("/a/x.rs")],
                    main: Some(PathBuf::from("/b")),
                },
                RecentProject { location: local(&["/srv"]), opened_at: 3, open: false, files: Vec::new(), main: None },
            ],
        };
        let json = serde_json::to_string(&file).unwrap();
        assert_eq!(ProjectsFile::parse(&json), file);
    }

    #[test]
    fn test_record_recent_moves_project_to_front() {
        let mut file = ProjectsFile::default();
        assert!(file.record_recent(local(&["/a"]), 1));
        assert!(file.record_recent(local(&["/b"]), 2));
        // Already first: only the timestamp moves, and nothing needs writing.
        assert!(!file.record_recent(local(&["/b"]), 3));
        assert!(file.record_recent(local(&["/a"]), 4));
        assert!(!file.record_recent(local(&[]), 5));
        assert_eq!(
            file.recent,
            [
                RecentProject { location: local(&["/a"]), opened_at: 4, open: false, files: Vec::new(), main: None },
                RecentProject { location: local(&["/b"]), opened_at: 3, open: false, files: Vec::new(), main: None }
            ]
        );
    }

    #[test]
    fn test_projects_file_parse_drops_remote_projects() {
        let json = r#"{"recent": [
            {"paths": ["/srv"], "remote": {"host": "box"}, "opened_at": 2},
            {"paths": ["/a"], "opened_at": 1}
        ]}"#;
        assert_eq!(
            ProjectsFile::parse(json).recent,
            [RecentProject { location: local(&["/a"]), opened_at: 1, open: false, files: Vec::new(), main: None }]
        );
    }

    #[test]
    fn test_record_recent_caps_the_list() {
        let mut file = ProjectsFile::default();
        for index in 0..super::MAX_RECENT_PROJECTS + 5 {
            file.record_recent(local(&[&format!("/{index}")]), i64::try_from(index).unwrap());
        }
        assert_eq!(file.recent.len(), super::MAX_RECENT_PROJECTS);
        assert_eq!(file.recent[0].location, local(&[&format!("/{}", super::MAX_RECENT_PROJECTS + 4)]));
    }

    #[test]
    fn test_remove_recent() {
        let mut file = ProjectsFile::default();
        file.record_recent(local(&["/a"]), 1);
        file.record_recent(local(&["/b"]), 2);
        assert!(file.remove_recent(|location| location == &local(&["/a"])));
        assert!(!file.remove_recent(|location| location == &local(&["/a"])));
        assert_eq!(file.recent.len(), 1);
    }

    #[test]
    fn test_record_recent_keeps_open_flag() {
        let mut file = ProjectsFile::default();
        file.record_recent(local(&["/a"]), 1);
        file.record_recent(local(&["/b"]), 2);
        file.set_open(&[local(&["/a"])]);
        assert!(file.record_recent(local(&["/a"]), 3));
        assert_eq!(
            file.recent[0],
            RecentProject { location: local(&["/a"]), opened_at: 3, open: true, files: Vec::new(), main: None }
        );
    }

    #[test]
    fn test_set_open_reports_changes() {
        let mut file = ProjectsFile::default();
        file.record_recent(local(&["/a"]), 1);
        file.record_recent(local(&["/b"]), 2);
        assert!(file.set_open(&[local(&["/a"]), local(&["/c"])]));
        assert!(!file.set_open(&[local(&["/a"])]));
        assert_eq!(file.open_projects(), [local(&["/a"])]);
        assert!(file.set_open(&[]));
        assert!(file.open_projects().is_empty());
    }

    #[test]
    fn test_open_projects_most_recent_first() {
        let mut file = ProjectsFile::default();
        file.record_recent(local(&["/a"]), 1);
        file.record_recent(local(&["/b"]), 2);
        file.record_recent(local(&["/c"]), 3);
        file.set_open(&[local(&["/a"]), local(&["/c"])]);
        assert_eq!(file.open_projects(), [local(&["/c"]), local(&["/a"])]);
    }

    #[test]
    fn test_open_flag_serialized_only_when_set() {
        let mut file = ProjectsFile::default();
        file.record_recent(local(&["/a"]), 1);
        assert!(!serde_json::to_string(&file).unwrap().contains(r#""open":"#));
        file.set_open(&[local(&["/a"])]);
        assert!(serde_json::to_string(&file).unwrap().contains(r#""open":true"#));
    }

    #[test]
    fn test_files_are_kept_per_project() {
        let mut file = ProjectsFile::default();
        file.record_recent(local(&["/a"]), 1);
        file.record_recent(local(&["/b"]), 2);
        let files = [PathBuf::from("/a/2.rs"), PathBuf::from("/a/1.rs")];
        assert!(file.set_files(&local(&["/a"]), &files));
        assert!(!file.set_files(&local(&["/a"]), &files));
        assert!(!file.set_files(&local(&["/c"]), &files));

        file.record_recent(local(&["/a"]), 3);
        assert_eq!(file.files(&local(&["/a"])), files);
        assert!(file.files(&local(&["/b"])).is_empty());
        assert!(file.files(&local(&["/c"])).is_empty());
    }

    #[test]
    fn test_project_location_keeps_path_order() {
        let paths = PathList::new(&["/b", "/a"]);
        let location = ProjectLocation::new(&paths);
        assert_eq!(location.paths, [PathBuf::from("/b"), PathBuf::from("/a")]);
        assert_eq!(location.path_list(), paths);
    }

    #[test]
    fn test_project_location_ignores_order() {
        assert_eq!(local(&["/b", "/a"]), local(&["/a", "/b"]));
        assert_ne!(local(&["/b", "/a"]), local(&["/a"]));
    }

    #[test]
    fn test_projects_file_parse_merges_orders() {
        let json = r#"{"recent": [
            {"paths": ["/core", "/ub"], "opened_at": 9, "open": true, "files": ["/ub/x"]},
            {"paths": ["/other"], "opened_at": 8},
            {"paths": ["/ub", "/core"], "opened_at": 7}
        ]}"#;
        let file = ProjectsFile::parse(json);
        assert_eq!(file.recent.len(), 2);
        assert_eq!(file.recent[0].location.paths, local(&["/ub", "/core"]).paths);
        assert_eq!((file.recent[0].opened_at, file.recent[0].open), (9, true));
        assert_eq!(file.recent[0].files, [PathBuf::from("/ub/x")]);
    }

    #[test]
    fn test_record_recent_keeps_the_order_of_folders() {
        let mut file = ProjectsFile::default();
        file.record_recent(local(&["/a", "/b"]), 1);
        assert!(!file.record_recent(local(&["/a", "/b"]), 2));
        // Moved in the Project window.
        assert!(file.record_recent(local(&["/b", "/a"]), 3));
        file.record_recent(local(&["/c"]), 4);
        file.record_recent(local(&["/a", "/b"]), 5);
        assert_eq!(file.recent.len(), 2);
        assert_eq!(file.recent[0].location.paths, local(&["/a", "/b"]).paths);
    }

    #[test]
    fn test_main_folder_is_kept_per_project() {
        let main = PathBuf::from("/ub");
        let both = local(&["/core", "/ub"]);
        let mut file = ProjectsFile::default();
        assert!(!file.set_main_folder(&both, Some(main.clone())));
        file.record_recent(both.clone(), 1);
        file.record_recent(local(&["/ub"]), 2);
        assert!(file.set_main_folder(&both, Some(main.clone())));
        assert!(!file.set_main_folder(&both, Some(main.clone())));
        assert_eq!(file.main_folder(&local(&["/ub", "/core"])), Some(&main));
        assert_eq!(file.main_folder(&local(&["/ub"])), None);
        assert_eq!(ProjectsFile::parse(&serde_json::to_string(&file).unwrap()).main_folder(&both), Some(&main));
        assert!(file.set_main_folder(&both, None));
        assert_eq!(file.main_folder(&both), None);
    }

    #[test]
    fn test_in_known_order() {
        let paths = |paths: &[&str]| local(paths).paths;
        let mut file = ProjectsFile::default();
        assert_eq!(file.in_known_order(paths(&["/core", "/ub"])), paths(&["/core", "/ub"]));
        file.record_recent(local(&["/lib", "/ub", "/core"]), 1);
        assert_eq!(file.in_known_order(paths(&["/core", "/lib", "/ub"])), paths(&["/lib", "/ub", "/core"]));
        file.set_main_folder(&local(&["/lib", "/ub", "/core"]), Some(PathBuf::from("/ub")));
        assert_eq!(file.in_known_order(paths(&["/core", "/lib", "/ub"])), paths(&["/ub", "/lib", "/core"]));
        // Another set of folders.
        assert_eq!(file.in_known_order(paths(&["/core", "/ub"])), paths(&["/core", "/ub"]));
    }

    #[test]
    fn test_dedupe_recent_workspaces_keeps_first_of_group() {
        let workspace = |paths: &[&str], identity: &[&str]| RecentWorkspace {
            paths: PathList::new(paths),
            identity_paths: PathList::new(identity),
            timestamp: OffsetDateTime::UNIX_EPOCH,
        };
        let deduped = dedupe_recent_workspaces([
            workspace(&["/repo-wt"], &["/repo"]),
            workspace(&["/repo"], &["/repo"]),
            workspace(&["/other"], &["/other"]),
        ]);
        assert_eq!(deduped, [workspace(&["/repo-wt"], &["/repo"]), workspace(&["/other"], &["/other"])]);
    }
}
