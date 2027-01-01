//! What each shortcut of the built-in keymap does, in plain English, for the Keymap cheatsheet. The keys come from
//! the keymap; a binding that no line here covers fails a test. Whoever adds or changes a shortcut writes its line.
use gpui::Keystroke;
use serde_json::Value;

use crate::KeyBindingSpec;
use crate::built_in_keymap;

pub struct ShortcutGroup {
    pub name: &'static str,
    pub shortcuts: Vec<Shortcut>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub text: &'static str,
    /// Where it works, such as "in the editor"; empty for everywhere.
    pub place: &'static str,
    /// In keymap syntax.
    pub keys: Vec<&'static str>,
    /// Mouse gestures and key taps, which the keymap can't hold: `cmd-click`, `shift-twice`.
    pub gestures: &'static [&'static str],
}

/// The context and the action of bindings. With its input after a space, an action stands for the bindings with just
/// that input, else for those no other line names.
type Source = (&'static str, &'static str);

struct Line {
    text: &'static str,
    place: Option<&'static str>,
    sources: &'static [Source],
    gestures: &'static [&'static str],
}

impl Line {
    const fn at(mut self, place: &'static str) -> Self {
        self.place = Some(place);
        self
    }

    const fn or(mut self, gestures: &'static [&'static str]) -> Self {
        self.gestures = gestures;
        self
    }
}

const fn line(text: &'static str, sources: &'static [Source]) -> Line {
    Line { text, place: None, sources, gestures: &[] }
}

const fn gesture(text: &'static str, place: &'static str, gestures: &'static [&'static str]) -> Line {
    Line { text, place: Some(place), sources: &[], gestures }
}

const ANY: &str = "";
const MENU: &str = "menu";
const WORKSPACE: &str = "Workspace";
const PANE: &str = "Pane";
const EDITOR: &str = "Editor";
const CODE: &str = "Editor && mode == full";
const EXCERPTS: &str = "Editor && multibuffer";
const TEXT_FIELD: &str = "Editor && mode == auto_height";
const COMPLETIONS: &str = "Editor && showing_completions";
const EDITOR_LIST: &str = "Editor && (showing_code_actions || showing_completions)";
const RENAME_REVIEW: &str = "Editor && rename_review";
const FIND_BAR: &str = "BufferSearchBar";
const FIND_BAR_QUERY: &str = "BufferSearchBar && !in_replace > Editor";
const FIND_BAR_REPLACE: &str = "BufferSearchBar && in_replace > Editor";
const SEARCH_BARS: &str = "BufferSearchBar || ProjectSearchBar";
const SEARCH_BAR: &str = "ProjectSearchBar";
const SEARCH_BAR_FIELD: &str = "ProjectSearchBar > Editor";
const SEARCH_BAR_QUERY: &str = "ProjectSearchBar && !in_replace";
const SEARCH_BAR_QUERY_FIELD: &str = "ProjectSearchBar && !in_replace > Editor";
const SEARCH_BAR_REPLACE: &str = "ProjectSearchBar && in_replace > Editor";
const SEARCH_TAB: &str = "ProjectSearchView";
const PROJECT_PANEL: &str = "ProjectPanel";
const PROJECT_PANEL_ROW: &str = "ProjectPanel && not_editing";
const STRUCTURE: &str = "OutlinePanel && not_editing";
const COMMIT_PANEL: &str = "GitPanel";
const CHANGES: &str = "GitPanel && ChangesList && !GitBranchSelector";
const COMMIT_MESSAGE: &str = "CommitEditor > Editor";
const DIFF: &str = "GitDiff > Editor";
const GIT_LOG: &str = "GitGraph";
const GIT_LOG_SEARCH: &str = "GitGraphSearchBar > Editor";
const BRANCHES: &str = "GitBranchSelector || (GitBranchSelector > Picker > Editor)";
const WORKTREES: &str = "WorktreePicker || (WorktreePicker > Picker > Editor)";
const STASHES: &str = "StashList || (StashList > Picker > Editor)";
const STASH_DIFF: &str = "StashDiff > Editor";
const PICKER: &str = "Picker > Editor";
const FILE_FINDER: &str = "FileFinder || (FileFinder > Picker > Editor)";
const FILE_FINDER_LIST: &str = "FileFinder || (FileFinder > Picker > Editor) || (FileFinder > Picker > menu)";
const TEXT_FINDER: &str = "TextFinder || (TextFinder > Picker > Editor) || (TextFinder > Picker > menu)";
const RECENT_PROJECTS: &str = "RecentProjects || (RecentProjects > Picker > Editor)";
const TABS_LIST: &str = "TabSwitcher";
const LSP_COMMANDS: &str = "LspCommandSelector > Picker > Editor";
const TERMINAL: &str = "Terminal";
const DB_CONSOLE: &str = "DatabaseConsole > Editor";
const IMAGE: &str = "ImageViewer";
const MARKDOWN: &str = "MarkdownPreview";

/// Only a language server answers it, and Java has none.
const NOT_IN_JAVA: &str = "in the editor, not in Java files";

/// Where the bindings of a context work.
fn place_of(context: &str) -> &'static str {
    match context {
        ANY | WORKSPACE | PANE | "Workspace && !Terminal" => "",
        "Workspace && workspace_mode == git_history" | "Workspace && workspace_mode == terminal" => "",
        MENU => "in a menu",
        EDITOR | CODE | EDITOR_LIST | COMPLETIONS => "in the editor",
        EXCERPTS => "in search results and other lists of code",
        TEXT_FIELD | "CommitEditor > Editor && !showing_code_actions && !showing_completions" => "in a text box",
        "Editor && renaming" | RENAME_REVIEW => "while renaming",
        "Editor && in_snippet && has_next_tabstop && !showing_completions"
        | "Editor && in_snippet && has_previous_tabstop && !showing_completions" => "in an inserted template",
        "Editor && showing_code_actions" => "in the editor",
        FIND_BAR | FIND_BAR_QUERY | FIND_BAR_REPLACE => "in the find bar",
        SEARCH_BARS => "in a search field",
        SEARCH_BAR | SEARCH_BAR_FIELD | SEARCH_BAR_QUERY | SEARCH_BAR_QUERY_FIELD | SEARCH_BAR_REPLACE | SEARCH_TAB => {
            "in the search tab"
        }
        PROJECT_PANEL | PROJECT_PANEL_ROW => "in the Project panel",
        STRUCTURE => "in the Structure panel",
        COMMIT_PANEL => "in the Commit panel",
        CHANGES => "in the list of changes",
        COMMIT_MESSAGE | "GitPanel && CommitEditor" => "in the commit message",
        DIFF => "in a diff",
        GIT_LOG => "in the Git log",
        GIT_LOG_SEARCH => "in the Git log's search field",
        BRANCHES => "in the branch list",
        WORKTREES => "in the worktree list",
        STASHES => "in the stash list",
        STASH_DIFF => "in a stash's diff",
        PICKER => "in a pop-up list",
        FILE_FINDER | FILE_FINDER_LIST => "in the file finder",
        TEXT_FINDER => "in the text finder",
        RECENT_PROJECTS => "in the recent projects",
        TABS_LIST => "in the recent tabs",
        LSP_COMMANDS => "in the language server commands",
        TERMINAL => "in the terminal",
        DB_CONSOLE => "in a query console",
        IMAGE => "in an image",
        MARKDOWN | "Markdown" => "in a Markdown preview",
        "TodoPresetsModal > Editor && mode == auto_height" => "in the TODO filters and scopes",
        _ => panic!("no place for the context {context}"),
    }
}

const FIND: &[Line] = &[
    line("Open a file by name", &[(WORKSPACE, "file_finder::Toggle")]).or(&["shift-twice"]),
    line("Go to a class, method or other symbol by name", &[(WORKSPACE, "project_symbols::Toggle")]),
    line("Find text in all files", &[(WORKSPACE, "pane::DeploySearch"), (PANE, "pane::DeploySearch")]),
    line("Find text in all files, in a pop-up", &[(CODE, "text_finder::Toggle"), (FIND_BAR, "text_finder::Toggle")]),
    line("Replace text in all files", &[(WORKSPACE, "pane::DeploySearch {\"replace_enabled\":true}")]),
    line(
        "Find text in this file",
        &[(CODE, "buffer_search::Deploy"), (GIT_LOG, "buffer_search::Deploy"), (MARKDOWN, "buffer_search::Deploy")],
    )
    .at(""),
    line("Replace text in this file", &[(CODE, "buffer_search::Deploy {\"replace_enabled\":true}")]),
    line("Find text in the selected folders", &[(WORKSPACE, "pane::DeploySearch")]).at("in the Project panel"),
    line("Replace text in the selected folders", &[(WORKSPACE, "pane::DeploySearch {\"replace_enabled\":true}")])
        .at("in the Project panel"),
    line("Find and run any command", &[(WORKSPACE, "command_palette::Toggle")]),
    line("Open a recent project", &[(WORKSPACE, "projects::OpenRecent")]),
];

const GO_TO: &[Line] = &[
    line("Go to the declaration; on a declaration, to its usages", &[(EDITOR, "editor::GoToDefinition")])
        .or(&["cmd-click"]),
    line("Show all usages", &[(EDITOR, "editor::FindAllReferences")]),
    line("Go to the implementations", &[(EDITOR, "editor::GoToImplementation")]),
    line("Go to the class of a variable", &[(EDITOR, "editor::GoToTypeDefinition")]).at(NOT_IN_JAVA),
    line("Go to the declaration, never to the usages", &[(EDITOR, "editor::GoToDeclaration")]).at(NOT_IN_JAVA),
    line("The same, in the pane beside", &[(EDITOR, "editor::GoToDeclarationSplit")]).at(NOT_IN_JAVA),
    line("Go back to where you were", &[(ANY, "workspace::GoBack")]),
    line("Go forward again", &[(ANY, "workspace::GoForward")]),
    line("Go to a line by number", &[(CODE, "go_to_line::Toggle")]),
    line("Go to the next problem", &[(EDITOR, "editor::GoToDiagnostic")]),
    line("Go to the previous problem", &[(EDITOR, "editor::GoToPreviousDiagnostic")]),
    line("Go to the next method", &[(CODE, "editor::GoToNextMethod")]),
    line("Go to the previous method", &[(CODE, "editor::GoToPreviousMethod")]),
    line("Go to the place of the last edit in this file", &[(CODE, "editor::GoToPreviousChange")]),
    line("Go to the next edit again", &[(CODE, "editor::GoToNextChange")]),
    line("Go to the matching bracket", &[(EDITOR, "editor::MoveToEnclosingBracket")]),
];

const EDIT: &[Line] = &[
    line("Duplicate the line or selection", &[(EDITOR, "editor::DuplicateLineDown")]),
    line("Delete the line", &[(EDITOR, "editor::DeleteLine")]),
    line("Comment or uncomment lines", &[(EDITOR, "editor::ToggleComments")]),
    line("Comment or uncomment as a block", &[(EDITOR, "editor::ToggleBlockComments")]),
    line("Move the line up", &[(EDITOR, "editor::MoveLineUp")]),
    line("Move the line down", &[(EDITOR, "editor::MoveLineDown")]),
    line("Start a new line below", &[(CODE, "editor::NewlineBelow")]),
    line("Start a new line above", &[(CODE, "editor::NewlineAbove")]),
    line("Join the next line to this one", &[(EDITOR, "editor::JoinLines")]),
    line("Switch between upper and lower case", &[(EDITOR, "editor::ToggleCase")]),
    line("Indent, or complete what is typed", &[(EDITOR, "editor::Tab")]),
    line("Outdent", &[(EDITOR, "editor::Backtab"), (EDITOR, "editor::Outdent")]),
    line("Delete to the end of the line", &[(EDITOR, "editor::DeleteToEndOfLine")]),
    line("Delete the word before the caret", &[(EDITOR, "editor::DeleteToPreviousWordStart")]),
    line("Delete the word after the caret", &[(EDITOR, "editor::DeleteToNextWordEnd")]),
    line("Delete part of a camelCase word, backward", &[(EDITOR, "editor::DeleteToPreviousSubwordStart")]),
    line("Delete part of a camelCase word, forward", &[(EDITOR, "editor::DeleteToNextSubwordEnd")]),
];

const SELECT: &[Line] = &[
    line("Select more: word, expression, block", &[(EDITOR, "editor::SelectLargerSyntaxNode")]),
    line("Select less again", &[(EDITOR, "editor::SelectSmallerSyntaxNode")]),
    line("Also select the next place with the same text", &[(EDITOR, "editor::SelectNext")]),
    line("Select all places with the same text", &[(EDITOR, "editor::SelectAllMatches")]),
    line(
        "Add a caret on the line above",
        &[(CODE, "editor::AddSelectionAbove"), (EDITOR, "editor::AddSelectionAbove")],
    ),
    line(
        "Add a caret on the line below",
        &[(CODE, "editor::AddSelectionBelow"), (EDITOR, "editor::AddSelectionBelow")],
    ),
    gesture("Add a caret, or take it away", "in the editor", &["alt-click"]),
    gesture("Select a column of text", "in the editor", &["cmd-shift-drag", "alt-shift-drag"]),
    line("Select the method or class around the caret", &[(CODE, "editor::SelectEnclosingSymbol")]),
    line("Select the previous argument, statement or member", &[(EDITOR, "editor::SelectPreviousSyntaxNode")]),
    line("Select the next argument, statement or member", &[(EDITOR, "editor::SelectNextSyntaxNode")]),
    line("Undo the last change of the selection", &[(EDITOR, "editor::UndoSelection")]),
];

const FOLD: &[Line] = &[
    line("Fold the code block", &[(EDITOR, "editor::Fold")]),
    line("Unfold the code block", &[(EDITOR, "editor::UnfoldLines")]),
    line("Fold everything", &[(EDITOR, "editor::FoldAll")]),
    line("Unfold everything", &[(EDITOR, "editor::UnfoldAll")]),
    line("Put the line of the caret in the middle of the window", &[(EDITOR, "editor::ScrollCursorCenter")]),
    gesture("Scroll fast", "in the editor", &["alt-scroll"]),
    line("Scroll a page up", &[(EDITOR, "editor::PageUp")]),
    line("Scroll a page down", &[(EDITOR, "editor::PageDown")]),
    line("Scroll a line up", &[(EDITOR, "editor::LineUp")]),
    line("Scroll a line down", &[(EDITOR, "editor::LineDown")]),
];

const CODE_HELP: &[Line] = &[
    line("Show fixes and refactorings for this place", &[(CODE, "editor::ToggleCodeActions")]),
    line("Rename everywhere", &[(EDITOR, "editor::Rename"), (CODE, "editor::Rename")]),
    line("Reformat the code", &[(EDITOR, "editor::Format")]),
    line("Clean up the imports", &[(EDITOR, "editor::OrganizeImports")]),
    line("Show the documentation in a pop-up", &[(EDITOR, "editor::Hover")]).at(NOT_IN_JAVA),
    line("Open the documentation in the browser", &[(EDITOR, "editor::OpenDocs")]).at("in Rust files"),
    line("Show suggestions", &[(EDITOR, "editor::ShowCompletions")]).at(NOT_IN_JAVA),
    line("Suggest words of this file", &[(EDITOR, "editor::ShowWordCompletions")]),
    line(
        "Take the suggestion",
        &[(COMPLETIONS, "editor::ConfirmCompletion"), (COMPLETIONS, "editor::ComposeCompletion")],
    ),
    line("Take the suggestion and replace the rest of the word", &[(COMPLETIONS, "editor::ConfirmCompletionReplace")]),
    line("Move the statement or method up", &[(CODE, "editor::MoveStatementUp")]),
    line("Move the statement or method down", &[(CODE, "editor::MoveStatementDown")]),
    line("Make a reviewed rename", &[(RENAME_REVIEW, "editor::ApplyRename")]).at("in the review of a rename"),
    line("Leave a usage out of the rename, or take it in", &[(RENAME_REVIEW, "editor::ToggleRenameUsage")])
        .at("in the review of a rename"),
    line("Leave a whole file out of the rename, or take it in", &[(RENAME_REVIEW, "editor::ToggleRenameFile")])
        .at("in the review of a rename"),
    line(
        "Go to the next blank of a template",
        &[("Editor && in_snippet && has_next_tabstop && !showing_completions", "editor::NextSnippetTabstop")],
    ),
    line(
        "Go to the previous blank of a template",
        &[("Editor && in_snippet && has_previous_tabstop && !showing_completions", "editor::PreviousSnippetTabstop")],
    ),
    line("Show the language servers", &[(ANY, "lsp_tool::ToggleMenu")]),
];

const COMMIT: &[Line] = &[
    line("Open the Commit panel", &[(WORKSPACE, "git_panel::ToggleFocus")]),
    line("Show or hide the Commit panel", &[(WORKSPACE, "git_panel::Toggle")]),
    line("Commit", &[(COMMIT_MESSAGE, "git::Commit"), (COMMIT_PANEL, "git::Commit"), (DIFF, "git::Commit")])
        .at("in the Commit panel and its diff"),
    line(
        "Change the last commit",
        &[(COMMIT_MESSAGE, "git::Amend"), (COMMIT_PANEL, "git::Amend"), (DIFF, "git::Amend")],
    )
    .at("in the Commit panel and its diff"),
    line("Push", &[(WORKSPACE, "git::Push")]),
    line("Update the project (pull)", &[(WORKSPACE, "git::Pull")]),
    line("Tick or untick the file for the commit", &[(CHANGES, "git::ToggleStaged")]),
    line("Tick all files from the last one to this", &[(CHANGES, "git::StageRange")]),
    line("Tick the file", &[(CHANGES, "git::StageFile")]),
    line("Untick the file", &[(CHANGES, "git::UnstageFile")]),
    line("Tick all files", &[(COMMIT_PANEL, "git::StageAll"), (DIFF, "git::StageAll")])
        .at("in the Commit panel and its diff"),
    line("Untick all files", &[(COMMIT_PANEL, "git::UnstageAll"), (DIFF, "git::UnstageAll")])
        .at("in the Commit panel and its diff"),
    line("Roll back the file, after a question", &[(CHANGES, "git::RestoreFile")]),
    line("Roll back the file without a question", &[(CHANGES, "git::RestoreFile {\"skip_prompt\":true}")]),
    line("Move the files to another changelist", &[(CHANGES, "git_panel::MoveToChangelist")]),
    line("Rename the changelist", &[(CHANGES, "git_panel::EditChangelist")]),
    line("Go to the commit message", &[(CHANGES, "git_panel::FocusEditor")]),
    line("Go to the list of changes", &[(COMMIT_MESSAGE, "git_panel::FocusChanges")]),
    line("Make the commit message box large or small", &[(COMMIT_MESSAGE, "git::ToggleFillCommitEditor")]),
];

const CHANGED_LINES: &[Line] = &[
    line("Go to the next change", &[(CODE, "editor::GoToHunk")]),
    line("Go to the previous change", &[(CODE, "editor::GoToPreviousHunk")]),
    line("Show what the change at the caret replaced", &[(EDITOR, "editor::ToggleSelectedDiffHunks")]),
    line("Show what all changes replaced", &[(EDITOR, "editor::ExpandAllDiffHunks")]),
    line("Roll back the change at the caret", &[(EDITOR, "git::Restore")]),
    line("Roll back the change and go to the next", &[(DIFF, "git::RestoreAndNext")]),
    line("Stage or unstage the change at the caret", &[(EDITOR, "git::ToggleStaged")]),
    line("Stage the change and go to the next", &[(EDITOR, "git::StageAndNext")]),
    line("Unstage the change and go to the next", &[(EDITOR, "git::UnstageAndNext")]),
];

const LOG: &[Line] = &[
    line(
        "Show or hide the Git log",
        &[(WORKSPACE, "mode::GitHistory"), ("Workspace && workspace_mode == git_history", "mode::Editor")],
    ),
    line("Reload the log", &[(GIT_LOG, "git_graph::Refresh")]),
    line("Copy the commit's hash", &[(GIT_LOG, "git_graph::CopyCommitSha")]),
    line("Make a branch at the commit", &[(GIT_LOG, "git_graph::NewBranch")]),
    line("Go to the commit's parent", &[(GIT_LOG, "git_graph::GoToParentCommit")]),
    line("Go to the commit's child", &[(GIT_LOG, "git_graph::GoToChildCommit")]),
    line("Select one more commit above", &[(GIT_LOG, "git_graph::ExtendSelectionUp")]),
    line("Select one more commit below", &[(GIT_LOG, "git_graph::ExtendSelectionDown")]),
    gesture("Select up to this commit, for one diff", "in the Git log", &["shift-click"]),
    gesture("Add a commit to the selection, or take it out", "in the Git log", &["cmd-click"]),
];

const BRANCHES_AND_WORKTREES: &[Line] = &[
    line("Switch or make a branch", &[(WORKSPACE, "git::Branch")]),
    line("Show the worktrees", &[(WORKSPACE, "git::Worktree")]),
    line("Delete the branch", &[(BRANCHES, "branch_picker::DeleteBranch")]),
    line("Delete the branch even if it isn't merged", &[(BRANCHES, "branch_picker::ForceDeleteBranch")]),
    line("Show all, local or remote branches", &[(BRANCHES, "branch_picker::CycleBranchFilter")]),
    line("Open the filter menu", &[(BRANCHES, "branch_picker::ToggleFilterMenu")]),
    line("Delete the worktree", &[(WORKTREES, "worktree_picker::DeleteWorktree")]),
    line("Delete the worktree even with changes in it", &[(WORKTREES, "worktree_picker::ForceDeleteWorktree")]),
];

const IN_STASHES: &[Line] = &[
    line("Show the stash's changes", &[(STASHES, "stash_picker::ShowStashItem")]),
    line("Delete the stash", &[(STASHES, "stash_picker::DropStashItem"), (STASH_DIFF, "git::DropCurrentStash")])
        .at("in the stash list and a stash's diff"),
    line("Apply the stash and keep it", &[(STASH_DIFF, "git::ApplyCurrentStash")]),
    line("Apply the stash and delete it", &[(STASH_DIFF, "git::PopCurrentStash")]),
];

const TABS: &[Line] = &[
    line("Switch to a recent tab", &[(WORKSPACE, "tab_switcher::Toggle")]),
    line("Recent tabs, from the oldest", &[(WORKSPACE, "tab_switcher::Toggle {\"select_last\":true}")]),
    line("Close the tab", &[(PANE, "pane::CloseActiveItem"), (WORKSPACE, "pane::CloseActiveItem")]),
    line("Open the closed tab again", &[(WORKSPACE, "pane::ReopenClosedItem")]),
    line("Close all other tabs", &[(PANE, "pane::CloseOtherItems")]),
    line("Close all other tabs and panes", &[(PANE, "workspace::CloseInactiveTabsAndPanes")]),
    line("Go to the next tab", &[(PANE, "pane::ActivateNextItem")]),
    line("Go to the previous tab", &[(PANE, "pane::ActivatePreviousItem")]),
    line("Go to the first, second, … tab", &[(PANE, "pane::ActivateItem")]),
    line("Go to the last tab", &[(PANE, "pane::ActivateLastItem")]),
    line("Move the tab to the left", &[(PANE, "pane::SwapItemLeft")]),
    line("Move the tab to the right", &[(PANE, "pane::SwapItemRight")]),
    line("Move the tab to a pane on the right", &[(EDITOR, "pane::SplitRight")]),
    line("Close the selected tab", &[(TABS_LIST, "tab_switcher::CloseSelectedItem")]),
];

const WINDOW: &[Line] = &[
    line("Open a new window", &[(WORKSPACE, "workspace::NewWindow")]),
    line("Close the window", &[(ANY, "workspace::CloseWindow")]),
    line("Put the window into the Dock", &[(ANY, "intellied::Minimize")]),
    line("Full screen on or off", &[(WORKSPACE, "intellied::ToggleFullScreen")]),
    line("Larger text", &[(ANY, "intellied::IncreaseBufferFontSize")]).at("outside the editor"),
    line("Smaller text", &[(ANY, "intellied::DecreaseBufferFontSize")]).at("outside the editor"),
    line("Press the button of the message in the corner", &[(WORKSPACE, "toast::RunAction")]),
    line("Hide intelliED", &[(ANY, "intellied::Hide")]),
    line("Hide the other apps", &[(ANY, "intellied::HideOthers")]),
    line("Quit", &[(ANY, "intellied::Quit")]),
];

const PANELS: &[Line] = &[
    line("Show or hide the Project panel", &[(WORKSPACE, "project_panel::Toggle")]),
    line("Show or hide the Structure panel", &[(WORKSPACE, "outline_panel::Toggle")]),
    line("Show all problems", &[(WORKSPACE, "diagnostics::Deploy")]),
    line(
        "Make this part fill the window, or small again",
        &[(WORKSPACE, "workspace::ToggleZoom"), (ANY, "workspace::ToggleZoom")],
    ),
    line(
        "Hide the panel you are in",
        &[(ANY, "workspace::CloseActiveDock"), (WORKSPACE, "workspace::CloseActiveDock")],
    ),
    line("Go to the next part of the window", &[(WORKSPACE, "workspace::FocusNextPart")]),
    line("Go to the previous part of the window", &[(WORKSPACE, "workspace::FocusPreviousPart")])
        .at("outside the editor and the Project panel"),
    line("Make the panel larger", &[(WORKSPACE, "workspace::IncreaseActiveDockSize")]).at("in a panel"),
    line("Make the panel smaller", &[(WORKSPACE, "workspace::DecreaseActiveDockSize")]).at("in a panel"),
    line("Give the panel its normal size", &[(WORKSPACE, "workspace::ResetActiveDockSize")]).at("in a panel"),
    line("Make all panels larger", &[(WORKSPACE, "workspace::IncreaseOpenDocksSize")]),
    line("Make all panels smaller", &[(WORKSPACE, "workspace::DecreaseOpenDocksSize")]),
    line("Give all panels their normal size", &[(WORKSPACE, "workspace::ResetOpenDocksSize")]),
    line("Go to the symbol", &[(STRUCTURE, "outline_panel::OpenSelectedEntry")]),
];

const PROJECT: &[Line] = &[
    line("New file", &[(PROJECT_PANEL, "project_panel::NewFile"), ("Workspace && !Terminal", "workspace::NewFile")])
        .at("outside the terminal"),
    line("New folder", &[(PROJECT_PANEL, "project_panel::NewDirectory")]),
    line("Open the file", &[(PROJECT_PANEL, "project_panel::Open"), (PROJECT_PANEL_ROW, "project_panel::Open")]),
    line("Rename the file", &[(PROJECT_PANEL, "project_panel::Rename")]),
    line("Duplicate the file", &[(PROJECT_PANEL, "project_panel::Duplicate")]),
    line("Move to the Trash, after a question", &[(PROJECT_PANEL, "project_panel::Delete")]),
    line("Move to the Trash without a question", &[(PROJECT_PANEL, "project_panel::Delete {\"skip_prompt\":true}")]),
    line(
        "Cut, copy or paste files",
        &[
            (PROJECT_PANEL, "project_panel::Cut"),
            (PROJECT_PANEL, "project_panel::Copy"),
            (PROJECT_PANEL, "project_panel::Paste"),
        ],
    ),
    line("Undo the last change of files", &[(PROJECT_PANEL, "project_panel::Undo")]),
    line("Redo the change of files", &[(PROJECT_PANEL, "project_panel::Redo")]),
    line(
        "Copy the path",
        &[(PROJECT_PANEL, "workspace::CopyPath"), (STRUCTURE, "workspace::CopyPath"), (CHANGES, "workspace::CopyPath")],
    )
    .at("in the Project, Structure and Commit panels"),
    line(
        "Copy the path inside the project",
        &[
            (PROJECT_PANEL, "workspace::CopyRelativePath"),
            (STRUCTURE, "workspace::CopyRelativePath"),
            (CHANGES, "workspace::CopyRelativePath"),
        ],
    )
    .at("in the Project, Structure and Commit panels"),
    line(
        "Show in Finder",
        &[(PROJECT_PANEL, "project_panel::RevealInFileManager"), (STRUCTURE, "outline_panel::RevealInFileManager")],
    )
    .at("in the Project and Structure panels"),
    line("Open with the default Mac app", &[(PROJECT_PANEL, "workspace::OpenWithSystem")]),
    line("Find text in the folder", &[(PROJECT_PANEL, "project_panel::NewSearchInDirectory")]),
    line("Open all folders", &[(PROJECT_PANEL, "project_panel::ExpandAllEntries")]),
    line("Close all folders", &[(PROJECT_PANEL, "project_panel::CollapseAllEntries")]),
    line("Compare two selected files", &[(PROJECT_PANEL, "project_panel::CompareMarkedFiles")]),
    line("Open the right-click menu", &[(PROJECT_PANEL, "project_panel::OpenContextMenu")]),
    gesture("Select several files", "in the Project panel", &["cmd-click", "shift-click"]),
    line("Show this file in the Project panel", &[(CODE, "pane::RevealInProjectPanel")]),
];

const SEARCHING: &[Line] = &[
    line("Go to the next match", &[(PANE, "search::SelectNextMatch"), (FIND_BAR, "search::SelectNextMatch")])
        .at("while finding"),
    line(
        "Go to the previous match",
        &[
            (PANE, "search::SelectPreviousMatch"),
            (FIND_BAR, "search::SelectPreviousMatch"),
            (FIND_BAR_QUERY, "search::SelectPreviousMatch"),
        ],
    )
    .at("while finding"),
    line("Select all matches", &[(PANE, "search::SelectAllMatches"), (FIND_BAR, "search::SelectAllMatches")])
        .at("in the search field"),
    line(
        "Go back to the search field",
        &[
            (FIND_BAR, "search::FocusSearch"),
            (SEARCH_BAR, "search::FocusSearch"),
            (PANE, "project_search::ToggleFocus"),
        ],
    )
    .at("while finding"),
    line("Match upper and lower case", &[(PANE, "search::ToggleCaseSensitive")]).at("while finding"),
    line("Match whole words", &[(PANE, "search::ToggleWholeWord")]).at("while finding"),
    line(
        "Use a regular expression",
        &[(PANE, "search::ToggleRegex"), (SEARCH_BAR, "search::ToggleRegex"), (SEARCH_TAB, "search::ToggleRegex")],
    )
    .at("while finding"),
    line("Find only in the selection", &[(PANE, "search::ToggleSelection"), (FIND_BAR, "search::ToggleSelection")])
        .at("while finding in a file"),
    line(
        "Show or hide the replace field",
        &[
            (PANE, "search::ToggleReplace"),
            (SEARCH_BAR, "search::ToggleReplace"),
            (SEARCH_TAB, "search::ToggleReplace"),
        ],
    )
    .at("while finding"),
    line(
        "Replace this match",
        &[(FIND_BAR_REPLACE, "search::ReplaceNext"), (SEARCH_BAR_REPLACE, "search::ReplaceNext")],
    )
    .at("in the replace field"),
    line(
        "Replace all matches",
        &[(FIND_BAR_REPLACE, "search::ReplaceAll"), (SEARCH_BAR_REPLACE, "search::ReplaceAll")],
    )
    .at("in the replace field"),
    line(
        "Show or hide the folder and file filters",
        &[(SEARCH_BAR, "project_search::ToggleFilters"), (SEARCH_TAB, "project_search::ToggleFilters")],
    ),
    line(
        "Fold or unfold all files",
        &[
            (SEARCH_BAR, "project_search::ToggleAllSearchResults"),
            (SEARCH_TAB, "project_search::ToggleAllSearchResults"),
            (TEXT_FINDER, "text_finder::ToggleFoldAll"),
            (FIND_BAR, "editor::ToggleFoldAll"),
        ],
    )
    .at("while finding"),
    line("Search in another tab and keep this one", &[(SEARCH_BAR_QUERY, "project_search::SearchInNew")]),
    line(
        "Go between the search field and the results",
        &[(SEARCH_BAR, "project_search::ToggleFocus"), (SEARCH_TAB, "project_search::ToggleFocus")],
    ),
    line(
        "Show the results in a pop-up",
        &[(SEARCH_BAR, "project_search::OpenTextFinder"), (SEARCH_TAB, "project_search::OpenTextFinder")],
    ),
    line("Show the results in a tab", &[(TEXT_FINDER, "text_finder::ToProjectSearch")]),
    line("Go from the find bar to the text", &[(FIND_BAR, "buffer_search::FocusEditor")]),
    line(
        "An earlier or later search",
        &[
            (FIND_BAR_QUERY, "search::PreviousHistoryQuery"),
            (FIND_BAR_QUERY, "search::NextHistoryQuery"),
            (SEARCH_BAR_FIELD, "search::PreviousHistoryQuery"),
            (SEARCH_BAR_FIELD, "search::NextHistoryQuery"),
        ],
    )
    .at("in the search field"),
    line(
        "Put a line break into the search text",
        &[
            (SEARCH_BARS, "editor::Newline"),
            (FIND_BAR_QUERY, "editor::Newline"),
            (SEARCH_BAR_QUERY_FIELD, "editor::Newline"),
        ],
    ),
    line("Show more lines around the result", &[(CODE, "editor::ExpandExcerpts")])
        .at("in search results and other lists of code"),
];

const LISTS: &[Line] = &[
    line("Open in the pane beside, or the second choice", &[(ANY, "menu::SecondaryConfirm")]).at("in lists"),
    line(
        "Mark several files to open together",
        &[(FILE_FINDER_LIST, "picker::MultiSelectNext"), (TEXT_FINDER, "picker::MultiSelectNext")],
    )
    .at("in the file and text finder"),
    line("Mark with Enter instead of opening", &[(PICKER, "picker::ToggleMultiSelect")])
        .at("in the file and text finder"),
    line("Find ignored files too", &[(FILE_FINDER, "search::ToggleIncludeIgnored")]),
    line("Go up in the list", &[(FILE_FINDER_LIST, "file_finder::SelectPrevious")]),
    line("Fold the file's matches", &[(TEXT_FINDER, "text_finder::Fold")]),
    line("Unfold the file's matches", &[(TEXT_FINDER, "text_finder::Unfold")]),
    line("Open in a new pane to the left", &[(TEXT_FINDER, "pane::SplitLeft")]),
    line("Open in a new pane to the right", &[(TEXT_FINDER, "pane::SplitRight")]),
    line("Open in a new pane above", &[(TEXT_FINDER, "pane::SplitUp")]),
    line("Open in a new pane below", &[(TEXT_FINDER, "pane::SplitDown")]),
    line("Add a folder to this window", &[(RECENT_PROJECTS, "workspace::AddFolderToProject")]),
    line("Add the project to this window", &[(RECENT_PROJECTS, "recent_projects::AddToWorkspace")]),
    line("Take the project off the list", &[(RECENT_PROJECTS, "recent_projects::RemoveSelected")]),
    line("Save the patterns", &[("TodoPresetsModal > Editor && mode == auto_height", "menu::Confirm")]),
    line("Go to the arguments of the command", &[(LSP_COMMANDS, "lsp_command_selector::ToggleArgumentsFocus")]),
    gesture("Open the place in the pane beside", "in lists and search results", &["cmd-click"]),
];

const IN_TERMINAL: &[Line] = &[
    line("Show or hide the terminal", &[(WORKSPACE, "terminal_panel::ToggleShell")]),
    line(
        "Terminals in the whole window, and back",
        &[(WORKSPACE, "mode::Terminal"), ("Workspace && workspace_mode == terminal", "mode::Editor")],
    ),
    line("Open a new terminal", &[(TERMINAL, "workspace::NewTerminal")]),
    line("Clear", &[(TERMINAL, "terminal::Clear")]),
    line("Stop the running command", &[(TERMINAL, "terminal::SendKeystroke \"ctrl-c\"")]),
    line("Find in the output", &[(TERMINAL, "buffer_search::Deploy")]),
    line("Split to the right", &[(TERMINAL, "pane::SplitRight")]),
    line("Split below", &[(TERMINAL, "pane::SplitDown")]),
    line("Split to the left", &[(TERMINAL, "pane::SplitLeft")]),
    line("Split above", &[(TERMINAL, "pane::SplitUp")]),
    line("Run the task again", &[(TERMINAL, "terminal::RerunTask")]),
    line("Scroll a page up", &[(TERMINAL, "terminal::ScrollPageUp")]),
    line("Scroll a page down", &[(TERMINAL, "terminal::ScrollPageDown")]),
    line("Scroll a line up", &[(TERMINAL, "terminal::ScrollLineUp")]),
    line("Scroll a line down", &[(TERMINAL, "terminal::ScrollLineDown")]),
    line("Scroll to the top", &[(TERMINAL, "terminal::ScrollToTop")]),
    line("Scroll to the end", &[(TERMINAL, "terminal::ScrollToBottom")]),
    line("Move and select with the keys of vi", &[(TERMINAL, "terminal::ToggleViMode")]),
    gesture("Open the link or file", "in the terminal", &["cmd-click"]),
];

const COMMAND_LINE: &[Line] = &[
    line("Search the earlier commands", &[(TERMINAL, "terminal::SendKeystroke \"ctrl-r\"")]),
    line("New line without running the command", &[(TERMINAL, "terminal::SendText \"\\u001b\\r\"")]),
    line("Paste as plain text", &[(TERMINAL, "terminal::PasteText")]),
    line("Delete the whole command", &[(TERMINAL, "terminal::SendKeystroke \"ctrl-u\"")]),
    line("Delete to the end of the command", &[(TERMINAL, "terminal::SendKeystroke \"ctrl-k\"")]),
    line("Go to the start of the command", &[(TERMINAL, "terminal::SendKeystroke \"ctrl-a\"")]),
    line("Go to the end of the command", &[(TERMINAL, "terminal::SendKeystroke \"ctrl-e\"")]),
    line("Go back a word", &[(TERMINAL, "terminal::SendText \"\\u001bb\"")]),
    line("Go forward a word", &[(TERMINAL, "terminal::SendText \"\\u001bf\"")]),
    line("Delete the word before the caret", &[(TERMINAL, "terminal::SendKeystroke \"ctrl-w\"")]),
    line("Delete the word after the caret", &[(TERMINAL, "terminal::SendText \"\\u001bd\"")]),
];

const DATABASE: &[Line] =
    &[line("Run the statement at the caret, or the selection", &[(DB_CONSOLE, "database::RunStatement")])];

const PREVIEWS: &[Line] = &[
    line("Open the Markdown or SVG preview", &[(EDITOR, "preview::OpenPreview")]),
    line("Larger", &[(IMAGE, "image_viewer::ZoomIn")]),
    line("Smaller", &[(IMAGE, "image_viewer::ZoomOut")]),
    line("Real size", &[(IMAGE, "image_viewer::ResetZoom")]),
    line("Fit into the window", &[(IMAGE, "image_viewer::FitToView")]),
    line(
        "Go back from the preview to the text",
        &[(MARKDOWN, "preview::OpenPreview"), (MARKDOWN, "markdown::CloseAndReturnToEditor")],
    ),
    line("Go to the paragraph above", &[(MARKDOWN, "markdown::ScrollUpByItem")]),
    line("Go to the paragraph below", &[(MARKDOWN, "markdown::ScrollDownByItem")]),
    line("Go to the top", &[(MARKDOWN, "markdown::ScrollToTop")]),
    line("Go to the end", &[(MARKDOWN, "markdown::ScrollToBottom")]),
];

const BASICS: &[Line] = &[
    line("Save", &[(WORKSPACE, "workspace::Save")]),
    line("Save as another file", &[(WORKSPACE, "workspace::SaveAs")]),
    line("Undo", &[(EDITOR, "editor::Undo")]),
    line("Redo", &[(EDITOR, "editor::Redo")]),
    line("Cut; without a selection, the line", &[(EDITOR, "editor::Cut")]),
    line("Copy; without a selection, the line", &[(EDITOR, "editor::Copy")]),
    line("Copy", &[(TERMINAL, "terminal::Copy"), ("Markdown", "markdown::Copy")])
        .at("in the terminal and Markdown previews"),
    line("Paste", &[(EDITOR, "editor::Paste"), (TERMINAL, "terminal::Paste")]).at(""),
    line("Select all", &[(EDITOR, "editor::SelectAll"), (TERMINAL, "editor::SelectAll")]).at(""),
    line("Start a new line", &[(TEXT_FIELD, "editor::Newline"), (TEXT_FIELD, "editor::NewlineBelow")]),
    line(
        "Emoji and symbols",
        &[(EDITOR, "editor::ShowCharacterPalette"), (TERMINAL, "terminal::ShowCharacterPalette")],
    )
    .at(""),
];

const MOVE: &[Line] = &[
    line("Go to the start of the line", &[(EDITOR, "editor::MoveToBeginningOfLine")]),
    line("Go to the end of the line", &[(EDITOR, "editor::MoveToEndOfLine")]),
    line("Go to the start of the file", &[(EDITOR, "editor::MoveToBeginning")]),
    line("Go to the end of the file", &[(EDITOR, "editor::MoveToEnd")]),
    line("Go a word back", &[(EDITOR, "editor::MoveToPreviousWordStart")]),
    line("Go a word forward", &[(EDITOR, "editor::MoveToNextWordEnd")]),
    line("Go back a part of a camelCase word", &[(EDITOR, "editor::MoveToPreviousSubwordStart")]),
    line("Go forward a part of a camelCase word", &[(EDITOR, "editor::MoveToNextSubwordEnd")]),
    line("Go to the start of the paragraph", &[(EDITOR, "editor::MoveToStartOfParagraph")]),
    line("Go to the end of the paragraph", &[(EDITOR, "editor::MoveToEndOfParagraph")]),
    line("Go a page up", &[(EDITOR, "editor::MovePageUp")]),
    line("Go a page down", &[(EDITOR, "editor::MovePageDown")]),
    line("Go to the start of this piece of code, then of the one above", &[(EXCERPTS, "editor::MoveToStartOfExcerpt")]),
    line("Go to the next piece of code", &[(EXCERPTS, "editor::MoveToStartOfNextExcerpt")]),
];

const SELECT_BY: &[Line] = &[
    line("Select to the start of the line", &[(EDITOR, "editor::SelectToBeginningOfLine")]),
    line("Select to the end of the line", &[(EDITOR, "editor::SelectToEndOfLine")]),
    line("Select a word back", &[(EDITOR, "editor::SelectToPreviousWordStart")]),
    line("Select a word forward", &[(EDITOR, "editor::SelectToNextWordEnd")]),
    line("Select back a part of a camelCase word", &[(EDITOR, "editor::SelectToPreviousSubwordStart")]),
    line("Select forward a part of a camelCase word", &[(EDITOR, "editor::SelectToNextSubwordEnd")]),
    line("Select a page up", &[(EDITOR, "editor::SelectPageUp")]),
    line("Select a page down", &[(EDITOR, "editor::SelectPageDown")]),
    line("Select to the start of this piece of code", &[(EXCERPTS, "editor::SelectToStartOfExcerpt")]),
    line("Select to the next piece of code", &[(EXCERPTS, "editor::SelectToStartOfNextExcerpt")]),
];

/// The groups in the order of the cheatsheet.
const GROUPS: &[(&str, &[Line])] = &[
    ("Find and open", FIND),
    ("Go to code", GO_TO),
    ("Edit text", EDIT),
    ("Select and add carets", SELECT),
    ("Fold and scroll", FOLD),
    ("Code help", CODE_HELP),
    ("Git: commit", COMMIT),
    ("Git: changed lines", CHANGED_LINES),
    ("Git: log", LOG),
    ("Git: branches, worktrees", BRANCHES_AND_WORKTREES),
    ("Git: stashes", IN_STASHES),
    ("Tabs and panes", TABS),
    ("Window and app", WINDOW),
    ("Panels", PANELS),
    ("Project panel", PROJECT),
    ("While finding", SEARCHING),
    ("Pop-up lists", LISTS),
    ("Terminal", IN_TERMINAL),
    ("Terminal: type a command", COMMAND_LINE),
    ("Database", DATABASE),
    ("Images and previews", PREVIEWS),
    ("Save, copy and undo", BASICS),
    ("Move the caret", MOVE),
    ("Select by word, line, page", SELECT_BY),
];

impl Line {
    /// How exactly the line names the binding: with the input, without it, or not at all.
    fn names(&self, binding: &KeyBindingSpec) -> Option<u8> {
        self.sources.iter().filter_map(|source| source_names(*source, binding)).max()
    }
}

fn source_names((context, action): Source, binding: &KeyBindingSpec) -> Option<u8> {
    let (name, input) = action.split_once(' ').map_or((action, None), |(name, input)| (name, Some(input)));
    if binding.context.unwrap_or(ANY) != context || binding.action != Some(name) {
        return None;
    }
    let Some(input) = input else { return Some(0) };
    (serde_json::from_str::<Value>(input).ok() == binding.input).then_some(1)
}

/// The text editor binds many keys twice: for every text field, and again for files. Only the last one works there.
fn is_replaced_in_files(ix: usize, keymap: &[KeyBindingSpec]) -> bool {
    let works_in_files = |binding: &KeyBindingSpec| matches!(binding.context, None | Some(EDITOR | CODE));
    let binding = &keymap[ix];
    matches!(binding.context, Some(EDITOR | CODE))
        && keymap[ix + 1..].iter().any(|later| {
            works_in_files(later)
                && is_same_keystroke(later.keystrokes, binding.keystrokes)
                && later.action != binding.action
        })
}

fn is_same_keystroke(a: &str, b: &str) -> bool {
    let parse = |text| Keystroke::parse(text).unwrap_or_else(|error| panic!("invalid keystroke {text}: {error}"));
    a == b || parse(a) == parse(b)
}

/// The lines of the cheatsheet with their keys.
pub fn shortcut_groups() -> Vec<ShortcutGroup> {
    let keymap = built_in_keymap::keymap();
    let works: Vec<_> = (0..keymap.len()).map(|ix| !is_replaced_in_files(ix, &keymap)).collect();
    let all_lines = || GROUPS.iter().flat_map(|(_, lines)| lines.iter());
    let keys_of = |line: &Line| {
        let mut keys: Vec<&'static str> = Vec::new();
        for (binding, works) in keymap.iter().zip(&works) {
            let Some(exactness) = line.names(binding).filter(|_| *works) else { continue };
            let is_named_better = all_lines().any(|other| other.names(binding) > Some(exactness));
            if !is_named_better && !keys.iter().any(|key| is_same_keystroke(key, binding.keystrokes)) {
                keys.push(binding.keystrokes);
            }
        }
        keys
    };
    GROUPS
        .iter()
        .map(|(name, lines)| ShortcutGroup {
            name,
            shortcuts: lines
                .iter()
                .map(|line| Shortcut {
                    text: line.text,
                    place: line
                        .place
                        .unwrap_or_else(|| line.sources.first().map_or("", |(context, _)| place_of(context))),
                    keys: keys_of(line),
                    gestures: line.gestures,
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not in the cheatsheet: arrows, Enter, Tab and Escape where they do what one expects, and other keys for the same.
    /// The keys of each action, wherever it is bound.
    const LEFT_OUT: &[(&str, &[&str])] = &[
        ("menu::SelectNext", &["down", "shift-down", "tab", "ctrl-n", "ctrl-down"]),
        ("menu::SelectPrevious", &["up", "shift-up", "shift-tab", "ctrl-p", "ctrl-up", "ctrl-shift-tab"]),
        ("menu::SelectFirst", &["home", "pageup", "shift-pageup", "cmd-up"]),
        ("menu::SelectLast", &["end", "pagedown", "shift-pagedown", "cmd-down"]),
        ("menu::SelectChild", &["right"]),
        ("menu::SelectParent", &["left"]),
        ("menu::Confirm", &["enter"]),
        ("menu::Cancel", &["escape", "cmd-escape", "ctrl-escape", "ctrl-c"]),
        // In the prompt for a path that stands in for the system's.
        ("picker::ConfirmCompletion", &["tab"]),
        ("git::Cancel", &["escape"]),
        ("buffer_search::Dismiss", &["escape"]),
        ("editor::Cancel", &["escape"]),
        ("editor::ConfirmRename", &["enter"]),
        ("editor::ConfirmCodeAction", &["enter"]),
        ("editor::ContextMenuPrevious", &["up", "ctrl-p"]),
        ("editor::ContextMenuNext", &["down", "ctrl-n"]),
        ("editor::ContextMenuFirst", &["pageup"]),
        ("editor::ContextMenuLast", &["pagedown"]),
        ("editor::Newline", &["enter"]),
        ("editor::Backspace", &["backspace", "shift-backspace", "ctrl-h"]),
        ("editor::Delete", &["delete", "ctrl-d"]),
        ("editor::MoveUp", &["up", "ctrl-p"]),
        ("editor::MoveDown", &["down", "ctrl-n"]),
        ("editor::MoveLeft", &["left", "ctrl-b"]),
        ("editor::MoveRight", &["right", "ctrl-f"]),
        ("editor::SelectUp", &["shift-up", "ctrl-shift-p"]),
        ("editor::SelectDown", &["shift-down", "ctrl-shift-n"]),
        ("editor::SelectLeft", &["shift-left", "ctrl-shift-b"]),
        ("editor::SelectRight", &["shift-right", "ctrl-shift-f"]),
        ("outline_panel::CollapseSelectedEntry", &["left"]),
        ("outline_panel::ExpandSelectedEntry", &["right"]),
        ("project_panel::CollapseSelectedEntry", &["left"]),
        ("project_panel::ExpandSelectedEntry", &["right"]),
        ("git_panel::CollapseSelectedEntry", &["left"]),
        ("git_panel::ExpandSelectedEntry", &["right"]),
        ("git_panel::PreviousEntry", &["up"]),
        ("git_panel::NextEntry", &["down"]),
        ("git_panel::FirstEntry", &["cmd-up"]),
        ("git_panel::LastEntry", &["cmd-down"]),
        ("git_graph::FocusNextTabStop", &["tab"]),
        ("git_graph::FocusPreviousTabStop", &["shift-tab"]),
        ("markdown::ScrollPageUp", &["pageup"]),
        ("markdown::ScrollPageDown", &["pagedown"]),
        ("markdown::ScrollUp", &["up"]),
        ("markdown::ScrollDown", &["down"]),
        ("terminal::SendKeystroke", &["up", "down", "pageup", "pagedown", "enter", "escape"]),
    ];

    /// Bindings that do nothing: nothing handles the action, or the app never has the context.
    const WITHOUT_EFFECT: &[Source] = &[
        (ANY, "menu::Restart"),
        (PICKER, "picker::ConfirmInput"),
        ("GitCommit > Editor && mode == auto_height", "git::Commit"),
        ("GitCommit > Editor && mode == auto_height", "git::Amend"),
        ("ConfigureContextServerModal > Editor", "menu::Confirm"),
        ("InvalidBuffer", "workspace::OpenWithSystem"),
        // zsh has nothing on ctrl-delete and types the rest of the sequence.
        (TERMINAL, "terminal::SendText \"\\u001b[3;5~\""),
    ];

    /// Two bindings of the same keys in the same place, which is right for the reason given or not decided yet.
    const KNOWN_CLASHES: &[(&str, &str, &str)] = &[
        (CODE, "shift-enter", "the second shows more lines of a search result, and is for lists of code only"),
        (EDITOR, "cmd-shift-u", "the upper or lower case of the owner's own keys replaces the redo of a selection"),
        (CHANGES, "up", "the second also shows the file's diff"),
        (CHANGES, "down", "the second also shows the file's diff"),
        (MARKDOWN, "cmd-shift-v", "the preview handles the one that fits how it was opened"),
    ];

    fn describe(binding: &KeyBindingSpec) -> String {
        let input = binding.input.as_ref().map(|input| format!(" {input}")).unwrap_or_default();
        let (context, action) = (binding.context.unwrap_or("everywhere"), binding.action.unwrap_or("nothing"));
        format!("{} {action}{input} ({context})", binding.keystrokes)
    }

    fn is_left_out(binding: &KeyBindingSpec) -> bool {
        LEFT_OUT.iter().any(|(action, keys)| binding.action == Some(action) && keys.contains(&binding.keystrokes))
    }

    fn is_listed(sources: &[Source], binding: &KeyBindingSpec) -> bool {
        sources.iter().any(|source| source_names(*source, binding).is_some())
    }

    #[test]
    fn test_no_shortcuts_clash() {
        let keymap = built_in_keymap::keymap();
        let mut clashes = Vec::new();
        for (ix, binding) in keymap.iter().enumerate() {
            for other in &keymap[ix + 1..] {
                if binding.context == other.context
                    && is_same_keystroke(binding.keystrokes, other.keystrokes)
                    && !KNOWN_CLASHES.iter().any(|(context, keys, _)| {
                        binding.context.unwrap_or(ANY) == *context && is_same_keystroke(keys, binding.keystrokes)
                    })
                {
                    clashes.push(format!("{} and {}", describe(binding), describe(other)));
                }
            }
        }
        assert!(clashes.is_empty(), "the same keys twice in the same place:\n{}", clashes.join("\n"));
    }

    #[test]
    fn test_no_shortcut_is_described_twice() {
        // The Project panel does something else with the keys for all files.
        let is_repeat = |line: &Line| line.text.ends_with("text in the selected folders");
        let lines = || GROUPS.iter().flat_map(|(_, lines)| *lines).filter(|line| !is_repeat(line));
        let twice: Vec<_> = built_in_keymap::keymap()
            .iter()
            .filter(|binding| {
                let best = lines().filter_map(|line| line.names(binding)).max();
                lines().filter(|line| best.is_some() && line.names(binding) == best).count() > 1
            })
            .map(describe)
            .collect();
        assert!(twice.is_empty(), "two lines for:\n{}", twice.join("\n"));
    }

    #[test]
    fn test_groups_are_short_enough_to_scan() {
        let mut names = Vec::new();
        for group in shortcut_groups() {
            assert!(group.shortcuts.len() <= 22, "split the group {}", group.name);
            assert!(!names.contains(&group.name), "two groups are called {}", group.name);
            names.push(group.name);
        }
    }

    #[test]
    fn test_every_line_has_keys() {
        let empty: Vec<_> = shortcut_groups()
            .into_iter()
            .flat_map(|group| group.shortcuts)
            .filter(|shortcut| shortcut.keys.is_empty() && shortcut.gestures.is_empty())
            .map(|shortcut| shortcut.text)
            .collect();
        assert!(empty.is_empty(), "no binding for: {empty:?}");
    }

    #[test]
    fn test_every_source_is_in_the_keymap() {
        let keymap = built_in_keymap::keymap();
        let lines = GROUPS.iter().flat_map(|(_, lines)| *lines);
        let stale: Vec<_> = lines
            .flat_map(|line| line.sources)
            .chain(WITHOUT_EFFECT)
            .filter(|source| !keymap.iter().any(|binding| source_names(**source, binding).is_some()))
            .collect();
        assert!(stale.is_empty(), "no binding for {stale:?}");
    }

    #[test]
    fn test_every_shortcut_is_described() {
        let keymap = built_in_keymap::keymap();
        let missing: Vec<_> = (0..keymap.len())
            .filter(|&ix| !is_replaced_in_files(ix, &keymap))
            .map(|ix| &keymap[ix])
            .filter(|binding| !is_left_out(binding) && !is_listed(WITHOUT_EFFECT, binding))
            .filter(|binding| !GROUPS.iter().flat_map(|(_, lines)| *lines).any(|line| line.names(binding).is_some()))
            .map(describe)
            .collect();
        assert!(missing.is_empty(), "write a line in shortcuts.rs for:\n{}", missing.join("\n"));
    }
}
