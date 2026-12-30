use std::mem;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use file_icons::FileIcons;
use git::Oid;
use git::repository::CommitFileStatus;
use git::repository::RepoPath;
use git::status::FileStatus;
use git::status::StatusCode;
use git::status::TrackedStatus;
use gpui::Anchor;
use gpui::AnyElement;
use gpui::App;
use gpui::AppContext as _;
use gpui::ClickEvent;
use gpui::ClipboardItem;
use gpui::DismissEvent;
use gpui::DragMoveEvent;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::Pixels;
use gpui::Point;
use gpui::ScrollHandle;
use gpui::ScrollStrategy;
use gpui::SharedString;
use gpui::Stateful;
use gpui::Subscription;
use gpui::Task;
use gpui::UniformListScrollHandle;
use gpui::WeakEntity;
use gpui::Window;
use gpui::anchored;
use gpui::deferred;
use gpui::prelude::Context;
use gpui::prelude::FluentBuilder;
use gpui::prelude::InteractiveElement;
use gpui::prelude::IntoElement;
use gpui::prelude::ParentElement;
use gpui::prelude::Render;
use gpui::prelude::StatefulInteractiveElement;
use gpui::prelude::Styled;
use gpui::px;
use gpui::relative;
use gpui::uniform_list;
use language::LanguageRegistry;
use language::line_diff;
use markdown::Markdown;
use markdown::MarkdownElement;
use markdown::MarkdownStyle;
use project::git_store::CommitDataState;
use project::git_store::CommitDiff;
use project::git_store::CommitFile;
use project::git_store::CommitRangeDiff;
use project::git_store::Repository;
use project::git_store::RepositoryId;
use rustc_hash::FxHashMap;
use ui::Chip;
use ui::ContextMenu;
use ui::DiffStat;
use ui::Disclosure;
use ui::Divider;
use ui::IndentGuideColors;
use ui::PopoverMenu;
use ui::Tooltip;
use ui::WithScrollbar;
use ui::prelude::ActiveTheme;
use ui::prelude::Button;
use ui::prelude::ButtonCommon;
use ui::prelude::Clickable;
use ui::prelude::Color;
use ui::prelude::Div;
use ui::prelude::ElementId;
use ui::prelude::Icon;
use ui::prelude::IconButton;
use ui::prelude::IconName;
use ui::prelude::IconPosition;
use ui::prelude::IconSize;
use ui::prelude::Label;
use ui::prelude::LabelCommon;
use ui::prelude::LabelSize;
use ui::prelude::div;
use ui::prelude::h_flex;
use ui::prelude::v_flex;
use util::ResultExt;

use crate::file_grouping::ChangedFile;
use crate::file_grouping::FileGroup;
use crate::file_grouping::FileGrouping;
use crate::file_grouping::Modules;
use crate::file_grouping::file_count_label;
use crate::file_grouping::find_modules;
use crate::file_grouping::group_files;
use crate::git_graph;
use crate::git_graph::ToggleChangedFilesView;
use crate::git_graph::format_timestamp;
use crate::git_panel::INDENT_GUIDE_LEFT_OFFSET;
use crate::git_panel::LIST_ITEM_HEIGHT;
use crate::git_panel::TREE_INDENT;
use crate::git_status_icon;
use crate::ref_labels::RefContext;
use crate::ref_labels::RefLabel;

const COPIED_STATE_DURATION: Duration = Duration::from_secs(2);
/// Rows of a range's commit list before it scrolls.
const MAX_RANGE_COMMIT_ROWS: usize = 10;
/// Branches and tags shown before "Show N more".
const MAX_REF_LABELS: usize = 4;

/// What the divider leaves of the changed files, and of the commit under them.
const MIN_FILES_HEIGHT: Pixels = px(90.);
const MIN_DETAILS_HEIGHT: Pixels = px(60.);
const DIVIDER_HANDLE_HEIGHT: Pixels = px(7.);

/// The height the divider was dragged to, for every commit and kept across restarts. Unset, the
/// commit takes what its text needs, up to half.
#[derive(Default)]
struct DetailsHeight {
    height: Option<Pixels>,
    _save: Option<Task<()>>,
}

impl gpui::Global for DetailsHeight {}

impl DetailsHeight {
    fn get(cx: &App) -> Option<Pixels> {
        cx.try_global::<Self>().and_then(|details| details.height)
    }

    fn set(height: Option<Pixels>, cx: &mut App) {
        let timer = cx.background_executor().timer(DETAILS_HEIGHT_SAVE_DELAY);
        let save = cx.background_spawn(async move {
            timer.await;
            let contents = height.map(|height| f32::from(height).to_string()).unwrap_or_default();
            std::fs::write(details_height_file(), contents).log_err();
        });
        cx.set_global(Self { height, _save: Some(save) });
        cx.refresh_windows();
    }
}

/// Written once a drag pauses, not with every move of it.
const DETAILS_HEIGHT_SAVE_DELAY: Duration = Duration::from_millis(200);

fn details_height_file() -> PathBuf {
    paths::data_dir().join("commit-details-height")
}

fn parse_details_height(contents: &str) -> Option<Pixels> {
    contents.trim().parse().ok().filter(|height: &f32| height.is_finite() && *height > 0.).map(px)
}

pub(crate) fn init(cx: &mut App) {
    let saved = std::fs::read_to_string(details_height_file()).ok();
    cx.set_global(DetailsHeight { height: saved.as_deref().and_then(parse_details_height), _save: None });
}

#[derive(Clone)]
struct DraggedDetailsDivider;

fn clamp_details_height(height: Pixels, available: Pixels) -> Pixels {
    height.min(available - MIN_FILES_HEIGHT).max(MIN_DETAILS_HEIGHT)
}

pub enum CommitDetailsEvent {
    /// A changed file was clicked.
    OpenFile(RepoPath),
    /// A changed file was double-clicked, or picked with Enter or "Open Full File Diff".
    OpenFullFile(RepoPath),
    /// "Open Revision" on a changed file's context menu.
    OpenRevision(RepoPath),
    /// "Open File in Project" on a changed file's context menu.
    OpenFileInProject(RepoPath),
    /// A branch label was clicked, or the copy entry of a label's menu.
    CopyRefName(SharedString),
    /// A commit in a range's list was clicked.
    SelectCommit(Oid),
}

/// The branches and tags at one end of a range.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RangeEndRefs {
    pub(crate) names: Vec<SharedString>,
    /// For an end no ref points at: the branch it is closest to, as `branch~N`.
    pub(crate) nearest: Option<SharedString>,
}

/// The other end of a range selection: the panel's `sha` is the newer commit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CommitRange {
    pub(crate) older: Oid,
    pub(crate) older_refs: RangeEndRefs,
    pub(crate) newer_refs: RangeEndRefs,
    /// The commits the diff sums up, newest first; empty until loaded.
    pub(crate) commits: Arc<[Oid]>,
    /// `older` is not an ancestor: the diff compares the two commits' trees.
    pub(crate) is_compare: bool,
    /// The selected commits, newest first, when the log hides others between them or they were picked
    /// one by one; empty for all from `older` on.
    pub(crate) picked: Arc<[Oid]>,
    /// The diff leaves out commits between `picked`; known once loaded.
    pub(crate) has_gaps: bool,
}

impl CommitRange {
    pub(crate) fn unloaded(older: Oid) -> Self {
        Self {
            older,
            older_refs: RangeEndRefs::default(),
            newer_refs: RangeEndRefs::default(),
            commits: Arc::default(),
            is_compare: false,
            picked: Arc::default(),
            has_gaps: false,
        }
    }

    /// Takes in what loading the diff found out.
    pub(crate) fn set_loaded(&mut self, loaded: &CommitRangeDiff) {
        self.commits = loaded.commits.as_slice().into();
        self.is_compare = loaded.is_compare;
        self.has_gaps = loaded.has_gaps;
    }

    /// Whether two loaded ranges sum up the same commits, up to the same newer one.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.older == other.older
            && self.has_gaps == other.has_gaps
            && (!self.has_gaps || self.commits == other.commits)
    }

    /// `older..newer`, `older … newer` with gaps, or `older ↔ newer` when the two are only compared.
    pub(crate) fn label(&self, newer: &str) -> String {
        let older = self.older.display_short();
        let newer = newer.get(0..git::SHORT_SHA_LENGTH).unwrap_or(newer);
        match (self.is_compare, self.has_gaps) {
            (true, _) => format!("{older} ↔ {newer}"),
            (_, true) => format!("{older} … {newer}"),
            _ => format!("{older}..{newer}"),
        }
    }

    /// What git takes for this range (`git diff`, `git log`), up to `newer`.
    pub(crate) fn revision(&self, newer: &str) -> String {
        let older = self.older;
        if self.is_compare { format!("{older}..{newer}") } else { format!("{older}^..{newer}") }
    }

    pub(crate) fn summary(&self) -> String {
        match (self.is_compare, self.commits.len()) {
            (_, 0) => "Loading…".to_string(),
            (true, _) => "Comparing 2 commits".to_string(),
            (false, 1) => "1 commit".to_string(),
            (false, count) => format!("{count} commits"),
        }
    }
}

/// The commit card: author, refs, SHA, message and changed files of one commit.
/// Shown beside the git graph for the selected row and as the side card of a
/// commit view.
pub struct CommitDetailsPanel {
    repository: WeakEntity<Repository>,
    languages: Option<Arc<LanguageRegistry>>,
    sha: Option<Oid>,
    /// Set when the panel shows the combined diff of a range ending at `sha`.
    range: Option<CommitRange>,
    ref_names: Vec<SharedString>,
    /// The branches the commit is on, once loaded.
    branches: Option<Vec<SharedString>>,
    shows_all_refs: bool,
    files: Option<Vec<ChangedFileEntry>>,
    /// Kept so opening a file in the commit view skips reloading it from git.
    diff: Option<Arc<CommitDiff>>,
    diff_stats: (usize, usize),
    message: Option<Entity<Markdown>>,
    message_scroll_handle: ScrollHandle,
    details_scroll_handle: ScrollHandle,
    search_highlight: Option<(String, bool)>,
    files_scroll_handle: UniformListScrollHandle,
    range_scroll_handle: UniformListScrollHandle,
    /// The modules of `files`, once looked up.
    modules: Option<Modules>,
    expanded_dirs: FxHashMap<RepoPath, bool>,
    /// The changed files take the keyboard focus, on a click and with Tab from the log.
    focus_handle: FocusHandle,
    /// The file or folder picked last, or the file whose revision is open in the active tab.
    selected_path: Option<RepoPath>,
    scroll_to_selected: bool,
    metadata_collapsed: bool,
    message_collapsed: bool,
    context_menu: Option<(Entity<ContextMenu>, Point<Pixels>, Subscription)>,
    _message_task: Option<Task<()>>,
    _diff_task: Option<Task<()>>,
    _modules_task: Option<Task<()>>,
    _nearest_branch_task: Option<Task<()>>,
    _branches_task: Option<Task<()>>,
}

impl EventEmitter<CommitDetailsEvent> for CommitDetailsPanel {}

impl CommitDetailsPanel {
    pub fn new(languages: Option<Arc<LanguageRegistry>>, cx: &Context<Self>) -> Self {
        Self {
            repository: WeakEntity::new_invalid(),
            languages,
            sha: None,
            range: None,
            ref_names: Vec::new(),
            branches: None,
            shows_all_refs: false,
            files: None,
            diff: None,
            diff_stats: (0, 0),
            message: None,
            message_scroll_handle: ScrollHandle::new(),
            details_scroll_handle: ScrollHandle::new(),
            search_highlight: None,
            files_scroll_handle: UniformListScrollHandle::new(),
            range_scroll_handle: UniformListScrollHandle::new(),
            modules: None,
            expanded_dirs: FxHashMap::default(),
            focus_handle: cx.focus_handle(),
            selected_path: None,
            scroll_to_selected: false,
            metadata_collapsed: false,
            message_collapsed: false,
            context_menu: None,
            _message_task: None,
            _diff_task: None,
            _modules_task: None,
            _nearest_branch_task: None,
            _branches_task: None,
        }
    }

    pub const fn sha(&self) -> Option<Oid> {
        self.sha
    }

    /// Shows `sha`, loading its message. Changed files come from `set_diff` or
    /// `load_diff`. View mode and collapsed sections are kept.
    pub fn set_commit(
        &mut self,
        repository: &Entity<Repository>,
        sha: Oid,
        ref_names: Vec<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.ref_names = ref_names;
        if self.sha == Some(sha) && self.range.is_none() && self.repository == repository.downgrade() {
            // The log was reloaded: its branches may have moved.
            self.load_branches(sha, repository, cx);
            cx.notify();
            return;
        }
        self.reset(repository, sha, None);
        self.load_branches(sha, repository, cx);

        match repository.update(cx, |repo, cx| repo.fetch_commit_data(sha, true, cx).clone()) {
            CommitDataState::Loaded(data) => self.set_message(data.message.clone(), cx),
            CommitDataState::Loading(Some(receiver)) => {
                self._message_task = Some(cx.spawn(async move |this, cx| {
                    if let Ok(data) = receiver.await {
                        this.update(cx, |this, cx| {
                            if this.sha == Some(data.sha) && this.range.is_none() {
                                this.set_message(data.message.clone(), cx);
                            }
                        })
                        .log_err();
                    }
                }));
            }
            CommitDataState::Loading(None) => {}
        }
        cx.notify();
    }

    fn reset(&mut self, repository: &Entity<Repository>, sha: Oid, range: Option<CommitRange>) {
        self.repository = repository.downgrade();
        self.sha = Some(sha);
        self.range = range;
        self.files = None;
        self.modules = None;
        self.diff = None;
        self.diff_stats = (0, 0);
        self.message = None;
        self.branches = None;
        self.shows_all_refs = false;
        self.expanded_dirs.clear();
        self.selected_path = None;
        self.files_scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        self.details_scroll_handle = ScrollHandle::new();
        self._diff_task = None;
        self._modules_task = None;
        self._message_task = None;
        self._nearest_branch_task = None;
        self._branches_task = None;
    }

    fn load_branches(&mut self, sha: Oid, repository: &Entity<Repository>, cx: &Context<Self>) {
        let branches = repository.read(cx).branches_containing(sha.to_string(), cx);
        // Replaced with every commit, so a result always belongs to the commit shown.
        self._branches_task = Some(cx.spawn(async move |this, cx| {
            if let Some(branches) = branches.await.log_err() {
                this.update(cx, |this, cx| {
                    this.branches = Some(branches.into_iter().map(Into::into).collect());
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    /// Shows the combined diff of `range` up to `newer`, loading it from the repository.
    pub(crate) fn set_range(
        &mut self,
        repository: &Entity<Repository>,
        newer: Oid,
        range: CommitRange,
        cx: &mut Context<Self>,
    ) {
        self.ref_names.clear();
        let (older, picked) = (range.older, range.picked.clone());
        let shows = |this: &Self| {
            this.sha == Some(newer)
                && this.range.as_ref().is_some_and(|range| range.older == older && range.picked == picked)
        };
        if shows(self) && self.repository == repository.downgrade() {
            return;
        }
        self.reset(repository, newer, Some(range));
        self.load_nearest_branches(cx);
        let range_task = repository
            .update(cx, |repo, cx| repo.load_commit_range(older.to_string(), newer.to_string(), picked.clone(), cx));
        self._diff_task = Some(cx.spawn(async move |this, cx| {
            let Some(loaded) = range_task.await.log_err() else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.sha == Some(newer)
                    && let Some(range) =
                        this.range.as_mut().filter(|range| range.older == older && range.picked == picked)
                {
                    range.set_loaded(&loaded);
                    this.set_diff(Arc::new(loaded.diff), cx);
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// Shows a range that is already loaded, as a commit view does for the graph's.
    pub(crate) fn set_loaded_range(
        &mut self,
        repository: &Entity<Repository>,
        newer: Oid,
        range: CommitRange,
        diff: Arc<CommitDiff>,
        cx: &mut Context<Self>,
    ) {
        self.ref_names.clear();
        self.reset(repository, newer, Some(range));
        self.load_nearest_branches(cx);
        self.load_branches(newer, repository, cx);
        self.set_diff(diff, cx);
    }

    /// Names the ends no ref points at after their closest branch, so both lines show.
    fn load_nearest_branches(&mut self, cx: &Context<Self>) {
        let (Some(newer), Some(range), Some(repository)) = (self.sha, &self.range, self.repository.upgrade()) else {
            return;
        };
        let older = range.older;
        let ends = [(older, &range.older_refs), (newer, &range.newer_refs)];
        let lookups: Vec<_> = ends
            .into_iter()
            .filter(|(_, refs)| refs.names.is_empty() && refs.nearest.is_none())
            .map(|(sha, _)| (sha, repository.read(cx).nearest_branch(sha.to_string(), cx)))
            .collect();
        // Replaced with every range, so a result always belongs to the range shown.
        self._nearest_branch_task = Some(cx.spawn(async move |this, cx| {
            for (sha, lookup) in lookups {
                let Some(nearest) = lookup.await.log_err().flatten() else {
                    continue;
                };
                this.update(cx, |this, cx| {
                    if let Some(range) = this.range.as_mut() {
                        let refs = if sha == older { &mut range.older_refs } else { &mut range.newer_refs };
                        refs.nearest = Some(nearest.into());
                        cx.notify();
                    }
                })
                .ok();
            }
        }));
    }

    /// The branches the commit, or the newer end of a commit view's range, is on, once loaded.
    pub(crate) fn branches(&self) -> Option<&[SharedString]> {
        self.branches.as_deref()
    }

    /// The range shown, with its commits once `diff` is there.
    pub(crate) const fn range(&self) -> Option<&CommitRange> {
        self.range.as_ref()
    }

    /// Loads the changed files of the current commit from the repository.
    pub fn load_diff(&mut self, cx: &mut Context<Self>) {
        let (Some(sha), Some(repository)) = (self.sha, self.repository.upgrade()) else {
            return;
        };
        let diff_task = repository.update(cx, |repo, cx| repo.load_commit_diff(sha.to_string(), false, cx));
        self._diff_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(diff) = diff_task.await {
                this.update(cx, |this, cx| {
                    if this.sha == Some(sha) && this.range.is_none() {
                        this.set_diff(Arc::new(diff), cx);
                    }
                })
                .ok();
            }
        }));
    }

    pub fn set_diff(&mut self, diff: Arc<CommitDiff>, cx: &mut Context<Self>) {
        self.files = Some(changed_file_entries(&diff.files));
        self.diff_stats = compute_diff_stats(&diff);
        self.load_modules(&diff, cx);
        self.diff = Some(diff);
        cx.notify();
    }

    fn load_modules(&mut self, diff: &Arc<CommitDiff>, cx: &Context<Self>) {
        let Some(repository) = self.repository.upgrade() else {
            self.modules = Some(Modules::new());
            return;
        };
        let work_dir = repository.read(cx).work_directory_abs_path.clone();
        let diff = diff.clone();
        let modules = cx.background_spawn(async move {
            find_modules(diff.files.iter().map(|file| file.path.as_unix_str()), &work_dir)
        });
        self._modules_task = Some(cx.spawn(async move |this, cx| {
            let modules = modules.await;
            this.update(cx, |this, cx| {
                this.modules = Some(modules);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The repository of the shown commit, while it is still open.
    pub fn repository_id(&self, cx: &App) -> Option<RepositoryId> {
        self.repository.upgrade().map(|repository| repository.read(cx).id)
    }

    /// The current commit's loaded diff, if it has finished loading.
    pub fn diff(&self) -> Option<Arc<CommitDiff>> {
        self.diff.clone()
    }

    /// Highlights `repo_path` in the changed files, expanding its folders and
    /// scrolling it into view.
    pub fn reveal_file(&mut self, repo_path: &RepoPath, cx: &mut Context<Self>) {
        for dir in ancestor_dirs(repo_path) {
            self.expanded_dirs.insert(dir, true);
        }
        // The repository's own module.
        if let Ok(root) = RepoPath::new("") {
            self.expanded_dirs.insert(root, true);
        }
        self.selected_path = Some(repo_path.clone());
        self.scroll_to_selected = true;
        cx.notify();
    }

    /// Highlights `query` matches in the commit message.
    pub fn set_search_highlight(&mut self, query: Option<&str>, case_sensitive: bool, cx: &mut Context<Self>) {
        self.search_highlight = query.map(|query| (query.to_string(), case_sensitive));
        self.apply_search_highlight(cx);
    }

    /// The changed files as listed now, a folder with whether it is expanded.
    fn rows(&self, cx: &App) -> Vec<(RepoPath, Option<bool>)> {
        let grouping = FileGrouping::get(cx);
        if grouping == FileGrouping::Flat {
            return self.flat_entries().into_iter().map(|file| (file.repo_path, None)).collect();
        }
        self.tree_entries(grouping)
            .into_iter()
            .map(|entry| match entry {
                ChangedFileTreeEntry::Directory(directory) => (directory.path, Some(directory.expanded)),
                ChangedFileTreeEntry::File(file) => (file.entry.repo_path, None),
            })
            .collect()
    }

    pub(crate) fn focus_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_row(cx).is_none() {
            self.select_row(1, cx);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn select_row(&mut self, step: isize, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let selected = rows.iter().position(|(path, _)| self.selected_path.as_ref() == Some(path));
        if let Some(ix) = stepped_row(selected, step, rows.len()) {
            self.selected_path = Some(rows[ix].0.clone());
            self.files_scroll_handle.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn select_next(&mut self, _: &menu::SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.select_row(1, cx);
    }

    fn select_previous(&mut self, _: &menu::SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.select_row(-1, cx);
    }

    fn selected_row(&self, cx: &App) -> Option<(RepoPath, Option<bool>)> {
        self.rows(cx).into_iter().find(|(path, _)| self.selected_path.as_ref() == Some(path))
    }

    fn set_selected_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if let Some((path, Some(_))) = self.selected_row(cx) {
            self.expanded_dirs.insert(path, expanded);
            cx.notify();
        }
    }

    fn expand_selected(&mut self, _: &menu::SelectChild, _: &mut Window, cx: &mut Context<Self>) {
        self.set_selected_expanded(true, cx);
    }

    fn collapse_selected(&mut self, _: &menu::SelectParent, _: &mut Window, cx: &mut Context<Self>) {
        self.set_selected_expanded(false, cx);
    }

    fn confirm(&mut self, _: &menu::Confirm, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected_row(cx) {
            Some((_, Some(expanded))) => self.set_selected_expanded(!expanded, cx),
            Some((path, None)) => cx.emit(CommitDetailsEvent::OpenFullFile(path)),
            None => {}
        }
    }

    pub(crate) fn set_grouping(&self, grouping: FileGrouping, cx: &mut Context<Self>) {
        grouping.set(cx);
        self.files_scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// Expands or collapses every folder and module of the changed files.
    fn set_all_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        self.expanded_dirs.clear();
        if !expanded {
            let entries = self.tree_entries(FileGrouping::get(cx));
            self.expanded_dirs = directory_paths(&entries).map(|path| (path.clone(), false)).collect();
        }
        self.files_scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn flat_entries(&self) -> Vec<ChangedFileEntry> {
        let mut files = self.files.clone().unwrap_or_default();
        files.sort_by_key(|file| file.commit_status);
        files
    }

    fn tree_entries(&self, grouping: FileGrouping) -> Vec<ChangedFileTreeEntry> {
        let no_modules = Modules::new();
        let modules = self.modules.as_ref().filter(|_| grouping == FileGrouping::Module).unwrap_or(&no_modules);
        build_changed_file_tree_entries(self.files.clone().unwrap_or_default(), modules, &self.expanded_dirs)
    }

    fn deploy_file_context_menu(
        &mut self,
        position: Point<Pixels>,
        repo_path: RepoPath,
        window: &mut Window,
        cx: &mut Context<CommitDetailsPanel>,
    ) {
        let panel = cx.weak_entity();
        let context_menu = ContextMenu::build(window, cx, move |menu, _, _| {
            menu.entry("Open Full File Diff", Some(Box::new(menu::Confirm)), {
                let panel = panel.clone();
                let repo_path = repo_path.clone();
                move |_, cx| {
                    panel.update(cx, |_, cx| cx.emit(CommitDetailsEvent::OpenFullFile(repo_path.clone()))).ok();
                }
            })
            .entry("Open Revision", None, {
                let panel = panel.clone();
                let repo_path = repo_path.clone();
                move |_, cx| {
                    panel.update(cx, |_, cx| cx.emit(CommitDetailsEvent::OpenRevision(repo_path.clone()))).ok();
                }
            })
            .entry("Open File in Project", None, move |_, cx| {
                panel.update(cx, |_, cx| cx.emit(CommitDetailsEvent::OpenFileInProject(repo_path.clone()))).ok();
            })
        });
        self.show_context_menu(context_menu, position, window, cx);
    }

    /// A label of the shown commits: a click copies a branch's name, the menu that of a tag too.
    fn render_ref_label(&self, label: &RefLabel, id: SharedString, cx: &Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        let copy = move |name: &SharedString, cx: &mut App| {
            this.update(cx, |_, cx| cx.emit(CommitDetailsEvent::CopyRefName(name.clone()))).ok();
        };
        let on_click = label.is_branch().then(|| {
            let (copy, name) = (copy.clone(), label.name().clone());
            Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| copy(&name, cx)) as ClickHandler
        });
        let this = cx.weak_entity();
        let clicked = label.clone();
        let deploy_menu = move |position, window: &mut Window, cx: &mut App| {
            let Some(title) = clicked.copy_title() else { return };
            let (copy, name) = (copy.clone(), clicked.name().clone());
            let context_menu = ContextMenu::build(window, cx, move |menu, _, _| {
                menu.header(name.clone()).entry(title, None, move |_, cx| copy(&name, cx))
            });
            this.update(cx, |this, cx| this.show_context_menu(context_menu, position, window, cx)).ok();
        };
        render_ref_label(label, id, deploy_menu, on_click, cx)
    }

    fn show_context_menu(
        &mut self,
        context_menu: Entity<ContextMenu>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&context_menu.focus_handle(cx), cx);
        let subscription = cx.subscribe(&context_menu, |this: &mut CommitDetailsPanel, _, _: &DismissEvent, cx| {
            this.context_menu.take();
            cx.notify();
        });
        self.context_menu = Some((context_menu, position, subscription));
        cx.notify();
    }

    fn set_message(&mut self, message: SharedString, cx: &mut Context<Self>) {
        let languages = self.languages.clone();
        self.message = Some(cx.new(|cx| Markdown::new(message, languages, None, cx)));
        self.message_scroll_handle = ScrollHandle::new();
        self._message_task = None;
        self.apply_search_highlight(cx);
        cx.notify();
    }

    fn apply_search_highlight(&self, cx: &mut Context<Self>) {
        let Some(message) = self.message.as_ref() else {
            return;
        };
        let highlight = self.search_highlight.clone();
        message.update(cx, |message, cx| {
            let ranges = highlight
                .map(|(query, case_sensitive)| git_graph::search_match_ranges(message.source(), &query, case_sensitive))
                .unwrap_or_default();
            if ranges.is_empty() {
                message.clear_search_highlights(cx);
            } else {
                message.set_search_highlights(ranges, None, cx);
            }
        });
    }

    fn render_header(&self, sha: Oid, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = self.repository.upgrade().map(|repository| {
            repository.update(cx, |repository, cx| repository.fetch_commit_data(sha, false, cx).clone())
        });
        let (author_name, author_email, commit_timestamp) = match &data {
            Some(CommitDataState::Loaded(data)) => {
                (data.author_name.clone(), data.author_email.clone(), Some(data.commit_timestamp))
            }
            _ => ("Loading…".into(), "".into(), None),
        };
        let date_string = commit_timestamp.map(format_timestamp).unwrap_or_default();
        let full_sha: SharedString = sha.to_string().into();
        let short_sha: SharedString = full_sha.chars().take(7).collect::<String>().into();
        v_flex()
            .relative()
            .w_full()
            .p_2()
            .gap_2()
            .child(
                div().absolute().top_2().left_2().child(
                    Disclosure::new("toggle-commit-metadata", !self.metadata_collapsed)
                        .tooltip({
                            let label =
                                if self.metadata_collapsed { "Show Commit Details" } else { "Hide Commit Details" };
                            move |_window, cx: &mut App| Tooltip::simple(label, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.metadata_collapsed = !this.metadata_collapsed;
                            cx.notify();
                        })),
                ),
            )
            .map(|this| {
                if self.metadata_collapsed {
                    return this.child(
                        h_flex()
                            .w_full()
                            .px_6()
                            .gap_1()
                            .overflow_hidden()
                            .child(Label::new(author_name).size(LabelSize::Small).truncate())
                            .child(Label::new(short_sha).size(LabelSize::Small).color(Color::Muted)),
                    );
                }
                this.child(
                    v_flex()
                        .pl_6()
                        .w_full()
                        .child(Label::new(author_name))
                        .child(Label::new(date_string).color(Color::Muted).size(LabelSize::Small)),
                )
                .children(self.render_refs(cx))
                .child(
                    v_flex()
                        .ml_neg_1()
                        .gap_1p5()
                        .when(!author_email.is_empty(), |this| {
                            this.child(render_copy_button(
                                "author-email-copy",
                                author_email.clone(),
                                IconName::Envelope,
                                "Copy Email",
                                "Email Copied!",
                                window,
                                cx,
                            ))
                        })
                        .child(render_copy_button(
                            "sha-copy",
                            full_sha,
                            IconName::Hash,
                            "Copy Commit SHA",
                            "Commit SHA Copied!",
                            window,
                            cx,
                        )),
                )
            })
    }

    /// The refs at the commit, then the other branches it is on, as tags.
    fn render_refs(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let repository = self.repository.upgrade()?;
        let branches = self.branches.as_deref().unwrap_or_default();
        let labels = RefContext::new(repository.read(cx), None).commit_labels(&self.ref_names, branches);
        if labels.is_empty() {
            // Only once loaded: until then it isn't known.
            return self
                .branches
                .is_some()
                .then(|| Label::new("In no branch").size(LabelSize::Small).color(Color::Muted).into_any_element());
        }
        let shown = if self.shows_all_refs { labels.len() } else { labels.len().min(MAX_REF_LABELS) };
        let toggle = (labels.len() > MAX_REF_LABELS).then(|| {
            let hidden = labels.len() - shown;
            let label = if hidden > 0 { format!("Show {hidden} more") } else { "Show less".to_string() };
            Button::new("toggle-all-refs", label).label_size(LabelSize::Small).color(Color::Accent).on_click(
                cx.listener(|this, _, _, cx| {
                    this.shows_all_refs = !this.shows_all_refs;
                    cx.notify();
                }),
            )
        });
        let tags = labels[..shown]
            .iter()
            .map(|label| self.render_ref_label(label, format!("commit-details-ref-{}", label.name()).into(), cx));
        Some(h_flex().w_full().gap_1().flex_wrap().children(tags).children(toggle).into_any_element())
    }

    /// The number of commits, then both ends with their branches and tags, newer first as in the log.
    fn render_range_header(&self, sha: Oid, range: &CommitRange, cx: &Context<Self>) -> impl IntoElement {
        let ref_context = self.repository.upgrade().map(|repository| RefContext::new(repository.read(cx), None));
        let end = |title: &'static str, sha: Oid, refs: &RangeEndRefs| {
            h_flex()
                .w_full()
                .gap_1p5()
                .flex_wrap()
                .child(div().w(gpui::rems(2.)).child(Label::new(title).size(LabelSize::Small).color(Color::Muted)))
                .child(Label::new(sha.display_short()).size(LabelSize::Small))
                .children(ref_context.iter().flat_map(|context| context.labels(&refs.names)).map(|label| {
                    self.render_ref_label(&label, format!("range-{title}-ref-{}", label.name()).into(), cx)
                }))
                // No ref of its own: the closest branch, muted as it only locates the commit.
                .children(refs.names.is_empty().then(|| refs.nearest.clone()).flatten().map(|nearest| {
                    Chip::new(nearest)
                        .label_size(LabelSize::Small)
                        .label_color(Color::Muted)
                        .truncate()
                        .icon(IconName::GitBranch, Color::Muted)
                }))
        };
        v_flex()
            .w_full()
            .p_2()
            .gap_1()
            .child(h_flex().w_full().justify_center().child(Label::new(range.summary())))
            .child(end("to", sha, &range.newer_refs))
            .child(end("from", range.older, &range.older_refs))
    }

    /// The commits a range sums up, in place of a message; a click goes to that commit.
    fn render_range_commits(&self, range: &CommitRange, cx: &Context<Self>) -> impl IntoElement {
        let commits = range.commits.clone();
        let repository = self.repository.clone();
        let panel = cx.weak_entity();
        uniform_list("range-commits", commits.len(), move |visible, _window, cx| {
            visible
                .map(|ix| {
                    let sha = commits[ix];
                    let data = repository
                        .update(cx, |repository, cx| repository.fetch_commit_data(sha, false, cx).clone())
                        .ok();
                    let subject = match data {
                        Some(CommitDataState::Loaded(data)) => data.subject.clone(),
                        _ => "Loading…".into(),
                    };
                    let panel = panel.clone();
                    h_flex()
                        .id(ix)
                        .w_full()
                        .h(LIST_ITEM_HEIGHT)
                        .px_2()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|style| style.bg(cx.theme().colors().element_hover))
                        .child(Label::new(sha.display_short()).size(LabelSize::Small).color(Color::Muted))
                        .child(div().flex_1().min_w_0().child(Label::new(subject).size(LabelSize::Small).truncate()))
                        .on_click(move |_, _, cx| {
                            panel.update(cx, |_, cx| cx.emit(CommitDetailsEvent::SelectCommit(sha))).ok();
                        })
                })
                .collect()
        })
        .w_full()
        .h(gpui::rems(LIST_ITEM_HEIGHT.0 * range.commits.len().min(MAX_RANGE_COMMIT_ROWS) as f32))
        .track_scroll(&self.range_scroll_handle)
    }

    fn render_message(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(message) = self.message.as_ref() else {
            return gpui::Empty.into_any_element();
        };

        let message_style = commit_message_style(editor::hover_markdown_style(window, cx));
        let line_height = message_style.base_text_style.line_height_in_pixels(window.rem_size());
        let collapsed = self.message_collapsed;

        div()
            // Grid instead of flexbox: inside this side panel taffy can't compute
            // a concrete width for flex children, which breaks text reflow.
            .w_full()
            .py_2()
            .pl_2()
            .grid()
            .grid_cols(1)
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        Disclosure::new("toggle-commit-message", !collapsed)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.message_collapsed = !this.message_collapsed;
                                cx.notify();
                            }))
                            .tooltip({
                                let label = if collapsed { "Show Commit Message" } else { "Hide Commit Message" };
                                move |_window, cx: &mut App| Tooltip::simple(label, cx)
                            }),
                    )
                    .child(Label::new("Message").size(LabelSize::Small).color(Color::Muted)),
            )
            .when(!collapsed, |this| {
                this.child(
                    div()
                        .relative()
                        .w_full()
                        .child(
                            div()
                                .id("commit-message")
                                .text_sm()
                                .w_full()
                                .max_h(line_height * 12.)
                                .overflow_y_scroll()
                                .track_scroll(&self.message_scroll_handle)
                                .child(MarkdownElement::new(message.clone(), message_style)),
                        )
                        .vertical_scrollbar_for(&self.message_scroll_handle, window, cx),
                )
            })
            .into_any_element()
    }

    fn render_changed_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let grouping = FileGrouping::get(cx);
        let changed_files_count = self.files.as_ref().map_or(0, Vec::len);
        // Shown once the modules are known, not in another grouping first.
        let is_loaded = self.files.is_some() && (self.modules.is_some() || grouping != FileGrouping::Module);
        let (lines_added, lines_removed) = self.diff_stats;
        let is_tree_view = grouping != FileGrouping::Flat;
        let flat_entries = Rc::new(if is_tree_view { Vec::new() } else { self.flat_entries() });
        let tree_entries: Rc<Vec<ChangedFileTreeEntry>> =
            if is_tree_view && is_loaded { Rc::new(self.tree_entries(grouping)) } else { Rc::default() };
        // Keep a pending reveal until the changed files have loaded.
        if is_loaded
            && mem::take(&mut self.scroll_to_selected)
            && let Some(ix) =
                self.selected_path.as_ref().and_then(|path| row_index(is_tree_view, &flat_entries, &tree_entries, path))
        {
            self.files_scroll_handle.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        let selected_path = self.selected_path.clone();

        let panel = cx.weak_entity();
        let grouping_menu = PopoverMenu::new("changed-files-grouping-menu")
            .menu(move |window, cx| {
                let panel = panel.clone();
                Some(ContextMenu::build(window, cx, move |menu, _, _| {
                    FileGrouping::ALL.into_iter().fold(menu.header("Group Files By"), |menu, option| {
                        let panel = panel.clone();
                        menu.toggleable_entry(
                            option.label(),
                            option == grouping,
                            IconPosition::End,
                            None,
                            move |_, cx| {
                                panel.update(cx, |panel, cx| panel.set_grouping(option, cx)).ok();
                            },
                        )
                    })
                }))
            })
            .trigger_with_tooltip(
                IconButton::new("changed-files-grouping", IconName::ListTree).icon_size(IconSize::Small),
                |_, cx| Tooltip::for_action("Group Files", &ToggleChangedFilesView, cx),
            );

        let folder_buttons = is_tree_view.then(|| {
            let panel = cx.weak_entity();
            ui::expand_collapse_buttons(move |expand, _, cx| {
                panel.update(cx, |panel, cx| panel.set_all_expanded(expand, cx)).ok();
            })
        });

        v_flex()
            .min_w_0()
            .flex_1()
            .min_h(MIN_FILES_HEIGHT)
            .overflow_hidden()
            .child(
                h_flex()
                    .p_2()
                    .pr_3()
                    .pb_1()
                    .gap_1()
                    .w_full()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Label::new(format!(
                                    "{} Changed {}",
                                    changed_files_count,
                                    if changed_files_count == 1 { "File" } else { "Files" }
                                ))
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                            )
                            .child(Divider::vertical())
                            .child(grouping_menu)
                            .children(folder_buttons.into_iter().flatten()),
                    )
                    .child(DiffStat::new("commit-diff-stat", lines_added, lines_removed)),
            )
            .child(
                div()
                    .id("changed-files-container")
                    // "menu" for the arrow keys that expand and collapse.
                    .key_context("ChangedFiles menu")
                    .track_focus(&self.focus_handle)
                    .on_action(cx.listener(Self::select_next))
                    .on_action(cx.listener(Self::select_previous))
                    .on_action(cx.listener(Self::expand_selected))
                    .on_action(cx.listener(Self::collapse_selected))
                    .on_action(cx.listener(Self::confirm))
                    .flex_1()
                    .min_h_0()
                    .child({
                        let entry_count = if is_tree_view { tree_entries.len() } else { flat_entries.len() };
                        let panel = cx.weak_entity();
                        let indent_tree_entries = tree_entries.clone();

                        uniform_list("changed-files-list", entry_count, move |range, _window, cx| {
                            let is_selected = |path: &RepoPath| selected_path.as_ref() == Some(path);
                            range
                                .map(|ix| {
                                    if is_tree_view {
                                        match &tree_entries[ix] {
                                            ChangedFileTreeEntry::Directory(entry) => {
                                                entry.render(ix, is_selected(&entry.path), panel.clone(), cx)
                                            }
                                            ChangedFileTreeEntry::File(entry) => entry.entry.render(
                                                ix,
                                                entry.depth,
                                                None,
                                                is_selected(&entry.entry.repo_path),
                                                panel.clone(),
                                                cx,
                                            ),
                                        }
                                    } else {
                                        let directory_label = (!flat_entries[ix].dir_path.is_empty())
                                            .then(|| flat_entries[ix].dir_path.clone());
                                        flat_entries[ix].render(
                                            ix,
                                            0,
                                            directory_label,
                                            is_selected(&flat_entries[ix].repo_path),
                                            panel.clone(),
                                            cx,
                                        )
                                    }
                                })
                                .collect()
                        })
                        .when(is_tree_view, |list| {
                            list.with_decoration(
                                ui::indent_guides(px(TREE_INDENT), IndentGuideColors::panel(cx))
                                    .with_left_offset(INDENT_GUIDE_LEFT_OFFSET)
                                    .with_compute_indents_fn(cx.entity(), move |_, range, _window, _cx| {
                                        range
                                            .map(|ix| match indent_tree_entries.get(ix) {
                                                Some(ChangedFileTreeEntry::Directory(entry)) => entry.depth,
                                                Some(ChangedFileTreeEntry::File(entry)) => entry.depth,
                                                None => 0,
                                            })
                                            .collect()
                                    }),
                            )
                        })
                        .size_full()
                        .track_scroll(&self.files_scroll_handle)
                    })
                    .vertical_scrollbar_for(&self.files_scroll_handle, window, cx),
            )
    }
}

impl Render for CommitDetailsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(sha) = self.sha else {
            return div().into_any_element();
        };

        v_flex()
            .size_full()
            .on_drag_move(|event: &DragMoveEvent<DraggedDetailsDivider>, _, cx| {
                let height = event.bounds.bottom() - event.event.position.y;
                DetailsHeight::set(Some(clamp_details_height(height, event.bounds.size.height)), cx);
            })
            // IntelliJ's order: the changed files on top, the commit under them.
            .child(self.render_changed_files(window, cx))
            .child(
                div().relative().flex_none().w_full().child(Divider::horizontal()).child(
                    div()
                        .id("commit-details-resize-handle")
                        .absolute()
                        .top(-DIVIDER_HANDLE_HEIGHT / 2.)
                        .left_0()
                        .w_full()
                        .h(DIVIDER_HANDLE_HEIGHT)
                        .cursor_row_resize()
                        .on_click(|event: &ClickEvent, _, cx| {
                            if event.click_count() == 2 {
                                DetailsHeight::set(None, cx);
                            }
                        })
                        .on_drag(DraggedDetailsDivider, |_, _, _, cx| cx.new(|_| gpui::Empty)),
                ),
            )
            .child(
                v_flex()
                    .id("commit-details")
                    .w_full()
                    .map(|this| match DetailsHeight::get(cx) {
                        // Gives way in a shorter tool window than it was dragged in.
                        Some(height) => this.h(height).min_h(MIN_DETAILS_HEIGHT).flex_shrink(1.),
                        // At most half the height, so a short tool window still lists the files.
                        None => this.flex_none().max_h(relative(0.5)),
                    })
                    .overflow_y_scroll()
                    .track_scroll(&self.details_scroll_handle)
                    .map(|this| {
                        match self.range.clone() {
                            Some(range) => this
                                .child(self.render_range_header(sha, &range, cx))
                                .child(Divider::horizontal())
                                .child(self.render_range_commits(&range, cx)),
                            None => this
                                // Before the message, however long, to be seen in a short tool window.
                                .child(self.render_header(sha, window, cx))
                                .child(Divider::horizontal())
                                .child(self.render_message(window, cx)),
                        }
                    }),
            )
            .children(self.context_menu.as_ref().map(|(menu, position, _)| {
                deferred(anchored().position(*position).anchor(Anchor::TopLeft).child(menu.clone())).with_priority(1)
            }))
            .into_any_element()
    }
}

struct CopiedState {
    copied_at: Option<Instant>,
}

impl CopiedState {
    const fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { copied_at: None }
    }

    fn is_copied(&self) -> bool {
        self.copied_at.is_some_and(|copied_at| copied_at.elapsed() < COPIED_STATE_DURATION)
    }

    fn mark_copied(&mut self) {
        self.copied_at = Some(Instant::now());
    }
}

fn render_copy_button(
    id: &'static str,
    text: SharedString,
    icon: IconName,
    tooltip_label: &'static str,
    copied_label: &'static str,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let copied_state: Entity<CopiedState> = window.use_keyed_state(id, cx, CopiedState::new);
    let is_copied = copied_state.read(cx).is_copied();
    let (icon, icon_color, tooltip_label) =
        if is_copied { (IconName::Check, Color::Success, copied_label) } else { (icon, Color::Muted, tooltip_label) };

    Button::new(id, text.clone())
        .start_icon(Icon::new(icon).size(IconSize::Small).color(icon_color))
        .label_size(LabelSize::Small)
        .truncate(true)
        .color(Color::Muted)
        .tooltip({
            let text = text.clone();
            move |_, cx| Tooltip::with_meta(tooltip_label, None, text.clone(), cx)
        })
        .on_click(move |_, _, cx| {
            copied_state.update(cx, |state, _cx| state.mark_copied());
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            let state_id = copied_state.entity_id();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(COPIED_STATE_DURATION).await;
                cx.update(|cx| cx.notify(state_id))
            })
            .detach();
        })
}

pub(crate) type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A ref label with a tooltip of the refs it stands for.
pub(crate) fn render_ref_label(
    label: &RefLabel,
    id: SharedString,
    on_secondary_click: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    on_click: Option<ClickHandler>,
    cx: &App,
) -> AnyElement {
    let tooltip = label.tooltip(on_click.is_some());
    div()
        .id(id)
        .min_w_0()
        .overflow_hidden()
        .child(label.render(cx))
        .when(label.copy_title().is_some(), |this| {
            this.on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                on_secondary_click(event.position, window, cx);
            })
        })
        .when_some(on_click, |this, on_click| this.cursor_pointer().on_click(on_click))
        .tooltip(move |_window, cx| Tooltip::simple(tooltip.clone(), cx))
        .into_any_element()
}

/// Commit bodies are hard-wrapped, so single newlines must stay line breaks.
fn commit_message_style(base: MarkdownStyle) -> MarkdownStyle {
    MarkdownStyle { soft_break_as_hard_break: true, ..base }
}

fn compute_diff_stats(diff: &CommitDiff) -> (usize, usize) {
    diff.files.iter().fold((0, 0), |(added, removed), file| {
        let old_text = file.old_text.as_deref().unwrap_or("");
        let new_text = file.new_text.as_deref().unwrap_or("");
        let hunks = line_diff(old_text, new_text);
        hunks.iter().fold((added, removed), |(a, r), (old_range, new_range)| {
            (a + (new_range.end - new_range.start) as usize, r + (old_range.end - old_range.start) as usize)
        })
    })
}

#[derive(Clone, Debug, PartialEq)]
struct ChangedFileEntry {
    status: FileStatus,
    commit_status: CommitFileStatus,
    file_name: SharedString,
    dir_path: SharedString,
    repo_path: RepoPath,
}

impl ChangedFile for ChangedFileEntry {
    fn repo_path(&self) -> &RepoPath {
        &self.repo_path
    }
}

/// A row for each file, one for all the parts of a file that is there more than once.
fn changed_file_entries(files: &[CommitFile]) -> Vec<ChangedFileEntry> {
    files
        .chunk_by(|a, b| a.path == b.path)
        .map(|parts| ChangedFileEntry::from_parts(&parts[0], &parts[parts.len() - 1]))
        .collect()
}

impl ChangedFileEntry {
    /// From the first to the last part of a file's changes, usually the same one.
    fn from_parts(first: &CommitFile, last: &CommitFile) -> Self {
        let file = last;
        let file_name: SharedString = file.path.file_name().map(|n| n.to_string()).unwrap_or_default().into();
        let dir_path: SharedString = file.path.parent().map(|p| p.as_unix_str().to_string()).unwrap_or_default().into();

        let (status_code, commit_status) = match (&first.old_text, &last.new_text) {
            (None, Some(_)) => (StatusCode::Added, CommitFileStatus::Added),
            (Some(_), None) => (StatusCode::Deleted, CommitFileStatus::Deleted),
            _ => (StatusCode::Modified, CommitFileStatus::Modified),
        };

        let status =
            FileStatus::Tracked(TrackedStatus { index_status: status_code, worktree_status: StatusCode::Unmodified });

        Self { status, commit_status, file_name, dir_path, repo_path: file.path.clone() }
    }

    fn render(
        &self,
        ix: usize,
        depth: usize,
        directory_label: Option<SharedString>,
        is_selected: bool,
        panel: WeakEntity<CommitDetailsPanel>,
        cx: &App,
    ) -> AnyElement {
        let file_name = self.file_name.clone();
        let repo_path = self.repo_path.clone();

        let content = [
            git_status_icon(self.status).into_any_element(),
            Label::new(file_name).single_line().truncate().into_any_element(),
        ]
        .into_iter()
        .chain(directory_label.map(|directory_label| {
            Label::new(directory_label).single_line().color(Color::Muted).truncate_start().into_any_element()
        }));

        changed_file_row(("changed-file", ix), depth, is_selected, content, cx)
            .on_click({
                let panel = panel.clone();
                let repo_path = repo_path.clone();
                move |click, _, cx| {
                    let event = match click.click_count() {
                        1 => CommitDetailsEvent::OpenFile(repo_path.clone()),
                        2 => CommitDetailsEvent::OpenFullFile(repo_path.clone()),
                        _ => return,
                    };
                    panel
                        .update(cx, |panel, cx| {
                            panel.selected_path = Some(repo_path.clone());
                            cx.emit(event);
                            cx.notify();
                        })
                        .ok();
                }
            })
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                panel
                    .update(cx, |panel, cx| {
                        panel.deploy_file_context_menu(event.position, repo_path.clone(), window, cx);
                    })
                    .ok();
            })
            .into_any_element()
    }
}

#[derive(Debug, PartialEq)]
enum ChangedFileTreeEntry {
    Directory(ChangedFileDirectoryEntry),
    File(ChangedFileTreeStatusEntry),
}

#[derive(Debug, PartialEq)]
struct ChangedFileTreeStatusEntry {
    entry: ChangedFileEntry,
    depth: usize,
}

#[derive(Debug, PartialEq)]
struct ChangedFileDirectoryEntry {
    path: RepoPath,
    name: SharedString,
    depth: usize,
    expanded: bool,
    file_count: usize,
    is_module: bool,
}

impl ChangedFileDirectoryEntry {
    fn render(&self, ix: usize, is_selected: bool, panel: WeakEntity<CommitDetailsPanel>, cx: &App) -> AnyElement {
        let path = self.path.clone();
        let expanded = self.expanded;
        let folder_icon = FileIcons::get_folder_icon(expanded, path.as_std_path(), cx)
            .map(|icon| Icon::from_path(icon).size(IconSize::Small).color(Color::Muted))
            .unwrap_or_else(|| {
                let icon = if expanded { IconName::FolderOpen } else { IconName::Folder };
                Icon::new(icon).size(IconSize::Small).color(Color::Muted)
            });

        let name = Label::new(self.name.clone()).single_line();
        // The end of a module's name tells it from the others.
        let name = if self.is_module { name.truncate_start() } else { name.color(Color::Muted).truncate() };
        let content = [
            folder_icon.into_any_element(),
            div().min_w_0().child(name).into_any_element(),
            div()
                .flex_none()
                .child(Label::new(file_count_label(self.file_count)).size(LabelSize::Small).color(Color::Muted))
                .into_any_element(),
        ];
        changed_file_row(("changed-file-dir", ix), self.depth, is_selected, content, cx)
            .tooltip({
                let name = self.name.clone();
                move |_, cx| Tooltip::with_meta("Toggle Folder", None, name.clone(), cx)
            })
            .on_click(move |_, _, cx| {
                panel
                    .update(cx, |panel, cx| {
                        panel.expanded_dirs.insert(path.clone(), !expanded);
                        panel.selected_path = Some(path.clone());
                        cx.notify();
                    })
                    .ok();
            })
            .into_any_element()
    }
}

/// A changed files row laid out like the git panel's (height, padding, tree
/// indent, icon gap), so the two lists read the same.
pub(crate) fn changed_file_row(
    id: impl Into<ElementId>,
    depth: usize,
    selected: bool,
    content: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    let colors = cx.theme().colors();
    h_flex()
        .id(id)
        .h(LIST_ITEM_HEIGHT)
        .w_full()
        .min_w_0()
        .pl_2p5()
        .pr_1()
        .border_l_1()
        .cursor_pointer()
        .child(h_flex().min_w_0().flex_1().gap_1().pl(changed_file_row_indent(depth)).children(content))
        .when(selected, |this| this.bg(colors.ghost_element_selected))
        .hover(|style| style.bg(colors.ghost_element_hover))
        .active(|style| style.bg(colors.ghost_element_active))
}

fn changed_file_row_indent(depth: usize) -> Pixels {
    px(depth as f32 * TREE_INDENT)
}

/// Folders containing `path`, outermost first.
fn ancestor_dirs(path: &RepoPath) -> Vec<RepoPath> {
    let mut dirs = Vec::new();
    let mut dir = path.parent();
    while let Some(parent) = dir.filter(|parent| !parent.is_empty()) {
        dirs.push(RepoPath::from_rel_path(parent));
        dir = parent.parent();
    }
    dirs.reverse();
    dirs
}

/// The row `step` away from the selected one, or the first or last without any.
fn stepped_row(selected: Option<usize>, step: isize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match selected {
        Some(ix) => ix.saturating_add_signed(step).min(last),
        None if step < 0 => last,
        None => 0,
    })
}

fn directory_paths(entries: &[ChangedFileTreeEntry]) -> impl Iterator<Item = &RepoPath> {
    entries.iter().filter_map(|entry| match entry {
        ChangedFileTreeEntry::Directory(directory) => Some(&directory.path),
        ChangedFileTreeEntry::File(_) => None,
    })
}

/// Row of `path` in the changed files list for the current view mode.
fn row_index(
    is_tree_view: bool,
    flat_entries: &[ChangedFileEntry],
    tree_entries: &[ChangedFileTreeEntry],
    path: &RepoPath,
) -> Option<usize> {
    if is_tree_view {
        tree_entries
            .iter()
            .position(|entry| matches!(entry, ChangedFileTreeEntry::File(file) if &file.entry.repo_path == path))
    } else {
        flat_entries.iter().position(|entry| &entry.repo_path == path)
    }
}

/// The rows of the files grouped by folder, or by module first where `modules` has any.
fn build_changed_file_tree_entries(
    files: Vec<ChangedFileEntry>,
    modules: &Modules,
    expanded_dirs: &FxHashMap<RepoPath, bool>,
) -> Vec<ChangedFileTreeEntry> {
    let (groups, files) = group_files(files, modules);
    flatten_changed_files(groups, files, 0, expanded_dirs)
}

fn flatten_changed_files(
    groups: Vec<FileGroup<ChangedFileEntry>>,
    files: Vec<ChangedFileEntry>,
    depth: usize,
    expanded_dirs: &FxHashMap<RepoPath, bool>,
) -> Vec<ChangedFileTreeEntry> {
    let mut entries = Vec::new();
    for group in groups {
        let expanded = *expanded_dirs.get(&group.path).unwrap_or(&true);
        let file_count = group.file_count();
        entries.push(ChangedFileTreeEntry::Directory(ChangedFileDirectoryEntry {
            path: group.path,
            name: group.name,
            depth,
            expanded,
            file_count,
            is_module: group.is_module,
        }));
        if expanded {
            entries.extend(flatten_changed_files(group.groups, group.files, depth + 1, expanded_dirs));
        }
    }
    entries
        .extend(files.into_iter().map(|entry| ChangedFileTreeEntry::File(ChangedFileTreeStatusEntry { entry, depth })));
    entries
}

#[cfg(test)]
mod tests {

    use super::ChangedFileEntry;
    use super::ChangedFileTreeEntry;
    use super::CommitDiff;
    use super::CommitFile;
    use super::CommitFileStatus;
    use super::FileStatus;
    use super::FxHashMap;
    use super::MIN_DETAILS_HEIGHT;
    use super::MIN_FILES_HEIGHT;
    use super::MarkdownStyle;
    use super::Modules;
    use super::RepoPath;
    use super::StatusCode;
    use super::TREE_INDENT;
    use super::TrackedStatus;
    use super::ancestor_dirs;
    use super::build_changed_file_tree_entries;
    use super::changed_file_row_indent;
    use super::clamp_details_height;
    use super::commit_message_style;
    use super::compute_diff_stats;
    use super::directory_paths;
    use super::parse_details_height;
    use super::px;
    use super::row_index;
    use super::stepped_row;

    fn commit_file(path: &str, old_text: Option<&str>, new_text: Option<&str>) -> CommitFile {
        CommitFile {
            path: RepoPath::new(path).unwrap(),
            old_text: old_text.map(str::to_string),
            new_text: new_text.map(str::to_string),
            is_binary: false,
            versions: None,
        }
    }

    fn entry(path: &str) -> ChangedFileEntry {
        entry_of(&commit_file(path, Some("a"), Some("b")))
    }

    fn entry_of(file: &CommitFile) -> ChangedFileEntry {
        ChangedFileEntry::from_parts(file, file)
    }

    fn describe(entries: &[ChangedFileTreeEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| match entry {
                ChangedFileTreeEntry::Directory(dir) => {
                    format!("{}dir {} {}", "  ".repeat(dir.depth), dir.name, dir.file_count)
                }
                ChangedFileTreeEntry::File(file) => {
                    format!("{}file {}", "  ".repeat(file.depth), file.entry.file_name)
                }
            })
            .collect()
    }

    #[test]
    fn test_commit_range_label_and_summary() {
        let older: git::Oid = "1111111111111111111111111111111111111111".parse().unwrap();
        let newer = "2222222222222222222222222222222222222222";
        let mut range = super::CommitRange::unloaded(older);
        assert_eq!(range.label(newer), "1111111..2222222");
        assert_eq!(range.revision(newer), format!("{older}^..{newer}"));
        assert_eq!(range.summary(), "Loading…");
        assert_eq!((range.older_refs.names.len(), range.newer_refs.names.len()), (0, 0));

        range.commits = vec![older].into();
        assert_eq!(range.summary(), "1 commit");
        range.commits = vec![older; 3].into();
        assert_eq!(range.summary(), "3 commits");

        range.is_compare = true;
        assert_eq!(range.label(newer), "1111111 ↔ 2222222");
        assert_eq!(range.revision(newer), format!("{older}..{newer}"));
        assert_eq!(range.summary(), "Comparing 2 commits");

        let picked = super::CommitRange { is_compare: false, has_gaps: true, ..range };
        assert_eq!(picked.label(newer), "1111111 … 2222222");
        assert_eq!(picked.summary(), "3 commits");
    }

    #[test]
    fn test_commit_range_set_loaded_and_is_same() {
        let [a, b, c] = ["1", "2", "3"].map(|digit| digit.repeat(40).parse::<git::Oid>().unwrap());
        let loaded = |commits: &[git::Oid], has_gaps| {
            let mut range = super::CommitRange::unloaded(a);
            range.set_loaded(&super::CommitRangeDiff {
                commits: commits.to_vec(),
                is_compare: false,
                has_gaps,
                diff: CommitDiff { files: Vec::new(), is_shallow_boundary: false },
            });
            range
        };
        let whole = loaded(&[c, b, a], false);
        assert_eq!((&*whole.commits, whole.has_gaps), (&[c, b, a][..], false));
        // However it was selected.
        assert!(whole.is_same(&super::CommitRange { picked: vec![c, b, a].into(), ..whole.clone() }));
        assert!(!whole.is_same(&loaded(&[c, a], true)));
        assert!(!loaded(&[c, b, a], true).is_same(&loaded(&[c, a], true)));
    }

    #[test]
    fn test_changed_file_entries_have_one_row_for_a_file_in_parts() {
        let files = [
            commit_file("a.rs", None, Some("1")),
            commit_file("a.rs", Some("2"), Some("3")),
            commit_file("b.rs", Some("1"), Some("2")),
            commit_file("b.rs", Some("3"), None),
            commit_file("c.rs", Some("1"), Some("2")),
        ];
        let entries = super::changed_file_entries(&files);
        let rows: Vec<_> = entries.iter().map(|entry| (&*entry.file_name, entry.commit_status)).collect();
        assert_eq!(
            rows,
            [
                ("a.rs", CommitFileStatus::Added),
                ("b.rs", CommitFileStatus::Deleted),
                ("c.rs", CommitFileStatus::Modified),
            ]
        );
    }

    #[test]
    fn test_clamp_details_height() {
        assert_eq!(clamp_details_height(px(200.), px(600.)), px(200.));
        assert_eq!(clamp_details_height(px(590.), px(600.)), px(600.) - MIN_FILES_HEIGHT);
        assert_eq!(clamp_details_height(px(5.), px(600.)), MIN_DETAILS_HEIGHT);
        // Too short for both: the commit keeps its minimum.
        assert_eq!(clamp_details_height(px(200.), px(100.)), MIN_DETAILS_HEIGHT);
    }

    #[test]
    fn test_parse_details_height() {
        assert_eq!(parse_details_height("212.5\n"), Some(px(212.5)));
        // Empty after a reset to the default.
        assert_eq!(parse_details_height(""), None);
        assert_eq!(parse_details_height("-3"), None);
        assert_eq!(parse_details_height("NaN"), None);
    }

    #[test]
    fn test_ancestor_dirs() {
        let dirs = ancestor_dirs(&RepoPath::new("crates/git_ui/src/lib.rs").unwrap());
        let expected: Vec<RepoPath> =
            ["crates", "crates/git_ui", "crates/git_ui/src"].iter().map(|dir| RepoPath::new(dir).unwrap()).collect();
        assert_eq!(dirs, expected);
        assert!(ancestor_dirs(&RepoPath::new("README.md").unwrap()).is_empty());
    }

    #[test]
    fn test_row_index() {
        let files = vec![entry("b.rs"), entry("src/a.rs")];
        let path = RepoPath::new("src/a.rs").unwrap();
        assert_eq!(row_index(false, &files, &[], &path), Some(1));

        let tree = build_changed_file_tree_entries(files.clone(), &Modules::new(), &FxHashMap::default());
        assert_eq!(describe(&tree), ["dir src 1", "  file a.rs", "file b.rs"]);
        assert_eq!(row_index(true, &files, &tree, &path), Some(1));
        assert_eq!(row_index(true, &files, &tree, &RepoPath::new("missing.rs").unwrap()), None);
    }

    #[test]
    fn test_changed_file_entry_from_commit_file() {
        let added = entry_of(&commit_file("src/new.rs", None, Some("x")));
        assert_eq!(added.file_name.as_ref(), "new.rs");
        assert_eq!(added.dir_path.as_ref(), "src");
        assert_eq!(added.commit_status, CommitFileStatus::Added);
        assert_eq!(
            added.status,
            FileStatus::Tracked(TrackedStatus {
                index_status: StatusCode::Added,
                worktree_status: StatusCode::Unmodified
            })
        );

        let deleted = entry_of(&commit_file("old.rs", Some("x"), None));
        assert_eq!(deleted.dir_path.as_ref(), "");
        assert_eq!(deleted.commit_status, CommitFileStatus::Deleted);

        let modified = entry_of(&commit_file("a/b/c.rs", Some("x"), Some("y")));
        assert_eq!(modified.dir_path.as_ref(), "a/b");
        assert_eq!(modified.commit_status, CommitFileStatus::Modified);
    }

    #[test]
    fn test_build_changed_file_tree_entries() {
        let files = vec![entry("src/b.rs"), entry("README.md"), entry("src/a.rs"), entry("crates/ui/src/lib.rs")];

        let tree = build_changed_file_tree_entries(files.clone(), &Modules::new(), &FxHashMap::default());
        assert_eq!(
            describe(&tree),
            ["dir crates/ui/src 1", "  file lib.rs", "dir src 2", "  file a.rs", "  file b.rs", "file README.md"]
        );

        let mut collapsed = FxHashMap::default();
        collapsed.insert(RepoPath::new("src").unwrap(), false);
        let tree = build_changed_file_tree_entries(files, &Modules::new(), &collapsed);
        assert_eq!(describe(&tree), ["dir crates/ui/src 1", "  file lib.rs", "dir src 2", "file README.md"]);
    }

    #[test]
    fn test_stepped_row() {
        assert_eq!(stepped_row(Some(1), 1, 3), Some(2));
        assert_eq!(stepped_row(Some(2), 1, 3), Some(2));
        assert_eq!(stepped_row(Some(0), -1, 3), Some(0));
        assert_eq!(stepped_row(None, 1, 3), Some(0));
        assert_eq!(stepped_row(None, -1, 3), Some(2));
        assert_eq!(stepped_row(None, 1, 0), None);
    }

    #[test]
    fn test_collapsing_every_directory_leaves_the_outermost() {
        let files = vec![entry("src/a/b.rs"), entry("src/c.rs"), entry("docs/d.md"), entry("README.md")];
        let expanded = build_changed_file_tree_entries(files.clone(), &Modules::new(), &FxHashMap::default());
        let collapsed: FxHashMap<RepoPath, bool> =
            directory_paths(&expanded).map(|path| (path.clone(), false)).collect();
        assert_eq!(collapsed.len(), 3);

        let entries = build_changed_file_tree_entries(files, &Modules::new(), &collapsed);
        let paths: Vec<&str> = directory_paths(&entries).map(|path| path.as_unix_str()).collect();
        assert_eq!(paths, ["docs", "src"]);
        assert_eq!(entries.len(), 3);
    }

    #[test]
    fn test_compute_diff_stats() {
        let diff = CommitDiff {
            files: vec![
                commit_file("a.rs", Some("one\ntwo\n"), Some("one\nTWO\nthree\n")),
                commit_file("b.rs", None, Some("new\n")),
                commit_file("c.rs", Some("gone\n"), None),
            ],
            is_shallow_boundary: false,
        };
        assert_eq!(compute_diff_stats(&diff), (3, 2));
    }

    #[test]
    fn test_changed_files_by_module() {
        let files = vec![
            entry("backend/pay/src/main/java/app/A.java"),
            entry("backend/pay/src/main/java/app/B.java"),
            entry("backend/pay/build.gradle"),
            entry("web/index.ts"),
        ];
        let modules = Modules::from([
            (String::new(), "shop".into()),
            ("backend/pay".to_string(), "shop.pay".into()),
            ("backend/pay/src/main".to_string(), "shop.pay.main".into()),
        ]);
        let tree = build_changed_file_tree_entries(files.clone(), &modules, &FxHashMap::default());
        assert_eq!(
            describe(&tree),
            [
                "dir shop 1",
                "  dir web 1",
                "    file index.ts",
                "dir shop.pay 1",
                "  file build.gradle",
                "dir shop.pay.main 2",
                "  dir java/app 2",
                "    file A.java",
                "    file B.java",
            ]
        );

        let collapsed = ["", "backend/pay/src/main/java/app"].map(|dir| (RepoPath::new(dir).unwrap(), false));
        let tree = build_changed_file_tree_entries(files, &modules, &collapsed.into_iter().collect());
        assert_eq!(
            describe(&tree),
            ["dir shop 1", "dir shop.pay 1", "  file build.gradle", "dir shop.pay.main 2", "  dir java/app 2"]
        );
    }

    #[test]
    fn test_changed_file_row_indent() {
        assert_eq!(changed_file_row_indent(0), px(0.));
        assert_eq!(changed_file_row_indent(2), px(2. * TREE_INDENT));
    }

    #[test]
    fn test_commit_message_style_keeps_line_breaks() {
        assert!(commit_message_style(MarkdownStyle::default()).soft_break_as_hard_break);
    }
}
