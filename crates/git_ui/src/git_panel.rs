use std::any::Any;
use std::cell::Cell;
use std::future::Future;
use std::mem;
use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use ed_actions::DecreaseBufferFontSize;
use ed_actions::IncreaseBufferFontSize;
use ed_actions::ResetBufferFontSize;
use ed_actions::editor::MoveDown;
use ed_actions::editor::MoveUp;
use ed_actions::git::ViewStash;
use ed_actions::git_panel::Toggle;
use ed_actions::git_panel::ToggleFocus;
use ed_actions::workspace::CopyPath;
use ed_actions::workspace::CopyRelativePath;
use editor::Editor;
use editor::EditorElement;
use editor::EditorMode;
use editor::EditorStyle;
use editor::FullFileDiffOpener;
use editor::MultiBuffer;
use editor::MultiBufferOffset;
use editor::RewrapOptions;
use editor::SizingBehavior;
use editor::actions::Copy;
use editor::actions::Cut;
use editor::actions::Paste;
use editor::actions::SelectAll;
use file_icons::FileIcons;
use futures::channel::oneshot::Canceled;
use futures::future;
use git::Amend;
use git::Commit;
use git::DeleteUntrackedFiles;
use git::RestoreFile;
use git::RestoreTrackedFiles;
use git::Signoff;
use git::SkipHooks;
use git::StageAll;
use git::StashAll;
use git::StashApply;
use git::StashPop;
use git::StashStaged;
use git::StashTracked;
use git::ToggleCommitEditor;
use git::ToggleFillCommitEditor;
use git::ToggleStaged;
use git::UnstageAll;
use git::ViewFile;
use git::commit::ParsedCommitMessage;
use git::repository::BranchBeforePull;
use git::repository::CommitDetails;
use git::repository::CommitOptions;
use git::repository::FetchOptions;
use git::repository::GitCommitTemplate;
use git::repository::LogSource;
use git::repository::PushOptions;
use git::repository::RebaseAction;
use git::repository::Remote;
use git::repository::RemoteCommandOutput;
use git::repository::RepoPath;
use git::repository::ResetMode;
use git::repository::Upstream;
use git::repository::UpstreamTracking;
use git::stash::GitStash;
use git::status::DiffStat;
use git::status::FileStatus;
use git::status::StageStatus;
pub(crate) use git_ui_core::notifications::open_output;
pub(crate) use git_ui_core::notifications::show_error_toast;
use gpui::AbsoluteLength;
use gpui::Action;
use gpui::Anchor;
use gpui::AnyElement;
use gpui::AppContext as _;
use gpui::AsyncWindowContext;
use gpui::ClickEvent;
use gpui::ClipboardItem;
use gpui::DismissEvent;
use gpui::Empty;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::KeyContext;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::Pixels;
use gpui::Point;
use gpui::PromptLevel;
use gpui::ScrollStrategy;
use gpui::Subscription;
use gpui::Task;
use gpui::TaskExt;
use gpui::TextStyle;
use gpui::UniformListScrollHandle;
use gpui::WeakEntity;
use gpui::actions;
use gpui::anchored;
use gpui::deferred;
use gpui::uniform_list;
use itertools::Itertools;
use language::Buffer;
use language::File;
use menu;
use multi_buffer::ExcerptBoundaryInfo;
use notifications::status_toast::StatusToast;
use project::Project;
use project::ProjectPath;
use project::git_store::GitAccess;
use project::git_store::GitStoreEvent;
use project::git_store::Repository;
use project::git_store::RepositoryEvent;
use project::git_store::RepositoryId;
use project::git_store::pending_op;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
use settings::FolderIndicator;
use smallvec::SmallVec;
use strum::IntoEnumIterator;
use strum::VariantNames;
use theme::built_in::BUFFER_LINE_HEIGHT;
use time::OffsetDateTime;
use ui::ButtonLike;
use ui::Checkbox;
use ui::Chip;
use ui::ContextMenu;
use ui::ContextMenuEntry;
use ui::DocumentationSide;
use ui::ElevationIndex;
use ui::IndentGuideColors;
use ui::KeyBinding;
use ui::PopoverMenu;
use ui::PopoverMenuHandle;
use ui::ProjectEmptyState;
use ui::ScrollAxes;
use ui::Scrollbars;
use ui::SplitButton;
use ui::Tab;
use ui::Tooltip;
use ui::WithScrollbar;
use ui::font;
use ui::prelude::ActiveTheme;
use ui::prelude::App;
use ui::prelude::BorrowAppContext;
use ui::prelude::Button;
use ui::prelude::ButtonCommon;
use ui::prelude::ButtonSize;
use ui::prelude::ButtonStyle;
use ui::prelude::Clickable;
use ui::prelude::Color;
use ui::prelude::Context;
use ui::prelude::Disableable;
use ui::prelude::Div;
use ui::prelude::ElementId;
use ui::prelude::FluentBuilder;
use ui::prelude::Headline;
use ui::prelude::HeadlineSize;
use ui::prelude::Icon;
use ui::prelude::IconButton;
use ui::prelude::IconName;
use ui::prelude::IconPosition;
use ui::prelude::IconSize;
use ui::prelude::InteractiveElement;
use ui::prelude::IntoElement;
use ui::prelude::Label;
use ui::prelude::LabelCommon;
use ui::prelude::LabelSize;
use ui::prelude::ParentElement;
use ui::prelude::Rems;
use ui::prelude::Render;
use ui::prelude::SharedString;
use ui::prelude::StatefulInteractiveElement;
use ui::prelude::Styled;
use ui::prelude::StyledExt;
use ui::prelude::ToggleState;
use ui::prelude::Toggleable;
use ui::prelude::Window;
use ui::prelude::div;
use ui::prelude::h_flex;
use ui::prelude::px;
use ui::prelude::relative;
use ui::prelude::rems;
use ui::prelude::v_flex;
use util::ResultExt;
use util::markdown::MarkdownInlineCode;
use util::paths;
use workspace::Item;
use workspace::ModalView;
use workspace::OpenOptions;
use workspace::Workspace;
use workspace::dock::DockPosition;
use workspace::dock::Panel;
use workspace::dock::PanelEvent;
use workspace::dock::SIDEBAR_MIN_WIDTH;
use workspace::notifications::DetachAndPromptErr;
use workspace::notifications::NotifyTaskExt;

use crate::changelists::Changelists;
use crate::clone;
use crate::commit_actions::run_git;
use crate::commit_tooltip;
use crate::commit_tooltip::CommitTooltip;
use crate::commit_view::CommitView;
use crate::conflicts_modal::show_conflicts;
use crate::conflicts_modal::show_remaining;
use crate::file_grouping::ChangedFile;
use crate::file_grouping::FileGroup;
use crate::file_grouping::FileGrouping;
use crate::file_grouping::GlobalFileGrouping;
use crate::file_grouping::Modules;
use crate::file_grouping::file_count_label;
use crate::file_grouping::find_modules;
use crate::file_grouping::group_files;
use crate::git_graph;
use crate::git_graph::open_update_graph;
use crate::git_panel_view_options::GitPanelGroupBy;
use crate::git_panel_view_options::GitPanelSortBy;
use crate::git_panel_view_options::GitPanelViewOptions;
use crate::git_status_icon;
use crate::picker_prompt;
use crate::project_diff::DeployBranchDiff;
use crate::project_diff::Diff;
use crate::project_diff::ProjectDiff;
use crate::push_up_to::PushPlan;
use crate::push_up_to::show_refusal;
use crate::remote_output::RemoteAction;
use crate::remote_output::SuccessMessage;
use crate::remote_output::{self};
use crate::render_remote_button;
use crate::shelf;
use crate::shelf::ShelvedChangelist;
use crate::solo_diff_view::SoloDiffView;
use crate::staged_diff::StagedDiff;
use crate::text_prompt;
use crate::unstaged_diff::UnstagedDiff;

const GIT_PANEL_KEY: &str = "GitPanel";
const UPDATE_DEBOUNCE: Duration = Duration::from_millis(50);
const DEFAULT_WIDTH: Pixels = px(360.0);
/// Initial branch for `git init` when git has no `init.defaultBranch`.
const FALLBACK_BRANCH_NAME: &str = "main";
const NOTHING_NEW_TOAST_DURATION: Duration = Duration::from_secs(5);
// TODO: We should revise this part. It seems the indentation width is not aligned with the one in project panel
pub(crate) const TREE_INDENT: f32 = 16.0;
// Horizontal offset that aligns the tree indent guides with the row icon column.
pub(crate) const INDENT_GUIDE_LEFT_OFFSET: gpui::Pixels = gpui::px(19.);
/// Changed-file row height, shared with the Git History changed files list.
pub(crate) const LIST_ITEM_HEIGHT: Rems = rems(1.75);

actions!(
    git_panel,
    [
        /// Closes the git panel.
        Close,
        /// Opens the git panel menu.
        OpenMenu,
        /// Focuses on the commit message editor.
        FocusEditor,
        /// Focuses on the changes list.
        FocusChanges,
        /// Select next git panel menu item, and show it in the diff view
        NextEntry,
        /// Select previous git panel menu item, and show it in the diff view
        PreviousEntry,
        /// Select first git panel menu item, and show it in the diff view
        FirstEntry,
        /// Select last git panel menu item, and show it in the diff view
        LastEntry,
        /// Toggles automatic co-author suggestions.

        /// Sorts entries by path.
        SetSortByPath,
        /// Sorts entries by name.
        SetSortByName,
        /// Disables grouping entries by status.
        SetGroupByNone,
        /// Groups entries by status.
        SetGroupByStatus,
        /// Groups entries by staging state.
        SetGroupByStaging,
        /// Groups entries by changelist.
        SetGroupByChangelist,
        /// Creates a changelist.
        NewChangelist,
        /// Renames the selected row's changelist.
        EditChangelist,
        /// Deletes the selected row's changelist, moving its files to the active one.
        DeleteChangelist,
        /// Makes the selected row's changelist the one new changes go to.
        SetActiveChangelist,
        /// Moves the selected files to another changelist.
        MoveToChangelist,
        /// Shelves the selected files' changes.
        ShelveChanges,
        /// Groups the changed files by module, by folder or not at all, in turn.
        NextFileGrouping,
        /// Expands the selected entry to show its children.
        ExpandSelectedEntry,
        /// Collapses the selected entry to hide its children.
        CollapseSelectedEntry,
        /// View unstaged changes
        ViewUnstagedChanges,
        /// View staged changes
        ViewStagedChanges,
    ]
);

fn prompt<T>(msg: &str, detail: Option<&str>, window: &mut Window, cx: &mut App) -> Task<anyhow::Result<T>>
where
    T: IntoEnumIterator + VariantNames + 'static,
{
    let rx = window.prompt(PromptLevel::Info, msg, detail, T::VARIANTS, cx);
    cx.spawn(async move |_| Ok(T::iter().nth(rx.await?).unwrap()))
}

#[derive(strum::EnumIter, strum::VariantNames)]
#[strum(serialize_all = "title_case")]
enum DeleteCancel {
    Delete,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StashKind {
    All,
    Tracked,
    Staged,
}

impl StashKind {
    const fn title(self) -> &'static str {
        match self {
            StashKind::All => "Stash All",
            StashKind::Tracked => "Stash Tracked",
            StashKind::Staged => "Stash Staged",
        }
    }

    const fn error_action(self) -> &'static str {
        match self {
            StashKind::All => "stash",
            StashKind::Tracked => "stash tracked",
            StashKind::Staged => "stash staged",
        }
    }
}

/// Prompts for an optional stash name. Confirming with an empty editor stashes
/// without `--message`, letting git generate its usual "WIP on ..." description.
struct StashMessageModal {
    editor: Entity<Editor>,
    panel: WeakEntity<GitPanel>,
    kind: StashKind,
}

impl StashMessageModal {
    fn new(panel: WeakEntity<GitPanel>, kind: StashKind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Optionally provide a stash message", window, cx);
            editor
        });
        Self { editor, panel, kind }
    }

    fn cancel(&mut self, _: &menu::Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn confirm(&mut self, _: &menu::Confirm, _window: &mut Window, cx: &mut Context<Self>) {
        let message = self.editor.read(cx).text(cx).trim().to_owned();
        let message = (!message.is_empty()).then_some(message);
        let kind = self.kind;
        self.panel.update(cx, |panel, cx| panel.perform_stash(kind, message, cx)).ok();
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for StashMessageModal {}
impl ModalView for StashMessageModal {}
impl Focusable for StashMessageModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Render for StashMessageModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("StashMessageModal")
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::confirm))
            .elevation_2(cx)
            .w(rems(34.))
            .child(
                h_flex()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .w_full()
                    .gap_1p5()
                    .child(Icon::new(IconName::GitBranch).size(IconSize::XSmall))
                    .child(Headline::new(self.kind.title()).size(HeadlineSize::XSmall)),
            )
            .child(div().px_3().pb_3().w_full().child(self.editor.clone()))
    }
}

fn git_panel_context_menu(
    has_tracked_changes: bool,
    has_staged_tracked_changes: bool,
    has_staged_changes: bool,
    has_unstaged_changes: bool,
    has_new_changes: bool,
    has_stash_items: bool,
    can_stash: bool,
    group_by: GitPanelGroupBy,
    include_copy_paths: bool,
    focus_handle: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ContextMenu> {
    ContextMenu::build(window, cx, |context_menu, _, _| {
        context_menu
            .context(focus_handle.clone())
            .action("New Changelist…", NewChangelist.boxed_clone())
            .separator()
            .action_disabled_when(!has_unstaged_changes, "Stage All", StageAll.boxed_clone())
            .action_disabled_when(!has_staged_changes, "Unstage All", UnstageAll.boxed_clone())
            .action_disabled_when(!has_staged_tracked_changes, "Restore All Changes", RestoreTrackedFiles.boxed_clone())
            .separator()
            .action_disabled_when(
                !(can_stash && (has_new_changes || has_tracked_changes)),
                "Stash All",
                StashAll.boxed_clone(),
            )
            // Offer the stash variant that matches how the list is currently grouped,
            // so the menu mirrors the sections the user can actually see.
            .when(group_by == GitPanelGroupBy::Status, |context_menu| {
                context_menu.action_disabled_when(
                    !(can_stash && has_tracked_changes),
                    "Stash Tracked",
                    StashTracked.boxed_clone(),
                )
            })
            .when(group_by == GitPanelGroupBy::Staging, |context_menu| {
                context_menu.action_disabled_when(
                    !(can_stash && has_staged_changes),
                    "Stash Staged",
                    StashStaged.boxed_clone(),
                )
            })
            .action_disabled_when(!(can_stash && has_stash_items), "Stash Pop", StashPop.boxed_clone())
            .action("View Stash", ViewStash.boxed_clone())
            .when(include_copy_paths, |context_menu| {
                context_menu
                    .separator()
                    .action("Copy Path", CopyPath.boxed_clone())
                    .action("Copy Relative Path", CopyRelativePath.boxed_clone())
            })
            .separator()
            .action_disabled_when(
                !has_staged_tracked_changes,
                "Discard Tracked Changes",
                RestoreTrackedFiles.boxed_clone(),
            )
            .action_disabled_when(!has_new_changes, "Delete Untracked Files", DeleteUntrackedFiles.boxed_clone())
    })
}

fn git_panel_view_options_menu(focus_handle: FocusHandle, window: &mut Window, cx: &mut App) -> Entity<ContextMenu> {
    let view_options_menu_state = Rc::new(Cell::new(GitPanelViewOptions::get(cx)));

    ContextMenu::build_persistent(window, cx, move |context_menu, _, cx| {
        let state = view_options_menu_state.get();
        let grouping = FileGrouping::get(cx);

        context_menu
            .context(focus_handle.clone())
            .header("Group Files By")
            .map(|menu| {
                FileGrouping::ALL.into_iter().fold(menu, |menu, option| {
                    menu.item(
                        ContextMenuEntry::new(option.label())
                            .toggle(IconPosition::End, option == grouping)
                            .handler(move |_, cx| option.set(cx)),
                    )
                })
            })
            .when(grouping == FileGrouping::Flat, |this| {
                this.separator()
                    .header("Sort By")
                    .item({
                        let view_options_menu_state = view_options_menu_state.clone();
                        ContextMenuEntry::new("Path")
                            .toggle(IconPosition::End, state.sort_by == GitPanelSortBy::Path)
                            .handler(move |window, cx| {
                                view_options_menu_state
                                    .set(GitPanelViewOptions { sort_by: GitPanelSortBy::Path, ..state });
                                window.dispatch_action(Box::new(SetSortByPath), cx);
                            })
                    })
                    .item({
                        let view_options_menu_state = view_options_menu_state.clone();
                        ContextMenuEntry::new("Name")
                            .toggle(IconPosition::End, state.sort_by == GitPanelSortBy::Name)
                            .handler(move |window, cx| {
                                view_options_menu_state
                                    .set(GitPanelViewOptions { sort_by: GitPanelSortBy::Name, ..state });
                                window.dispatch_action(Box::new(SetSortByName), cx);
                            })
                    })
            })
            .separator()
            .header("Sections")
            .item({
                let view_options_menu_state = view_options_menu_state.clone();
                ContextMenuEntry::new("Changelists")
                    .toggle(IconPosition::End, state.group_by == GitPanelGroupBy::Changelist)
                    .handler(move |window, cx| {
                        if state.group_by != GitPanelGroupBy::Changelist {
                            view_options_menu_state
                                .set(GitPanelViewOptions { group_by: GitPanelGroupBy::Changelist, ..state });
                            window.dispatch_action(Box::new(SetGroupByChangelist), cx);
                        }
                    })
            })
            .item({
                let view_options_menu_state = view_options_menu_state.clone();
                ContextMenuEntry::new("None")
                    .toggle(IconPosition::End, state.group_by == GitPanelGroupBy::None)
                    .handler(move |window, cx| {
                        if state.group_by != GitPanelGroupBy::None {
                            view_options_menu_state
                                .set(GitPanelViewOptions { group_by: GitPanelGroupBy::None, ..state });
                            window.dispatch_action(Box::new(SetGroupByNone), cx);
                        }
                    })
            })
            .item({
                let view_options_menu_state = view_options_menu_state.clone();
                ContextMenuEntry::new("Tracked & Untracked")
                    .toggle(IconPosition::End, state.group_by == GitPanelGroupBy::Status)
                    .handler(move |window, cx| {
                        if state.group_by != GitPanelGroupBy::Status {
                            view_options_menu_state
                                .set(GitPanelViewOptions { group_by: GitPanelGroupBy::Status, ..state });
                            window.dispatch_action(Box::new(SetGroupByStatus), cx);
                        }
                    })
            })
            .item({
                let view_options_menu_state = view_options_menu_state.clone();
                ContextMenuEntry::new("Staged & Unstaged")
                    .toggle(IconPosition::End, state.group_by == GitPanelGroupBy::Staging)
                    .handler(move |window, cx| {
                        if state.group_by != GitPanelGroupBy::Staging {
                            view_options_menu_state
                                .set(GitPanelViewOptions { group_by: GitPanelGroupBy::Staging, ..state });
                            window.dispatch_action(Box::new(SetGroupByStaging), cx);
                        }
                    })
            })
    })
}

// We only allow a single remote operation at a time to avoid concurrent
// credential prompts and competing ref/working-tree updates.
#[derive(Clone, Copy)]
pub(crate) enum RemoteOperationKind {
    Fetch,
    Pull,
    Rebase,
    Push,
}

/// Opens a log tab of what `upstream` brought to a branch, if anything, and tells how many commits.
async fn show_new_commits(
    repo: &Entity<Repository>,
    workspace: &WeakEntity<Workspace>,
    before: BranchBeforePull,
    upstream: &str,
    cx: &mut AsyncWindowContext,
) -> Option<usize> {
    let commits = repo.read_with(cx, |repo, cx| repo.commits_between(before.head, upstream.to_string(), cx));
    let commits = commits.await.log_err()?;
    if let Some(newer) = commits.first() {
        let range = LogSource::Range { older: before.head, newer: *newer };
        let title = remote_output::update_title(upstream, before.updated_at);
        let repo_id = repo.read_with(cx, |repo, _| repo.id);
        workspace
            .update_in(cx, |workspace, window, cx| {
                open_update_graph(workspace, repo_id, range, title.into(), window, cx);
            })
            .ok();
    }
    Some(commits.len())
}

pub fn register(workspace: &mut Workspace) {
    workspace.register_action(|workspace, _: &ToggleFocus, window, cx| {
        workspace.toggle_panel_focus::<GitPanel>(window, cx);
    });
    workspace.register_action(|workspace, _: &Toggle, window, cx| {
        if !workspace.toggle_panel_focus::<GitPanel>(window, cx) {
            workspace.close_panel::<GitPanel>(window, cx);
        }
    });
    workspace.register_action(|workspace, _: &Commit, window, cx| {
        focus_commit_editor(workspace, false, window, cx);
    });
    workspace.register_action(|workspace, _: &Amend, window, cx| {
        focus_commit_editor(workspace, true, window, cx);
    });
    workspace.register_action(|workspace, _: &ToggleFillCommitEditor, window, cx| {
        if let Some(panel) = workspace.panel::<GitPanel>(cx) {
            panel.update(cx, |panel, cx| panel.toggle_fill_commit_editor(&ToggleFillCommitEditor, window, cx));
        }
    });
    workspace.register_action(|workspace, _: &ToggleCommitEditor, window, cx| {
        if let Some(panel) = workspace.panel::<GitPanel>(cx) {
            panel.update(cx, |panel, cx| panel.toggle_commit_editor(&ToggleCommitEditor, window, cx));
        }
    });
    workspace.register_action(|workspace, _: &git::Init, window, cx| {
        if let Some(panel) = workspace.panel::<GitPanel>(cx) {
            panel.update(cx, |panel, cx| panel.git_init(window, cx));
        }
    });
}

/// Handles `git::Commit` / `git::Amend` dispatched outside the commit editor:
/// opens the git panel and focuses its commit editor in the requested mode.
fn focus_commit_editor(workspace: &mut Workspace, amend: bool, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(git_panel) = workspace.panel::<GitPanel>(cx) else {
        return;
    };
    workspace.open_panel::<GitPanel>(window, cx);
    git_panel.update(cx, |git_panel, cx| {
        if amend {
            if git_panel.head_commit(cx).is_some() && !git_panel.amend_pending() {
                git_panel.set_amend_pending(true, cx);
                git_panel.load_last_commit_message(cx);
            }
        } else if git_panel.amend_pending() {
            git_panel.set_amend_pending(false, cx);
        }
        if git_panel.commit_editor_collapsed {
            git_panel.toggle_commit_editor(&ToggleCommitEditor, window, cx);
        }
        git_panel.focus_editor(&FocusEditor, window, cx);
    });
}

#[derive(Debug, Clone)]
pub enum Event {
    Focus,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Hash)]
enum Section {
    Conflict,
    /// A changelist, by id (`changelists.rs`).
    Changelist(u32),
    /// Untracked files, in the changelist grouping.
    Unversioned,
    Tracked,
    New,
    Staged,
    Unstaged,
}

#[derive(Debug, PartialEq, Eq, Clone)]
struct GitHeaderEntry {
    header: Section,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct ProjectedChangeEntry {
    section: Section,
    index: usize,
}

/// What clicking a staging control should do.
///
/// In the "staged & unstaged" grouping, a partially staged file appears in both the
/// "Staged" and "Unstaged" sections at once, so a row's meaning comes from
/// the section it is rendered in rather than from the file's own state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StageIntent {
    Stage,
    Unstage,
    Toggle,
}

impl StageIntent {
    const fn for_section(section: Section) -> Self {
        match section {
            Section::Staged => StageIntent::Unstage,
            Section::Unstaged => StageIntent::Stage,
            _ => StageIntent::Toggle,
        }
    }

    /// Resolves to a concrete direction (`true` = stage), consulting the
    /// current stage status only when no section dictates one.
    fn resolve_with(self, stage_status: impl FnOnce() -> StageStatus) -> bool {
        match self {
            StageIntent::Stage => true,
            StageIntent::Unstage => false,
            StageIntent::Toggle => match stage_status() {
                StageStatus::Staged => false,
                StageStatus::Unstaged | StageStatus::PartiallyStaged => true,
            },
        }
    }

    fn checkbox_state(self, entry_state: impl FnOnce() -> ToggleState) -> ToggleState {
        match self {
            StageIntent::Stage => ToggleState::Unselected,
            StageIntent::Unstage => ToggleState::Selected,
            StageIntent::Toggle => entry_state(),
        }
    }

    fn label(self, stage_status: impl FnOnce() -> StageStatus) -> &'static str {
        if self.resolve_with(stage_status) { "Stage" } else { "Unstage" }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffTarget {
    Uncommitted,
    Staged,
    Unstaged,
}

impl GitHeaderEntry {
    pub fn contains(&self, status_entry: &GitStatusEntry, repo: &Repository, changelists: &Changelists) -> bool {
        let this = &self.header;
        let status = status_entry.status;
        let is_conflict = || repo.had_conflict_on_last_merge_head_change(&status_entry.repo_path);
        match this {
            Section::Conflict => is_conflict(),
            Section::Changelist(id) => {
                !is_conflict()
                    && !status.is_untracked()
                    && changelists.list_of(status_entry.repo_path.as_unix_str()) == *id
            }
            Section::Unversioned => !is_conflict() && status.is_untracked(),
            Section::Tracked => !status.is_created(),
            Section::New => status.is_created(),
            // Conflicted files render only under the Conflict section, so the
            // Staged/Unstaged bulk operations must not sweep them up: "Unstage
            // All" would silently un-resolve conflicts, and "Stage All" would
            // silently mark them resolved.
            Section::Staged => {
                !repo.had_conflict_on_last_merge_head_change(&status_entry.repo_path)
                    && GitPanel::stage_status_for_entry(status_entry, repo).has_staged()
            }
            Section::Unstaged => {
                !repo.had_conflict_on_last_merge_head_change(&status_entry.repo_path)
                    && GitPanel::stage_status_for_entry(status_entry, repo).has_unstaged()
            }
        }
    }
    pub fn title(&self, changelists: &Changelists) -> SharedString {
        match self.header {
            Section::Changelist(id) => {
                changelists.get(id).map_or_else(|| SharedString::from("Changes"), |list| list.name.clone().into())
            }
            section => Self::fixed_title(section).into(),
        }
    }

    const fn fixed_title(section: Section) -> &'static str {
        match section {
            Section::Conflict => "Conflicts",
            Section::Changelist(_) => "Changes",
            Section::Unversioned => "Unversioned Files",
            Section::Tracked => "Tracked",
            Section::New => "Untracked",
            Section::Staged => "Staged",
            Section::Unstaged => "Unstaged",
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
enum GitListEntry {
    Status(GitStatusEntry),
    TreeStatus(GitTreeStatusEntry),
    Directory(GitTreeDirEntry),
    Header(GitHeaderEntry),
    EmptySection(Section),
}

impl GitListEntry {
    const fn status_entry(&self) -> Option<&GitStatusEntry> {
        match self {
            GitListEntry::Status(entry) => Some(entry),
            GitListEntry::TreeStatus(entry) => Some(&entry.entry),
            _ => None,
        }
    }

    const fn directory_entry(&self) -> Option<&GitTreeDirEntry> {
        match self {
            GitListEntry::Directory(entry) => Some(entry),
            _ => None,
        }
    }

    /// Returns the tree indentation depth for this entry.
    const fn depth(&self) -> usize {
        match self {
            GitListEntry::Directory(dir) => dir.depth,
            GitListEntry::TreeStatus(status) => status.depth,
            _ => 0,
        }
    }

    const fn is_selectable(&self) -> bool {
        matches!(self, GitListEntry::Status(_) | GitListEntry::TreeStatus(_) | GitListEntry::Directory(_))
    }

    const fn is_foldable(&self) -> bool {
        matches!(self, GitListEntry::Header(_) | GitListEntry::Directory(_))
    }

    const fn repo_path(&self) -> Option<&RepoPath> {
        match self {
            GitListEntry::Status(entry) => Some(&entry.repo_path),
            GitListEntry::TreeStatus(entry) => Some(&entry.entry.repo_path),
            GitListEntry::Directory(entry) => Some(&entry.key.path),
            GitListEntry::Header(_) | GitListEntry::EmptySection(_) => None,
        }
    }
}

/// The identity a row contributes to the multi-selection: files select by
/// repo path, directories select as a unit covering their descendants.
enum RowMark {
    File(RepoPath),
    Directory(TreeKey),
}

/// How deep files start in the list: one step in from the headers, when there are any.
const fn files_depth(group_by: GitPanelGroupBy) -> usize {
    match group_by {
        GitPanelGroupBy::None => 0,
        GitPanelGroupBy::Changelist | GitPanelGroupBy::Status | GitPanelGroupBy::Staging => 1,
    }
}

/// Identifies whether the current operation targets one file, one directory, or
/// multiple marked entries.
#[derive(Copy, Clone, PartialEq)]
enum SelectionTargetKind {
    File,
    Directory,
    Multiple,
}

/// A live shift-range gesture. Marks are recomputed as the base set plus
/// everything between the anchor and the cursor on every extension, so
/// reversing direction shrinks the range instead of growing it.
struct MarkRangeGesture {
    anchor_ix: usize,
    base_files: FxHashSet<RepoPath>,
    base_directories: FxHashSet<TreeKey>,
}

fn sections(entries: &[GitListEntry]) -> impl Iterator<Item = Section> + '_ {
    entries.iter().filter_map(|entry| if let GitListEntry::Header(header) = entry { Some(header.header) } else { None })
}

/// Of the rows that show, in display order, those that can be selected.
fn selectable_entries<'a>(
    entries: &'a [GitListEntry],
    visible: &'a [usize],
) -> impl DoubleEndedIterator<Item = usize> + 'a {
    visible.iter().copied().filter(|&ix| entries.get(ix).is_some_and(GitListEntry::is_selectable))
}

/// `from` itself may be folded away.
fn next_entry(entries: &[GitListEntry], visible: &[usize], from: usize) -> Option<usize> {
    selectable_entries(entries, visible).find(|&ix| ix > from)
}

fn previous_entry(entries: &[GitListEntry], visible: &[usize], from: usize) -> Option<usize> {
    selectable_entries(entries, visible).rfind(|&ix| ix < from)
}

/// Tracks, while walking `entries` in display order, whether the current row
/// sits inside a directory that is part of the multi-selection.
#[derive(Default)]
struct MarkedDirectoryCoverage {
    covering_depth: Option<usize>,
}

impl MarkedDirectoryCoverage {
    /// Feeds the next row in display order; returns whether that row is
    /// inside a marked directory.
    fn observe(&mut self, entry: &GitListEntry, marked_directories: &FxHashSet<TreeKey>) -> bool {
        let depth = match entry {
            GitListEntry::Header(_) => {
                self.covering_depth = None;
                return false;
            }
            GitListEntry::Directory(directory) => {
                if self.covers(directory.depth) {
                    return true;
                }
                self.covering_depth = marked_directories.contains(&directory.key).then_some(directory.depth);
                return false;
            }
            // Flat view has no directory rows.
            GitListEntry::Status(_) => return false,
            GitListEntry::TreeStatus(status) => status.depth,
            GitListEntry::EmptySection(_) => return false,
        };
        if self.covers(depth) {
            true
        } else {
            self.covering_depth = None;
            false
        }
    }

    fn covers(&self, depth: usize) -> bool {
        self.covering_depth.is_some_and(|covering_depth| depth > covering_depth)
    }
}

enum GitPanelViewMode {
    Flat,
    Tree(TreeViewState),
}

impl GitPanelViewMode {
    fn new(grouping: FileGrouping, expanded_dirs: FxHashMap<TreeKey, bool>) -> Self {
        match grouping {
            FileGrouping::Flat => GitPanelViewMode::Flat,
            FileGrouping::Module | FileGrouping::Directory => {
                GitPanelViewMode::Tree(TreeViewState { expanded_dirs, ..Default::default() })
            }
        }
    }

    const fn tree_state(&self) -> Option<&TreeViewState> {
        match self {
            GitPanelViewMode::Tree(state) => Some(state),
            GitPanelViewMode::Flat => None,
        }
    }

    const fn tree_state_mut(&mut self) -> Option<&mut TreeViewState> {
        match self {
            GitPanelViewMode::Tree(state) => Some(state),
            GitPanelViewMode::Flat => None,
        }
    }
}

#[derive(Default)]
struct TreeViewState {
    // Maps visible index to actual entry index.
    // Length equals the number of visible entries.
    // This is needed because some entries (like collapsed directories) may be hidden.
    logical_indices: Vec<usize>,
    expanded_dirs: FxHashMap<TreeKey, bool>,
    directory_descendants: FxHashMap<TreeKey, Vec<GitStatusEntry>>,
}

impl TreeViewState {
    fn set_all_expanded(&mut self, expanded: bool) {
        for is_expanded in self.expanded_dirs.values_mut() {
            *is_expanded = expanded;
        }
    }

    /// The rows of a section's files, and whether each shows.
    fn build_tree_entries(
        &mut self,
        section: Section,
        depth: usize,
        entries: Vec<GitStatusEntry>,
        modules: &Modules,
        seen_directories: &mut FxHashSet<TreeKey>,
    ) -> Vec<(GitListEntry, bool)> {
        let (groups, files) = group_files(entries, modules);
        self.flatten_groups(section, depth, groups, files, seen_directories)
    }

    fn flatten_groups(
        &mut self,
        section: Section,
        depth: usize,
        groups: Vec<FileGroup<GitStatusEntry>>,
        files: Vec<GitStatusEntry>,
        seen_directories: &mut FxHashSet<TreeKey>,
    ) -> Vec<(GitListEntry, bool)> {
        let mut rows = Vec::new();
        for group in groups {
            let key = TreeKey { section, path: group.path.clone() };
            let expanded = *self.expanded_dirs.entry(key.clone()).or_insert(true);
            seen_directories.insert(key.clone());
            self.directory_descendants.insert(key.clone(), group.all_files());
            let directory = GitTreeDirEntry {
                key,
                name: group.name.clone(),
                depth,
                expanded,
                file_count: group.file_count(),
                is_module: group.is_module,
            };
            rows.push((GitListEntry::Directory(directory), true));
            let children = self.flatten_groups(section, depth + 1, group.groups, group.files, seen_directories);
            rows.extend(children.into_iter().map(|(child, is_visible)| (child, is_visible && expanded)));
        }
        rows.extend(
            files.into_iter().map(|entry| (GitListEntry::TreeStatus(GitTreeStatusEntry { entry, depth }), true)),
        );
        rows
    }
}

/// The folders and modules the row at `ix` is in, innermost first.
fn ancestor_directories(entries: &[GitListEntry], ix: usize) -> Vec<TreeKey> {
    let Some(mut depth) = entries.get(ix).map(GitListEntry::depth) else {
        return Vec::new();
    };
    let mut ancestors = Vec::new();
    for entry in entries[..ix].iter().rev() {
        match entry {
            GitListEntry::Header(_) => break,
            GitListEntry::Directory(directory) if directory.depth < depth => {
                depth = directory.depth;
                ancestors.push(directory.key.clone());
            }
            _ => {}
        }
    }
    ancestors
}

/// What to ignore for the row of `folder`: the folder, or only the row's new files (`shown`) when it is the
/// whole repository or has new files that are in other modules.
fn ignorable_paths(folder: &RepoPath, shown: &[RepoPath], all_new: &[RepoPath]) -> Vec<(RepoPath, bool)> {
    let in_folder = all_new.iter().filter(|path| path.starts_with(folder)).count();
    if folder.is_empty() || in_folder > shown.len() {
        shown.iter().map(|path| (path.clone(), false)).collect()
    } else {
        vec![(folder.clone(), true)]
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
struct GitTreeStatusEntry {
    entry: GitStatusEntry,
    depth: usize,
}

#[derive(Debug, PartialEq, Eq, Clone, Hash)]
struct TreeKey {
    section: Section,
    path: RepoPath,
}

#[derive(Debug, PartialEq, Eq, Clone)]
struct GitTreeDirEntry {
    key: TreeKey,
    name: SharedString,
    depth: usize,
    expanded: bool,
    file_count: usize,
    is_module: bool,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct GitStatusEntry {
    pub(crate) repo_path: RepoPath,
    pub(crate) status: FileStatus,
    pub(crate) staging: StageStatus,
    pub(crate) diff_stat: Option<DiffStat>,
}

impl ChangedFile for GitStatusEntry {
    fn repo_path(&self) -> &RepoPath {
        &self.repo_path
    }
}

impl GitStatusEntry {
    fn display_name(&self) -> String {
        self.repo_path.file_name().map(|name| name.to_owned()).unwrap_or_else(|| self.repo_path.display().to_string())
    }

    fn parent_dir(&self) -> Option<String> {
        self.repo_path.parent().map(|parent| parent.display().to_string())
    }
}

struct GitPanelContextMenu {
    menu: Entity<ContextMenu>,
    position: Point<Pixels>,
    target_entry_index: Option<usize>,
    _subscription: Subscription,
}

pub struct GitPanel {
    pub(crate) active_repository: Option<Entity<Repository>>,
    pub(crate) commit_editor: Entity<Editor>,
    /// Whether the commit editor should fill the vertical height of the panel.
    commit_editor_expanded: bool,
    /// Whether the commit editor is hidden, leaving only the commit button row.
    commit_editor_collapsed: bool,
    /// Set once the user toggles the editor here, so an untouched workspace keeps
    /// following `git_panel.commit_editor` instead of pinning its first value.
    conflicted_count: usize,
    conflicted_staged_count: usize,

    entries: Vec<GitListEntry>,
    collapsed_sections: FxHashSet<Section>,
    view_mode: GitPanelViewMode,
    file_grouping: FileGrouping,
    /// What is collapsed in the groupings not shown now is kept too.
    expanded_dirs_by_grouping: FxHashMap<FileGrouping, FxHashMap<TreeKey, bool>>,
    /// The modules of the changed files listed in `modules_source`.
    modules: Modules,
    modules_source: Option<(RepositoryId, Vec<RepoPath>)>,
    load_modules_task: Task<()>,
    projected_entries_by_path: FxHashMap<RepoPath, SmallVec<[ProjectedChangeEntry; 2]>>,
    single_staged_entry: Option<GitStatusEntry>,
    single_tracked_entry: Option<GitStatusEntry>,
    focus_handle: FocusHandle,
    new_count: usize,
    entry_count: usize,
    changes_count: usize,
    diff_stat_total: DiffStat,
    new_staged_count: usize,
    pending_commit: Option<Task<()>>,
    pending_remote_operation: Option<RemoteOperationKind>,
    amend_pending: bool,
    original_commit_message: Option<String>,
    signoff_enabled: bool,
    skip_hooks_enabled: bool,
    pub(crate) project: Entity<Project>,
    scroll_handle: UniformListScrollHandle,
    max_width_item_index: Option<usize>,
    selected_entry: Option<usize>,
    marked_entries: FxHashSet<RepoPath>,
    marked_directories: FxHashSet<TreeKey>,
    mark_range_gesture: Option<MarkRangeGesture>,
    tracked_count: usize,
    tracked_staged_count: usize,
    section_file_counts: FxHashMap<Section, usize>,
    update_visible_entries_task: Task<()>,
    reopen_commit_buffer_task: Task<()>,
    pub(crate) workspace: WeakEntity<Workspace>,
    context_menu: Option<GitPanelContextMenu>,
    show_placeholders: bool,
    commit_template: Option<GitCommitTemplate>,
    bulk_staging: Option<BulkStaging>,
    stash_entries: GitStash,
    _commit_message_buffer_subscription: Option<Subscription>,
    git_access: Option<GitAccess>,
    commit_menu_handle: PopoverMenuHandle<ContextMenu>,
    changes_actions_menu_handle: PopoverMenuHandle<ContextMenu>,
    remote_action_menu_handle: PopoverMenuHandle<ContextMenu>,
    /// The active repository's changelists, saved to `repository_files.changelists`.
    changelists: Changelists,
    /// Where the active repository's changelists and shelf live; `None` without a repository.
    repository_files: Option<RepositoryFiles>,
    load_repository_files_task: Task<()>,
    tab: GitPanelTab,
    shelf: Vec<ShelvedChangelist>,
    expanded_shelves: FxHashSet<u64>,
    selected_shelf: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitPanelTab {
    Commit,
    Shelf,
}

struct RepositoryFiles {
    repo_id: RepositoryId,
    changelists: PathBuf,
    shelf: PathBuf,
    /// Until the saved changelists are read, they are neither synced nor saved.
    loaded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BulkStaging {
    repo_id: RepositoryId,
    anchor: RepoPath,
}

const MAX_PANEL_EDITOR_LINES: usize = 6;

pub(crate) fn commit_message_editor(
    commit_message_buffer: Entity<Buffer>,
    placeholder: Option<SharedString>,
    _project: Entity<Project>,
    in_panel: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Editor {
    let buffer = cx.new(|cx| MultiBuffer::singleton(commit_message_buffer, cx));
    let max_lines = if in_panel { MAX_PANEL_EDITOR_LINES } else { 18 };
    let mut commit_editor = Editor::new(
        EditorMode::AutoHeight { min_lines: max_lines, max_lines: Some(max_lines) },
        buffer,
        None,
        window,
        cx,
    );
    commit_editor.set_use_autoclose(false);
    commit_editor.set_show_gutter(false, cx);
    commit_editor.set_use_modal_editing(true);
    commit_editor.set_show_wrap_guides(false, cx);
    commit_editor.set_show_indent_guides(false, cx);
    let placeholder = placeholder.unwrap_or("Enter commit message".into());
    commit_editor.set_placeholder_text(&placeholder, window, cx);
    commit_editor.set_custom_context_menu(|editor, _point, window, cx| {
        let has_selection = editor.has_non_empty_selection(&editor.display_snapshot(cx));
        let focus_handle = editor.focus_handle(cx);

        Some(ContextMenu::build(window, cx, |menu, _, _| {
            menu.context(focus_handle)
                .action_disabled_when(!has_selection, "Cut", Box::new(Cut))
                .action_disabled_when(!has_selection, "Copy", Box::new(Copy))
                .action("Paste", Box::new(Paste))
        }))
    });
    commit_editor
}

const GIT_COMMIT_FONT_SIZE: Pixels = px(12.0);

/// In-memory zoom of the commit message font size, independent of UI and buffer zoom.
struct GitCommitFontSize(Pixels);

impl gpui::Global for GitCommitFontSize {}

fn git_commit_font_size(cx: &App) -> Pixels {
    cx.try_global::<GitCommitFontSize>().map_or(GIT_COMMIT_FONT_SIZE, |size| size.0)
}

impl GitPanel {
    fn new(workspace: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Entity<Self> {
        let project = workspace.project().clone();
        let git_store = project.read(cx).git_store().clone();
        let active_repository = project.read(cx).active_repository(cx);
        let signoff_enabled = false;
        let commit_editor_collapsed = false;
        let amend_pending = false;
        let original_commit_message = None;
        let initial_commit_message = String::new();

        cx.new(|cx| {
            let focus_handle = cx.focus_handle();
            cx.on_focus(&focus_handle, window, Self::focus_in).detach();

            let mut was_view_options = GitPanelViewOptions::get(cx);
            cx.observe_global_in::<GitPanelViewOptions>(window, move |this, window, cx| {
                let view_options = GitPanelViewOptions::get(cx);
                if view_options == was_view_options {
                    return;
                }
                this.bulk_staging.take();
                this.update_visible_entries(window, cx);
                was_view_options = view_options;
            })
            .detach();

            cx.observe_global_in::<GlobalFileGrouping>(window, Self::update_file_grouping).detach();

            cx.observe_global::<FileIcons>(|_, cx| {
                cx.notify();
            })
            .detach();

            // just to let us render a placeholder editor.
            // Once the active git repo is set, this buffer will be replaced.
            let temporary_buffer = cx.new(|cx| Buffer::local(initial_commit_message, cx));
            let commit_editor =
                cx.new(|cx| commit_message_editor(temporary_buffer, None, project.clone(), true, window, cx));

            let scroll_handle = UniformListScrollHandle::new();

            cx.subscribe_in(&git_store, window, move |this, _git_store, event, window, cx| match event {
                GitStoreEvent::RepositoryUpdated(
                    _,
                    RepositoryEvent::StatusesChanged | RepositoryEvent::HeadChanged,
                    true,
                )
                | GitStoreEvent::RepositoryAdded
                | GitStoreEvent::RepositoryRemoved(_)
                | GitStoreEvent::ActiveRepositoryChanged(_) => {
                    this.schedule_update(window, cx);
                }
                GitStoreEvent::GlobalConfigurationUpdated => {
                    this.git_access = None;
                    this.schedule_update(window, cx);
                }
                GitStoreEvent::IndexWriteError(error) => {
                    this.workspace
                        .update(cx, |workspace, cx| {
                            workspace.show_error(format!("{error}"), cx);
                        })
                        .ok();
                }
                GitStoreEvent::RepositoryUpdated(_, _, _) => {}
                GitStoreEvent::JobsUpdated | GitStoreEvent::ConflictsUpdated | GitStoreEvent::ActiveWorktreeChanged => {
                }
            })
            .detach();

            let mut this = Self {
                active_repository,
                commit_editor,
                commit_editor_expanded: false,
                commit_editor_collapsed,
                conflicted_count: 0,
                conflicted_staged_count: 0,

                entries: Vec::new(),
                collapsed_sections: FxHashSet::default(),
                view_mode: GitPanelViewMode::new(FileGrouping::get(cx), FxHashMap::default()),
                file_grouping: FileGrouping::get(cx),
                expanded_dirs_by_grouping: FxHashMap::default(),
                modules: Modules::new(),
                modules_source: None,
                load_modules_task: Task::ready(()),
                projected_entries_by_path: FxHashMap::default(),
                focus_handle,
                new_count: 0,
                new_staged_count: 0,
                changes_count: 0,
                diff_stat_total: DiffStat::default(),
                pending_commit: None,
                pending_remote_operation: None,
                amend_pending,
                original_commit_message,
                signoff_enabled,
                skip_hooks_enabled: false,
                single_staged_entry: None,
                single_tracked_entry: None,
                project,
                scroll_handle,
                max_width_item_index: None,
                selected_entry: None,
                marked_entries: FxHashSet::default(),
                marked_directories: FxHashSet::default(),
                mark_range_gesture: None,
                tracked_count: 0,
                tracked_staged_count: 0,
                section_file_counts: FxHashMap::default(),
                update_visible_entries_task: Task::ready(()),
                reopen_commit_buffer_task: Task::ready(()),
                show_placeholders: false,

                commit_template: None,
                context_menu: None,
                workspace: workspace.weak_handle(),
                entry_count: 0,
                bulk_staging: None,
                stash_entries: GitStash::default(),
                _commit_message_buffer_subscription: None,
                git_access: None,
                commit_menu_handle: PopoverMenuHandle::default(),
                changes_actions_menu_handle: PopoverMenuHandle::default(),
                remote_action_menu_handle: PopoverMenuHandle::default(),
                changelists: Changelists::default(),
                repository_files: None,
                load_repository_files_task: Task::ready(()),
                tab: GitPanelTab::Commit,
                shelf: Vec::new(),
                expanded_shelves: FxHashSet::default(),
                selected_shelf: None,
            };

            this.schedule_update(window, cx);
            this
        })
    }

    pub fn entry_by_path(&self, path: &RepoPath) -> Option<usize> {
        self.projected_entries_by_path.get(path)?.first().map(|entry| entry.index)
    }

    fn entry_by_path_in_section(&self, path: &RepoPath, section: Section) -> Option<usize> {
        self.projected_entries_by_path.get(path)?.iter().find(|entry| entry.section == section).map(|entry| entry.index)
    }

    fn has_marks(&self) -> bool {
        !self.marked_entries.is_empty() || !self.marked_directories.is_empty()
    }

    fn clear_marks(&mut self) {
        self.marked_entries.clear();
        self.marked_directories.clear();
        self.mark_range_gesture = None;
    }

    fn clear_marks_and_select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.clear_marks();
        self.selected_entry = Some(ix);
        cx.notify();
    }

    fn row_mark(&self, ix: usize) -> Option<RowMark> {
        match self.entries.get(ix)? {
            GitListEntry::Status(entry) => Some(RowMark::File(entry.repo_path.clone())),
            GitListEntry::TreeStatus(entry) => Some(RowMark::File(entry.entry.repo_path.clone())),
            GitListEntry::Directory(directory) => Some(RowMark::Directory(directory.key.clone())),
            GitListEntry::Header(_) => None,
            GitListEntry::EmptySection(_) => None,
        }
    }

    fn mark_row(&mut self, ix: usize) {
        match self.row_mark(ix) {
            Some(RowMark::File(path)) => {
                self.marked_entries.insert(path);
            }
            Some(RowMark::Directory(key)) => {
                self.marked_directories.insert(key);
            }
            None => {}
        }
    }

    fn toggle_mark(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.mark_range_gesture = None;
        if let Some(mark) = self.row_mark(ix) {
            if !self.has_marks()
                && let Some(previous) = self.selected_entry.filter(|&previous| previous != ix)
            {
                self.mark_row(previous);
            }
            match mark {
                RowMark::File(path) => {
                    if !self.marked_entries.remove(&path) {
                        self.marked_entries.insert(path);
                    }
                }
                RowMark::Directory(key) => {
                    if !self.marked_directories.remove(&key) {
                        self.marked_directories.insert(key);
                    }
                }
            }
        }
        self.selected_entry = Some(ix);
        cx.notify();
    }

    fn mark_range(&mut self, anchor_ix: usize, target_ix: usize) {
        let range = anchor_ix.min(target_ix)..=anchor_ix.max(target_ix);
        let entry_indices = self.visible_entry_indices().into_iter().filter(|ix| range.contains(ix));
        for ix in entry_indices {
            self.mark_row(ix);
        }
    }

    /// Every file in the multi-selection, in display order: files marked
    /// directly plus the descendants of marked directories.
    fn marked_file_entries(&self) -> Vec<GitStatusEntry> {
        let mut coverage = MarkedDirectoryCoverage::default();
        let mut marked = Vec::new();
        let mut seen_paths = FxHashSet::default();
        for entry in &self.entries {
            let covered = coverage.observe(entry, &self.marked_directories);
            if let Some(status_entry) = entry.status_entry()
                && (covered || self.marked_entries.contains(&status_entry.repo_path))
                && seen_paths.insert(status_entry.repo_path.clone())
            {
                marked.push(status_entry.clone());
            }
        }
        marked
    }

    fn selection_target_kind(&self) -> Option<SelectionTargetKind> {
        if self.use_selected_entry() {
            return match self.selected_entry.and_then(|ix| self.entries.get(ix)) {
                Some(GitListEntry::Status(_) | GitListEntry::TreeStatus(_)) => Some(SelectionTargetKind::File),
                Some(GitListEntry::Directory(_)) => Some(SelectionTargetKind::Directory),
                _ => None,
            };
        }

        match (self.marked_entries.len(), self.marked_directories.len()) {
            (0, 0) => None,
            (0, 1) => Some(SelectionTargetKind::Directory),
            (1, 0) => Some(SelectionTargetKind::File),
            _ => Some(SelectionTargetKind::Multiple),
        }
    }

    /// Returns whether activating the staging function for the current target
    /// should unstage its affected entries.
    fn should_unstage(&self, target_kind: SelectionTargetKind, entries: &[GitStatusEntry], cx: &App) -> bool {
        if entries.is_empty() {
            return false;
        }

        let Some(repo) = self.active_repository.as_ref().map(|repo| repo.read(cx)) else {
            return false;
        };

        let Some(ix) = self.selected_entry else {
            return false;
        };

        let Some(entry) = self.entries.get(ix) else {
            return false;
        };

        let stage_status = match target_kind {
            SelectionTargetKind::Multiple => {
                let all_staged =
                    entries.iter().all(|entry| Self::stage_status_for_entry(entry, repo).is_fully_staged());

                if all_staged { StageStatus::Staged } else { StageStatus::Unstaged }
            }
            SelectionTargetKind::File => {
                let Some(entry) = entry.status_entry() else {
                    return false;
                };

                Self::stage_status_for_entry(entry, repo)
            }
            SelectionTargetKind::Directory => {
                let Some(entry) = entry.directory_entry() else {
                    return false;
                };

                self.stage_status_for_directory(entry, repo)
            }
        };

        let stage_intent = self.stage_intent_for_entry_index(ix);
        !stage_intent.resolve_with(|| stage_status)
    }

    /// Determines whether file operations should use the currently selected
    /// entry or the marked entries.
    fn use_selected_entry(&self) -> bool {
        let marked_count = self.marked_entries.len() + self.marked_directories.len();
        let selected_is_marked = self.selected_entry.is_some_and(|index| self.row_is_marked(index));

        match marked_count {
            0 => true,
            1 => !selected_is_marked,
            _ => false,
        }
    }

    /// Checks whether the entry at `index` is explicitly marked.
    fn row_is_marked(&self, index: usize) -> bool {
        self.entries.get(index).is_some_and(|entry| match entry {
            GitListEntry::Status(entry) => self.marked_entries.contains(&entry.repo_path),
            GitListEntry::TreeStatus(entry) => self.marked_entries.contains(&entry.entry.repo_path),
            GitListEntry::Directory(entry) => self.marked_directories.contains(&entry.key),
            GitListEntry::Header(_) | GitListEntry::EmptySection(_) => false,
        })
    }

    /// The entries a file operation should act on: the marked set when a
    /// multi-selection exists, the selected entry otherwise. A single mark on
    /// another row does not override the selection, matching the project panel.
    fn effective_status_entries(&self) -> Vec<GitStatusEntry> {
        let entry = self.selected_entry.and_then(|ix| self.entries.get(ix));

        if self.use_selected_entry() {
            if let Some(status_entry) = entry.and_then(|entry| entry.status_entry()) {
                return vec![status_entry.clone()];
            }

            // If using the selected entry and it is a directory, we'll want to
            // return the directory's descendants instead.
            if entry.and_then(GitListEntry::directory_entry).is_some() {
                return self
                    .selected_entry
                    .and_then(|ix| self.directory_descendants(ix))
                    .map(|entries| entries.to_vec())
                    .unwrap_or_default();
            }
        }

        // Using `unique_by` allows us to deduplicate entries by `RepoPath`
        // ensuring that if a file is partially staged, meaning it shows up on
        // both "Staged" and "Unstaged" sections, we still report it as a single
        // entry and not two different ones.
        self.marked_file_entries().into_iter().unique_by(|entry| entry.repo_path.clone()).collect()
    }

    fn effective_repo_paths(&self) -> Vec<RepoPath> {
        let selected_index = self.selected_entry;
        let selected_path = self.get_selected_entry().and_then(GitListEntry::repo_path);
        if let Some(path) = selected_path {
            let selected_is_marked =
                selected_index.and_then(|index| self.row_mark(index)).is_some_and(|mark| match mark {
                    RowMark::File(path) => self.marked_entries.contains(&path),
                    RowMark::Directory(key) => self.marked_directories.contains(&key),
                });
            let mark_count = self.marked_entries.len() + self.marked_directories.len();
            if mark_count == 0 || mark_count == 1 && !selected_is_marked {
                return vec![path.clone()];
            }
        }

        let mut paths = Vec::new();
        let mut seen_paths = FxHashSet::default();
        for (index, entry) in self.entries.iter().enumerate() {
            let marked = match self.row_mark(index) {
                Some(RowMark::File(path)) => self.marked_entries.contains(&path),
                Some(RowMark::Directory(key)) => self.marked_directories.contains(&key),
                None => false,
            };
            if marked
                && let Some(path) = entry.repo_path()
                && seen_paths.insert(path.clone())
            {
                paths.push(path.clone());
            }
        }
        paths
    }

    fn cancel(&mut self, _: &menu::Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_marks() {
            self.clear_marks();
            cx.notify();
        } else {
            window.dispatch_action(Box::new(ToggleFocus), cx);
        }
    }

    /// Extends or shrinks the live shift-range: marks become the gesture's
    /// base set plus everything between the gesture's anchor and `target_ix`.
    /// `origin_ix` anchors a new gesture when none is active.
    fn apply_range_gesture(&mut self, origin_ix: usize, target_ix: usize) {
        if self.mark_range_gesture.is_none() {
            self.mark_range_gesture = Some(MarkRangeGesture {
                anchor_ix: origin_ix,
                base_files: self.marked_entries.clone(),
                base_directories: self.marked_directories.clone(),
            });
        }
        let Some(gesture) = &self.mark_range_gesture else {
            return;
        };
        let anchor_ix = gesture.anchor_ix;
        self.marked_entries = gesture.base_files.clone();
        self.marked_directories = gesture.base_directories.clone();
        self.mark_range(anchor_ix, target_ix);
    }

    pub fn select_entry_by_path(&mut self, path: ProjectPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(git_repo) = self.active_repository.as_ref() else {
            return;
        };

        let (repo_path, default_section) = {
            let repo = git_repo.read(cx);
            let Some(repo_path) = repo.project_path_to_repo_path(&path, cx) else {
                return;
            };

            let section = repo.status_for_path(&repo_path).map(|status| status.status).map(|status| {
                if GitPanelViewOptions::get(cx).group_by == GitPanelGroupBy::Staging {
                    if repo.had_conflict_on_last_merge_head_change(&repo_path) {
                        Section::Conflict
                    } else if status.staging().has_staged() {
                        Section::Staged
                    } else {
                        Section::Unstaged
                    }
                } else if repo.had_conflict_on_last_merge_head_change(&repo_path) {
                    Section::Conflict
                } else if status.is_created() {
                    Section::New
                } else {
                    Section::Tracked
                }
            });

            (repo_path, section)
        };
        let selected_section = self.selected_entry.and_then(|index| {
            let selected_entry = self.entries.get(index)?.status_entry()?;
            if selected_entry.repo_path == repo_path { self.section_for_entry_index(index) } else { None }
        });
        let section = selected_section.or(default_section);

        let index = |this: &Self| {
            section
                .and_then(|section| this.entry_by_path_in_section(&repo_path, section))
                .or_else(|| this.entry_by_path(&repo_path))
        };
        let Some(mut ix) = index(self) else {
            return;
        };

        let ancestors = ancestor_directories(&self.entries, ix);
        if let Some(tree_state) = self.view_mode.tree_state_mut()
            && ancestors.iter().any(|key| tree_state.expanded_dirs.get(key) == Some(&false))
        {
            tree_state.expanded_dirs.extend(ancestors.into_iter().map(|key| (key, true)));
            self.update_visible_entries(window, cx);
            let Some(rebuilt_ix) = index(self) else {
                return;
            };
            ix = rebuilt_ix;
        }

        self.selected_entry = Some(ix);
        self.scroll_to_selected_entry(cx);
    }

    fn dispatch_context(&self, window: &Window, cx: &Context<Self>) -> KeyContext {
        let mut dispatch_context = KeyContext::new_with_defaults();
        dispatch_context.add("GitPanel");

        if self.commit_editor.read(cx).is_focused(window) {
            dispatch_context.add("CommitEditor");
        } else if self.focus_handle.contains_focused(window, cx) || self.context_menu.is_some() {
            // Preserve the panel's list context while a context menu is open.
            // Its focus handle may not appear as a descendant of the panel
            // until the next frame, so `FocusHandle::contains_focused` would
            // return `false`.
            dispatch_context.add("menu");
            dispatch_context.add("ChangesList");
        }

        dispatch_context
    }

    fn close_panel(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(PanelEvent::Close);
    }

    fn focus_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.contains_focused(window, cx) {
            cx.emit(Event::Focus);
        }
    }

    fn scroll_to_selected_entry(&self, cx: &mut Context<Self>) {
        let Some(selected_entry) = self.selected_entry else {
            cx.notify();
            return;
        };

        if let Some(visible_index) = self.visible_entry_indices().iter().position(|&ix| ix == selected_entry) {
            self.scroll_handle.scroll_to_item(visible_index, ScrollStrategy::Center);
        }

        cx.notify();
    }

    fn expand_selected_entry(&mut self, _: &ExpandSelectedEntry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.get_selected_entry().cloned() else {
            return;
        };

        if let GitListEntry::Directory(dir_entry) = entry {
            if dir_entry.expanded {
                self.select_next(&menu::SelectNext, window, cx);
            } else {
                self.toggle_directory(&dir_entry.key, window, cx);
            }
        } else {
            self.select_next(&menu::SelectNext, window, cx);
        }
    }

    fn directory_entry_index(&self, key: &TreeKey) -> Option<usize> {
        self.entries.iter().position(|entry| entry.directory_entry().is_some_and(|directory| directory.key == *key))
    }

    /// Collapses the selected directory or its nearest expanded ancestor.
    ///
    /// If a file or collapsed directory is selected, walks up the tree to find,
    /// collapse, and select the nearest expanded directory.
    /// For other entry types, selects the previous entry.
    fn collapse_selected_entry(&mut self, _: &CollapseSelectedEntry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected_index) = self.selected_entry else {
            return;
        };

        let directory_key = match self.entries.get(selected_index) {
            Some(GitListEntry::Directory(directory)) if directory.expanded => Some(directory.key.clone()),
            _ => ancestor_directories(&self.entries, selected_index).into_iter().next(),
        };

        let Some(directory_key) = directory_key else {
            self.select_previous(&menu::SelectPrevious, window, cx);
            return;
        };

        self.toggle_directory(&directory_key, window, cx);

        if let Some(index) = self.directory_entry_index(&directory_key) {
            self.selected_entry = Some(index);
            self.scroll_to_selected_entry(cx);
        }
    }

    fn select_first(&mut self, _: &menu::SelectFirst, _window: &mut Window, cx: &mut Context<Self>) {
        let first_entry = selectable_entries(&self.entries, &self.visible_entry_indices()).next();

        if let Some(first_entry) = first_entry {
            self.mark_range_gesture = None;
            self.selected_entry = Some(first_entry);
            self.scroll_to_selected_entry(cx);
        }
    }

    fn select_previous(&mut self, _: &menu::SelectPrevious, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected_entry) = self.selected_entry else {
            return;
        };

        let candidate = previous_entry(&self.entries, &self.visible_entry_indices(), selected_entry);

        if window.modifiers().shift {
            let target_ix = candidate.unwrap_or(selected_entry);
            self.apply_range_gesture(selected_entry, target_ix);
        } else {
            self.mark_range_gesture = None;
        }
        let Some(candidate) = candidate else {
            return;
        };

        self.selected_entry = Some(candidate);
        self.scroll_to_selected_entry(cx);
    }

    fn select_next(&mut self, _: &menu::SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected_entry) = self.selected_entry else {
            return;
        };

        let candidate = next_entry(&self.entries, &self.visible_entry_indices(), selected_entry);

        if window.modifiers().shift {
            let target_ix = candidate.unwrap_or(selected_entry);
            self.apply_range_gesture(selected_entry, target_ix);
        } else {
            self.mark_range_gesture = None;
        }
        let Some(candidate) = candidate else {
            return;
        };

        self.selected_entry = Some(candidate);
        self.scroll_to_selected_entry(cx);
    }

    fn select_last(&mut self, _: &menu::SelectLast, _window: &mut Window, cx: &mut Context<Self>) {
        let last_entry = selectable_entries(&self.entries, &self.visible_entry_indices()).next_back();

        if let Some(last_entry) = last_entry {
            self.mark_range_gesture = None;
            self.selected_entry = Some(last_entry);
            self.scroll_to_selected_entry(cx);
        }
    }

    /// Show diff view at selected entry, only if the diff view is open
    fn move_diff_to_entry(&self, window: &mut Window, cx: &mut Context<Self>) {
        (|| {
            let workspace = self.workspace.upgrade()?;
            let selected_index = self.selected_entry?;
            let entry = self.entries.get(selected_index)?.status_entry()?.clone();
            let target = Self::diff_target_for_section(self.section_for_entry_index(selected_index));

            match target {
                DiffTarget::Staged => {
                    if let Some(staged_diff) = workspace.read(cx).item_of_type::<StagedDiff>(cx) {
                        staged_diff.update(cx, |staged_diff, cx| {
                            staged_diff.move_to_entry(entry, window, cx);
                        });
                    }
                }
                DiffTarget::Unstaged => {
                    if let Some(unstaged_diff) = workspace.read(cx).item_of_type::<UnstagedDiff>(cx) {
                        unstaged_diff.update(cx, |unstaged_diff, cx| {
                            unstaged_diff.move_to_entry(entry, window, cx);
                        });
                    }
                }
                DiffTarget::Uncommitted => {
                    if let Some(project_diff) = workspace.read(cx).item_of_type::<ProjectDiff>(cx) {
                        project_diff.update(cx, |project_diff, cx| {
                            project_diff.move_to_entry(entry, window, cx);
                        });
                    }
                }
            }

            Some(())
        })();
    }

    fn first_entry(&mut self, _: &FirstEntry, window: &mut Window, cx: &mut Context<Self>) {
        self.select_first(&menu::SelectFirst, window, cx);
        self.move_diff_to_entry(window, cx);
    }

    fn last_entry(&mut self, _: &LastEntry, window: &mut Window, cx: &mut Context<Self>) {
        self.select_last(&menu::SelectLast, window, cx);
        self.move_diff_to_entry(window, cx);
    }

    fn next_entry(&mut self, _: &NextEntry, window: &mut Window, cx: &mut Context<Self>) {
        self.select_next(&menu::SelectNext, window, cx);
        self.move_diff_to_entry(window, cx);
    }

    fn previous_entry(&mut self, _: &PreviousEntry, window: &mut Window, cx: &mut Context<Self>) {
        self.select_previous(&menu::SelectPrevious, window, cx);
        self.move_diff_to_entry(window, cx);
    }

    fn focus_editor(&mut self, _: &FocusEditor, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_editor.update(cx, |editor, cx| {
            window.focus(&editor.focus_handle(cx), cx);
        });
        cx.notify();
    }

    fn select_first_entry_if_none(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let have_entries = self
            .active_repository
            .as_ref()
            .is_some_and(|active_repository| active_repository.read(cx).status_summary().count > 0);
        if have_entries && self.selected_entry.is_none() {
            self.select_first(&menu::SelectFirst, window, cx);
        }
    }

    fn select_last_entry_if_out_of_bounds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(idx) = self.selected_entry
            && idx >= self.entries.len()
        {
            self.select_last(&menu::SelectLast, window, cx);
        }
    }

    fn focus_changes_list(&mut self, _: &FocusChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        self.select_first_entry_if_none(window, cx);
    }

    fn get_selected_entry(&self) -> Option<&GitListEntry> {
        self.selected_entry.and_then(|i| self.entries.get(i))
    }

    fn change_entries_by_path(&self) -> impl Iterator<Item = &GitStatusEntry> {
        // A grouping can project one changed file into multiple list rows.
        self.entries.iter().filter_map(GitListEntry::status_entry).unique_by(|entry| entry.repo_path.clone())
    }

    fn directory_descendants(&self, entry_index: usize) -> Option<&[GitStatusEntry]> {
        let GitListEntry::Directory(directory) = self.entries.get(entry_index)? else {
            return None;
        };

        self.view_mode.tree_state()?.directory_descendants.get(&directory.key).map(Vec::as_slice)
    }

    /// Returns the list of entries that are children of the directory where the
    /// context menu is deployed, if deployed.
    fn directory_context_descendants(&self) -> Option<&[GitStatusEntry]> {
        let entry_index = self.context_menu.as_ref()?.target_entry_index?;
        self.directory_descendants(entry_index)
    }

    const fn is_staged_tracked(entry: &GitStatusEntry) -> bool {
        !entry.status.is_created() && entry.staging.has_staged()
    }

    fn contains_staged_tracked_entry<'a>(entries: impl IntoIterator<Item = &'a GitStatusEntry>) -> bool {
        entries.into_iter().any(Self::is_staged_tracked)
    }

    fn staged_tracked_entries<'a>(entries: impl IntoIterator<Item = &'a GitStatusEntry>) -> Vec<GitStatusEntry> {
        entries.into_iter().filter(|entry| Self::is_staged_tracked(entry)).cloned().collect()
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection_target_kind() == Some(SelectionTargetKind::Directory)
            && let Some(GitListEntry::Directory(dir_entry)) =
                self.selected_entry.and_then(|i| self.entries.get(i)).cloned()
        {
            self.toggle_directory(&dir_entry.key, window, cx);
            return;
        }
        self.open_full_file_diffs(window, cx);
    }

    fn open_diff(&mut self, _: &menu::SecondaryConfirm, window: &mut Window, cx: &mut Context<Self>) {
        (|| {
            let selected_index = self.selected_entry?;
            let entry = self.entries.get(selected_index)?.status_entry()?;
            let workspace = self.workspace.upgrade()?;
            let git_repo = self.active_repository.as_ref()?;
            let target = Self::diff_target_for_section(self.section_for_entry_index(selected_index));

            if target == DiffTarget::Uncommitted
                && let Some(project_diff) = workspace.read(cx).active_item_as::<ProjectDiff>(cx)
                && let Some(project_path) = project_diff.read(cx).active_project_path(cx)
                && Some(&entry.repo_path) == git_repo.read(cx).project_path_to_repo_path(&project_path, cx).as_ref()
            {
                project_diff.focus_handle(cx).focus(window, cx);
                project_diff.update(cx, |project_diff, cx| project_diff.autoscroll(cx));
                return None;
            };

            self.workspace
                .update(cx, |workspace, cx| match target {
                    DiffTarget::Uncommitted => {
                        ProjectDiff::deploy_at(workspace, Some(entry.clone()), window, cx);
                    }
                    DiffTarget::Staged => {
                        StagedDiff::deploy_at(workspace, Some(entry.clone()), window, cx);
                    }
                    DiffTarget::Unstaged => {
                        UnstagedDiff::deploy_at(workspace, Some(entry.clone()), window, cx);
                    }
                })
                .ok();
            self.focus_handle.focus(window, cx);

            Some(())
        })();
    }

    fn open_full_file_diffs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repository) = self.active_repository.clone() else {
            return;
        };
        for entry in self.effective_status_entries() {
            SoloDiffView::open_or_focus(entry.repo_path, repository.clone(), self.workspace.clone(), window, cx)
                .detach_and_notify_err(self.workspace.clone(), window, cx);
        }
    }

    fn view_file(&mut self, _: &ViewFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repository) = self.active_repository.as_ref() else {
            return;
        };
        let project_paths = self
            .effective_status_entries()
            .iter()
            .filter_map(|entry| repository.read(cx).repo_path_to_project_path(&entry.repo_path, cx))
            .collect::<Vec<_>>();

        for project_path in project_paths {
            self.workspace
                .update(cx, |workspace, cx| {
                    workspace
                        .open_path_preview(project_path, None, false, false, true, window, cx)
                        .detach_and_notify_err(self.workspace.clone(), window, cx);
                })
                .log_err();
        }
    }

    fn view_file_history(&mut self, _: &git::FileHistory, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.effective_status_entries();
        if entries.len() <= 1 {
            cx.propagate();
            return;
        }
        let Some(repository) = self.active_repository.as_ref() else {
            return;
        };
        let repository_id = repository.read(cx).id;
        let git_store = self.project.read(cx).git_store().clone();
        self.workspace
            .update(cx, |workspace, cx| {
                for entry in entries {
                    if !entry.status.is_created() {
                        git_graph::open_or_reuse_graph(
                            workspace,
                            repository_id,
                            git_store.clone(),
                            LogSource::Path(entry.repo_path),
                            None,
                            window,
                            cx,
                        );
                    }
                }
            })
            .log_err();
        cx.stop_propagation();
    }

    fn copy_path(&mut self, _: &CopyPath, _: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.active_repository.as_ref() else {
            cx.propagate();
            return;
        };
        let paths = self.effective_repo_paths();
        if paths.is_empty() {
            cx.propagate();
            return;
        }
        let repo = repo.read(cx);
        cx.write_to_clipboard(ClipboardItem::new_string(
            paths.into_iter().map(|path| repo.repo_path_to_abs_path(&path).to_string_lossy().into_owned()).join("\n"),
        ));
    }

    fn copy_relative_path(&mut self, _: &CopyRelativePath, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.effective_repo_paths();
        if paths.is_empty() {
            cx.propagate();
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            paths.into_iter().map(|path| path.display().to_string()).join("\n"),
        ));
    }

    fn open_selected_entry_on_click(&mut self, is_double_click: bool, window: &mut Window, cx: &mut Context<Self>) {
        if is_double_click {
            self.open_full_file_diffs(window, cx);
        } else {
            self.open_diff(&menu::SecondaryConfirm, window, cx);
            self.focus_handle.focus(window, cx);
        }
    }

    fn revert_selected(&mut self, action: &RestoreFile, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.effective_status_entries();
        self.revert_entries(entries, action.skip_prompt, window, cx);
    }

    /// The paths to ignore for the selected entry, and whether each is a directory: none unless everything it
    /// stands for is newly created.
    fn selected_ignorable_entry(&self) -> Option<Vec<(RepoPath, bool)>> {
        let selected_index = self.selected_entry?;
        let list_entry = self.entries.get(selected_index)?;

        if let Some(directory) = list_entry.directory_entry() {
            let descendants = self.directory_descendants(selected_index)?;
            let new_paths = |entries: &mut dyn Iterator<Item = &GitStatusEntry>| -> Vec<RepoPath> {
                entries.filter(|entry| entry.status.is_created()).map(|entry| entry.repo_path.clone()).collect()
            };
            let shown = new_paths(&mut descendants.iter());
            (shown.len() == descendants.len())
                .then(|| ignorable_paths(&directory.key.path, &shown, &new_paths(&mut self.change_entries_by_path())))
        } else {
            let entry = list_entry.status_entry()?;
            entry.status.is_created().then(|| vec![(entry.repo_path.clone(), false)])
        }
    }

    fn selected_ignorable_paths(&self) -> Vec<(RepoPath, bool)> {
        if self.selection_target_kind() == Some(SelectionTargetKind::Multiple) {
            let entries = self.effective_status_entries();
            if entries.iter().any(|entry| !entry.status.is_created()) {
                return Vec::new();
            }
            entries.into_iter().map(|entry| (entry.repo_path, false)).collect()
        } else {
            self.selected_ignorable_entry().unwrap_or_default()
        }
    }

    fn add_to_gitignore(&mut self, _: &git::AddToGitignore, _window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_ignorable_paths();
        if paths.is_empty() {
            return;
        }

        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };

        let receivers = active_repository.update(cx, |repo, _| {
            paths.iter().map(|(repo_path, is_dir)| repo.add_path_to_gitignore(repo_path, *is_dir)).collect::<Vec<_>>()
        });

        for receiver in receivers {
            let workspace = self.workspace.clone();
            cx.spawn(async move |_, cx| {
                if let Err(error) = receiver.await?
                    && let Some(workspace) = workspace.upgrade()
                {
                    cx.update(|cx| {
                        show_error_toast(workspace, "add to .gitignore", error, cx);
                    });
                }
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
        }
    }

    fn add_to_git_info_exclude(&mut self, _: &git::AddToGitInfoExclude, _window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_ignorable_paths();
        if paths.is_empty() {
            return;
        }

        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };

        let receivers = active_repository.update(cx, |repo, _| {
            paths
                .iter()
                .map(|(repo_path, is_dir)| repo.add_path_to_git_info_exclude(repo_path, *is_dir))
                .collect::<Vec<_>>()
        });

        for receiver in receivers {
            let workspace = self.workspace.clone();
            cx.spawn(async move |_, cx| {
                if let Err(error) = receiver.await?
                    && let Some(workspace) = workspace.upgrade()
                {
                    cx.update(|cx| {
                        show_error_toast(workspace, "add to .git/info/exclude", error, cx);
                    });
                }
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
        }
    }

    fn revert_entries(
        &self,
        entries: Vec<GitStatusEntry>,
        skip_prompt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if entries.is_empty() {
            return;
        }

        (|| {
            let active_repo = self.active_repository.clone()?;
            let workspace = self.workspace.clone();

            let staged =
                entries.iter().filter(|entry| entry.status.staging().has_staged()).cloned().collect::<Vec<_>>();

            let (tracked, untracked): (Vec<_>, Vec<_>) =
                entries.into_iter().partition(|entry| !entry.status.is_created());

            let prompt = if skip_prompt {
                None
            } else if tracked.len() + untracked.len() == 1 {
                let entry = tracked.first().or_else(|| untracked.first())?;

                let (message, confirm_text) = if entry.status.is_deleted() {
                    ("Are you sure you want to restore ", "Restore File")
                } else if entry.status.is_created() {
                    ("Do you want to delete ", "Delete")
                } else {
                    ("Are you sure you want to discard changes to ", "Discard Changes")
                };

                Some(window.prompt(
                    PromptLevel::Warning,
                    &format!(
                        "{}{}?",
                        message,
                        MarkdownInlineCode(entry.repo_path.file_name().unwrap_or(entry.repo_path.display().as_ref()))
                    ),
                    None,
                    &[confirm_text, "Cancel"],
                    cx,
                ))
            } else {
                let (message, confirm_text) = bulk_revert_prompt(tracked.len(), untracked.len())?;

                Some(window.prompt(PromptLevel::Warning, &message, None, &[confirm_text, "Cancel"], cx))
            };

            // Resolve paths NOW, before entering async context.
            let paths = untracked
                .iter()
                .filter_map(|entry| active_repo.read(cx).repo_path_to_project_path(&entry.repo_path, cx))
                .collect::<Vec<_>>();

            cx.spawn_in(window, async move |this, cx| {
                if let Some(prompt) = prompt
                    && prompt.await? != 0
                {
                    return Ok(());
                }

                if !staged.is_empty() || !tracked.is_empty() {
                    this.update_in(cx, |this, window, cx| {
                        if !staged.is_empty() {
                            this.change_file_stage(false, staged, cx);
                        }

                        if !tracked.is_empty() {
                            this.perform_checkout(tracked, window, cx);
                        }
                    })?;
                }

                for path in paths {
                    let task = workspace.update(cx, |workspace, cx| {
                        workspace.project().update(cx, |project, cx| project.trash_file(path, cx))
                    })?;

                    if let Some(task) = task {
                        task.await?;
                    }
                }

                Ok(())
            })
            .detach_and_prompt_err("Failed to revert changes", window, cx, |e| Some(format!("{e}")));

            Some(())
        })();
    }

    fn perform_checkout(&self, entries: Vec<GitStatusEntry>, window: &Window, cx: &Context<Self>) {
        let workspace = self.workspace.clone();
        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };

        let task = cx.spawn_in(window, async move |this, cx| {
            let tasks: Vec<_> = workspace.update(cx, |workspace, cx| {
                workspace.project().update(cx, |project, cx| {
                    entries
                        .iter()
                        .filter_map(|entry| {
                            let path = active_repository.read(cx).repo_path_to_project_path(&entry.repo_path, cx)?;
                            Some(project.open_buffer(path, cx))
                        })
                        .collect()
                })
            })?;

            let buffers = future::join_all(tasks).await;

            this.update_in(cx, |this, window, cx| {
                let task = active_repository.update(cx, |repo, cx| {
                    repo.checkout_files("HEAD", entries.into_iter().map(|entries| entries.repo_path).collect(), cx)
                });
                this.update_visible_entries(window, cx);
                cx.notify();
                task
            })?
            .await?;

            let tasks: Vec<_> = cx.update(|_, cx| {
                buffers
                    .iter()
                    .filter_map(|buffer| {
                        buffer.as_ref().ok()?.update(cx, |buffer, cx| buffer.is_dirty().then(|| buffer.reload(cx)))
                    })
                    .collect()
            })?;

            future::join_all(tasks).await;

            Ok(())
        });

        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            this.update_in(cx, |this, window, cx| {
                if let Err(err) = result {
                    this.update_visible_entries(window, cx);
                    this.show_error_toast("checkout", err, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn restore_tracked_files(&mut self, _: &RestoreTrackedFiles, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self
            .directory_context_descendants()
            .map(Self::staged_tracked_entries)
            .unwrap_or_else(|| Self::staged_tracked_entries(self.change_entries_by_path()));

        match entries.len() {
            0 => return,
            1 => {
                return self.revert_entries(entries, false, window, cx);
            }
            _ => {}
        }
        let mut details = entries
            .iter()
            .filter_map(|entry| entry.repo_path.as_ref().file_name())
            .map(|filename| filename.to_string())
            .take(5)
            .join("\n");
        if entries.len() > 5 {
            util::write_str!(details, "\nand {} more…", entries.len() - 5);
        }

        #[derive(strum::EnumIter, strum::VariantNames)]
        #[strum(serialize_all = "title_case")]
        enum RestoreCancel {
            RestoreTrackedFiles,
            Cancel,
        }
        let prompt = prompt("Discard changes to these files?", Some(&details), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(RestoreCancel::RestoreTrackedFiles) = prompt.await {
                this.update_in(cx, |this, window, cx| {
                    this.perform_checkout(entries, window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn clean_all(&mut self, _: &DeleteUntrackedFiles, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let Some(active_repo) = self.active_repository.clone() else {
            return;
        };
        let to_delete = self
            .change_entries_by_path()
            .filter(|status_entry| status_entry.status.is_created())
            .cloned()
            .collect::<Vec<_>>();

        match to_delete.len() {
            0 => return,
            1 => {
                return self.revert_entries(to_delete, false, window, cx);
            }
            _ => {}
        };

        let mut details = to_delete
            .iter()
            .map(|entry| entry.repo_path.as_ref().file_name().map(|f| f.to_string()).unwrap_or_default())
            .take(5)
            .join("\n");

        if to_delete.len() > 5 {
            util::write_str!(details, "\nand {} more…", to_delete.len() - 5);
        }

        let prompt = prompt("Do you want to delete these files?", Some(&details), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            match prompt.await? {
                DeleteCancel::Delete => {}
                DeleteCancel::Cancel => return Ok(()),
            }
            let tasks = workspace.update(cx, |workspace, cx| {
                to_delete
                    .iter()
                    .filter_map(|entry| {
                        workspace.project().update(cx, |project, cx| {
                            let project_path = active_repo.read(cx).repo_path_to_project_path(&entry.repo_path, cx)?;
                            project.trash_file(project_path, cx)
                        })
                    })
                    .collect::<Vec<_>>()
            })?;
            let total_count = tasks.len();
            let to_unstage =
                to_delete.into_iter().filter(|entry| !entry.status.staging().is_fully_unstaged()).collect();
            this.update(cx, |this, cx| this.change_file_stage(false, to_unstage, cx))?;

            let results = future::join_all(tasks).await;
            let errors: Vec<anyhow::Error> = results.into_iter().filter_map(|r| r.err()).collect();
            let failed_count = errors.len();
            if let Some(first_error) = errors.into_iter().next() {
                return Err(anyhow::anyhow!("Failed to delete {failed_count} of {total_count} files: {first_error:#}"));
            }
            Ok(())
        })
        .detach_and_prompt_err("Failed to delete files", window, cx, |e| Some(format!("{e}")));
    }

    fn change_all_files_stage(&self, stage: bool, cx: &Context<Self>) {
        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };
        cx.spawn({
            async move |this, cx| {
                let result = this
                    .update(cx, |_this, cx| {
                        active_repository.update(
                            cx,
                            |repo, cx| {
                                if stage { repo.stage_all(cx) } else { repo.unstage_all(cx) }
                            },
                        )
                    })?
                    .await;

                this.update(cx, |this, cx| {
                    if let Err(err) = result {
                        this.show_error_toast(if stage { "add" } else { "reset" }, err, cx);
                    }
                    this.update_counts(active_repository.read(cx));
                    cx.notify()
                })
            }
        })
        .detach();
    }

    fn stage_status_for_entry(entry: &GitStatusEntry, repo: &Repository) -> StageStatus {
        // Checking for current staged/unstaged file status is a chained operation:
        // 1. first, we check for any pending operation recorded in repository
        // 2. if there are no pending ops either running or finished, we then ask the repository
        //    for the most up-to-date file status read from disk - we do this since `entry` arg to this function `render_entry`
        //    is likely to be staled, and may lead to weird artifacts in the form of subsecond auto-uncheck/check on
        //    the checkbox's state (or flickering) which is undesirable.
        // 3. finally, if there is no info about this `entry` in the repo, we fall back to whatever status is encoded
        //    in `entry` arg.
        repo.pending_ops_for_path(&entry.repo_path)
            .and_then(|ops| {
                // In case the last operation in the list of pending operations
                // failed, we can't assume the stage status for this entry and
                // need to fallback to the actual state in the repo.
                if ops.last_op_errored() {
                    return None;
                }

                if ops.staging() || ops.staged() { Some(StageStatus::Staged) } else { Some(StageStatus::Unstaged) }
            })
            .or_else(|| repo.status_for_path(&entry.repo_path).map(|status| status.status.staging()))
            .unwrap_or(entry.staging)
    }

    fn stage_status_for_directory(&self, entry: &GitTreeDirEntry, repo: &Repository) -> StageStatus {
        let GitPanelViewMode::Tree(tree_state) = &self.view_mode else {
            log::error!("We should never render a directory entry while in flat view mode");
            return StageStatus::Unstaged;
        };

        let Some(descendants) = tree_state.directory_descendants.get(&entry.key) else {
            return StageStatus::Unstaged;
        };

        let show_placeholders = self.show_placeholders && !self.has_staged_changes();
        let mut fully_staged_count = 0usize;
        let mut any_staged_or_partially_staged = false;

        for descendant in descendants {
            if show_placeholders && !descendant.status.is_created() {
                fully_staged_count += 1;
                any_staged_or_partially_staged = true;
            } else {
                match GitPanel::stage_status_for_entry(descendant, repo) {
                    StageStatus::Staged => {
                        fully_staged_count += 1;
                        any_staged_or_partially_staged = true;
                    }
                    StageStatus::PartiallyStaged => {
                        any_staged_or_partially_staged = true;
                    }
                    StageStatus::Unstaged => {}
                }
            }
        }

        if descendants.is_empty() {
            StageStatus::Unstaged
        } else if fully_staged_count == descendants.len() {
            StageStatus::Staged
        } else if any_staged_or_partially_staged {
            StageStatus::PartiallyStaged
        } else {
            StageStatus::Unstaged
        }
    }

    pub fn stage_all(&mut self, _: &StageAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.change_all_files_stage(true, cx);
    }

    pub fn unstage_all(&mut self, _: &UnstageAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.change_all_files_stage(false, cx);
    }

    fn toggle_staged_for_entry(
        &mut self,
        entry: &GitListEntry,
        intent: StageIntent,
        _window: &mut Window,
        cx: &Context<Self>,
    ) {
        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };
        let mut set_anchor: Option<RepoPath> = None;
        let mut clear_anchor = None;

        let (stage, repo_paths) = {
            let repo = active_repository.read(cx);
            match entry {
                GitListEntry::Status(status_entry)
                | GitListEntry::TreeStatus(GitTreeStatusEntry { entry: status_entry, .. }) => {
                    let repo_paths = vec![status_entry.clone()];
                    let stage = intent.resolve_with(|| GitPanel::stage_status_for_entry(status_entry, repo));

                    if stage {
                        set_anchor = Some(status_entry.repo_path.clone());
                    } else if let Some(op) = self.bulk_staging.clone()
                        && op.anchor == status_entry.repo_path
                    {
                        clear_anchor = Some(op.anchor);
                    }
                    (stage, repo_paths)
                }
                GitListEntry::Header(section) => {
                    let goal_staged_state = match intent {
                        StageIntent::Stage => true,
                        StageIntent::Unstage => false,
                        StageIntent::Toggle => !self.header_state(section.header, cx).selected(),
                    };
                    let entries = self
                        .change_entries_by_path()
                        .filter(|status_entry| {
                            section.contains(status_entry, repo, &self.changelists)
                                && GitPanel::stage_status_for_entry(status_entry, repo).as_bool()
                                    != Some(goal_staged_state)
                        })
                        .cloned()
                        .collect::<Vec<_>>();

                    (goal_staged_state, entries)
                }
                GitListEntry::Directory(entry) => {
                    let goal_stage = intent.resolve_with(|| self.stage_status_for_directory(entry, repo));
                    let goal_staged_state = if goal_stage { StageStatus::Staged } else { StageStatus::Unstaged };

                    let entries = self
                        .view_mode
                        .tree_state()
                        .and_then(|state| state.directory_descendants.get(&entry.key))
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|status_entry| {
                            GitPanel::stage_status_for_entry(status_entry, repo) != goal_staged_state
                        })
                        .collect::<Vec<_>>();
                    (goal_stage, entries)
                }
                GitListEntry::EmptySection(_) => return,
            }
        };
        if let Some(anchor) = clear_anchor
            && let Some(op) = self.bulk_staging.clone()
            && op.anchor == anchor
        {
            self.bulk_staging = None;
        }
        if let Some(anchor) = set_anchor {
            self.set_bulk_staging_anchor(anchor, cx);
        }

        self.change_file_stage(stage, repo_paths, cx);
    }

    fn change_file_stage(&self, stage: bool, entries: Vec<GitStatusEntry>, cx: &Context<Self>) {
        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };
        cx.spawn({
            async move |this, cx| {
                let result = this
                    .update(cx, |this, cx| {
                        let task = active_repository.update(cx, |repo, cx| {
                            let repo_paths = entries.iter().map(|entry| entry.repo_path.clone()).unique().collect();
                            if stage {
                                repo.stage_entries(repo_paths, cx)
                            } else {
                                repo.unstage_entries(repo_paths, cx)
                            }
                        });
                        this.update_counts(active_repository.read(cx));
                        cx.notify();
                        task
                    })?
                    .await;

                this.update(cx, |this, cx| {
                    if let Err(err) = result {
                        this.show_error_toast(if stage { "add" } else { "reset" }, err, cx);
                        this.update_counts(active_repository.read(cx));
                    }
                    cx.notify();
                })
            }
        })
        .detach();
    }

    pub const fn total_staged_count(&self) -> usize {
        self.tracked_staged_count + self.new_staged_count + self.conflicted_staged_count
    }

    pub fn stash_pop(&mut self, _: &StashPop, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };
        if self.rebase_in_progress(cx) {
            return;
        }

        cx.spawn({
            async move |this, cx| {
                let stash_task = active_repository.update(cx, |repo, cx| repo.stash_pop(None, cx)).await;
                this.update(cx, |this, cx| {
                    stash_task
                        .map_err(|e| {
                            this.show_error_toast("stash pop", e, cx);
                        })
                        .ok();
                    cx.notify();
                })
            }
        })
        .detach();
    }

    pub fn stash_apply(&mut self, _: &StashApply, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };
        if self.rebase_in_progress(cx) {
            return;
        }

        cx.spawn({
            async move |this, cx| {
                let stash_task = active_repository.update(cx, |repo, cx| repo.stash_apply(None, cx)).await;
                this.update(cx, |this, cx| {
                    stash_task
                        .map_err(|e| {
                            this.show_error_toast("stash apply", e, cx);
                        })
                        .ok();
                    cx.notify();
                })
            }
        })
        .detach();
    }

    pub fn stash_all(&mut self, _: &StashAll, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_stash_message(StashKind::All, window, cx);
    }

    pub fn stash_tracked(&mut self, _: &StashTracked, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_stash_message(StashKind::Tracked, window, cx);
    }

    pub fn stash_staged(&mut self, _: &StashStaged, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_stash_message(StashKind::Staged, window, cx);
    }

    fn prompt_for_stash_message(&self, kind: StashKind, window: &Window, cx: &mut Context<Self>) {
        if self.active_repository.is_none() || self.rebase_in_progress(cx) {
            return;
        }
        // `git::StashAll` is also registered on the workspace, which dispatches it while
        // `Workspace` is leased, so opening the modal inline would re-enter that update.
        cx.defer_in(window, move |this, window, cx| {
            let panel = cx.entity().downgrade();
            this.workspace
                .update(cx, |workspace, cx| {
                    workspace.toggle_modal(window, cx, |window, cx| StashMessageModal::new(panel, kind, window, cx));
                })
                .ok();
        });
    }

    fn perform_stash(&self, kind: StashKind, message: Option<String>, cx: &Context<Self>) {
        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };

        cx.spawn({
            async move |this, cx| {
                let stash_task = active_repository
                    .update(cx, |repo, cx| match kind {
                        StashKind::All => repo.stash_all(message, cx),
                        StashKind::Tracked => repo.stash_tracked(message, cx),
                        StashKind::Staged => repo.stash_staged(message, cx),
                    })
                    .await;
                this.update(cx, |this, cx| {
                    stash_task
                        .map_err(|e| {
                            this.show_error_toast(kind.error_action(), e, cx);
                        })
                        .ok();
                    cx.notify();
                })
            }
        })
        .detach();
    }

    pub fn commit_message_buffer(&self, cx: &App) -> Entity<Buffer> {
        self.commit_editor.read(cx).buffer().read(cx).as_singleton().unwrap()
    }

    fn toggle_staged_for_selected(&mut self, _: &git::ToggleStaged, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target_kind) = self.selection_target_kind() else {
            return;
        };

        if target_kind == SelectionTargetKind::Multiple {
            let entries = self.effective_status_entries();
            let should_unstage = self.should_unstage(target_kind, &entries, cx);
            return self.change_file_stage(!should_unstage, entries, cx);
        }

        let Some(selected_index) = self.selected_entry else {
            return;
        };

        let Some(selected_entry) = self.entries.get(selected_index).cloned() else {
            return;
        };

        if self.is_resolved_conflict(selected_index, cx) {
            return;
        }

        let intent = self.stage_intent_for_entry_index(selected_index);
        self.toggle_staged_for_entry(&selected_entry, intent, window, cx);
    }

    fn stage_range(&mut self, _: &git::StageRange, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_entry else {
            return;
        };
        let stage = self.stage_intent_for_entry_index(index) != StageIntent::Unstage;
        self.stage_bulk(index, stage, cx);
    }

    fn stage_selected(&mut self, _: &git::StageFile, _window: &mut Window, cx: &mut Context<Self>) {
        let to_stage = self
            .effective_status_entries()
            .into_iter()
            .filter(|entry| entry.staging != StageStatus::Staged)
            .collect::<Vec<_>>();
        if !to_stage.is_empty() {
            self.change_file_stage(true, to_stage, cx);
        }
    }

    fn unstage_selected(&mut self, _: &git::UnstageFile, _window: &mut Window, cx: &mut Context<Self>) {
        let to_unstage = self
            .effective_status_entries()
            .into_iter()
            .filter(|entry| entry.staging != StageStatus::Unstaged)
            .collect::<Vec<_>>();
        if !to_unstage.is_empty() {
            self.change_file_stage(false, to_unstage, cx);
        }
    }

    fn stage_section(&mut self, _: &git::StageSection, window: &mut Window, cx: &mut Context<Self>) {
        self.change_selected_section_stage(StageIntent::Stage, window, cx);
    }

    fn unstage_section(&mut self, _: &git::UnstageSection, window: &mut Window, cx: &mut Context<Self>) {
        self.change_selected_section_stage(StageIntent::Unstage, window, cx);
    }

    fn change_selected_section_stage(&mut self, intent: StageIntent, window: &mut Window, cx: &Context<Self>) {
        let Some(selected_index) = self.selected_entry else {
            return;
        };
        let Some(section) = self.section_for_entry_index(selected_index) else {
            return;
        };
        self.toggle_staged_for_entry(&GitListEntry::Header(GitHeaderEntry { header: section }), intent, window, cx);
    }

    fn on_commit(&mut self, _: &Commit, window: &mut Window, cx: &mut Context<Self>) {
        let is_amend = self.amend_pending;
        if self.commit(&self.commit_editor.focus_handle(cx), window, cx) && is_amend {}
    }

    /// Commits staged changes with the current commit message.
    /// When `amend_pending` is true, performs an amend commit instead.
    ///
    /// Returns `true` if the commit was executed, `false` otherwise.
    pub(crate) fn commit(
        &mut self,
        commit_editor_focus_handle: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if commit_editor_focus_handle.contains_focused(window, cx) {
            let options = self.commit_options();
            self.commit_changes(options, window, cx);
            true
        } else {
            cx.propagate();
            false
        }
    }

    fn on_amend(&mut self, _: &Amend, window: &mut Window, cx: &mut Context<Self>) {
        if self.amend(&self.commit_editor.focus_handle(cx), window, cx) {}
    }

    /// Enters the amend state on first invocation, loading the last commit
    /// message for editing. On second invocation, performs the amend commit
    /// by delegating to [`Self::commit`]. Returns `true` if a commit was
    /// executed.
    pub(crate) fn amend(
        &mut self,
        commit_editor_focus_handle: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if commit_editor_focus_handle.contains_focused(window, cx) {
            if self.head_commit(cx).is_some() {
                if !self.amend_pending {
                    self.toggle_amend_pending(cx);
                } else {
                    return self.commit(commit_editor_focus_handle, window, cx);
                }
            }
        } else {
            cx.propagate();
        }
        false
    }
    pub fn head_commit(&self, cx: &App) -> Option<CommitDetails> {
        self.active_repository.as_ref().and_then(|repo| repo.read(cx).head_commit.as_ref()).cloned()
    }

    pub fn load_last_commit_message(&mut self, cx: &mut Context<Self>) {
        let Some(head_commit) = self.head_commit(cx) else {
            return;
        };

        let recent_sha = head_commit.sha.to_string();
        let detail_task = self.load_commit_details(recent_sha, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(message) = detail_task.await.map(|detail| detail.message) {
                this.update(cx, |this, cx| {
                    this.commit_message_buffer(cx).update(cx, |buffer, cx| {
                        let start = buffer.anchor_before(0);
                        let end = buffer.anchor_after(buffer.len());
                        buffer.edit([(start..end, message)], None, cx);
                    });
                })
                .log_err();
            }
        })
        .detach();
    }

    fn custom_or_suggested_commit_message(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let git_commit_language = self.commit_editor.read(cx).language_at(MultiBufferOffset(0), cx);
        let message = self.commit_editor.read(cx).text(cx);
        if message.is_empty() {
            return self.suggest_commit_message(cx).filter(|message| !message.trim().is_empty());
        } else if message.trim().is_empty() {
            return None;
        }
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local(message, cx);
            buffer.set_language(git_commit_language, cx);
            buffer
        });
        let editor = cx.new(|cx| Editor::for_buffer(buffer, None, window, cx));
        let wrapped_message = editor.update(cx, |editor, cx| {
            editor.select_all(&SelectAll, window, cx);
            editor.rewrap(
                RewrapOptions {
                    override_language_settings: false,
                    preserve_existing_whitespace: true,
                    line_length: None,
                },
                cx,
            );
            editor.text(cx)
        });
        if wrapped_message.trim().is_empty() {
            return None;
        }
        Some(wrapped_message)
    }

    fn has_commit_message(&self, cx: &Context<Self>) -> bool {
        let text = self.commit_editor.read(cx).text(cx);
        if !text.trim().is_empty() {
            true
        } else if text.is_empty() {
            self.suggest_commit_message(cx).is_some_and(|text| !text.trim().is_empty())
        } else {
            false
        }
    }

    pub(crate) const fn commit_options(&self) -> CommitOptions {
        CommitOptions {
            amend: self.amend_pending,
            signoff: self.signoff_enabled,
            allow_empty: false,
            no_verify: self.skip_hooks_enabled,
        }
    }

    pub(crate) fn commit_changes(&mut self, options: CommitOptions, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active_repository) = self.active_repository.clone() else {
            return;
        };
        if self.rebase_in_progress(cx) {
            return;
        }
        let error_spawn = |message, window: &mut Window, cx: &mut App| {
            let prompt = window.prompt(PromptLevel::Warning, message, None, &["OK"], cx);
            cx.spawn(async move |_| {
                prompt.await.ok();
            })
            .detach();
        };

        if self.has_unstaged_conflicts() {
            error_spawn("There are still conflicts. You must stage these before committing", window, cx);
            return;
        }

        let commit_message = self.custom_or_suggested_commit_message(window, cx);

        let Some(message) = commit_message else {
            self.commit_editor.read(cx).focus_handle(cx).focus(window, cx);
            return;
        };

        let task = if self.has_staged_changes() {
            // Repository serializes all git operations, so we can just send a commit immediately
            let commit_task = active_repository.update(cx, |repo, cx| repo.commit(message.into(), None, options, cx));
            cx.background_spawn(async move { commit_task.await? })
        } else {
            let changed_files = self
                .change_entries_by_path()
                .filter(|status_entry| !status_entry.status.is_created())
                .map(|status_entry| status_entry.repo_path.clone())
                .collect::<Vec<_>>();

            if changed_files.is_empty() && !options.amend {
                error_spawn("No changes to commit", window, cx);
                return;
            }

            let stage_task = active_repository.update(cx, |repo, cx| repo.stage_entries(changed_files, cx));
            cx.spawn(async move |_, cx| {
                stage_task.await?;
                let commit_task =
                    active_repository.update(cx, |repo, cx| repo.commit(message.into(), None, options, cx));
                commit_task.await?
            })
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.pending_commit.take();

                match result {
                    Ok(()) => {
                        this.set_skip_hooks_enabled(false, cx);
                        if options.amend {
                            this.set_amend_pending(false, cx);
                        } else {
                            this.commit_editor.update(cx, |editor, cx| editor.clear(window, cx));
                            this.original_commit_message = None;
                        }
                    }
                    Err(e) => this.show_error_toast("commit", e, cx),
                }
            })
            .ok();
        });

        self.pending_commit = Some(task);
    }

    pub(crate) fn uncommit(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(repo) = self.active_repository.clone() else {
            return;
        };
        if self.rebase_in_progress(cx) {
            return;
        }

        let confirmation = self.check_for_pushed_commits(window, cx);
        let prior_head = self.load_commit_details("HEAD".to_string(), cx);

        let task = cx.spawn_in(window, async move |this, cx| {
            let result = async {
                if let Ok(true) = confirmation.await {
                    let prior_head = prior_head.await?;

                    repo.update(cx, |repo, cx| repo.reset("HEAD^".to_string(), ResetMode::Soft, cx)).await??;

                    Ok(Some(prior_head))
                } else {
                    Ok(None)
                }
            }
            .await;

            this.update_in(cx, |this, window, cx| {
                this.pending_commit.take();
                match result {
                    Ok(None) => {}
                    Ok(Some(prior_commit)) => {
                        this.commit_editor.update(cx, |editor, cx| editor.set_text(prior_commit.message, window, cx));
                    }
                    Err(e) => this.show_error_toast("reset", e, cx),
                }
            })
            .ok();
        });

        self.pending_commit = Some(task);
    }

    fn check_for_pushed_commits(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl Future<Output = anyhow::Result<bool>> + use<> {
        let repo = self.active_repository.clone();
        let mut cx = window.to_async(cx);

        async move {
            let repo = repo.context("No active repository")?;

            let pushed_to: Vec<SharedString> =
                repo.update(&mut cx, |repo, _| repo.check_for_pushed_commits()).await??;

            if pushed_to.is_empty() {
                Ok(true)
            } else {
                #[derive(strum::EnumIter, strum::VariantNames)]
                #[strum(serialize_all = "title_case")]
                enum CancelUncommit {
                    Uncommit,
                    Cancel,
                }
                let detail = format!("This commit was already pushed to {}.", pushed_to.into_iter().join(", "));
                let result = cx.update(|window, cx| prompt("Are you sure?", Some(&detail), window, cx))?.await?;

                match result {
                    CancelUncommit::Cancel => Ok(false),
                    CancelUncommit::Uncommit => Ok(true),
                }
            }
        }
    }

    /// Suggests a commit message based on the changed files and their statuses
    pub fn suggest_commit_message(&self, cx: &App) -> Option<String> {
        if let Some(merge_message) =
            self.active_repository.as_ref().and_then(|repo| repo.read(cx).merge.message.as_ref())
        {
            return Some(merge_message.to_string());
        }

        let git_status_entry = if let Some(staged_entry) = &self.single_staged_entry {
            Some(staged_entry)
        } else if self.total_staged_count() == 0
            && let Some(single_tracked_entry) = &self.single_tracked_entry
        {
            Some(single_tracked_entry)
        } else {
            None
        }?;

        let action_text = if git_status_entry.status.is_deleted() {
            Some("Delete")
        } else if git_status_entry.status.is_created() {
            Some("Create")
        } else if git_status_entry.status.is_modified() {
            Some("Update")
        } else {
            None
        }?;

        let file_name = git_status_entry.repo_path.file_name().unwrap_or_default().to_string();

        Some(format!("{} {}", action_text, file_name))
    }

    fn get_fetch_options(&self, window: &Window, cx: &Context<Self>) -> Task<Option<FetchOptions>> {
        let repo = self.active_repository.clone();
        let workspace = self.workspace.clone();

        cx.spawn_in(window, async move |_, cx| {
            let repo = repo?;
            let remotes = repo.update(cx, |repo, _| repo.get_remotes(None, false)).await.ok()?.log_err()?;

            let mut remotes: Vec<_> = remotes.into_iter().map(FetchOptions::Remote).collect();
            if remotes.len() > 1 {
                remotes.push(FetchOptions::All);
            }
            let selection = cx
                .update(|window, cx| {
                    picker_prompt::prompt(
                        "Pick which remote to fetch",
                        remotes.iter().map(|r| r.name()).collect(),
                        workspace,
                        window,
                        cx,
                    )
                })
                .ok()?
                .await?;
            remotes.get(selection).cloned()
        })
    }

    pub(crate) fn fetch(&mut self, is_fetch_all: bool, window: &Window, cx: &mut Context<Self>) {
        if !self.can_push_and_pull(cx) {
            return;
        }

        let Some(repo) = self.active_repository.clone() else {
            return;
        };
        if !self.start_remote_operation(RemoteOperationKind::Fetch, cx) {
            return;
        }

        let this = cx.weak_entity();

        let fetch_options =
            if is_fetch_all { Task::ready(Some(FetchOptions::All)) } else { self.get_fetch_options(window, cx) };

        window
            .spawn(cx, async move |cx| {
                let _clear_pending_remote_operation = cx.on_drop(&this, |this, cx| {
                    this.clear_remote_operation(cx);
                });

                let Some(fetch_options) = fetch_options.await else {
                    return Ok(());
                };
                let fetch = repo.update(cx, |repo, cx| repo.fetch(fetch_options.clone(), cx));

                let remote_message = fetch.await?;
                this.update(cx, |this, cx| {
                    let action = match fetch_options {
                        FetchOptions::All | FetchOptions::Unshallow => RemoteAction::Fetch(None),
                        FetchOptions::Remote(remote) => RemoteAction::Fetch(Some(remote)),
                    };
                    match remote_message {
                        Ok(remote_message) => this.show_remote_output(action, remote_message, cx),
                        Err(e) => {
                            log::error!("Error while fetching {:?}", e);
                            this.show_error_toast(action.name(), e, cx)
                        }
                    }

                    anyhow::Ok(())
                })
                .ok();
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
    }

    pub(crate) fn git_clone(&self, repo: String, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();

        clone::clone_and_open(
            repo.into(),
            workspace,
            window,
            cx,
            Arc::new(|_workspace: &mut workspace::Workspace, _window, _cx| {}),
        );
    }

    pub(crate) fn git_init(&self, window: &mut Window, cx: &mut Context<Self>) {
        let worktrees = self
            .project
            .read(cx)
            .visible_worktrees(cx)
            .filter(|worktree| !worktree.read(cx).is_single_file())
            .collect::<Vec<_>>();

        let worktree = if let [worktree] = worktrees.as_slice() {
            Task::ready(Some(worktree.clone()))
        } else if worktrees.is_empty() {
            let result = window.prompt(
                PromptLevel::Warning,
                "Unable to initialize a git repository",
                Some("Open a directory first"),
                &["OK"],
                cx,
            );
            cx.background_executor()
                .spawn(async move {
                    result.await.ok();
                })
                .detach();
            return;
        } else {
            let worktree_directories = worktrees
                .iter()
                .map(|worktree| worktree.read(cx).abs_path())
                .map(|worktree_abs_path| {
                    if let Ok(path) = worktree_abs_path.strip_prefix(paths::home_dir()) {
                        Path::new("~").join(path).to_string_lossy().to_string().into()
                    } else {
                        worktree_abs_path.to_string_lossy().into_owned().into()
                    }
                })
                .collect_vec();
            let prompt = picker_prompt::prompt(
                "Where would you like to initialize this git repository?",
                worktree_directories,
                self.workspace.clone(),
                window,
                cx,
            );

            cx.spawn(async move |_, _| prompt.await.map(|ix| worktrees[ix].clone()))
        };

        cx.spawn_in(window, async move |this, cx| {
            let worktree = match worktree.await {
                Some(worktree) => worktree,
                None => {
                    return;
                }
            };

            let Ok(result) = this.update(cx, |this, cx| {
                this.project.read(cx).git_init(worktree.read(cx).abs_path(), FALLBACK_BRANCH_NAME.into(), cx)
            }) else {
                return;
            };

            let result = result.await;

            this.update_in(cx, |this, _, cx| match result {
                Ok(()) => {}
                Err(e) => this.show_error_toast("init", e, cx),
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn pull(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(repo) = self.active_repository.clone() {
            self.pull_repository(repo, window, cx);
        }
    }

    fn pull_repository(&mut self, repo: Entity<Repository>, window: &Window, cx: &mut Context<Self>) {
        if !self.can_push_and_pull(cx) {
            return;
        }
        let Some(branch) = repo.read(cx).branch.clone() else {
            return;
        };
        if !self.start_remote_operation(RemoteOperationKind::Pull, cx) {
            return;
        }

        let remote = self.get_remote(repo.clone(), Some(branch.name().to_string()), false, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let _clear_pending_remote_operation = cx.on_drop(&this, |this, cx| {
                this.clear_remote_operation(cx);
            });

            let remote = match remote.await {
                Ok(Some(remote)) => remote,
                Ok(None) => {
                    return Ok(());
                }
                Err(e) => {
                    log::error!("Failed to get current remote: {}", e);
                    this.update(cx, |this, cx| this.show_error_toast("pull", e, cx)).ok();
                    return Ok(());
                }
            };

            // Autostash rewrites files on disk, which would leave dirty buffers
            // in conflict with them.
            let saved = this.update_in(cx, |this, window, cx| this.save_dirty_files(window, cx))??;
            if !saved.await? {
                return Ok(());
            }

            let branch_name = branch.upstream.is_none().then(|| branch.name().to_owned().into());

            let upstream = remote_output::upstream_name(&branch, &remote);
            let before = repo
                .read_with(cx, |repo, cx| repo.branch_before_pull(branch.name().to_owned(), upstream.clone(), cx))
                .await
                .log_err();

            let pull = repo.update(cx, |repo, cx| repo.pull(branch_name, remote.name.clone(), cx));

            let remote_message = pull.await?;

            // Conflicts stop the rebase, or are left by the autostash of a pull that succeeded.
            let workspace = this.read_with(cx, |this, _| this.workspace.clone())?;
            let in_conflict = show_conflicts(&repo, &workspace, cx).await;
            let mut nothing_new = false;
            if let Some(before) = before.filter(|_| remote_message.is_ok() || in_conflict) {
                nothing_new = show_new_commits(&repo, &workspace, before, &upstream, cx).await == Some(0);
            }
            let action = RemoteAction::Pull(remote);
            this.update(cx, |this, cx| match remote_message {
                Ok(output) if nothing_new && !remote_output::autostash_conflicted(&output) => {
                    this.show_nothing_new_toast(&upstream, cx)
                }
                Ok(remote_message) => this.show_remote_output(action, remote_message, cx),
                Err(e) => {
                    log::error!("Error while pulling {:?}", e);
                    if !in_conflict {
                        this.show_error_toast(action.name(), e, cx)
                    }
                }
            })
            .ok();

            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    /// IntelliJ's Update on any local branch: a pull for the checked-out one, a fast-forward for others.
    pub(crate) fn update_branch(
        &mut self,
        repo: Entity<Repository>,
        ref_name: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(branch) = repo.read(cx).branch_list.iter().find(|branch| branch.ref_name == ref_name).cloned() else {
            return;
        };
        if branch.is_head {
            self.pull_repository(repo, window, cx);
            return;
        }
        if !self.can_push_and_pull(cx) || !self.start_remote_operation(RemoteOperationKind::Pull, cx) {
            return;
        }

        let remote = self.get_remote(repo.clone(), Some(branch.name().to_string()), false, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let _clear_pending_remote_operation = cx.on_drop(&this, |this, cx| {
                this.clear_remote_operation(cx);
            });
            let workspace = this.read_with(cx, |this, _| this.workspace.clone())?;
            let update = async {
                let Some(remote) = remote.await? else {
                    return anyhow::Ok(());
                };
                let name = branch.name().to_string();
                let upstream = remote_output::upstream_name(&branch, &remote);
                let before =
                    repo.read_with(cx, |repo, cx| repo.branch_before_pull(name.clone(), upstream.clone(), cx)).await?;
                let output = repo
                    .update(cx, |repo, _| repo.update_branch(name.clone(), remote.name.clone(), upstream.clone()))
                    .await??;
                let new_commits = show_new_commits(&repo, &workspace, before, &upstream, cx).await;
                this.update(cx, |this, cx| {
                    if new_commits == Some(0) {
                        this.show_nothing_new_toast(&upstream, cx);
                    } else {
                        let action = RemoteAction::Update { branch: name.into(), upstream: upstream.into() };
                        this.show_remote_output(action, output, cx);
                    }
                })
            };
            if let Err(error) = update.await {
                log::error!("Error while updating {}: {error:?}", branch.name());
                this.update(cx, |this, cx| this.show_error_toast("update", error, cx))?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    pub(crate) fn push(&mut self, force_push: bool, select_remote: bool, window: &Window, cx: &mut Context<Self>) {
        if !self.can_push_and_pull(cx) {
            return;
        }
        let Some(repo) = self.active_repository.clone() else {
            return;
        };
        let Some(branch) = repo.read(cx).branch.clone() else {
            return;
        };
        if !self.start_remote_operation(RemoteOperationKind::Push, cx) {
            return;
        }

        let options = if force_push {
            Some(PushOptions::Force)
        } else {
            match branch.upstream {
                Some(Upstream { tracking: UpstreamTracking::Gone, .. }) | None => Some(PushOptions::SetUpstream),
                _ => None,
            }
        };
        let remote_branch = (!select_remote).then(|| branch.name().to_string());
        let remote = self.get_remote(repo.clone(), remote_branch, true, window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let _clear_pending_remote_operation = cx.on_drop(&this, |this, cx| {
                this.clear_remote_operation(cx);
            });

            let remote = match remote.await {
                Ok(Some(remote)) => remote,
                Ok(None) => {
                    this.update(cx, |this, cx| {
                        this.show_error_toast(
                            "push",
                            anyhow::anyhow!(
                                "No remote available to push to. Add a remote to be able to publish changes."
                            ),
                            cx,
                        )
                    })
                    .ok();
                    return Ok(());
                }
                Err(e) => {
                    log::error!("Failed to get current remote: {}", e);
                    this.update(cx, |this, cx| this.show_error_toast("push", e, cx)).ok();
                    return Ok(());
                }
            };

            let push = repo.update(cx, |repo, cx| {
                repo.push(
                    branch.name().to_owned().into(),
                    branch
                        .upstream
                        .as_ref()
                        .filter(|u| matches!(u.tracking, UpstreamTracking::Tracked(_)))
                        .and_then(|u| u.branch_name())
                        .unwrap_or_else(|| branch.name())
                        .to_owned()
                        .into(),
                    remote.name.clone(),
                    options,
                    cx,
                )
            });

            let remote_output = push.await?;

            let action = RemoteAction::Push(branch.name().to_owned().into(), remote);
            this.update(cx, |this, cx| match remote_output {
                Ok(remote_message) => this.show_remote_output(action, remote_message, cx),
                Err(e) => {
                    log::error!("Error while pushing {:?}", e);
                    this.show_error_toast(action.name(), e, cx)
                }
            })?;

            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    /// Pushes exactly what `plan` says, or nothing if that isn't true any more.
    pub(crate) fn push_up_to(
        &mut self,
        plan: PushPlan,
        repo: Entity<Repository>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.start_remote_operation(RemoteOperationKind::Push, cx) {
            show_refusal(&anyhow::anyhow!("Another pull or push is still running"), window, cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let _clear_pending_remote_operation = cx.on_drop(&this, |this, cx| {
                this.clear_remote_operation(cx);
            });
            if let Err(error) = plan.check_unchanged(&repo, cx).await {
                cx.update(|window, cx| show_refusal(&error, window, cx))?;
                return anyhow::Ok(());
            }
            let pushed = async {
                let output = repo.update(cx, |repo, cx| {
                    repo.push(plan.sha.clone().into(), plan.remote_ref().into(), plan.remote.clone().into(), None, cx)
                });
                let output = output.await??;
                if plan.sets_upstream {
                    for args in plan.set_upstream_args() {
                        let set = run_git(&repo, None, args, Vec::new(), cx).await;
                        set.context("The commits are pushed, but the upstream couldn't be set")?;
                    }
                }
                anyhow::Ok(output)
            };
            let pushed = pushed.await;
            this.update(cx, |this, cx| match pushed {
                Ok(output) => {
                    let remote = Remote { name: plan.remote.into() };
                    this.show_remote_output(RemoteAction::Push(plan.branch.into(), remote), output, cx)
                }
                Err(e) => {
                    log::error!("Error while pushing {:?}", e);
                    this.show_error_toast("push", e, cx)
                }
            })
        })
        .detach_and_log_err(cx);
    }

    /// Updates git's configuration, adding the directory of the current
    /// worktree to the `safe.directory` config, ensuring that, even if the user
    /// that's running the application is not the owner of `.git/`, it can still
    /// read the repository's contents.
    fn add_safe_directory(&self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(active_repository) = &self.active_repository else {
            return;
        };

        let path = active_repository.update(cx, |repository, _cx| repository.snapshot().work_directory_abs_path);

        if let Some(path_str) = path.to_str() {
            let path_arg = String::from(path_str);
            let args = vec![String::from("--global"), String::from("--add"), String::from("safe.directory"), path_arg];

            self.project.read(cx).git_config(path, args, cx).detach_and_log_err(cx);
        }
    }

    fn can_push_and_pull(&self, cx: &App) -> bool {
        !self.rebase_in_progress(cx)
    }

    /// A rebase is stopped on conflicts: only resolving, continuing or
    /// aborting applies until it ends.
    fn rebase_in_progress(&self, cx: &App) -> bool {
        self.active_repository.as_ref().is_some_and(|repo| repo.read(cx).merge.rebase_in_progress)
    }

    fn save_dirty_files(&self, window: &Window, cx: &mut Context<Self>) -> anyhow::Result<Task<anyhow::Result<bool>>> {
        self.workspace.update(cx, |workspace, cx| workspace.save_dirty_files(window, cx))
    }

    pub(crate) fn rebase(&mut self, action: RebaseAction, window: &Window, cx: &mut Context<Self>) {
        let Some(repo) = self.active_repository.clone() else {
            return;
        };
        if !self.rebase_in_progress(cx) {
            return;
        }
        if !self.start_remote_operation(RemoteOperationKind::Rebase, cx) {
            return;
        }

        cx.spawn_in(window, async move |this, cx| {
            let _clear_pending_remote_operation = cx.on_drop(&this, |this, cx| {
                this.clear_remote_operation(cx);
            });

            // Both ways out rewrite files on disk.
            let saved = this.update_in(cx, |this, window, cx| this.save_dirty_files(window, cx))??;
            if !saved.await? {
                return Ok(());
            }

            let output = repo.update(cx, |repo, _| repo.rebase(action)).await?;
            // The next commit may conflict too, or the uncommitted changes put back at the end.
            let workspace = this.read_with(cx, |this, _| this.workspace.clone())?;
            let in_conflict = show_conflicts(&repo, &workspace, cx).await;
            this.update(cx, |this, cx| match output {
                Ok(output) => this.show_remote_output(RemoteAction::Rebase(action), output, cx),
                Err(_) if in_conflict => {}
                Err(e) => this.show_error_toast(action.name(), e, cx),
            })
            .ok();

            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    pub(crate) fn resolve_conflicts(&self, window: &Window, cx: &Context<Self>) {
        let Some(repo) = self.active_repository.clone() else {
            return;
        };
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |_, cx| show_remaining(&repo, &workspace, cx).await).detach_and_log_err(cx);
    }

    fn start_remote_operation(&mut self, kind: RemoteOperationKind, cx: &mut Context<Self>) -> bool {
        if self.pending_remote_operation.is_some() {
            return false;
        }

        self.pending_remote_operation = Some(kind);
        cx.notify();
        true
    }

    pub(crate) const fn has_pending_remote_operation(&self) -> bool {
        self.pending_remote_operation.is_some()
    }

    fn clear_remote_operation(&mut self, cx: &mut Context<Self>) {
        self.pending_remote_operation.take();
        cx.notify();
    }

    /// The remote of `branch`, or one the user picks without a branch or a remote of its own.
    fn get_remote(
        &self,
        repo: Entity<Repository>,
        branch: Option<String>,
        is_push: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl Future<Output = anyhow::Result<Option<Remote>>> + use<> {
        let workspace = self.workspace.clone();
        let mut cx = window.to_async(cx);

        async move {
            let current_remotes: Vec<Remote> =
                repo.update(&mut cx, |repo, _| repo.get_remotes(branch, is_push)).await??;

            let current_remotes: Vec<_> = current_remotes.into_iter().map(|remotes| remotes.name).collect();
            let selection = cx
                .update(|window, cx| {
                    picker_prompt::prompt(
                        "Pick which remote to push to",
                        current_remotes.clone(),
                        workspace,
                        window,
                        cx,
                    )
                })?
                .await;

            Ok(selection.map(|selection| Remote { name: current_remotes[selection].clone() }))
        }
    }

    fn set_sort_by_path(&mut self, _: &SetSortByPath, _: &mut Window, cx: &mut Context<Self>) {
        GitPanelViewOptions::update(cx, |options| options.sort_by = GitPanelSortBy::Path);
    }

    fn set_sort_by_name(&mut self, _: &SetSortByName, _: &mut Window, cx: &mut Context<Self>) {
        GitPanelViewOptions::update(cx, |options| options.sort_by = GitPanelSortBy::Name);
    }

    fn set_group_by_none(&mut self, _: &SetGroupByNone, _: &mut Window, cx: &mut Context<Self>) {
        GitPanelViewOptions::update(cx, |options| options.group_by = GitPanelGroupBy::None);
    }

    fn set_group_by_status(&mut self, _: &SetGroupByStatus, _: &mut Window, cx: &mut Context<Self>) {
        GitPanelViewOptions::update(cx, |options| options.group_by = GitPanelGroupBy::Status);
    }

    fn view_staged_changes(&mut self, _: &ViewStagedChanges, window: &mut Window, cx: &mut Context<Self>) {
        let entry = if self.effective_status_entries().len() > 1 {
            None
        } else {
            self.get_selected_entry().and_then(GitListEntry::status_entry).cloned()
        };
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                StagedDiff::deploy_at(workspace, entry, window, cx);
            });
        }
    }

    fn view_unstaged_changes(&mut self, _: &ViewUnstagedChanges, window: &mut Window, cx: &mut Context<Self>) {
        let entry = if self.effective_status_entries().len() > 1 {
            None
        } else {
            self.get_selected_entry().and_then(GitListEntry::status_entry).cloned()
        };
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                UnstagedDiff::deploy_at(workspace, entry, window, cx);
            });
        }
    }

    fn set_group_by_changelist(&mut self, _: &SetGroupByChangelist, _: &mut Window, cx: &mut Context<Self>) {
        GitPanelViewOptions::update(cx, |options| options.group_by = GitPanelGroupBy::Changelist);
    }

    fn set_group_by_staging(&mut self, _: &SetGroupByStaging, _: &mut Window, cx: &mut Context<Self>) {
        GitPanelViewOptions::update(cx, |options| options.group_by = GitPanelGroupBy::Staging);
    }

    fn next_file_grouping(&mut self, _: &NextFileGrouping, _: &mut Window, cx: &mut Context<Self>) {
        FileGrouping::get(cx).next().set(cx);
    }

    fn update_file_grouping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let grouping = FileGrouping::get(cx);
        if grouping == self.file_grouping {
            return;
        }
        self.file_grouping = grouping;
        let expanded_dirs = self.expanded_dirs_by_grouping.get(&grouping).cloned().unwrap_or_default();
        self.view_mode = GitPanelViewMode::new(grouping, expanded_dirs);
        // The same folder can hold other files in the new grouping.
        self.marked_directories.clear();
        if self.get_selected_entry().is_some_and(|entry| entry.status_entry().is_none()) {
            self.selected_entry = None;
        }
        self.bulk_staging.take();
        self.update_visible_entries(window, cx);
    }

    /// Looks up the modules of the changed files when these are others than before.
    fn load_modules(&mut self, repo: &Repository, window: &Window, cx: &Context<Self>) {
        if self.file_grouping != FileGrouping::Module {
            return;
        }
        let paths: Vec<RepoPath> = repo.cached_status().map(|entry| entry.repo_path).collect();
        if self.modules_source.as_ref().is_some_and(|(id, known)| *id == repo.id && *known == paths) {
            return;
        }
        if self.modules_source.as_ref().is_none_or(|(id, _)| *id != repo.id) {
            self.modules.clear();
        }
        self.modules_source = Some((repo.id, paths.clone()));
        let work_dir = repo.work_directory_abs_path.clone();
        let modules =
            cx.background_spawn(async move { find_modules(paths.iter().map(|path| path.as_unix_str()), &work_dir) });
        self.load_modules_task = cx.spawn_in(window, async move |this, cx| {
            let modules = modules.await;
            this.update_in(cx, |this, window, cx| {
                if this.modules != modules {
                    this.modules = modules;
                    this.update_visible_entries(window, cx);
                }
            })
            .ok();
        });
    }

    pub(crate) fn increase_font_size(&mut self, _: &IncreaseBufferFontSize, _: &mut Window, cx: &mut Context<Self>) {
        Self::adjust_font_size(px(1.0), cx);
    }

    pub(crate) fn decrease_font_size(&mut self, _: &DecreaseBufferFontSize, _: &mut Window, cx: &mut Context<Self>) {
        Self::adjust_font_size(px(-1.0), cx);
    }

    fn adjust_font_size(delta: Pixels, cx: &mut Context<Self>) {
        let size = font::clamp_font_size(git_commit_font_size(cx) + delta);
        cx.set_global(GitCommitFontSize(size));
        cx.refresh_windows();
    }

    pub(crate) fn reset_font_size(&mut self, _: &ResetBufferFontSize, _: &mut Window, cx: &mut Context<Self>) {
        if cx.has_global::<GitCommitFontSize>() {
            cx.remove_global::<GitCommitFontSize>();
            cx.refresh_windows();
        }
    }

    fn toggle_directory(&mut self, key: &TreeKey, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.view_mode.tree_state_mut() {
            let expanded = state.expanded_dirs.entry(key.clone()).or_insert(true);
            *expanded = !*expanded;
            self.expanded_dirs_by_grouping.insert(self.file_grouping, state.expanded_dirs.clone());
            self.update_visible_entries(window, cx);
        } else {
            log::error!("Attempted to toggle directory in flat Git Panel state");
        }
    }

    /// Expands everything, or collapses the folders and modules, leaving the changelists open. In a
    /// flat list, where only these fold, it collapses them.
    fn set_all_expanded(&mut self, expanded: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == GitPanelTab::Shelf {
            self.expanded_shelves =
                if expanded { self.shelf.iter().map(|shelved| shelved.id).collect() } else { FxHashSet::default() };
            cx.notify();
            return;
        }
        if let Some(state) = self.view_mode.tree_state_mut() {
            state.set_all_expanded(expanded);
            self.expanded_dirs_by_grouping.insert(self.file_grouping, state.expanded_dirs.clone());
        } else if !expanded {
            self.collapsed_sections.extend(sections(&self.entries));
        }
        if expanded {
            self.collapsed_sections.clear();
        }
        self.update_visible_entries(window, cx);
    }

    fn schedule_update(&mut self, window: &Window, cx: &mut Context<Self>) {
        let handle = cx.entity().downgrade();
        let new_active_repository = self.project.read(cx).active_repository(cx);
        let active_repository_changed = self.active_repository.as_ref().map(Entity::entity_id)
            != new_active_repository.as_ref().map(Entity::entity_id);
        if active_repository_changed {
            self.clear_marks();
            self.set_skip_hooks_enabled(false, cx);
            if self.amend_pending {
                // Leaving a repository with a pending amend: undo it so the amend
                // state doesn't carry over to the newly active repository. The
                // commit editor still holds the previous repository's buffer here
                // (`reopen_commit_buffer` swaps it asynchronously below), so this
                // restores the pre-amend draft into that repository's buffer.
                self.set_amend_pending(false, cx);
            }
            self.git_access = None;
        }
        self.active_repository = new_active_repository;
        self.reopen_commit_buffer(window, cx);
        self.update_visible_entries_task = cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(UPDATE_DEBOUNCE).await;
            if let Some(git_panel) = handle.upgrade() {
                git_panel
                    .update_in(cx, |git_panel, window, cx| {
                        git_panel.update_visible_entries(window, cx);
                    })
                    .ok();
            }
        });
    }

    fn reopen_commit_buffer(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(active_repo) = self.active_repository.as_ref() else {
            self.reopen_commit_buffer_task = Task::ready(());
            return;
        };
        let load_buffer = active_repo.update(cx, |active_repo, cx| {
            let project = self.project.read(cx);
            active_repo.open_commit_buffer(Some(project.languages().clone()), project.buffer_store().clone(), cx)
        });
        let load_template = self.load_commit_template(cx);

        self.reopen_commit_buffer_task = cx.spawn_in(window, async move |git_panel, cx| {
            let result = async {
                // Set up the buffer before awaiting the commit template, which
                // must not block the commit editor from attaching to the buffer.
                let buffer = load_buffer.await?;
                git_panel.update_in(cx, |git_panel, window, cx| {
                    if git_panel.commit_editor.read(cx).buffer().read(cx).as_singleton().as_ref() != Some(&buffer) {
                        git_panel.commit_editor = cx.new(|cx| {
                            commit_message_editor(
                                buffer.clone(),
                                git_panel.suggest_commit_message(cx).map(SharedString::from),
                                git_panel.project.clone(),
                                true,
                                window,
                                cx,
                            )
                        });
                    }
                })?;

                // Only apply the template if it's non-empty and the buffer has no
                // content, so we never override a commit message that was already
                // in progress.
                let commit_template = load_template.await?;
                git_panel.update(cx, |git_panel, cx| {
                    git_panel.commit_template = commit_template;

                    if let Some(commit_template) = git_panel.commit_template.as_ref()
                        && !commit_template.template.is_empty()
                        && buffer.read(cx).text().trim().is_empty()
                    {
                        buffer.update(cx, |buffer, cx| {
                            buffer.set_text(commit_template.template.clone(), cx);
                        });
                    }
                })?;

                anyhow::Ok(())
            }
            .await;

            result.log_err();
        });
    }

    fn update_visible_entries(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected_change = self.selected_entry.and_then(|index| {
            let entry = self.entries.get(index)?.status_entry()?;
            Some((entry.repo_path.clone(), self.section_for_entry_index(index)))
        });
        let selected_directory =
            self.get_selected_entry().and_then(GitListEntry::directory_entry).map(|directory| directory.key.clone());
        let bulk_staging = self.bulk_staging.take();
        let last_staged_path_prev_index = bulk_staging.as_ref().and_then(|op| self.entry_by_path(&op.anchor));

        let active_repository = self.project.read(cx).active_repository(cx);
        if active_repository != self.active_repository {
            self.active_repository = active_repository;
            self.git_access = None;
            self.clear_marks();
        }
        self.entries.clear();
        self.projected_entries_by_path.clear();
        self.single_staged_entry.take();
        self.single_tracked_entry.take();
        self.conflicted_count = 0;
        self.conflicted_staged_count = 0;
        self.changes_count = 0;
        self.diff_stat_total = DiffStat::default();
        self.new_count = 0;
        self.tracked_count = 0;
        self.new_staged_count = 0;
        self.tracked_staged_count = 0;
        self.entry_count = 0;
        self.section_file_counts.clear();
        self.max_width_item_index = None;

        let GitPanelViewOptions { sort_by, group_by, .. } = GitPanelViewOptions::get(cx);
        let group_by_file_status = group_by == GitPanelGroupBy::Status;
        let group_by_staging_state = group_by == GitPanelGroupBy::Staging;
        let group_by_changelist = group_by == GitPanelGroupBy::Changelist;
        let files_depth = files_depth(group_by);
        let is_tree_view = matches!(self.view_mode, GitPanelViewMode::Tree(_));

        if let Some(active_repo) = self.active_repository.as_ref()
            && self.git_access.is_none()
        {
            let access = active_repo.update(cx, |active_repo, cx| active_repo.access(cx));

            cx.spawn_in(window, async move |git_panel, cx| {
                // When the user does not own the `.git` folder, the
                // `GitStore.spawn_local_git_worker` will fail to create the
                // receiver for Git jobs, so this access check will be
                // cancelled.
                //
                // We assume `GitAccess::No` on cancellation. I believe this is
                // imprecise, other failures could also cause cancellation, but
                // the consequence is just showing the "unsafe repo" UI, which
                // seems acceptable for this edge case.
                let access = match access.await {
                    Ok(access) => access,
                    Err(Canceled) => GitAccess::No,
                };

                git_panel.update(cx, |this, _cx| {
                    this.git_access = Some(access);
                })
            })
            .detach_and_log_err(cx);
        }

        let mut changed_entries = Vec::new();
        let mut new_entries = Vec::new();
        let mut conflict_entries = Vec::new();
        let mut staged_entries = Vec::new();
        let mut unstaged_entries = Vec::new();
        let mut tracked_entries = Vec::new();
        let mut changelist_entries: FxHashMap<u32, Vec<GitStatusEntry>> = FxHashMap::default();
        let mut single_staged_entry = None;
        let mut staged_count = 0;
        let mut seen_directories = FxHashSet::default();
        let mut max_width_estimate = 0usize;
        let mut max_width_item_index = None;

        self.load_repository_files(window, cx);

        let Some(repo) = self.active_repository.as_ref() else {
            // Just clear entries if no repository is active.
            cx.notify();
            return;
        };

        let repo = repo.read(cx);

        self.stash_entries = repo.cached_stash();
        self.sync_changelists(repo, cx);
        self.load_modules(repo, window, cx);

        for status_entry in repo.cached_status() {
            self.changes_count += 1;
            let is_conflict = repo.had_conflict_on_last_merge_head_change(&status_entry.repo_path);
            let is_new = status_entry.status.is_created();
            let staging = status_entry.status.staging();

            if let Some(pending) = repo.pending_ops_for_path(&status_entry.repo_path)
                && pending.ops.iter().any(|op| op.git_status == pending_op::GitStatus::Reverted && op.finished())
            {
                continue;
            }

            let entry = GitStatusEntry {
                repo_path: status_entry.repo_path.clone(),
                status: status_entry.status,
                staging,
                diff_stat: status_entry.diff_stat,
            };

            if !is_conflict && !is_new {
                tracked_entries.push(entry.clone());
            }

            if staging.has_staged() {
                staged_count += 1;
                single_staged_entry = Some(entry.clone());
            }

            if group_by_staging_state && is_conflict {
                conflict_entries.push(entry);
            } else if group_by_staging_state {
                if staging.has_staged() {
                    staged_entries.push(GitStatusEntry { diff_stat: status_entry.staged_diff_stat, ..entry.clone() });
                }
                if staging.has_unstaged() {
                    unstaged_entries.push(GitStatusEntry { diff_stat: status_entry.unstaged_diff_stat, ..entry });
                }
            } else if group_by_changelist && is_conflict {
                conflict_entries.push(entry);
            } else if group_by_changelist && entry.status.is_untracked() {
                new_entries.push(entry);
            } else if group_by_changelist {
                let list = self.changelists.list_of(entry.repo_path.as_unix_str());
                changelist_entries.entry(list).or_default().push(entry);
            } else if group_by_file_status && is_conflict {
                conflict_entries.push(entry);
            } else if group_by_file_status && is_new {
                new_entries.push(entry);
            } else {
                changed_entries.push(entry);
            }
        }

        if conflict_entries.is_empty() {
            if staged_count == 1
                && let Some(entry) = single_staged_entry.as_ref()
            {
                if let Some(ops) = repo.pending_ops_for_path(&entry.repo_path) {
                    if ops.staged() {
                        self.single_staged_entry = single_staged_entry;
                    }
                } else {
                    self.single_staged_entry = single_staged_entry;
                }
            } else if repo.pending_ops_summary().item_summary.staging_count == 1
                && let Some(ops) = repo.pending_ops().find(|ops| ops.staging())
            {
                self.single_staged_entry = repo.status_for_path(&ops.repo_path).map(|status| GitStatusEntry {
                    repo_path: ops.repo_path.clone(),
                    status: status.status,
                    staging: StageStatus::Staged,
                    diff_stat: status.diff_stat,
                });
            }
        }

        if tracked_entries.len() == 1 {
            self.single_tracked_entry = tracked_entries.pop();
        }

        if !is_tree_view {
            let sort_entries = |entries: &mut Vec<GitStatusEntry>| match sort_by {
                GitPanelSortBy::Path => entries.sort_by(|a, b| a.repo_path.cmp(&b.repo_path)),
                GitPanelSortBy::Name => entries.sort_by(|a, b| {
                    a.repo_path.file_name().cmp(&b.repo_path.file_name()).then_with(|| a.repo_path.cmp(&b.repo_path))
                }),
            };

            sort_entries(&mut conflict_entries);
            sort_entries(&mut changed_entries);
            sort_entries(&mut new_entries);
            sort_entries(&mut staged_entries);
            sort_entries(&mut unstaged_entries);
            changelist_entries.values_mut().for_each(sort_entries);
        }

        let mut push_entry = |this: &mut Self,
                              entry: GitListEntry,
                              section: Section,
                              is_visible: bool,
                              logical_indices: Option<&mut Vec<usize>>| {
            if let Some(estimate) = this.width_estimate_for_list_entry(is_tree_view, &entry)
                && estimate > max_width_estimate
            {
                max_width_estimate = estimate;
                max_width_item_index = Some(this.entries.len());
            }

            if let Some(repo_path) = entry.status_entry().map(|status| status.repo_path.clone()) {
                this.projected_entries_by_path
                    .entry(repo_path)
                    .or_default()
                    .push(ProjectedChangeEntry { section, index: this.entries.len() });
            }

            if let (Some(indices), true) = (logical_indices, is_visible) {
                indices.push(this.entries.len());
            }

            this.entries.push(entry);
        };

        let section_entries =
            if group_by_staging_state {
                vec![
                    (Section::Conflict, mem::take(&mut conflict_entries)),
                    (Section::Staged, mem::take(&mut staged_entries)),
                    (Section::Unstaged, mem::take(&mut unstaged_entries)),
                ]
            } else if group_by_changelist {
                let mut sections = vec![(Section::Conflict, mem::take(&mut conflict_entries))];
                sections.extend(self.changelists.lists.iter().map(|list| {
                    (Section::Changelist(list.id), changelist_entries.remove(&list.id).unwrap_or_default())
                }));
                sections.push((Section::Unversioned, mem::take(&mut new_entries)));
                sections
            } else {
                vec![
                    (Section::Conflict, mem::take(&mut conflict_entries)),
                    (Section::Tracked, mem::take(&mut changed_entries)),
                    (Section::New, mem::take(&mut new_entries)),
                ]
            };

        // Keep Staged/Unstaged headers pinned even when empty (as long as there's
        // anything to show at all) so the layout stays stable while staging.
        let has_any_section_entries = section_entries.iter().any(|(_, entries)| !entries.is_empty());
        self.section_file_counts.extend(section_entries.iter().map(|(section, entries)| (*section, entries.len())));
        // Changelists show even when empty, as in IntelliJ, unless there is only the default one and
        // nothing to list.
        let show_empty_changelists = has_any_section_entries || self.changelists.lists.len() > 1;
        let show_when_empty = |section: Section| match section {
            Section::Staged | Section::Unstaged => group_by_staging_state && has_any_section_entries,
            Section::Changelist(_) => show_empty_changelists,
            _ => false,
        };

        match &mut self.view_mode {
            GitPanelViewMode::Tree(tree_state) => {
                tree_state.logical_indices.clear();
                tree_state.directory_descendants.clear();

                // This is just to get around the borrow checker
                // because push_entry mutably borrows self
                let mut tree_state = mem::take(tree_state);
                let modules =
                    if self.file_grouping == FileGrouping::Module { self.modules.clone() } else { Modules::new() };

                for (section, entries) in section_entries {
                    if entries.is_empty() && !show_when_empty(section) {
                        continue;
                    }

                    let section_has_header = section != Section::Tracked || group_by != GitPanelGroupBy::None;
                    let section_is_collapsed = section_has_header && self.collapsed_sections.contains(&section);

                    if section_has_header {
                        push_entry(
                            self,
                            GitListEntry::Header(GitHeaderEntry { header: section }),
                            section,
                            true,
                            Some(&mut tree_state.logical_indices),
                        );
                    }

                    if entries.is_empty() && !matches!(section, Section::Changelist(_)) {
                        push_entry(
                            self,
                            GitListEntry::EmptySection(section),
                            section,
                            !section_is_collapsed,
                            Some(&mut tree_state.logical_indices),
                        );
                    }

                    for (entry, is_visible) in
                        tree_state.build_tree_entries(section, files_depth, entries, &modules, &mut seen_directories)
                    {
                        push_entry(
                            self,
                            entry,
                            section,
                            is_visible && !section_is_collapsed,
                            Some(&mut tree_state.logical_indices),
                        );
                    }
                }

                tree_state.expanded_dirs.retain(|key, _| seen_directories.contains(key));
                self.expanded_dirs_by_grouping.insert(self.file_grouping, tree_state.expanded_dirs.clone());
                self.view_mode = GitPanelViewMode::Tree(tree_state);
            }
            GitPanelViewMode::Flat => {
                for (section, entries) in section_entries {
                    if entries.is_empty() && !show_when_empty(section) {
                        continue;
                    }

                    if section != Section::Tracked || group_by != GitPanelGroupBy::None {
                        push_entry(self, GitListEntry::Header(GitHeaderEntry { header: section }), section, true, None);
                    }

                    if entries.is_empty() && !matches!(section, Section::Changelist(_)) {
                        push_entry(self, GitListEntry::EmptySection(section), section, true, None);
                    }

                    for entry in entries {
                        push_entry(self, GitListEntry::Status(entry), section, true, None);
                    }
                }
            }
        }

        self.max_width_item_index = max_width_item_index;

        self.update_counts(repo);

        let bulk_staging_anchor_new_index =
            bulk_staging.as_ref().filter(|op| op.repo_id == repo.id).and_then(|op| self.entry_by_path(&op.anchor));
        if bulk_staging_anchor_new_index == last_staged_path_prev_index
            && let Some(index) = bulk_staging_anchor_new_index
            && let Some(entry) = self.entries.get(index)
            && let Some(entry) = entry.status_entry()
            && GitPanel::stage_status_for_entry(entry, repo).as_bool().unwrap_or(false)
        {
            self.bulk_staging = bulk_staging;
        }

        match &self.view_mode {
            GitPanelViewMode::Tree(state) => {
                let directories = &state.directory_descendants;
                self.marked_directories.retain(|key| directories.contains_key(key));
            }
            GitPanelViewMode::Flat => self.marked_directories.clear(),
        }
        if !self.marked_entries.is_empty() {
            let present_paths: FxHashSet<RepoPath> = self
                .entries
                .iter()
                .filter_map(|entry| entry.status_entry())
                .map(|entry| entry.repo_path.clone())
                .collect();
            self.marked_entries.retain(|path| present_paths.contains(path));
        }
        // The rebuild may have reordered rows, invalidating the anchor index.
        self.mark_range_gesture = None;

        if let Some((path, section)) = selected_change {
            self.selected_entry = section
                .and_then(|section| self.entry_by_path_in_section(&path, section))
                .or_else(|| self.entry_by_path(&path));
        } else if let Some(index) = selected_directory.and_then(|key| self.directory_entry_index(&key)) {
            self.selected_entry = Some(index);
        }
        self.select_first_entry_if_none(window, cx);
        self.select_last_entry_if_out_of_bounds(window, cx);

        let suggested_commit_message = self.suggest_commit_message(cx);
        let placeholder_text = suggested_commit_message.unwrap_or("Enter commit message".into());

        self.commit_editor.update(cx, |editor, cx| editor.set_placeholder_text(&placeholder_text, window, cx));

        cx.notify();
    }

    fn header_state(&self, header_type: Section, cx: &App) -> ToggleState {
        let (staged_count, count) = match header_type {
            Section::Changelist(_) | Section::Unversioned => self.section_staged_counts(header_type, cx),
            Section::New => (self.new_staged_count, self.new_count),
            Section::Tracked => (self.tracked_staged_count, self.tracked_count),
            Section::Conflict => (self.conflicted_staged_count, self.conflicted_count),
            Section::Staged => (self.entry_count, self.entry_count),
            Section::Unstaged => (0, self.entry_count),
        };
        if staged_count == 0 {
            ToggleState::Unselected
        } else if count == staged_count {
            ToggleState::Selected
        } else {
            ToggleState::Indeterminate
        }
    }

    /// Staged and total files listed under `section`.
    fn section_staged_counts(&self, section: Section, cx: &App) -> (usize, usize) {
        let Some(repo) = self.active_repository.as_ref() else {
            return (0, 0);
        };
        let repo = repo.read(cx);
        let mut counts = (0, 0);
        for projected in self.projected_entries_by_path.values().flatten() {
            if projected.section == section
                && let Some(entry) = self.entries.get(projected.index).and_then(GitListEntry::status_entry)
            {
                counts.1 += 1;
                if GitPanel::stage_status_for_entry(entry, repo).has_staged() {
                    counts.0 += 1;
                }
            }
        }
        counts
    }

    fn section_for_entry_index(&self, ix: usize) -> Option<Section> {
        self.entries
            .get(..=ix)?
            .iter()
            .rev()
            .find_map(|entry| if let GitListEntry::Header(header) = entry { Some(header.header) } else { None })
    }

    fn visible_flat_entry_indices(&self) -> Vec<usize> {
        let mut section = None;
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                if let GitListEntry::Header(header) = entry {
                    section = Some(header.header);
                    return Some(index);
                }

                if section.is_some_and(|section| self.collapsed_sections.contains(&section)) {
                    None
                } else {
                    Some(index)
                }
            })
            .collect()
    }

    /// The rows that show, in both kinds of list.
    fn visible_entry_indices(&self) -> Vec<usize> {
        match &self.view_mode {
            GitPanelViewMode::Tree(state) => state.logical_indices.clone(),
            GitPanelViewMode::Flat => self.visible_flat_entry_indices(),
        }
    }

    fn toggle_section_collapsed(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if !self.collapsed_sections.remove(&section) {
            self.collapsed_sections.insert(section);
        }
        self.update_visible_entries(window, cx);
    }

    fn stage_intent_for_entry_index(&self, ix: usize) -> StageIntent {
        self.section_for_entry_index(ix).map_or(StageIntent::Toggle, StageIntent::for_section)
    }

    // A conflict that has been marked resolved (fully staged) is locked
    // against toggling: unstaging would rebuild the index entry from HEAD,
    // silently discarding the unmerged (base/ours/theirs) stages — a
    // round-trip git can't actually perform. The explicit git::UnstageFile
    // action remains as an escape hatch.
    fn is_resolved_conflict(&self, ix: usize, cx: &App) -> bool {
        if self.section_for_entry_index(ix) != Some(Section::Conflict) {
            return false;
        }
        let Some(entry) = self.entries.get(ix) else {
            return false;
        };
        let Some(repo) = self.active_repository.as_ref() else {
            return false;
        };
        let repo = repo.read(cx);
        match entry {
            GitListEntry::Directory(directory) => {
                self.stage_status_for_directory(directory, repo) == StageStatus::Staged
            }
            entry => entry.status_entry().is_some_and(|status_entry| {
                GitPanel::stage_status_for_entry(status_entry, repo) == StageStatus::Staged
            }),
        }
    }

    const fn diff_target_for_section(section: Option<Section>) -> DiffTarget {
        match section {
            Some(Section::Staged) => DiffTarget::Staged,
            Some(Section::Unstaged) => DiffTarget::Unstaged,
            _ => DiffTarget::Uncommitted,
        }
    }

    fn update_counts(&mut self, repo: &Repository) {
        self.show_placeholders = false;
        self.conflicted_count = 0;
        self.conflicted_staged_count = 0;
        self.new_count = 0;
        self.tracked_count = 0;
        self.new_staged_count = 0;
        self.tracked_staged_count = 0;
        self.entry_count = 0;
        self.diff_stat_total = DiffStat::default();

        let change_entries = self.change_entries_by_path().cloned().collect::<Vec<_>>();
        for status_entry in change_entries {
            self.entry_count += 1;
            if let Some(diff_stat) = status_entry.diff_stat {
                self.diff_stat_total.added = self.diff_stat_total.added.saturating_add(diff_stat.added);
                self.diff_stat_total.deleted = self.diff_stat_total.deleted.saturating_add(diff_stat.deleted);
            }

            let stage_status = GitPanel::stage_status_for_entry(&status_entry, repo);

            if repo.had_conflict_on_last_merge_head_change(&status_entry.repo_path) {
                self.conflicted_count += 1;
                if stage_status.has_staged() {
                    self.conflicted_staged_count += 1;
                }
            } else if status_entry.status.is_created() {
                self.new_count += 1;
                if stage_status.has_staged() {
                    self.new_staged_count += 1;
                }
            } else {
                self.tracked_count += 1;
                if stage_status.has_staged() {
                    self.tracked_staged_count += 1;
                }
            }
        }
    }

    pub(crate) const fn has_staged_changes(&self) -> bool {
        self.tracked_staged_count > 0 || self.new_staged_count > 0 || self.conflicted_staged_count > 0
    }

    pub(crate) fn has_unstaged_changes(&self) -> bool {
        self.change_entries_by_path().any(|entry| entry.staging.has_unstaged())
    }

    fn primary_changes_action_stages(&self) -> bool {
        self.entry_count == 0 || self.has_unstaged_changes()
    }

    const fn has_tracked_changes(&self) -> bool {
        self.tracked_count > 0
    }

    fn has_staged_tracked_changes(&self) -> bool {
        Self::contains_staged_tracked_entry(self.change_entries_by_path())
    }

    pub fn has_unstaged_conflicts(&self) -> bool {
        self.change_entries_by_path().any(|entry| entry.status.is_conflicted() && entry.staging.has_unstaged())
    }

    fn show_error_toast(&self, action: impl Into<SharedString>, e: anyhow::Error, cx: &mut App) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        show_error_toast(workspace, action, e, cx)
    }

    fn show_nothing_new_toast(&self, upstream: &str, cx: &mut App) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            let toast = StatusToast::new(remote_output::nothing_new_message(upstream), cx, |toast, _| {
                toast
                    .icon(Icon::new(IconName::GitBranch).size(IconSize::Small).color(Color::Muted))
                    .duration(NOTHING_NEW_TOAST_DURATION)
            });
            workspace.toggle_status_toast(toast, cx);
        });
    }

    fn show_remote_output(&self, action: RemoteAction, info: RemoteCommandOutput, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };

        workspace.update(cx, |workspace, cx| {
            let SuccessMessage { message, style } = remote_output::format_output(&action, info);
            let workspace_weak = cx.weak_entity();
            let operation = action.name();

            let status_toast = StatusToast::new(message, cx, move |this, _cx| {
                use remote_output::SuccessStyle::Toast;
                use remote_output::SuccessStyle::ToastWithLog;
                let this = this.icon(Icon::new(IconName::GitBranch).size(IconSize::Small).color(Color::Muted));
                match style {
                    Toast => this,
                    ToastWithLog { output } => this.action("View Log", move |window, cx| {
                        let output = output.clone();
                        let output = format!("stdout:\n{}\nstderr:\n{}", output.stdout, output.stderr);
                        workspace_weak
                            .update(cx, move |workspace, cx| open_output(operation, workspace, &output, window, cx))
                            .ok();
                    }),
                }
                .dismiss_button(true)
            });
            workspace.toggle_status_toast(status_toast, cx)
        });
    }

    pub fn can_stage_all(&self) -> bool {
        self.has_unstaged_changes()
    }

    pub const fn can_unstage_all(&self) -> bool {
        self.has_staged_changes()
    }

    /// Computes tree indentation depths for visible entries in the given range.
    /// Used by indent guides to render vertical connector lines in tree view.
    fn compute_visible_depths(&self, range: Range<usize>) -> SmallVec<[usize; 64]> {
        let GitPanelViewMode::Tree(state) = &self.view_mode else {
            return SmallVec::new();
        };

        range
            .map(|ix| {
                state
                    .logical_indices
                    .get(ix)
                    .and_then(|&entry_ix| self.entries.get(entry_ix))
                    .map_or(0, |entry| entry.depth())
            })
            .collect()
    }

    fn status_width_estimate(tree_view: bool, entry: &GitStatusEntry, depth: usize) -> usize {
        if tree_view {
            Self::item_width_estimate(0, entry.display_name().len(), depth)
        } else {
            Self::item_width_estimate(entry.parent_dir().map(|s| s.len()).unwrap_or(0), entry.display_name().len(), 0)
        }
    }

    fn width_estimate_for_list_entry(&self, tree_view: bool, entry: &GitListEntry) -> Option<usize> {
        match entry {
            GitListEntry::Status(status) => Some(Self::status_width_estimate(tree_view, status, 0)),
            GitListEntry::TreeStatus(status) => {
                Some(Self::status_width_estimate(tree_view, &status.entry, status.depth))
            }
            GitListEntry::Directory(dir) => Some(Self::item_width_estimate(0, dir.name.len(), dir.depth)),
            GitListEntry::Header(_) | GitListEntry::EmptySection(_) => None,
        }
    }

    const fn item_width_estimate(path: usize, file_name: usize, depth: usize) -> usize {
        path + file_name + depth * 2
    }

    fn render_view_options_menu(&self, id: impl Into<ElementId>) -> impl IntoElement {
        let focus_handle = self.focus_handle.clone();

        PopoverMenu::new(id.into())
            .trigger_with_tooltip(
                IconButton::new("view-options-menu-trigger", IconName::Filter).icon_size(IconSize::Small),
                Tooltip::text("View Options"),
            )
            .menu(move |window, cx| Some(git_panel_view_options_menu(focus_handle.clone(), window, cx)))
            .anchor(Anchor::TopRight)
    }

    fn render_git_commit_menu(
        &self,
        id: impl Into<ElementId>,
        keybinding_target: Option<FocusHandle>,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let menu_open = self.commit_menu_handle.is_deployed();

        PopoverMenu::new(id.into())
            .trigger(
                crate::render_split_button_chevron_trigger("commit-split-button-right", menu_open).disabled(disabled),
            )
            .with_handle(self.commit_menu_handle.clone())
            .menu({
                let git_panel = cx.weak_entity();
                let has_previous_commit = self.head_commit(cx).is_some();
                let amend = self.amend_pending();
                let signoff = self.signoff_enabled;
                let skip_hooks = self.skip_hooks_enabled;

                move |window, cx| {
                    Some(ContextMenu::build(window, cx, |context_menu, _, _| {
                        context_menu
                            .when_some(keybinding_target.clone(), |el, keybinding_target| el.context(keybinding_target))
                            .when(has_previous_commit, |this| {
                                this.toggleable_entry("Amend", amend, IconPosition::Start, Some(Box::new(Amend)), {
                                    let git_panel = git_panel.clone();
                                    move |_, cx| {
                                        git_panel
                                            .update(cx, |git_panel, cx| {
                                                git_panel.toggle_amend_pending(cx);
                                            })
                                            .ok();
                                    }
                                })
                            })
                            .toggleable_entry(
                                "Signoff",
                                signoff,
                                IconPosition::Start,
                                Some(Box::new(Signoff)),
                                move |window, cx| window.dispatch_action(Box::new(Signoff), cx),
                            )
                            .item(
                                ContextMenuEntry::new("Skip Hooks")
                                    .toggleable(IconPosition::Start, skip_hooks)
                                    .action(Box::new(SkipHooks))
                                    .handler(move |window, cx| window.dispatch_action(Box::new(SkipHooks), cx))
                                    .documentation_aside(DocumentationSide::Left, |_| {
                                        Label::new("git commit --no-verify").into_any_element()
                                    }),
                            )
                    }))
                }
            })
            .anchor(Anchor::TopRight)
            .offset(gpui::Point { x: px(0.), y: px(2.) })
    }

    pub fn configure_commit_button(&self, cx: &mut Context<Self>) -> (bool, &'static str) {
        if self.rebase_in_progress(cx) {
            (false, "Rebase in progress: continue or abort it first")
        } else if self.has_unstaged_conflicts() {
            (false, "You must resolve conflicts before committing")
        } else if !self.has_staged_changes() && !self.has_tracked_changes() && !self.amend_pending {
            (false, "No changes to commit")
        } else if self.pending_commit.is_some() {
            (false, "Commit in progress")
        } else if !self.has_commit_message(cx) {
            (false, "No commit message")
        } else {
            (true, self.commit_button_title())
        }
    }

    pub const fn commit_button_title(&self) -> &'static str {
        if self.amend_pending {
            if self.has_staged_changes() {
                "Amend"
            } else if self.has_tracked_changes() {
                "Amend Tracked"
            } else {
                "Amend"
            }
        } else if self.has_staged_changes() {
            "Commit"
        } else {
            "Commit Tracked"
        }
    }

    fn toggle_fill_commit_editor(&mut self, _: &ToggleFillCommitEditor, _window: &mut Window, cx: &mut Context<Self>) {
        self.commit_editor_expanded = !self.commit_editor_expanded;
        self.commit_editor.update(cx, |editor, _cx| {
            if self.commit_editor_expanded {
                editor.set_mode(EditorMode::Full {
                    scale_ui_elements_with_buffer_font_size: false,
                    show_active_line_background: false,
                    sizing_behavior: SizingBehavior::ExcludeOverscrollMargin,
                })
            } else {
                editor.set_mode(EditorMode::AutoHeight {
                    min_lines: MAX_PANEL_EDITOR_LINES,
                    max_lines: Some(MAX_PANEL_EDITOR_LINES),
                })
            }
        });

        cx.notify();
    }

    fn toggle_commit_editor(&mut self, _: &ToggleCommitEditor, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_editor_collapsed = !self.commit_editor_collapsed;
        // Filling the panel and being hidden are mutually exclusive states, so
        // collapsing has to undo the fill rather than leave it dangling.
        if self.commit_editor_collapsed && self.commit_editor_expanded {
            self.toggle_fill_commit_editor(&ToggleFillCommitEditor, window, cx);
        }
        cx.notify();
    }

    fn render_git_changes_actions_menu(&self, id: impl Into<ElementId>, cx: &Context<Self>) -> impl IntoElement {
        let has_tracked_changes = self.has_tracked_changes();
        let has_staged_tracked_changes = self.has_staged_tracked_changes();
        let has_staged_changes = self.has_staged_changes();
        let has_unstaged_changes = self.has_unstaged_changes();
        let has_new_changes = self.new_count > 0;
        let has_stash_items = !self.stash_entries.entries.is_empty();
        let can_stash = !self.rebase_in_progress(cx);
        let group_by = GitPanelViewOptions::get(cx).group_by;

        let focus_handle = self.focus_handle.clone();
        let menu_open = self.changes_actions_menu_handle.is_deployed();

        PopoverMenu::new(id.into())
            .trigger(crate::render_split_button_chevron_trigger("changes-actions-split-button-right", menu_open))
            .with_handle(self.changes_actions_menu_handle.clone())
            .menu(move |window, cx| {
                Some(git_panel_context_menu(
                    has_tracked_changes,
                    has_staged_tracked_changes,
                    has_staged_changes,
                    has_unstaged_changes,
                    has_new_changes,
                    has_stash_items,
                    can_stash,
                    group_by,
                    false,
                    focus_handle.clone(),
                    window,
                    cx,
                ))
            })
            .anchor(Anchor::TopRight)
            .offset(gpui::Point { x: px(0.), y: px(2.) })
    }

    fn render_git_changes_actions_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let (text, action, stage, tooltip) = if self.primary_changes_action_stages() {
            ("Stage All", StageAll.boxed_clone(), true, "git add --all")
        } else {
            ("Unstage All", UnstageAll.boxed_clone(), false, "git reset")
        };

        SplitButton::new(
            ButtonLike::new_rounded_left("git-changes-actions-split-button-left")
                .layer(ElevationIndex::ModalSurface)
                .size(ButtonSize::Compact)
                .child(Label::new(text).size(LabelSize::Small).mr_0p5())
                .tooltip(Tooltip::for_action_title_in(tooltip, action.as_ref(), &self.focus_handle))
                .disabled(self.entry_count == 0)
                .on_click({
                    let git_panel = cx.weak_entity();
                    move |_, _, cx| {
                        git_panel
                            .update(cx, |git_panel, cx| {
                                git_panel.change_all_files_stage(stage, cx);
                            })
                            .ok();
                    }
                }),
            self.render_git_changes_actions_menu("git-changes-actions-split-button-menu", cx).into_any_element(),
        )
    }

    fn render_changes_header(&self, _window: &mut Window, cx: &Context<Self>) -> Option<impl IntoElement> {
        if matches!(self.git_access, Some(GitAccess::No)) {
            return None;
        }

        self.active_repository.as_ref()?;

        let diff_stat_total = self.diff_stat_total;

        Some(
            h_flex()
                .min_h(Tab::container_height(cx))
                .w_full()
                .pl_1()
                .pr_2()
                .flex_none()
                .flex_wrap()
                .gap_1()
                .justify_between()
                .child(
                    ButtonLike::new("diff-button")
                        .child(
                            h_flex()
                                .gap_1()
                                .child(Icon::new(IconName::Diff).size(IconSize::Small).color(Color::Muted))
                                .child(Label::new("View Diff").size(LabelSize::Small).color(Color::Muted))
                                .when(diff_stat_total != DiffStat::default(), |this| {
                                    this.child(ui::DiffStat::new(
                                        "changes-diff-stat-total",
                                        diff_stat_total.added as usize,
                                        diff_stat_total.deleted as usize,
                                    ))
                                }),
                        )
                        .tooltip(Tooltip::for_action_title_in("View Diff", &Diff, &self.focus_handle))
                        .on_click(|_, _, cx| {
                            cx.defer(|cx| {
                                cx.dispatch_action(&Diff);
                            })
                        }),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(self.render_view_options_menu("view_options_menu"))
                        .child(self.render_git_changes_actions_button(cx)),
                ),
        )
    }

    pub(crate) fn render_remote_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let branch = self.active_repository.as_ref()?.read(cx).branch.clone();
        if !self.can_push_and_pull(cx) {
            return None;
        }
        Some(
            h_flex()
                .gap_1()
                .flex_shrink_0()
                .when_some(branch, |this, branch| {
                    let focus_handle = Some(self.focus_handle(cx));

                    this.children(render_remote_button(
                        "remote-button",
                        &branch,
                        focus_handle,
                        true,
                        self.pending_remote_operation,
                        self.remote_action_menu_handle.clone(),
                    ))
                })
                .into_any_element(),
        )
    }

    /// Takes the remote button's place while a rebase is stopped on conflicts.
    fn render_rebase_row(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.rebase_in_progress(cx) {
            return None;
        }
        let busy = self.pending_remote_operation.is_some();
        let unresolved = self.has_unstaged_conflicts();
        Some(
            h_flex()
                .w_full()
                .px_2()
                .py_1p5()
                .gap_1()
                .justify_between()
                .child(
                    div()
                        .id("rebase-in-progress")
                        .child(Label::new("Rebase in progress").size(LabelSize::Small).color(Color::Warning))
                        .tooltip(Tooltip::text(
                            "Changes that were uncommitted before the pull come back when the rebase ends",
                        )),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("rebase-abort", "Abort")
                                .label_size(LabelSize::Small)
                                .disabled(busy)
                                .tooltip(Tooltip::text("git rebase --abort"))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.rebase(RebaseAction::Abort, window, cx)),
                                ),
                        )
                        .child(if unresolved {
                            Button::new("rebase-resolve", "Resolve…")
                                .style(ButtonStyle::Filled)
                                .label_size(LabelSize::Small)
                                .disabled(busy)
                                .tooltip(Tooltip::text("Resolve the conflicts"))
                                .on_click(cx.listener(|this, _, window, cx| this.resolve_conflicts(window, cx)))
                        } else {
                            Button::new("rebase-continue", "Continue")
                                .style(ButtonStyle::Filled)
                                .label_size(LabelSize::Small)
                                .disabled(busy)
                                .tooltip(Tooltip::text("git rebase --continue"))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.rebase(RebaseAction::Continue, window, cx)),
                                )
                        }),
                )
                .into_any_element(),
        )
    }

    pub fn render_footer(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.active_repository.as_ref()?;
        let panel_editor_style = git_commit_editor_style(git_commit_font_size(cx), cx);

        let editor_is_long =
            self.commit_editor.update(cx, |editor, cx| editor.max_point(cx).row().0 >= MAX_PANEL_EDITOR_LINES as u32);

        let vertical_buttons = v_flex().h_full().p_1p5().child({
            let expanded = self.commit_editor_expanded;
            let label = if expanded { "Collapse Commit Editor" } else { "Expand Commit Editor" };
            let focus_handle = self.focus_handle.clone();

            IconButton::new("fill-commit-editor", IconName::Maximize)
                .icon_size(IconSize::Small)
                .icon_color(Color::Hidden)
                .hover_color(Color::Muted)
                .toggle_state(expanded)
                .selected_icon(IconName::Minimize)
                .tooltip({
                    move |_window, cx| Tooltip::for_action_in(label, &git::ToggleFillCommitEditor, &focus_handle, cx)
                })
                .on_click(cx.listener({
                    move |_, _, window, cx| window.dispatch_action(git::ToggleFillCommitEditor.boxed_clone(), cx)
                }))
        });

        let collapsed = self.commit_editor_collapsed;
        let toggle_commit_editor_button = {
            let (icon, label) = if collapsed {
                (IconName::ChevronUp, "Show Commit Editor")
            } else {
                (IconName::ChevronDown, "Hide Commit Editor")
            };
            let focus_handle = self.focus_handle.clone();

            IconButton::new("toggle-commit-editor", icon)
                .icon_size(IconSize::Small)
                .tooltip(move |_window, cx| Tooltip::for_action_in(label, &git::ToggleCommitEditor, &focus_handle, cx))
                .on_click(cx.listener(move |_, _, window, cx| {
                    window.dispatch_action(git::ToggleCommitEditor.boxed_clone(), cx)
                }))
        };

        let footer = v_flex()
            .when(self.commit_editor_expanded, |this| this.flex_1().min_h_0())
            // The repository and branch are named by the window header right
            // above, so this row only holds the remote actions.
            .children(self.render_rebase_row(cx).or_else(|| {
                self.render_remote_button(cx).map(|remote_button| {
                    h_flex().w_full().px_2().py_1p5().justify_end().child(remote_button).into_any_element()
                })
            }))
            .child(
                panel_editor_container(window, cx)
                    .id("commit-editor-container")
                    .when(self.commit_editor_expanded, |this| this.flex_1().min_h_0())
                    .rounded_md()
                    .overflow_hidden()
                    .when(!collapsed, |this| {
                        this.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            window.focus(&this.commit_editor.focus_handle(cx), cx);
                        }))
                        .child(
                            h_flex()
                                .size_full()
                                .child(
                                    div()
                                        .pt_2()
                                        .px_2()
                                        .h_full()
                                        .flex_grow_1()
                                        .cursor_text()
                                        .on_action(|&MoveUp, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_action(|&MoveDown, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .child(EditorElement::new(&self.commit_editor, panel_editor_style)),
                                )
                                .child(vertical_buttons),
                        )
                    })
                    .child(
                        h_flex()
                            .id("commit-footer")
                            .w_full()
                            .p_1p5()
                            .border_t_1()
                            .when(editor_is_long, |el| el.border_color(cx.theme().colors().border_variant))
                            .justify_between()
                            .child(h_flex().gap_0p5().child(toggle_commit_editor_button))
                            .child(h_flex().gap_0p5().child(self.render_commit_button(cx))),
                    ),
            );

        Some(footer)
    }

    fn render_commit_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (can_commit, tooltip) = self.configure_commit_button(cx);
        let title = self.commit_button_title();
        let commit_tooltip_focus_handle = self.commit_editor.focus_handle(cx);
        let options = self.commit_options();
        let amend = options.amend;
        let signoff = options.signoff;
        let no_verify = options.no_verify;

        let label_color = if self.pending_commit.is_some() { Color::Disabled } else { Color::Default };

        h_flex()
            .id("commit-wrapper")
            .on_hover(cx.listener(move |this, hovered, _, cx| {
                this.show_placeholders = *hovered && !this.has_staged_changes() && !this.has_unstaged_conflicts();
                cx.notify()
            }))
            .child(SplitButton::new(
                ButtonLike::new_rounded_left(format!("split-button-left-{}", title))
                    .layer(ElevationIndex::ModalSurface)
                    .size(ButtonSize::Compact)
                    .disabled(!can_commit)
                    .child(Label::new(title).size(LabelSize::Small).color(label_color).mr_0p5())
                    .on_click({
                        let git_panel = cx.weak_entity();
                        move |_, window, cx| {
                            git_panel
                                .update(cx, |git_panel, cx| {
                                    let options = git_panel.commit_options();
                                    git_panel.commit_changes(options, window, cx);
                                })
                                .ok();
                        }
                    })
                    .tooltip({
                        let handle = commit_tooltip_focus_handle.clone();
                        move |_window, cx| {
                            if can_commit {
                                Tooltip::with_meta_in(
                                    tooltip,
                                    Some(&git::Commit),
                                    format!(
                                        "git commit{}{}{}",
                                        if amend { " --amend" } else { "" },
                                        if signoff { " --signoff" } else { "" },
                                        if no_verify { " --no-verify" } else { "" }
                                    ),
                                    &handle.clone(),
                                    cx,
                                )
                            } else {
                                Tooltip::simple(tooltip, cx)
                            }
                        }
                    }),
                self.render_git_commit_menu(
                    ElementId::Name(format!("split-button-right-{}", title).into()),
                    Some(commit_tooltip_focus_handle),
                    false,
                    cx,
                )
                .into_any_element(),
            ))
    }

    fn render_pending_amend(&self, cx: &Context<Self>) -> impl IntoElement {
        h_flex()
            .py_1p5()
            .px_2()
            .gap_1p5()
            .justify_between()
            .child(
                div()
                    .flex_grow_1()
                    .overflow_hidden()
                    .max_w(relative(0.85))
                    .child(Label::new("This will update your most recent commit.").size(LabelSize::Small).truncate()),
            )
            .child(
                Button::new("cancel", "Cancel")
                    .label_size(LabelSize::Small)
                    .layer(ElevationIndex::ModalSurface)
                    .on_click(cx.listener(|this, _, _, cx| this.set_amend_pending(false, cx))),
            )
    }

    fn render_previous_commit(&self, _window: &mut Window, cx: &Context<Self>) -> Option<impl IntoElement> {
        let active_repository = self.active_repository.as_ref()?;
        let branch = active_repository.read(cx).branch.as_ref()?;
        let commit = branch.most_recent_commit.as_ref()?.clone();
        let workspace = self.workspace.clone();
        let this = cx.entity();

        Some(
            h_flex()
                .p_1p5()
                .gap_1p5()
                .justify_between()
                .child(
                    div()
                        .id("commit-msg-hover")
                        .cursor_pointer()
                        .px_1()
                        .rounded_sm()
                        .line_clamp(1)
                        .hover(|s| s.bg(cx.theme().colors().element_hover))
                        .child(Label::new(commit.subject.clone()).size(LabelSize::Small).truncate())
                        .on_click({
                            let commit = commit.clone();
                            let repo = active_repository.downgrade();
                            move |_, window, cx| {
                                CommitView::open(
                                    commit.sha.to_string(),
                                    repo.clone(),
                                    workspace.clone(),
                                    None,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        })
                        .hoverable_tooltip({
                            let repo = active_repository.clone();
                            move |window, cx| {
                                GitPanelMessageTooltip::new(this.clone(), commit.sha.clone(), repo.clone(), window, cx)
                                    .into()
                            }
                        }),
                )
                .child(h_flex().gap_0p5().when(commit.has_parent, |this| {
                    let has_unstaged = self.has_unstaged_changes();
                    this.child(
                        IconButton::new("undo", IconName::Undo)
                            .icon_size(IconSize::Small)
                            .disabled(self.rebase_in_progress(cx))
                            .tooltip(move |_window, cx| {
                                Tooltip::with_meta(
                                    "Uncommit",
                                    Some(&git::Uncommit),
                                    if has_unstaged { "git reset HEAD^ --soft" } else { "git reset HEAD^" },
                                    cx,
                                )
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.uncommit(window, cx))),
                    )
                })),
        )
    }

    fn render_empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match (self.git_access, &self.active_repository) {
            (Some(GitAccess::No), Some(repository)) => self.render_unsafe_repo_ui(repository, cx),
            (_, None) => self.render_uninitialized_ui(cx),
            (_, Some(_)) => self.render_no_changes_ui(cx),
        };

        v_flex().gap_1p5().flex_1().items_center().justify_center().child(content)
    }

    fn render_no_changes_ui(&self, cx: &Context<Self>) -> AnyElement {
        let show_branch_diff = self.changes_count == 0 && !self.is_on_main_branch(cx);

        v_flex()
            .gap_1()
            .items_center()
            .child(Label::new("No changes to commit").color(Color::Muted))
            .when(show_branch_diff, |this| {
                this.child(
                    Button::new("view_branch_diff", "View Branch Diff")
                        .label_size(LabelSize::Small)
                        .style(ButtonStyle::Outlined)
                        .on_click(move |_, _, cx| {
                            cx.defer(move |cx| {
                                cx.dispatch_action(&DeployBranchDiff);
                            })
                        }),
                )
            })
            .into_any_element()
    }

    fn render_unsafe_repo_ui(&self, active_repository: &Entity<Repository>, cx: &mut Context<Self>) -> AnyElement {
        let directory = active_repository.update(cx, |repository, _cx| repository.snapshot().work_directory_abs_path);

        let message = format!(
            "Detected dubious ownership in repository at {}. \
            This happens when the .git/ directory is not owned by the current user. \
            If you want to learn more about safe directories, visit git's documentation.",
            directory.display()
        );

        v_flex()
            .px_4()
            .gap_1()
            .child(Label::new(message).color(Color::Muted))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        Button::new("trust_directory", "Trust Directory")
                            .label_size(LabelSize::Small)
                            .layer(ElevationIndex::ModalSurface)
                            .style(ButtonStyle::Filled)
                            .tooltip(Tooltip::text(format!(
                                "git config --global --add safe.directory {}",
                                directory.display()
                            )))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_safe_directory(window, cx);
                            })),
                    )
                    .child(
                        Button::new("learn_more", "Learn More")
                            .label_size(LabelSize::Small)
                            .style(ButtonStyle::Outlined)
                            .end_icon(Icon::new(IconName::ArrowUpRight).size(IconSize::Small).color(Color::Muted))
                            .on_click(move |_, _, cx| {
                                cx.open_url(
                                    "https://git-scm.com/docs/git-config#Documentation/git-config.txt-safedirectory",
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_uninitialized_ui(&self, cx: &Context<Self>) -> AnyElement {
        let project = self.project.read(cx);
        let worktree_count = project.visible_worktrees(cx).count();
        // `git init` can't run inside a worktree whose root is a single file.
        let has_directory_worktree = project.visible_worktrees(cx).any(|worktree| !worktree.read(cx).is_single_file());
        if worktree_count > 0 && self.active_repository.is_none() {
            v_flex()
                .gap_1()
                .items_center()
                .child(Label::new("No Git Repositories").color(Color::Muted))
                .when(has_directory_worktree, |this| {
                    this.child(
                        Button::new("initialize_repository", "Initialize Repository")
                            .label_size(LabelSize::Small)
                            .style(ButtonStyle::Outlined)
                            .tooltip(Tooltip::for_action_title_in("git init", &git::Init, &self.focus_handle))
                            .on_click(move |_, _, cx| {
                                cx.defer(move |cx| {
                                    cx.dispatch_action(&git::Init);
                                })
                            }),
                    )
                })
                .into_any_element()
        } else if worktree_count == 0 {
            let focus_handle = self.focus_handle.clone();
            ProjectEmptyState::new(
                "Git Panel",
                focus_handle.clone(),
                KeyBinding::for_action_in(&workspace::Open::default(), &focus_handle, cx),
            )
            .on_open_project(|_, window, cx| {
                window.dispatch_action(workspace::Open::default().boxed_clone(), cx);
            })
            .on_clone_repo(|_, window, cx| {
                window.dispatch_action(git::Clone.boxed_clone(), cx);
            })
            .into_any_element()
        } else {
            Empty.into_any_element()
        }
    }

    fn is_on_main_branch(&self, cx: &Context<Self>) -> bool {
        let Some(repo) = self.active_repository.as_ref() else {
            return false;
        };

        let Some(branch) = repo.read(cx).branch.as_ref() else {
            return false;
        };

        let branch_name = branch.name();
        matches!(branch_name, "main" | "master")
    }

    fn render_buffer_header_controls(
        &self,
        entity: &Entity<Self>,
        file: &Arc<dyn File>,
        _: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let repo = self.active_repository.as_ref()?.read(cx);
        let project_path = (file.worktree_id(cx), file.path().clone()).into();
        let repo_path = repo.project_path_to_repo_path(&project_path, cx)?;
        let ix = self.entry_by_path(&repo_path)?;
        let entry = self.entries.get(ix)?;

        let is_staging_or_staged = repo
            .pending_ops_for_path(&repo_path)
            .map(|ops| !ops.last_op_errored() && (ops.staging() || ops.staged()))
            .or_else(|| repo.status_for_path(&repo_path).and_then(|status| status.status.staging().as_bool()))
            .or_else(|| entry.status_entry().and_then(|entry| entry.staging.as_bool()));

        let checkbox = Checkbox::new("stage-file", is_staging_or_staged.into())
            .fill()
            .elevation(ElevationIndex::Surface)
            .on_click({
                let entry = entry.clone();
                let git_panel = entity.downgrade();
                move |_, window, cx| {
                    git_panel
                        .update(cx, |this, cx| {
                            this.toggle_staged_for_entry(&entry, StageIntent::Toggle, window, cx);
                            cx.stop_propagation();
                        })
                        .ok();
                }
            });
        Some(
            h_flex()
                .id("start-slot")
                .text_lg()
                .child(checkbox)
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    // prevent the list item active state triggering when toggling checkbox
                    cx.stop_propagation();
                })
                .into_any_element(),
        )
    }

    fn render_entries(
        &self,
        repo: Entity<Repository>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (is_tree_view, entry_count) = match &self.view_mode {
            GitPanelViewMode::Tree(state) => (true, state.logical_indices.len()),
            GitPanelViewMode::Flat => (false, self.visible_flat_entry_indices().len()),
        };
        let repo = repo.downgrade();
        let flat_depth = files_depth(GitPanelViewOptions::get(cx).group_by);

        v_flex().flex_1().size_full().overflow_hidden().relative().child(
            h_flex()
                .flex_1()
                .size_full()
                .relative()
                .overflow_hidden()
                .child(
                    uniform_list(
                        "entries",
                        entry_count,
                        cx.processor(move |this, range: Range<usize>, window, cx| {
                            let Some(repo) = repo.upgrade() else {
                                return Vec::new();
                            };
                            let repo = repo.read(cx);

                            let mut items = Vec::with_capacity(range.end - range.start);

                            let visible_flat_entry_indices = matches!(this.view_mode, GitPanelViewMode::Flat)
                                .then(|| this.visible_flat_entry_indices());
                            for ix in range.into_iter().filter_map(|ix| match &this.view_mode {
                                GitPanelViewMode::Tree(state) => state.logical_indices.get(ix).copied(),
                                GitPanelViewMode::Flat => {
                                    visible_flat_entry_indices.as_ref().and_then(|indices| indices.get(ix)).copied()
                                }
                            }) {
                                match &this.entries.get(ix) {
                                    Some(GitListEntry::Status(entry)) => {
                                        items.push(this.render_status_entry(ix, entry, flat_depth, repo, window, cx));
                                    }
                                    Some(GitListEntry::TreeStatus(entry)) => {
                                        items.push(this.render_status_entry(
                                            ix,
                                            &entry.entry,
                                            entry.depth,
                                            repo,
                                            window,
                                            cx,
                                        ));
                                    }
                                    Some(GitListEntry::Directory(entry)) => {
                                        items.push(this.render_directory_entry(ix, entry, window, cx));
                                    }
                                    Some(GitListEntry::Header(header)) => {
                                        items.push(this.render_list_header(ix, header, window, cx));
                                    }
                                    Some(GitListEntry::EmptySection(section)) => {
                                        items.push(this.render_empty_section(*section));
                                    }
                                    None => {}
                                }
                            }

                            items
                        }),
                    )
                    .when(is_tree_view, |list| {
                        list.with_decoration(
                            ui::indent_guides(px(TREE_INDENT), IndentGuideColors::panel(cx))
                                .with_left_offset(INDENT_GUIDE_LEFT_OFFSET)
                                .with_compute_indents_fn(cx.entity(), |this, range, _window, _cx| {
                                    this.compute_visible_depths(range)
                                }),
                        )
                    })
                    .group("entries")
                    .size_full()
                    .flex_grow_1()
                    .with_width_from_item(self.max_width_item_index)
                    .track_scroll(&self.scroll_handle),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.deploy_panel_context_menu(event.position, None, false, window, cx)
                    }),
                )
                .custom_scrollbars(
                    Scrollbars::new(ScrollAxes::Both)
                        .tracked_scroll_handle(&self.scroll_handle)
                        .with_track_along(ScrollAxes::Horizontal, cx.theme().colors().panel_background),
                    window,
                    cx,
                ),
        )
    }

    fn entry_label(&self, label: impl Into<SharedString>, color: Color) -> Label {
        Label::new(label.into()).single_line().color(color)
    }

    const fn list_item_height(&self) -> Rems {
        LIST_ITEM_HEIGHT
    }

    fn render_list_header(
        &self,
        ix: usize,
        header: &GitHeaderEntry,
        _window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id: ElementId = ElementId::Name(format!("header_{}", ix).into());
        let checkbox_id: ElementId = ElementId::Name(format!("header_{}_checkbox", ix).into());
        let group_name: SharedString = format!("header_{}", ix).into();
        let section = header.header;
        let weak = cx.weak_entity();
        let checkbox_weak = weak.clone();
        let stage_intent = StageIntent::for_section(section);
        let toggle_state = stage_intent.checkbox_state(|| self.header_state(header.header, cx));
        let is_collapsed = self.collapsed_sections.contains(&section);

        let all_conflicts_resolved = section == Section::Conflict
            && self.conflicted_count > 0
            && self.conflicted_staged_count == self.conflicted_count;

        let section_is_empty = !self.entries.get(ix + 1).is_some_and(GitListEntry::is_selectable);
        let file_count = self.section_file_counts.get(&section).copied().unwrap_or_default();

        h_flex()
            .id(id)
            .group(group_name)
            .h(self.list_item_height())
            .w_full()
            .pl_2p5()
            .pr_1()
            .gap_2()
            .justify_between()
            .cursor_pointer()
            .hover(|style| style.bg(cx.theme().colors().ghost_element_hover))
            .border_1()
            .border_r_2()
            .child(
                h_flex()
                    .flex_1()
                    .gap_1()
                    .child(
                        Icon::new(if is_collapsed { IconName::ChevronRight } else { IconName::ChevronDown })
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(match section {
                        // Changelists read as IntelliJ's: full-size names, the active one in bold.
                        Section::Changelist(_) | Section::Unversioned => Label::new(header.title(&self.changelists))
                            .single_line()
                            .when(section == Section::Changelist(self.changelists.active), |label| {
                                label.weight(gpui::FontWeight::BOLD)
                            }),
                        _ => Label::new(header.title(&self.changelists)).color(Color::Muted).size(LabelSize::Small),
                    }),
            )
            .when(file_count > 0, |this| this.child(Chip::new(file_count.to_string()).label_color(Color::Muted)))
            .child(if section_is_empty {
                gpui::Empty.into_any_element()
            } else {
                let checkbox = Checkbox::new(checkbox_id, toggle_state)
                    .disabled(all_conflicts_resolved)
                    .fill()
                    .elevation(ElevationIndex::Surface)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        if all_conflicts_resolved {
                            return;
                        }

                        checkbox_weak
                            .update(cx, |this, cx| {
                                this.toggle_staged_for_entry(
                                    &GitListEntry::Header(GitHeaderEntry { header: section }),
                                    stage_intent,
                                    window,
                                    cx,
                                );
                            })
                            .ok();
                    });
                let tooltip_label = if all_conflicts_resolved {
                    Some("All conflicts marked as resolved")
                } else {
                    match stage_intent {
                        StageIntent::Stage => Some("Stage All"),
                        StageIntent::Unstage => Some("Unstage All"),
                        StageIntent::Toggle => None,
                    }
                };
                if let Some(label) = tooltip_label {
                    checkbox.tooltip(move |_window, cx| Tooltip::simple(label, cx)).into_any_element()
                } else {
                    checkbox.into_any_element()
                }
            })
            .when_some(
                match section {
                    Section::Changelist(id) => Some(id),
                    _ => None,
                },
                |this, id| {
                    this.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.deploy_changelist_context_menu(event.position, id, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                },
            )
            .on_click(move |_, window, cx| {
                weak.update(cx, |this, cx| {
                    this.toggle_section_collapsed(section, window, cx);
                })
                .ok();
            })
            .into_any_element()
    }

    fn render_empty_section(&self, section: Section) -> AnyElement {
        let message = match section {
            Section::Staged => "No staged changes yet",
            Section::Unstaged => "No unstaged changes",
            _ => "No changes",
        };
        h_flex()
            .h(self.list_item_height())
            .w_full()
            .pl_2p5()
            .pr_1()
            .opacity(0.8)
            .child(div().w(px(TREE_INDENT)).flex_none())
            .child(Label::new(message).color(Color::Placeholder).size(LabelSize::Small))
            .into_any_element()
    }

    pub fn load_commit_details(&self, sha: String, cx: &mut Context<Self>) -> Task<anyhow::Result<CommitDetails>> {
        let Some(repo) = self.active_repository.clone() else {
            return Task::ready(Err(anyhow::anyhow!("no active repo")));
        };
        repo.update(cx, |repo, cx| repo.show_commit(sha, cx))
    }

    fn build_context_menu(
        &self,
        will_unstage: bool,
        all_created: bool,
        all_deleted: bool,
        file_count: usize,
        target_kind: SelectionTargetKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ContextMenu> {
        // It is possible for the `target_kind` to be `Multiple` but
        // `file_count` to be 1, for example, in the case where a marked
        // directory and its only single descendant are marked. In that case,
        // even though there's two rows marked, there's a single file that is
        // being affected.
        // As such, we need to ensure we show the correct label, depending on
        // the actual `file_count`.
        let file_label = if file_count == 1 { "File" } else { "Files" };

        // A module's row stands for the files under it, which may not be all in its folder.
        let is_module =
            self.get_selected_entry().and_then(GitListEntry::directory_entry).is_some_and(|dir| dir.is_module);
        let title_kind = match target_kind {
            SelectionTargetKind::Directory if is_module => SelectionTargetKind::Multiple,
            kind => kind,
        };
        let stage_title = match (title_kind, will_unstage) {
            (SelectionTargetKind::Directory, true) => "Unstage Folder",
            (SelectionTargetKind::Directory, false) => "Stage Folder",
            (SelectionTargetKind::File, true) => "Unstage File",
            (SelectionTargetKind::File, false) => "Stage File",
            (SelectionTargetKind::Multiple, true) => &format!("Unstage {file_count} {file_label}"),
            (SelectionTargetKind::Multiple, false) => &format!("Stage {file_count} {file_label}"),
        };

        let restore_title = restore_title(title_kind, all_created, all_deleted, file_count);
        let is_bulk = matches!(target_kind, SelectionTargetKind::Multiple);
        let is_file_or_bulk = !matches!(target_kind, SelectionTargetKind::Directory);
        let has_tracked = !all_created;
        let plural = file_count > 1;
        let copy_path_title = if plural { "Copy Paths" } else { "Copy Path" };
        let copy_relative_path_title = if plural { "Copy Relative Paths" } else { "Copy Relative Path" };
        let open_file_diff_title = if plural { "Open Full File Diffs" } else { "Open Full File Diff" };
        let view_file_title = if plural { "View Files" } else { "View File" };
        let open_diff_title = if plural { "Open Diffs" } else { "Open Diff" };
        let view_file_history_title = if plural { "View File Histories" } else { "View File History" };
        ContextMenu::build(window, cx, |context_menu, _, _| {
            context_menu
                .context(self.focus_handle.clone())
                .action(stage_title, ToggleStaged.boxed_clone())
                .action(restore_title.as_str(), RestoreFile::default().boxed_clone())
                .separator()
                .action("Move Files to Another Changelist…", MoveToChangelist.boxed_clone())
                .action("New Changelist…", NewChangelist.boxed_clone())
                .action("Shelve Changes…", ShelveChanges.boxed_clone())
                .separator()
                .action("Unstaged Changes", ViewUnstagedChanges.boxed_clone())
                .action("Staged Changes", ViewStagedChanges.boxed_clone())
                .separator()
                .action(copy_path_title, CopyPath.boxed_clone())
                .action(copy_relative_path_title, CopyRelativePath.boxed_clone())
                .separator()
                .action_disabled_when(
                    !all_created,
                    if is_bulk && plural { "Add Files to .gitignore" } else { "Add to .gitignore" },
                    git::AddToGitignore.boxed_clone(),
                )
                .action_disabled_when(
                    !all_created,
                    if is_bulk && plural { "Add Files to .git/info/exclude" } else { "Add to .git/info/exclude" },
                    git::AddToGitInfoExclude.boxed_clone(),
                )
                .when(is_file_or_bulk, |context_menu| {
                    context_menu
                        .separator()
                        .action(open_diff_title, menu::SecondaryConfirm.boxed_clone())
                        .action(open_file_diff_title, menu::Confirm.boxed_clone())
                        .action(view_file_title, ViewFile.boxed_clone())
                })
                .when(is_file_or_bulk && has_tracked, |context_menu| {
                    context_menu.separator().action(view_file_history_title, Box::new(git::FileHistory))
                })
        })
    }

    fn deploy_entry_context_menu(
        &mut self,
        position: Point<Pixels>,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.row_is_marked(ix) {
            self.clear_marks();
        }

        self.selected_entry = Some(ix);

        let Some(target_kind) = self.selection_target_kind() else {
            return;
        };

        let entries = self.effective_status_entries();

        if entries.is_empty() {
            return;
        }

        let all_created = entries.iter().all(|entry| entry.status.is_created());
        let all_deleted = entries.iter().all(|entry| entry.status.is_deleted());
        let will_unstage = self.should_unstage(target_kind, &entries, cx);

        self.set_context_menu(
            self.build_context_menu(will_unstage, all_created, all_deleted, entries.len(), target_kind, window, cx),
            position,
            None,
            window,
            cx,
        );
    }

    fn deploy_panel_context_menu(
        &mut self,
        position: Point<Pixels>,
        target_entry_index: Option<usize>,
        include_copy_paths: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_stash_items = !self.stash_entries.entries.is_empty();
        let has_tracked_changes = self.has_tracked_changes();
        let has_staged_changes = self.has_staged_changes();
        let has_unstaged_changes = self.has_unstaged_changes();
        let has_new_changes = self.new_count > 0;
        let has_staged_tracked_changes = target_entry_index
            .and_then(|entry_index| self.directory_descendants(entry_index))
            .map_or_else(|| self.has_staged_tracked_changes(), Self::contains_staged_tracked_entry);

        let context_menu = git_panel_context_menu(
            has_tracked_changes,
            has_staged_tracked_changes,
            has_staged_changes,
            has_unstaged_changes,
            has_new_changes,
            has_stash_items,
            !self.rebase_in_progress(cx),
            GitPanelViewOptions::get(cx).group_by,
            include_copy_paths,
            self.focus_handle.clone(),
            window,
            cx,
        );

        self.set_context_menu(context_menu, position, target_entry_index, window, cx);
    }

    fn set_context_menu(
        &mut self,
        context_menu: Entity<ContextMenu>,
        position: Point<Pixels>,
        target_entry_index: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let focus_handle = context_menu.focus_handle(cx);
        window.defer(cx, move |window, cx| {
            window.focus(&focus_handle, cx);
        });

        let subscription = cx.subscribe_in(&context_menu, window, |this, _, _: &DismissEvent, window, cx| {
            if this
                .context_menu
                .as_ref()
                .is_some_and(|context_menu| context_menu.menu.focus_handle(cx).contains_focused(window, cx))
            {
                this.activation_focus_handle(cx).focus(window, cx);
            }
            this.context_menu.take();
            cx.notify();
        });
        self.context_menu =
            Some(GitPanelContextMenu { menu: context_menu, position, target_entry_index, _subscription: subscription });
        cx.notify();
    }

    fn render_status_entry(
        &self,
        ix: usize,
        entry: &GitStatusEntry,
        depth: usize,
        repo: &Repository,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let tree_view = self.view_mode.tree_state().is_some();
        let display_name = entry.display_name();

        let selected = self.selected_entry == Some(ix);
        let marked = self.marked_entries.contains(&entry.repo_path);
        let status = entry.status;
        let label_color = Color::Default;
        let path_color = if status.is_deleted() { Color::Disabled } else { Color::Muted };

        let id: ElementId = ElementId::Name(format!("entry_{}_{}", display_name, ix).into());
        let checkbox_wrapper_id: ElementId =
            ElementId::Name(format!("entry_{}_{}_checkbox_wrapper", display_name, ix).into());
        let checkbox_id: ElementId = ElementId::Name(format!("entry_{}_{}_checkbox", display_name, ix).into());

        let stage_status = GitPanel::stage_status_for_entry(entry, repo);
        let stage_intent = self.stage_intent_for_entry_index(ix);
        let resolved_conflict = self.is_resolved_conflict(ix, cx);
        let toggle_state = stage_intent.checkbox_state(|| {
            if self.show_placeholders && !self.has_staged_changes() && !entry.status.is_created() {
                ToggleState::Selected
            } else {
                match stage_status {
                    StageStatus::Staged => ToggleState::Selected,
                    StageStatus::Unstaged => ToggleState::Unselected,
                    StageStatus::PartiallyStaged => ToggleState::Indeterminate,
                }
            }
        });

        let handle = cx.weak_entity();

        let selected_bg_alpha = 0.08;
        let marked_bg_alpha = 0.12;
        let state_opacity_step = 0.04;

        let info_color = cx.theme().status().info;

        let base_bg = match (selected, marked) {
            (true, true) => info_color.alpha(selected_bg_alpha + marked_bg_alpha),
            (true, false) => info_color.alpha(selected_bg_alpha),
            (false, true) => info_color.alpha(marked_bg_alpha),
            _ => cx.theme().colors().ghost_element_background,
        };

        let (hover_bg, active_bg) = if selected {
            (
                info_color.alpha(selected_bg_alpha + state_opacity_step),
                info_color.alpha(selected_bg_alpha + state_opacity_step * 2.0),
            )
        } else {
            (cx.theme().colors().ghost_element_hover, cx.theme().colors().ghost_element_active)
        };

        let indent = px(depth as f32 * TREE_INDENT);
        let name_row = h_flex().min_w_0().flex_1().gap_1().pl(indent).child(git_status_icon(status)).map(|this| {
            if tree_view {
                this.child(
                    self.entry_label(display_name, label_color)
                        .when(status.is_deleted(), Label::strikethrough)
                        .truncate(),
                )
            } else {
                this.child(self.path_formatted(
                    entry.parent_dir(),
                    path_color,
                    display_name,
                    label_color,
                    status.is_deleted(),
                ))
            }
        });

        let id_for_diff_stat = id.clone();

        h_flex()
            .id(id)
            .h(self.list_item_height())
            .w_full()
            .pl_2p5()
            .pr_1()
            .gap_1p5()
            .border_1()
            .border_r_2()
            .when(selected && self.focus_handle.is_focused(window), |el| {
                el.border_color(cx.theme().colors().panel_focused_border)
            })
            .bg(base_bg)
            .hover(|s| s.bg(hover_bg))
            .active(|s| s.bg(active_bg))
            .child(name_row)
            .when_some(entry.diff_stat, move |this, stat| {
                let id = format!("diff-stat-{}", id_for_diff_stat);
                this.child(ui::DiffStat::new(id, stat.added as usize, stat.deleted as usize))
            })
            .child(
                div().id(checkbox_wrapper_id).flex_none().occlude().cursor_pointer().child(
                    Checkbox::new(checkbox_id, toggle_state)
                        .fill()
                        .elevation(ElevationIndex::Surface)
                        .disabled(resolved_conflict)
                        .on_click_ext({
                            let entry = entry.clone();
                            let this = cx.weak_entity();
                            move |_, click, window, cx| {
                                this.update(cx, |this, cx| {
                                    if resolved_conflict {
                                        return;
                                    }
                                    if click.modifiers().shift {
                                        this.stage_bulk(ix, stage_intent != StageIntent::Unstage, cx);
                                    } else {
                                        let list_entry = if tree_view {
                                            GitListEntry::TreeStatus(GitTreeStatusEntry { entry: entry.clone(), depth })
                                        } else {
                                            GitListEntry::Status(entry.clone())
                                        };
                                        this.toggle_staged_for_entry(&list_entry, stage_intent, window, cx);
                                    }
                                    cx.stop_propagation();
                                })
                                .ok();
                            }
                        })
                        .tooltip(move |_window, cx| {
                            if resolved_conflict {
                                Tooltip::simple("Conflict marked as resolved", cx)
                            } else {
                                let action = stage_intent.label(|| stage_status);
                                Tooltip::for_action(action, &ToggleStaged, cx)
                            }
                        }),
                ),
            )
            .on_click({
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.modifiers().shift {
                        let anchor_ix = this.selected_entry.unwrap_or(ix);
                        this.apply_range_gesture(anchor_ix, ix);
                        this.selected_entry = Some(ix);
                        cx.notify();
                    } else if event.modifiers().secondary() {
                        this.toggle_mark(ix, cx);
                    } else {
                        this.clear_marks_and_select(ix, cx);
                        this.open_selected_entry_on_click(event.click_count() > 1, window, cx);
                    }
                })
            })
            .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                // why isn't this happening automatically? we are passing MouseButton::Right to `on_mouse_down`?
                if event.button != MouseButton::Right {
                    return;
                }

                let Some(this) = handle.upgrade() else {
                    return;
                };
                this.update(cx, |this, cx| {
                    this.deploy_entry_context_menu(event.position, ix, window, cx);
                });
                cx.stop_propagation();
            })
            .into_any_element()
    }

    fn render_directory_entry(
        &self,
        ix: usize,
        entry: &GitTreeDirEntry,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let selected = self.selected_entry == Some(ix);
        let marked = self.marked_directories.contains(&entry.key);
        let id: ElementId = ElementId::Name(format!("dir_{}_{}", entry.name, ix).into());
        let checkbox_id: ElementId = ElementId::Name(format!("dir_checkbox_{}_{}", entry.name, ix).into());
        let checkbox_wrapper_id: ElementId =
            ElementId::Name(format!("dir_checkbox_wrapper_{}_{}", entry.name, ix).into());

        let selected_bg_alpha = 0.08;
        let marked_bg_alpha = 0.12;
        let state_opacity_step = 0.04;

        let info_color = cx.theme().status().info;
        let colors = cx.theme().colors();

        let base_bg = match (selected, marked) {
            (true, true) => info_color.alpha(selected_bg_alpha + marked_bg_alpha),
            (true, false) => info_color.alpha(selected_bg_alpha),
            (false, true) => info_color.alpha(marked_bg_alpha),
            _ => colors.ghost_element_background,
        };

        let (hover_bg, active_bg) = if selected {
            (
                info_color.alpha(selected_bg_alpha + state_opacity_step),
                info_color.alpha(selected_bg_alpha + state_opacity_step * 2.0),
            )
        } else {
            (colors.ghost_element_hover, colors.ghost_element_active)
        };

        let folder_indicators =
            FileIcons::get_folder_indicators(FolderIndicator::Icon, entry.expanded, entry.key.path.as_std_path(), cx);
        let fallback_folder_icon = if entry.expanded { IconName::FolderOpen } else { IconName::Folder };

        let stage_status = if let Some(repo) = &self.active_repository {
            self.stage_status_for_directory(entry, repo.read(cx))
        } else {
            log::error!("Won't have entries to render without an active repository in Git Panel");
            StageStatus::PartiallyStaged
        };

        let stage_intent = StageIntent::for_section(entry.key.section);
        let resolved_conflict = self.is_resolved_conflict(ix, cx);
        let toggle_state = stage_intent.checkbox_state(|| match stage_status {
            StageStatus::Staged => ToggleState::Selected,
            StageStatus::Unstaged => ToggleState::Unselected,
            StageStatus::PartiallyStaged => ToggleState::Indeterminate,
        });

        let is_module = entry.is_module;
        // The end of a module's name tells it from the others.
        let name = if is_module {
            self.entry_label(entry.name.clone(), Color::Default).truncate_start()
        } else {
            self.entry_label(entry.name.clone(), Color::Muted).truncate()
        };
        let name_row = h_flex()
            .min_w_0()
            .gap_1()
            .pl(px(entry.depth as f32 * TREE_INDENT))
            .child(h_flex().flex_none().gap_0p5().children({
                let render_indicator = |themed: Option<SharedString>, fallback: IconName| {
                    themed
                        .map(Icon::from_path)
                        .unwrap_or_else(|| Icon::new(fallback))
                        .size(IconSize::Small)
                        .color(Color::Muted)
                };

                [render_indicator(folder_indicators.icon, fallback_folder_icon)]
            }))
            .child(div().min_w_0().child(name))
            .child(
                div()
                    .flex_none()
                    .child(Label::new(file_count_label(entry.file_count)).size(LabelSize::Small).color(Color::Muted)),
            );
        h_flex()
            .id(id)
            .h(self.list_item_height())
            .min_w_0()
            .w_full()
            .pl_2p5()
            .pr_1()
            .gap_1p5()
            .justify_between()
            .border_1()
            .border_r_2()
            .when(selected && self.focus_handle.is_focused(window), |el| {
                el.border_color(cx.theme().colors().panel_focused_border)
            })
            .bg(base_bg)
            .hover(|s| s.bg(hover_bg))
            .active(|s| s.bg(active_bg))
            .child(name_row)
            .child(
                div().id(checkbox_wrapper_id).flex_none().occlude().cursor_pointer().child(
                    Checkbox::new(checkbox_id, toggle_state)
                        .disabled(resolved_conflict)
                        .fill()
                        .elevation(ElevationIndex::Surface)
                        .on_click({
                            let entry = entry.clone();
                            let this = cx.weak_entity();
                            move |_, window, cx| {
                                this.update(cx, |this, cx| {
                                    if resolved_conflict {
                                        return;
                                    }
                                    this.toggle_staged_for_entry(
                                        &GitListEntry::Directory(entry.clone()),
                                        stage_intent,
                                        window,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                })
                                .ok();
                            }
                        })
                        .tooltip(move |_window, cx| {
                            if resolved_conflict {
                                Tooltip::simple("Conflicts marked as resolved", cx)
                            } else {
                                let action = stage_intent.label(|| stage_status);
                                Tooltip::simple(format!("{action} {}", if is_module { "Module" } else { "Folder" }), cx)
                            }
                        }),
                ),
            )
            .on_click({
                let key = entry.key.clone();
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.modifiers().shift {
                        let anchor_ix = this.selected_entry.unwrap_or(ix);
                        this.apply_range_gesture(anchor_ix, ix);
                        this.selected_entry = Some(ix);
                        cx.notify();
                    } else if event.modifiers().secondary() {
                        this.toggle_mark(ix, cx);
                    } else {
                        this.clear_marks();
                        this.selected_entry = Some(ix);
                        this.toggle_directory(&key, window, cx);
                    }
                })
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.deploy_entry_context_menu(event.position, ix, window, cx);
                }),
            )
            .into_any_element()
    }

    fn path_formatted(
        &self,
        directory: Option<String>,
        path_color: Color,
        file_name: String,
        label_color: Color,
        strikethrough: bool,
    ) -> Div {
        let file_name = format!("{} ", file_name);

        h_flex()
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .child(self.entry_label(file_name, label_color).when(strikethrough, Label::strikethrough)),
            )
            .when_some(directory, |this, dir| {
                this.child(self.entry_label(dir, path_color).truncate_start().when(strikethrough, Label::strikethrough))
            })
    }

    pub fn load_commit_template(&self, cx: &mut Context<Self>) -> Task<anyhow::Result<Option<GitCommitTemplate>>> {
        let Some(repo) = self.active_repository.clone() else {
            return Task::ready(Err(anyhow::anyhow!("no active repo")));
        };
        repo.update(cx, |repo, cx| {
            let rx = repo.load_commit_template_text();
            cx.spawn(async move |_, _| rx.await?)
        })
    }

    pub const fn amend_pending(&self) -> bool {
        self.amend_pending
    }

    /// Sets the pending amend state, ensuring that the original commit message
    /// is either saved, when `value` is `true` and there's no pending amend, or
    /// restored, when `value` is `false` and there's a pending amend.
    pub fn set_amend_pending(&mut self, value: bool, cx: &mut Context<Self>) {
        if value && !self.amend_pending {
            let current_message = self.commit_message_buffer(cx).read(cx).text();
            self.original_commit_message = if current_message.trim().is_empty() { None } else { Some(current_message) };
        } else if !value && self.amend_pending {
            let message = self.original_commit_message.take().unwrap_or_default();
            self.commit_message_buffer(cx).update(cx, |buffer, cx| {
                let start = buffer.anchor_before(0);
                let end = buffer.anchor_after(buffer.len());
                buffer.edit([(start..end, message)], None, cx);
            });
        }

        self.amend_pending = value;
        cx.notify();
    }

    fn set_skip_hooks_enabled(&mut self, value: bool, cx: &mut Context<Self>) {
        if self.skip_hooks_enabled != value {
            self.skip_hooks_enabled = value;
            cx.notify();
        }
    }

    pub fn toggle_skip_hooks(&mut self, _: &SkipHooks, _window: &mut Window, cx: &mut Context<Self>) {
        self.set_skip_hooks_enabled(!self.skip_hooks_enabled, cx);
    }

    pub fn set_signoff_enabled(&mut self, value: bool, cx: &mut Context<Self>) {
        self.signoff_enabled = value;
        cx.notify();
    }

    pub fn toggle_signoff_enabled(&mut self, _: &Signoff, _window: &mut Window, cx: &mut Context<Self>) {
        self.set_signoff_enabled(!self.signoff_enabled, cx);
    }

    pub async fn load(workspace: WeakEntity<Workspace>, mut cx: AsyncWindowContext) -> anyhow::Result<Entity<Self>> {
        workspace.update_in(&mut cx, |workspace, window, cx| GitPanel::new(workspace, window, cx))
    }

    fn stage_bulk(&mut self, mut index: usize, stage: bool, cx: &Context<'_, Self>) {
        let Some(op) = self.bulk_staging.as_ref() else {
            return;
        };
        let Some(mut anchor_index) = self.entry_by_path(&op.anchor) else {
            return;
        };
        // Only a staged anchor survives the next entries refresh, so there's no
        // point re-anchoring on the entry we're about to unstage.
        if stage
            && let Some(entry) = self.entries.get(index)
            && let Some(entry) = entry.status_entry()
        {
            self.set_bulk_staging_anchor(entry.repo_path.clone(), cx);
        }
        if index < anchor_index {
            mem::swap(&mut index, &mut anchor_index);
        }
        let Some(repo) = self.active_repository.clone() else {
            return;
        };
        let repo = repo.read(cx);
        // Conflicts only change staging via their own explicit controls; a
        // range sweep must neither mark them resolved nor un-resolve them.
        let entries = self
            .entries
            .get(anchor_index..=index)
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| entry.status_entry().cloned())
            .filter(|entry| !repo.had_conflict_on_last_merge_head_change(&entry.repo_path))
            .collect::<Vec<_>>();
        self.change_file_stage(stage, entries, cx);
    }

    fn set_bulk_staging_anchor(&mut self, path: RepoPath, cx: &Context<'_, GitPanel>) {
        let Some(repo) = self.active_repository.as_ref() else {
            return;
        };
        self.bulk_staging = Some(BulkStaging { repo_id: repo.read(cx).id, anchor: path });
    }

    pub(crate) fn toggle_amend_pending(&mut self, cx: &mut Context<Self>) {
        self.set_amend_pending(!self.amend_pending, cx);
        if self.amend_pending {
            self.load_last_commit_message(cx);
        }
    }
}

impl GitPanel {
    pub fn selected_file_history_target(&self) -> Option<(Entity<Repository>, RepoPath)> {
        let entry = self.get_selected_entry()?.status_entry()?;
        let repository = self.active_repository.clone()?;
        if entry.status.is_created() {
            return None;
        }
        Some((repository, entry.repo_path.clone()))
    }
}

/// Changelists and the shelf.
impl GitPanel {
    /// Starts reading the active repository's changelists and shelf when it changes.
    fn load_repository_files(&mut self, window: &Window, cx: &Context<Self>) {
        let Some((repo_id, changelists_path, shelf_dir)) = self.active_repository.as_ref().map(|repo| {
            let repo = repo.read(cx);
            (
                repo.id,
                Changelists::file_path(&repo.repository_dir_abs_path),
                shelf::shelf_dir(&repo.common_dir_abs_path),
            )
        }) else {
            self.repository_files = None;
            self.changelists = Changelists::default();
            self.shelf.clear();
            return;
        };
        if self.repository_files.as_ref().is_some_and(|files| files.repo_id == repo_id) {
            return;
        }
        self.repository_files = Some(RepositoryFiles {
            repo_id,
            changelists: changelists_path.clone(),
            shelf: shelf_dir.clone(),
            loaded: false,
        });
        self.changelists = Changelists::default();
        self.shelf.clear();
        self.load_repository_files_task = cx.spawn_in(window, async move |this, cx| {
            let (changelists, shelf) = cx
                .background_spawn(async move { (Changelists::load(&changelists_path), shelf::load_shelf(&shelf_dir)) })
                .await;
            this.update_in(cx, |this, window, cx| {
                let Some(files) = this.repository_files.as_mut().filter(|files| files.repo_id == repo_id) else {
                    return;
                };
                files.loaded = true;
                this.changelists = changelists;
                this.shelf = shelf;
                this.update_visible_entries(window, cx);
            })
            .ok();
        });
    }

    /// Pins the repository's changed tracked files to changelists and saves them if that changed anything.
    fn sync_changelists(&mut self, repo: &Repository, cx: &App) {
        if !self.repository_files.as_ref().is_some_and(|files| files.loaded && files.repo_id == repo.id) {
            return;
        }
        let (untracked, tracked): (Vec<RepoPath>, Vec<RepoPath>) = repo.cached_status().partition_map(|entry| {
            if entry.status.is_untracked() {
                itertools::Either::Left(entry.repo_path)
            } else {
                itertools::Either::Right(entry.repo_path)
            }
        });
        // Statuses are empty until the first scan; that must not forget every file's changelist.
        let has_status = !tracked.is_empty() || !untracked.is_empty();
        if has_status
            && self
                .changelists
                .sync(tracked.iter().map(|path| path.as_unix_str()), untracked.iter().map(|path| path.as_unix_str()))
        {
            self.save_changelists(cx);
        }
    }

    fn save_changelists(&self, cx: &App) {
        let Some(files) = self.repository_files.as_ref().filter(|files| files.loaded) else {
            return;
        };
        let (changelists, path) = (self.changelists.clone(), files.changelists.clone());
        cx.background_spawn(async move { changelists.save(&path).log_err() }).detach();
    }

    /// Applies `update` to the changelists, then saves and redraws them; errors become a toast.
    fn update_changelists(
        &mut self,
        update: impl FnOnce(&mut Changelists) -> anyhow::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = update(&mut self.changelists) {
            self.show_error_toast("changelist", error, cx);
            return;
        }
        self.save_changelists(cx);
        self.update_visible_entries(window, cx);
    }

    /// The changelist of the selected row, else the active one.
    fn selected_changelist(&self) -> u32 {
        match self.selected_entry.and_then(|ix| self.section_for_entry_index(ix)) {
            Some(Section::Changelist(id)) => id,
            _ => self.changelists.active,
        }
    }

    /// Opens a one-line text prompt and runs `on_confirm` on the panel with the entered text.
    fn prompt_for_text(
        &self,
        title: &'static str,
        initial_text: String,
        on_confirm: impl FnOnce(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        // Actions on the panel can be dispatched while `Workspace` is leased.
        cx.defer_in(window, move |this, window, cx| {
            this.workspace
                .update(cx, |workspace, cx| {
                    let on_confirm = move |text: String, window: &mut Window, cx: &mut App| {
                        panel.update(cx, |panel, cx| on_confirm(panel, text, window, cx)).ok();
                    };
                    text_prompt::prompt_for_text(workspace, title, initial_text, on_confirm, window, cx);
                })
                .ok();
        });
    }

    fn new_changelist(&mut self, _: &NewChangelist, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_new_changelist(Vec::new(), window, cx);
    }

    /// Creates a changelist named by the user and moves `files` into it.
    fn prompt_for_new_changelist(&self, files: Vec<GitStatusEntry>, window: &Window, cx: &mut Context<Self>) {
        self.prompt_for_text(
            "New Changelist",
            String::new(),
            move |this, name, window, cx| {
                let mut new_id = None;
                this.update_changelists(
                    |changelists| {
                        new_id = Some(changelists.add(&name)?);
                        Ok(())
                    },
                    window,
                    cx,
                );
                if let Some(id) = new_id
                    && !files.is_empty()
                {
                    this.move_entries_to_changelist(files, id, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn edit_changelist(&mut self, _: &EditChangelist, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_to_rename_changelist(self.selected_changelist(), window, cx);
    }

    fn prompt_to_rename_changelist(&self, id: u32, window: &Window, cx: &mut Context<Self>) {
        let Some(list) = self.changelists.get(id) else {
            return;
        };
        self.prompt_for_text(
            "Edit Changelist",
            list.name.clone(),
            move |this, name, window, cx| {
                this.update_changelists(|changelists| changelists.rename(id, &name), window, cx);
            },
            window,
            cx,
        );
    }

    fn delete_changelist(&mut self, _: &DeleteChangelist, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.selected_changelist();
        self.update_changelists(|changelists| changelists.remove(id), window, cx);
    }

    fn set_active_changelist(&mut self, _: &SetActiveChangelist, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.selected_changelist();
        self.update_changelists(
            |changelists| {
                changelists.set_active(id);
                Ok(())
            },
            window,
            cx,
        );
    }

    fn move_to_changelist(&mut self, _: &MoveToChangelist, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.effective_status_entries();
        if entries.is_empty() {
            return;
        }
        let current: FxHashSet<u32> = entries
            .iter()
            .filter(|entry| !entry.status.is_untracked())
            .map(|entry| self.changelists.list_of(entry.repo_path.as_unix_str()))
            .collect();
        // Offer every other changelist; with all files in one list, that one is left out.
        let targets: Vec<(u32, SharedString)> = self
            .changelists
            .lists
            .iter()
            .filter(|list| current.len() != 1 || !current.contains(&list.id))
            .map(|list| (list.id, list.name.clone().into()))
            .collect();
        let mut options: Vec<SharedString> = targets.iter().map(|(_, name)| name.clone()).collect();
        options.push("New Changelist…".into());
        let choice = picker_prompt::prompt("Move to Changelist", options, self.workspace.clone(), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(choice) = choice.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| match targets.get(choice) {
                Some((id, _)) => this.move_entries_to_changelist(entries, *id, window, cx),
                None => this.prompt_for_new_changelist(entries, window, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Moves files into a changelist. Untracked files are staged, as IntelliJ adds them to VCS.
    fn move_entries_to_changelist(
        &mut self,
        entries: Vec<GitStatusEntry>,
        id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let untracked: Vec<GitStatusEntry> =
            entries.iter().filter(|entry| entry.status.is_untracked()).cloned().collect();
        self.update_changelists(
            |changelists| {
                changelists.move_files(entries.iter().map(|entry| entry.repo_path.as_unix_str()), id);
                Ok(())
            },
            window,
            cx,
        );
        if !untracked.is_empty() {
            self.change_file_stage(true, untracked, cx);
        }
    }

    fn shelve_changes(&mut self, _: &ShelveChanges, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.effective_status_entries();
        let id = self.selected_changelist();
        let name = self.changelists.get(id).map(|list| list.name.clone()).unwrap_or_default();
        self.prompt_to_shelve(entries, name, window, cx);
    }

    fn prompt_to_shelve(&self, entries: Vec<GitStatusEntry>, name: String, window: &Window, cx: &mut Context<Self>) {
        if entries.is_empty() || self.rebase_in_progress(cx) {
            return;
        }
        self.prompt_for_text(
            "Shelve Changes",
            name,
            move |this, name, window, cx| this.shelve(entries, name, window, cx),
            window,
            cx,
        );
    }

    /// Saves the files' changes as a new shelf patch, then rolls them back.
    fn shelve(&self, entries: Vec<GitStatusEntry>, name: String, window: &Window, cx: &mut Context<Self>) {
        let (Some(repo), Some(shelf_dir)) =
            (self.active_repository.clone(), self.repository_files.as_ref().map(|files| files.shelf.clone()))
        else {
            return;
        };
        let name = if name.trim().is_empty() { "Shelved changes".to_string() } else { name };
        let (untracked, tracked): (Vec<RepoPath>, Vec<RepoPath>) =
            entries.iter().unique_by(|entry| entry.repo_path.clone()).partition_map(|entry| {
                if entry.status.is_untracked() {
                    itertools::Either::Left(entry.repo_path.clone())
                } else {
                    itertools::Either::Right(entry.repo_path.clone())
                }
            });
        let file_count = tracked.len() + untracked.len();
        let save = match self.save_dirty_files(window, cx) {
            Ok(save) => save,
            Err(error) => return self.show_error_toast("shelve", error, cx),
        };
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<()> = async {
                if !save.await? {
                    return Ok(());
                }
                let reset_paths = tracked.clone();
                let patch = repo
                    .update(cx, |repo, _| {
                        repo.send_job(Some("Shelving changes".into()), move |state, _| async move {
                            state.backend.create_patch(tracked, untracked, state.environment).await
                        })
                    })
                    .await??;
                let id = OffsetDateTime::now_utc().unix_timestamp_nanos() as u64 / 1_000_000;
                let path =
                    cx.background_spawn(async move { shelf::write_shelf(&shelf_dir, id, &name, &patch) }).await?;
                let revert = repo
                    .update(cx, |repo, _| {
                        let path = path.clone();
                        repo.send_job(None, move |state, _| async move {
                            state.backend.apply_patch(path, true, state.environment.clone()).await?;
                            state.backend.unstage_paths(reset_paths, state.environment).await
                        })
                    })
                    .await?;
                if let Err(error) = revert {
                    // A patch that doesn't revert cleanly leaves the files untouched, so drop the copy.
                    std::fs::remove_file(&path).log_err();
                    return Err(error);
                }
                this.update(cx, |this, cx| {
                    this.reload_shelf(cx);
                    this.show_info_toast(
                        format!("Shelved {file_count} {}", if file_count == 1 { "file" } else { "files" }),
                        cx,
                    );
                })?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                this.update(cx, |this, cx| this.show_error_toast("shelve", error, cx)).ok();
            }
        })
        .detach();
    }

    fn show_info_toast(&self, message: String, cx: &mut App) {
        self.workspace
            .update(cx, |workspace, cx| {
                let toast = StatusToast::new(message, cx, |this, _| {
                    this.icon(Icon::new(IconName::Check).size(IconSize::Small).color(Color::Muted))
                });
                workspace.toggle_status_toast(toast, cx);
            })
            .ok();
    }

    fn reload_shelf(&self, cx: &Context<Self>) {
        let Some(dir) = self.repository_files.as_ref().map(|files| files.shelf.clone()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let shelf = cx
                .background_spawn({
                    let dir = dir.clone();
                    async move { shelf::load_shelf(&dir) }
                })
                .await;
            this.update(cx, |this, cx| {
                if this.repository_files.as_ref().is_some_and(|files| files.shelf == dir) {
                    this.shelf = shelf;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Applies a shelved changelist to the working tree and removes it from the shelf.
    fn unshelve(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(repo), Some(shelved)) =
            (self.active_repository.clone(), self.shelf.iter().find(|shelved| shelved.id == id).cloned())
        else {
            return;
        };
        let save = match self.save_dirty_files(window, cx) {
            Ok(save) => save,
            Err(error) => return self.show_error_toast("unshelve", error, cx),
        };
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<()> = async {
                if !save.await? {
                    return Ok(());
                }
                let path = shelved.path.clone();
                repo.update(cx, |repo, _| {
                    repo.send_job(Some("Unshelving changes".into()), move |state, _| async move {
                        state.backend.apply_patch(path, false, state.environment).await
                    })
                })
                .await??;
                let path = shelved.path.clone();
                cx.background_spawn(async move { std::fs::remove_file(path) }).await?;
                Ok(())
            }
            .await;
            this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.show_error_toast("unshelve", error, cx);
                }
                this.reload_shelf(cx);
            })
            .ok();
        })
        .detach();
    }

    fn delete_shelved(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shelved) = self.shelf.iter().find(|shelved| shelved.id == id).cloned() else {
            return;
        };
        let answer = prompt::<DeleteCancel>(
            &format!("Delete shelved changes \"{}\"?", shelved.name),
            Some("The changes can't be restored."),
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if let Ok(DeleteCancel::Delete) = answer.await {
                cx.background_spawn(async move { std::fs::remove_file(shelved.path) }).await.log_err();
                this.update(cx, |this, cx| this.reload_shelf(cx)).ok();
            }
        })
        .detach();
    }

    fn open_shelved_patch(&self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.shelf.iter().find(|shelved| shelved.id == id).map(|shelved| shelved.path.clone()) else {
            return;
        };
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.open_abs_path(path, OpenOptions::default(), window, cx).detach_and_log_err(cx);
            })
            .ok();
    }

    fn set_tab(&mut self, tab: GitPanelTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.context_menu.take();
        if tab == GitPanelTab::Shelf {
            self.reload_shelf(cx);
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    /// The tool window title: IntelliJ's "Commit" and "Shelf" tabs.
    fn render_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = |id: &'static str, label: &'static str, tab: GitPanelTab, cx: &mut Context<Self>| {
            let selected = self.tab == tab;
            h_flex()
                .id(id)
                .h_full()
                .px_1()
                .border_b_2()
                .border_color(if selected { cx.theme().colors().text_accent } else { gpui::transparent_black() })
                .cursor_pointer()
                .child(Label::new(label).weight(gpui::FontWeight::MEDIUM).color(if selected {
                    Color::Default
                } else {
                    Color::Muted
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.set_tab(tab, window, cx)))
        };
        h_flex()
            .h_full()
            .gap_2()
            .child(tab("commit-tab", "Commit", GitPanelTab::Commit, cx))
            .child(tab("shelf-tab", "Shelf", GitPanelTab::Shelf, cx))
            .into_any_element()
    }

    fn deploy_changelist_context_menu(
        &mut self,
        position: Point<Pixels>,
        id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_active = self.changelists.active == id;
        let files = self.section_status_entries(Section::Changelist(id));
        let has_files = !files.is_empty();
        let name = self.changelists.get(id).map(|list| list.name.clone()).unwrap_or_default();
        let panel = cx.entity().downgrade();
        let focus_handle = self.focus_handle.clone();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            let on_panel = |f: fn(&mut Self, u32, &mut Window, &mut Context<Self>)| {
                let panel = panel.clone();
                move |window: &mut Window, cx: &mut App| {
                    panel.update(cx, |this, cx| f(this, id, window, cx)).ok();
                }
            };
            let shelve = {
                let panel = panel.clone();
                move |window: &mut Window, cx: &mut App| {
                    let (files, name) = (files.clone(), name.clone());
                    panel.update(cx, |this, cx| this.prompt_to_shelve(files, name, window, cx)).ok();
                }
            };
            menu.context(focus_handle)
                .entry(
                    "New Changelist…",
                    Some(NewChangelist.boxed_clone()),
                    on_panel(|this, _, window, cx| this.prompt_for_new_changelist(Vec::new(), window, cx)),
                )
                .item(ContextMenuEntry::new("Delete Changelist").disabled(is_active).handler(on_panel(
                    |this, id, window, cx| this.update_changelists(|changelists| changelists.remove(id), window, cx),
                )))
                .item(
                    ContextMenuEntry::new("Set Active Changelist")
                        .action(SetActiveChangelist.boxed_clone())
                        .disabled(is_active)
                        .handler(on_panel(|this, id, window, cx| {
                            this.update_changelists(
                                |changelists| {
                                    changelists.set_active(id);
                                    Ok(())
                                },
                                window,
                                cx,
                            )
                        })),
                )
                .entry(
                    "Edit Changelist…",
                    Some(EditChangelist.boxed_clone()),
                    on_panel(|this, id, window, cx| this.prompt_to_rename_changelist(id, window, cx)),
                )
                .separator()
                .item(ContextMenuEntry::new("Shelve Changes…").disabled(!has_files).handler(shelve))
        });
        self.set_context_menu(menu, position, None, window, cx);
    }

    /// The files listed under `section`.
    fn section_status_entries(&self, section: Section) -> Vec<GitStatusEntry> {
        let mut entries: Vec<(usize, GitStatusEntry)> = self
            .projected_entries_by_path
            .values()
            .flatten()
            .filter(|projected| projected.section == section)
            .filter_map(|projected| Some((projected.index, self.entries.get(projected.index)?.status_entry()?.clone())))
            .collect();
        entries.sort_by_key(|(index, _)| *index);
        entries.into_iter().map(|(_, entry)| entry).collect()
    }

    fn deploy_shelf_context_menu(
        &mut self,
        position: Point<Pixels>,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_shelf = Some(id);
        let panel = cx.entity().downgrade();
        let can_unshelve = !self.rebase_in_progress(cx);
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            let on_panel = |f: fn(&mut Self, u64, &mut Window, &mut Context<Self>)| {
                let panel = panel.clone();
                move |window: &mut Window, cx: &mut App| {
                    panel.update(cx, |this, cx| f(this, id, window, cx)).ok();
                }
            };
            menu.item(ContextMenuEntry::new("Unshelve").disabled(!can_unshelve).handler(on_panel(Self::unshelve)))
                .entry("Open Patch", None, on_panel(|this, id, window, cx| this.open_shelved_patch(id, window, cx)))
                .separator()
                .entry("Delete", None, on_panel(Self::delete_shelved))
        });
        self.set_context_menu(menu, position, None, window, cx);
    }

    fn render_shelf(&self, cx: &Context<Self>) -> AnyElement {
        if self.shelf.is_empty() {
            return v_flex()
                .id("shelf")
                .size_full()
                .items_center()
                .justify_center()
                .gap_1()
                .child(Label::new("No shelved changes").color(Color::Muted))
                .child(
                    Label::new("Shelve changes from the Commit tab's context menu")
                        .size(LabelSize::Small)
                        .color(Color::Placeholder),
                )
                .into_any_element();
        }
        let now = OffsetDateTime::now_utc();
        let timezone = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
        let row_height = self.list_item_height();
        let hover = cx.theme().colors().ghost_element_hover;
        let selected_bg = cx.theme().colors().ghost_element_selected;
        let mut rows = Vec::new();
        for shelved in &self.shelf {
            let id = shelved.id;
            let expanded = self.expanded_shelves.contains(&id);
            let date = OffsetDateTime::from_unix_timestamp_nanos(i128::from(id) * 1_000_000).map_or_else(
                |_| String::new(),
                |date| {
                    time_format::format_localized_timestamp(date, now, timezone, time_format::TimestampFormat::Relative)
                },
            );
            let file_count = shelved.files.len();
            rows.push(
                h_flex()
                    .id(ElementId::Name(format!("shelved-{id}").into()))
                    .h(row_height)
                    .w_full()
                    .pl_1()
                    .pr_2()
                    .gap_1()
                    .cursor_pointer()
                    .when(self.selected_shelf == Some(id), |row| row.bg(selected_bg))
                    .hover(|style| style.bg(hover))
                    .child(
                        Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(Label::new(shelved.name.clone()).single_line().truncate())
                    .child(
                        Label::new(format!("{file_count} {}", if file_count == 1 { "file" } else { "files" }))
                            .color(Color::Muted)
                            .single_line(),
                    )
                    .child(div().flex_1())
                    .child(Label::new(date).size(LabelSize::Small).color(Color::Muted).single_line())
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.selected_shelf = Some(id);
                        if event.click_count() > 1 {
                            this.open_shelved_patch(id, window, cx);
                        } else if !this.expanded_shelves.remove(&id) {
                            this.expanded_shelves.insert(id);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.deploy_shelf_context_menu(event.position, id, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element(),
            );
            if expanded {
                for (ix, file) in shelved.files.iter().enumerate() {
                    let path = Path::new(file);
                    let file_name = path.file_name().map_or_else(|| file.clone(), |name| name.to_string_lossy().into());
                    let parent = path.parent().map(|parent| parent.to_string_lossy().into_owned()).unwrap_or_default();
                    let icon = FileIcons::get_icon(path, cx)
                        .map_or_else(|| Icon::new(IconName::File), Icon::from_path)
                        .size(IconSize::Small)
                        .color(Color::Muted);
                    rows.push(
                        h_flex()
                            .id(ElementId::Name(format!("shelved-{id}-{ix}").into()))
                            .h(row_height)
                            .w_full()
                            .pl(px(TREE_INDENT + 4.))
                            .pr_2()
                            .gap_1p5()
                            .hover(|style| style.bg(hover))
                            .child(icon)
                            .child(Label::new(file_name).single_line())
                            .child(
                                Label::new(parent).color(Color::Muted).size(LabelSize::Small).single_line().truncate(),
                            )
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                this.selected_shelf = Some(id);
                                if event.click_count() > 1 {
                                    this.open_shelved_patch(id, window, cx);
                                }
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
        v_flex().id("shelf").size_full().overflow_y_scroll().children(rows).into_any_element()
    }
}

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_entries = !self.entries.is_empty();

        v_flex()
            .id("git_panel")
            .key_context(self.dispatch_context(window, cx))
            .track_focus(&self.focus_handle)
            .map(|this| {
                this.on_action(cx.listener(Self::toggle_staged_for_selected))
                    .on_action(cx.listener(Self::stage_range))
                    .on_action(cx.listener(GitPanel::on_commit))
                    .on_action(cx.listener(GitPanel::toggle_skip_hooks))
                    .on_action(cx.listener(GitPanel::on_amend))
                    .on_action(cx.listener(GitPanel::toggle_signoff_enabled))
                    .on_action(cx.listener(Self::stage_all))
                    .on_action(cx.listener(Self::unstage_all))
                    .on_action(cx.listener(Self::stage_selected))
                    .on_action(cx.listener(Self::unstage_selected))
                    .on_action(cx.listener(Self::stage_section))
                    .on_action(cx.listener(Self::unstage_section))
                    .on_action(cx.listener(Self::restore_tracked_files))
                    .on_action(cx.listener(Self::revert_selected))
                    .on_action(cx.listener(Self::add_to_gitignore))
                    .on_action(cx.listener(Self::add_to_git_info_exclude))
                    .on_action(cx.listener(Self::clean_all))
                    .on_action(cx.listener(Self::stash_all))
                    .on_action(cx.listener(Self::stash_tracked))
                    .on_action(cx.listener(Self::stash_staged))
                    .on_action(cx.listener(Self::stash_pop))
                    .on_action(cx.listener(Self::new_changelist))
                    .on_action(cx.listener(Self::edit_changelist))
                    .on_action(cx.listener(Self::delete_changelist))
                    .on_action(cx.listener(Self::set_active_changelist))
                    .on_action(cx.listener(Self::move_to_changelist))
                    .on_action(cx.listener(Self::shelve_changes))
            })
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::collapse_selected_entry))
            .on_action(cx.listener(Self::expand_selected_entry))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::first_entry))
            .on_action(cx.listener(Self::next_entry))
            .on_action(cx.listener(Self::previous_entry))
            .on_action(cx.listener(Self::last_entry))
            .on_action(cx.listener(Self::close_panel))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::open_diff))
            .on_action(cx.listener(Self::view_file))
            .on_action(cx.listener(Self::view_file_history))
            .on_action(cx.listener(Self::copy_path))
            .on_action(cx.listener(Self::copy_relative_path))
            .on_action(cx.listener(Self::view_unstaged_changes))
            .on_action(cx.listener(Self::view_staged_changes))
            .on_action(cx.listener(Self::focus_changes_list))
            .on_action(cx.listener(Self::focus_editor))
            .on_action(cx.listener(Self::toggle_commit_editor))
            .on_action(cx.listener(Self::set_sort_by_path))
            .on_action(cx.listener(Self::set_sort_by_name))
            .on_action(cx.listener(Self::set_group_by_none))
            .on_action(cx.listener(Self::set_group_by_status))
            .on_action(cx.listener(Self::set_group_by_staging))
            .on_action(cx.listener(Self::set_group_by_changelist))
            .on_action(cx.listener(Self::next_file_grouping))
            .on_action(cx.listener(Self::increase_font_size))
            .on_action(cx.listener(Self::decrease_font_size))
            .on_action(cx.listener(Self::reset_font_size))
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().colors().panel_background)
            .when(self.tab == GitPanelTab::Shelf, |this| this.child(self.render_shelf(cx)))
            .when(self.tab == GitPanelTab::Commit, |this| {
                this.child(
                    v_flex()
                        .size_full()
                        .children(self.render_changes_header(window, cx))
                        .when(!self.commit_editor_expanded, |this| {
                            this.map(|this| {
                                if let Some(repo) = self.active_repository.clone()
                                    && has_entries
                                {
                                    this.child(self.render_entries(repo, window, cx))
                                } else {
                                    this.child(self.render_empty_state(cx).into_any_element())
                                }
                            })
                        })
                        .children(self.render_footer(window, cx))
                        .when(self.amend_pending, |this| this.child(self.render_pending_amend(cx)))
                        .when(!self.amend_pending, |this| this.children(self.render_previous_commit(window, cx)))
                        .into_any_element(),
                )
            })
            .children(self.context_menu.as_ref().map(|context_menu| {
                deferred(
                    anchored().position(context_menu.position).anchor(Anchor::TopLeft).child(context_menu.menu.clone()),
                )
                .with_priority(1)
            }))
    }
}

impl Focusable for GitPanel {
    fn focus_handle(&self, _cx: &App) -> gpui::FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<Event> for GitPanel {}

impl EventEmitter<PanelEvent> for GitPanel {}

pub(crate) struct GitPanelAddon {
    pub(crate) workspace: WeakEntity<Workspace>,
}

impl editor::Addon for GitPanelAddon {
    fn to_any(&self) -> &dyn Any {
        self
    }

    fn render_buffer_header_controls(
        &self,
        _excerpt_info: &ExcerptBoundaryInfo,
        buffer: &language::BufferSnapshot,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let file = buffer.file()?;
        let git_panel = self.workspace.upgrade()?.read(cx).panel::<GitPanel>(cx)?;

        git_panel.read(cx).render_buffer_header_controls(&git_panel, file, window, cx)
    }

    fn full_file_diff_opener(&self, buffer: &language::BufferSnapshot, cx: &App) -> Option<FullFileDiffOpener> {
        let file = buffer.file()?;
        let repository =
            self.workspace.upgrade()?.read(cx).panel::<GitPanel>(cx)?.read(cx).active_repository.clone()?;
        let project_path = (file.worktree_id(cx), file.path().clone()).into();
        let repo_path = repository.read(cx).project_path_to_repo_path(&project_path, cx)?;
        let workspace = self.workspace.clone();
        Some(Rc::new(move |window, cx| {
            SoloDiffView::open_or_focus(repo_path.clone(), repository.clone(), workspace.clone(), window, cx)
                .detach_and_notify_err(workspace.clone(), window, cx);
        }))
    }
}

impl Panel for GitPanel {
    fn activation_focus_handle(&self, cx: &App) -> FocusHandle {
        if !self.commit_editor_collapsed && (self.entries.is_empty() || self.commit_editor_expanded) {
            self.commit_editor.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }

    fn persistent_name() -> &'static str {
        "GitPanel"
    }

    fn panel_key() -> &'static str {
        GIT_PANEL_KEY
    }

    fn position(&self, _: &Window, _: &App) -> DockPosition {
        DockPosition::Left
    }

    fn default_size(&self, _: &Window, _: &App) -> Pixels {
        DEFAULT_WIDTH
    }

    fn min_size(&self, _: &Window, _: &App) -> Option<Pixels> {
        Some(SIDEBAR_MIN_WIDTH)
    }

    fn icon(&self, _: &Window, _: &App) -> Option<ui::IconName> {
        Some(ui::IconName::GitCommit)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Commit")
    }

    fn render_title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(self.render_tabs(cx))
    }

    /// Without a row that folds there is nothing to expand.
    fn render_header_buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let can_fold = match self.tab {
            GitPanelTab::Commit => self.entries.iter().any(GitListEntry::is_foldable),
            GitPanelTab::Shelf => !self.shelf.is_empty(),
        };
        let panel = cx.weak_entity();
        can_fold.then(|| {
            let buttons = ui::expand_collapse_buttons(move |expand, window, cx| {
                panel.update(cx, |panel, cx| panel.set_all_expanded(expand, window, cx)).ok();
            });
            h_flex().gap_0p5().children(buttons.map(|button| button.icon_color(Color::Muted))).into_any_element()
        })
    }

    fn has_hide_button(&self) -> bool {
        false
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(Toggle)
    }

    fn activation_priority(&self) -> u32 {
        3
    }
}

pub fn panel_editor_container(_window: &mut Window, cx: &mut App) -> Div {
    v_flex().size_full().bg(cx.theme().colors().editor_background)
}

pub(crate) fn git_commit_editor_style(font_size: gpui::Pixels, cx: &App) -> EditorStyle {
    EditorStyle {
        background: cx.theme().colors().editor_background,
        cursor_colors: cx.theme().cursor_colors(),
        text: TextStyle {
            color: cx.theme().colors().text,
            font_family: font::buffer_font().family.clone(),
            font_fallbacks: font::buffer_font().fallbacks.clone(),
            font_features: font::buffer_font().features.clone(),
            font_size: AbsoluteLength::from(font_size),
            font_weight: font::buffer_font().weight,
            line_height: (font_size * BUFFER_LINE_HEIGHT).into(),
            ..Default::default()
        },
        syntax: cx.theme().syntax(),
        ..Default::default()
    }
}

struct GitPanelMessageTooltip {
    commit_tooltip: Option<Entity<CommitTooltip>>,
}

impl GitPanelMessageTooltip {
    fn new(
        git_panel: Entity<GitPanel>,
        sha: SharedString,
        repository: Entity<Repository>,
        window: &Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            cx.spawn_in(window, async move |this, cx| {
                let (details, workspace) = git_panel.update(cx, |git_panel, cx| {
                    (git_panel.load_commit_details(sha.to_string(), cx), git_panel.workspace.clone())
                });
                let details = details.await?;

                let commit_details = commit_tooltip::CommitDetails {
                    sha: details.sha.clone(),
                    author_name: details.author_name.clone(),
                    author_email: details.author_email.clone(),
                    commit_time: OffsetDateTime::from_unix_timestamp(details.commit_timestamp)?,
                    message: Some(ParsedCommitMessage { message: details.message }),
                    tag_names: Vec::new(),
                    boundary: false,
                };

                this.update(cx, |this: &mut GitPanelMessageTooltip, cx| {
                    this.commit_tooltip =
                        Some(cx.new(move |cx| CommitTooltip::new(commit_details, repository, workspace, cx)));
                    cx.notify();
                })
            })
            .detach();

            Self { commit_tooltip: None }
        })
    }
}

impl Render for GitPanelMessageTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(commit_tooltip) = &self.commit_tooltip {
            commit_tooltip.clone().into_any_element()
        } else {
            gpui::Empty.into_any_element()
        }
    }
}

/// Label of the context-menu entry that reverts the selection. Untracked
/// entries are deleted (moved to the system trash), matching the project panel.
fn restore_title(target_kind: SelectionTargetKind, all_created: bool, all_deleted: bool, file_count: usize) -> String {
    let file_label = if file_count == 1 { "File" } else { "Files" };
    match (target_kind, all_created, all_deleted) {
        (SelectionTargetKind::Directory, true, _) => "Delete Folder".into(),
        (SelectionTargetKind::Directory, false, _) => "Discard Changes".into(),
        (SelectionTargetKind::File, true, _) => "Delete File".into(),
        (SelectionTargetKind::File, _, true) => "Restore File".into(),
        (SelectionTargetKind::File, _, _) => "Discard Changes".into(),
        (SelectionTargetKind::Multiple, true, _) => format!("Delete {file_count} {file_label}"),
        (SelectionTargetKind::Multiple, _, true) => format!("Restore {file_count} {file_label}"),
        (SelectionTargetKind::Multiple, _, _) => format!("Discard Changes to {file_count} {file_label}"),
    }
}

/// Message and confirm label for reverting several entries at once, or `None`
/// when there is nothing to revert.
fn bulk_revert_prompt(tracked_count: usize, untracked_count: usize) -> Option<(String, &'static str)> {
    match (tracked_count, untracked_count) {
        (0, 0) => None,
        (tracked_count, 0) => Some((format!("Discard changes to {tracked_count} files?"), "Discard")),
        (0, untracked_count) => Some((format!("Do you want to delete {untracked_count} files?"), "Delete")),
        (tracked_count, untracked_count) => Some((
            format!("Discard changes to {tracked_count} files and delete {untracked_count} files?"),
            "Discard and Delete",
        )),
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn entry(path: &str) -> GitStatusEntry {
        GitStatusEntry {
            repo_path: RepoPath::new(path).unwrap(),
            status: FileStatus::Untracked,
            staging: StageStatus::Unstaged,
            diff_stat: None,
        }
    }

    /// Every row that shows, indented by its depth.
    fn describe(rows: &[(GitListEntry, bool)]) -> Vec<String> {
        rows.iter()
            .filter(|(_, is_visible)| *is_visible)
            .map(|(entry, _)| {
                let name = match entry {
                    GitListEntry::Directory(directory) => format!("{}/", directory.name),
                    entry => entry.status_entry().unwrap().display_name(),
                };
                format!("{}{name}", "  ".repeat(entry.depth()))
            })
            .collect()
    }

    #[test]
    fn test_files_are_indented_under_a_header() {
        for group_by in [GitPanelGroupBy::Changelist, GitPanelGroupBy::Status, GitPanelGroupBy::Staging] {
            assert_eq!(files_depth(group_by), 1);
        }
        assert_eq!(files_depth(GitPanelGroupBy::None), 0);

        let files = vec![entry("tool/python/a.py"), entry("b.txt")];
        let rows = |depth| {
            let mut seen = FxHashSet::default();
            TreeViewState::default().build_tree_entries(
                Section::Unversioned,
                depth,
                files.clone(),
                &Modules::new(),
                &mut seen,
            )
        };
        assert_eq!(describe(&rows(1)), ["  tool/python/", "    a.py", "  b.txt"]);
        assert_eq!(describe(&rows(0)), ["tool/python/", "  a.py", "b.txt"]);
    }

    fn paths(paths: &[&str]) -> Vec<RepoPath> {
        paths.iter().map(|path| RepoPath::new(path).unwrap()).collect()
    }

    #[test]
    fn test_module_rows_stand_for_the_files_under_them() {
        let modules = [("", "shop"), ("pay", "shop.pay"), ("pay/src/main", "shop.pay.main")];
        let modules = Modules::from(modules.map(|(folder, name)| (folder.to_string(), name.into())));
        let files = ["pay/src/main/java/A.java", "pay/build.gradle", "docs/a.md", "b.txt"].map(entry).to_vec();
        let section = Section::Changelist(1);
        let mut state = TreeViewState::default();
        let build = |state: &mut TreeViewState| {
            state.build_tree_entries(section, 1, files.clone(), &modules, &mut FxHashSet::default())
        };
        let rows = build(&mut state);
        assert_eq!(
            describe(&rows),
            [
                "  shop/",
                "    docs/",
                "      a.md",
                "    b.txt",
                "  shop.pay/",
                "    build.gradle",
                "  shop.pay.main/",
                "    java/",
                "      A.java",
            ]
        );
        let key = |path: &str| TreeKey { section, path: RepoPath::new(path).unwrap() };
        let ticked = |path: &str| -> Vec<String> {
            state.directory_descendants[&key(path)].iter().map(GitStatusEntry::display_name).collect()
        };
        // The root's folder holds every file, and `pay` those of `pay/src/main`: their rows don't.
        assert_eq!(ticked(""), ["a.md", "b.txt"]);
        assert_eq!(ticked("pay"), ["build.gradle"]);
        assert_eq!(ticked("pay/src/main"), ["A.java"]);
        // Every directory row counts and stands for exactly the files listed below it.
        for (ix, (row, _)) in rows.iter().enumerate() {
            let Some(directory) = row.directory_entry() else {
                continue;
            };
            let below = rows[ix + 1..].iter().take_while(|(entry, _)| entry.depth() > directory.depth);
            let below: Vec<GitStatusEntry> = below.filter_map(|(entry, _)| entry.status_entry().cloned()).collect();
            assert_eq!(state.directory_descendants[&directory.key], below);
            assert_eq!(directory.file_count, below.len());
        }

        // Collapsing one hides only its own rows, and it still stands for them.
        state.expanded_dirs.insert(key("pay"), false);
        let rows = build(&mut state);
        let shown = describe(&rows);
        assert!(!shown.contains(&"    build.gradle".to_string()) && shown.contains(&"      A.java".to_string()));
        assert_eq!(state.directory_descendants[&key("pay")].len(), 1);

        state.set_all_expanded(false);
        let shown = describe(&build(&mut state));
        assert!(!shown.iter().any(|row| row.contains(".java")), "{shown:?}");
        state.set_all_expanded(true);
        assert_eq!(describe(&build(&mut state)).len(), rows.len());

        // Nothing is above a module, though its folder is in another's.
        let entries: Vec<GitListEntry> = rows.into_iter().map(|(entry, _)| entry).collect();
        let above = |name: &str| {
            let is_named = |entry: &GitListEntry| {
                entry.directory_entry().is_some_and(|directory| directory.name == name)
                    || entry.status_entry().is_some_and(|status| status.display_name() == name)
            };
            ancestor_directories(&entries, entries.iter().position(is_named).unwrap())
        };
        assert_eq!(above("A.java"), [key("pay/src/main/java"), key("pay/src/main")]);
        assert_eq!(above("shop.pay.main"), []);
        assert_eq!(above("b.txt"), [key("")]);
    }

    #[test]
    fn test_ancestor_directories_stop_at_the_header() {
        let key = |section| TreeKey { section, path: RepoPath::new("a").unwrap() };
        let mut entries = Vec::new();
        for section in [Section::Changelist(1), Section::Unversioned] {
            entries.push(GitListEntry::Header(GitHeaderEntry { header: section }));
            let files = vec![entry("a/b.txt"), entry("c.txt")];
            let rows = TreeViewState::default().build_tree_entries(
                section,
                1,
                files,
                &Modules::new(),
                &mut FxHashSet::default(),
            );
            entries.extend(rows.into_iter().map(|(entry, _)| entry));
        }
        assert_eq!(entries.len(), 8);
        assert_eq!(ancestor_directories(&entries, 6), [key(Section::Unversioned)]);
        assert_eq!(ancestor_directories(&entries, 7), []);
        assert_eq!(ancestor_directories(&entries, 2), [key(Section::Changelist(1))]);
        assert_eq!(ancestor_directories(&entries, 99), []);
    }

    #[test]
    fn test_rows_folded_away_are_skipped() {
        let header = |section| GitListEntry::Header(GitHeaderEntry { header: section });
        let status = |path| GitListEntry::Status(entry(path));
        let entries = [
            header(Section::Changelist(1)),
            status("a.md"),
            header(Section::Changelist(2)),
            status("b.md"),
            header(Section::Unversioned),
            status("c.md"),
        ];
        assert!(entries[0].is_foldable() && !entries[1].is_foldable());
        assert_eq!(
            sections(&entries).collect::<Vec<_>>(),
            [Section::Changelist(1), Section::Changelist(2), Section::Unversioned]
        );
        // The second changelist is folded.
        let visible = [0, 1, 2, 4, 5];
        assert_eq!(selectable_entries(&entries, &visible).collect::<Vec<_>>(), [1, 5]);
        assert_eq!(next_entry(&entries, &visible, 1), Some(5));
        assert_eq!(previous_entry(&entries, &visible, 5), Some(1));
        assert_eq!((next_entry(&entries, &visible, 5), previous_entry(&entries, &visible, 1)), (None, None));
        // From a row in it.
        assert_eq!((next_entry(&entries, &visible, 3), previous_entry(&entries, &visible, 3)), (Some(5), Some(1)));
        assert_eq!(next_entry(&entries, &[0, 2, 4], 1), None);
    }

    #[test]
    fn test_ignorable_paths() {
        let all = paths(&["a.md", "pay/new.md", "pay/src/main/A.java"]);
        let path = |path: &str| RepoPath::new(path).unwrap();
        let ignored = |folder: &str, shown: &[&str]| ignorable_paths(&path(folder), &paths(shown), &all);
        assert_eq!(ignored("pay/src/main", &["pay/src/main/A.java"]), [(path("pay/src/main"), true)]);
        // The folder has another module's new file in it.
        assert_eq!(ignored("pay", &["pay/new.md"]), [(path("pay/new.md"), false)]);
        // Never the whole repository.
        assert_eq!(ignorable_paths(&path(""), &all, &all).len(), 3);
        assert_eq!(ignored("", &["a.md"]), [(path("a.md"), false)]);
    }

    #[test]
    fn test_view_mode_of_a_grouping() {
        let collapsed = FxHashMap::from_iter([(
            TreeKey { section: Section::Unversioned, path: RepoPath::new("a").unwrap() },
            false,
        )]);
        for grouping in [FileGrouping::Module, FileGrouping::Directory] {
            let mode = GitPanelViewMode::new(grouping, collapsed.clone());
            assert_eq!(mode.tree_state().unwrap().expanded_dirs, collapsed);
        }
        assert!(GitPanelViewMode::new(FileGrouping::Flat, collapsed).tree_state().is_none());
    }

    #[test]
    fn test_restore_title() {
        assert_eq!(restore_title(SelectionTargetKind::Directory, true, false, 3), "Delete Folder");
        assert_eq!(restore_title(SelectionTargetKind::Directory, false, false, 3), "Discard Changes");
        assert_eq!(restore_title(SelectionTargetKind::File, true, false, 1), "Delete File");
        assert_eq!(restore_title(SelectionTargetKind::File, false, true, 1), "Restore File");
        assert_eq!(restore_title(SelectionTargetKind::File, false, false, 1), "Discard Changes");
        assert_eq!(restore_title(SelectionTargetKind::Multiple, true, false, 2), "Delete 2 Files");
        assert_eq!(restore_title(SelectionTargetKind::Multiple, true, false, 1), "Delete 1 File");
        assert_eq!(restore_title(SelectionTargetKind::Multiple, false, true, 2), "Restore 2 Files");
        assert_eq!(restore_title(SelectionTargetKind::Multiple, false, false, 2), "Discard Changes to 2 Files");
    }

    #[test]
    fn test_bulk_revert_prompt() {
        assert_eq!(bulk_revert_prompt(0, 0), None);
        assert_eq!(bulk_revert_prompt(2, 0), Some(("Discard changes to 2 files?".into(), "Discard")));
        assert_eq!(bulk_revert_prompt(0, 3), Some(("Do you want to delete 3 files?".into(), "Delete")));
        assert_eq!(
            bulk_revert_prompt(2, 3),
            Some(("Discard changes to 2 files and delete 3 files?".into(), "Discard and Delete"))
        );
    }
}
