//! The dialog that adds, edits and deletes filters or scopes, as IntelliJ's Scopes dialog: the list on the
//! left, the selected one's name and patterns on the right. Nothing changes until OK.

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
use ui::Tooltip;
use ui::prelude::*;
use workspace::ModalView;

use crate::presets::Preset;
use crate::presets::PresetKind;
use crate::presets::Presets;
use crate::presets::TodoPresets;
use crate::presets::find_invalid;
use crate::presets::parse_patterns;
use crate::presets::unused_name;

impl PresetKind {
    const fn title(self) -> &'static str {
        match self {
            Self::Filter => "TODO Filters",
            Self::Scope => "Scopes",
        }
    }

    const fn new_name(self) -> &'static str {
        match self {
            Self::Filter => "New filter",
            Self::Scope => "New scope",
        }
    }

    const fn help(self) -> &'static str {
        match self {
            Self::Filter => {
                "One regular expression per line, ignoring case. A line of code that matches any of them is listed."
            }
            Self::Scope => {
                "One path or glob per line, as in .gitignore: src/ or *.java anywhere, /src/ only at a project's \
                 root. ! leaves out what follows it. Without other lines, that is all files but those."
            }
        }
    }
}

/// The items while they are edited. Positions, as the names change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Draft {
    items: Vec<Preset>,
    selected: Option<usize>,
    chosen: Option<usize>,
}

impl Draft {
    fn new(presets: Presets) -> Self {
        let chosen = presets.items.iter().position(|item| Some(&item.name) == presets.chosen.as_ref());
        let first = (!presets.items.is_empty()).then_some(0);
        Self { items: presets.items, selected: chosen.or(first), chosen }
    }

    /// Adds an empty item, which becomes the chosen one: it is made to be used.
    fn add(&mut self, base_name: &str) {
        self.items.push(Preset { name: unused_name(&self.items, base_name), patterns: Vec::new() });
        self.selected = Some(self.items.len() - 1);
        self.chosen = self.selected;
    }

    fn remove_selected(&mut self) {
        let Some(removed) = self.selected else { return };
        self.items.remove(removed);
        self.chosen = self.chosen.filter(|&chosen| chosen != removed).map(|ix| ix - usize::from(ix > removed));
        self.selected = self.items.len().checked_sub(1).map(|last| removed.min(last));
    }

    fn into_presets(self) -> Presets {
        let chosen = self.chosen.and_then(|ix| self.items.get(ix)).map(|item| item.name.clone());
        Presets { items: self.items, chosen }
    }
}

pub(crate) struct PresetsModal {
    kind: PresetKind,
    draft: Draft,
    name_editor: Entity<Editor>,
    patterns_editor: Entity<Editor>,
    error: Option<SharedString>,
    focus_handle: FocusHandle,
}

impl PresetsModal {
    pub(crate) fn new(kind: PresetKind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = Self {
            kind,
            draft: Draft::new(cx.global::<TodoPresets>().get(kind).clone()),
            name_editor: cx.new(|cx| Editor::single_line(window, cx)),
            patterns_editor: cx.new(|cx| Editor::auto_height(8, 8, window, cx)),
            error: None,
            focus_handle: cx.focus_handle(),
        };
        this.show_selected(window, cx);
        this
    }

    fn show_selected(&self, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.draft.selected.and_then(|ix| self.draft.items.get(ix)).cloned().unwrap_or_default();
        self.name_editor.update(cx, |editor, cx| editor.set_text(item.name, window, cx));
        self.patterns_editor.update(cx, |editor, cx| editor.set_text(item.patterns.join("\n"), window, cx));
        cx.notify();
    }

    /// Takes over what was typed for the selected item.
    fn store_selected(&mut self, cx: &App) {
        if let Some(item) = self.draft.selected.and_then(|ix| self.draft.items.get_mut(ix)) {
            item.name = self.name_editor.read(cx).text(cx).trim().to_string();
            item.patterns = parse_patterns(&self.patterns_editor.read(cx).text(cx));
        }
    }

    fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.store_selected(cx);
        self.error = None;
        self.draft.selected = Some(ix);
        self.show_selected(window, cx);
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.store_selected(cx);
        self.error = None;
        self.draft.add(self.kind.new_name());
        self.show_selected(window, cx);
        self.name_editor.update(cx, |editor, cx| editor.select_all(&SelectAll, window, cx));
        window.focus(&self.name_editor.focus_handle(cx), cx);
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.draft.remove_selected();
        self.show_selected(window, cx);
        window.focus(&self.focus_handle(cx), cx);
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.store_selected(cx);
        if let Some((ix, error)) = find_invalid(self.kind, &self.draft.items) {
            self.draft.selected = Some(ix);
            self.show_selected(window, cx);
            self.error = Some(error.into());
            return;
        }
        TodoPresets::set(self.kind, std::mem::take(&mut self.draft).into_presets(), cx);
        cx.emit(DismissEvent);
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn render_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let button = |id: &'static str, icon: IconName, tooltip: &'static str| {
            IconButton::new(id, icon).icon_size(IconSize::Small).tooltip(Tooltip::text(tooltip))
        };
        let rows = self.draft.items.iter().enumerate().map(|(ix, item)| {
            let is_selected = self.draft.selected == Some(ix);
            // As it is typed.
            let name = if is_selected { self.name_editor.read(cx).text(cx) } else { item.name.clone() };
            h_flex()
                .id(("todo-preset", ix))
                .h_7()
                .px_2()
                .rounded_md()
                .when(is_selected, |row| row.bg(colors.ghost_element_selected))
                .hover(|style| style.bg(colors.ghost_element_hover))
                .on_click(cx.listener(move |this, _, window, cx| this.select(ix, window, cx)))
                .child(Label::new(name).truncate())
        });
        v_flex()
            .w(rems(13.))
            .flex_none()
            .gap_1()
            .child(
                h_flex()
                    .gap_0p5()
                    .child(
                        button("todo-preset-add", IconName::Plus, "Add")
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    )
                    .child(
                        button("todo-preset-remove", IconName::Dash, "Delete")
                            .disabled(self.draft.selected.is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx))),
                    ),
            )
            .child(v_flex().id("todo-presets").h(rems(16.)).overflow_y_scroll().children(rows))
    }

    fn render_fields(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let field = |label: &'static str, editor: &Entity<Editor>| {
            v_flex().gap_1().child(Label::new(label).size(LabelSize::Small).color(Color::Muted)).child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.editor_background)
                    .child(editor.clone()),
            )
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(field("Name", &self.name_editor))
            .child(field("Patterns", &self.patterns_editor))
            .child(Label::new(self.kind.help()).size(LabelSize::Small).color(Color::Muted))
            .children(self.error.clone().map(|error| Label::new(error).size(LabelSize::Small).color(Color::Error)))
    }
}

impl EventEmitter<DismissEvent> for PresetsModal {}
impl ModalView for PresetsModal {}

impl Focusable for PresetsModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        // Without an item, the fields aren't shown.
        if self.draft.selected.is_some() { self.name_editor.focus_handle(cx) } else { self.focus_handle.clone() }
    }
}

impl Render for PresetsModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("TodoPresetsModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .elevation_2(cx)
            .w(rems(46.))
            .p_3()
            .gap_2()
            .child(Headline::new(self.kind.title()).size(HeadlineSize::XSmall))
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(self.render_list(cx))
                    .when(self.draft.selected.is_some(), |row| row.child(self.render_fields(cx))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("todo-presets-cancel", "Cancel")
                            .on_click(cx.listener(|this, _, window, cx| this.cancel(&menu::Cancel, window, cx))),
                    )
                    .child(
                        Button::new("todo-presets-ok", "OK")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(&menu::Confirm, window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(names: &[&str], chosen: Option<&str>) -> Draft {
        let items = names.iter().map(|name| Preset { name: name.to_string(), patterns: vec!["x".into()] }).collect();
        Draft::new(Presets { items, chosen: chosen.map(String::from) })
    }

    #[test]
    fn test_draft_selects_the_chosen_item() {
        assert_eq!(draft(&["a", "b"], Some("b")).selected, Some(1));
        let none_chosen = draft(&["a", "b"], None);
        assert_eq!((none_chosen.selected, none_chosen.chosen), (Some(0), None));
        assert_eq!(draft(&[], None).selected, None);
    }

    #[test]
    fn test_renaming_keeps_the_choice() {
        let mut draft = draft(&["a", "b"], Some("b"));
        draft.items[1].name = "c".into();
        assert_eq!(draft.into_presets().chosen.as_deref(), Some("c"));
    }

    #[test]
    fn test_added_item_is_chosen() {
        let mut draft = draft(&["New filter"], None);
        draft.add("New filter");
        assert_eq!(draft.selected, Some(1));
        assert_eq!(draft.into_presets().chosen.as_deref(), Some("New filter 2"));
    }

    #[test]
    fn test_remove_selected() {
        let mut draft = draft(&["a", "b", "c"], Some("c"));
        draft.selected = Some(0);
        draft.remove_selected();
        assert_eq!((draft.selected, draft.chosen), (Some(0), Some(1)));
        draft.selected = Some(1);
        draft.remove_selected();
        assert_eq!((draft.selected, draft.chosen), (Some(0), None));
        draft.remove_selected();
        draft.remove_selected();
        assert_eq!(draft, Draft::default());
    }
}
