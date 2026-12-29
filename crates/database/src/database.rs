//! The Database tool window (right dock), as in IntelliJ / OpenIDEA: data
//! sources for PostgreSQL, MySQL and ClickHouse, a schema tree, and query
//! consoles whose results show in a grid. See `spec/database.md`.

mod console;
pub mod driver;
mod panel;
mod queries;
mod save_modal;
mod source;
mod source_modal;

use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Global;
use gpui::actions;
pub use panel::DatabasePanel;
use workspace::Workspace;

use crate::queries::SavedQuery;
use crate::source::DataSource;
use crate::source::DataSources;

actions!(
    database,
    [
        /// Shows or hides the Database tool window.
        ToggleFocus,
        /// Adds a data source.
        NewDataSource,
        /// Runs the statement under the cursor (or the selection) in a query console.
        RunStatement,
    ]
);

/// The data sources and saved queries every window shares.
pub(crate) struct DatabaseStore {
    pub(crate) sources: DataSources,
    pub(crate) queries: Vec<SavedQuery>,
}

struct GlobalDatabaseStore(Entity<DatabaseStore>);

impl Global for GlobalDatabaseStore {}

impl DatabaseStore {
    pub(crate) fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalDatabaseStore>().0.clone()
    }

    /// Adds or replaces a source and saves the list.
    pub(crate) fn upsert(&mut self, source: DataSource, cx: &mut Context<Self>) {
        self.sources.upsert(source);
        self.save(cx);
    }

    pub(crate) fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        self.sources.remove(id);
        let id = id.to_string();
        cx.background_spawn(source::delete_password(id)).detach();
        self.save(cx);
    }

    /// Lists the saved queries again.
    pub(crate) fn reload_queries(&mut self, cx: &mut Context<Self>) {
        self.queries = queries::list(&queries::root_dir());
        cx.notify();
    }

    fn save(&self, cx: &mut Context<Self>) {
        let sources = self.sources.clone();
        cx.background_spawn(async move {
            if let Err(error) = sources.save(&DataSources::file_path()) {
                log::error!("saving data sources: {error:#}");
            }
        })
        .detach();
        cx.notify();
    }
}

pub fn init(cx: &mut App) {
    let sources = DataSources::load(&DataSources::file_path());
    let store = cx.new(|_| DatabaseStore { sources, queries: queries::list(&queries::root_dir()) });
    cx.set_global(GlobalDatabaseStore(store));
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &ToggleFocus, window, cx| {
            workspace.toggle_panel_focus::<DatabasePanel>(window, cx);
        });
    })
    .detach();
}
