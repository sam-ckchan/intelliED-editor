use git_ui_core::copy_name::copy_branch_name_entry;
use gpui::Action;
use gpui::Entity;
use gpui::FocusHandle;
use gpui::SharedString;
use gpui::WeakEntity;
use gpui::Window;
use gpui::actions;
use project::git_store::Repository;
use ui::ContextMenu;
use ui::prelude::App;
use ui::prelude::FluentBuilder;
use ui::prelude::Rems;
use ui::prelude::rems;
use util::ResultExt as _;
use workspace::Workspace;

use crate::branch_worktree::open_in_new_worktree;
use crate::commit_actions;
use crate::commit_actions::BranchRef;
use crate::git_panel::GitPanel;

actions!(
    git_graph,
    [
        /// Copies the SHA of the selected commit to the clipboard.
        CopyCommitSha,
        /// Copies a tag from the selected commit to the clipboard.
        CopyCommitTag,
        /// Opens the commit view for the selected commit.
        OpenCommitView,
        /// Saves the selected commit as a patch file.
        CreatePatch,
        /// Cherry-picks the selected commit onto the current branch.
        CherryPick,
        /// Checks out the selected commit (detached HEAD).
        CheckoutRevision,
        /// Diffs the selected commit against the working tree.
        CompareWithLocal,
        /// Resets the current branch to the selected commit.
        ResetCurrentBranchToHere,
        /// Reverts the selected commit with a new commit.
        RevertCommit,
        /// Undoes the last commit, keeping its changes staged.
        UndoCommit,
        /// Removes the selected commit from the current branch.
        DropCommit,
        /// Pushes the selected commit and the unpushed ones before it, after asking.
        PushUpToHere,
        /// Creates a branch at the selected commit and checks it out.
        NewBranch,
        /// Creates a tag at the selected commit.
        NewTag,
        /// Limits the log to the commits of the selected commit's author.
        FilterByUser,
        /// Selects a child of the selected commit.
        GoToChildCommit,
        /// Selects the first parent of the selected commit.
        GoToParentCommit,
    ]
);

const COMMIT_TAG_LIST_WIDTH_IN_REMS: Rems = rems(10.);

/// What the menu needs to know about the right-clicked commit; its entries act on
/// the selected commit, which the right-click selects.
pub(crate) struct CommitContextMenuData {
    pub(crate) tag_names: Vec<SharedString>,
    pub(crate) is_head: bool,
    pub(crate) has_parent: bool,
    /// The log can show a commit below it: it may leave out the parents.
    pub(crate) has_parent_in_log: bool,
    pub(crate) has_child: bool,
    /// It is on the current branch but not on its remote branch.
    pub(crate) is_unpushed: bool,
    /// Commits can't be picked, reset to or rewritten while a rebase is stopped.
    pub(crate) rebase_in_progress: bool,
    /// The branches pointing at the commit, each with its own submenu.
    pub(crate) branches: Vec<BranchRef>,
    /// The checked-out branch; `None` when HEAD is detached.
    pub(crate) current_branch: Option<String>,
    pub(crate) repository: Entity<Repository>,
    pub(crate) workspace: WeakEntity<Workspace>,
}

/// IntelliJ's Git log commit menu.
pub(crate) fn commit_context_menu(
    commit: CommitContextMenuData,
    focus_handle: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ContextMenu> {
    let busy = commit.rebase_in_progress;
    ContextMenu::build(window, cx, move |menu, _, _| {
        menu.context(focus_handle)
            .action("Copy Revision Number", CopyCommitSha.boxed_clone())
            .map(|menu| {
                let tag_names = commit.tag_names.clone();
                match tag_names.as_slice() {
                    [] => menu,
                    [tag_name] => menu.action(format!("Copy Tag: {tag_name}"), CopyCommitTag.boxed_clone()),
                    _ => menu.submenu("Copy Tag", move |menu, _window, _cx| {
                        let mut menu = menu.fixed_width(COMMIT_TAG_LIST_WIDTH_IN_REMS.into());
                        for tag_name in tag_names.clone() {
                            let tag_name_to_copy = tag_name.clone();
                            menu = menu.entry(tag_name, None, move |_window, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(tag_name_to_copy.to_string()));
                            });
                        }
                        menu
                    }),
                }
            })
            .action("Create Patch…", CreatePatch.boxed_clone())
            .action_disabled_when(busy, "Cherry-Pick", CherryPick.boxed_clone())
            .separator()
            .action_disabled_when(busy, "Checkout Revision", CheckoutRevision.boxed_clone())
            .action("Compare with Local", CompareWithLocal.boxed_clone())
            .separator()
            .action_disabled_when(busy, "Reset Current Branch to Here…", ResetCurrentBranchToHere.boxed_clone())
            .action_disabled_when(busy, "Revert Commit", RevertCommit.boxed_clone())
            .action_disabled_when(
                busy || !commit.is_head || !commit.has_parent,
                "Undo Commit",
                UndoCommit.boxed_clone(),
            )
            .separator()
            .action_disabled_when(busy, "Drop Commit", DropCommit.boxed_clone())
            .action_disabled_when(
                busy || !commit.is_unpushed || commit.current_branch.is_none(),
                "Push All up to Here…",
                PushUpToHere.boxed_clone(),
            )
            .separator()
            .map(|mut menu| {
                for branch in &commit.branches {
                    let (branch, current) = (branch.clone(), commit.current_branch.clone());
                    let (repository, workspace) = (commit.repository.clone(), commit.workspace.clone());
                    menu = menu.submenu(format!("Branch '{}'", branch.name), move |menu, _, _| {
                        branch_menu(menu, branch.clone(), current.clone(), busy, repository.clone(), workspace.clone())
                    });
                }
                menu
            })
            .action_disabled_when(busy, "New Branch…", NewBranch.boxed_clone())
            .action("New Tag…", NewTag.boxed_clone())
            .separator()
            .action("Filter by This User", FilterByUser.boxed_clone())
            .action_disabled_when(!commit.has_child, "Go to Child Commit", GoToChildCommit.boxed_clone())
            .action_disabled_when(!commit.has_parent_in_log, "Go to Parent Commit", GoToParentCommit.boxed_clone())
    })
}

type MenuHandler = Box<dyn Fn(&mut Window, &mut App)>;

/// IntelliJ's "Branch 'name'" submenu for a branch pointing at the commit.
pub(crate) fn branch_menu(
    menu: ContextMenu,
    branch: BranchRef,
    current: Option<String>,
    busy: bool,
    repository: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
) -> ContextMenu {
    let name = branch.name.clone();
    // Entries that change HEAD or the current branch; none of them applies to the current branch itself.
    let other_current = current.filter(|_| !branch.is_current);
    let on = |f: fn(&BranchRef, Entity<Repository>, WeakEntity<Workspace>, &Window, &App)| {
        let (branch, repository, workspace) = (branch.clone(), repository.clone(), workspace.clone());
        move |window: &mut Window, cx: &mut App| f(&branch, repository.clone(), workspace.clone(), window, cx)
    };
    let in_workspace =
        |f: fn(&BranchRef, Entity<Repository>, &mut Workspace, &mut Window, &mut gpui::Context<Workspace>)| {
            let (branch, repository, workspace) = (branch.clone(), repository.clone(), workspace.clone());
            move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| f(&branch, repository.clone(), workspace, window, cx)).log_err();
            }
        };
    let entry = |menu: ContextMenu, label: String, disabled: bool, handler: MenuHandler| {
        menu.item(ui::ContextMenuEntry::new(label).disabled(disabled).handler(handler))
    };

    let mut menu = menu;
    if !branch.is_current {
        menu = entry(menu, "Checkout".into(), busy, Box::new(on(commit_actions::checkout_branch)));
        menu = entry(menu, "Open in New Worktree".into(), false, Box::new(on(open_in_new_worktree)));
    }
    menu = entry(
        menu,
        format!("New Branch from '{name}'…"),
        busy,
        Box::new(in_workspace(|branch, repository, workspace, window, cx| {
            commit_actions::new_branch_from(
                branch.name.clone(),
                format!("'{}'", branch.name),
                repository,
                workspace,
                window,
                cx,
            )
        })),
    );
    if let Some(current) = other_current.clone().filter(|_| !branch.is_remote()) {
        let (branch, repository, workspace) = (branch.clone(), repository.clone(), workspace.clone());
        let label = format!("Checkout and Rebase onto '{current}'");
        menu = entry(
            menu,
            label,
            busy,
            Box::new(move |window, cx| {
                commit_actions::checkout_and_rebase(
                    &branch,
                    &current,
                    repository.clone(),
                    workspace.clone(),
                    window,
                    cx,
                )
            }),
        );
    }
    menu = menu.separator();
    menu = entry(
        menu,
        "Show Diff with Working Tree".into(),
        false,
        Box::new(in_workspace(commit_actions::diff_branch_with_working_tree)),
    );
    if let Some(current) = &other_current {
        menu = menu.separator();
        menu = entry(
            menu,
            format!("Rebase '{current}' onto '{name}'"),
            busy,
            Box::new(on(commit_actions::rebase_current_onto)),
        );
        menu = entry(
            menu,
            format!("Merge '{name}' into '{current}'"),
            busy,
            Box::new(on(commit_actions::merge_into_current)),
        );
        if branch.is_remote() {
            menu = menu.separator();
            menu = entry(
                menu,
                format!("Pull into '{current}' Using Rebase"),
                busy,
                Box::new(on(|branch, repository, workspace, window, cx| {
                    commit_actions::pull_into_current(branch, true, repository, workspace, window, cx)
                })),
            );
            menu = entry(
                menu,
                format!("Pull into '{current}' Using Merge"),
                busy,
                Box::new(on(|branch, repository, workspace, window, cx| {
                    commit_actions::pull_into_current(branch, false, repository, workspace, window, cx)
                })),
            );
        }
    }
    if !branch.is_remote() {
        menu = menu.separator();
        if !branch.is_current {
            menu = entry(
                menu,
                "Update".into(),
                busy,
                Box::new(in_workspace(|branch, repository, workspace, window, cx| {
                    if let Some(panel) = workspace.panel::<GitPanel>(cx) {
                        let ref_name = format!("refs/heads/{}", branch.name);
                        panel.update(cx, |panel, cx| panel.update_branch(repository, &ref_name, window, cx));
                    }
                })),
            );
        }
        menu = entry(menu, "Rename…".into(), false, Box::new(in_workspace(commit_actions::rename_branch)));
        if !branch.is_current {
            menu = entry(menu, "Delete".into(), busy, Box::new(on(commit_actions::delete_branch)));
        }
    }
    copy_branch_name_entry(menu.separator(), branch.name.into(), workspace)
}
