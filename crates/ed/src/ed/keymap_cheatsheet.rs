//! Keymap in the menu bar: what every shortcut does, by group, with a filter. Read only; built when it is opened and
//! dropped when it is closed.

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
use gpui::ScrollHandle;
use gpui::Subscription;
use gpui::UniformListScrollHandle;
use gpui::Window;
use gpui::actions;
use gpui::point;
use gpui::uniform_list;
use settings::Shortcut;
use settings::ShortcutGroup;
use settings::shortcut_groups;
use ui::WithScrollbar;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::ModalView;
use workspace::Workspace;
use workspace::with_active_or_new_workspace;
use workspace::workspace_windows;

actions!(
    keymap,
    [
        /// Shows what every shortcut does.
        ShowAllShortcuts
    ]
);

const ROW_HEIGHT: Rems = Rems(1.75);
const GROUP_NAME_HEIGHT: Rems = Rems(1.5);
/// The most of the window's height that the list takes; the rows shown are whole ones.
const LIST_HEIGHT: f32 = 0.72;
/// How many rows PageUp and PageDown scroll.
const PAGE: f32 = 15.;

/// The characters of the US keyboard that need Shift, with the key they are on.
const SHIFTED: &[(&str, &str)] =
    &[("{", "["), ("}", "]"), ("|", "\\"), ("\"", "'"), ("_", "-"), ("+", "="), (")", "0"), ("(", "9"), ("?", "/")];

pub(super) fn register(workspace: &mut Workspace) {
    workspace.register_action(|workspace, _: &ShowAllShortcuts, window, cx| toggle(workspace, window, cx));
}

/// The menu bar also works when no window is in front: with a minimized one, or with none at all.
pub(super) fn init(cx: &mut App) {
    cx.on_action(|_: &ShowAllShortcuts, cx| match workspace_windows(cx).first().copied() {
        Some(window) => cx.defer(move |cx| {
            let shown = window.update(cx, |workspace, window, cx| {
                window.activate_window();
                toggle(workspace, window, cx);
            });
            shown.log_err();
        }),
        None => with_active_or_new_workspace(cx, toggle),
    });
}

fn toggle(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    workspace.toggle_modal(window, cx, KeymapCheatsheet::new);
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
    Space,
    Group(usize),
    Shortcut(usize, usize),
}

/// A group with lines that match.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    group: usize,
    /// Of its header.
    row: usize,
    count: usize,
}

/// The groups with the lines that match, with space between them.
fn find(groups: &[ShortcutGroup], query: &str) -> (Vec<Row>, Vec<Found>) {
    let query = query.trim();
    let mut rows = Vec::new();
    let mut found = Vec::new();
    for (group_ix, group) in groups.iter().enumerate() {
        let lines = group.shortcuts.iter().enumerate().filter(|(_, line)| is_match(query, group.name, line));
        let lines = lines.map(|(ix, _)| Row::Shortcut(group_ix, ix)).collect::<Vec<_>>();
        if lines.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            rows.push(Row::Space);
        }
        found.push(Found { group: group_ix, row: rows.len(), count: lines.len() });
        rows.push(Row::Group(group_ix));
        rows.extend(lines);
    }
    (rows, found)
}

/// The place more than half of the group's shortcuts work in. It is named once, next to the group.
fn main_place(group: &ShortcutGroup) -> Option<&'static str> {
    let count = |place: &str| group.shortcuts.iter().filter(|shortcut| shortcut.place == place).count();
    group.shortcuts.iter().map(|shortcut| shortcut.place).find(|place| count(place) * 2 > group.shortcuts.len())
}

const fn place_label(place: &'static str) -> &'static str {
    if place.is_empty() { "everywhere" } else { place }
}

/// Which of the found groups the row belongs to.
fn group_at(found: &[Found], row: usize) -> usize {
    found.partition_point(|group| group.row <= row).saturating_sub(1)
}

/// Empty rows after the last one, so that the last group can be scrolled to the top too.
const fn rows_below(rows: usize, last_group: usize, visible: usize) -> usize {
    if rows <= visible { 0 } else { visible.saturating_sub(rows - last_group) }
}

pub(super) struct KeymapCheatsheet {
    groups: Vec<ShortcutGroup>,
    rows: Vec<Row>,
    found: Vec<Found>,
    filter: Entity<Editor>,
    scroll_handle: UniformListScrollHandle,
    names_scroll_handle: ScrollHandle,
    /// In `found`; the one at the top of the list.
    current: usize,
    _filter_changes: Subscription,
}

impl KeymapCheatsheet {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Filter by what it does or by keys, such as ⇧⌘F or cmd shift f", window, cx);
            editor
        });
        let changes = cx.subscribe(&filter, |this, filter, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                (this.rows, this.found) = find(&this.groups, &filter.read(cx).text(cx));
                this.scroll_to(px(0.), cx);
            }
        });
        let groups = shortcut_groups();
        let (rows, found) = find(&groups, "");
        Self {
            groups,
            rows,
            found,
            filter,
            scroll_handle: UniformListScrollHandle::new(),
            names_scroll_handle: ScrollHandle::new(),
            current: 0,
            _filter_changes: changes,
        }
    }

    fn scrolled(&self) -> Pixels {
        -self.scroll_handle.0.borrow().base_handle.offset().y
    }

    fn scroll_to(&self, top: Pixels, cx: &mut Context<Self>) {
        let handle = self.scroll_handle.0.borrow().base_handle.clone();
        handle.set_offset(point(px(0.), -top.clamp(px(0.), handle.max_offset().y)));
        cx.notify();
    }

    fn scroll(&self, rows: f32, window: &Window, cx: &mut Context<Self>) {
        self.scroll_to(self.scrolled() + ROW_HEIGHT.to_pixels(window.rem_size()) * rows, cx);
    }

    fn render_header(&self, group_ix: usize, cx: &App) -> Div {
        let group = &self.groups[group_ix];
        let colors = cx.theme().colors();
        h_flex()
            .h(ROW_HEIGHT)
            .w_full()
            .px_3()
            .gap_2()
            .bg(colors.editor_subheader_background)
            .border_y_1()
            .border_color(colors.border)
            .child(Label::new(group.name).weight(gpui::FontWeight::SEMIBOLD))
            .children(
                main_place(group)
                    .map(|place| Label::new(place_label(place)).color(Color::Muted).size(LabelSize::Small)),
            )
    }

    fn render_row(&self, ix: usize, cx: &App) -> Div {
        let row = h_flex().h(ROW_HEIGHT).w_full();
        let (group_ix, ix) = match self.rows.get(ix) {
            None | Some(Row::Space) => return row,
            Some(Row::Group(group_ix)) => return self.render_header(*group_ix, cx),
            Some(Row::Shortcut(group_ix, ix)) => (*group_ix, *ix),
        };
        let colors = cx.theme().colors();
        let group = &self.groups[group_ix];
        let shortcut = &group.shortcuts[ix];
        let keys = key_labels(shortcut).into_iter().map(|keys| {
            div()
                .px_1()
                .rounded_sm()
                .border_1()
                .border_color(colors.border)
                .bg(colors.element_background)
                .child(Label::new(keys).size(LabelSize::Small))
        });
        row.px_3()
            .gap_3()
            .child(div().flex_1().min_w_0().child(Label::new(shortcut.text).truncate()))
            .when(main_place(group) != Some(shortcut.place), |row| {
                let place = Label::new(place_label(shortcut.place)).color(Color::Muted).size(LabelSize::Small);
                row.child(div().flex_none().child(place))
            })
            .child(h_flex().flex_none().min_w(rems(9.)).justify_end().gap_1().children(keys))
    }

    /// The header of the group at the top. It stays while the rows scroll, until the next one pushes it away.
    fn render_top_header(&self, row_height: Pixels, cx: &App) -> Option<Div> {
        let group = self.found.get(self.current)?;
        let next = self.found.get(self.current + 1).map(|next| row_height * next.row as f32 - self.scrolled());
        let top = next.map_or(px(0.), |next| (next - row_height).min(px(0.)));
        Some(self.render_header(group.group, cx).absolute().top(top).left_0())
    }

    fn render_names(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        v_flex()
            .id("keymap-groups")
            .w(rems(14.))
            .flex_none()
            .h_full()
            .p_1()
            .border_r_1()
            .border_color(colors.border)
            .overflow_y_scroll()
            .track_scroll(&self.names_scroll_handle)
            .children(self.found.iter().enumerate().map(|(ix, found)| {
                let is_current = ix == self.current;
                let row = found.row;
                h_flex()
                    .id(("keymap-group", found.group))
                    .h(GROUP_NAME_HEIGHT)
                    .flex_none()
                    .px_2()
                    .gap_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(is_current, |name| name.bg(colors.element_selected))
                    .when(!is_current, |name| name.hover(|name| name.bg(colors.element_hover)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.scroll_to(ROW_HEIGHT.to_pixels(window.rem_size()) * row as f32, cx);
                    }))
                    .child(div().flex_1().min_w_0().child(Label::new(self.groups[found.group].name).truncate()))
                    .child(Label::new(found.count.to_string()).color(Color::Muted).size(LabelSize::Small))
            }))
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
        let row_height = ROW_HEIGHT.to_pixels(window.rem_size());
        let visible_rows = (window.viewport_size().height * LIST_HEIGHT / row_height).floor().max(1.);
        let current = group_at(&self.found, (self.scrolled() / row_height) as usize);
        if current != self.current {
            self.current = current;
            self.names_scroll_handle.scroll_to_item(current);
        }
        let last_group = self.found.last().map_or(0, |group| group.row);
        let row_count = self.rows.len() + rows_below(self.rows.len(), last_group, visible_rows as usize);
        v_flex()
            .key_context("KeymapCheatsheet")
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &menu::SelectNext, window, cx| this.scroll(1., window, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrevious, window, cx| this.scroll(-1., window, cx)))
            .on_action(cx.listener(|this, _: &editor::actions::MovePageDown, window, cx| this.scroll(PAGE, window, cx)))
            .on_action(cx.listener(|this, _: &editor::actions::MovePageUp, window, cx| this.scroll(-PAGE, window, cx)))
            .elevation_2(cx)
            .overflow_hidden()
            .w(rems(64.).to_pixels(window.rem_size()).min(window.viewport_size().width * 0.94))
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
                h_flex()
                    .h(row_height * visible_rows)
                    .items_start()
                    .child(self.render_names(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .bg(cx.theme().colors().editor_background)
                            .child(
                                uniform_list(
                                    "keymap-rows",
                                    row_count,
                                    cx.processor(|this, range: Range<usize>, _, cx| {
                                        range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()
                                    }),
                                )
                                .size_full()
                                .track_scroll(&self.scroll_handle),
                            )
                            .children(self.render_top_header(row_height, cx))
                            .vertical_scrollbar_for(&self.scroll_handle, window, cx),
                    )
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

    fn group(name: &'static str, lines: &[(&'static str, &'static str)]) -> ShortcutGroup {
        let shortcuts = lines.iter().map(|(text, place)| Shortcut { place, ..shortcut(text, &["cmd-s"], &[]) });
        ShortcutGroup { name, shortcuts: shortcuts.collect() }
    }

    #[test]
    fn test_find_leaves_out_groups_without_a_match() {
        let groups = [group("Git", &[("Commit", ""), ("Push", "")]), group("Basics", &[("Save", "")])];
        let (rows, found) = find(&groups, "");
        assert_eq!(
            rows,
            [Row::Group(0), Row::Shortcut(0, 0), Row::Shortcut(0, 1), Row::Space, Row::Group(1), Row::Shortcut(1, 0)]
        );
        assert_eq!(found, [Found { group: 0, row: 0, count: 2 }, Found { group: 1, row: 4, count: 1 }]);
        let (rows, found) = find(&groups, " save ");
        assert_eq!(rows, [Row::Group(1), Row::Shortcut(1, 0)]);
        assert_eq!(found, [Found { group: 1, row: 0, count: 1 }]);
        assert_eq!(find(&groups, "nothing"), (vec![], vec![]));
    }

    #[test]
    fn test_main_place_is_shared_by_more_than_half() {
        let editor = "in the editor";
        assert_eq!(main_place(&group("", &[("a", ""), ("b", editor), ("c", editor)])), Some(editor));
        assert_eq!(main_place(&group("", &[("a", ""), ("b", "")])), Some(""));
        assert_eq!(main_place(&group("", &[("a", ""), ("b", editor)])), None);
        assert_eq!(place_label(""), "everywhere");
        assert_eq!(place_label(editor), editor);
    }

    #[test]
    fn test_group_at() {
        let found = [Found { group: 2, row: 0, count: 2 }, Found { group: 5, row: 4, count: 1 }];
        // The space before a group still belongs to the one above.
        assert_eq!([0, 3, 4, 9].map(|row| group_at(&found, row)), [0, 0, 1, 1]);
        assert_eq!(group_at(&[], 0), 0);
    }

    #[test]
    fn test_rows_below_let_the_last_group_reach_the_top() {
        assert_eq!(rows_below(100, 90, 20), 10);
        assert_eq!(rows_below(100, 70, 20), 0);
        assert_eq!(rows_below(15, 10, 20), 0);
    }
}
