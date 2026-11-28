use gpui::Action;
use gpui::Entity;
use gpui::FocusHandle;
use gpui::SharedString;
use gpui::Window;
use gpui::actions;
use ui::ContextMenu;
use ui::prelude::App;
use ui::prelude::FluentBuilder;
use ui::prelude::Rems;
use ui::prelude::rems;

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
        /// Edits the selected commit's message.
        EditCommitMessage,
        /// Removes the selected commit from the current branch.
        DropCommit,
        /// Creates a branch at the selected commit and checks it out.
        NewBranch,
        /// Creates a tag at the selected commit.
        NewTag,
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
    pub(crate) has_child: bool,
    /// Commits can't be picked, reset to or rewritten while a rebase is stopped.
    pub(crate) rebase_in_progress: bool,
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
            .action_disabled_when(busy, "Edit Commit Message…", EditCommitMessage.boxed_clone())
            .action_disabled_when(busy, "Drop Commit", DropCommit.boxed_clone())
            .separator()
            .action_disabled_when(busy, "New Branch…", NewBranch.boxed_clone())
            .action("New Tag…", NewTag.boxed_clone())
            .separator()
            .action_disabled_when(!commit.has_child, "Go to Child Commit", GoToChildCommit.boxed_clone())
            .action_disabled_when(!commit.has_parent, "Go to Parent Commit", GoToParentCommit.boxed_clone())
    })
}
