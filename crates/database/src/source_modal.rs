//! Add / edit a data source: kind, name, host, port, user, password and
//! database, with Test Connection.

use editor::Editor;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::DismissEvent;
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
use ui::TintColor;
use ui::prelude::*;
use workspace::ModalView;

use crate::DatabaseStore;
use crate::driver;
use crate::driver::DbKind;
use crate::source;
use crate::source::DataSource;

/// The form's text fields, in order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Name,
    Host,
    Port,
    User,
    Password,
    Database,
}

impl Field {
    const ALL: [Field; 6] = [Field::Name, Field::Host, Field::Port, Field::User, Field::Password, Field::Database];

    const fn label(self) -> &'static str {
        match self {
            Field::Name => "Name",
            Field::Host => "Host",
            Field::Port => "Port",
            Field::User => "User",
            Field::Password => "Password",
            Field::Database => "Database",
        }
    }
}

pub struct DataSourceModal {
    /// The source being edited; `None` for a new one.
    editing: Option<String>,
    kind: DbKind,
    editors: Vec<(Field, Entity<Editor>)>,
    status: Option<(bool, SharedString)>,
    test_task: Option<Task<()>>,
}

/// The values in the form, before validation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormValues {
    pub name: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
    pub database: String,
}

/// Checks the form and turns it into a source. An empty name becomes `kind host`.
pub fn validate(id: String, kind: DbKind, values: &FormValues) -> Result<DataSource, &'static str> {
    let host = values.host.trim();
    if host.is_empty() {
        return Err("Host is required");
    }
    let port = if values.port.trim().is_empty() {
        kind.default_port()
    } else {
        values.port.trim().parse::<u16>().map_err(|_| "Port must be a number from 1 to 65535")?
    };
    if port == 0 {
        return Err("Port must be a number from 1 to 65535");
    }
    let name = match values.name.trim() {
        "" => format!("{} {host}", kind.label()),
        name => name.to_string(),
    };
    Ok(DataSource {
        id,
        name,
        kind,
        host: host.to_string(),
        port,
        user: values.user.trim().to_string(),
        database: values.database.trim().to_string(),
    })
}

/// The password typed into the field, or `None` to keep the saved one (an empty field). A copied
/// token's trailing newline is dropped, as a single-line password field would.
pub fn new_password(field: &str) -> Option<&str> {
    let password = field.trim_end_matches(['\n', '\r']);
    (!password.is_empty()).then_some(password)
}

impl DataSourceModal {
    pub fn new(source: Option<DataSource>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kind = source.as_ref().map_or(DbKind::Postgres, |source| source.kind);
        let initial = |field: Field| -> String {
            match (&source, field) {
                (Some(source), Field::Name) => source.name.clone(),
                (Some(source), Field::Host) => source.host.clone(),
                (Some(source), Field::Port) => source.port.to_string(),
                (Some(source), Field::User) => source.user.clone(),
                (Some(source), Field::Database) => source.database.clone(),
                (None, Field::Host) => "localhost".to_string(),
                (None, Field::Port) => kind.default_port().to_string(),
                _ => String::new(),
            }
        };
        let editors = Field::ALL
            .iter()
            .map(|&field| {
                let text = initial(field);
                let editor = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_text(text, window, cx);
                    if field == Field::Password {
                        editor.set_masked(true, cx);
                    }
                    if field == Field::Database {
                        editor.set_placeholder_text("optional for MySQL and ClickHouse", window, cx);
                    }
                    if field == Field::Name {
                        editor.set_placeholder_text("defaults to the kind and host", window, cx);
                    }
                    editor
                });
                (field, editor)
            })
            .collect::<Vec<_>>();
        let mut this = Self {
            editing: source.as_ref().map(|source| source.id.clone()),
            kind,
            editors,
            status: None,
            test_task: None,
        };
        // As IntelliJ: a saved password isn't loaded into the field, which shows `<hidden>` and
        // stays empty, so a pasted password replaces it rather than landing inside the old one.
        if let Some(source) = source {
            let password_editor = this.editor(Field::Password);
            this.test_task = Some(cx.spawn_in(window, async move |_, cx| {
                if source::read_password(source.id).await.is_some() {
                    password_editor
                        .update_in(cx, |editor, window, cx| editor.set_placeholder_text("<hidden>", window, cx))
                        .ok();
                }
            }));
        }
        this
    }

    fn editor(&self, field: Field) -> Entity<Editor> {
        self.editors
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, editor)| editor.clone())
            .expect("every field has an editor")
    }

    fn values(&self, cx: &App) -> FormValues {
        let text = |field| self.editor(field).read(cx).text(cx);
        FormValues {
            name: text(Field::Name),
            host: text(Field::Host),
            port: text(Field::Port),
            user: text(Field::User),
            password: text(Field::Password),
            database: text(Field::Database),
        }
    }

    fn set_kind(&mut self, kind: DbKind, window: &mut Window, cx: &mut Context<Self>) {
        // A port left at the old kind's default follows the new kind.
        let port = self.editor(Field::Port);
        if port.read(cx).text(cx).trim() == self.kind.default_port().to_string() {
            port.update(cx, |editor, cx| editor.set_text(kind.default_port().to_string(), window, cx));
        }
        self.kind = kind;
        cx.notify();
    }

    fn test_connection(&mut self, cx: &mut Context<Self>) {
        let values = self.values(cx);
        let source = match validate(String::new(), self.kind, &values) {
            Ok(source) => source,
            Err(error) => {
                self.status = Some((false, error.into()));
                cx.notify();
                return;
            }
        };
        self.status = Some((true, "Connecting…".into()));
        let saved = self.editing.clone();
        self.test_task = Some(cx.spawn(async move |this, cx| {
            let password = match (new_password(&values.password), saved) {
                (Some(password), _) => Some(password.to_string()),
                (None, Some(id)) => source::read_password(id).await,
                (None, None) => None,
            };
            let result = driver::run(source.kind, source.params(password), "SELECT 1".to_string()).await;
            this.update(cx, |this, cx| {
                this.status = Some(match result {
                    Ok(_) => (true, "Connection succeeded".into()),
                    Err(error) => (false, format!("{error:#}").into()),
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn confirm(&mut self, _: &menu::Confirm, _window: &mut Window, cx: &mut Context<Self>) {
        let values = self.values(cx);
        let store = DatabaseStore::global(cx);
        let id = self.editing.clone().unwrap_or_else(|| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
            source::new_id(&store.read(cx).sources, now)
        });
        let source = match validate(id, self.kind, &values) {
            Ok(source) => source,
            Err(error) => {
                self.status = Some((false, error.into()));
                cx.notify();
                return;
            }
        };
        if let Some(password) = new_password(&values.password) {
            let (id, password) = (source.id.clone(), password.to_string());
            cx.background_spawn(async move {
                if let Err(error) = source::store_password(id, password).await {
                    log::error!("{error:#}");
                }
            })
            .detach();
        }
        store.update(cx, |store, cx| store.upsert(source, cx));
        cx.emit(DismissEvent);
    }

    fn cancel(&mut self, _: &menu::Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for DataSourceModal {}
impl ModalView for DataSourceModal {}

impl Focusable for DataSourceModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor(Field::Name).focus_handle(cx)
    }
}

impl Render for DataSourceModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.editing.is_some() { "Edit Data Source" } else { "New Data Source" };
        let kinds = h_flex().gap_1().children(DbKind::ALL.map(|kind| {
            Button::new(SharedString::from(format!("database-kind-{}", kind.label())), kind.label())
                .toggle_state(self.kind == kind)
                .selected_style(ButtonStyle::Tinted(TintColor::Accent))
                .on_click(cx.listener(move |this, _, window, cx| this.set_kind(kind, window, cx)))
        }));
        let fields = self.editors.iter().map(|(field, editor)| {
            h_flex()
                .gap_2()
                .child(div().w(px(80.)).flex_none().child(Label::new(field.label()).color(Color::Muted)))
                .child(
                    div()
                        .flex_1()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().colors().border)
                        .child(editor.clone()),
                )
        });
        v_flex()
            .key_context("DatabaseSourceModal")
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .elevation_2(cx)
            .w(rems(34.))
            .p_3()
            .gap_2()
            .child(Headline::new(title).size(HeadlineSize::XSmall))
            .child(kinds)
            .children(fields)
            .child(
                Label::new(format!("Runs `{}` ({})", self.kind.program(), self.kind.install_hint()))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .children(self.status.clone().map(|(ok, message)| {
                Label::new(message).size(LabelSize::Small).color(if ok { Color::Success } else { Color::Error })
            }))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("database-test-connection", "Test Connection")
                            .on_click(cx.listener(|this, _, _, cx| this.test_connection(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("database-cancel", "Cancel")
                            .on_click(cx.listener(|this, _, window, cx| this.cancel(&menu::Cancel, window, cx))),
                    )
                    .child(
                        Button::new("database-ok", "OK")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(&menu::Confirm, window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(host: &str, port: &str) -> FormValues {
        FormValues { host: host.into(), port: port.into(), user: " sam ".into(), ..Default::default() }
    }

    #[test]
    fn test_new_password() {
        assert_eq!(new_password(""), None);
        assert_eq!(new_password("\n"), None);
        assert_eq!(new_password("ya29.token\n"), Some("ya29.token"));
        assert_eq!(new_password(" p w "), Some(" p w "));
    }

    #[test]
    fn test_validate() {
        let source = validate("ds-1".into(), DbKind::MySql, &values(" db.local ", "")).unwrap();
        assert_eq!(source.port, 3306);
        assert_eq!(source.name, "MySQL db.local");
        assert_eq!(source.user, "sam");
        assert_eq!(validate("x".into(), DbKind::Postgres, &values("", "5432")), Err("Host is required"));
        validate("x".into(), DbKind::Postgres, &values("h", "99999")).unwrap_err();
        validate("x".into(), DbKind::Postgres, &values("h", "0")).unwrap_err();
        let named = FormValues { name: " prod ".into(), ..values("h", "9000") };
        let source = validate("x".into(), DbKind::ClickHouse, &named).unwrap();
        assert_eq!((source.name.as_str(), source.port), ("prod", 9000));
    }
}
