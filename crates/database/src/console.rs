//! A query console tab: a SQL editor for one data source over a results grid.
//! `cmd-enter` runs the statement under the cursor, or the selection.

use std::time::Instant;

use editor::Editor;
use editor::MultiBufferOffset;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::IntoElement;
use gpui::ParentElement as _;
use gpui::Render;
use gpui::SharedString;
use gpui::Styled as _;
use gpui::Task;
use gpui::Window;
use gpui::div;
use gpui::relative;
use tabular_data_preview::TableView;
use tabular_data_preview::types::LineNumber;
use tabular_data_preview::types::TableCell;
use tabular_data_preview::types::TableLikeContent;
use ui::Tooltip;
use ui::prelude::*;
use ui::table_row::TableRow;
use workspace::Item;

use crate::RunStatement;
use crate::driver;
use crate::driver::QueryResult;
use crate::source;
use crate::source::DataSource;

/// What the results area shows.
enum Outcome {
    Idle,
    Running,
    Rows,
    Message(SharedString),
    Error(SharedString),
}

pub struct QueryConsole {
    source: DataSource,
    title: SharedString,
    editor: Entity<Editor>,
    results: Entity<TableView>,
    outcome: Outcome,
    /// "12 rows in 30 ms" for the last run.
    summary: Option<SharedString>,
    run_task: Option<Task<()>>,
    /// A table's data: a few lines of SQL over a grid that takes the rest of the tab.
    compact_editor: bool,
}

impl QueryConsole {
    /// A console on `source` titled `title`, with `sql` in it; `run` runs it at once (a table's data).
    pub fn new(
        source: DataSource,
        title: SharedString,
        sql: &str,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::multi_line(window, cx);
            editor.set_text(sql, window, cx);
            editor.set_placeholder_text("Type SQL, then ⌘↩ to run the statement under the cursor", window, cx);
            editor
        });
        let results = cx.new(|cx| TableView::new(window, cx));
        let mut this = Self {
            source,
            title,
            editor,
            results,
            outcome: Outcome::Idle,
            summary: None,
            run_task: None,
            compact_editor: run,
        };
        if run {
            this.run_sql(sql.to_string(), cx);
        }
        this
    }

    fn run_statement(&mut self, _: &RunStatement, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = self.statement_to_run(cx) else {
            return;
        };
        self.run_sql(sql, cx);
    }

    /// The selection if there is one, else the statement under the cursor.
    fn statement_to_run(&self, cx: &mut Context<Self>) -> Option<String> {
        self.editor.update(cx, |editor, cx| {
            let text = editor.text(cx);
            let selection = editor.selections.newest::<MultiBufferOffset>(&editor.display_snapshot(cx));
            let (start, end) = (selection.start.0.min(text.len()), selection.end.0.min(text.len()));
            if start < end {
                let selected = text.get(start..end)?.trim();
                return (!selected.is_empty()).then(|| selected.to_string());
            }
            driver::statement_at(&text, selection.head().0.min(text.len())).map(str::to_string)
        })
    }

    fn run_sql(&mut self, sql: String, cx: &mut Context<Self>) {
        self.outcome = Outcome::Running;
        self.summary = None;
        self.results.update(cx, |results, cx| results.set_loading(true, cx));
        let source = self.source.clone();
        let started = Instant::now();
        self.run_task = Some(cx.spawn(async move |this, cx| {
            let password = source::read_password(source.id.clone()).await;
            let result = driver::run(source.kind, source.params(password), sql).await;
            let elapsed = started.elapsed().as_millis();
            this.update(cx, |this, cx| {
                this.show_result(result, elapsed, cx);
                this.run_task = None;
            })
            .ok();
        }));
        cx.notify();
    }

    fn show_result(&mut self, result: anyhow::Result<QueryResult>, elapsed_ms: u128, cx: &mut Context<Self>) {
        self.results.update(cx, |results, cx| results.set_loading(false, cx));
        match result {
            Err(error) => {
                self.outcome = Outcome::Error(format!("{error:#}").into());
                self.summary = None;
            }
            Ok(result) => {
                self.summary = Some(summary(&result, elapsed_ms).into());
                match result.message {
                    Some(message) => self.outcome = Outcome::Message(message.into()),
                    None => {
                        let content = table_content(&result);
                        self.results.update(cx, |results, cx| results.set_contents(content, cx));
                        self.outcome = Outcome::Rows;
                    }
                }
            }
        }
        cx.notify();
    }
}

/// "3 rows in 12 ms", "first 1000 rows …" when truncated, or "done in 5 ms".
fn summary(result: &QueryResult, elapsed_ms: u128) -> String {
    if result.message.is_some() {
        return format!("done in {elapsed_ms} ms");
    }
    let rows = result.rows.len();
    let noun = if rows == 1 { "row" } else { "rows" };
    if result.truncated {
        format!("first {rows} {noun} in {elapsed_ms} ms")
    } else {
        format!("{rows} {noun} in {elapsed_ms} ms")
    }
}

/// The grid's content for a result: column headings and one row per result row, NULL as a NULL cell.
fn table_content(result: &QueryResult) -> TableLikeContent {
    let width = result.columns.len();
    let cell = |value: &str| TableCell::Generated(SharedString::from(value.to_string()));
    TableLikeContent {
        number_of_cols: width,
        headers: TableRow::from_vec(result.columns.iter().map(|column| cell(column)).collect(), width),
        rows: result
            .rows
            .iter()
            .map(|row| {
                TableRow::from_vec(
                    row.iter().map(|value| value.as_deref().map_or(TableCell::Null, cell)).collect(),
                    width,
                )
            })
            .collect(),
        line_numbers: (1..=result.rows.len()).map(LineNumber::Line).collect(),
    }
}

impl Render for QueryConsole {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let running = matches!(self.outcome, Outcome::Running);
        let results: AnyElement = match &self.outcome {
            Outcome::Idle => centered(Label::new("Run a statement with ⌘↩").color(Color::Muted)),
            Outcome::Running => centered(Label::new("Running…").color(Color::Muted)),
            Outcome::Rows => self.results.clone().into_any_element(),
            Outcome::Message(message) => centered(Label::new(message.clone())),
            Outcome::Error(error) => div()
                .id("database-console-error")
                .size_full()
                .p_3()
                .overflow_y_scroll()
                .child(Label::new(error.clone()).color(Color::Error))
                .into_any_element(),
        };
        v_flex()
            .key_context("DatabaseConsole")
            .on_action(cx.listener(Self::run_statement))
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .h(px(32.))
                    .px_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        IconButton::new("database-run", IconName::PlayFilled)
                            .icon_color(Color::Success)
                            .disabled(running)
                            .tooltip(Tooltip::text("Execute (⌘↩)"))
                            .on_click(cx.listener(|this, _, window, cx| this.run_statement(&RunStatement, window, cx))),
                    )
                    .child(Label::new(self.source.name.clone()).color(Color::Muted))
                    .child(div().flex_1())
                    .children(self.summary.clone().map(|summary| Label::new(summary).color(Color::Muted))),
            )
            .child(
                div()
                    .flex_none()
                    .map(|div| if self.compact_editor { div.h(rems(4.5)) } else { div.h(relative(0.4)).min_h(px(80.)) })
                    .child(self.editor.clone()),
            )
            .child(div().flex_none().h(px(1.)).bg(colors.border_variant))
            .child(div().flex_1().min_h_0().child(results))
    }
}

fn centered(label: Label) -> AnyElement {
    div().size_full().flex().items_center().justify_center().child(label).into_any_element()
}

impl Focusable for QueryConsole {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl EventEmitter<()> for QueryConsole {}

impl Item for QueryConsole {
    type Event = ();

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::Database))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        self.title.clone()
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        Some(format!("{} ({})", self.title, self.source.detail()).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(rows: usize, truncated: bool) -> QueryResult {
        QueryResult {
            columns: vec!["id".into(), "name".into()],
            rows: (0..rows).map(|i| vec![Some(i.to_string()), None]).collect(),
            truncated,
            message: None,
        }
    }

    #[test]
    fn test_summary() {
        assert_eq!(summary(&result(1, false), 7), "1 row in 7 ms");
        assert_eq!(summary(&result(3, false), 12), "3 rows in 12 ms");
        assert_eq!(summary(&result(1000, true), 40), "first 1000 rows in 40 ms");
        let message = QueryResult { message: Some("UPDATE 3".into()), ..Default::default() };
        assert_eq!(summary(&message, 5), "done in 5 ms");
    }

    #[test]
    fn test_table_content_shows_null() {
        let content = table_content(&result(2, false));
        assert_eq!(content.number_of_cols, 2);
        assert_eq!(content.rows.len(), 2);
        assert_eq!(content.headers.as_slice()[0].display_value().map(|v| v.to_string()), Some("id".to_string()));
        assert!(matches!(content.rows[1].as_slice()[1], TableCell::Null));
        assert_eq!(content.rows[1].as_slice()[0].display_value().map(|v| v.to_string()), Some("1".to_string()));
        assert!(matches!(content.line_numbers[1], LineNumber::Line(2)));
    }
}
