//! The reusable tabular-data viewer component.
//!
//! `TableView` owns the [`TableDataEngine`] (client-side filter/sort + display-to-data mapping)
//! and all of the grid rendering over `ui::Table`.
//!
//! It is deliberately source-agnostic: it renders whatever [`TableLikeContent`] it is handed
//! via [`TableView::set_contents`], whether that content comes from the CSV parser or from some
//! other producer (e.g. a database result set).

use gpui::App;
use gpui::AppContext;
use gpui::Entity;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::ListAlignment;
use gpui::ListState;
use gpui::Task;
use gpui::Window;
use ui::AbsoluteLength;
use ui::ResizableColumnsState;
use ui::SharedString;
use ui::TableInteractionState;
use ui::TableResizeBehavior;
use ui::prelude::Context;
use ui::prelude::Pixels;
use ui::prelude::px;

use crate::settings::TableViewSettings;
use crate::table_data_engine::DisplayToDataMapping;
use crate::table_data_engine::TableDataEngine;
use crate::types::AnyColumn;
use crate::types::TableCell;
use crate::types::TableLikeContent;

pub struct TableView {
    pub(crate) engine: TableDataEngine,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) table_interaction_state: Entity<TableInteractionState>,
    pub(crate) column_widths: Entity<ResizableColumnsState>,
    /// Background task computing the display-to-data mapping after a filter/sort change.
    /// Stored here so that a new change cancels the previous in-flight computation.
    pub(crate) filter_sort_task: Option<Task<()>>,
    pub(crate) settings: TableViewSettings,
    pub(crate) list_state: ListState,
    /// Cached row height, refreshed from the actual text line height on every render.
    /// Used to size not-yet-rendered rows for the scrollbar without a full `.measure_all()`
    /// pass, so it tracks the real row height instead of a hardcoded guess.
    pub(crate) row_height: Pixels,
    /// The buffer font's character advance, refreshed on every render like `row_height`; sizes
    /// columns to fit their content.
    pub(crate) char_width: Pixels,
    /// Whether the producer feeding this view is currently computing content. While set, the grid
    /// shows a loading indicator instead of the (stale or empty) table.
    pub(crate) is_loading: bool,
}

impl TableView {
    pub fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        let contents = TableLikeContent::default();
        let table_interaction_state = cx
            .new(|cx| TableInteractionState::new(cx).with_custom_scrollbar(ui::Scrollbars::new(ui::ScrollAxes::Both)));
        let row_height = window.pixel_snap(window.line_height());
        let char_width = buffer_char_width(window);

        Self {
            engine: TableDataEngine::default(),
            focus_handle: cx.focus_handle(),
            table_interaction_state,
            column_widths: cx.new(|_cx| {
                ResizableColumnsState::new(
                    1,
                    vec![AbsoluteLength::Pixels(px(150.))],
                    vec![TableResizeBehavior::Resizable],
                )
            }),
            filter_sort_task: None,
            settings: TableViewSettings::default(),
            list_state: gpui::ListState::new(contents.rows.len(), ListAlignment::Top, px(1.))
                .with_uniform_item_height(row_height + px(1.0)),
            row_height,
            char_width,
            is_loading: false,
        }
    }

    /// Replace the data shown by the grid. Recomputes filter menus and column widths, kicks off the
    /// display-to-data recomputation, and clears the loading state.
    pub fn set_contents(&mut self, contents: TableLikeContent, cx: &mut Context<Self>) {
        // New headings mean a different result (another query, or a re-headed CSV): fit the
        // columns again. Same headings keep the user's resized widths while a CSV is edited.
        let refit = !same_headers(&self.engine.contents, &contents);
        self.engine.set_contents(contents);
        // The old mapping may reference rows removed by this change. Clear it immediately
        // rather than leaving the list showing stale rows until the background task below
        // recomputes the mapping.
        self.list_state.reset_with_uniform_height(0, self.row_height + px(1.0));
        self.sync_column_widths(refit, cx);
        self.is_loading = false;
        self.apply_filter_sort(cx);
    }

    /// Toggle the loading indicator (shown while a producer computes new content).
    pub fn set_loading(&mut self, is_loading: bool, cx: &mut Context<Self>) {
        self.is_loading = is_loading;
        cx.notify();
    }

    /// Sizes the row identifier column, and the data columns too (to fit their content) when
    /// `refit` is set or the column count changed.
    pub(crate) fn sync_column_widths(&self, refit: bool, cx: &mut Context<Self>) {
        // plus 1 for the row identifier column
        let cols = self.engine.contents.headers.cols() + 1;
        let line_number_width = self.calculate_row_identifier_column_width();

        let mut widths = vec![AbsoluteLength::Pixels(px(line_number_width))];
        widths.extend(
            fit_column_chars(&self.engine.contents)
                .into_iter()
                .map(|chars| AbsoluteLength::Pixels(column_width(chars, self.char_width))),
        );

        let mut resize_behaviors = vec![TableResizeBehavior::Resizable; cols];
        resize_behaviors[0] = TableResizeBehavior::None;

        self.column_widths.update(cx, |state, _cx| {
            if refit || state.cols() != cols {
                *state = ResizableColumnsState::new(cols, widths, resize_behaviors);
            } else {
                state.set_column_configuration(
                    0,
                    AbsoluteLength::Pixels(px(line_number_width)),
                    TableResizeBehavior::None,
                );
            }
        });
    }

    pub fn clear_filters(&mut self, col: AnyColumn, cx: &mut Context<Self>) {
        self.engine.clear_filters_for_col(col);
        self.apply_filter_sort(cx);
    }

    pub fn toggle_filter(&mut self, col: AnyColumn, value: Option<SharedString>, cx: &mut Context<Self>) {
        if let Err(err) = self.engine.toggle_filter(col, value) {
            log::error!("Failed to toggle filter: {err}");
            return;
        }
        self.apply_filter_sort(cx);
    }

    /// Spawns a background task to recompute the display-to-data mapping after a filter or sort
    /// change. Storing the task cancels any previous in-flight computation automatically.
    pub(crate) fn apply_filter_sort(&mut self, cx: &Context<Self>) {
        let contents = self.engine.contents.clone();
        let filter_stack = self.engine.filter_stack.clone();
        let sorting = self.engine.applied_sorting;

        self.filter_sort_task = Some(cx.spawn(async move |this, cx| {
            let mapping = cx
                .background_spawn(async move { DisplayToDataMapping::compute(&contents, &filter_stack, sorting) })
                .await;

            this.update(cx, |view, cx| {
                view.engine.set_d2d_mapping(mapping);
                let visible_rows = view.engine.d2d_mapping().visible_row_count();
                // Uses the row height measured on the last render. Cheaper than a full
                // `.measure_all()` pass; exact row heights are re-measured on scrolling.
                view.list_state.reset_with_uniform_height(visible_rows, view.row_height + px(1.0));
                cx.notify();
            })
            .ok();
        }));
    }
}

/// How many rows are measured to fit a column; enough to judge a result's values cheaply.
const FIT_SAMPLE_ROWS: usize = 200;
/// Widest a column is fitted to, in characters; longer values are cut and can be widened by hand.
const FIT_MAX_CHARS: usize = 48;
const FIT_MIN_CHARS: usize = 4;
/// Room for the header's sort and filter buttons, which overlay the end of its heading.
const HEADER_BUTTON_CHARS: usize = 2;

/// Each column's fitted width in characters: its heading or its widest value in the first rows
/// (first line only), within `FIT_MIN_CHARS..=FIT_MAX_CHARS`.
pub(crate) fn fit_column_chars(contents: &TableLikeContent) -> Vec<usize> {
    let text_columns = |cell: &TableCell| {
        cell.display_value().map_or(0, |value| value.lines().next().unwrap_or_default().chars().map(char_columns).sum())
    };
    (0..contents.number_of_cols)
        .map(|col| {
            let header = contents.headers.get(AnyColumn(col)).map_or(0, text_columns) + HEADER_BUTTON_CHARS;
            let widest = contents
                .rows
                .iter()
                .take(FIT_SAMPLE_ROWS)
                .filter_map(|row| row.get(AnyColumn(col)))
                .map(text_columns)
                .max()
                .unwrap_or_default();
            header.max(widest).clamp(FIT_MIN_CHARS, FIT_MAX_CHARS)
        })
        .collect()
}

/// Columns a character takes in a monospace font: two for CJK and other wide characters.
const fn char_columns(c: char) -> usize {
    match c as u32 {
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// A data column's width for `chars` characters, plus the cell's padding and grid line.
pub(crate) fn column_width(chars: usize, char_width: Pixels) -> Pixels {
    (char_width * chars as f32 + px(18.)).round()
}

/// The buffer font's advance at the window's text size, which table cells render in.
pub(crate) fn buffer_char_width(window: &Window) -> Pixels {
    let font_id = window.text_system().resolve_font(ui::font::buffer_font());
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    window.text_system().em_advance(font_id, font_size).unwrap_or(font_size * 0.6)
}

fn same_headers(a: &TableLikeContent, b: &TableLikeContent) -> bool {
    a.number_of_cols == b.number_of_cols
        && a.headers.as_slice().iter().map(TableCell::display_value).eq(b
            .headers
            .as_slice()
            .iter()
            .map(TableCell::display_value))
}

impl Focusable for TableView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use ui::SharedString;
    use ui::table_row::TableRow;

    use super::*;
    use crate::types::LineNumber;

    fn content(headers: &[&str], rows: &[&[Option<&str>]]) -> TableLikeContent {
        let width = headers.len();
        let cell = |value: Option<&str>| {
            value.map_or(TableCell::Null, |v| TableCell::Generated(SharedString::from(v.to_string())))
        };
        TableLikeContent {
            number_of_cols: width,
            headers: TableRow::from_vec(headers.iter().map(|h| cell(Some(h))).collect(), width),
            rows: rows.iter().map(|row| TableRow::from_vec(row.iter().map(|v| cell(*v)).collect(), width)).collect(),
            line_numbers: (1..=rows.len()).map(LineNumber::Line).collect(),
        }
    }

    #[test]
    fn test_fit_column_chars() {
        let uuid = "0000ec31-e04b-4eea-bbca-2398daa9ea6c";
        let long = "x".repeat(200);
        let contents = content(
            &["id", "alias", "type", "note"],
            &[
                &[Some(uuid), Some("财神30163463"), Some("PLAYER"), Some(&long)],
                &[Some("1"), None, Some("multi\nline text here"), None],
            ],
        );
        // id fits the UUID; alias counts each CJK character twice; type fits its longest first
        // line; note is capped. Headings get room for the sort and filter buttons.
        assert_eq!(fit_column_chars(&contents), vec![36, 12, 6, FIT_MAX_CHARS]);
        assert_eq!(fit_column_chars(&content(&["a"], &[])), vec![FIT_MIN_CHARS]);
    }

    #[test]
    fn test_char_columns() {
        assert_eq!(char_columns('a'), 1);
        assert_eq!(char_columns('é'), 1);
        assert_eq!(char_columns('财'), 2);
        assert_eq!(char_columns('한'), 2);
        assert_eq!(char_columns('Ａ'), 2);
    }

    #[test]
    fn test_column_width() {
        assert_eq!(column_width(10, px(8.4)), px(102.));
        assert_eq!(column_width(0, px(8.4)), px(18.));
    }

    #[test]
    fn test_same_headers() {
        let a = content(&["id", "name"], &[]);
        assert!(same_headers(&a, &content(&["id", "name"], &[&[Some("1"), None]])));
        assert!(!same_headers(&a, &content(&["id", "alias"], &[])));
        assert!(!same_headers(&a, &content(&["id"], &[])));
    }
}
