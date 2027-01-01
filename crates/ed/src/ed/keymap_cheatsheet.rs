//! Keymap > Show All Shortcuts: what every shortcut does, by group, with a filter. Read only; built when it is
//! opened and dropped when it is closed.

use std::ops::Range;

use editor::Editor;
use editor::EditorEvent;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::DismissEvent;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::Keystroke;
use gpui::Render;
use gpui::ScrollStrategy;
use gpui::Subscription;
use gpui::UniformListScrollHandle;
use gpui::Window;
use gpui::actions;
use gpui::uniform_list;
use settings::Shortcut;
use settings::ShortcutGroup;
use settings::shortcut_groups;
use ui::Disclosure;
use ui::WithScrollbar;
use ui::prelude::*;
use ui::vh;
use workspace::ModalView;
use workspace::Workspace;

actions!(
    keymap,
    [
        /// Shows what every shortcut does.
        ShowAllShortcuts
    ]
);

const ROW_HEIGHT: Rems = Rems(1.75);
/// How many rows PageUp and PageDown scroll.
const PAGE: f32 = 15.;

/// The characters of the US keyboard that need Shift, with the key they are on.
const SHIFTED: &[(&str, &str)] =
    &[("{", "["), ("}", "]"), ("|", "\\"), ("\"", "'"), ("_", "-"), ("+", "="), (")", "0"), ("(", "9"), ("?", "/")];

pub(super) fn register(workspace: &mut Workspace) {
    workspace.register_action(|workspace, _: &ShowAllShortcuts, window, cx| {
        workspace.toggle_modal(window, cx, KeymapCheatsheet::new);
    });
}

/// The keys as macOS shows them: `cmd-shift-f` is ⇧⌘F.
fn key_symbols(keys: &str) -> String {
    let Ok(mut keystroke) = Keystroke::parse(keys) else { return keys.to_string() };
    if let Some((_, base)) = SHIFTED.iter().find(|(shifted, _)| *shifted == keystroke.key) {
        keystroke.key = base.to_string();
        keystroke.modifiers.shift = true;
    }
    let key = match keystroke.key.as_str() {
        "enter" => "↩",
        "escape" => "⎋",
        "backspace" => "⌫",
        "delete" => "⌦",
        "tab" => "⇥",
        "up" => "↑",
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        "home" => "↖",
        "end" => "↘",
        "pageup" => "⇞",
        "pagedown" => "⇟",
        "space" => "Space",
        key => &key.to_uppercase(),
    };
    let modifiers = keystroke.modifiers;
    let symbols = [
        (modifiers.function, "fn "),
        (modifiers.control, "⌃"),
        (modifiers.alt, "⌥"),
        (modifiers.shift, "⇧"),
        (modifiers.platform, "⌘"),
    ];
    symbols.iter().filter(|(is_held, _)| *is_held).map(|(_, symbol)| *symbol).chain([key]).collect()
}

/// `cmd-click` is ⌘ click, `shift-twice` is ⇧ twice.
fn gesture_symbols(gesture: &str) -> String {
    let mut parts = gesture.split('-').collect::<Vec<_>>();
    let what = parts.pop().unwrap_or_default();
    let modifiers = [("ctrl", "⌃"), ("alt", "⌥"), ("shift", "⇧"), ("cmd", "⌘")];
    let held = modifiers.iter().filter(|(name, _)| parts.contains(name)).map(|(_, symbol)| *symbol);
    format!("{} {what}", held.collect::<String>())
}

/// The keys of a line. A row of digits is shortened: ⌃1 … ⌃9.
fn key_labels(shortcut: &Shortcut) -> Vec<String> {
    let keys = &shortcut.keys;
    let is_digit_row = keys.len() > 3 && keys.iter().all(|key| key.ends_with(|last: char| last.is_ascii_digit()));
    let mut labels: Vec<_> = if is_digit_row {
        vec![key_symbols(keys[0]), "…".into(), key_symbols(keys[keys.len() - 1])]
    } else {
        keys.iter().map(|key| key_symbols(key)).collect()
    };
    labels.extend(shortcut.gestures.iter().map(|gesture| gesture_symbols(gesture)));
    labels
}

/// The names of the keys one presses, such as `cmd`, `shift` and `f`.
fn key_parts(keys: &str) -> Vec<String> {
    let Ok(keystroke) = Keystroke::parse(keys) else {
        return keys.split(['-', ' ']).map(String::from).collect();
    };
    let shifted = SHIFTED.iter().find(|(shifted, _)| *shifted == keystroke.key);
    let modifiers = keystroke.modifiers;
    let held = [
        (modifiers.function, "fn"),
        (modifiers.control, "ctrl"),
        (modifiers.alt, "alt"),
        (modifiers.shift || shifted.is_some(), "shift"),
        (modifiers.platform, "cmd"),
    ];
    let mut parts: Vec<_> =
        held.into_iter().filter(|(is_held, _)| *is_held).map(|(_, name)| name.to_string()).collect();
    parts.extend(shifted.map(|(_, base)| base.to_string()));
    parts.push(keystroke.key);
    parts
}

/// The keys typed into the filter, as symbols (⇧⌘F) or as words (cmd shift f, command+shift+f).
fn typed_keys(query: &str) -> Vec<String> {
    let mut words = String::new();
    for symbol in query.to_lowercase().chars() {
        let word = match symbol {
            '⌘' => "cmd",
            '⇧' => "shift",
            '⌥' => "alt",
            '⌃' => "ctrl",
            '↩' | '⏎' => "enter",
            '⎋' => "escape",
            '⌫' => "backspace",
            '⌦' => "delete",
            '⇥' => "tab",
            '↑' => "up",
            '↓' => "down",
            '←' => "left",
            '→' => "right",
            symbol => {
                words.push(symbol);
                continue;
            }
        };
        words.extend([" ", word, " "]);
    }
    // A - or + after another one, or after a space, is the key itself.
    let mut parts = Vec::new();
    for part in words.split_whitespace() {
        let is_key = part == "-" || part == "+" || part.ends_with("--") || part.ends_with("-+") || part.ends_with("++");
        let (held, key) = if is_key { part.split_at(part.len() - 1) } else { (part, "") };
        parts.extend(held.split(['-', '+']).filter(|part| !part.is_empty()).map(|part| match part {
            "command" => "cmd".to_string(),
            "option" | "opt" => "alt".to_string(),
            "control" => "ctrl".to_string(),
            "return" => "enter".to_string(),
            "esc" => "escape".to_string(),
            part => part.to_string(),
        }));
        parts.extend((!key.is_empty()).then(|| key.to_string()));
    }
    parts
}

/// Whether the line has all the words of the filter, or a key combination with all its keys.
fn is_match(query: &str, group: &str, shortcut: &Shortcut) -> bool {
    let text = format!("{group} {} {}", shortcut.text, shortcut.place).to_lowercase();
    if query.to_lowercase().split_whitespace().all(|word| text.contains(word)) {
        return true;
    }
    let typed = typed_keys(query);
    !typed.is_empty()
        && shortcut.keys.iter().chain(shortcut.gestures).any(|keys| {
            let parts = key_parts(keys);
            // The last word may still be on its way.
            let is_started = |typed: &String| typed.len() > 1 && parts.iter().any(|part| part.starts_with(typed));
            let (last, before) = typed.split_last().expect("not empty");
            before.iter().all(|typed| parts.contains(typed)) && (parts.contains(last) || is_started(last))
        })
}

#[derive(Debug, PartialEq, Eq)]
enum Row {
    Group(usize),
    Shortcut(usize, usize),
}

/// The groups with the lines that match. The last group is shown folded until it is opened or something is typed.
fn rows(groups: &[ShortcutGroup], query: &str, shows_basics: bool) -> Vec<Row> {
    let query = query.trim();
    let mut rows = Vec::new();
    for (group_ix, group) in groups.iter().enumerate() {
        let is_folded = group.is_basic && !shows_basics && query.is_empty();
        let found = group.shortcuts.iter().enumerate().filter(|(_, line)| is_match(query, group.name, line));
        let mut found = found.map(|(ix, _)| Row::Shortcut(group_ix, ix)).peekable();
        if found.peek().is_some() {
            rows.push(Row::Group(group_ix));
            rows.extend(found.filter(|_| !is_folded));
        }
    }
    rows
}

pub(super) struct KeymapCheatsheet {
    groups: Vec<ShortcutGroup>,
    rows: Vec<Row>,
    shows_basics: bool,
    filter: Entity<Editor>,
    scroll_handle: UniformListScrollHandle,
    _filter_changes: Subscription,
}

impl KeymapCheatsheet {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Filter by what it does or by keys, such as ⇧⌘F or cmd shift f", window, cx);
            editor
        });
        let changes = cx.subscribe(&filter, |this, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                this.update_rows(cx);
            }
        });
        let groups = shortcut_groups();
        Self {
            rows: rows(&groups, "", false),
            groups,
            shows_basics: false,
            filter,
            scroll_handle: UniformListScrollHandle::new(),
            _filter_changes: changes,
        }
    }

    fn update_rows(&mut self, cx: &mut Context<Self>) {
        self.rows = rows(&self.groups, &self.filter.read(cx).text(cx), self.shows_basics);
        cx.notify();
    }

    fn scroll(&self, rows: f32, window: &Window, cx: &mut Context<Self>) {
        let handle = self.scroll_handle.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        offset.y = (offset.y - ROW_HEIGHT.to_pixels(window.rem_size()) * rows).clamp(-handle.max_offset().y, px(0.));
        handle.set_offset(offset);
        cx.notify();
    }

    fn render_row(&self, ix: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let row = h_flex().h(ROW_HEIGHT).w_full().px_3().gap_2();
        Some(match *self.rows.get(ix)? {
            Row::Group(group_ix) => {
                let group = &self.groups[group_ix];
                let can_fold = group.is_basic && self.filter.read(cx).text(cx).trim().is_empty();
                let toggle = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                    this.shows_basics = !this.shows_basics;
                    this.update_rows(cx);
                });
                row.id(("keymap-group", group_ix))
                    .items_end()
                    .pb_0p5()
                    .border_b_1()
                    .border_color(cx.theme().colors().border_variant)
                    .child(Label::new(group.name).weight(gpui::FontWeight::SEMIBOLD))
                    .when(can_fold, |row| {
                        row.child(Disclosure::new("keymap-basics", self.shows_basics)).cursor_pointer().on_click(toggle)
                    })
                    .into_any_element()
            }
            Row::Shortcut(group_ix, ix) => {
                let shortcut = &self.groups[group_ix].shortcuts[ix];
                let keys = key_labels(shortcut).into_iter().map(|keys| {
                    div()
                        .px_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().colors().border)
                        .bg(cx.theme().colors().element_background)
                        .child(Label::new(keys).size(LabelSize::Small))
                });
                row.child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .child(Label::new(shortcut.text).truncate())
                        .child(Label::new(shortcut.place).color(Color::Muted).size(LabelSize::Small)),
                )
                .child(h_flex().flex_none().gap_1().children(keys))
                .into_any_element()
            }
        })
    }
}

impl EventEmitter<DismissEvent> for KeymapCheatsheet {}
impl ModalView for KeymapCheatsheet {}

impl Focusable for KeymapCheatsheet {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl Render for KeymapCheatsheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().colors().border;
        v_flex()
            .key_context("KeymapCheatsheet")
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &menu::SelectNext, window, cx| this.scroll(1., window, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrevious, window, cx| this.scroll(-1., window, cx)))
            .on_action(cx.listener(|this, _: &editor::actions::MovePageDown, window, cx| this.scroll(PAGE, window, cx)))
            .on_action(cx.listener(|this, _: &editor::actions::MovePageUp, window, cx| this.scroll(-PAGE, window, cx)))
            .elevation_2(cx)
            .w(rems(52.))
            .h(vh(0.75, window))
            .child(
                h_flex()
                    .p_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .child(Icon::new(IconName::MagnifyingGlass).size(IconSize::Small).color(Color::Muted))
                    .child(self.filter.clone()),
            )
            .child(if self.rows.is_empty() {
                div().p_3().child(Label::new("No shortcut found").color(Color::Muted)).into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .pb_2()
                    .child(
                        uniform_list(
                            "keymap-rows",
                            self.rows.len(),
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.filter_map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.scroll_handle),
                    )
                    .vertical_scrollbar_for(&self.scroll_handle, window, cx)
                    .into_any_element()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut(text: &'static str, keys: &[&'static str], gestures: &'static [&'static str]) -> Shortcut {
        Shortcut { text, place: "in the editor", keys: keys.to_vec(), gestures }
    }

    #[test]
    fn test_key_symbols() {
        assert_eq!(key_symbols("cmd-shift-f"), "⇧⌘F");
        assert_eq!(key_symbols("ctrl-alt-shift-up"), "⌃⌥⇧↑");
        assert_eq!(key_symbols("cmd--"), "⌘-");
        // The keymap names the character, macOS the key it is on.
        assert_eq!(key_symbols("cmd-{"), "⇧⌘[");
        assert_eq!(key_symbols("fn-f"), "fn F");
        assert_eq!(key_symbols("f12"), "F12");
    }

    #[test]
    fn test_gesture_symbols() {
        assert_eq!(gesture_symbols("cmd-click"), "⌘ click");
        assert_eq!(gesture_symbols("alt-shift-drag"), "⌥⇧ drag");
        assert_eq!(gesture_symbols("shift-twice"), "⇧ twice");
    }

    #[test]
    fn test_key_labels_shorten_a_row_of_digits() {
        assert_eq!(key_labels(&shortcut("", &["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4"], &[])), ["⌃1", "…", "⌃4"]);
        assert_eq!(key_labels(&shortcut("", &["cmd-b"], &["cmd-click"])), ["⌘B", "⌘ click"]);
    }

    #[test]
    fn test_key_parts() {
        assert_eq!(key_parts("cmd-shift-f"), ["shift", "cmd", "f"]);
        assert_eq!(key_parts("cmd-{"), ["shift", "cmd", "[", "{"]);
        assert_eq!(key_parts("cmd-click"), ["cmd", "click"]);
        assert_eq!(key_parts("shift-twice"), ["shift", "twice"]);
    }

    #[test]
    fn test_typed_keys() {
        for query in ["⇧⌘F", "shift cmd f", "Shift-Cmd-F", "shift+command+f"] {
            assert_eq!(typed_keys(query), ["shift", "cmd", "f"], "{query}");
        }
        assert_eq!(typed_keys("cmd--"), ["cmd", "-"]);
        assert_eq!(typed_keys("⌘-"), ["cmd", "-"]);
        assert_eq!(typed_keys("cmd-"), ["cmd"]);
        assert_eq!(typed_keys(" "), Vec::<String>::new());
    }

    #[test]
    fn test_filter_finds_by_text_and_by_keys() {
        let line = shortcut("Find text in all files", &["cmd-shift-f"], &["shift-twice"]);
        for query in ["", "find", "files text", "EDITOR find", "navigate", "⌘F", "cmd shift f", "shift twi", "twice"]
        {
            assert!(is_match(query, "Find and navigate", &line), "{query}");
        }
        // The keys of one combination, not of two.
        for query in ["replace", "cmd g", "cmd twice", "alt f"] {
            assert!(!is_match(query, "Find and navigate", &line), "{query}");
        }
    }

    #[test]
    fn test_the_basics_are_folded_until_something_is_typed() {
        let group =
            |name, is_basic, text| ShortcutGroup { name, is_basic, shortcuts: vec![shortcut(text, &["cmd-s"], &[])] };
        let groups = [group("Git", false, "Commit"), group("Basics", true, "Save")];
        assert_eq!(rows(&groups, "", false), [Row::Group(0), Row::Shortcut(0, 0), Row::Group(1)]);
        assert_eq!(rows(&groups, "", true).len(), 4);
        assert_eq!(rows(&groups, "save", false), [Row::Group(1), Row::Shortcut(1, 0)]);
        assert_eq!(rows(&groups, "nothing", false), []);
    }
}
