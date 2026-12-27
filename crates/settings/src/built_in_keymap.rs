//! The complete macOS keymap, following IntelliJ IDEA's macOS keymap wherever the editor has
//! the matching action. Edit these bindings and rebuild to change shortcuts.
use serde_json::json;

use crate::KeyBindingSpec;

pub fn keymap() -> Vec<KeyBindingSpec> {
    let mut keymap = Vec::new();
    add_bindings(
        &mut keymap,
        None,
        true,
        [
            KeyBindingSpec::new("home", "menu::SelectFirst"),
            KeyBindingSpec::new("shift-pageup", "menu::SelectFirst"),
            KeyBindingSpec::new("pageup", "menu::SelectFirst"),
            KeyBindingSpec::new("cmd-up", "menu::SelectFirst"),
            KeyBindingSpec::new("end", "menu::SelectLast"),
            KeyBindingSpec::new("shift-pagedown", "menu::SelectLast"),
            KeyBindingSpec::new("pagedown", "menu::SelectLast"),
            KeyBindingSpec::new("cmd-down", "menu::SelectLast"),
            KeyBindingSpec::new("tab", "menu::SelectNext"),
            KeyBindingSpec::new("ctrl-n", "menu::SelectNext"),
            KeyBindingSpec::new("down", "menu::SelectNext"),
            KeyBindingSpec::new("shift-tab", "menu::SelectPrevious"),
            KeyBindingSpec::new("ctrl-p", "menu::SelectPrevious"),
            KeyBindingSpec::new("up", "menu::SelectPrevious"),
            KeyBindingSpec::new("enter", "menu::Confirm"),
            KeyBindingSpec::new("ctrl-enter", "menu::SecondaryConfirm"),
            KeyBindingSpec::new("cmd-enter", "menu::SecondaryConfirm"),
            KeyBindingSpec::new("cmd-escape", "menu::Cancel"),
            KeyBindingSpec::new("ctrl-escape", "menu::Cancel"),
            KeyBindingSpec::new("ctrl-c", "menu::Cancel"),
            KeyBindingSpec::new("escape", "menu::Cancel"),
            KeyBindingSpec::new("alt-shift-enter", "menu::Restart"),
            KeyBindingSpec::new("cmd-shift-w", "workspace::CloseWindow"),
            KeyBindingSpec::new("shift-escape", "workspace::CloseActiveDock"),
            KeyBindingSpec::new("cmd-shift-f12", "workspace::ToggleZoom"),
            KeyBindingSpec::new("cmd-=", "intellied::IncreaseBufferFontSize"),
            KeyBindingSpec::new("cmd-+", "intellied::IncreaseBufferFontSize"),
            KeyBindingSpec::new("cmd--", "intellied::DecreaseBufferFontSize"),
            KeyBindingSpec::new("cmd-q", "intellied::Quit"),
            KeyBindingSpec::new("cmd-h", "intellied::Hide"),
            KeyBindingSpec::new("alt-cmd-h", "intellied::HideOthers"),
            KeyBindingSpec::new("cmd-m", "intellied::Minimize"),
            KeyBindingSpec::new("ctrl-cmd-l", "lsp_tool::ToggleMenu"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("menu"),
        false,
        [KeyBindingSpec::new("right", "menu::SelectChild"), KeyBindingSpec::new("left", "menu::SelectParent")],
    );
    add_bindings(
        &mut keymap,
        Some("Editor"),
        true,
        [
            KeyBindingSpec::new("escape", "editor::Cancel"),
            KeyBindingSpec::new("shift-backspace", "editor::Backspace"),
            KeyBindingSpec::new("ctrl-h", "editor::Backspace"),
            KeyBindingSpec::new("backspace", "editor::Backspace"),
            KeyBindingSpec::new("ctrl-d", "editor::Delete"),
            KeyBindingSpec::new("delete", "editor::Delete"),
            KeyBindingSpec::new("tab", "editor::Tab"),
            KeyBindingSpec::new("shift-tab", "editor::Backtab"),
            // KeyBindingSpec::new("ctrl-t", "editor::Transpose"),
            // KeyBindingSpec::new("ctrl-k", "editor::KillRingCut"),
            // KeyBindingSpec::new("ctrl-y", "editor::KillRingYank"),
            // KeyBindingSpec::new("cmd-k cmd-q", "editor::Rewrap"),
            // KeyBindingSpec::new("cmd-k q", "editor::Rewrap"),
            KeyBindingSpec::new("cmd-backspace", "editor::DeleteLine"),
            KeyBindingSpec::new("cmd-delete", "editor::DeleteToEndOfLine"),
            KeyBindingSpec::new("alt-backspace", "editor::DeleteToPreviousWordStart")
                .with_input(json!({"ignore_newlines": false, "ignore_brackets": false})),
            KeyBindingSpec::new("ctrl-w", "editor::DeleteToPreviousWordStart")
                .with_input(json!({"ignore_newlines": false, "ignore_brackets": false})),
            KeyBindingSpec::new("alt-delete", "editor::DeleteToNextWordEnd")
                .with_input(json!({"ignore_newlines": false, "ignore_brackets": false})),
            KeyBindingSpec::new("cmd-x", "editor::Cut"),
            KeyBindingSpec::new("cmd-c", "editor::Copy"),
            KeyBindingSpec::new("cmd-v", "editor::Paste"),
            KeyBindingSpec::new("cmd-z", "editor::Undo"),
            KeyBindingSpec::new("cmd-shift-z", "editor::Redo"),
            KeyBindingSpec::new("up", "editor::MoveUp"),
            KeyBindingSpec::new("ctrl-up", "editor::MoveToStartOfParagraph"),
            KeyBindingSpec::new("pageup", "editor::MovePageUp"),
            KeyBindingSpec::new("shift-pageup", "editor::SelectPageUp"),
            KeyBindingSpec::new("cmd-pageup", "editor::PageUp"),
            KeyBindingSpec::new("ctrl-pageup", "editor::LineUp"),
            KeyBindingSpec::new("down", "editor::MoveDown"),
            KeyBindingSpec::new("ctrl-down", "editor::MoveToEndOfParagraph"),
            KeyBindingSpec::new("pagedown", "editor::MovePageDown"),
            KeyBindingSpec::new("shift-pagedown", "editor::SelectPageDown"),
            KeyBindingSpec::new("cmd-pagedown", "editor::PageDown"),
            KeyBindingSpec::new("ctrl-pagedown", "editor::LineDown"),
            KeyBindingSpec::new("ctrl-p", "editor::MoveUp"),
            KeyBindingSpec::new("ctrl-n", "editor::MoveDown"),
            KeyBindingSpec::new("ctrl-b", "editor::MoveLeft"),
            KeyBindingSpec::new("left", "editor::MoveLeft"),
            KeyBindingSpec::new("ctrl-f", "editor::MoveRight"),
            KeyBindingSpec::new("right", "editor::MoveRight"),
            KeyBindingSpec::new("ctrl-l", "editor::ScrollCursorCenter"),
            KeyBindingSpec::new("alt-left", "editor::MoveToPreviousWordStart"),
            KeyBindingSpec::new("alt-right", "editor::MoveToNextWordEnd"),
            KeyBindingSpec::new("cmd-left", "editor::MoveToBeginningOfLine")
                .with_input(json!({"stop_at_soft_wraps": true, "stop_at_indent": true})),
            KeyBindingSpec::new("ctrl-a", "editor::MoveToBeginningOfLine")
                .with_input(json!({"stop_at_soft_wraps": false, "stop_at_indent": true})),
            KeyBindingSpec::new("home", "editor::MoveToBeginningOfLine")
                .with_input(json!({"stop_at_soft_wraps": true, "stop_at_indent": true})),
            KeyBindingSpec::new("cmd-right", "editor::MoveToEndOfLine").with_input(json!({"stop_at_soft_wraps": true})),
            KeyBindingSpec::new("ctrl-e", "editor::MoveToEndOfLine").with_input(json!({"stop_at_soft_wraps": false})),
            KeyBindingSpec::new("end", "editor::MoveToEndOfLine").with_input(json!({"stop_at_soft_wraps": true})),
            KeyBindingSpec::new("cmd-up", "editor::MoveToBeginning"),
            KeyBindingSpec::new("cmd-down", "editor::MoveToEnd"),
            KeyBindingSpec::new("cmd-home", "editor::MoveToBeginning"),
            KeyBindingSpec::new("cmd-end", "editor::MoveToEnd"),
            KeyBindingSpec::new("shift-up", "editor::SelectUp"),
            KeyBindingSpec::new("ctrl-shift-p", "editor::SelectUp"),
            KeyBindingSpec::new("shift-down", "editor::SelectDown"),
            KeyBindingSpec::new("ctrl-shift-n", "editor::SelectDown"),
            KeyBindingSpec::new("shift-left", "editor::SelectLeft"),
            KeyBindingSpec::new("ctrl-shift-b", "editor::SelectLeft"),
            KeyBindingSpec::new("shift-right", "editor::SelectRight"),
            KeyBindingSpec::new("ctrl-shift-f", "editor::SelectRight"),
            KeyBindingSpec::new("alt-shift-left", "editor::SelectToPreviousWordStart"),
            KeyBindingSpec::new("alt-shift-right", "editor::SelectToNextWordEnd"),
            KeyBindingSpec::new("ctrl-shift-up", "editor::SelectToStartOfParagraph"),
            KeyBindingSpec::new("ctrl-shift-down", "editor::SelectToEndOfParagraph"),
            KeyBindingSpec::new("cmd-shift-up", "editor::SelectToBeginning"),
            KeyBindingSpec::new("cmd-shift-down", "editor::SelectToEnd"),
            KeyBindingSpec::new("cmd-a", "editor::SelectAll"),
            KeyBindingSpec::new("cmd-alt-l", "editor::Format"),
            KeyBindingSpec::new("ctrl-alt-o", "editor::OrganizeImports"),
            KeyBindingSpec::new("cmd-shift-left", "editor::SelectToBeginningOfLine")
                .with_input(json!({"stop_at_soft_wraps": true, "stop_at_indent": true})),
            KeyBindingSpec::new("shift-home", "editor::SelectToBeginningOfLine")
                .with_input(json!({"stop_at_soft_wraps": true, "stop_at_indent": true})),
            KeyBindingSpec::new("ctrl-shift-a", "editor::SelectToBeginningOfLine")
                .with_input(json!({"stop_at_soft_wraps": true, "stop_at_indent": true})),
            KeyBindingSpec::new("cmd-shift-right", "editor::SelectToEndOfLine")
                .with_input(json!({"stop_at_soft_wraps": true})),
            KeyBindingSpec::new("shift-end", "editor::SelectToEndOfLine")
                .with_input(json!({"stop_at_soft_wraps": true})),
            KeyBindingSpec::new("ctrl-shift-e", "editor::SelectToEndOfLine")
                .with_input(json!({"stop_at_soft_wraps": true})),
            KeyBindingSpec::new("ctrl-v", "editor::MovePageDown").with_input(json!({"center_cursor": true})),
            KeyBindingSpec::new("ctrl-shift-v", "editor::MovePageUp").with_input(json!({"center_cursor": true})),
            KeyBindingSpec::new("ctrl-cmd-space", "editor::ShowCharacterPalette"),
            KeyBindingSpec::new("cmd-'", "editor::ToggleSelectedDiffHunks"),
            KeyBindingSpec::new("cmd-\"", "editor::ExpandAllDiffHunks"),
            // KeyBindingSpec::new("cmd-alt-g b", "git::Blame"),
            // KeyBindingSpec::new("cmd-alt-g m", "git::OpenModifiedFiles"),
            KeyBindingSpec::new("ctrl-f12", "editor::GoToDeclaration"),
            KeyBindingSpec::new("alt-ctrl-f12", "editor::GoToDeclarationSplit"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && mode == full"),
        true,
        [
            // Before `shift-f6`, so that menus keep showing IntelliJ's shortcut.
            KeyBindingSpec::new("ctrl-n", "editor::Rename"),
            KeyBindingSpec::new("shift-enter", "editor::Newline"),
            KeyBindingSpec::new("enter", "editor::Newline"),
            KeyBindingSpec::new("cmd-enter", "editor::NewlineBelow"),
            KeyBindingSpec::new("cmd-shift-enter", "editor::NewlineAbove"),
            // KeyBindingSpec::new("cmd-k z", "editor::ToggleSoftWrap"),
            KeyBindingSpec::new("cmd-f", "buffer_search::Deploy"),
            KeyBindingSpec::new("cmd-r", "buffer_search::Deploy").with_input(json!({"replace_enabled": true})),
            KeyBindingSpec::new("cmd-alt-e", "editor::SelectEnclosingSymbol"),
            KeyBindingSpec::new("alt-enter", "editor::ToggleCodeActions"),
            KeyBindingSpec::new("cmd-alt-enter", "editor::NewlineAbove"),
            KeyBindingSpec::new("alt-cmd-f", "text_finder::Toggle"),
            KeyBindingSpec::new("cmd-shift-up", "editor::MoveStatementUp"),
            KeyBindingSpec::new("cmd-shift-down", "editor::MoveStatementDown"),
            KeyBindingSpec::new("ctrl-shift-up", "editor::GoToPreviousMethod"),
            KeyBindingSpec::new("ctrl-shift-down", "editor::GoToNextMethod"),
            KeyBindingSpec::new("alt-pageup", "editor::AddSelectionAbove").with_input(json!({"skip_soft_wrap": true})),
            KeyBindingSpec::new("alt-pagedown", "editor::AddSelectionBelow")
                .with_input(json!({"skip_soft_wrap": true})),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && multibuffer"),
        true,
        [
            KeyBindingSpec::new("cmd-up", "editor::MoveToStartOfExcerpt"),
            KeyBindingSpec::new("cmd-down", "editor::MoveToStartOfNextExcerpt"),
            KeyBindingSpec::new("cmd-shift-up", "editor::SelectToStartOfExcerpt"),
            KeyBindingSpec::new("cmd-shift-down", "editor::SelectToStartOfNextExcerpt"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && mode == auto_height"),
        true,
        [
            KeyBindingSpec::new("ctrl-enter", "editor::Newline"),
            KeyBindingSpec::new("shift-enter", "editor::Newline"),
            KeyBindingSpec::new("ctrl-shift-enter", "editor::NewlineBelow"),
        ],
    );
    add_bindings(&mut keymap, Some("Markdown"), true, [KeyBindingSpec::new("cmd-c", "markdown::Copy")]);
    add_bindings(
        &mut keymap,
        Some("Editor"),
        true,
        [
            KeyBindingSpec::new("cmd-alt-z", "git::Restore"),
            KeyBindingSpec::new("cmd-alt-y", "git::ToggleStaged"),
            KeyBindingSpec::new("cmd-y", "git::StageAndNext"),
            KeyBindingSpec::new("cmd-shift-y", "git::UnstageAndNext"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("BufferSearchBar"),
        true,
        [
            KeyBindingSpec::new("escape", "buffer_search::Dismiss"),
            KeyBindingSpec::new("tab", "buffer_search::FocusEditor"),
            KeyBindingSpec::new("enter", "search::SelectNextMatch"),
            KeyBindingSpec::new("shift-enter", "search::SelectPreviousMatch"),
            KeyBindingSpec::new("cmd-shift-enter", "editor::ToggleFoldAll"),
            KeyBindingSpec::new("alt-enter", "search::SelectAllMatches"),
            KeyBindingSpec::new("cmd-f", "search::FocusSearch"),
            KeyBindingSpec::new("cmd-alt-l", "search::ToggleSelection"),
            KeyBindingSpec::new("alt-cmd-f", "text_finder::Toggle"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("BufferSearchBar && in_replace > Editor"),
        true,
        [KeyBindingSpec::new("enter", "search::ReplaceNext"), KeyBindingSpec::new("cmd-enter", "search::ReplaceAll")],
    );
    add_bindings(
        &mut keymap,
        Some("BufferSearchBar && !in_replace > Editor"),
        true,
        [
            KeyBindingSpec::new("ctrl-enter", "editor::Newline"),
            KeyBindingSpec::new("shift-enter", "search::SelectPreviousMatch"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("BufferSearchBar && !in_replace > Editor"),
        false,
        [
            KeyBindingSpec::new("up", "search::PreviousHistoryQuery"),
            KeyBindingSpec::new("down", "search::NextHistoryQuery"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("BufferSearchBar || ProjectSearchBar"),
        true,
        [KeyBindingSpec::new("ctrl-enter", "editor::Newline")],
    );
    add_bindings(
        &mut keymap,
        Some("ProjectSearchBar"),
        true,
        [
            KeyBindingSpec::new("escape", "project_search::ToggleFocus"),
            KeyBindingSpec::new("cmd-shift-j", "project_search::ToggleFilters"),
            KeyBindingSpec::new("cmd-shift-enter", "project_search::ToggleAllSearchResults"),
            KeyBindingSpec::new("cmd-shift-f", "search::FocusSearch"),
            KeyBindingSpec::new("cmd-shift-h", "search::ToggleReplace"),
            KeyBindingSpec::new("alt-cmd-g", "search::ToggleRegex"),
            KeyBindingSpec::new("alt-cmd-x", "search::ToggleRegex"),
            KeyBindingSpec::new("alt-cmd-f", "project_search::OpenTextFinder"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("ProjectSearchBar > Editor"),
        false,
        [
            KeyBindingSpec::new("up", "search::PreviousHistoryQuery"),
            KeyBindingSpec::new("down", "search::NextHistoryQuery"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("ProjectSearchBar && in_replace > Editor"),
        true,
        [KeyBindingSpec::new("enter", "search::ReplaceNext"), KeyBindingSpec::new("cmd-enter", "search::ReplaceAll")],
    );
    add_bindings(
        &mut keymap,
        Some("ProjectSearchBar && !in_replace > Editor"),
        false,
        [KeyBindingSpec::new("ctrl-enter", "editor::Newline")],
    );
    add_bindings(
        &mut keymap,
        Some("ProjectSearchView"),
        true,
        [
            KeyBindingSpec::new("escape", "project_search::ToggleFocus"),
            KeyBindingSpec::new("cmd-shift-j", "project_search::ToggleFilters"),
            KeyBindingSpec::new("cmd-shift-enter", "project_search::ToggleAllSearchResults"),
            KeyBindingSpec::new("cmd-shift-h", "search::ToggleReplace"),
            KeyBindingSpec::new("alt-cmd-g", "search::ToggleRegex"),
            KeyBindingSpec::new("alt-cmd-x", "search::ToggleRegex"),
            KeyBindingSpec::new("alt-cmd-f", "project_search::OpenTextFinder"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Pane"),
        true,
        [
            KeyBindingSpec::new("alt-cmd-left", "pane::ActivatePreviousItem"),
            KeyBindingSpec::new("cmd-{", "pane::ActivatePreviousItem"),
            KeyBindingSpec::new("alt-cmd-right", "pane::ActivateNextItem"),
            KeyBindingSpec::new("cmd-}", "pane::ActivateNextItem"),
            KeyBindingSpec::new("ctrl-shift-pageup", "pane::SwapItemLeft"),
            KeyBindingSpec::new("ctrl-shift-pagedown", "pane::SwapItemRight"),
            KeyBindingSpec::new("cmd-w", "pane::CloseActiveItem").with_input(json!({"close_pinned": false})),
            KeyBindingSpec::new("alt-cmd-t", "pane::CloseOtherItems").with_input(json!({"close_pinned": false})),
            KeyBindingSpec::new("ctrl-alt-cmd-w", "workspace::CloseInactiveTabsAndPanes"),
            KeyBindingSpec::new("cmd-f", "project_search::ToggleFocus"),
            KeyBindingSpec::new("cmd-g", "search::SelectNextMatch"),
            KeyBindingSpec::new("cmd-shift-g", "search::SelectPreviousMatch"),
            KeyBindingSpec::new("cmd-shift-h", "search::ToggleReplace"),
            KeyBindingSpec::new("cmd-alt-l", "search::ToggleSelection"),
            KeyBindingSpec::new("alt-enter", "search::SelectAllMatches"),
            KeyBindingSpec::new("alt-cmd-c", "search::ToggleCaseSensitive"),
            KeyBindingSpec::new("alt-cmd-w", "search::ToggleWholeWord"),
            KeyBindingSpec::new("alt-cmd-x", "search::ToggleRegex"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor"),
        true,
        [
            KeyBindingSpec::new("cmd-[", "editor::Outdent"),
            KeyBindingSpec::new("cmd-]", "editor::Indent"),
            KeyBindingSpec::new("cmd-ctrl-p", "editor::AddSelectionAbove").with_input(json!({"skip_soft_wrap": false})),
            KeyBindingSpec::new("cmd-alt-up", "editor::AddSelectionAbove").with_input(json!({"skip_soft_wrap": true})),
            KeyBindingSpec::new("cmd-ctrl-n", "editor::AddSelectionBelow").with_input(json!({"skip_soft_wrap": false})),
            KeyBindingSpec::new("cmd-alt-down", "editor::AddSelectionBelow")
                .with_input(json!({"skip_soft_wrap": true})),
            KeyBindingSpec::new("alt-up", "editor::SelectLargerSyntaxNode"),
            KeyBindingSpec::new("alt-down", "editor::SelectSmallerSyntaxNode"),
            KeyBindingSpec::new("alt-shift-up", "editor::MoveLineUp"),
            KeyBindingSpec::new("alt-shift-down", "editor::MoveLineDown"),
            KeyBindingSpec::new("cmd-ctrl-left", "editor::SelectSmallerSyntaxNode"),
            KeyBindingSpec::new("cmd-ctrl-right", "editor::SelectLargerSyntaxNode"),
            KeyBindingSpec::new("cmd-ctrl-up", "editor::SelectPreviousSyntaxNode"),
            KeyBindingSpec::new("ctrl-shift-right", "editor::SelectLargerSyntaxNode"),
            KeyBindingSpec::new("ctrl-shift-left", "editor::SelectSmallerSyntaxNode"),
            KeyBindingSpec::new("cmd-ctrl-down", "editor::SelectNextSyntaxNode"),
            KeyBindingSpec::new("cmd-d", "editor::DuplicateLineDown"),
            KeyBindingSpec::new("ctrl-g", "editor::SelectNext").with_input(json!({"replace_newest": false})),
            KeyBindingSpec::new("cmd-ctrl-g", "editor::SelectAllMatches"),
            KeyBindingSpec::new("cmd-/", "editor::ToggleComments")
                .with_input(json!({"advance_downwards": false, "comment_empty_lines": true})),
            // KeyBindingSpec::new("cmd-k cmd-/", "editor::ToggleBlockComments"),
            KeyBindingSpec::new("cmd-alt-/", "editor::ToggleBlockComments"),
            KeyBindingSpec::new("f2", "editor::GoToDiagnostic")
                .with_input(json!({"severity": {"min": "hint", "max": "error"}})),
            KeyBindingSpec::new("shift-f2", "editor::GoToPreviousDiagnostic")
                .with_input(json!({"severity": {"min": "hint", "max": "error"}})),
            KeyBindingSpec::new("shift-f6", "editor::Rename"),
            KeyBindingSpec::new("cmd-b", "editor::GoToDefinition"),
            KeyBindingSpec::new("cmd-shift-b", "editor::GoToTypeDefinition"),
            KeyBindingSpec::new("cmd-alt-b", "editor::GoToImplementation"),
            KeyBindingSpec::new("alt-f7", "editor::FindAllReferences"),
            KeyBindingSpec::new("cmd-|", "editor::MoveToEnclosingBracket"),
            KeyBindingSpec::new("ctrl-m", "editor::MoveToEnclosingBracket"),
            KeyBindingSpec::new("cmd--", "editor::Fold"),
            KeyBindingSpec::new("cmd-_", "editor::FoldAll"),
            KeyBindingSpec::new("cmd-=", "editor::UnfoldLines"),
            KeyBindingSpec::new("cmd-+", "editor::UnfoldAll"),
            KeyBindingSpec::new("ctrl-space", "editor::ShowCompletions"),
            KeyBindingSpec::new("ctrl-shift-space", "editor::ShowWordCompletions"),
            // KeyBindingSpec::new("cmd-k r", "editor::RevealInFileManager"),
            // KeyBindingSpec::new("cmd-k p", "workspace::CopyPath"),
            KeyBindingSpec::new("cmd-\\", "pane::SplitRight"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor"),
        true,
        [
            // KeyBindingSpec::new("cmd-k v", "preview::OpenPreviewToTheSide"),
            KeyBindingSpec::new("cmd-shift-v", "preview::OpenPreview"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && mode == full"),
        true,
        [
            KeyBindingSpec::new("cmd-l", "go_to_line::Toggle"),
            KeyBindingSpec::new("cmd-shift-backspace", "editor::GoToPreviousChange"),
            KeyBindingSpec::new("cmd-shift-alt-backspace", "editor::GoToNextChange"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Pane"),
        true,
        [
            KeyBindingSpec::new("ctrl-1", "pane::ActivateItem").with_input(json!(0)),
            KeyBindingSpec::new("ctrl-2", "pane::ActivateItem").with_input(json!(1)),
            KeyBindingSpec::new("ctrl-3", "pane::ActivateItem").with_input(json!(2)),
            KeyBindingSpec::new("ctrl-4", "pane::ActivateItem").with_input(json!(3)),
            KeyBindingSpec::new("ctrl-5", "pane::ActivateItem").with_input(json!(4)),
            KeyBindingSpec::new("ctrl-6", "pane::ActivateItem").with_input(json!(5)),
            KeyBindingSpec::new("ctrl-7", "pane::ActivateItem").with_input(json!(6)),
            KeyBindingSpec::new("ctrl-8", "pane::ActivateItem").with_input(json!(7)),
            KeyBindingSpec::new("ctrl-9", "pane::ActivateItem").with_input(json!(8)),
            KeyBindingSpec::new("ctrl-0", "pane::ActivateLastItem"),
            KeyBindingSpec::new("cmd-shift-f", "pane::DeploySearch"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Workspace"),
        true,
        [
            KeyBindingSpec::new("f6", "workspace::FocusNextPart"),
            KeyBindingSpec::new("shift-f6", "workspace::FocusPreviousPart"),
            KeyBindingSpec::new("cmd-f6", "workspace::FocusNextPart"),
            KeyBindingSpec::new("fn-f", "intellied::ToggleFullScreen"),
            KeyBindingSpec::new("ctrl-cmd-f", "intellied::ToggleFullScreen"),
            KeyBindingSpec::new("cmd-o", "project_symbols::Toggle"),
            KeyBindingSpec::new("alt-cmd-o", "project_symbols::Toggle"),
            KeyBindingSpec::new("ctrl-r", "projects::OpenRecent"),
            KeyBindingSpec::new("cmd-ctrl-b", "git::Branch"),
            KeyBindingSpec::new("cmd-ctrl-w", "git::Worktree"),
            KeyBindingSpec::new("cmd-s", "workspace::Save"),
            KeyBindingSpec::new("alt-shift-enter", "toast::RunAction"),
            KeyBindingSpec::new("cmd-shift-s", "workspace::SaveAs"),
            KeyBindingSpec::new("cmd-shift-n", "workspace::NewWindow"),
            KeyBindingSpec::new("cmd-1", "project_panel::Toggle"),
            KeyBindingSpec::new("cmd-0", "git_panel::Toggle"),
            KeyBindingSpec::new("cmd-k", "git_panel::ToggleFocus"),
            KeyBindingSpec::new("cmd-7", "outline_panel::Toggle"),
            KeyBindingSpec::new("cmd-6", "diagnostics::Deploy"),
            KeyBindingSpec::new("cmd-9", "mode::GitHistory"),
            KeyBindingSpec::new("alt-shift-f12", "mode::Terminal"),
            KeyBindingSpec::new("cmd-`", "workspace::ToggleZoom"),
            KeyBindingSpec::new("alt-f12", "terminal_panel::ToggleShell"),
            KeyBindingSpec::new("ctrl-alt-0", "workspace::ResetActiveDockSize"),
            KeyBindingSpec::new("ctrl-alt--", "workspace::DecreaseActiveDockSize").with_input(json!({"px": 0})),
            KeyBindingSpec::new("ctrl-alt-=", "workspace::IncreaseActiveDockSize").with_input(json!({"px": 0})),
            KeyBindingSpec::new("ctrl-alt-)", "workspace::ResetOpenDocksSize"),
            KeyBindingSpec::new("ctrl-alt-_", "workspace::DecreaseOpenDocksSize").with_input(json!({"px": 0})),
            KeyBindingSpec::new("ctrl-alt-+", "workspace::IncreaseOpenDocksSize").with_input(json!({"px": 0})),
            KeyBindingSpec::new("cmd-shift-f", "pane::DeploySearch"),
            KeyBindingSpec::new("cmd-shift-r", "pane::DeploySearch").with_input(json!({"replace_enabled": true})),
            KeyBindingSpec::new("cmd-shift-t", "pane::ReopenClosedItem"),
            KeyBindingSpec::new("cmd-t", "git::Pull"),
            KeyBindingSpec::new("cmd-shift-k", "git::Push"),
            KeyBindingSpec::new("cmd-e", "tab_switcher::Toggle"),
            KeyBindingSpec::new("cmd-shift-o", "file_finder::Toggle"),
            KeyBindingSpec::new("ctrl-shift-tab", "tab_switcher::Toggle").with_input(json!({"select_last": true})),
            KeyBindingSpec::new("ctrl-tab", "tab_switcher::Toggle"),
            KeyBindingSpec::new("cmd-shift-a", "command_palette::Toggle"),
            KeyBindingSpec::new("cmd-w", "pane::CloseActiveItem").with_input(json!({"close_pinned": false})),
            KeyBindingSpec::new("ctrl-alt-w", "workspace::CloseActiveDock"),
        ],
    );
    // A mode's key leaves it again, like a tool window's.
    add_bindings(
        &mut keymap,
        Some("Workspace && workspace_mode == git_history"),
        true,
        [KeyBindingSpec::new("cmd-9", "mode::Editor")],
    );
    add_bindings(
        &mut keymap,
        Some("Workspace && workspace_mode == terminal"),
        true,
        [KeyBindingSpec::new("alt-shift-f12", "mode::Editor")],
    );
    add_bindings(
        &mut keymap,
        Some("Workspace && !Terminal"),
        true,
        [KeyBindingSpec::new("cmd-n", "workspace::NewFile")],
    );
    add_bindings(
        &mut keymap,
        Some("Editor"),
        true,
        [
            KeyBindingSpec::new("cmd-u", "editor::UndoSelection"),
            KeyBindingSpec::new("cmd-shift-u", "editor::RedoSelection"),
            KeyBindingSpec::new("ctrl-shift-j", "editor::JoinLines"),
            KeyBindingSpec::new("ctrl-j", "editor::Hover"),
            KeyBindingSpec::new("ctrl-alt-backspace", "editor::DeleteToPreviousSubwordStart"),
            KeyBindingSpec::new("ctrl-alt-h", "editor::DeleteToPreviousSubwordStart"),
            KeyBindingSpec::new("ctrl-alt-delete", "editor::DeleteToNextSubwordEnd"),
            KeyBindingSpec::new("ctrl-alt-d", "editor::DeleteToNextSubwordEnd"),
            KeyBindingSpec::new("ctrl-alt-left", "editor::MoveToPreviousSubwordStart"),
            KeyBindingSpec::new("ctrl-alt-b", "editor::MoveToPreviousSubwordStart"),
            KeyBindingSpec::new("ctrl-alt-right", "editor::MoveToNextSubwordEnd"),
            KeyBindingSpec::new("ctrl-alt-f", "editor::MoveToNextSubwordEnd"),
            KeyBindingSpec::new("ctrl-alt-shift-left", "editor::SelectToPreviousSubwordStart"),
            KeyBindingSpec::new("ctrl-alt-shift-b", "editor::SelectToPreviousSubwordStart"),
            KeyBindingSpec::new("ctrl-alt-shift-right", "editor::SelectToNextSubwordEnd"),
            KeyBindingSpec::new("ctrl-alt-shift-f", "editor::SelectToNextSubwordEnd"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && renaming"),
        true,
        [KeyBindingSpec::new("enter", "editor::ConfirmRename")],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && rename_review"),
        true,
        [
            KeyBindingSpec::new("cmd-s", "editor::ApplyRename"),
            KeyBindingSpec::new("backspace", "editor::ToggleRenameUsage"),
            KeyBindingSpec::new("shift-backspace", "editor::ToggleRenameFile"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && showing_completions"),
        true,
        [
            KeyBindingSpec::new("enter", "editor::ConfirmCompletion"),
            KeyBindingSpec::new("shift-enter", "editor::ConfirmCompletionReplace"),
            KeyBindingSpec::new("tab", "editor::ComposeCompletion"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && in_snippet && has_next_tabstop && !showing_completions"),
        true,
        [KeyBindingSpec::new("tab", "editor::NextSnippetTabstop")],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && in_snippet && has_previous_tabstop && !showing_completions"),
        true,
        [KeyBindingSpec::new("shift-tab", "editor::PreviousSnippetTabstop")],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && showing_code_actions"),
        true,
        [KeyBindingSpec::new("enter", "editor::ConfirmCodeAction")],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && (showing_code_actions || showing_completions)"),
        true,
        [
            KeyBindingSpec::new("up", "editor::ContextMenuPrevious"),
            KeyBindingSpec::new("ctrl-p", "editor::ContextMenuPrevious"),
            KeyBindingSpec::new("down", "editor::ContextMenuNext"),
            KeyBindingSpec::new("ctrl-n", "editor::ContextMenuNext"),
            KeyBindingSpec::new("pageup", "editor::ContextMenuFirst"),
            KeyBindingSpec::new("pagedown", "editor::ContextMenuLast"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor && mode == full"),
        true,
        [
            KeyBindingSpec::new("shift-enter", "editor::ExpandExcerpts"),
            KeyBindingSpec::new("alt-f1", "pane::RevealInProjectPanel"),
            KeyBindingSpec::new("ctrl-alt-shift-down", "editor::GoToHunk"),
            KeyBindingSpec::new("ctrl-alt-shift-up", "editor::GoToPreviousHunk"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("ProjectSearchBar && !in_replace"),
        true,
        [KeyBindingSpec::new("cmd-enter", "project_search::SearchInNew")],
    );
    add_bindings(
        &mut keymap,
        Some("OutlinePanel && not_editing"),
        true,
        [
            KeyBindingSpec::new("escape", "menu::Cancel"),
            KeyBindingSpec::new("left", "outline_panel::CollapseSelectedEntry"),
            KeyBindingSpec::new("right", "outline_panel::ExpandSelectedEntry"),
            KeyBindingSpec::new("cmd-alt-c", "workspace::CopyPath"),
            KeyBindingSpec::new("alt-cmd-shift-c", "workspace::CopyRelativePath"),
            KeyBindingSpec::new("alt-cmd-r", "outline_panel::RevealInFileManager"),
            KeyBindingSpec::new("space", "outline_panel::OpenSelectedEntry"),
            KeyBindingSpec::new("shift-down", "menu::SelectNext"),
            KeyBindingSpec::new("shift-up", "menu::SelectPrevious"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("ProjectPanel"),
        true,
        [
            KeyBindingSpec::new("left", "project_panel::CollapseSelectedEntry"),
            KeyBindingSpec::new("cmd-left", "project_panel::CollapseAllEntries"),
            KeyBindingSpec::new("right", "project_panel::ExpandSelectedEntry"),
            KeyBindingSpec::new("cmd-right", "project_panel::ExpandAllEntries"),
            KeyBindingSpec::new("cmd-n", "project_panel::NewFile"),
            KeyBindingSpec::new("cmd-d", "project_panel::Duplicate"),
            KeyBindingSpec::new("alt-cmd-n", "project_panel::NewDirectory"),
            KeyBindingSpec::new("cmd-x", "project_panel::Cut"),
            KeyBindingSpec::new("cmd-c", "project_panel::Copy"),
            KeyBindingSpec::new("cmd-v", "project_panel::Paste"),
            KeyBindingSpec::new("cmd-alt-c", "workspace::CopyPath"),
            KeyBindingSpec::new("alt-cmd-shift-c", "workspace::CopyRelativePath"),
            KeyBindingSpec::new("cmd-z", "project_panel::Undo"),
            KeyBindingSpec::new("cmd-shift-z", "project_panel::Redo"),
            KeyBindingSpec::new("enter", "project_panel::Open"),
            KeyBindingSpec::new("shift-f6", "project_panel::Rename"),
            KeyBindingSpec::new("f4", "project_panel::Open"),
            KeyBindingSpec::new("cmd-shift-c", "workspace::CopyPath"),
            KeyBindingSpec::new("backspace", "project_panel::Delete").with_input(json!({"skip_prompt": false})),
            KeyBindingSpec::new("delete", "project_panel::Delete").with_input(json!({"skip_prompt": false})),
            KeyBindingSpec::new("cmd-backspace", "project_panel::Delete").with_input(json!({"skip_prompt": true})),
            KeyBindingSpec::new("cmd-delete", "project_panel::Delete").with_input(json!({"skip_prompt": true})),
            KeyBindingSpec::new("alt-cmd-r", "project_panel::RevealInFileManager"),
            KeyBindingSpec::new("ctrl-shift-enter", "workspace::OpenWithSystem"),
            KeyBindingSpec::new("alt-d", "project_panel::CompareMarkedFiles"),
            KeyBindingSpec::new("cmd-alt-shift-f", "project_panel::NewSearchInDirectory"),
            KeyBindingSpec::new("shift-f10", "project_panel::OpenContextMenu"),
            KeyBindingSpec::new("shift-down", "menu::SelectNext"),
            KeyBindingSpec::new("shift-up", "menu::SelectPrevious"),
            KeyBindingSpec::new("escape", "menu::Cancel"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("ProjectPanel && not_editing"),
        true,
        [KeyBindingSpec::new("space", "project_panel::Open")],
    );
    add_bindings(
        &mut keymap,
        Some("GitPanel && ChangesList && !GitBranchSelector"),
        true,
        [
            KeyBindingSpec::new("up", "menu::SelectPrevious"),
            KeyBindingSpec::new("down", "menu::SelectNext"),
            KeyBindingSpec::new("shift-up", "menu::SelectPrevious"),
            KeyBindingSpec::new("shift-down", "menu::SelectNext"),
            KeyBindingSpec::new("enter", "menu::Confirm"),
            KeyBindingSpec::new("escape", "menu::Cancel"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("GitPanel && ChangesList && !GitBranchSelector"),
        true,
        [
            KeyBindingSpec::new("up", "git_panel::PreviousEntry"),
            KeyBindingSpec::new("down", "git_panel::NextEntry"),
            KeyBindingSpec::new("cmd-up", "git_panel::FirstEntry"),
            KeyBindingSpec::new("cmd-down", "git_panel::LastEntry"),
            KeyBindingSpec::new("left", "git_panel::CollapseSelectedEntry"),
            KeyBindingSpec::new("right", "git_panel::ExpandSelectedEntry"),
            KeyBindingSpec::new("cmd-alt-y", "git::ToggleStaged"),
            KeyBindingSpec::new("space", "git::ToggleStaged"),
            KeyBindingSpec::new("shift-space", "git::StageRange"),
            KeyBindingSpec::new("cmd-y", "git::StageFile"),
            KeyBindingSpec::new("cmd-shift-y", "git::UnstageFile"),
            KeyBindingSpec::new("cmd-shift-m", "git_panel::MoveToChangelist"),
            KeyBindingSpec::new("f2", "git_panel::EditChangelist"),
            KeyBindingSpec::new("cmd-alt-c", "workspace::CopyPath"),
            KeyBindingSpec::new("alt-cmd-shift-c", "workspace::CopyRelativePath"),
            KeyBindingSpec::new("alt-down", "git_panel::FocusEditor"),
            KeyBindingSpec::new("tab", "git_panel::FocusEditor"),
            KeyBindingSpec::new("shift-tab", "git_panel::FocusEditor"),
            KeyBindingSpec::new("backspace", "git::RestoreFile").with_input(json!({"skip_prompt": false})),
            KeyBindingSpec::new("delete", "git::RestoreFile").with_input(json!({"skip_prompt": false})),
            KeyBindingSpec::new("cmd-backspace", "git::RestoreFile").with_input(json!({"skip_prompt": true})),
            KeyBindingSpec::new("cmd-delete", "git::RestoreFile").with_input(json!({"skip_prompt": true})),
        ],
    );
    add_bindings(&mut keymap, Some("GitPanel && CommitEditor"), true, [KeyBindingSpec::new("escape", "git::Cancel")]);
    add_bindings(
        &mut keymap,
        Some("GitDiff > Editor"),
        true,
        [
            KeyBindingSpec::new("cmd-enter", "git::Commit"),
            KeyBindingSpec::new("cmd-shift-enter", "git::Amend"),
            KeyBindingSpec::new("cmd-ctrl-y", "git::StageAll"),
            KeyBindingSpec::new("cmd-ctrl-shift-y", "git::UnstageAll"),
            KeyBindingSpec::new("cmd-alt-z", "git::RestoreAndNext"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("CommitEditor > Editor && !showing_code_actions && !showing_completions"),
        true,
        [KeyBindingSpec::new("enter", "editor::Newline")],
    );
    add_bindings(
        &mut keymap,
        Some("CommitEditor > Editor"),
        true,
        [
            KeyBindingSpec::new("cmd-enter", "git::Commit"),
            KeyBindingSpec::new("cmd-shift-enter", "git::Amend"),
            KeyBindingSpec::new("tab", "git_panel::FocusChanges"),
            KeyBindingSpec::new("shift-tab", "git_panel::FocusChanges"),
            KeyBindingSpec::new("alt-up", "git_panel::FocusChanges"),
            KeyBindingSpec::new("alt-shift-escape", "git::ToggleFillCommitEditor"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("GitPanel"),
        true,
        [
            // KeyBindingSpec::new("ctrl-g ctrl-g", "git::Fetch"),
            // KeyBindingSpec::new("ctrl-g up", "git::Push"),
            // KeyBindingSpec::new("ctrl-g down", "git::Pull"),
            // KeyBindingSpec::new("ctrl-g shift-up", "git::ForcePush"),
            // KeyBindingSpec::new("ctrl-g d", "git::Diff"),
            // KeyBindingSpec::new("ctrl-g backspace", "git::RestoreTrackedFiles"),
            // KeyBindingSpec::new("ctrl-g shift-backspace", "git::DeleteUntrackedFiles"),
            KeyBindingSpec::new("cmd-ctrl-y", "git::StageAll"),
            KeyBindingSpec::new("cmd-ctrl-shift-y", "git::UnstageAll"),
            KeyBindingSpec::new("cmd-enter", "git::Commit"),
            KeyBindingSpec::new("cmd-shift-enter", "git::Amend"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("GitCommit > Editor && mode == auto_height && !showing_code_actions && !showing_completions"),
        true,
        [KeyBindingSpec::new("enter", "editor::Newline")],
    );
    add_bindings(
        &mut keymap,
        Some("GitCommit > Editor && mode == auto_height"),
        true,
        [
            KeyBindingSpec::new("escape", "menu::Cancel"),
            KeyBindingSpec::new("cmd-enter", "git::Commit"),
            KeyBindingSpec::new("cmd-shift-enter", "git::Amend"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Picker > Editor"),
        true,
        [
            KeyBindingSpec::new("escape", "menu::Cancel"),
            KeyBindingSpec::new("up", "menu::SelectPrevious"),
            KeyBindingSpec::new("down", "menu::SelectNext"),
            KeyBindingSpec::new("tab", "picker::ConfirmCompletion"),
            KeyBindingSpec::new("alt-enter", "picker::ConfirmInput").with_input(json!({"secondary": false})),
            KeyBindingSpec::new("cmd-alt-enter", "picker::ConfirmInput").with_input(json!({"secondary": true})),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("LspCommandSelector > Picker > Editor"),
        true,
        [KeyBindingSpec::new("tab", "lsp_command_selector::ToggleArgumentsFocus")],
    );
    add_bindings(
        &mut keymap,
        Some("FileFinder || (FileFinder > Picker > Editor)"),
        true,
        [KeyBindingSpec::new("cmd-shift-i", "search::ToggleIncludeIgnored")],
    );
    add_bindings(
        &mut keymap,
        Some("RecentProjects || (RecentProjects > Picker > Editor)"),
        true,
        [
            KeyBindingSpec::new("cmd-shift-a", "workspace::AddFolderToProject"),
            KeyBindingSpec::new("shift-backspace", "recent_projects::RemoveSelected"),
            KeyBindingSpec::new("cmd-shift-enter", "recent_projects::AddToWorkspace"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("TabSwitcher"),
        true,
        [
            KeyBindingSpec::new("ctrl-shift-tab", "menu::SelectPrevious"),
            KeyBindingSpec::new("ctrl-up", "menu::SelectPrevious"),
            KeyBindingSpec::new("ctrl-down", "menu::SelectNext"),
            KeyBindingSpec::new("ctrl-backspace", "tab_switcher::CloseSelectedItem"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("StashList || (StashList > Picker > Editor)"),
        true,
        [
            KeyBindingSpec::new("ctrl-shift-backspace", "stash_picker::DropStashItem"),
            KeyBindingSpec::new("ctrl-shift-v", "stash_picker::ShowStashItem"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Terminal"),
        true,
        [
            KeyBindingSpec::new("ctrl-cmd-space", "terminal::ShowCharacterPalette"),
            KeyBindingSpec::new("cmd-c", "terminal::Copy"),
            KeyBindingSpec::new("cmd-v", "terminal::Paste"),
            KeyBindingSpec::new("ctrl-cmd-v", "terminal::PasteText"),
            KeyBindingSpec::new("cmd-f", "buffer_search::Deploy"),
            KeyBindingSpec::new("cmd-a", "editor::SelectAll"),
            KeyBindingSpec::new("cmd-k", "terminal::Clear"),
            KeyBindingSpec::new("cmd-n", "workspace::NewTerminal"),
            KeyBindingSpec::new("cmd-backspace", "terminal::SendKeystroke").with_input(json!("ctrl-u")),
            KeyBindingSpec::new("alt-delete", "terminal::SendText").with_input(json!("\u{001b}d")),
            KeyBindingSpec::new("cmd-delete", "terminal::SendKeystroke").with_input(json!("ctrl-k")),
            KeyBindingSpec::new("cmd-right", "terminal::SendKeystroke").with_input(json!("ctrl-e")),
            KeyBindingSpec::new("cmd-left", "terminal::SendKeystroke").with_input(json!("ctrl-a")),
            KeyBindingSpec::new("alt-left", "terminal::SendText").with_input(json!("\u{001b}b")),
            KeyBindingSpec::new("alt-right", "terminal::SendText").with_input(json!("\u{001b}f")),
            KeyBindingSpec::new("alt-b", "terminal::SendText").with_input(json!("\u{001b}b")),
            KeyBindingSpec::new("alt-f", "terminal::SendText").with_input(json!("\u{001b}f")),
            KeyBindingSpec::new("ctrl-delete", "terminal::SendText").with_input(json!("\u{001b}[3;5~")),
            KeyBindingSpec::new("up", "terminal::SendKeystroke").with_input(json!("up")),
            KeyBindingSpec::new("pageup", "terminal::SendKeystroke").with_input(json!("pageup")),
            KeyBindingSpec::new("down", "terminal::SendKeystroke").with_input(json!("down")),
            KeyBindingSpec::new("pagedown", "terminal::SendKeystroke").with_input(json!("pagedown")),
            KeyBindingSpec::new("escape", "terminal::SendKeystroke").with_input(json!("escape")),
            KeyBindingSpec::new("enter", "terminal::SendKeystroke").with_input(json!("enter")),
            KeyBindingSpec::new("ctrl-c", "terminal::SendKeystroke").with_input(json!("ctrl-c")),
            KeyBindingSpec::new("ctrl-r", "terminal::SendKeystroke").with_input(json!("ctrl-r")),
            KeyBindingSpec::new("ctrl-backspace", "terminal::SendKeystroke").with_input(json!("ctrl-w")),
            KeyBindingSpec::new("shift-pageup", "terminal::ScrollPageUp"),
            KeyBindingSpec::new("cmd-up", "terminal::ScrollPageUp"),
            KeyBindingSpec::new("shift-pagedown", "terminal::ScrollPageDown"),
            KeyBindingSpec::new("cmd-down", "terminal::ScrollPageDown"),
            KeyBindingSpec::new("shift-up", "terminal::ScrollLineUp"),
            KeyBindingSpec::new("shift-down", "terminal::ScrollLineDown"),
            KeyBindingSpec::new("shift-home", "terminal::ScrollToTop"),
            KeyBindingSpec::new("cmd-home", "terminal::ScrollToTop"),
            KeyBindingSpec::new("shift-end", "terminal::ScrollToBottom"),
            KeyBindingSpec::new("cmd-end", "terminal::ScrollToBottom"),
            KeyBindingSpec::new("ctrl-shift-space", "terminal::ToggleViMode"),
            KeyBindingSpec::new("ctrl-alt-up", "pane::SplitUp"),
            KeyBindingSpec::new("ctrl-alt-down", "pane::SplitDown"),
            KeyBindingSpec::new("ctrl-alt-left", "pane::SplitLeft"),
            KeyBindingSpec::new("ctrl-alt-right", "pane::SplitRight"),
            KeyBindingSpec::new("cmd-d", "pane::SplitRight"),
            KeyBindingSpec::new("cmd-shift-d", "pane::SplitDown"),
            KeyBindingSpec::new("cmd-alt-r", "terminal::RerunTask"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("ConfigureContextServerModal > Editor"),
        true,
        [
            KeyBindingSpec::new("escape", "menu::Cancel"),
            KeyBindingSpec::new("enter", "editor::Newline"),
            KeyBindingSpec::new("cmd-enter", "menu::Confirm"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("MarkdownPreview"),
        false,
        [
            KeyBindingSpec::new("pageup", "markdown::ScrollPageUp"),
            KeyBindingSpec::new("pagedown", "markdown::ScrollPageDown"),
            KeyBindingSpec::new("up", "markdown::ScrollUp"),
            KeyBindingSpec::new("down", "markdown::ScrollDown"),
            KeyBindingSpec::new("alt-up", "markdown::ScrollUpByItem"),
            KeyBindingSpec::new("alt-down", "markdown::ScrollDownByItem"),
            KeyBindingSpec::new("cmd-up", "markdown::ScrollToTop"),
            KeyBindingSpec::new("cmd-down", "markdown::ScrollToBottom"),
            KeyBindingSpec::new("cmd-shift-v", "markdown::CloseAndReturnToEditor"),
            // Only handled in the file's own tab; a separate preview tab falls through to the binding above.
            KeyBindingSpec::new("cmd-shift-v", "preview::OpenPreview"),
            KeyBindingSpec::new("cmd-f", "buffer_search::Deploy"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("InvalidBuffer"),
        true,
        [KeyBindingSpec::new("ctrl-shift-enter", "workspace::OpenWithSystem")],
    );
    add_bindings(
        &mut keymap,
        Some("StashDiff > Editor"),
        true,
        [
            KeyBindingSpec::new("ctrl-space", "git::ApplyCurrentStash"),
            KeyBindingSpec::new("ctrl-shift-space", "git::PopCurrentStash"),
            KeyBindingSpec::new("ctrl-shift-backspace", "git::DropCurrentStash"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("GitBranchSelector || (GitBranchSelector > Picker > Editor)"),
        true,
        [
            KeyBindingSpec::new("cmd-shift-backspace", "branch_picker::DeleteBranch"),
            KeyBindingSpec::new("cmd-alt-shift-backspace", "branch_picker::ForceDeleteBranch"),
            KeyBindingSpec::new("cmd-shift-i", "branch_picker::CycleBranchFilter"),
            KeyBindingSpec::new("cmd-k", "branch_picker::ToggleFilterMenu"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("ImageViewer"),
        true,
        [
            KeyBindingSpec::new("cmd-=", "image_viewer::ZoomIn"),
            KeyBindingSpec::new("cmd-+", "image_viewer::ZoomIn"),
            KeyBindingSpec::new("cmd--", "image_viewer::ZoomOut"),
            KeyBindingSpec::new("cmd-0", "image_viewer::ResetZoom"),
            // KeyBindingSpec::new("cmd-k r", "editor::RevealInFileManager"),
            KeyBindingSpec::new("cmd-shift-0", "image_viewer::FitToView"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("WorktreePicker || (WorktreePicker > Picker > Editor)"),
        true,
        [
            KeyBindingSpec::new("cmd-shift-backspace", "worktree_picker::DeleteWorktree"),
            KeyBindingSpec::new("cmd-alt-shift-backspace", "worktree_picker::ForceDeleteWorktree"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("GitGraph"),
        false,
        [
            KeyBindingSpec::new("tab", "git_graph::FocusNextTabStop"),
            KeyBindingSpec::new("shift-tab", "git_graph::FocusPreviousTabStop"),
            KeyBindingSpec::new("cmd-f", "buffer_search::Deploy"),
            KeyBindingSpec::new("cmd-r", "git_graph::Refresh"),
            KeyBindingSpec::new("cmd-alt-shift-c", "git_graph::CopyCommitSha"),
            KeyBindingSpec::new("cmd-alt-n", "git_graph::NewBranch"),
            KeyBindingSpec::new("left", "git_graph::GoToChildCommit"),
            KeyBindingSpec::new("right", "git_graph::GoToParentCommit"),
            KeyBindingSpec::new("shift-up", "git_graph::ExtendSelectionUp"),
            KeyBindingSpec::new("shift-down", "git_graph::ExtendSelectionDown"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("DatabaseConsole > Editor"),
        true,
        [KeyBindingSpec::new("cmd-enter", "database::RunStatement")],
    );
    // Its patterns are one per line: enter is a newline there, cmd-enter confirms.
    add_bindings(
        &mut keymap,
        Some("TodoPresetsModal > Editor && mode == auto_height"),
        true,
        [KeyBindingSpec::new("enter", "editor::Newline"), KeyBindingSpec::new("cmd-enter", "menu::Confirm")],
    );
    add_bindings(
        &mut keymap,
        Some("GitGraphSearchBar > Editor"),
        false,
        [
            KeyBindingSpec::new("tab", "git_graph::FocusNextTabStop"),
            KeyBindingSpec::new("shift-tab", "git_graph::FocusPreviousTabStop"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Picker > Editor"),
        true,
        [KeyBindingSpec::new("cmd-shift-s", "picker::ToggleMultiSelect")],
    );
    add_bindings(
        &mut keymap,
        Some("FileFinder || (FileFinder > Picker > Editor) || (FileFinder > Picker > menu)"),
        true,
        [
            KeyBindingSpec::new("cmd-shift-o", "file_finder::SelectPrevious"),
            KeyBindingSpec::new("tab", "picker::MultiSelectNext"),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("TextFinder || (TextFinder > Picker > Editor) || (TextFinder > Picker > menu)"),
        true,
        [
            KeyBindingSpec::new("alt-cmd-f", "text_finder::ToProjectSearch"),
            KeyBindingSpec::new("tab", "picker::MultiSelectNext"),
            KeyBindingSpec::new("alt-cmd-[", "text_finder::Fold"),
            KeyBindingSpec::new("alt-cmd-]", "text_finder::Unfold"),
            KeyBindingSpec::new("cmd-shift-enter", "text_finder::ToggleFoldAll"),
            KeyBindingSpec::new("cmd-j", "pane::SplitDown"),
            KeyBindingSpec::new("cmd-k", "pane::SplitUp"),
            KeyBindingSpec::new("cmd-h", "pane::SplitLeft"),
            KeyBindingSpec::new("cmd-l", "pane::SplitRight"),
        ],
    );
    // Personal bindings take precedence over the bindings above.
    add_bindings(
        &mut keymap,
        None,
        false,
        [
            KeyBindingSpec::new("cmd-[", "workspace::GoBack").with_override(),
            KeyBindingSpec::new("cmd-]", "workspace::GoForward").with_override(),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Editor"),
        false,
        [
            KeyBindingSpec::new("f1", "editor::OpenDocs").with_override(),
            KeyBindingSpec::new("cmd-shift-u", "editor::ToggleCase").with_override(),
        ],
    );
    add_bindings(
        &mut keymap,
        Some("Terminal"),
        false,
        [KeyBindingSpec::new("shift-enter", "terminal::SendText").with_input(json!("\u{001b}\r")).with_override()],
    );
    keymap
}

fn add_bindings(
    keymap: &mut Vec<KeyBindingSpec>,
    context: Option<&'static str>,
    use_key_equivalents: bool,
    bindings: impl IntoIterator<Item = KeyBindingSpec>,
) {
    keymap.extend(bindings.into_iter().map(|mut binding| {
        binding.context = context;
        binding.use_key_equivalents = use_key_equivalents;
        binding
    }));
}

#[cfg(test)]
mod tests {

    use super::keymap;

    #[test]
    fn test_terminal_split_down_binding() {
        let keymap = keymap();
        let split_down = keymap
            .iter()
            .find(|binding| binding.context == Some("Terminal") && binding.keystrokes == "cmd-shift-d")
            .expect("terminal binds cmd-shift-d");
        assert_eq!(split_down.action, Some("pane::SplitDown"));
    }

    #[test]
    fn test_intellij_tool_window_and_navigation_bindings() {
        let keymap = keymap();
        let bound = |context: &str, keystrokes: &str| {
            keymap
                .iter()
                .rev()
                .find(|binding| binding.context == Some(context) && binding.keystrokes == keystrokes)
                .and_then(|binding| binding.action)
        };
        for (keystrokes, action) in [
            ("cmd-1", "project_panel::Toggle"),
            ("cmd-0", "git_panel::Toggle"),
            ("cmd-k", "git_panel::ToggleFocus"),
            ("cmd-7", "outline_panel::Toggle"),
            ("cmd-9", "mode::GitHistory"),
            ("alt-f12", "terminal_panel::ToggleShell"),
            ("cmd-shift-o", "file_finder::Toggle"),
            ("cmd-shift-a", "command_palette::Toggle"),
            ("cmd-e", "tab_switcher::Toggle"),
            ("cmd-shift-f", "pane::DeploySearch"),
        ] {
            assert_eq!(bound("Workspace", keystrokes), Some(action), "{keystrokes}");
        }
        for (keystrokes, action) in [
            ("cmd-b", "editor::GoToDefinition"),
            ("cmd-alt-b", "editor::GoToImplementation"),
            ("alt-f7", "editor::FindAllReferences"),
            ("shift-f6", "editor::Rename"),
            ("cmd-alt-l", "editor::Format"),
            ("cmd-d", "editor::DuplicateLineDown"),
            ("cmd-backspace", "editor::DeleteLine"),
            ("alt-up", "editor::SelectLargerSyntaxNode"),
            ("f2", "editor::GoToDiagnostic"),
        ] {
            assert_eq!(bound("Editor", keystrokes), Some(action), "{keystrokes}");
        }
        assert_eq!(bound("Editor && mode == full", "alt-enter"), Some("editor::ToggleCodeActions"));
        assert_eq!(bound("Workspace && workspace_mode == git_history", "cmd-9"), Some("mode::Editor"));
    }

    #[test]
    fn test_ctrl_n_renames_in_code_editors_only() {
        let keymap = keymap();
        let position = |context: Option<&str>, keystrokes: &str, action: &str| {
            keymap
                .iter()
                .position(|binding| {
                    binding.context == context && binding.keystrokes == keystrokes && binding.action == Some(action)
                })
                .unwrap_or_else(|| panic!("{context:?} binds {keystrokes} to {action}"))
        };
        let menu = position(None, "ctrl-n", "menu::SelectNext");
        let any_editor = position(Some("Editor"), "ctrl-n", "editor::MoveDown");
        let code_editor = position(Some("Editor && mode == full"), "ctrl-n", "editor::Rename");
        let shift_f6 = position(Some("Editor"), "shift-f6", "editor::Rename");
        let completions = position(
            Some("Editor && (showing_code_actions || showing_completions)"),
            "ctrl-n",
            "editor::ContextMenuNext",
        );
        // In one context the last binding wins, and menus show the last one of an action.
        assert!(menu < any_editor && any_editor < code_editor && code_editor < shift_f6 && shift_f6 < completions);
        assert!(
            keymap
                .iter()
                .filter(|binding| binding.keystrokes == "ctrl-n")
                .all(|binding| { !binding.context.is_some_and(|context| context.contains("Terminal")) })
        );
    }

    #[test]
    fn test_moving_statements_and_methods_is_for_code_editors() {
        let keymap = keymap();
        let actions = |keystrokes: &str| -> Vec<_> {
            let bindings = keymap.iter().filter(|binding| binding.keystrokes == keystrokes);
            bindings.filter_map(|binding| Some((binding.context?, binding.action?))).collect()
        };
        let (any, code, files) = ("Editor", "Editor && mode == full", "Editor && multibuffer");
        // The last binding wins. Input fields and views on several files keep selecting.
        assert_eq!(
            actions("cmd-shift-up"),
            [
                (any, "editor::SelectToBeginning"),
                (code, "editor::MoveStatementUp"),
                (files, "editor::SelectToStartOfExcerpt")
            ]
        );
        assert_eq!(
            actions("cmd-shift-down"),
            [
                (any, "editor::SelectToEnd"),
                (code, "editor::MoveStatementDown"),
                (files, "editor::SelectToStartOfNextExcerpt")
            ]
        );
        assert_eq!(
            actions("ctrl-shift-up"),
            [(any, "editor::SelectToStartOfParagraph"), (code, "editor::GoToPreviousMethod")]
        );
        assert_eq!(
            actions("ctrl-shift-down"),
            [(any, "editor::SelectToEndOfParagraph"), (code, "editor::GoToNextMethod")]
        );
        assert_eq!(actions("alt-shift-up"), [(any, "editor::MoveLineUp")]);
        assert_eq!(actions("alt-shift-down"), [(any, "editor::MoveLineDown")]);
        assert_eq!(actions("alt-pageup"), [(code, "editor::AddSelectionAbove")]);
        assert_eq!(actions("alt-pagedown"), [(code, "editor::AddSelectionBelow")]);
    }

    #[test]
    fn test_enter_in_todo_patterns_is_a_newline() {
        let bound: Vec<_> = keymap()
            .iter()
            .filter(|binding| binding.context == Some("TodoPresetsModal > Editor && mode == auto_height"))
            .map(|binding| (binding.keystrokes, binding.action))
            .collect();
        assert_eq!(bound, [("enter", Some("editor::Newline")), ("cmd-enter", Some("menu::Confirm"))]);
    }

    #[test]
    fn test_nav_history_has_one_binding_per_direction() {
        let keymap = keymap();
        for (action, keystrokes) in [("workspace::GoBack", "cmd-["), ("workspace::GoForward", "cmd-]")] {
            let bound: Vec<_> = keymap
                .iter()
                .filter(|binding| binding.action == Some(action))
                .map(|binding| binding.keystrokes)
                .collect();
            assert_eq!(bound, [keystrokes], "{action}");
        }
    }

    #[test]
    fn test_commit_editor_enter_yields_to_menus() {
        let keymap = keymap();
        let newlines: Vec<_> = keymap
            .iter()
            .filter(|binding| binding.keystrokes == "enter" && binding.action == Some("editor::Newline"))
            .filter_map(|binding| binding.context)
            .filter(|context| context.starts_with("CommitEditor") || context.starts_with("GitCommit"))
            .collect();
        assert_eq!(newlines.len(), 2);
        for context in newlines {
            assert!(context.ends_with("&& !showing_code_actions && !showing_completions"), "{context}");
        }
    }
}
