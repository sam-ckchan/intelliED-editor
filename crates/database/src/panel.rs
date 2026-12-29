//! The Database tool window: a toolbar, then each data source as a tree of
//! schemas (PostgreSQL) or databases, their tables and views, and columns.
//! Levels load from the database the first time they are expanded.

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;

use gpui::Action;
use gpui::App;
use gpui::AppContext as _;
use gpui::ClickEvent;
use gpui::ClipboardItem;
use gpui::Context;
use gpui::DismissEvent;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Pixels;
use gpui::Point;
use gpui::Render;
use gpui::SharedString;
use gpui::Styled as _;
use gpui::Subscription;
use gpui::Task;
use gpui::WeakEntity;
use gpui::Window;
use gpui::anchored;
use gpui::deferred;
use gpui::div;
use gpui::img;
use ui::ContextMenu;
use ui::Tooltip;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::Workspace;
use workspace::dock::DockPosition;
use workspace::dock::Panel;
use workspace::dock::PanelEvent;

use crate::DatabaseStore;
use crate::NewDataSource;
use crate::ToggleFocus;
use crate::console::QueryConsole;
use crate::driver;
use crate::driver::DbKind;
use crate::driver::QueryResult;
use crate::queries;
use crate::source;
use crate::source::DataSource;
use crate::source_modal::DataSourceModal;

/// A tree node that has children. Schemas and tables name the PostgreSQL database they are in
/// (each is its own connection there); it is empty for MySQL and ClickHouse, where the first
/// level already is the databases.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum NodeKey {
    Source(String),
    /// A PostgreSQL database: source id, database.
    Database(String, String),
    /// Source id, database, schema.
    Schema(String, String, String),
    /// Source id, database, schema, table.
    Table(String, String, String, String),
    /// The source's saved queries.
    Queries(String),
    /// Source id, file.
    Query(String, PathBuf),
}

impl NodeKey {
    fn source_id(&self) -> &str {
        match self {
            NodeKey::Source(id)
            | NodeKey::Database(id, _)
            | NodeKey::Schema(id, ..)
            | NodeKey::Table(id, ..)
            | NodeKey::Queries(id)
            | NodeKey::Query(id, _) => id,
        }
    }

    /// The PostgreSQL database the node's queries run in; empty for the source's own.
    fn database(&self) -> &str {
        match self {
            NodeKey::Source(_) | NodeKey::Queries(_) | NodeKey::Query(..) => "",
            NodeKey::Database(_, db) | NodeKey::Schema(_, db, _) | NodeKey::Table(_, db, ..) => db,
        }
    }
}

/// `source` connected to `database` instead of its own, when one is given.
fn source_in(mut source: DataSource, database: &str) -> DataSource {
    if !database.is_empty() {
        source.database = database.to_string();
    }
    source
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Child {
    name: SharedString,
    /// A column's type and default, or a table's size.
    detail: SharedString,
    /// What a table's size is made of.
    tooltip: SharedString,
    is_view: bool,
}

enum Children {
    Loading,
    Error(SharedString),
    Ready(Vec<Child>),
}

/// One visible row.
enum Row {
    Source {
        source: DataSource,
        expanded: bool,
    },
    Database {
        key: NodeKey,
        name: SharedString,
        expanded: bool,
    },
    Schema {
        depth: usize,
        key: NodeKey,
        name: SharedString,
        expanded: bool,
    },
    Table {
        depth: usize,
        key: NodeKey,
        name: SharedString,
        detail: SharedString,
        tooltip: SharedString,
        is_view: bool,
        expanded: bool,
    },
    Queries {
        key: NodeKey,
        expanded: bool,
    },
    Query {
        key: NodeKey,
        name: SharedString,
    },
    Column {
        depth: usize,
        name: SharedString,
        detail: SharedString,
    },
    Status {
        depth: usize,
        text: SharedString,
        error: bool,
    },
}

pub struct DatabasePanel {
    focus_handle: FocusHandle,
    workspace: WeakEntity<Workspace>,
    store: Entity<DatabaseStore>,
    expanded: HashSet<NodeKey>,
    children: HashMap<NodeKey, Children>,
    loads: HashMap<NodeKey, Task<()>>,
    selected: Option<NodeKey>,
    context_menu: Option<(Entity<ContextMenu>, Point<Pixels>, Subscription)>,
    _store_subscription: Subscription,
}

/// Turns the rows of a listing query into children: the first column is the name; for tables the
/// second says `view`; for columns it is the type and the third the default.
fn children_from_result(key: &NodeKey, result: &QueryResult) -> Vec<Child> {
    result
        .rows
        .iter()
        .filter_map(|row| {
            let name: SharedString = row.first()?.clone()?.into();
            let second = row.get(1).cloned().flatten().unwrap_or_default();
            let (detail, is_view) = match key {
                NodeKey::Source(_) | NodeKey::Database(..) | NodeKey::Queries(_) | NodeKey::Query(..) => {
                    (String::new(), false)
                }
                NodeKey::Schema(..) => (String::new(), second == "view"),
                NodeKey::Table(..) => match row.get(2).cloned().flatten() {
                    Some(default) => (format!("{second} = {default}"), false),
                    None => (second, false),
                },
            };
            Some(Child { name, detail: detail.into(), tooltip: SharedString::default(), is_view })
        })
        .collect()
}

/// Puts the sizes from [`driver::table_sizes_sql`] on their tables.
fn set_table_sizes(tables: &mut [Child], sizes: &QueryResult) {
    let sizes: HashMap<&str, (u64, Option<u64>)> = sizes
        .rows
        .iter()
        .filter_map(|row| {
            let bytes = |ix: usize| row.get(ix)?.as_ref()?.parse::<u64>().ok();
            Some((row.first()?.as_deref()?, (bytes(1)?, bytes(2))))
        })
        .collect();
    for table in tables.iter_mut().filter(|table| !table.is_view) {
        let Some((total, indexes)) = sizes.get(table.name.as_ref()) else {
            continue;
        };
        table.detail = format_size(*total).into();
        if let Some(indexes) = indexes {
            let data = format_size(total.saturating_sub(*indexes));
            table.tooltip = format!("Data {data}, indexes {}", format_size(*indexes)).into();
        }
    }
}

fn format_size(bytes: u64) -> String {
    let mut size = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        // What would round up to 1024 already belongs to the next unit.
        if size < 1023.95 {
            break;
        }
        size /= 1024.;
        unit = next;
    }
    if unit == "B" || size >= 100. { format!("{size:.0} {unit}") } else { format!("{size:.1} {unit}") }
}

impl DatabasePanel {
    pub async fn load(
        workspace: WeakEntity<Workspace>,
        mut cx: gpui::AsyncWindowContext,
    ) -> anyhow::Result<Entity<Self>> {
        workspace.update_in(&mut cx, |workspace, _window, cx| {
            let workspace_handle = cx.entity().downgrade();
            let _ = workspace;
            cx.new(|cx| {
                let store = DatabaseStore::global(cx);
                let subscription = cx.observe(&store, |this: &mut Self, store, cx| {
                    // Forget what was loaded for sources that are gone or changed.
                    let sources = store.read(cx).sources.clone();
                    this.children.retain(|key, _| sources.get(key.source_id()).is_some());
                    cx.notify();
                });
                Self {
                    focus_handle: cx.focus_handle(),
                    workspace: workspace_handle,
                    store,
                    expanded: HashSet::new(),
                    children: HashMap::new(),
                    loads: HashMap::new(),
                    selected: None,
                    context_menu: None,
                    _store_subscription: subscription,
                }
            })
        })
    }

    fn source(&self, id: &str, cx: &App) -> Option<DataSource> {
        self.store.read(cx).sources.get(id).cloned()
    }

    /// The visible rows, in tree order.
    fn rows(&self, cx: &App) -> Vec<Row> {
        let mut rows = Vec::new();
        for source in &self.store.read(cx).sources.sources {
            let key = NodeKey::Source(source.id.clone());
            let expanded = self.expanded.contains(&key);
            rows.push(Row::Source { source: source.clone(), expanded });
            if expanded {
                self.push_queries(source, &mut rows, cx);
                self.push_children(&key, source.kind, 1, &mut rows);
            }
        }
        rows
    }

    fn push_queries(&self, source: &DataSource, rows: &mut Vec<Row>, cx: &App) {
        let store = self.store.read(cx);
        let mut queries = store.queries.iter().filter(|query| query.belongs_to(source, &store.sources)).peekable();
        if queries.peek().is_none() {
            return;
        }
        let key = NodeKey::Queries(source.id.clone());
        let expanded = self.expanded.contains(&key);
        rows.push(Row::Queries { key, expanded });
        if expanded {
            rows.extend(queries.map(|query| Row::Query {
                key: NodeKey::Query(source.id.clone(), query.path.clone()),
                name: query.name().into(),
            }));
        }
    }

    fn push_children(&self, key: &NodeKey, kind: DbKind, depth: usize, rows: &mut Vec<Row>) {
        match self.children.get(key) {
            None | Some(Children::Loading) => rows.push(Row::Status { depth, text: "Loading…".into(), error: false }),
            Some(Children::Error(error)) => rows.push(Row::Status { depth, text: error.clone(), error: true }),
            Some(Children::Ready(children)) if children.is_empty() => {
                rows.push(Row::Status { depth, text: "Empty".into(), error: false });
            }
            Some(Children::Ready(children)) => {
                for child in children {
                    let name = child.name.to_string();
                    let child_key = match key {
                        NodeKey::Source(id) if kind == DbKind::Postgres => NodeKey::Database(id.clone(), name),
                        NodeKey::Source(id) => NodeKey::Schema(id.clone(), String::new(), name),
                        NodeKey::Database(id, db) => NodeKey::Schema(id.clone(), db.clone(), name),
                        NodeKey::Schema(id, db, schema) => NodeKey::Table(id.clone(), db.clone(), schema.clone(), name),
                        NodeKey::Table(..) | NodeKey::Queries(_) | NodeKey::Query(..) => {
                            rows.push(Row::Column { depth, name: child.name.clone(), detail: child.detail.clone() });
                            continue;
                        }
                    };
                    let expanded = self.expanded.contains(&child_key);
                    let (key, name) = (child_key.clone(), child.name.clone());
                    rows.push(match child_key {
                        NodeKey::Database(..) => Row::Database { key, name, expanded },
                        NodeKey::Schema(..) => Row::Schema { depth, key, name, expanded },
                        _ => Row::Table {
                            depth,
                            key,
                            name,
                            detail: child.detail.clone(),
                            tooltip: child.tooltip.clone(),
                            is_view: child.is_view,
                            expanded,
                        },
                    });
                    if expanded {
                        self.push_children(&child_key, kind, depth + 1, rows);
                    }
                }
            }
        }
    }

    fn toggle(&mut self, key: NodeKey, cx: &mut Context<Self>) {
        self.selected = Some(key.clone());
        if !matches!(key, NodeKey::Query(..)) && !self.expanded.remove(&key) {
            self.expanded.insert(key.clone());
            if !matches!(key, NodeKey::Queries(_)) && !self.children.contains_key(&key) {
                self.load_children(key, cx);
            }
        }
        cx.notify();
    }

    /// Lists `key`'s children from the database.
    fn load_children(&mut self, key: NodeKey, cx: &mut Context<Self>) {
        let Some(source) = self.source(key.source_id(), cx) else {
            return;
        };
        let sql = match &key {
            NodeKey::Source(_) if source.kind == DbKind::Postgres => driver::POSTGRES_DATABASES_SQL.to_string(),
            NodeKey::Source(_) | NodeKey::Database(..) => driver::schemas_sql(source.kind).to_string(),
            NodeKey::Schema(_, _, schema) => driver::tables_sql(source.kind, schema),
            NodeKey::Table(_, _, schema, table) => driver::columns_sql(source.kind, schema, table),
            NodeKey::Queries(_) | NodeKey::Query(..) => return,
        };
        let sizes_sql = match &key {
            NodeKey::Schema(_, _, schema) => Some(driver::table_sizes_sql(source.kind, schema)),
            _ => None,
        };
        let source = source_in(source, key.database());
        self.children.insert(key.clone(), Children::Loading);
        let task_key = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let password = source::read_password(source.id.clone()).await;
            let params = source.params(password);
            let result = driver::run(source.kind, params.clone(), sql).await;
            // The tables show without waiting for their sizes.
            let sizes_sql = sizes_sql.filter(|_| result.as_ref().is_ok_and(|result| !result.rows.is_empty()));
            this.update(cx, |this, cx| {
                let children = match result {
                    Ok(result) => Children::Ready(children_from_result(&task_key, &result)),
                    Err(error) => Children::Error(format!("{error:#}").into()),
                };
                this.children.insert(task_key.clone(), children);
                cx.notify();
            })
            .ok();
            let sizes = match sizes_sql {
                Some(sql) => driver::run(source.kind, params, sql).await.log_err(),
                None => None,
            };
            this.update(cx, |this, cx| {
                if let (Some(sizes), Some(Children::Ready(tables))) = (sizes, this.children.get_mut(&task_key)) {
                    set_table_sizes(tables, &sizes);
                    cx.notify();
                }
                this.loads.remove(&task_key);
            })
            .ok();
        });
        self.loads.insert(key, task);
        cx.notify();
    }

    /// Reloads `key` and drops everything loaded below it.
    fn refresh(&mut self, key: NodeKey, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.reload_queries(cx));
        if matches!(key, NodeKey::Queries(_) | NodeKey::Query(..)) {
            return;
        }
        self.children.retain(|loaded, _| !is_under(loaded, &key));
        self.expanded.insert(key.clone());
        self.load_children(key, cx);
    }

    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.reload_queries(cx));
        self.children.clear();
        let expanded_sources: Vec<NodeKey> =
            self.expanded.iter().filter(|key| matches!(key, NodeKey::Source(_))).cloned().collect();
        for key in expanded_sources {
            self.load_children(key, cx);
        }
    }

    fn new_data_source(&mut self, _: &NewDataSource, window: &mut Window, cx: &mut Context<Self>) {
        self.open_source_modal(None, window, cx);
    }

    fn open_source_modal(&self, source: Option<DataSource>, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.toggle_modal(window, cx, |window, cx| DataSourceModal::new(source, window, cx));
            })
            .ok();
    }

    fn delete_source(&self, source: DataSource, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("Delete data source \"{}\"?", source.name),
            Some(
                "Its saved password is removed from the Keychain. The database is not touched and saved queries are kept.",
            ),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| {
                    this.expanded.retain(|key| key.source_id() != source.id);
                    this.store.update(cx, |store, cx| store.remove(&source.id, cx));
                })
                .ok();
            }
        })
        .detach();
    }

    /// Opens a console tab on `source`, with `sql` in it, run at once when `run`.
    fn open_console(
        &self,
        source: DataSource,
        title: String,
        sql: String,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace
            .update(cx, |workspace, cx| {
                let console = cx.new(|cx| QueryConsole::new(source, title.into(), &sql, run, window, cx));
                workspace.add_item_to_active_pane(Box::new(console), None, true, window, cx);
            })
            .ok();
    }

    /// Opens a saved query in a console on the source it was saved from, or shows the tab it is
    /// already open in.
    fn open_query(&self, key: &NodeKey, window: &mut Window, cx: &mut Context<Self>) {
        let NodeKey::Query(id, path) = key else {
            return;
        };
        let Some(source) = self.source(id, cx) else {
            return;
        };
        self.workspace
            .update(cx, |workspace, cx| {
                let open = workspace.items_of_type::<QueryConsole>(cx).find(|item| item.read(cx).path() == Some(path));
                if let Some(console) = open {
                    workspace.activate_item(&console, true, true, window, cx);
                    return;
                }
                let text = match std::fs::read_to_string(path) {
                    Ok(text) => text,
                    Err(error) => {
                        workspace.show_error(anyhow::anyhow!("opening {}: {error}", path.display()), cx);
                        return;
                    }
                };
                let (target, sql) = queries::parse(&text);
                let database = target.filter(|target| target.source == source.id).map(|target| target.database);
                let source = source_in(source, &database.unwrap_or_default());
                let sql = sql.to_string();
                let console = cx.new(|cx| QueryConsole::open(source, path.clone(), text, &sql, window, cx));
                workspace.add_item_to_active_pane(Box::new(console), None, true, window, cx);
            })
            .ok();
    }

    fn delete_query(&self, path: &Path, cx: &mut Context<Self>) {
        if let Err(error) = trash::delete_with_info(path) {
            let error = anyhow::anyhow!("deleting {}: {error}", path.display());
            self.workspace.update(cx, |workspace, cx| workspace.show_error(error, cx)).ok();
        }
        self.store.update(cx, |store, cx| store.reload_queries(cx));
    }

    fn open_table(&self, key: &NodeKey, window: &mut Window, cx: &mut Context<Self>) {
        let NodeKey::Table(id, db, schema, table) = key else {
            return;
        };
        let Some(source) = self.source(id, cx) else {
            return;
        };
        let sql = driver::preview_sql(source.kind, schema, table);
        self.open_console(source_in(source, db), format!("{schema}.{table}"), sql, true, window, cx);
    }

    /// A console on `key`'s source, connected to the PostgreSQL database `key` is in.
    fn new_console(&self, key: &NodeKey, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(source) = self.source(key.source_id(), cx) {
            let title = match key.database() {
                "" => source.name.clone(),
                db => format!("{db} [{}]", source.name),
            };
            self.open_console(source_in(source, key.database()), title, String::new(), false, window, cx);
        }
    }

    fn deploy_context_menu(
        &mut self,
        key: NodeKey,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = Some(key.clone());
        let Some(source) = self.source(key.source_id(), cx) else {
            return;
        };
        let panel = cx.entity().downgrade();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            let on = |f: MenuAction| {
                let panel = panel.clone();
                move |window: &mut Window, cx: &mut App| {
                    panel.update(cx, |this, cx| f(this, window, cx)).ok();
                }
            };
            let mut menu = menu;
            if let NodeKey::Table(_, _, schema, table) = &key {
                let open_key = key.clone();
                let name = format!("{schema}.{table}");
                menu = menu
                    .entry(
                        "Open Data",
                        None,
                        on(Box::new(move |this, window, cx| this.open_table(&open_key, window, cx))),
                    )
                    .entry("Copy Name", None, move |_, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))
                    })
                    .separator();
            }
            if let NodeKey::Query(_, path) = &key {
                let open_key = key.clone();
                let reveal = path.clone();
                let delete = path.clone();
                return menu
                    .entry("Open", None, on(Box::new(move |this, window, cx| this.open_query(&open_key, window, cx))))
                    .entry(ui::utils::reveal_in_file_manager_label(), None, move |_, cx| cx.reveal_path(&reveal))
                    .separator()
                    .entry("Move to Trash", None, on(Box::new(move |this, _, cx| this.delete_query(&delete, cx))));
            }
            let console_key = key.clone();
            let refresh_key = key.clone();
            menu = menu
                .entry(
                    "New Query Console",
                    None,
                    on(Box::new(move |this, window, cx| this.new_console(&console_key, window, cx))),
                )
                .entry("Refresh", None, on(Box::new(move |this, _, cx| this.refresh(refresh_key.clone(), cx))));
            if matches!(key, NodeKey::Source(_)) {
                let edit_source = source.clone();
                let delete_source = source.clone();
                menu = menu
                    .separator()
                    .entry(
                        "Edit Data Source…",
                        None,
                        on(Box::new(move |this, window, cx| {
                            this.open_source_modal(Some(edit_source.clone()), window, cx)
                        })),
                    )
                    .entry(
                        "Delete Data Source",
                        None,
                        on(Box::new(move |this, window, cx| this.delete_source(delete_source.clone(), window, cx))),
                    );
            }
            menu
        });
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, _, cx| {
            this.context_menu = None;
            cx.notify();
        });
        window.focus(&menu.focus_handle(cx), cx);
        self.context_menu = Some((menu, position, subscription));
        cx.notify();
    }

    fn render_row(&self, ix: usize, row: &Row, cx: &Context<Self>) -> AnyElement {
        let (depth, key, expandable, expanded) = match row {
            Row::Source { source, expanded } => (0, Some(NodeKey::Source(source.id.clone())), true, *expanded),
            Row::Database { key, expanded, .. } => (1, Some(key.clone()), true, *expanded),
            Row::Schema { depth, key, expanded, .. } | Row::Table { depth, key, expanded, .. } => {
                (*depth, Some(key.clone()), true, *expanded)
            }
            Row::Queries { key, expanded } => (1, Some(key.clone()), true, *expanded),
            Row::Query { key, .. } => (2, Some(key.clone()), false, false),
            Row::Column { depth, .. } => (*depth, None, false, false),
            Row::Status { depth, .. } => (*depth, None, false, false),
        };
        let dark = !cx.theme().appearance.is_light();
        let (icon, label, detail, label_color) = match row {
            Row::Source { source, .. } => (
                Some(img(source_icon(source.kind, dark)).size(IconSize::Small.rems()).flex_none().into_any_element()),
                SharedString::from(source.name.clone()),
                Some(SharedString::from(source.detail())),
                Color::Default,
            ),
            Row::Database { name, .. } => (Some(tree_icon("database")), name.clone(), None, Color::Default),
            Row::Schema { name, .. } => (Some(tree_icon("schema")), name.clone(), None, Color::Default),
            Row::Table { name, detail, is_view, .. } => (
                Some(tree_icon(if *is_view { "view" } else { "table" })),
                name.clone(),
                Some(detail.clone()),
                Color::Default,
            ),
            Row::Queries { .. } => (
                Some(Icon::new(IconName::Folder).size(IconSize::Small).color(Color::Muted).into_any_element()),
                "Saved Queries".into(),
                None,
                Color::Default,
            ),
            Row::Query { name, .. } => (
                Some(Icon::new(IconName::Terminal).size(IconSize::Small).color(Color::Muted).into_any_element()),
                name.clone(),
                None,
                Color::Default,
            ),
            Row::Column { name, detail, .. } => {
                (Some(tree_icon("column")), name.clone(), Some(detail.clone()), Color::Default)
            }
            Row::Status { text, error, .. } => {
                (None, text.clone(), None, if *error { Color::Error } else { Color::Muted })
            }
        };
        let selected = key.is_some() && key == self.selected;
        let colors = cx.theme().colors();
        let mut element = h_flex()
            .id(("database-row", ix))
            .w_full()
            .h(rems(1.75))
            .pl(px(8. + depth as f32 * 16.))
            .pr_2()
            .gap_1p5()
            .when(selected, |row| row.bg(colors.ghost_element_selected))
            .hover(|style| style.bg(colors.ghost_element_hover))
            .child(div().w(px(12.)).flex_none().when(expandable, |div| {
                div.child(
                    Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                )
            }))
            .children(icon)
            // As IntelliJ, the name keeps its width and the muted detail is cut first.
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(relative(0.75))
                    .overflow_hidden()
                    .child(Label::new(label).color(label_color).single_line().truncate()),
            )
            .children(detail.map(|detail| {
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .child(Label::new(detail).color(Color::Muted).size(LabelSize::Small).single_line().truncate())
            }));
        let tooltip = match row {
            Row::Table { tooltip, .. } => tooltip.clone(),
            // A long default is cut off in the row.
            Row::Column { detail, .. } => detail.clone(),
            _ => SharedString::default(),
        };
        if !tooltip.is_empty() {
            element = element.tooltip(Tooltip::text(tooltip));
        }
        if let Some(key) = key {
            let click_key = key.clone();
            let is_table = matches!(row, Row::Table { .. });
            let is_query = matches!(row, Row::Query { .. });
            element = element
                .cursor_pointer()
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if is_table && event.click_count() > 1 {
                        this.open_table(&click_key, window, cx);
                    } else if is_query && event.click_count() > 1 {
                        this.open_query(&click_key, window, cx);
                    } else {
                        this.toggle(click_key.clone(), cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.deploy_context_menu(key.clone(), event.position, window, cx);
                        cx.stop_propagation();
                    }),
                );
        }
        element.into_any_element()
    }
}

/// The data source's brand icon, in colour (OpenIDEA's, after IntelliJ's).
const fn source_icon(kind: driver::DbKind, dark: bool) -> &'static str {
    match (kind, dark) {
        (driver::DbKind::Postgres, false) => "icons/database/postgres.svg",
        (driver::DbKind::Postgres, true) => "icons/database/postgres_dark.svg",
        (driver::DbKind::MySql, false) => "icons/database/mysql.svg",
        (driver::DbKind::MySql, true) => "icons/database/mysql_dark.svg",
        (driver::DbKind::ClickHouse, _) => "icons/database/clickhouse.svg",
    }
}

/// A schema, table, view or column glyph from `icons/database`, tinted like other tree icons.
fn tree_icon(name: &str) -> AnyElement {
    Icon::from_path(format!("icons/database/{name}.svg")).size(IconSize::Small).color(Color::Muted).into_any_element()
}

type MenuAction = Box<dyn Fn(&mut DatabasePanel, &mut Window, &mut Context<DatabasePanel>)>;

/// Whether `node` is `ancestor` or below it.
fn is_under(node: &NodeKey, ancestor: &NodeKey) -> bool {
    match (ancestor, node) {
        (NodeKey::Source(a), node) => node.source_id() == a,
        (NodeKey::Database(a, d), node) => {
            !matches!(node, NodeKey::Source(_)) && node.source_id() == a && node.database() == d
        }
        (NodeKey::Schema(a, d, s), NodeKey::Schema(b, e, t) | NodeKey::Table(b, e, t, _)) => a == b && d == e && s == t,
        (NodeKey::Table(..), node) => node == ancestor,
        _ => false,
    }
}

impl Render for DatabasePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows(cx);
        let toolbar = h_flex()
            .flex_none()
            .px_2()
            .py_1()
            .gap_1()
            .child(
                IconButton::new("database-add", IconName::Plus)
                    .tooltip(Tooltip::text("New Data Source"))
                    .on_click(cx.listener(|this, _, window, cx| this.new_data_source(&NewDataSource, window, cx))),
            )
            .child(IconButton::new("database-refresh", IconName::RotateCw).tooltip(Tooltip::text("Refresh")).on_click(
                cx.listener(|this, _, _, cx| match this.selected.clone() {
                    Some(key) => this.refresh(key, cx),
                    None => this.refresh_all(cx),
                }),
            ))
            .child(
                IconButton::new("database-console", IconName::Terminal)
                    .tooltip(Tooltip::text("New Query Console"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let key = this.selected.clone().or_else(|| {
                            this.store.read(cx).sources.sources.first().map(|source| NodeKey::Source(source.id.clone()))
                        });
                        if let Some(key) = key {
                            this.new_console(&key, window, cx);
                        }
                    })),
            );
        let body = if rows.is_empty() {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(Label::new("No data sources").color(Color::Muted))
                .child(
                    Button::new("database-add-first", "Add Data Source")
                        .on_click(cx.listener(|this, _, window, cx| this.new_data_source(&NewDataSource, window, cx))),
                )
                .into_any_element()
        } else {
            v_flex()
                .id("database-tree")
                .size_full()
                .overflow_y_scroll()
                .children(rows.iter().enumerate().map(|(ix, row)| self.render_row(ix, row, cx)))
                .into_any_element()
        };
        v_flex()
            .key_context("DatabasePanel")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::new_data_source))
            .size_full()
            .child(toolbar)
            .child(div().flex_1().min_h_0().child(body))
            .children(self.context_menu.as_ref().map(|(menu, position, _)| {
                deferred(anchored().position(*position).anchor(gpui::Anchor::TopLeft).child(menu.clone()))
                    .with_priority(1)
            }))
    }
}

impl Focusable for DatabasePanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for DatabasePanel {}

impl Panel for DatabasePanel {
    fn persistent_name() -> &'static str {
        "Database Panel"
    }

    fn panel_key() -> &'static str {
        "DatabasePanel"
    }

    fn position(&self, _: &Window, _: &App) -> DockPosition {
        DockPosition::Right
    }

    fn default_size(&self, _: &Window, _: &App) -> Pixels {
        px(340.)
    }

    fn icon(&self, _: &Window, _: &App) -> Option<IconName> {
        Some(IconName::Database)
    }

    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        Some("Database")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }

    fn activation_priority(&self) -> u32 {
        9
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(rows: &[[&str; 2]]) -> QueryResult {
        QueryResult {
            columns: vec!["a".into(), "b".into()],
            rows: rows.iter().map(|row| row.iter().map(|v| Some(v.to_string())).collect()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn test_children_from_result() {
        let source = NodeKey::Source("s".into());
        assert_eq!(children_from_result(&source, &result(&[["public", ""]]))[0].name.as_ref(), "public");
        let database = NodeKey::Database("s".into(), "app".into());
        assert_eq!(children_from_result(&database, &result(&[["public", ""]]))[0].name.as_ref(), "public");
        let schema = NodeKey::Schema("s".into(), "app".into(), "public".into());
        let tables = children_from_result(&schema, &result(&[["users", "table"], ["active", "view"]]));
        assert!(!tables[0].is_view);
        assert!(tables[1].is_view);
        let table = NodeKey::Table("s".into(), "app".into(), "public".into(), "users".into());
        assert_eq!(children_from_result(&table, &result(&[["id", "integer"]]))[0].detail.as_ref(), "integer");
        let with_defaults = QueryResult {
            rows: vec![
                vec![Some("status".into()), Some("varchar".into()), Some("'new'".into())],
                vec![Some("note".into()), Some("text".into()), None],
            ],
            ..Default::default()
        };
        let columns = children_from_result(&table, &with_defaults);
        assert_eq!(columns[0].detail.as_ref(), "varchar = 'new'");
        assert_eq!(columns[1].detail.as_ref(), "text");
        // A NULL name is skipped.
        let with_null = QueryResult { rows: vec![vec![None, None]], ..result(&[]) };
        assert!(children_from_result(&source, &with_null).is_empty());
    }

    #[test]
    fn test_set_table_sizes() {
        let schema = NodeKey::Schema("s".into(), "app".into(), "public".into());
        let mut tables =
            children_from_result(&schema, &result(&[["users", "table"], ["active", "view"], ["new", "table"]]));
        let row = |name: &str, total: &str, indexes: Option<&str>| {
            vec![Some(name.to_string()), Some(total.to_string()), indexes.map(String::from)]
        };
        let sizes = QueryResult {
            rows: vec![row("users", "3145728", Some("1048576")), row("active", "5", None)],
            ..Default::default()
        };
        set_table_sizes(&mut tables, &sizes);
        assert_eq!(tables[0].detail.as_ref(), "3.0 MB");
        assert_eq!(tables[0].tooltip.as_ref(), "Data 2.0 MB, indexes 1.0 MB");
        // Views and tables without a known size show none.
        assert_eq!(tables[1].detail.as_ref(), "");
        assert_eq!(tables[2].detail.as_ref(), "");
        // ClickHouse gives only the total.
        let clickhouse = QueryResult { rows: vec![vec![Some("new".into()), Some("10".into())]], ..Default::default() };
        set_table_sizes(&mut tables, &clickhouse);
        assert_eq!((tables[2].detail.as_ref(), tables[2].tooltip.as_ref()), ("10 B", ""));
    }

    #[test]
    fn test_format_size() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(16 * 1024), "16.0 KB");
        assert_eq!(format_size(1024 * 1024 - 1), "1.0 MB");
        assert_eq!(format_size(300 * 1024 * 1024), "300 MB");
        assert_eq!(format_size(5 << 40), "5.0 TB");
        assert_eq!(format_size(5000 << 40), "5000 TB");
    }

    #[test]
    fn test_source_icon_is_an_embedded_asset_per_kind_and_appearance() {
        for kind in driver::DbKind::ALL {
            for dark in [false, true] {
                let path = source_icon(kind, dark);
                let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets").join(path);
                assert!(file.is_file(), "{path}");
            }
        }
        assert_eq!(source_icon(driver::DbKind::Postgres, true), "icons/database/postgres_dark.svg");
        assert_eq!(source_icon(driver::DbKind::ClickHouse, false), "icons/database/clickhouse.svg");
    }

    #[test]
    fn test_is_under() {
        let source = NodeKey::Source("s".into());
        let database = NodeKey::Database("s".into(), "app".into());
        let schema = NodeKey::Schema("s".into(), "app".into(), "public".into());
        let table = NodeKey::Table("s".into(), "app".into(), "public".into(), "t".into());
        let other_schema = NodeKey::Schema("s".into(), "app".into(), "other".into());
        // The same schema name in another PostgreSQL database is a different node.
        let other_db_schema = NodeKey::Schema("s".into(), "logs".into(), "public".into());
        assert!(is_under(&table, &source));
        assert!(is_under(&table, &database));
        assert!(is_under(&schema, &database));
        assert!(is_under(&database, &database));
        assert!(!is_under(&other_db_schema, &database));
        assert!(!is_under(&source, &database));
        assert!(is_under(&table, &schema));
        assert!(!is_under(&table, &other_schema));
        assert!(!is_under(&table, &other_db_schema));
        assert!(is_under(&schema, &schema));
        assert!(!is_under(&source, &schema));
        assert!(!is_under(&NodeKey::Source("x".into()), &source));
    }

    #[test]
    fn test_node_database_and_source_in() {
        let source = DataSource {
            id: "s".into(),
            name: "pg".into(),
            kind: DbKind::Postgres,
            host: "h".into(),
            port: 5432,
            user: "u".into(),
            database: "postgres".into(),
        };
        assert_eq!(NodeKey::Source("s".into()).database(), "");
        let table = NodeKey::Table("s".into(), "app".into(), "public".into(), "t".into());
        assert_eq!(table.database(), "app");
        assert_eq!(source_in(source.clone(), table.database()).database, "app");
        // MySQL and ClickHouse nodes keep the source's own database.
        assert_eq!(source_in(source, "").database, "postgres");
    }
}
