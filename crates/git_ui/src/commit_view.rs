use std::any::Any;
use std::any::TypeId;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Context as _;
use anyhow::Result;
use async_macos::yield_now;
use buffer_diff::BufferDiff;
use editor::Addon;
use editor::DiffSides;
use editor::DiffViewStyle;
use editor::EXCERPT_CONTEXT_LINES;
use editor::Editor;
use editor::EditorEvent;
use editor::FullFileDiffOpener;
use editor::HiddenDiffHunkRenderer;
use editor::MultiBuffer;
use editor::SelectionEffects;
use editor::SplittableEditor;
use editor::actions::GoToHunk;
use editor::actions::GoToPreviousHunk;
use editor::scroll::Autoscroll;
use editor::scroll::ScrollAnchor;
use editor::scroll::ScrollOffset;
use futures::StreamExt as _;
use futures::stream;
use git::Oid;
use git::picked_commits::FileVersions;
use git::repository::CommitDetails;
use git::repository::RepoPath;
use git::status::FileStatus;
use git::status::StatusCode;
use git::status::TrackedStatus;
use git_ui_core::copy_name::copy_name;
use gpui::Action;
use gpui::AnyView;
use gpui::App;
use gpui::AppContext as _;
use gpui::AsyncWindowContext;
use gpui::Context;
use gpui::Entity;
use gpui::EntityId;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::InteractiveElement;
use gpui::IntoElement;
use gpui::ParentElement;
use gpui::PromptLevel;
use gpui::Render;
use gpui::Styled;
use gpui::Subscription;
use gpui::Task;
use gpui::TaskExt as _;
use gpui::WeakEntity;
use gpui::Window;
use gpui::actions;
use language::Buffer;
use language::Capability;
use language::DiskState;
use language::File;
use language::LanguageRegistry;
use language::LineEnding;
use language::OffsetRangeExt as _;
use language::Point;
use language::Rope;
use language::TextBuffer;
use multi_buffer::PathKey;
use project::Project;
use project::ProjectPath;
use project::WorktreeId;
use project::git_store::CommitDiff;
use project::git_store::CommitFile;
use project::git_store::Repository;
use project::git_store::UnshallowState;
use rustc_hash::FxHashMap;
use theme::ActiveTheme;
use ui::ContextMenu;
use ui::DiffStat;
use ui::Divider;
use ui::Tooltip;
use ui::prelude::Button;
use ui::prelude::ButtonCommon;
use ui::prelude::ButtonStyle;
use ui::prelude::Clickable;
use ui::prelude::Color;
use ui::prelude::Disableable;
use ui::prelude::FluentBuilder;
use ui::prelude::Icon;
use ui::prelude::IconButton;
use ui::prelude::IconName;
use ui::prelude::Label;
use ui::prelude::LabelCommon;
use ui::prelude::LabelSize;
use ui::prelude::SharedString;
use ui::prelude::div;
use ui::prelude::h_flex;
use ui::prelude::v_flex;
use util::ResultExt;
use util::rel_path::RelPath;
use util::truncate_and_trailoff;
use workspace::Item;
use workspace::ItemHandle;
use workspace::ItemNavHistory;
use workspace::Toast;
use workspace::ToolbarItemEvent;
use workspace::ToolbarItemLocation;
use workspace::ToolbarItemView;
use workspace::Workspace;
use workspace::item::ItemEvent;
use workspace::item::TabTooltipContent;
use workspace::notifications::NotificationId;
use workspace::notifications::NotifyTaskExt;
use workspace::pane::SaveIntent;
use workspace::searchable::SearchableItemHandle;

use crate::commit_details_panel::CommitDetailsEvent;
use crate::commit_details_panel::CommitDetailsPanel;
use crate::commit_details_panel::CommitRange;
use crate::commit_tooltip;
use crate::diff_comparison::short_revision;
use crate::diff_versions::CommitVersions;
use crate::diff_versions::FilePart;
use crate::git_graph::OpenAtCommit;
use crate::git_panel::GitPanel;
use crate::revision_semantics::RevisionSemanticsProvider;

actions!(git, [ApplyCurrentStash, PopCurrentStash, DropCurrentStash, OpenFileAtHead,]);

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _window, _cx| {
        workspace.register_action(|workspace, _: &ApplyCurrentStash, window, cx| {
            CommitView::apply_stash(workspace, window, cx);
        });
        workspace.register_action(|workspace, _: &DropCurrentStash, window, cx| {
            CommitView::remove_stash(workspace, window, cx);
        });
        workspace.register_action(|workspace, _: &PopCurrentStash, window, cx| {
            CommitView::pop_stash(workspace, window, cx);
        });
    })
    .detach();
}

pub struct CommitView {
    commit: CommitDetails,
    editor: Entity<SplittableEditor>,
    details: Entity<CommitDetailsPanel>,
    stash: Option<usize>,
    /// Set when this shows the combined diff of a range ending at `commit`.
    range: Option<CommitRange>,
    multibuffer: Entity<MultiBuffer>,
    repository: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    is_shallow_boundary: bool,
    file_filter: Option<RepoPath>,
    /// Set when this shows one file alone, complete, rather than the changes of all.
    full_file: Option<RepoPath>,
    /// The old and the new path of a renamed `full_file`.
    renamed: Option<(RepoPath, RepoPath)>,
    /// Go to definition and find references for the diff and its revision tabs.
    semantics_provider: Rc<RevisionSemanticsProvider>,
    _load_diff_task: Task<Result<()>>,
    _revision_subscriptions: Vec<Subscription>,
}

pub(crate) struct GitBlob {
    pub(crate) path: RepoPath,
    pub(crate) worktree_id: WorktreeId,
    pub(crate) is_deleted: bool,
    pub(crate) is_binary: bool,
    pub(crate) display_name: String,
}

pub(crate) fn worktree_id_for_repo_path(
    repository: &Repository,
    project: &Project,
    path: &RepoPath,
    cx: &App,
) -> Option<WorktreeId> {
    repository
        .repo_path_to_project_path(path, cx)
        .map(|project_path| project_path.worktree_id)
        .or_else(|| {
            let (worktree, _) = project.find_worktree(&repository.work_directory_abs_path, cx)?;
            Some(worktree.read(cx).id())
        })
        .or_else(|| project.worktrees(cx).next().map(|worktree| worktree.read(cx).id()))
}

/// The project path of `repo_path` while it is still a file in the project.
pub(crate) fn project_file_path(
    project: &Entity<Project>,
    repository: &Entity<Repository>,
    repo_path: &RepoPath,
    cx: &App,
) -> Option<ProjectPath> {
    repository
        .read(cx)
        .repo_path_to_project_path(repo_path, cx)
        .filter(|project_path| project.read(cx).entry_for_path(project_path, cx).is_some_and(|entry| entry.is_file()))
}

/// Opens the project file at `repo_path`, or shows a toast when the commit's
/// file is no longer in the project.
pub(crate) fn open_file_in_project(
    workspace: &WeakEntity<Workspace>,
    repository: &Entity<Repository>,
    repo_path: &RepoPath,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(workspace) = workspace.upgrade() else {
        return;
    };
    let project_path = project_file_path(workspace.read(cx).project(), repository, repo_path, cx);
    workspace.update(cx, |workspace, cx| match project_path {
        Some(project_path) => {
            workspace.open_path_preview(project_path, None, true, false, true, window, cx).detach_and_log_err(cx);
        }
        None => {
            let message = project_file_not_found_message(repo_path);
            workspace.show_toast(Toast::new(NotificationId::unique::<ProjectFileNotFound>(), message), cx);
        }
    });
}

struct ProjectFileNotFound;

fn project_file_not_found_message(repo_path: &RepoPath) -> String {
    format!("{} is not in the project. It may have been moved or deleted.", repo_path.display())
}

/// The changed file a commit view shows once its diff loads.
#[derive(Debug, PartialEq)]
pub(crate) enum InitialFile {
    Scroll(RepoPath),
    Revision(RepoPath),
    /// Nothing but this file, complete.
    FullDiff(RepoPath),
}

impl InitialFile {
    const fn path(&self) -> &RepoPath {
        match self {
            InitialFile::Scroll(repo_path) | InitialFile::Revision(repo_path) | InitialFile::FullDiff(repo_path) => {
                repo_path
            }
        }
    }

    const fn full_file(&self) -> Option<&RepoPath> {
        match self {
            InitialFile::FullDiff(repo_path) => Some(repo_path),
            InitialFile::Scroll(_) | InitialFile::Revision(_) => None,
        }
    }
}

/// How many changed files a commit view builds at once.
const FILE_LOAD_CONCURRENCY: usize = 8;

/// Indices of the `files` a commit view shows, limited to `filter`, with
/// `first` moved to the front so it is built before the rest.
fn file_load_order(files: &[CommitFile], filter: Option<&RepoPath>, first: Option<&RepoPath>) -> Vec<usize> {
    let mut order: Vec<usize> =
        (0..files.len()).filter(|&ix| filter.is_none_or(|filter| &files[ix].path == filter)).collect();
    if let Some(first) = first
        && let Some(position) = order.iter().position(|&ix| &files[ix].path == first)
    {
        let ix = order.remove(position);
        order.insert(0, ix);
    }
    order
}

/// How much of a file's text a renamed one keeps at least, as in git.
const RENAME_SIMILARITY: f32 = 0.5;

/// Git is asked for no renames, so a commit lists one as a deleted and an added file. For the full
/// diff of either, this puts the two back together, with the old path beside it.
fn join_renamed(files: &[CommitFile], path: &RepoPath) -> Option<(RepoPath, CommitFile)> {
    // One in parts was more than renamed.
    let is_whole = |file: &CommitFile| files.iter().filter(|other| other.path == file.path).count() == 1;
    let file = files.iter().find(|file| &file.path == path).filter(|file| is_whole(file))?;
    let text = match (&file.old_text, &file.new_text) {
        (Some(text), None) | (None, Some(text)) if !file.is_binary => text,
        _ => return None,
    };
    let is_added = file.new_text.is_some();
    let (other, other_text, _) = files
        .iter()
        .filter(|other| !other.is_binary)
        .filter_map(|other| match (&other.old_text, &other.new_text) {
            (Some(text), None) if is_added => Some((other, text)),
            (None, Some(text)) if !is_added => Some((other, text)),
            _ => None,
        })
        .map(|(other, other_text)| (other, other_text, text_similarity(text, other_text)))
        .filter(|(other, _, similarity)| *similarity >= RENAME_SIMILARITY && is_whole(other))
        .max_by(|(_, _, a), (_, _, b)| a.total_cmp(b))?;
    let (old, new, old_text, new_text) =
        if is_added { (other, file, other_text, text) } else { (file, other, text, other_text) };
    let joined = CommitFile {
        path: new.path.clone(),
        old_text: Some(old_text.clone()),
        new_text: Some(new_text.clone()),
        is_binary: false,
        versions: old.versions.as_ref().zip(new.versions.as_ref()).map(|(old, new)| FileVersions {
            // Usually the same commit did both.
            commits: old
                .commits
                .iter()
                .chain(new.commits.iter().filter(|it| !old.commits.contains(it)))
                .copied()
                .collect(),
            has_merge: old.has_merge || new.has_merge,
        }),
    };
    Some((old.path.clone(), joined))
}

/// The share of the longer text's bytes that is in lines of both.
fn text_similarity(a: &str, b: &str) -> f32 {
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 0.;
    }
    let mut lines: FxHashMap<&str, usize> = FxHashMap::default();
    for line in a.split_inclusive('\n') {
        *lines.entry(line).or_default() += 1;
    }
    let mut shared = 0;
    for line in b.split_inclusive('\n') {
        if let Some(count) = lines.get_mut(line).filter(|count| **count > 0) {
            *count -= 1;
            shared += line.len();
        }
    }
    shared as f32 / longest as f32
}

/// One changed file of a commit, built and ready to insert into the diff.
struct LoadedCommitFile {
    repo_path: RepoPath,
    part: Option<FilePart>,
    path_key: PathKey,
    buffer: Entity<Buffer>,
    buffer_diff: Entity<BufferDiff>,
    excerpt_ranges: Vec<Range<Point>>,
    status: FileStatus,
    is_binary: bool,
}

struct CommitDiffAddon {
    is_full_file: bool,
    file_statuses: FxHashMap<language::BufferId, FileStatus>,
    commit_view: WeakEntity<CommitView>,
    versions: CommitVersions,
}

impl Addon for CommitDiffAddon {
    fn to_any(&self) -> &dyn Any {
        self
    }

    fn to_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }

    fn diff_sides(&self, buffer: &language::BufferSnapshot, cx: &App) -> Option<DiffSides> {
        self.versions.sides(buffer, cx)
    }

    fn override_status_for_buffer_id(&self, buffer_id: language::BufferId, _cx: &App) -> Option<FileStatus> {
        self.file_statuses.get(&buffer_id).copied()
    }

    fn open_file_label(&self) -> Option<&'static str> {
        Some("Open Revision")
    }

    fn buffer_header_note(&self, buffer_id: language::BufferId) -> Option<(SharedString, SharedString)> {
        let part = self.versions.parts.get(&buffer_id)?;
        Some((part.label().into(), part.explanation().into()))
    }

    fn full_file_diff_opener(&self, buffer: &language::BufferSnapshot, _: &App) -> Option<FullFileDiffOpener> {
        if self.is_full_file {
            return None;
        }
        let repo_path = RepoPath::from_rel_path(buffer.file()?.path());
        let commit_view = self.commit_view.clone();
        Some(Rc::new(move |window, cx| {
            commit_view
                .update(cx, |view, cx| view.open_at(InitialFile::FullDiff(repo_path.clone()), window, cx))
                .log_err();
        }))
    }

    fn shows_project_file_actions(&self) -> bool {
        false
    }

    fn extend_buffer_header_context_menu(
        &self,
        menu: ContextMenu,
        buffer: &language::BufferSnapshot,
        _window: &mut Window,
        cx: &mut App,
    ) -> ContextMenu {
        let file_to_open = buffer.file().and_then(|file| {
            let commit_view = self.commit_view.upgrade()?;
            let commit_view = commit_view.read(cx);
            let project_path =
                commit_view.repository.read(cx).repo_path_to_project_path(&RepoPath::from_rel_path(file.path()), cx)?;
            let exists_at_head = commit_view
                .workspace
                .upgrade()?
                .read(cx)
                .project()
                .read(cx)
                .entry_for_path(&project_path, cx)
                .is_some();
            exists_at_head.then(|| file.clone())
        });

        menu.when_some(file_to_open, |menu, file| {
            let commit_view = self.commit_view.clone();
            menu.separator().entry("Open File in Project", Some(Box::new(OpenFileAtHead)), move |window, cx| {
                commit_view.update(cx, |view, cx| view.open_file_at_head(&file, window, cx)).log_err();
            })
        })
    }
}

const FILE_NAMESPACE_SORT_PREFIX: u64 = 1;

impl CommitView {
    pub fn open(
        commit_sha: String,
        repo: WeakEntity<Repository>,
        workspace: WeakEntity<Workspace>,
        stash: Option<usize>,
        file_filter: Option<RepoPath>,
        window: &mut Window,
        cx: &mut App,
    ) {
        Self::open_with_options(commit_sha, repo, workspace, stash, file_filter, false, None, None, None, window, cx)
    }

    /// Opens the commit view scrolled to `reveal_file` when given, at the top otherwise.
    pub fn open_revealing(
        commit_sha: String,
        repo: WeakEntity<Repository>,
        workspace: WeakEntity<Workspace>,
        reveal_file: Option<RepoPath>,
        window: &mut Window,
        cx: &mut App,
    ) {
        match reveal_file {
            Some(repo_path) => Self::open_at_file(commit_sha, repo, workspace, repo_path, None, window, cx),
            None => Self::open(commit_sha, repo, workspace, None, None, window, cx),
        }
    }

    /// Opens the commit view and scrolls to `repo_path` as soon as its diff is
    /// built. `commit_diff` is the commit's already loaded diff, if any.
    pub fn open_at_file(
        commit_sha: String,
        repo: WeakEntity<Repository>,
        workspace: WeakEntity<Workspace>,
        repo_path: RepoPath,
        commit_diff: Option<Arc<CommitDiff>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let initial_file = Some(InitialFile::Scroll(repo_path));
        CommitView::open_with_options(
            commit_sha,
            repo,
            workspace,
            None,
            None,
            false,
            initial_file,
            commit_diff,
            None,
            window,
            cx,
        )
    }

    /// Opens the commit view and `repo_path`'s revision tab as soon as its
    /// diff is built. `commit_diff` is the commit's already loaded diff, if any.
    pub fn open_revision(
        commit_sha: String,
        repo: WeakEntity<Repository>,
        workspace: WeakEntity<Workspace>,
        repo_path: RepoPath,
        commit_diff: Option<Arc<CommitDiff>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let initial_file = Some(InitialFile::Revision(repo_path));
        CommitView::open_with_options(
            commit_sha,
            repo,
            workspace,
            None,
            None,
            false,
            initial_file,
            commit_diff,
            None,
            window,
            cx,
        )
    }

    /// Opens `repo_path` alone, complete, as the commit found it and left it.
    pub fn open_full_file(
        commit_sha: String,
        repo: WeakEntity<Repository>,
        workspace: WeakEntity<Workspace>,
        repo_path: RepoPath,
        commit_diff: Option<Arc<CommitDiff>>,
        window: &Window,
        cx: &mut App,
    ) {
        let initial_file = Some(InitialFile::FullDiff(repo_path));
        CommitView::open_with_options(
            commit_sha,
            repo,
            workspace,
            None,
            None,
            false,
            initial_file,
            commit_diff,
            None,
            window,
            cx,
        )
    }

    /// Opens another tab of what this one compares, showing `file` first.
    fn open_at(&self, file: InitialFile, window: &Window, cx: &mut App) {
        Self::open_with_options(
            self.commit.sha.to_string(),
            self.repository.downgrade(),
            self.workspace.clone(),
            self.stash,
            None,
            false,
            Some(file),
            self.details.read(cx).diff(),
            self.range.clone(),
            window,
            cx,
        )
    }

    /// Opens the combined diff of `range` up to `newer_sha`, showing `initial_file` first.
    /// `loaded_diff` is the range's, with its commits in `range`.
    pub(crate) fn open_range(
        newer_sha: String,
        range: CommitRange,
        repo: WeakEntity<Repository>,
        workspace: WeakEntity<Workspace>,
        initial_file: Option<InitialFile>,
        loaded_diff: Option<Arc<CommitDiff>>,
        window: &Window,
        cx: &mut App,
    ) {
        Self::open_with_options(
            newer_sha,
            repo,
            workspace,
            None,
            None,
            false,
            initial_file,
            loaded_diff,
            Some(range),
            window,
            cx,
        )
    }

    fn open_with_options(
        commit_sha: String,
        repo: WeakEntity<Repository>,
        workspace: WeakEntity<Workspace>,
        stash: Option<usize>,
        file_filter: Option<RepoPath>,
        ignore_shallow_boundary: bool,
        initial_file: Option<InitialFile>,
        loaded_diff: Option<Arc<CommitDiff>>,
        range: Option<CommitRange>,
        window: &Window,
        cx: &mut App,
    ) {
        let full_file = initial_file.as_ref().and_then(InitialFile::full_file).cloned();
        let commit_diff = match (loaded_diff, range) {
            (Some(diff), range) => Some(Task::ready(anyhow::Ok((diff, range)))),
            (None, None) => repo
                .update(cx, |repo, cx| {
                    let diff = repo.load_commit_diff(commit_sha.clone(), ignore_shallow_boundary, cx);
                    cx.background_spawn(async move { Ok((Arc::new(diff.await?), None)) })
                })
                .ok(),
            (None, Some(range)) => repo
                .update(cx, |repo, cx| {
                    let picked = range.picked.clone();
                    let loaded = repo.load_commit_range(range.older.to_string(), commit_sha.clone(), picked, cx);
                    cx.background_spawn(async move {
                        let (loaded, mut range) = (loaded.await?, range);
                        range.set_loaded(&loaded);
                        Ok((Arc::new(loaded.diff), Some(range)))
                    })
                })
                .ok(),
        };
        let commit_details = repo.update(cx, |repo, cx| repo.show_commit(commit_sha.clone(), cx)).ok();

        window
            .spawn(cx, async move |cx| {
                let commit_diff = commit_diff?;
                let commit_details = commit_details?;
                let (commit_diff, commit_details) = futures::join!(commit_diff, commit_details);
                let (commit_diff, range) = commit_diff.log_err()?;
                let commit_details = commit_details.log_err()?;

                let repo = repo.upgrade()?;
                let shown_range = range.clone();

                workspace
                    .update_in(cx, |workspace, window, cx| {
                        let is_shown =
                            |view: &CommitView| view.shows(&commit_sha, shown_range.as_ref(), full_file.as_ref());
                        let project = workspace.project();
                        let workspace_entity = cx.entity();
                        let workspace_handle = cx.weak_entity();
                        let commit_view = cx.new(|cx| {
                            CommitView::new(
                                commit_details,
                                commit_diff,
                                repo,
                                project.clone(),
                                workspace_entity,
                                workspace_handle,
                                stash,
                                range,
                                file_filter,
                                initial_file,
                                window,
                                cx,
                            )
                        });

                        let workspace_entity = cx.entity();
                        commit_view.update(cx, |view, cx| {
                            let subscription =
                                cx.subscribe_in(&workspace_entity, window, |view, _, event, window, cx| {
                                    if let workspace::Event::GitHistoryItemAdded { item } = event
                                        && let Some(editor) = item.downcast::<Editor>()
                                    {
                                        view.adopt_revision_editor(&editor, window, cx);
                                    }
                                });
                            view._revision_subscriptions.push(subscription);
                        });
                        // A commit opens in the editor like a file, as IntelliJ opens a commit's
                        // diff in an editor tab. Reopening it replaces its tab in whichever pane
                        // holds it.
                        let pane = workspace
                            .panes()
                            .iter()
                            .chain(workspace.git_history_panes())
                            .find(|pane| {
                                pane.read(cx).items_of_type::<CommitView>().any(|view| is_shown(view.read(cx)))
                            })
                            .unwrap_or_else(|| workspace.active_pane())
                            .clone();
                        workspace.reveal_pane(&pane, window, cx);
                        pane.update(cx, |pane, cx| {
                            let ix = pane.items().position(|item| {
                                item.downcast::<CommitView>().is_some_and(|view| is_shown(view.read(cx)))
                            });
                            if let Some(ix) = ix {
                                let existing = pane
                                    .items()
                                    .filter_map(|item| item.downcast::<CommitView>())
                                    .find(|view| is_shown(view.read(cx)))
                                    .unwrap();

                                pane.remove_item(existing.item_id(), false, false, window, cx);
                                pane.add_item(Box::new(commit_view), true, true, Some(ix), window, cx);
                            } else {
                                pane.add_item(Box::new(commit_view), true, true, None, window, cx);
                            }
                        });
                    })
                    .log_err()
            })
            .detach();
    }

    fn new(
        commit: CommitDetails,
        commit_diff: Arc<CommitDiff>,
        repository: Entity<Repository>,
        project: Entity<Project>,
        workspace_entity: Entity<Workspace>,
        workspace: WeakEntity<Workspace>,
        stash: Option<usize>,
        range: Option<CommitRange>,
        file_filter: Option<RepoPath>,
        initial_file: Option<InitialFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let language_registry = project.read(cx).languages().clone();
        let is_shallow_boundary = commit_diff.is_shallow_boundary;
        let full_file = initial_file.as_ref().and_then(InitialFile::full_file).cloned();
        let file_filter = full_file.clone().or(file_filter);
        // The headers tell the parts of a file apart.
        let is_in_parts = full_file
            .as_ref()
            .is_some_and(|path| commit_diff.files.iter().filter(|file| file.path == *path).count() > 1);
        let multibuffer = cx.new(|cx| {
            let mut multibuffer = if full_file.is_some() && !is_in_parts {
                MultiBuffer::without_headers(Capability::ReadOnly)
            } else {
                MultiBuffer::new(Capability::ReadOnly)
            };
            multibuffer.set_all_diff_hunks_expanded(cx);
            multibuffer
        });

        let details = cx.new(|cx| {
            let mut details = CommitDetailsPanel::new(Some(language_registry.clone()), cx);
            match (commit.sha.parse::<Oid>(), range.clone()) {
                (Ok(sha), Some(range)) => details.set_loaded_range(&repository, sha, range, commit_diff.clone(), cx),
                (Ok(sha), None) => {
                    details.set_commit(&repository, sha, Vec::new(), cx);
                    details.set_diff(commit_diff.clone(), cx);
                }
                (Err(_), _) => {}
            }
            details
        });
        cx.subscribe_in(&details, window, |this: &mut Self, _, event, window, cx| match event {
            CommitDetailsEvent::OpenFile(repo_path) => {
                if this.full_file.is_some() {
                    this.open_at(InitialFile::Scroll(repo_path.clone()), window, cx);
                    return;
                }
                this.details.update(cx, |details, cx| details.reveal_file(repo_path, cx));
                if this.is_sidebar_beside_other_tab(cx) {
                    this.open_file_revision(repo_path, window, cx);
                } else {
                    this.scroll_to_file(repo_path, window, cx);
                }
            }
            CommitDetailsEvent::OpenFullFile(repo_path) => {
                this.open_at(InitialFile::FullDiff(repo_path.clone()), window, cx);
            }
            CommitDetailsEvent::OpenRevision(repo_path) => {
                if this.full_file.is_some() {
                    this.open_at(InitialFile::Revision(repo_path.clone()), window, cx);
                    return;
                }
                this.details.update(cx, |details, cx| details.reveal_file(repo_path, cx));
                this.open_file_revision(repo_path, window, cx);
            }
            CommitDetailsEvent::OpenFileInProject(repo_path) => {
                open_file_in_project(&this.workspace, &this.repository, repo_path, window, cx);
            }
            CommitDetailsEvent::CopyRefName(name) => copy_name(name, &this.workspace, cx),
            CommitDetailsEvent::SelectCommit(sha) => {
                let (repository, workspace) = (this.repository.downgrade(), this.workspace.clone());
                Self::open(sha.to_string(), repository, workspace, None, None, window, cx);
            }
        })
        .detach();

        let semantics_provider = Rc::new(RevisionSemanticsProvider::new(project.downgrade(), repository.downgrade()));
        let commit_view = cx.weak_entity();
        let versions = CommitVersions {
            repository: repository.downgrade(),
            sha: commit.sha.to_string(),
            range: range.clone(),
            renamed: None,
            parts: FxHashMap::default(),
        };
        // Its parent names the older side.
        if let Some(oldest) = versions.oldest() {
            repository.update(cx, |repository, cx| {
                repository.fetch_commit_data(oldest, false, cx);
            });
        }
        let editor = cx.new(|cx| {
            let editor = SplittableEditor::new(
                DiffViewStyle::global(cx),
                multibuffer.clone(),
                project.clone(),
                workspace_entity.clone(),
                window,
                cx,
            );
            editor.set_diff_hunk_renderer(Some(Arc::new(HiddenDiffHunkRenderer)), cx);
            editor.rhs_editor().update(cx, |editor, _cx| {
                editor.register_addon(CommitDiffAddon {
                    is_full_file: full_file.is_some(),
                    file_statuses: FxHashMap::default(),
                    commit_view,
                    versions,
                });
                editor.set_semantics_provider(Some(semantics_provider.clone()));
            });

            editor
        });
        let commit_sha = Arc::<str>::from(commit.sha.as_ref());

        let repository_clone = repository.clone();
        let project_clone = project.clone();
        let file_filter_clone = file_filter.clone();
        let full_file_clone = full_file.clone();

        // Files are built concurrently, the initial file first, and each is
        // shown as soon as it is ready so the initial file does not wait for
        // the rest of the commit.
        let load_diff_task = cx.spawn_in(window, async move |this, cx| {
            let short_sha = commit_sha.get(0..git::SHORT_SHA_LENGTH).unwrap_or(&commit_sha);
            let is_full_file = full_file_clone.is_some();
            let joined = match full_file_clone {
                Some(path) => {
                    let commit_diff = commit_diff.clone();
                    cx.background_spawn(async move { join_renamed(&commit_diff.files, &path) }).await
                }
                None => None,
            };
            let (files, order) = match &joined {
                Some((old_path, file)) => {
                    this.update(cx, |this, cx| {
                        let renamed = Some((old_path.clone(), file.path.clone()));
                        this.renamed.clone_from(&renamed);
                        this.editor.read(cx).rhs_editor().clone().update(cx, |editor, _| {
                            if let Some(addon) = editor.addon_mut::<CommitDiffAddon>() {
                                addon.versions.renamed = renamed;
                            }
                        });
                        cx.notify();
                    })?;
                    (std::slice::from_ref(file), vec![0])
                }
                None => {
                    let first = initial_file.as_ref().map(InitialFile::path);
                    let order = file_load_order(&commit_diff.files, file_filter_clone.as_ref(), first);
                    (commit_diff.files.as_slice(), order)
                }
            };
            let file_cx = cx.clone();
            let mut loaded_files = stream::iter(order)
                .map(|ix| {
                    load_commit_file(
                        &files[ix],
                        FilePart::of(files, ix),
                        is_full_file,
                        short_sha,
                        &repository_clone,
                        &project_clone,
                        &language_registry,
                        file_cx.clone(),
                    )
                })
                .buffered(FILE_LOAD_CONCURRENCY);
            let mut initial_file = initial_file;

            while let Some(file) = loaded_files.next().await {
                let file = file?;
                let buffer_id = cx.update(|_, cx| file.buffer.read(cx).buffer_id())?;
                this.update(cx, |this, cx| {
                    if let Some(part) = &file.part {
                        // Its parent names the older side.
                        let oldest = part.versions.oldest();
                        this.repository.update(cx, |repository, cx| {
                            repository.fetch_commit_data(oldest, false, cx);
                        });
                    }
                    this.editor.update(cx, |editor, cx| {
                        editor.rhs_editor().update(cx, |editor, _cx| {
                            if let Some(addon) = editor.addon_mut::<CommitDiffAddon>() {
                                addon.file_statuses.insert(buffer_id, file.status);
                                addon.versions.parts.extend(file.part.clone().map(|part| (buffer_id, part)));
                            }
                        });
                    });
                })?;

                // Batch the insertion of excerpts and yield between batches, to avoid blocking the main thread when a single file has many hunks.
                const EXCERPT_BATCH_SIZE: usize = 10;
                let total = file.excerpt_ranges.len();
                let mut batch_end = 0;
                while batch_end < total {
                    let is_first_batch = batch_end == 0;
                    batch_end = (batch_end + EXCERPT_BATCH_SIZE).min(total);
                    let ranges = file.excerpt_ranges[..batch_end].to_vec();
                    this.update_in(cx, |this, window, cx| {
                        this.editor.update(cx, |editor, cx| {
                            editor.update_excerpts_for_path(
                                file.path_key.clone(),
                                file.buffer.clone(),
                                ranges,
                                EXCERPT_CONTEXT_LINES,
                                file.buffer_diff.clone(),
                                cx,
                            );
                            if is_first_batch && editor.diff_view_style() == DiffViewStyle::Split {
                                editor.split(window, cx);
                            }
                        });
                    })?;
                    if batch_end < total {
                        yield_now().await;
                    }
                }

                if file.is_binary && !is_full_file {
                    this.update(cx, |this, cx| {
                        this.editor.update(cx, |editor, cx| {
                            editor.rhs_editor().update(cx, |editor, cx| editor.fold_buffers([buffer_id], cx));
                        });
                    })?;
                }

                if let Some(initial_file) = initial_file.take_if(|initial| initial.path() == &file.repo_path) {
                    this.update_in(cx, |this, window, cx| this.show_initial_file(&initial_file, window, cx))?;
                }
            }

            // The initial file is not in this commit; still reveal it in the sidebar.
            if let Some(initial_file) = initial_file {
                this.update_in(cx, |this, window, cx| this.show_initial_file(&initial_file, window, cx))?;
            }

            anyhow::Ok(())
        });

        Self {
            commit,
            editor,
            details,
            multibuffer,
            stash,
            range,
            repository,
            workspace,
            is_shallow_boundary,
            file_filter,
            full_file,
            renamed: None,
            semantics_provider,
            _load_diff_task: load_diff_task,
            _revision_subscriptions: Vec::new(),
        }
    }

    pub(crate) const fn sha(&self) -> &SharedString {
        &self.commit.sha
    }

    pub(crate) const fn range(&self) -> Option<&CommitRange> {
        self.range.as_ref()
    }

    pub(crate) const fn renamed(&self) -> Option<&(RepoPath, RepoPath)> {
        self.renamed.as_ref()
    }

    pub(crate) const fn details(&self) -> &Entity<CommitDetailsPanel> {
        &self.details
    }

    pub(crate) const fn repository(&self) -> &Entity<Repository> {
        &self.repository
    }

    /// Whether this shows commit `sha`, or the `range` up to it: all of it, or `full_file` alone.
    fn shows(&self, sha: &str, range: Option<&CommitRange>, full_file: Option<&RepoPath>) -> bool {
        let is_same_range = match (&self.range, range) {
            (Some(shown), Some(range)) => shown.is_same(range),
            (shown, range) => shown.is_none() && range.is_none(),
        };
        self.commit.sha.as_ref() == sha && is_same_range && self.full_file.as_ref() == full_file
    }

    fn render_shallow_boundary_notice(&self, cx: &App) -> impl IntoElement {
        let commit_sha = self.commit.sha.to_string();
        let repository = self.repository.clone();
        let workspace = self.workspace.clone();
        let stash = self.stash;
        let file_filter = self.file_filter.clone();
        let unshallow_state = self.repository.read(cx).unshallow_state();
        let can_fetch = unshallow_state != UnshallowState::Unshallowed;
        let fetch_in_flight = unshallow_state == UnshallowState::InProgress;
        v_flex()
            .flex_grow(1.)
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                Label::new("This commit is at the boundary of a shallow clone.")
                    .color(Color::Muted),
            )
            .child(
                Label::new(
                    "Its parent history was not fetched, so the changes it introduced cannot be shown.",
                )
                .color(Color::Muted),
            )
            .child(
                h_flex()
                    .gap_2()
                    .when(can_fetch, |this| {
                        let commit_sha = commit_sha.clone();
                        let repository = repository.clone();
                        let workspace = workspace.clone();
                        let file_filter = file_filter.clone();
                        this.child(
                            Button::new(
                                "fetch-unshallow",
                                if fetch_in_flight {
                                    "Fetching…"
                                } else {
                                    "Fetch Missing History"
                                },
                            )
                                .style(ButtonStyle::Filled)
                                .disabled(fetch_in_flight)
                                .tooltip(Tooltip::text(
                                    "Run `git fetch --unshallow` to download the full history, then show this commit's changes.",
                                ))
                                .on_click(move |_, window, cx| {
                                    let fetch = commit_tooltip::fetch_unshallow(
                                        repository.clone(),
                                        workspace.clone(),
                                        window,
                                        cx,
                                    );
                                    let commit_sha = commit_sha.clone();
                                    let repository = repository.downgrade();
                                    let workspace = workspace.clone();
                                    let file_filter = file_filter.clone();
                                    window
                                        .spawn(cx, async move |cx| {
                                            fetch.await?;
                                            cx.update(|window, cx| {
                                                Self::open_with_options(
                                                    commit_sha,
                                                    repository,
                                                    workspace,
                                                    stash,
                                                    file_filter,
                                                    false,
                                                    None,
                                                    None,
                                                    None,
                                                    window,
                                                    cx,
                                                )
                                            })
                                        })
                                        .detach_and_log_err(cx);
                                }),
                        )
                    })
                    .child(
                        Button::new(
                            "load-shallow-snapshot",
                            if file_filter.is_some() {
                                "Load File Snapshot"
                            } else {
                                "Load Full Snapshot"
                            },
                        )
                            .style(ButtonStyle::Outlined)
                            .tooltip(Tooltip::text(if file_filter.is_some() {
                                "Show this file's full contents at this commit as added."
                            } else {
                                "Show every file at this commit as added. This can be slow in large repositories."
                            }))
                            .on_click(move |_, window, cx| {
                                Self::open_with_options(
                                    commit_sha.clone(),
                                    repository.downgrade(),
                                    workspace.clone(),
                                    stash,
                                    file_filter.clone(),
                                    true,
                                    None,
                                    None,
                                    None,
                                    window,
                                    cx,
                                );
                            }),
                    ),
            )
    }

    /// Gives a tab showing one of this commit's file revisions the commit's
    /// sidebar, revealing that file whenever the tab is focused, and the
    /// diff's go to definition through the file's current version.
    fn adopt_revision_editor(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.revision_buffer(editor, cx) else {
            return;
        };
        let Some(file) = buffer.read(cx).file() else {
            return;
        };
        let repo_path = RepoPath::from_rel_path(file.path());
        let provider = self.semantics_provider.clone();
        editor.update(cx, |editor, _| {
            editor.set_side_card(Some(self.details.clone().into()));
            editor.set_semantics_provider(Some(provider));
        });
        self.details.update(cx, |details, cx| details.reveal_file(&repo_path, cx));
        let focus_handle = editor.read(cx).focus_handle(cx);
        self._revision_subscriptions.push(cx.on_focus_in(&focus_handle, window, move |this, _, cx| {
            this.details.update(cx, |details, cx| details.reveal_file(&repo_path, cx));
        }));
    }

    /// The buffer of `editor` when it shows one of this commit's file revisions.
    fn revision_buffer(&self, editor: &Entity<Editor>, cx: &App) -> Option<Entity<language::Buffer>> {
        let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
        if let Some(buffer) = self.multibuffer.read(cx).buffer(buffer.read(cx).buffer_id()) {
            return Some(buffer);
        }
        let file = buffer.read(cx).file()?;
        let diff_editor = self.editor.read(cx).rhs_editor().read(cx);
        let versions = &diff_editor.addon::<CommitDiffAddon>()?.versions;
        let is_older_side = self.multibuffer.read(cx).all_buffers_iter().any(|newer| {
            versions
                .sides(&newer.read(cx).snapshot(), cx)
                .and_then(|sides| sides.older)
                .is_some_and(|older| older.file.path() == file.path() && older.file.file_name(cx) == file.file_name(cx))
        });
        is_older_side.then_some(buffer)
    }

    /// Whether the active history tab is another tab showing this commit's
    /// sidebar: one of its file revisions, or a preview of one.
    fn is_sidebar_beside_other_tab(&self, cx: &Context<Self>) -> bool {
        let Some(workspace) = self.workspace.upgrade() else {
            return false;
        };
        let Some(active_item) = workspace.read(cx).git_history_pane().read(cx).active_item() else {
            return false;
        };
        shows_sidebar_beside_other_tab(
            active_item.item_id(),
            || active_item.side_card(cx).map(|side_card| side_card.entity_id()),
            cx.entity_id(),
            self.details.entity_id(),
        )
    }

    /// Moves the diff's cursor to the first hunk of `repo_path`, returning
    /// false when the commit has no excerpt for it.
    fn select_file(&self, repo_path: &RepoPath, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let path_key = PathKey::with_sort_prefix(FILE_NAMESPACE_SORT_PREFIX, repo_path.as_ref().clone());
        let Some(position) = self.multibuffer.read(cx).location_for_path(&path_key, cx) else {
            return false;
        };
        self.editor.update(cx, |editor, cx| {
            editor.rhs_editor().update(cx, |editor, cx| {
                editor.change_selections(SelectionEffects::scroll(Autoscroll::focused()), window, cx, |s| {
                    s.select_ranges([position..position]);
                });
            })
        });
        true
    }

    fn show_initial_file(&self, initial_file: &InitialFile, window: &mut Window, cx: &mut Context<Self>) {
        match initial_file {
            InitialFile::Scroll(repo_path) => {
                self.details.update(cx, |details, cx| details.reveal_file(repo_path, cx));
                self.scroll_to_file(repo_path, window, cx);
            }
            InitialFile::Revision(repo_path) => {
                self.details.update(cx, |details, cx| details.reveal_file(repo_path, cx));
                self.open_file_revision(repo_path, window, cx);
            }
            InitialFile::FullDiff(repo_path) => {
                self.details.update(cx, |details, cx| details.reveal_file(repo_path, cx));
                self.editor.update(cx, |editor, cx| {
                    editor.rhs_editor().update(cx, |editor, cx| editor.go_to_first_hunk(window, cx));
                });
            }
        }
    }

    /// Moves the diff's cursor to `repo_path` and scrolls its header to the
    /// top. The scroll is anchored inside the file, so files inserted above
    /// it while the diff is still loading don't push it out of view.
    fn scroll_to_file(&self, repo_path: &RepoPath, window: &mut Window, cx: &mut Context<Self>) {
        let path_key = PathKey::with_sort_prefix(FILE_NAMESPACE_SORT_PREFIX, repo_path.as_ref().clone());
        let Some(position) = self.multibuffer.read(cx).location_for_path(&path_key, cx) else {
            return;
        };
        self.editor.update(cx, |editor, cx| {
            editor.rhs_editor().update(cx, |editor, cx| {
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
                    s.select_ranges([position..position]);
                });
                let snapshot = editor.display_snapshot(cx);
                let header_rows =
                    if snapshot.buffer_snapshot().show_headers() { snapshot.buffer_header_height() } else { 0 };
                let scroll_anchor =
                    ScrollAnchor { anchor: position, offset: gpui::point(0., -ScrollOffset::from(header_rows)) };
                editor.set_scroll_anchor(scroll_anchor, window, cx);
            })
        });
        let focus_handle = self.editor.read(cx).rhs_editor().read(cx).focus_handle(cx);
        // Bring this tab forward, since the click may come from the sidebar of
        // another tab (e.g. a revision) in front of it. Deferred, because
        // activating the tab reads this view.
        let workspace = self.workspace.clone();
        let commit_view_id = cx.entity_id();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    let Some(pane) = workspace.pane_for_item_id(commit_view_id) else {
                        return;
                    };
                    workspace.reveal_pane(&pane, window, cx);
                    pane.update(cx, |pane, cx| {
                        let ix = pane.items().position(|item| item.item_id() == commit_view_id);
                        if let Some(ix) = ix {
                            pane.activate_item(ix, true, false, window, cx);
                        }
                    });
                })
                .ok();
            window.focus(&focus_handle, cx);
        });
    }

    /// Opens `repo_path`'s revision tab at its first hunk, the same as
    /// "Open File" on its diff excerpt, keeping the diff's cursor in sync.
    fn open_file_revision(&self, repo_path: &RepoPath, window: &mut Window, cx: &mut Context<Self>) {
        if !self.select_file(repo_path, window, cx) {
            return;
        }
        self.editor.update(cx, |editor, cx| {
            editor.rhs_editor().update(cx, |editor, cx| editor.open_excerpt_at_newest_cursor(window, cx))
        });
    }

    fn open_file_at_head(&self, file: &Arc<dyn language::File>, window: &mut Window, cx: &mut Context<Self>) {
        let repo_path = RepoPath::from_rel_path(file.path());
        open_file_in_project(&self.workspace, &self.repository, &repo_path, window, cx);
    }

    fn open_file_at_head_action(&mut self, _: &OpenFileAtHead, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self
            .editor
            .read(cx)
            .focused_editor()
            .read(cx)
            .active_buffer(cx)
            .and_then(|buffer| buffer.read(cx).file().cloned())
        else {
            return;
        };
        self.open_file_at_head(&file, window, cx);
    }

    fn apply_stash(workspace: &Workspace, window: &mut Window, cx: &mut App) {
        Self::stash_action(
            workspace,
            "Apply",
            window,
            cx,
            async move |repository, sha, stash, commit_view, workspace, cx| {
                let result = repository.update(cx, |repo, cx| {
                    if !stash_matches_index(sha, stash, repo) {
                        return Err(anyhow::anyhow!("Stash has changed, not applying"));
                    }
                    Ok(repo.stash_apply(Some(stash), cx))
                });

                match result {
                    Ok(task) => task.await?,
                    Err(err) => {
                        Self::close_commit_view(commit_view, workspace, cx).await?;
                        return Err(err);
                    }
                };
                Self::close_commit_view(commit_view, workspace, cx).await?;
                anyhow::Ok(())
            },
        );
    }

    fn pop_stash(workspace: &Workspace, window: &mut Window, cx: &mut App) {
        Self::stash_action(
            workspace,
            "Pop",
            window,
            cx,
            async move |repository, sha, stash, commit_view, workspace, cx| {
                let result = repository.update(cx, |repo, cx| {
                    if !stash_matches_index(sha, stash, repo) {
                        return Err(anyhow::anyhow!("Stash has changed, pop aborted"));
                    }
                    Ok(repo.stash_pop(Some(stash), cx))
                });

                match result {
                    Ok(task) => task.await?,
                    Err(err) => {
                        Self::close_commit_view(commit_view, workspace, cx).await?;
                        return Err(err);
                    }
                };
                Self::close_commit_view(commit_view, workspace, cx).await?;
                anyhow::Ok(())
            },
        );
    }

    fn remove_stash(workspace: &Workspace, window: &mut Window, cx: &mut App) {
        Self::stash_action(
            workspace,
            "Drop",
            window,
            cx,
            async move |repository, sha, stash, commit_view, workspace, cx| {
                let result = repository.update(cx, |repo, cx| {
                    if !stash_matches_index(sha, stash, repo) {
                        return Err(anyhow::anyhow!("Stash has changed, drop aborted"));
                    }
                    Ok(repo.stash_drop(Some(stash), cx))
                });

                match result {
                    Ok(task) => task.await??,
                    Err(err) => {
                        Self::close_commit_view(commit_view, workspace, cx).await?;
                        return Err(err);
                    }
                };
                Self::close_commit_view(commit_view, workspace, cx).await?;
                anyhow::Ok(())
            },
        );
    }

    fn stash_action<AsyncFn>(
        workspace: &Workspace,
        str_action: &str,
        window: &mut Window,
        cx: &mut App,
        callback: AsyncFn,
    ) where
        AsyncFn: AsyncFnOnce(
                Entity<Repository>,
                &SharedString,
                usize,
                Entity<CommitView>,
                WeakEntity<Workspace>,
                &mut AsyncWindowContext,
            ) -> anyhow::Result<()>
            + 'static,
    {
        let Some(commit_view) =
            workspace.shown_pane().read(cx).active_item().and_then(|item| item.downcast::<CommitView>())
        else {
            return;
        };
        let Some(stash) = commit_view.read(cx).stash else {
            return;
        };
        let sha = commit_view.read(cx).commit.sha.clone();
        let answer = window.prompt(
            PromptLevel::Info,
            &format!("{} stash@{{{}}}?", str_action, stash),
            None,
            &[str_action, "Cancel"],
            cx,
        );

        let workspace_weak = workspace.weak_handle();
        let commit_view_entity = commit_view;

        window
            .spawn(cx, async move |cx| {
                if answer.await != Ok(0) {
                    return anyhow::Ok(());
                }

                let Some(workspace) = workspace_weak.upgrade() else {
                    return Ok(());
                };

                let repo = workspace.update(cx, |workspace, cx| {
                    workspace.panel::<GitPanel>(cx).and_then(|p| p.read(cx).active_repository.clone())
                });

                let Some(repo) = repo else {
                    return Ok(());
                };

                callback(repo, &sha, stash, commit_view_entity, workspace_weak, cx).await?;
                anyhow::Ok(())
            })
            .detach_and_notify_err(workspace.weak_handle(), window, cx);
    }

    async fn close_commit_view(
        commit_view: Entity<CommitView>,
        workspace: WeakEntity<Workspace>,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<()> {
        workspace
            .update_in(cx, |workspace, window, cx| {
                let commit_view_id = commit_view.entity_id();
                let pane =
                    workspace.pane_for_item_id(commit_view_id).unwrap_or_else(|| workspace.active_pane().clone());
                pane.update(cx, |pane, cx| pane.close_item_by_id(commit_view_id, SaveIntent::Skip, window, cx))
            })?
            .await?;
        anyhow::Ok(())
    }
}

impl language::File for GitBlob {
    fn as_local(&self) -> Option<&dyn language::LocalFile> {
        None
    }

    fn disk_state(&self) -> DiskState {
        DiskState::Historic { was_deleted: self.is_deleted }
    }

    fn path(&self) -> &Arc<RelPath> {
        self.path.as_ref()
    }

    fn full_path(&self, _: &App) -> PathBuf {
        self.path.as_std_path().to_path_buf()
    }

    fn file_name<'a>(&'a self, _: &'a App) -> &'a str {
        self.display_name.as_ref()
    }

    fn worktree_id(&self, _: &App) -> WorktreeId {
        self.worktree_id
    }

    fn can_open(&self) -> bool {
        !self.is_binary
    }
}

/// Where a file is in the diff, its first part under its own path and the others right after it.
fn file_path_key(path: &RepoPath, part_number: usize) -> PathKey {
    let path = path.as_ref().clone();
    let path = match RelPath::from_unix_str(&part_number.to_string()) {
        Ok(part) if part_number > 1 => path.join(part).into(),
        _ => path,
    };
    PathKey::with_sort_prefix(FILE_NAMESPACE_SORT_PREFIX, path)
}

/// Builds `file`'s buffer, its diff against the parent commit and the ranges
/// of its hunks, or of everything for a `full_file`.
async fn load_commit_file(
    file: &CommitFile,
    part: Option<FilePart>,
    full_file: bool,
    short_sha: &str,
    repository: &Entity<Repository>,
    project: &Entity<Project>,
    language_registry: &Arc<LanguageRegistry>,
    mut cx: AsyncWindowContext,
) -> Result<LoadedCommitFile> {
    let is_binary = file.is_binary;
    let new_text =
        if is_binary { "(binary file not shown)".to_string() } else { file.new_text.clone().unwrap_or_default() };
    let old_text = if is_binary { None } else { file.old_text.clone() };
    let worktree_id = repository
        .read_with(&cx, |repository, cx| worktree_id_for_repo_path(repository, project.read(cx), &file.path, cx))
        .context("project has no worktrees")?;
    let file_name =
        file.path.file_name().map(|name| name.to_string()).unwrap_or_else(|| file.path.display().to_string());
    let blob = Arc::new(GitBlob {
        path: file.path.clone(),
        is_deleted: file.new_text.is_none(),
        is_binary,
        worktree_id,
        display_name: match &part {
            Some(part) => format!("{} - {file_name}", part.versions.newest().display_short()),
            None => format!("{short_sha} - {file_name}"),
        },
    }) as Arc<dyn language::File>;

    let buffer = build_buffer(new_text, blob, language_registry, &mut cx).await?;
    let buffer_diff = if is_binary {
        cx.update(|_, cx| {
            let snapshot = buffer.read(cx).snapshot();
            cx.new(|cx| {
                BufferDiff::new_unchanged(&snapshot, snapshot.language().cloned(), Some(language_registry.clone()), cx)
            })
        })?
    } else {
        build_buffer_diff(old_text, &buffer, language_registry, &mut cx).await?
    };

    let (path_key, excerpt_ranges) = cx.update(|_, cx| {
        let snapshot = buffer.read(cx).snapshot();
        let path_key = file_path_key(&file.path, part.as_ref().map_or(1, |part| part.number));
        let full_range = vec![Point::zero()..snapshot.max_point()];
        let excerpt_ranges = if is_binary || full_file {
            full_range
        } else {
            let diff_snapshot = buffer_diff.read(cx).snapshot(cx);
            let mut hunks = diff_snapshot.hunks(&snapshot).peekable();
            if hunks.peek().is_none() {
                full_range
            } else {
                hunks.map(|hunk| hunk.buffer_range.to_point(&snapshot)).collect()
            }
        };
        (path_key, excerpt_ranges)
    })?;

    let status_code = match (&file.old_text, &file.new_text) {
        (None, _) => StatusCode::Added,
        (_, None) => StatusCode::Deleted,
        _ => StatusCode::Modified,
    };
    let status =
        FileStatus::Tracked(TrackedStatus { index_status: status_code, worktree_status: StatusCode::Unmodified });

    Ok(LoadedCommitFile {
        repo_path: file.path.clone(),
        part,
        path_key,
        buffer,
        buffer_diff,
        excerpt_ranges,
        status,
        is_binary,
    })
}

pub(crate) async fn build_buffer(
    mut text: String,
    blob: Arc<dyn File>,
    language_registry: &Arc<language::LanguageRegistry>,
    cx: &mut AsyncWindowContext,
) -> Result<Entity<Buffer>> {
    let line_ending = LineEnding::detect(&text);
    LineEnding::normalize(&mut text);
    let text = Rope::from(text);
    let language = cx.update(|_, cx| language_registry.language_for_file(&blob, Some(&text), cx))?;
    let language = if let Some(language_id) = language {
        language_registry.load_language(language_id).await.ok().and_then(|e| e.log_err())
    } else {
        None
    };
    let buffer = cx.new(|cx| {
        let buffer = TextBuffer::new_normalized(cx.entity_id().as_non_zero_u64().into(), line_ending, text);
        let mut buffer = Buffer::build(buffer, Some(blob), Capability::ReadWrite, cx);
        buffer.set_language_registry(language_registry.clone());
        buffer.set_language_async(language, cx);
        buffer
    });
    Ok(buffer)
}

async fn build_buffer_diff(
    mut old_text: Option<String>,
    buffer: &Entity<Buffer>,
    language_registry: &Arc<LanguageRegistry>,
    cx: &mut AsyncWindowContext,
) -> Result<Entity<BufferDiff>> {
    if let Some(old_text) = &mut old_text {
        LineEnding::normalize(old_text);
    }

    let language = cx.update(|_, cx| buffer.read(cx).language().cloned())?;
    let buffer = cx.update(|_, cx| buffer.read(cx).snapshot())?;

    let diff = cx.new(|cx| BufferDiff::new(&buffer.text, language, Some(language_registry.clone()), cx));

    diff.update(cx, |diff, cx| {
        diff.set_base_text(old_text.map(|old_text| Arc::from(old_text.as_str())), buffer.text.clone(), cx)
    })
    .await;

    Ok(diff)
}

impl EventEmitter<EditorEvent> for CommitView {}

impl Focusable for CommitView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Item for CommitView {
    type Event = EditorEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::GitCommit).color(Color::Muted))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        tab_title(&self.commit, self.range.as_ref(), self.full_file.as_ref()).into()
    }

    fn tab_tooltip_content(&self, _: &App) -> Option<TabTooltipContent> {
        let short_sha = self.commit.sha.get(0..16).unwrap_or(&*self.commit.sha);
        let subject = self.commit.message.split('\n').next().unwrap();
        // A range is named by its ends, with how many commits it sums up.
        let (subject, short_sha) = match &self.range {
            Some(range) => (range.summary(), range.label(&self.commit.sha)),
            None => (subject.to_string(), short_sha.to_string()),
        };

        let path = self.full_file.as_ref().map(|path| SharedString::from(path.as_unix_str().to_string()));

        Some(TabTooltipContent::Custom(Box::new(Tooltip::element({
            move |_, _| {
                v_flex()
                    .children(path.clone().map(Label::new))
                    .child(Label::new(subject.clone()))
                    .child(Label::new(short_sha.clone()).color(Color::Muted).size(LabelSize::Small))
                    .into_any_element()
            }
        }))))
    }

    fn to_item_events(event: &EditorEvent, f: &mut dyn FnMut(ItemEvent)) {
        Editor::to_item_events(event, f)
    }

    fn deactivated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.deactivated(window, cx));
    }

    fn act_as_type<'a>(
        &'a self,
        type_id: TypeId,
        self_handle: &'a Entity<Self>,
        cx: &'a App,
    ) -> Option<gpui::AnyEntity> {
        if type_id == TypeId::of::<Self>() {
            Some(self_handle.clone().into())
        } else if type_id == TypeId::of::<SplittableEditor>() {
            Some(self.editor.clone().into())
        } else if type_id == TypeId::of::<Editor>() {
            Some(self.editor.read(cx).rhs_editor().clone().into())
        } else {
            None
        }
    }

    fn as_searchable(&self, _: &Entity<Self>, _: &App) -> Option<Box<dyn SearchableItemHandle>> {
        Some(Box::new(self.editor.clone()))
    }

    fn for_each_project_item(&self, cx: &App, f: &mut dyn FnMut(gpui::EntityId, &dyn project::ProjectItem)) {
        self.editor.read(cx).for_each_project_item(cx, f)
    }

    fn active_project_path(&self, cx: &App) -> Option<ProjectPath> {
        self.editor.read(cx).active_project_path(cx)
    }

    fn set_nav_history(&mut self, nav_history: ItemNavHistory, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.rhs_editor().update(cx, |editor, _| {
                editor.set_nav_history(Some(nav_history));
            });
        });
    }

    fn navigate(&mut self, data: Arc<dyn Any + Send>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.editor.update(cx, |editor, cx| editor.navigate(data, window, cx))
    }

    fn added_to_workspace(&mut self, workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.added_to_workspace(workspace, window, cx));
    }

    fn side_card(&self, _: &App) -> Option<AnyView> {
        Some(self.details.clone().into())
    }
}

impl Render for CommitView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_stash = self.stash.is_some();

        v_flex()
            .key_context(if is_stash { "StashDiff" } else { "CommitDiff" })
            .on_action(cx.listener(Self::open_file_at_head_action))
            .size_full()
            .bg(cx.theme().colors().editor_background)
            // By its files, not its text: a deleted file has none on the new side.
            .when(!self.multibuffer.read(cx).is_empty(), |this| {
                this.child(div().flex_grow(1.).child(self.editor.clone()))
            })
            .when(self.is_shallow_boundary, |this| this.child(self.render_shallow_boundary_notice(cx)))
    }
}

pub struct CommitViewToolbar {
    commit_view: Option<WeakEntity<CommitView>>,
    /// Re-renders the diff stat as the commit's files load in.
    _multibuffer_subscription: Option<Subscription>,
}

impl CommitViewToolbar {
    pub const fn new() -> Self {
        Self { commit_view: None, _multibuffer_subscription: None }
    }
}

impl Default for CommitViewToolbar {
    fn default() -> Self {
        Self::new()
    }
}

impl EventEmitter<ToolbarItemEvent> for CommitViewToolbar {}

impl Render for CommitViewToolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(commit_view) = self.commit_view.as_ref().and_then(|w| w.upgrade()) else {
            return div();
        };

        let commit_view_ref = commit_view.read(cx);
        let is_stash = commit_view_ref.stash.is_some();
        let sha_for_graph = commit_view_ref.commit.sha.to_string();
        let repo_id_for_graph = commit_view_ref.repository.read(cx).id.0;
        let multibuffer = commit_view_ref.multibuffer.read(cx);
        let (additions, deletions) = multibuffer.snapshot(cx).total_changed_lines();
        let is_multibuffer_empty = multibuffer.is_empty();
        let hunk_buttons = commit_view_ref.full_file.is_some().then(|| {
            let focus_handle = commit_view_ref.focus_handle(cx);
            let button = |id, icon, tooltip, action: Box<dyn Action>| {
                let focus_handle = focus_handle.clone();
                IconButton::new(id, icon)
                    .shape(ui::IconButtonShape::Square)
                    .tooltip(Tooltip::for_action_title_in(tooltip, action.as_ref(), &focus_handle))
                    .on_click(move |_, window, cx| {
                        focus_handle.focus(window, cx);
                        focus_handle.dispatch_action(action.as_ref(), window, cx);
                    })
            };
            [
                button("previous-hunk", IconName::ArrowUp, "Go to Previous Change", Box::new(GoToPreviousHunk)),
                button("next-hunk", IconName::ArrowDown, "Go to Next Change", Box::new(GoToHunk)),
            ]
        });

        h_flex()
            .gap_1()
            .when(!is_multibuffer_empty, |this| {
                this.child(DiffStat::new("commit-view-diff-stat", additions as usize, deletions as usize))
                    .child(Divider::vertical().mx_1())
            })
            .children(hunk_buttons.into_iter().flatten())
            .when(!is_stash, |this| {
                this.child(
                    IconButton::new("show-in-git-history", IconName::GitGraph)
                        .shape(ui::IconButtonShape::Square)
                        .tooltip(Tooltip::text("Show in Git History"))
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(
                                Box::new(OpenAtCommit { sha: sha_for_graph.clone(), repo_id: Some(repo_id_for_graph) }),
                                cx,
                            );
                        }),
                )
            })
    }
}

impl ToolbarItemView for CommitViewToolbar {
    fn set_active_pane_item(
        &mut self,
        active_pane_item: Option<&dyn ItemHandle>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> ToolbarItemLocation {
        if let Some(entity) = active_pane_item.and_then(|i| i.act_as::<CommitView>(cx)) {
            self.commit_view = Some(entity.downgrade());
            let multibuffer = entity.read(cx).multibuffer.clone();
            self._multibuffer_subscription = Some(cx.observe(&multibuffer, |_, _, cx| cx.notify()));
            return ToolbarItemLocation::PrimaryRight;
        }
        self.commit_view = None;
        self._multibuffer_subscription = None;
        ToolbarItemLocation::Hidden
    }
}

/// The file for a diff of one alone, then the commit, by its subject too where there is room, or the range
/// and how many commits it has.
fn tab_title(commit: &CommitDetails, range: Option<&CommitRange>, full_file: Option<&RepoPath>) -> String {
    let revision = range.map_or_else(|| short_revision(&commit.sha).to_string(), |range| range.label(&commit.sha));
    if let Some(path) = full_file {
        return format!("{} — {revision}", path.file_name().unwrap_or_default());
    }
    match range {
        Some(range) if range.is_compare || range.commits.is_empty() => revision,
        Some(range) => format!("{revision} — {}", range.summary()),
        None => {
            let subject = commit.message.lines().next().unwrap_or_default();
            format!("{revision} — {}", truncate_and_trailoff(subject, 20))
        }
    }
}

fn stash_matches_index(sha: &str, stash_index: usize, repo: &Repository) -> bool {
    repo.stash_entries.entries.get(stash_index).map(|entry| entry.oid.to_string() == sha).unwrap_or(false)
}

/// Whether a click on a file in the commit sidebar should open its revision
/// rather than scroll the commit view: the active tab shows this commit's
/// sidebar (`details_id`) but isn't the commit view itself. The side card is
/// only asked for when the active tab is another item: the commit view is
/// already being updated when its sidebar reports the click, so it can't be read.
fn shows_sidebar_beside_other_tab(
    active_item_id: EntityId,
    side_card_id: impl FnOnce() -> Option<EntityId>,
    commit_view_id: EntityId,
    details_id: EntityId,
) -> bool {
    active_item_id != commit_view_id && side_card_id() == Some(details_id)
}

#[cfg(test)]
mod tests {
    use editor::Addon;
    use git::repository::RepoPath;
    use gpui::WeakEntity;
    use project::git_store::CommitFile;
    use rustc_hash::FxHashMap;

    use super::CommitDetails;
    use super::CommitDiffAddon;
    use super::CommitRange;
    use super::FilePart;
    use super::FileVersions;
    use super::InitialFile;
    use super::file_load_order;
    use super::file_path_key;
    use super::join_renamed;
    use super::project_file_not_found_message;
    use super::shows_sidebar_beside_other_tab;
    use super::tab_title;
    use super::text_similarity;
    use crate::diff_versions::CommitVersions;

    fn commit_file(path: &str) -> CommitFile {
        CommitFile {
            path: RepoPath::new(path).unwrap(),
            old_text: Some("old".to_string()),
            new_text: Some("new".to_string()),
            is_binary: false,
            versions: None,
        }
    }

    #[test]
    fn test_shows_sidebar_beside_other_tab() {
        let [commit_view, details, revision, other_details] = [1u64, 2, 3, 4].map(gpui::EntityId::from);
        // A revision or preview showing this commit's sidebar opens revisions.
        assert!(shows_sidebar_beside_other_tab(revision, || Some(details), commit_view, details));
        // The commit view itself scrolls its diff, without reading its own side card.
        assert!(!shows_sidebar_beside_other_tab(
            commit_view,
            || panic!("the active commit view must not be read"),
            commit_view,
            details
        ));
        // Another commit's sidebar, or none, isn't this commit's.
        assert!(!shows_sidebar_beside_other_tab(revision, || Some(other_details), commit_view, details));
        assert!(!shows_sidebar_beside_other_tab(revision, || None, commit_view, details));
    }

    #[test]
    fn test_project_file_not_found_message() {
        let repo_path = RepoPath::new("crates/util/src/shell.rs").unwrap();
        assert_eq!(
            project_file_not_found_message(&repo_path),
            "crates/util/src/shell.rs is not in the project. It may have been moved or deleted."
        );
    }

    fn commit_diff_addon() -> CommitDiffAddon {
        let repository = WeakEntity::new_invalid();
        CommitDiffAddon {
            file_statuses: FxHashMap::default(),
            commit_view: WeakEntity::new_invalid(),
            is_full_file: false,
            versions: CommitVersions {
                repository,
                sha: String::new(),
                range: None,
                renamed: None,
                parts: FxHashMap::default(),
            },
        }
    }

    #[test]
    fn test_commit_diff_addon_open_file_label() {
        let addon = commit_diff_addon();
        assert_eq!(addon.open_file_label(), Some("Open Revision"));
    }

    #[test]
    fn test_commit_diff_addon_hides_project_file_actions() {
        let addon = commit_diff_addon();
        assert!(!addon.shows_project_file_actions());
    }

    #[test]
    fn test_initial_file_path() {
        let path = RepoPath::new("src/lib.rs").unwrap();
        assert_eq!(InitialFile::Scroll(path.clone()).path(), &path);
        assert_eq!(InitialFile::Revision(path.clone()).path(), &path);
        assert_eq!(InitialFile::FullDiff(path.clone()).path(), &path);
        assert_eq!(InitialFile::FullDiff(path.clone()).full_file(), Some(&path));
        assert_eq!(InitialFile::Scroll(path).full_file(), None);
    }

    #[test]
    fn test_tab_title() {
        let commit = CommitDetails {
            sha: "2222222222222222222222222222222222222222".into(),
            message: "sync_job: refactor, first row changes\n\nMore".into(),
            ..CommitDetails::default()
        };
        let older: git::Oid = "1111111111111111111111111111111111111111".parse().unwrap();
        let range = CommitRange { commits: vec![older; 3].into(), ..CommitRange::unloaded(older) };
        let path = RepoPath::new("src/core/pin.rs").unwrap();

        assert_eq!(tab_title(&commit, None, None), "2222222 — sync_job: refactor, …");
        assert_eq!(tab_title(&commit, Some(&range), None), "1111111..2222222 — 3 commits");
        assert_eq!(tab_title(&commit, None, Some(&path)), "pin.rs — 2222222");
        assert_eq!(tab_title(&commit, Some(&range), Some(&path)), "pin.rs — 1111111..2222222");
        let compared = CommitRange { is_compare: true, ..range };
        assert_eq!(tab_title(&commit, Some(&compared), None), "1111111 ↔ 2222222");
    }

    #[test]
    fn test_text_similarity() {
        assert_eq!(text_similarity("a\nb\n", "a\nb\n"), 1.);
        assert_eq!(text_similarity("a\nb\n", "b\nc\n"), 0.5);
        // A line counts as often as both have it.
        assert_eq!(text_similarity("a\na\na\na\n", "a\nb\nc\nd\n"), 0.25);
        assert_eq!(text_similarity("", ""), 0.);
    }

    #[test]
    fn test_join_renamed() {
        let file = |path: &str, old: Option<&str>, new: Option<&str>| CommitFile {
            path: RepoPath::new(path).unwrap(),
            old_text: old.map(str::to_string),
            new_text: new.map(str::to_string),
            is_binary: false,
            versions: None,
        };
        let files = [
            file("old.rs", Some("a\nb\nc\n"), None),
            file("gone.rs", Some("x\ny\nz\n"), None),
            file("new.rs", None, Some("a\nb\nd\n")),
            file("added.rs", None, Some("1\n2\n3\n")),
            file("changed.rs", Some("a\nb\nc\n"), Some("a\nb\n")),
        ];
        let joined = |path: &str| join_renamed(&files, &RepoPath::new(path).unwrap());
        // The same pair from either half.
        for path in ["old.rs", "new.rs"] {
            let (old_path, file) = joined(path).unwrap();
            assert_eq!(old_path.as_unix_str(), "old.rs");
            assert_eq!(file.path.as_unix_str(), "new.rs");
            assert_eq!(file.old_text.as_deref(), Some("a\nb\nc\n"));
            assert_eq!(file.new_text.as_deref(), Some("a\nb\nd\n"));
        }
        for path in ["gone.rs", "added.rs", "changed.rs", "missing.rs"] {
            assert!(joined(path).is_none(), "{path}");
        }

        let commits = |digits: &str| {
            let commits = digits.chars().map(|digit| digit.to_string().repeat(40).parse::<git::Oid>().unwrap());
            Some(FileVersions { commits: commits.collect(), has_merge: false })
        };
        // Edited, then renamed, then edited: from before the first commit to the last.
        let old = CommitFile { versions: commits("12"), ..file("old.rs", Some("a\nb\n"), None) };
        let new = CommitFile { versions: commits("23"), ..file("new.rs", None, Some("a\nc\n")) };
        let path = new.path.clone();
        let (_, joined) = join_renamed(&[new.clone(), old.clone()], &path).unwrap();
        assert_eq!(joined.versions, commits("123"));
        // In parts it is shown as it is.
        assert!(join_renamed(&[new.clone(), new, old], &path).is_none());
    }

    #[test]
    fn test_file_path_key_keeps_the_parts_of_a_file_together() {
        let key = |path: &str, part| file_path_key(&RepoPath::new(path).unwrap(), part);
        assert_eq!(key("a/b.rs", 1).path.as_unix_str(), "a/b.rs");
        assert!(key("a/b.rs", 1) < key("a/b.rs", 2));
        assert!(key("a/b.rs", 2) < key("a/c.rs", 1));
    }

    #[test]
    fn test_buffer_header_note_names_the_commits_of_a_part() {
        let mut addon = commit_diff_addon();
        let id = language::BufferId::new(1).unwrap();
        assert!(addon.buffer_header_note(id).is_none());
        let commits = std::iter::once("1".repeat(40).parse::<git::Oid>().unwrap()).collect();
        let part = FilePart { versions: FileVersions { commits, has_merge: false }, number: 1, count: 1 };
        addon.versions.parts.insert(id, part);
        assert_eq!(addon.buffer_header_note(id).unwrap().0, "1111111");
    }

    #[test]
    fn test_file_load_order() {
        let files = vec![commit_file("a.rs"), commit_file("b.rs"), commit_file("c.rs")];
        let b = RepoPath::new("b.rs").unwrap();
        let c = RepoPath::new("c.rs").unwrap();
        let missing = RepoPath::new("missing.rs").unwrap();

        assert_eq!(file_load_order(&files, None, None), vec![0, 1, 2]);
        assert_eq!(file_load_order(&files, None, Some(&c)), vec![2, 0, 1]);
        assert_eq!(file_load_order(&files, None, Some(&missing)), vec![0, 1, 2]);
        assert_eq!(file_load_order(&files, Some(&b), None), vec![1]);
        assert_eq!(file_load_order(&files, Some(&b), Some(&c)), vec![1]);
        assert!(file_load_order(&[], None, Some(&b)).is_empty());
    }
}
