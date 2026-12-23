//! A small modal asking for a name.

use editor::Editor;
use editor::actions::SelectAll;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::DismissEvent;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::Render;
use gpui::Window;
use ui::prelude::*;
use workspace::ModalView;
use workspace::Workspace;

type OnConfirm = Box<dyn FnOnce(String, &mut Window, &mut App)>;

pub(crate) struct TextPromptModal {
    editor: Entity<Editor>,
    title: SharedString,
    on_confirm: Option<OnConfirm>,
}

/// Opens the prompt in `workspace`; `on_confirm` gets the trimmed text.
pub(crate) fn prompt_for_text(
    workspace: &mut Workspace,
    title: impl Into<SharedString>,
    initial_text: String,
    on_confirm: impl FnOnce(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let title = title.into();
    workspace.toggle_modal(window, cx, |window, cx| {
        TextPromptModal::new(title, initial_text, Box::new(on_confirm), window, cx)
    });
}

impl TextPromptModal {
    fn new(
        title: SharedString,
        initial_text: String,
        on_confirm: OnConfirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_text(initial_text, window, cx);
            editor.select_all(&SelectAll, window, cx);
            editor
        });
        Self { editor, title, on_confirm: Some(on_confirm) }
    }

    fn cancel(&mut self, _: &menu::Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text(cx).trim().to_owned();
        if let Some(on_confirm) = self.on_confirm.take() {
            on_confirm(text, window, cx);
        }
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for TextPromptModal {}
impl ModalView for TextPromptModal {}
impl Focusable for TextPromptModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Render for TextPromptModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("GitTextPrompt")
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::confirm))
            .elevation_2(cx)
            .w(rems(34.))
            .child(h_flex().px_3().pt_2().pb_1().child(Headline::new(self.title.clone()).size(HeadlineSize::XSmall)))
            .child(div().px_3().pb_3().w_full().child(self.editor.clone()))
    }
}
