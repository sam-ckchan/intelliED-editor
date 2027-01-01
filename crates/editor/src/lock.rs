//! A view that can't be edited until a click into a line or Enter on it, so that a stray key changes no file.

use std::mem;

use gpui::Action;
use gpui::Context;
use gpui::Entity;
use gpui::Window;

use super::Backspace;
use super::Backtab;
use super::Cut;
use super::CutToEndOfLine;
use super::Delete;
use super::DeleteLine;
use super::DeleteToBeginningOfLine;
use super::DeleteToEndOfLine;
use super::DeleteToNextWordEnd;
use super::DeleteToPreviousWordStart;
use super::DuplicateLineDown;
use super::DuplicateLineUp;
use super::DuplicateSelection;
use super::Editor;
use super::EditorEvent;
use super::Format;
use super::JoinLines;
use super::MoveLineDown;
use super::MoveLineUp;
use super::MoveStatementDown;
use super::MoveStatementUp;
use super::Newline;
use super::NewlineAbove;
use super::NewlineBelow;
use super::OrganizeImports;
use super::Paste;
use super::Redo;
use super::Tab;
use super::ToggleBlockComments;
use super::ToggleCase;
use super::ToggleComments;
use super::Undo;
use crate::element::register_action;

impl Editor {
    pub fn lock(&mut self, cx: &mut Context<Self>) {
        self.set_locked(true, cx);
    }

    pub const fn is_locked(&self) -> bool {
        self.locked
    }

    /// For changes that are asked for by more than a key in the text, such as Replace All.
    pub fn while_unlocked(&mut self, change: impl FnOnce(&mut Self)) {
        let locked = mem::replace(&mut self.locked, false);
        change(self);
        self.locked = locked;
    }

    pub(crate) fn unlock(&mut self, cx: &mut Context<Self>) {
        self.set_locked(false, cx);
    }

    fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        if self.locked != locked {
            self.locked = locked;
            cx.notify();
        }
    }

    /// Whether it is locked. Then it says that the key did nothing.
    pub(crate) fn ignores_key(&self, cx: &mut Context<Self>) -> bool {
        if self.locked {
            cx.emit(EditorEvent::InputIgnored { text: "".into() });
        }
        self.locked
    }
}

/// Selecting by dragging or with Shift, more carets with Alt and following a link with Cmd are no wish to edit.
pub(crate) const fn click_unlocks(has_modifiers: bool, has_selection: bool) -> bool {
    !has_modifiers && !has_selection
}

pub(crate) fn register_locked_actions(editor: &Entity<Editor>, window: &mut Window) {
    register_action(editor, window, |editor, _: &Newline, _, cx| editor.unlock(cx));
    // They only take back or repeat what was changed in this view.
    register_action(editor, window, |editor, action: &Undo, window, cx| {
        editor.while_unlocked(|editor| editor.undo(action, window, cx));
    });
    register_action(editor, window, |editor, action: &Redo, window, cx| {
        editor.while_unlocked(|editor| editor.redo(action, window, cx));
    });

    ignore::<Backspace>(editor, window);
    ignore::<Delete>(editor, window);
    ignore::<DeleteLine>(editor, window);
    ignore::<DeleteToPreviousWordStart>(editor, window);
    ignore::<DeleteToNextWordEnd>(editor, window);
    ignore::<DeleteToBeginningOfLine>(editor, window);
    ignore::<DeleteToEndOfLine>(editor, window);
    ignore::<CutToEndOfLine>(editor, window);
    ignore::<Cut>(editor, window);
    ignore::<Paste>(editor, window);
    ignore::<Tab>(editor, window);
    ignore::<Backtab>(editor, window);
    ignore::<NewlineAbove>(editor, window);
    ignore::<NewlineBelow>(editor, window);
    ignore::<JoinLines>(editor, window);
    ignore::<DuplicateSelection>(editor, window);
    ignore::<DuplicateLineUp>(editor, window);
    ignore::<DuplicateLineDown>(editor, window);
    ignore::<MoveLineUp>(editor, window);
    ignore::<MoveLineDown>(editor, window);
    ignore::<MoveStatementUp>(editor, window);
    ignore::<MoveStatementDown>(editor, window);
    ignore::<ToggleCase>(editor, window);
    ignore::<ToggleComments>(editor, window);
    ignore::<ToggleBlockComments>(editor, window);
    ignore::<Format>(editor, window);
    ignore::<OrganizeImports>(editor, window);
    ignore::<::git::Restore>(editor, window);
}

fn ignore<T: Action>(editor: &Entity<Editor>, window: &mut Window) {
    register_action(editor, window, |editor, _: &T, _, cx| {
        editor.ignores_key(cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_what_a_click_unlocks() {
        assert!(click_unlocks(false, false));
        assert!(!click_unlocks(true, false));
        assert!(!click_unlocks(false, true));
    }
}
