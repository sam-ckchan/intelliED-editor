//! Table Cell Rendering

use gpui::AnyElement;
use gpui::ClipboardItem;
use gpui::ElementId;
use gpui::MouseButton;
use gpui::StatefulInteractiveElement;
use ui::Color;
use ui::Divider;
use ui::Label;
use ui::LabelSize;
use ui::SharedString;
use ui::Tooltip;
use ui::div;
use ui::prelude::ActiveTheme;
use ui::prelude::Context;
use ui::prelude::Div;
use ui::prelude::FluentBuilder;
use ui::prelude::InteractiveElement;
use ui::prelude::IntoElement;
use ui::prelude::LabelCommon;
use ui::prelude::ParentElement;
use ui::prelude::Styled;
use ui::prelude::StyledTypography;
use ui::prelude::v_flex;

use crate::TableView;
use crate::settings::VerticalAlignment;
use crate::types::DisplayCellId;

/// Adds a right-click-to-copy handler and a tooltip showing `text` plus `hint`
/// (e.g. "Right click to copy content") to a `Stateful` element.
pub(crate) fn with_copy_on_right_click<E: StatefulInteractiveElement>(
    element: E,
    text: SharedString,
    hint: &'static str,
) -> E {
    element
        .on_mouse_down(MouseButton::Right, {
            let text_to_copy = text.clone();
            move |_event, _window, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(text_to_copy.to_string()));
            }
        })
        .tooltip(Tooltip::element(move |_window, _cx| {
            v_flex()
                .gap_1()
                .child(div().font_buffer().child(text.clone()))
                .child(Divider::horizontal())
                .child(Label::new(hint).size(LabelSize::Small).color(Color::Muted))
                .into_any_element()
        }))
}

impl TableView {
    /// Create selectable table cell with mouse event handlers.
    pub fn create_selectable_cell(
        display_cell_id: DisplayCellId,
        cell_content: SharedString,
        vertical_alignment: VerticalAlignment,
        cx: &Context<TableView>,
    ) -> AnyElement {
        create_table_cell(display_cell_id, cell_content, vertical_alignment, cx)
            // Mouse events handlers will be here
            .into_any_element()
    }
}

/// Create styled table cell div element.
fn create_table_cell(
    display_cell_id: DisplayCellId,
    cell_content: SharedString,
    vertical_alignment: VerticalAlignment,
    cx: &Context<'_, TableView>,
) -> gpui::Stateful<Div> {
    let cell = div()
        .id(ElementId::NamedInteger(
            format!("table-display-cell-{}", *display_cell_id.row).into(),
            *display_cell_id.col as u64,
        ))
        .flex()
        .h_full()
        .px_2()
        .border_color(cx.theme().colors().border_variant)
        .map(|div| match vertical_alignment {
            VerticalAlignment::Top => div.items_start(),
            VerticalAlignment::Center => div.items_center(),
        })
        .font_buffer();
    with_copy_on_right_click(cell, cell_content.clone(), "Right click to copy content").child(div().child(cell_content))
}
