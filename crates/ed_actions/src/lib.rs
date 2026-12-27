use std::path::PathBuf;
use std::sync::Arc;

use gpui::Action;
use gpui::actions;
use serde::Deserialize;
use serde::Serialize;

// If the ed binary doesn't use anything in this crate, it will be optimized away
// and the actions won't initialize. So we just provide an empty initialization function
// to be called from main.
//
// These may provide relevant context:
// https://github.com/rust-lang/rust/issues/47384
// https://github.com/mmastrac/rust-ctor/issues/280
pub const fn init() {}

/// Opens a URL in the system's default web browser.
#[derive(Clone, PartialEq, Deserialize, Action)]
#[action(namespace = intellied)]
#[serde(deny_unknown_fields)]
pub struct OpenBrowser {
    pub url: Arc<str>,
}

actions!(
    intellied,
    [
        /// Quits the application.
        Quit,
        /// Shows information about ed.
        About,
    ]
);

actions!(
    intellied,
    [
        /// Decreases the font size in the editor buffer.
        DecreaseBufferFontSize,
        /// Increases the font size in the editor buffer.
        IncreaseBufferFontSize,
        /// Resets the buffer font size to the default value.
        ResetBufferFontSize,
        /// Decreases the font size of the user interface.
        DecreaseUiFontSize,
        /// Increases the font size of the user interface.
        IncreaseUiFontSize,
        /// Resets the UI font size to the default value.
        ResetUiFontSize,
        /// Resets all zoom levels (UI and buffer font sizes) to their default values.
        ResetAllZoom,
    ]
);

pub mod editor {
    use gpui::actions;
    actions!(
        editor,
        [
            /// Moves cursor up.
            MoveUp,
            /// Moves cursor down.
            MoveDown,
            /// Reveals the current file in the system file manager.
            RevealInFileManager,
        ]
    );
}

pub mod dev {
    use gpui::actions;

    actions!(
        dev,
        [
            /// Opens the key context view for debugging keybindings.
            OpenKeyContextView
        ]
    );
}

pub mod workspace {
    use gpui::actions;

    actions!(
        workspace,
        [
            CopyPath,
            CopyRelativePath,
            /// Opens the selected file with the system's default application.
            OpenWithSystem,
        ]
    );
}

/// Describes which ref to base a new git worktree on. The worktree is
/// always created in a detached HEAD state; users can opt into creating
/// a branch afterwards from the worktree itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum NewWorktreeBranchTarget {
    /// Create a detached worktree from the current HEAD.
    #[default]
    CurrentBranch,
    /// Create a detached worktree at the tip of an existing branch.
    ExistingBranch { name: String },
    /// Create a detached worktree at the tip of a remote-tracking branch.
    RemoteBranch { remote_name: String, branch_name: String },
}

/// Creates a new git worktree and switches the workspace to it.
/// Dispatched by the unified worktree picker when the user selects a "Create new worktree" entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Action)]
#[action(namespace = git)]
#[serde(deny_unknown_fields)]
pub struct CreateWorktree {
    /// When this is None, ed will randomly generate a worktree name.
    pub worktree_name: Option<String>,
    pub branch_target: NewWorktreeBranchTarget,
}

/// Switches the workspace to an existing linked worktree.
/// Dispatched by the unified worktree picker when the user selects an existing worktree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Action)]
#[action(namespace = git)]
#[serde(deny_unknown_fields)]
pub struct SwitchWorktree {
    pub path: PathBuf,
    pub display_name: String,
}

/// Opens an existing worktree in a new window.
/// Dispatched by the worktree picker's "Open in New Window" button.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Action)]
#[action(namespace = git)]
#[serde(deny_unknown_fields)]
pub struct OpenWorktreeInNewWindow {
    pub path: PathBuf,
}

pub mod git {
    use gpui::actions;

    actions!(
        git,
        [
            /// Checks out a different git branch.
            CheckoutBranch,
            /// Switches to a different git branch.
            Switch,
            /// Selects a different repository.
            SelectRepo,
            /// Opens the git branch selector.
            Branch,
            /// Shows uncommitted changes across the project.
            ViewUncommittedChanges,
            /// Shows unstaged changes across the project.
            ViewUnstagedChanges,
            /// Shows staged changes across the project.
            ViewStagedChanges,
            /// Opens the git stash selector.
            ViewStash,
            /// Opens the git worktree selector.
            Worktree
        ]
    );
}

pub mod git_graph {
    use gpui::actions;

    actions!(
        git_graph,
        [
            /// Switches the window to Git History mode and brings the active
            /// repository's graph to the front, even over its own commit tabs.
            Open
        ]
    );
}

/// Switching between the window's modes (`WorkspaceMode`).
pub mod mode {
    use gpui::actions;

    actions!(
        mode,
        [
            /// Switches the window to Editor mode.
            Editor,
            /// Switches the window to Git History mode for the active repository:
            /// keeps the active history tab if it belongs to that repository,
            /// otherwise shows the repository's graph.
            GitHistory,
            /// Switches the window to Terminal mode, starting a shell (or the
            /// saved layout) when it has no terminals yet.
            Terminal
        ]
    );
}

pub mod toast {
    use gpui::actions;

    actions!(
        toast,
        [
            /// Runs the action associated with a toast notification.
            RunAction
        ]
    );
}

pub mod command_palette {
    use gpui::actions;

    actions!(
        command_palette,
        [
            /// Toggles the command palette.
            Toggle,
        ]
    );
}

pub mod text_finder {
    use gpui::actions;

    actions!(
        text_finder,
        [
            /// Opens the Project Search Picker.
            Toggle,
        ]
    );
}

pub mod project_panel {
    use gpui::actions;

    actions!(
        project_panel,
        [
            /// Toggles the project panel.
            Toggle,
            /// Toggles focus on the project panel.
            ToggleFocus
        ]
    );
}
pub mod search {
    use gpui::Action;
    use gpui::actions;

    /// Opens a new project search filtered down to the given directory.
    ///
    /// An internal forwarding action: the user-facing, keybindable entry
    /// point is `project_panel::NewSearchInDirectory`, which resolves the
    /// selected directory and dispatches this action with it.
    #[derive(Clone, Debug, Default, PartialEq, Action)]
    #[action(namespace = search, no_json, no_register)]
    pub struct NewSearchInDirectory {
        pub directory: String,
    }

    actions!(
        search,
        [
            /// Focuses on the search input field.
            FocusSearch,
            /// Selects the next search match.
            SelectNextMatch,
            /// Selects the previous search match.
            SelectPreviousMatch,
            /// Toggles case-sensitive search.
            ToggleCaseSensitive,
            /// Toggles searching in ignored files.
            ToggleIncludeIgnored
        ]
    );
}
pub mod buffer_search {
    use gpui::Action;
    use gpui::actions;
    use serde::Deserialize;

    /// Opens the buffer search interface with the specified configuration.
    #[derive(PartialEq, Clone, Deserialize, Action)]
    #[action(namespace = buffer_search)]
    #[serde(deny_unknown_fields, default)]
    pub struct Deploy {
        pub focus: bool,
        pub replace_enabled: bool,
        pub selection_search_enabled: bool,
    }

    impl Default for Deploy {
        fn default() -> Deploy {
            Deploy::find()
        }
    }

    impl Deploy {
        pub const fn find() -> Self {
            Self { focus: true, replace_enabled: false, selection_search_enabled: false }
        }

        pub const fn replace() -> Self {
            Self { focus: true, replace_enabled: true, selection_search_enabled: false }
        }
    }

    actions!(
        buffer_search,
        [
            /// Deploys the search and replace interface.
            DeployReplace,
            /// Dismisses the search bar.
            Dismiss,
            /// Focuses back on the editor.
            FocusEditor,
            /// Sets the search query from the selection or word under cursor.
            UseSelectionForFind,
        ]
    );
}
/// Opens the recent projects interface.
#[derive(PartialEq, Clone, Deserialize, Default, Action)]
#[action(namespace = projects)]
#[serde(deny_unknown_fields)]
pub struct OpenRecent {
    #[serde(default)]
    pub create_new_window: Option<bool>,
}

pub mod git_panel {
    use gpui::actions;

    actions!(
        git_panel,
        [
            /// Toggles the git panel.
            Toggle,
            /// Toggles focus on the git panel.
            ToggleFocus,
        ]
    );
}
