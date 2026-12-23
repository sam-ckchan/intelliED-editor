use gpui::AnyElement;
use gpui::ClickEvent;
use gpui::DragMoveEvent;
use gpui::EntityId;
use gpui::FocusHandle;
use gpui::Pixels;
use gpui::relative;
use language::Bias;
use multi_buffer::MultiBufferOffset;
use ui::Divider;
use ui::prelude::*;
use workspace::item::ItemHandle;
use workspace::preview::PreviewMode;

use crate::DisplayPoint;
use crate::DisplayRow;
use crate::Editor;
use crate::EditorElement;
use crate::ToDisplayPoint;

const DIVIDER_HANDLE_WIDTH: Pixels = px(8.);
/// The narrowest either half can be dragged to.
const MIN_FRACTION: f32 = 0.2;

/// A rendered preview of the editor's file, shown in the editor's own tab.
pub(crate) struct InlinePreview {
    /// Must hold the editor weakly: the editor owns it.
    pub(crate) item: Box<dyn ItemHandle>,
    /// Kept here so the preview can ask for the editor's focus while it is updating.
    pub(crate) focus_handle: FocusHandle,
    beside_source: bool,
    /// The source's share of the width while both are shown.
    source_fraction: f32,
}

struct DraggedPreviewDivider(EntityId);

fn clamp_fraction(fraction: f32) -> f32 {
    fraction.clamp(MIN_FRACTION, 1. - MIN_FRACTION)
}

impl Editor {
    pub const fn preview_mode(&self) -> PreviewMode {
        match &self.inline_preview {
            None => PreviewMode::Source,
            Some(preview) if preview.beside_source => PreviewMode::SideBySide,
            Some(_) => PreviewMode::Preview,
        }
    }

    /// The preview shown in this editor's tab, beside or instead of its text.
    pub fn inline_preview(&self) -> Option<&dyn ItemHandle> {
        self.inline_preview.as_ref().map(|preview| preview.item.as_ref())
    }

    /// Shows `item` beside the text, or instead of it.
    pub fn show_inline_preview(&mut self, item: Box<dyn ItemHandle>, beside_source: bool, cx: &mut Context<Self>) {
        let source_fraction = self.inline_preview.as_ref().map_or(0.5, |preview| preview.source_fraction);
        let focus_handle = item.item_focus_handle(cx);
        self.inline_preview = Some(InlinePreview { item, focus_handle, beside_source, source_fraction });
        cx.notify();
    }

    pub fn hide_inline_preview(&mut self, cx: &mut Context<Self>) {
        self.inline_preview = None;
        cx.notify();
    }

    /// The preview while it stands in for the text, so focus and search go to it.
    pub(crate) fn preview_in_place(&self) -> Option<&InlinePreview> {
        self.inline_preview.as_ref().filter(|preview| !preview.beside_source)
    }

    pub fn offset_at_scroll_top(&self, cx: &mut Context<Self>) -> MultiBufferOffset {
        let snapshot = self.display_snapshot(cx);
        let row = DisplayRow(self.scroll_position(cx).y as u32);
        DisplayPoint::new(row, 0).to_offset(&snapshot, Bias::Left)
    }

    pub fn scroll_offset_to_top(&mut self, offset: MultiBufferOffset, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.display_snapshot(cx);
        let row = offset.min(snapshot.buffer_snapshot().len()).to_display_point(&snapshot).row();
        self.set_scroll_top_row(row, window, cx);
    }

    pub(crate) fn render_with_inline_preview(&self, source: EditorElement, cx: &Context<Self>) -> AnyElement {
        let Some(preview) = &self.inline_preview else {
            return source.into_any_element();
        };
        if !preview.beside_source {
            // Keeps the editor's own handle in the tree, so leaving the tab still counts as leaving the editor.
            return v_flex()
                .size_full()
                .track_focus(&self.focus_handle)
                .child(preview.item.to_any_view())
                .into_any_element();
        }

        let editor_id = cx.entity_id();
        h_flex()
            .size_full()
            .items_stretch()
            .on_drag_move(cx.listener(move |editor, event: &DragMoveEvent<DraggedPreviewDivider>, _, cx| {
                if event.drag(cx).0 == editor_id
                    && let Some(preview) = &mut editor.inline_preview
                {
                    let fraction = (event.event.position.x - event.bounds.left()) / event.bounds.size.width;
                    preview.source_fraction = clamp_fraction(fraction);
                    cx.notify();
                }
            }))
            .child(div().h_full().min_w_0().flex_none().w(relative(preview.source_fraction)).child(source))
            .child(
                div().relative().h_full().flex_none().child(Divider::vertical()).child(
                    div()
                        .id("preview-resize-handle")
                        .absolute()
                        .left(-DIVIDER_HANDLE_WIDTH / 2.)
                        .top_0()
                        .h_full()
                        .w(DIVIDER_HANDLE_WIDTH)
                        .cursor_col_resize()
                        .occlude()
                        .on_click(cx.listener(|editor, event: &ClickEvent, _, cx| {
                            if event.click_count() == 2
                                && let Some(preview) = &mut editor.inline_preview
                            {
                                preview.source_fraction = 0.5;
                                cx.notify();
                            }
                        }))
                        .on_drag(DraggedPreviewDivider(editor_id), |_, _, _, cx| cx.new(|_| gpui::Empty)),
                ),
            )
            .child(v_flex().h_full().min_w_0().flex_1().child(preview.item.to_any_view()))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::MIN_FRACTION;
    use super::clamp_fraction;

    #[test]
    fn neither_half_can_be_dragged_away() {
        assert_eq!(clamp_fraction(-1.), MIN_FRACTION);
        assert_eq!(clamp_fraction(0.6), 0.6);
        assert_eq!(clamp_fraction(1.), 1. - MIN_FRACTION);
    }
}
