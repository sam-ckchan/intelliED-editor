//! IntelliJ's "Conflicts" window: the files a pull, rebase, merge or stash left in conflict, each
//! settled by taking one side or in the merge editor (`merge_view`).

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Result;
use file_icons::FileIcons;
use git::repository::RebaseAction;
use git::repository::RepoPath;
use gpui::App;
use gpui::AppContext as _;
use gpui::AsyncWindowContext;
use gpui::ClickEvent;
use gpui::Context;
use gpui::DismissEvent;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::Render;
use gpui::Subscription;
use gpui::WeakEntity;
use gpui::Window;
use project::git_store::Repository;
use project::git_store::RepositoryEvent;
use ui::ListItem;
use ui::prelude::*;
use workspace::ModalView;
use workspace::Workspace;

use crate::commit_actions::run_git;
use crate::git_panel::GitPanel;
use crate::git_panel::show_error_toast;
use crate::merge_model::Side;
use crate::merge_view::MergeView;

/// What git stopped in the middle of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    /// Replaying the commits of `branch`.
    Rebase {
        branch: Option<String>,
    },
    Merge,
    CherryPick,
    Revert,
    /// No operation: applied stashed changes, such as a pull's autostash, conflict with the branch.
    Stash,
}

impl Operation {
    /// Reads the state git keeps in a worktree's git directory.
    pub fn read(git_dir: &Path) -> Self {
        for dir in ["rebase-merge", "rebase-apply"] {
            let dir = git_dir.join(dir);
            if dir.is_dir() {
                let branch = std::fs::read_to_string(dir.join("head-name")).ok();
                let branch = branch.and_then(|name| Some(name.trim().strip_prefix("refs/heads/")?.to_string()));
                return Self::Rebase { branch };
            }
        }
        [("MERGE_HEAD", Self::Merge), ("CHERRY_PICK_HEAD", Self::CherryPick), ("REVERT_HEAD", Self::Revert)]
            .into_iter()
            .find(|(head, _)| git_dir.join(head).exists())
            .map_or(Self::Stash, |(_, operation)| operation)
    }

    fn title(&self) -> String {
        match self {
            Self::Rebase { branch: Some(branch) } => format!("Rebasing {branch}"),
            Self::Rebase { branch: None } => "Rebasing".to_string(),
            Self::Merge => "Merging".to_string(),
            Self::CherryPick => "Cherry-picking".to_string(),
            Self::Revert => "Reverting".to_string(),
            Self::Stash => "Restoring uncommitted changes".to_string(),
        }
    }

    /// The index stage (`git ls-files -u`) that holds `side`. A rebase replays your commits onto
    /// the others', so git's "ours" (2) is theirs; so it is for changes coming out of the stash.
    pub const fn stage(&self, side: Side) -> usize {
        match (self, side) {
            (Self::Rebase { .. } | Self::Stash, Side::Yours) => 3,
            (Self::Rebase { .. } | Self::Stash, Side::Theirs) => 2,
            (_, Side::Yours) => 2,
            (_, Side::Theirs) => 3,
        }
    }

    /// The commit a side comes from; uncommitted changes have none.
    pub const fn revision(&self, side: Side) -> Option<&'static str> {
        match (self, side) {
            (Self::Rebase { .. }, Side::Yours) => Some("REBASE_HEAD"),
            (Self::Stash, Side::Yours) => None,
            (Self::Rebase { .. } | Self::Stash, Side::Theirs) => Some("HEAD"),
            (_, Side::Yours) => Some("HEAD"),
            (Self::Merge, Side::Theirs) => Some("MERGE_HEAD"),
            (Self::CherryPick, Side::Theirs) => Some("CHERRY_PICK_HEAD"),
            (Self::Revert, Side::Theirs) => Some("REVERT_HEAD"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConflictFile {
    pub path: RepoPath,
    /// Whether the index has the base (1), ours (2) and theirs (3): a side that deleted the file has none.
    stages: [bool; 3],
}

impl ConflictFile {
    fn has_stage(&self, stage: usize) -> bool {
        self.stages.get(stage - 1).copied().unwrap_or(false)
    }

    /// The side that deleted the file, whose other side changed it.
    fn deleted_by(&self, operation: &Operation) -> Option<Side> {
        [Side::Yours, Side::Theirs].into_iter().find(|side| !self.has_stage(operation.stage(*side)))
    }
}

/// Parses `git ls-files -u -z`: `<mode> <object> <stage>\t<path>` per stage of each file.
fn parse_unmerged(output: &str) -> Vec<ConflictFile> {
    let mut files: Vec<ConflictFile> = Vec::new();
    for entry in output.split('\0') {
        let Some((details, path)) = entry.split_once('\t') else {
            continue;
        };
        let (Some(stage), Ok(path)) =
            (details.rsplit(' ').next().and_then(|stage| stage.parse::<usize>().ok()), RepoPath::new(path))
        else {
            continue;
        };
        if files.last().is_none_or(|file| file.path != path) {
            files.push(ConflictFile { path, stages: [false; 3] });
        }
        if let Some(present) = files.last_mut().and_then(|file| file.stages.get_mut(stage.wrapping_sub(1))) {
            *present = true;
        }
    }
    files
}

async fn load_conflicts(repo: &Entity<Repository>, cx: &mut AsyncWindowContext) -> Result<Vec<ConflictFile>> {
    let args = ["ls-files", "--unmerged", "-z"].map(str::to_owned).to_vec();
    Ok(parse_unmerged(&run_git(repo, None, args, Vec::new(), cx).await?))
}

/// After a git command: opens the Conflicts window if it left files in conflict. Returns whether it did.
pub(crate) async fn show_conflicts(
    repo: &Entity<Repository>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> bool {
    let files = match load_conflicts(repo, cx).await {
        Ok(files) if !files.is_empty() => files,
        _ => return false,
    };
    open(repo, workspace, files, cx).await.is_ok()
}

/// Opens the Conflicts window even with every conflict resolved, to go on from there.
pub(crate) async fn show_remaining(
    repo: &Entity<Repository>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let files = load_conflicts(repo, cx).await?;
    open(repo, workspace, files, cx).await
}

async fn open(
    repo: &Entity<Repository>,
    workspace: &WeakEntity<Workspace>,
    files: Vec<ConflictFile>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let operation = read_operation(repo, cx).await;
    workspace.update_in(cx, |workspace, window, cx| {
        if workspace.active_modal::<ConflictsModal>(cx).is_some() {
            return;
        }
        let (repo, handle) = (repo.clone(), cx.weak_entity());
        workspace
            .toggle_modal(window, cx, |window, cx| ConflictsModal::new(repo, handle, operation, files, window, cx));
    })
}

pub(crate) async fn read_operation(repo: &Entity<Repository>, cx: &AsyncWindowContext) -> Operation {
    let git_dir = repo.read_with(cx, |repo, _| repo.repository_dir_abs_path.clone());
    cx.background_spawn(async move { Operation::read(&git_dir) }).await
}

/// The git commands that take `side` for `files`. A side that deleted the file deletes it.
fn accept_commands(files: &[ConflictFile], operation: &Operation, side: Side) -> Vec<Vec<String>> {
    let stage = operation.stage(side);
    let command = |args: &[&str], present: bool| {
        let paths: Vec<_> = files.iter().filter(|file| file.has_stage(stage) == present).collect();
        (!paths.is_empty()).then(|| {
            let args = ["--literal-pathspecs"].iter().chain(args).chain(&["--"]).map(|arg| arg.to_string());
            args.chain(paths.into_iter().map(|file| file.path.as_unix_str().to_string())).collect::<Vec<_>>()
        })
    };
    let checkout = if stage == 2 { "--ours" } else { "--theirs" };
    [command(&["checkout", checkout], true), command(&["add"], true), command(&["rm", "--quiet", "--force"], false)]
        .into_iter()
        .flatten()
        .collect()
}

pub(crate) struct ConflictsModal {
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    operation: Operation,
    files: Vec<ConflictFile>,
    selected: BTreeSet<usize>,
    /// Where a shift-click extends the selection from.
    anchor: usize,
    busy: bool,
    _repository_changed: Subscription,
}

impl ConflictsModal {
    fn new(
        repo: Entity<Repository>,
        workspace: WeakEntity<Workspace>,
        operation: Operation,
        files: Vec<ConflictFile>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let repository_changed = cx.subscribe_in(&repo, window, |this, _, event, window, cx| {
            if matches!(event, RepositoryEvent::StatusesChanged | RepositoryEvent::HeadChanged) && !this.busy {
                this.reload(window, cx);
            }
        });
        Self {
            repo,
            workspace,
            focus_handle: cx.focus_handle(),
            operation,
            files,
            selected: BTreeSet::from([0]),
            anchor: 0,
            busy: false,
            _repository_changed: repository_changed,
        }
    }

    fn reload(&self, window: &Window, cx: &Context<Self>) {
        let repo = self.repo.clone();
        cx.spawn_in(window, async move |this, cx| {
            let files = load_conflicts(&repo, cx).await?;
            let operation = read_operation(&repo, cx).await;
            this.update(cx, |this, cx| this.set_files(files, operation, cx))
        })
        .detach_and_log_err(cx);
    }

    fn set_files(&mut self, files: Vec<ConflictFile>, operation: Operation, cx: &mut Context<Self>) {
        self.operation = operation;
        if self.files != files {
            // The row after the resolved ones is next.
            let first = self.selected.first().copied().unwrap_or(0).min(files.len().saturating_sub(1));
            self.selected = BTreeSet::from([first]);
            self.anchor = first;
            self.files = files;
        }
        cx.notify();
    }

    fn selected_files(&self) -> Vec<ConflictFile> {
        self.selected.iter().filter_map(|ix| self.files.get(*ix).cloned()).collect()
    }

    fn select(&mut self, ix: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        let modifiers = event.modifiers();
        self.selected = clicked_selection(&self.selected, self.anchor, ix, modifiers.platform, modifiers.shift);
        if !modifiers.shift {
            self.anchor = ix;
        }
        cx.notify();
    }

    fn move_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let current = self.selected.first().copied().unwrap_or(0);
        let next = if down { current + 1 } else { current.saturating_sub(1) };
        self.anchor = next.min(self.files.len().saturating_sub(1));
        self.selected = BTreeSet::from([self.anchor]);
        cx.notify();
    }

    fn accept(&mut self, side: Side, window: &Window, cx: &mut Context<Self>) {
        let commands = accept_commands(&self.selected_files(), &self.operation, side);
        if self.busy || commands.is_empty() {
            return;
        }
        self.busy = true;
        cx.notify();
        let (repo, workspace) = (self.repo.clone(), self.workspace.clone());
        cx.spawn_in(window, async move |this, cx| {
            for args in commands {
                if let Err(error) = run_git(&repo, "resolve conflicts", args, Vec::new(), cx).await {
                    if let Some(workspace) = workspace.upgrade() {
                        cx.update(|_, cx| show_error_toast(workspace, "resolve conflicts", error, cx))?;
                    }
                    break;
                }
            }
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.reload(window, cx);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    /// The one selected file, if both sides still have it.
    fn mergeable(&self) -> Option<&ConflictFile> {
        let file = self.files.get(*self.selected.first()?)?;
        (self.selected.len() == 1 && file.deleted_by(&self.operation).is_none()).then_some(file)
    }

    fn merge(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(file) = self.mergeable() else {
            return;
        };
        MergeView::open(
            self.repo.clone(),
            file.path.clone(),
            self.operation.clone(),
            self.workspace.clone(),
            window,
            cx,
        );
        cx.emit(DismissEvent);
    }

    fn rebase(&self, action: RebaseAction, window: &Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
        let workspace = self.workspace.clone();
        // The panel's action may open this window again.
        window.defer(cx, move |window, cx| {
            let Some(panel) = workspace.upgrade().and_then(|workspace| workspace.read(cx).panel::<GitPanel>(cx)) else {
                return;
            };
            panel.update(cx, |panel, cx| panel.rebase(action, window, cx));
        });
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if !self.files.is_empty() {
            self.merge(window, cx);
        } else if matches!(self.operation, Operation::Rebase { .. }) {
            self.rebase(RebaseAction::Continue, window, cx);
        } else {
            cx.emit(DismissEvent);
        }
    }

    fn render_file(&self, ix: usize, file: &ConflictFile, cx: &Context<Self>) -> impl IntoElement + use<> {
        let path = file.path.as_std_path();
        let name = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let dir = path.parent().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default();
        let icon = FileIcons::get_icon_for_file(&self.repo.read(cx).repo_path_to_abs_path(&file.path), None, cx)
            .map(Icon::from_path)
            .unwrap_or_else(|| Icon::new(IconName::File));
        let note = file.deleted_by(&self.operation).map(|side| match side {
            Side::Yours => "Deleted by you",
            Side::Theirs => "Deleted by them",
        });
        ListItem::new(("conflict-file", ix))
            .toggle_state(self.selected.contains(&ix))
            .start_slot(icon.size(IconSize::Small))
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(Label::new(name).color(Color::Conflict))
                    .child(Label::new(dir).size(LabelSize::Small).color(Color::Muted).truncate()),
            )
            .end_slot::<Label>(note.map(|note| Label::new(note).size(LabelSize::Small).color(Color::Muted)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select(ix, event, cx);
                if event.click_count() == 2 {
                    this.merge(window, cx);
                }
            }))
    }
}

/// The selection after a click on row `ix`: that row, toggled with cmd, or up to `anchor` with shift.
fn clicked_selection(selected: &BTreeSet<usize>, anchor: usize, ix: usize, cmd: bool, shift: bool) -> BTreeSet<usize> {
    if shift {
        return (anchor.min(ix)..=anchor.max(ix)).collect();
    }
    let mut selection = if cmd { selected.clone() } else { BTreeSet::new() };
    // The last selected row stays selected.
    if !selection.insert(ix) && selection.len() > 1 {
        selection.remove(&ix);
    }
    selection
}

impl EventEmitter<DismissEvent> for ConflictsModal {}
impl ModalView for ConflictsModal {}
impl Focusable for ConflictsModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ConflictsModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.files.len();
        let status = match count {
            0 => "All conflicts resolved".to_string(),
            1 => "1 file with conflicts".to_string(),
            count => format!("{count} files with conflicts"),
        };
        let rebasing = matches!(self.operation, Operation::Rebase { .. });
        let accept_disabled = self.busy || count == 0;
        v_flex()
            .key_context("GitConflicts")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| this.move_selection(true, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrevious, _, cx| this.move_selection(false, cx)))
            .elevation_2(cx)
            .w(rems(46.))
            .p_3()
            .gap_2()
            .child(Headline::new("Conflicts").size(HeadlineSize::XSmall))
            .child(
                h_flex()
                    .justify_between()
                    .child(Label::new(self.operation.title()).color(Color::Muted))
                    .child(Label::new(status).color(if count == 0 { Color::Success } else { Color::Muted })),
            )
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(
                        v_flex()
                            .id("conflict-files")
                            .flex_1()
                            .min_w_0()
                            .h(rems(18.))
                            .p_1()
                            .overflow_y_scroll()
                            .border_1()
                            .border_color(cx.theme().colors().border)
                            .bg(cx.theme().colors().editor_background)
                            .children(self.files.iter().enumerate().map(|(ix, file)| self.render_file(ix, file, cx))),
                    )
                    .child(
                        v_flex()
                            .w(rems(8.))
                            .gap_1p5()
                            .child(
                                Button::new("conflicts-accept-yours", "Accept Yours")
                                    .full_width()
                                    .style(ButtonStyle::Filled)
                                    .disabled(accept_disabled)
                                    .on_click(cx.listener(|this, _, window, cx| this.accept(Side::Yours, window, cx))),
                            )
                            .child(
                                Button::new("conflicts-accept-theirs", "Accept Theirs")
                                    .full_width()
                                    .style(ButtonStyle::Filled)
                                    .disabled(accept_disabled)
                                    .on_click(cx.listener(|this, _, window, cx| this.accept(Side::Theirs, window, cx))),
                            )
                            .child(
                                Button::new("conflicts-merge", "Merge…")
                                    .full_width()
                                    .style(ButtonStyle::Filled)
                                    .disabled(self.busy || self.mergeable().is_none())
                                    .on_click(cx.listener(|this, _, window, cx| this.merge(window, cx))),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(div().when(rebasing, |this| {
                        this.child(
                            Button::new("conflicts-abort", "Abort Rebase").disabled(self.busy).on_click(
                                cx.listener(|this, _, window, cx| this.rebase(RebaseAction::Abort, window, cx)),
                            ),
                        )
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("conflicts-close", "Close")
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                            )
                            .when(rebasing, |this| {
                                this.child(
                                    Button::new("conflicts-continue", "Continue Rebase")
                                        .style(ButtonStyle::Filled)
                                        .disabled(self.busy || count > 0)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.rebase(RebaseAction::Continue, window, cx)
                                        })),
                                )
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rebase() -> Operation {
        Operation::Rebase { branch: Some("main".into()) }
    }

    #[test]
    fn test_parse_unmerged() {
        let output = "100644 aaa 1\tsrc/a b.rs\x00100644 bbb 2\tsrc/a b.rs\x00100644 ccc 3\tsrc/a b.rs\x00100644 ddd \
                      1\tgone.rs\x00100644 eee 3\tgone.rs\0";
        let files = parse_unmerged(output);
        assert_eq!(files.len(), 2);
        assert_eq!((files[0].path.as_unix_str(), files[0].stages), ("src/a b.rs", [true; 3]));
        assert_eq!((files[1].path.as_unix_str(), files[1].stages), ("gone.rs", [true, false, true]));
        // Git's "ours" is gone: theirs in a rebase, yours in a merge.
        assert_eq!(files[1].deleted_by(&rebase()), Some(Side::Theirs));
        assert_eq!(files[1].deleted_by(&Operation::Merge), Some(Side::Yours));
        assert_eq!(files[0].deleted_by(&rebase()), None);
        assert!(!files[0].has_stage(4));
        assert!(parse_unmerged("").is_empty());
    }

    #[test]
    fn test_accept_commands() {
        let files = parse_unmerged("1 a 2\ta.rs\x001 b 3\ta.rs\x001 c 2\tb.rs\0");
        assert_eq!(
            accept_commands(&files, &rebase(), Side::Yours),
            [
                vec!["--literal-pathspecs", "checkout", "--theirs", "--", "a.rs"],
                vec!["--literal-pathspecs", "add", "--", "a.rs"],
                vec!["--literal-pathspecs", "rm", "--quiet", "--force", "--", "b.rs"],
            ]
        );
        assert_eq!(
            accept_commands(&files, &Operation::Merge, Side::Yours),
            [
                vec!["--literal-pathspecs", "checkout", "--ours", "--", "a.rs", "b.rs"],
                vec!["--literal-pathspecs", "add", "--", "a.rs", "b.rs"],
            ]
        );
        assert!(accept_commands(&[], &rebase(), Side::Yours).is_empty());
    }

    #[test]
    fn test_read_operation() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Operation::read(dir.path()), Operation::Stash);
        std::fs::write(dir.path().join("CHERRY_PICK_HEAD"), "").unwrap();
        assert_eq!(Operation::read(dir.path()), Operation::CherryPick);
        // A rebase may set CHERRY_PICK_HEAD too.
        std::fs::create_dir(dir.path().join("rebase-merge")).unwrap();
        assert_eq!(Operation::read(dir.path()), Operation::Rebase { branch: None });
        std::fs::write(dir.path().join("rebase-merge/head-name"), "refs/heads/feature/a\n").unwrap();
        let operation = Operation::read(dir.path());
        assert_eq!(operation, Operation::Rebase { branch: Some("feature/a".into()) });
        assert_eq!(operation.title(), "Rebasing feature/a");
    }

    #[test]
    fn test_sides_of_an_operation() {
        assert_eq!((rebase().stage(Side::Yours), rebase().stage(Side::Theirs)), (3, 2));
        assert_eq!((Operation::Merge.stage(Side::Yours), Operation::Merge.stage(Side::Theirs)), (2, 3));
        assert_eq!(rebase().revision(Side::Yours), Some("REBASE_HEAD"));
        assert_eq!(rebase().revision(Side::Theirs), Some("HEAD"));
        assert_eq!(Operation::Stash.revision(Side::Yours), None);
        assert_eq!(Operation::Merge.revision(Side::Theirs), Some("MERGE_HEAD"));
    }

    #[test]
    fn test_clicked_selection() {
        let selected = BTreeSet::from([1]);
        assert_eq!(clicked_selection(&selected, 1, 3, false, false), BTreeSet::from([3]));
        assert_eq!(clicked_selection(&selected, 1, 3, true, false), BTreeSet::from([1, 3]));
        assert_eq!(clicked_selection(&BTreeSet::from([1, 3]), 1, 3, true, false), BTreeSet::from([1]));
        assert_eq!(clicked_selection(&selected, 1, 1, true, false), BTreeSet::from([1]));
        assert_eq!(clicked_selection(&selected, 3, 1, false, true), BTreeSet::from([1, 2, 3]));
    }
}
