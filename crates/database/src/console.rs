//! A query console tab: a SQL editor for one data source over its results, a grid or, for a plan,
//! message or error, text. `cmd-enter` runs the statement under the cursor, or the selection;
//! `cmd-s` saves the console as a query, which then follows every edit.

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;

use editor::Editor;
use editor::EditorEvent;
use editor::HighlightKey;
use editor::MinimapVisibility;
use editor::MultiBufferOffset;
use editor::actions::MoveToBeginning;
use gpui::App;
use gpui::AppContext as _;
use gpui::ClipboardItem;
use gpui::Context;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::HighlightStyle;
use gpui::IntoElement;
use gpui::ParentElement as _;
use gpui::Render;
use gpui::SharedString;
use gpui::Styled as _;
use gpui::Task;
use gpui::Window;
use gpui::div;
use gpui::relative;
use language::Buffer;
use language::language_settings::SoftWrap;
use project::Project;
use tabular_data_preview::TableView;
use tabular_data_preview::types::LineNumber;
use tabular_data_preview::types::TableCell;
use tabular_data_preview::types::TableLikeContent;
use ui::Tooltip;
use ui::prelude::*;
use ui::table_row::TableRow;
use workspace::Item;
use workspace::Workspace;
use workspace::item::ItemEvent;
use workspace::item::SaveOptions;

use crate::DatabaseStore;
use crate::RunStatement;
use crate::driver;
use crate::driver::QueryResult;
use crate::queries;
use crate::queries::Target;
use crate::queries::Update;
use crate::save_modal::SaveQueryModal;
use crate::source;
use crate::source::DataSource;

/// How long after the last edit a saved query is written.
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// What the results area shows.
enum Outcome {
    Idle,
    Running,
    Rows(QueryResult),
    /// A plan, a message or an error, in the output editor.
    Text {
        copy_label: &'static str,
    },
}

/// The saved query a console edits.
struct QueryFile {
    path: PathBuf,
    /// The file's text as last read or written, to notice a change by something else.
    last: String,
    /// Edits not written yet.
    pending: bool,
}

pub struct QueryConsole {
    source: DataSource,
    title: SharedString,
    editor: Entity<Editor>,
    results: Entity<TableView>,
    /// Read-only, so that its text can be selected and copied.
    output: Entity<Editor>,
    outcome: Outcome,
    /// "12 rows in 30 ms" for the last run.
    summary: Option<SharedString>,
    run_task: Option<Task<()>>,
    /// A table's data: a few lines of SQL over a grid that takes the rest of the tab.
    compact_editor: bool,
    file: Option<QueryFile>,
    /// Why the saved query isn't up to date.
    save_error: Option<SharedString>,
    save_task: Option<Task<()>>,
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
            let buffer = cx.new(|cx| {
                let mut buffer = Buffer::local(sql, cx);
                buffer.set_fallback_syntax(Some("SQL"), cx);
                buffer
            });
            let mut editor = Editor::for_buffer(buffer, None, window, cx);
            editor.set_placeholder_text("Type SQL, then ⌘↩ to run the statement under the cursor", window, cx);
            editor
        });
        cx.subscribe(&editor, |this, _, event, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                this.save_soon(cx);
            }
        })
        .detach();
        cx.on_release(|this, cx| this.write_pending(cx)).detach();
        cx.on_app_quit(|this, cx| {
            this.write_pending(cx);
            async {}
        })
        .detach();
        let results = cx.new(|cx| TableView::new(window, cx));
        let output = cx.new(|cx| {
            let mut editor = Editor::multi_line(window, cx);
            editor.set_read_only(true);
            editor.set_show_gutter(false, cx);
            editor.set_show_indent_guides(false, cx);
            editor.set_show_wrap_guides(false, cx);
            editor.set_minimap_visibility(MinimapVisibility::Disabled, window, cx);
            editor
        });
        let mut this = Self {
            source,
            title,
            editor,
            results,
            output,
            outcome: Outcome::Idle,
            summary: None,
            run_task: None,
            compact_editor: run,
            file: None,
            save_error: None,
            save_task: None,
        };
        if run {
            this.run_sql(sql.to_string(), window, cx);
        }
        this
    }

    /// A console on the saved query at `path`, whose whole text is `text` and its SQL `sql`.
    pub fn open(
        source: DataSource,
        path: PathBuf,
        text: String,
        sql: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(source, queries::name(&path).into(), sql, false, window, cx);
        this.file = Some(QueryFile { path, last: text, pending: false });
        this
    }

    /// The saved query this console edits.
    pub fn path(&self) -> Option<&Path> {
        self.file.as_ref().map(|file| file.path.as_path())
    }

    fn file_text(&self, cx: &App) -> anyhow::Result<String> {
        queries::render(&Target::new(&self.source), &self.editor.read(cx).text(cx))
    }

    /// Saves the console as a new query called `name`.
    pub fn save_new(&mut self, name: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let text = self.file_text(cx)?;
        let path = queries::create(&queries::root_dir(), self.source.kind, name, &text)?;
        self.title = queries::name(&path).into();
        self.file = Some(QueryFile { path, last: text, pending: false });
        self.save_error = None;
        DatabaseStore::global(cx).update(cx, |store, cx| store.reload_queries(cx));
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
        Ok(())
    }

    fn save_soon(&mut self, cx: &Context<Self>) {
        let Some(file) = &mut self.file else {
            return;
        };
        file.pending = true;
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| {
                this.write_pending(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    fn write_pending(&mut self, cx: &App) {
        if self.file.as_ref().is_some_and(|file| file.pending) {
            self.write(false, cx);
        }
    }

    /// Writes the saved query; `force` overwrites what something else changed in it.
    fn write(&mut self, force: bool, cx: &App) {
        let text = self.file_text(cx);
        let Some(file) = &mut self.file else {
            return;
        };
        let result = text.and_then(|text| Ok((queries::update(&file.path, &file.last, &text, force)?, text)));
        self.save_error = match result {
            Ok((Update::Saved, text)) => {
                file.last = text;
                file.pending = false;
                None
            }
            Ok((Update::Changed, _)) => Some("Not saved: the file changed on disk. ⌘S overwrites it.".into()),
            Ok((Update::Gone, _)) => {
                self.file = None;
                Some("Not saved: the file was deleted. ⌘S saves it again.".into())
            }
            Err(error) => {
                log::error!("saving a query: {error:#}");
                Some(format!("Not saved: {error:#}").into())
            }
        };
    }

    /// `cmd-s`: writes the saved query, or asks for a name for a new one.
    fn save_query(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.file.is_some() {
            self.write(true, cx);
            cx.notify();
        }
        if self.file.is_some() {
            return;
        }
        let console = cx.entity();
        // The workspace is busy while it saves an item.
        window.defer(cx, move |window, cx| {
            if let Some(workspace) = Workspace::for_window(window, cx) {
                workspace.update(cx, |workspace, cx| {
                    workspace.toggle_modal(window, cx, |window, cx| SaveQueryModal::new(console, window, cx));
                });
            }
        });
    }

    fn run_statement(&mut self, _: &RunStatement, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = self.statement_to_run(cx) else {
            return;
        };
        self.run_sql(sql, window, cx);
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

    fn run_sql(&mut self, sql: String, window: &Window, cx: &mut Context<Self>) {
        self.outcome = Outcome::Running;
        self.summary = None;
        self.results.update(cx, |results, cx| results.set_loading(true, cx));
        let source = self.source.clone();
        let started = Instant::now();
        self.run_task = Some(cx.spawn_in(window, async move |this, cx| {
            let explain = driver::is_explain(&sql);
            let password = source::read_password(source.id.clone()).await;
            let result = driver::run(source.kind, source.params(password), sql).await;
            let elapsed = started.elapsed().as_millis();
            this.update_in(cx, |this, window, cx| {
                this.show_result(result, explain, elapsed, window, cx);
                this.run_task = None;
            })
            .ok();
        }));
        cx.notify();
    }

    fn show_result(
        &mut self,
        result: anyhow::Result<QueryResult>,
        explain: bool,
        elapsed_ms: u128,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.results.update(cx, |results, cx| results.set_loading(false, cx));
        self.summary = result.as_ref().ok().map(|result| summary(result, elapsed_ms).into());
        match result {
            Err(error) => self.show_text(&format!("{error:#}"), "Copy Error", true, window, cx),
            Ok(QueryResult { message: Some(message), .. }) => {
                self.show_text(&message, "Copy Message", false, window, cx);
            }
            // As a grid, a plan is a row per line that can only be copied line by line.
            Ok(result) if explain && result.columns.len() == 1 => {
                self.summary = Some(format!("done in {elapsed_ms} ms").into());
                self.show_text(&plan_text(&result), "Copy Plan", false, window, cx);
            }
            Ok(result) => {
                let content = table_content(&result);
                self.results.update(cx, |results, cx| results.set_contents(content, cx));
                self.outcome = Outcome::Rows(result);
            }
        }
        cx.notify();
    }

    fn show_text(
        &mut self,
        text: &str,
        copy_label: &'static str,
        error: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.output.update(cx, |output, cx| {
            // Indentation is what a plan is read by, so only messages wrap.
            output
                .set_soft_wrap_mode(if copy_label == "Copy Plan" { SoftWrap::None } else { SoftWrap::EditorWidth }, cx);
            output.set_text(text, window, cx);
            output.move_to_beginning(&MoveToBeginning, window, cx);
            let ranges = if error {
                let buffer = output.buffer().read(cx).snapshot(cx);
                vec![buffer.anchor_before(MultiBufferOffset(0))..buffer.anchor_after(buffer.len())]
            } else {
                Vec::new()
            };
            let style = HighlightStyle { color: Some(Color::Error.color(cx)), ..Default::default() };
            output.highlight_text(HighlightKey::Editor, ranges, style, cx);
        });
        self.outcome = Outcome::Text { copy_label };
    }

    /// The whole result as text, a grid tab-separated with its headings.
    fn result_text(&self, cx: &App) -> Option<String> {
        match &self.outcome {
            Outcome::Idle | Outcome::Running => None,
            Outcome::Rows(result) => Some(tab_separated(result)),
            Outcome::Text { .. } => Some(self.output.read(cx).text(cx)),
        }
    }
}

/// A plan's lines, one per row.
fn plan_text(result: &QueryResult) -> String {
    let lines = result.rows.iter().map(|row| row.first().and_then(Option::as_deref).unwrap_or_default());
    lines.collect::<Vec<_>>().join("\n")
}

/// The result as spreadsheets paste it: tabs between fields, quotes around one with a tab, quote or
/// newline in it. NULL is empty.
fn tab_separated(result: &QueryResult) -> String {
    let field = |value: &str| {
        if value.contains(['\t', '\n', '\r', '"']) {
            format!("\"{}\"", value.replace('"', "\"\""))
        } else {
            value.to_string()
        }
    };
    let headings = result.columns.iter().map(|column| field(column)).collect::<Vec<_>>();
    let rows =
        result.rows.iter().map(|row| row.iter().map(|value| field(value.as_deref().unwrap_or_default())).collect());
    std::iter::once(headings).chain(rows).map(|fields| fields.join("\t")).collect::<Vec<_>>().join("\n")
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
            Outcome::Rows(_) => self.results.clone().into_any_element(),
            Outcome::Text { .. } => div().size_full().pl_2().pt_1().child(self.output.clone()).into_any_element(),
        };
        let copy_label = match &self.outcome {
            Outcome::Idle | Outcome::Running => None,
            Outcome::Rows(_) => Some("Copy Results"),
            Outcome::Text { copy_label } => Some(*copy_label),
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
                    .when(self.file.is_none(), |toolbar| {
                        toolbar.child(
                            Button::new("database-save", "Save")
                                .tooltip(Tooltip::text("Save Query (⌘S)"))
                                .on_click(cx.listener(|this, _, window, cx| this.save_query(window, cx))),
                        )
                    })
                    .children(self.save_error.clone().map(|error| Label::new(error).color(Color::Error).truncate()))
                    .child(div().flex_1())
                    .children(self.summary.clone().map(|summary| Label::new(summary).color(Color::Muted)))
                    .children(copy_label.map(|label| {
                        IconButton::new("database-copy", IconName::Copy).tooltip(Tooltip::text(label)).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(text) = this.result_text(cx) {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                }
                            }),
                        )
                    })),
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

impl EventEmitter<ItemEvent> for QueryConsole {}

impl Item for QueryConsole {
    type Event = ItemEvent;

    fn to_item_events(event: &Self::Event, f: &mut dyn FnMut(ItemEvent)) {
        f(*event);
    }

    fn can_save(&self, _: &App) -> bool {
        true
    }

    fn save(
        &mut self,
        _: SaveOptions,
        _: Entity<Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<anyhow::Result<()>> {
        self.save_query(window, cx);
        Task::ready(Ok(()))
    }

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

    #[test]
    fn test_plan_text_keeps_indentation() {
        let line = |line: &str| vec![Some(line.to_string())];
        let plan = QueryResult {
            columns: vec!["QUERY PLAN".into()],
            rows: vec![line("Limit"), line("  ->  Seq Scan on t"), vec![None], line("{\n  \"a\": 1\n}")],
            ..Default::default()
        };
        assert_eq!(plan_text(&plan), "Limit\n  ->  Seq Scan on t\n\n{\n  \"a\": 1\n}");
    }

    #[test]
    fn test_tab_separated() {
        let mut result = result(1, false);
        result.rows.push(vec![Some("a\tb".into()), Some("say \"hi\"\nbye".into())]);
        assert_eq!(tab_separated(&result), "id\tname\n0\t\n\"a\tb\"\t\"say \"\"hi\"\"\nbye\"");
    }
}
