use editor::Editor;
use gpui::Entity;
use ui::prelude::App;
use workspace::ItemHandle;
use workspace::preview::InTabPreview;
use workspace::preview::PreviewMode;
use workspace::preview::PreviewProvider;

use crate::markdown_preview_view::MarkdownPreviewView;

/// Previews Markdown files.
pub(crate) const PROVIDER: PreviewProvider = PreviewProvider {
    label: |item, cx| previewable_editor(item, cx).map(|_| "Preview Markdown"),
    open: |workspace, item, pane, to_the_side, window, cx| {
        let Some(editor) = previewable_editor(item, cx) else {
            return;
        };
        if to_the_side {
            MarkdownPreviewView::open_preview_to_the_side_of_pane(workspace, editor, pane, window, cx);
        } else {
            MarkdownPreviewView::open_preview_in_pane(workspace, editor, pane, window, cx);
        }
    },
    in_tab: Some(InTabPreview {
        mode: |item, cx| editor_with_modes(item, cx).map(|editor| editor.read(cx).preview_mode()),
        set_mode: |workspace, item, mode, window, cx| {
            if let Some(editor) = editor_with_modes(item, cx) {
                MarkdownPreviewView::set_mode_in_tab(workspace, &editor, mode, window, cx);
            }
        },
    }),
};

/// The preview acts as its source editor, so it is excluded explicitly.
fn previewable_editor(item: &dyn ItemHandle, cx: &App) -> Option<Entity<Editor>> {
    if item.act_as::<MarkdownPreviewView>(cx).is_some() {
        return None;
    }
    // A file renamed away from Markdown while its preview is shown can still get back to its source.
    item.act_as::<Editor>(cx).filter(|editor| {
        MarkdownPreviewView::is_markdown_file(editor, cx) || editor.read(cx).preview_mode() != PreviewMode::Source
    })
}

/// Only a plain editor tab shows a preview in place, not e.g. a diff.
fn editor_with_modes(item: &dyn ItemHandle, cx: &App) -> Option<Entity<Editor>> {
    previewable_editor(item, cx).filter(|editor| editor.entity_id() == item.item_id())
}
