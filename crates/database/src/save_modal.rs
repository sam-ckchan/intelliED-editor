//! Asks for a new saved query's name.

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
use gpui::Window;
use gpui::div;
use ui::prelude::*;
use workspace::ModalView;

use crate::console::QueryConsole;

pub struct SaveQueryModal {
    console: Entity<QueryConsole>,
    name: Entity<Editor>,
    error: Option<SharedString>,
}

impl SaveQueryModal {
    pub fn new(console: Entity<QueryConsole>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Query name", window, cx);
            editor
        });
        Self { console, name, error: None }
    }

    fn confirm(&mut self, _: &menu::Confirm, _window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text(cx);
        match self.console.update(cx, |console, cx| console.save_new(&name, cx)) {
            Ok(()) => cx.emit(DismissEvent),
            Err(error) => {
                self.error = Some(format!("{error:#}").into());
                cx.notify();
            }
        }
    }

    fn cancel(&mut self, _: &menu::Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for SaveQueryModal {}
impl ModalView for SaveQueryModal {}

impl Focusable for SaveQueryModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for SaveQueryModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("DatabaseSaveQueryModal")
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .elevation_2(cx)
            .w(rems(28.))
            .p_3()
            .gap_2()
            .child(Headline::new("Save Query").size(HeadlineSize::XSmall))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().colors().border)
                    .child(self.name.clone()),
            )
            .children(self.error.clone().map(|error| Label::new(error).size(LabelSize::Small).color(Color::Error)))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1())
                    .child(
                        Button::new("database-save-cancel", "Cancel")
                            .on_click(cx.listener(|this, _, window, cx| this.cancel(&menu::Cancel, window, cx))),
                    )
                    .child(
                        Button::new("database-save-ok", "Save")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(&menu::Confirm, window, cx))),
                    ),
            )
    }
}
