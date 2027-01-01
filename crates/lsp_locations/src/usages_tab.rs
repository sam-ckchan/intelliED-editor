//! The tab that lists the usages of a name by what they do and by file, and lists of implementations
//! or definitions by file.

use std::ops::Range;
use std::time::Duration;

use editor::Editor;
use file_icons::FileIcons;
use gpui::App;
use gpui::Context;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::Render;
use gpui::ScrollStrategy;
use gpui::Subscription;
use gpui::Task;
use gpui::UniformListScrollHandle;
use gpui::WeakEntity;
use gpui::canvas;
use gpui::uniform_list;
use language::BufferEvent;
use project::Location;
use project::ProjectPath;
use project::References;
use project::Usage;
use rustc_hash::FxHashSet;
use text::Anchor;
use text::ToPoint as _;
use ui::Divider;
use ui::Tooltip;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::ItemNavHistory;
use workspace::Workspace;
use workspace::item::Item;

use crate::Found;
use crate::Group;
use crate::INITIAL_VALUE;
use crate::LocationMatch;
use crate::LspPickerKind;
use crate::WholeLine;
use crate::build_location_matches;
use crate::render_matched_line;

/// Edits nearby and the first parse of many files come in quick succession.
const REFRESH_DELAY: Duration = Duration::from_millis(200);
const INDENT: Rems = Rems(1.25);
const ROW_PADDING: Rems = Rems(0.5);
const ROW_GAP: Rems = Rems(0.375);
/// Room for "initial value".
const LABEL_WIDTH: Rems = Rems(6.);

/// A group, or a file in a group.
type Header = (Group, Option<ProjectPath>);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    /// `count`: of usages, so without the initial value.
    Header {
        header: Header,
        count: usize,
        is_folded: bool,
    },
    Match(usize),
}

/// What the rows are made of, in their order.
struct Place<'a> {
    group: Group,
    path: &'a ProjectPath,
    is_counted: bool,
}

/// Places of an unknown kind are listed without a title.
fn has_title(group: Group) -> bool {
    group != Group::Kind(None)
}

fn rows(places: &[Place], folded: &FxHashSet<Header>) -> Vec<Row> {
    let mut rows = Vec::new();
    let add_header = |rows: &mut Vec<Row>, header: Header, places: &[Place]| {
        let count = places.iter().filter(|place| place.is_counted).count();
        let is_folded = folded.contains(&header);
        rows.push(Row::Header { header, count, is_folded });
        !is_folded
    };
    let mut index = 0;
    for in_group in places.chunk_by(|a, b| a.group == b.group) {
        let group = in_group[0].group;
        let is_open = !has_title(group) || add_header(&mut rows, (group, None), in_group);
        for in_file in in_group.chunk_by(|a, b| a.path == b.path) {
            let header = (group, Some(in_file[0].path.clone()));
            if is_open && add_header(&mut rows, header, in_file) {
                rows.extend((index..index + in_file.len()).map(Row::Match));
            }
            index += in_file.len();
        }
    }
    rows
}

fn headers(places: &[Place]) -> FxHashSet<Header> {
    let files = places.iter().map(|place| (place.group, Some(place.path.clone())));
    let groups = places.iter().map(|place| (place.group, None)).filter(|(group, _)| has_title(*group));
    files.chain(groups).collect()
}

/// "5 usages in 2 files", without what is uncertain or no usage.
fn summary(places: &[Place], [one, several]: [&str; 2]) -> String {
    let certain: Vec<_> = places.iter().filter(|it| it.is_counted && matches!(it.group, Group::Kind(_))).collect();
    let files = certain.iter().map(|place| place.path).collect::<FxHashSet<_>>().len();
    let noun = if certain.len() == 1 { one } else { several };
    format!("{} {noun} in {files} {}", certain.len(), if files == 1 { "file" } else { "files" })
}

/// The row that holds the one at `index`: the file of a place, the group of a file.
fn parent_row(rows: &[Row], index: usize) -> Option<usize> {
    let is_parent = |row: &Row| match (&rows[index], row) {
        (Row::Match(_), Row::Header { header: (_, path), .. }) => path.is_some(),
        (Row::Header { header: (_, Some(_)), .. }, Row::Header { header: (_, path), .. }) => path.is_none(),
        _ => false,
    };
    rows.get(..index)?.iter().rposition(is_parent)
}

/// What a row stands for, to find it again in a new list.
#[derive(PartialEq)]
enum RowKey {
    Header(Header),
    Match(Group, ProjectPath, Anchor),
}

pub(crate) struct UsagesTab {
    kind: LspPickerKind,
    found: Found,
    workspace: WeakEntity<Workspace>,
    matches: Vec<LocationMatch>,
    summary: String,
    unsure: usize,
    line_number_width: Rems,
    rows: Vec<Row>,
    folded: FxHashSet<Header>,
    selected: usize,
    /// Of the list, as it was last drawn.
    width: Pixels,
    /// A listed file changed, so that the lines shown may be old.
    is_stale: bool,
    refresh: Option<Task<()>>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    nav_history: Option<ItemNavHistory>,
    _buffers: Vec<Subscription>,
}

impl UsagesTab {
    /// The same list asked for again takes the place of the earlier one.
    pub(crate) fn open(
        kind: LspPickerKind,
        found: Found,
        workspace: &Entity<Workspace>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let pane = workspace.read(cx).active_pane().clone();
        let existing = pane.read(cx).items_of_type::<Self>().find(|tab| tab.read(cx).lists_same(kind, &found));
        let tab = if let Some(tab) = existing {
            tab.update(cx, |tab, cx| tab.take(found, cx));
            tab
        } else {
            let workspace = workspace.downgrade();
            cx.new(|cx| {
                let mut tab = Self {
                    kind,
                    found: Found { references: References::default(), name: String::new() },
                    workspace,
                    matches: Vec::new(),
                    summary: String::new(),
                    unsure: 0,
                    line_number_width: Rems(0.),
                    rows: Vec::new(),
                    folded: FxHashSet::default(),
                    selected: 0,
                    width: Pixels::ZERO,
                    is_stale: false,
                    refresh: None,
                    scroll_handle: UniformListScrollHandle::new(),
                    focus_handle: cx.focus_handle(),
                    nav_history: None,
                    _buffers: Vec::new(),
                };
                tab.take(found, cx);
                let is_usage = |row: &Row| matches!(row, Row::Match(index) if !tab.matches[*index].is_initial_value);
                tab.selected = tab.rows.iter().position(is_usage).unwrap_or_default();
                tab
            })
        };
        pane.update(cx, |pane, cx| pane.add_item(Box::new(tab), true, true, None, window, cx));
    }

    fn lists_same(&self, kind: LspPickerKind, found: &Found) -> bool {
        let locations = |usages: &[Usage]| usages.iter().map(|usage| usage.location.clone()).collect::<Vec<_>>();
        let (old, new) = (&self.found.references, &found.references);
        self.kind == kind
            && self.found.name == found.name
            && old.declared_at == new.declared_at
            // Where the declaration isn't known, other things may have the same name.
            && (!old.declared_at.is_empty() || locations(&old.usages) == locations(&new.usages))
    }

    fn take(&mut self, found: Found, cx: &mut Context<Self>) {
        self.found = found;
        self.list(cx);
        let mut buffers = FxHashSet::default();
        let new = self.matches.iter().map(|it| &it.buffer).filter(|buffer| buffers.insert(buffer.entity_id()));
        let subscribe = |buffer| {
            cx.subscribe(buffer, |this: &mut Self, _, event: &BufferEvent, cx| {
                if matches!(event, BufferEvent::Edited | BufferEvent::Reparsed) {
                    this.is_stale = true;
                    cx.notify();
                }
            })
        };
        self._buffers = new.map(subscribe).collect();
    }

    /// Reads the lines anew.
    fn list(&mut self, cx: &mut Context<Self>) {
        let selected = self.key(self.selected);
        self.is_stale = false;
        self.matches = build_location_matches(&self.found.references, true, cx);
        self.summary = summary(&self.places(), self.kind.nouns());
        self.unsure = self.matches.iter().filter(|it| it.group == Group::Unsure).count();
        let last_line = self.matches.iter().map(|it| it.line_number).max().unwrap_or(1);
        self.line_number_width = rems((last_line.max(1).ilog10() + 1) as f32 * 0.5);
        self.update_rows(selected, cx);
    }

    fn places(&self) -> Vec<Place<'_>> {
        let place = |it: &LocationMatch| (it.group, it.is_initial_value);
        let places = self.matches.iter().map(|it| (place(it), &it.path));
        places.map(|((group, is_initial), path)| Place { group, path, is_counted: !is_initial }).collect()
    }

    fn key(&self, row: usize) -> Option<RowKey> {
        Some(match self.rows.get(row)? {
            Row::Header { header, .. } => RowKey::Header(header.clone()),
            Row::Match(index) => {
                let found = &self.matches[*index];
                RowKey::Match(found.group, found.path.clone(), found.anchor_range.start)
            }
        })
    }

    fn update_rows(&mut self, selected: Option<RowKey>, cx: &mut Context<Self>) {
        self.rows = rows(&self.places(), &self.folded);
        let same = selected
            .and_then(|selected| (0..self.rows.len()).find(|row| self.key(*row).is_some_and(|key| key == selected)));
        self.selected = same.unwrap_or_else(|| self.selected.min(self.rows.len().saturating_sub(1)));
        cx.notify();
    }

    fn set_folded(&mut self, header: Header, fold: bool, cx: &mut Context<Self>) {
        if fold {
            self.folded.insert(header.clone());
        } else {
            self.folded.remove(&header);
        }
        self.update_rows(Some(RowKey::Header(header)), cx);
    }

    fn fold_all(&mut self, fold: bool, cx: &mut Context<Self>) {
        let selected = self.key(self.selected);
        self.folded = if fold { headers(&self.places()) } else { FxHashSet::default() };
        self.update_rows(selected, cx);
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        self.selected = row.min(self.rows.len().saturating_sub(1));
        self.scroll_handle.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Folds or opens a group or file, or goes to a place.
    fn activate(&mut self, row: usize, split: bool, window: &Window, cx: &mut Context<Self>) {
        self.select(row, cx);
        match self.rows.get(row).cloned() {
            Some(Row::Header { header, is_folded, .. }) => self.set_folded(header, !is_folded, cx),
            Some(Row::Match(index)) => self.go_to(index, split, window, cx),
            None => {}
        }
    }

    fn go_to(&self, index: usize, split: bool, window: &Window, cx: &mut Context<Self>) {
        let found = &self.matches[index];
        let Location { buffer, range } = Location { buffer: found.buffer.clone(), range: found.anchor_range.clone() };
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            let opened = workspace.update(cx, |workspace, cx| {
                let pane = if split { workspace.adjacent_pane(window, cx) } else { workspace.active_pane().clone() };
                let point = range.start.to_point(buffer.read(cx));
                let editor: Entity<Editor> =
                    workspace.open_project_item(Some(pane), buffer, true, true, false, true, window, cx);
                editor.update(cx, |editor, cx| editor.go_to_singleton_buffer_point_silently(point, window, cx));
            });
            opened.log_err();
        });
    }

    fn select_child(&mut self, _: &menu::SelectChild, _: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(self.selected).cloned() {
            Some(Row::Header { header, is_folded: true, .. }) => self.set_folded(header, false, cx),
            Some(Row::Header { .. }) => self.select(self.selected + 1, cx),
            _ => {}
        }
    }

    fn select_parent(&mut self, _: &menu::SelectParent, _: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(self.selected).cloned() {
            Some(Row::Header { header, is_folded: false, .. }) => self.set_folded(header, true, cx),
            Some(_) => {
                if let Some(parent) = parent_row(&self.rows, self.selected) {
                    self.select(parent, cx);
                }
            }
            None => {}
        }
    }

    fn show_code(&self, window: &Window, cx: &mut Context<Self>) {
        let (references, name) = (self.found.references.clone(), self.found.name.clone());
        let [_, nouns] = self.kind.nouns();
        let title = match self.kind {
            LspPickerKind::References => format!("References to {name}"),
            _ => format!("Code of {nouns} of {name}"),
        };
        let uncertain_title = format!("Uncertain {nouns} of {name}");
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            let opened = workspace.update(cx, |workspace, cx| {
                Editor::open_references_as_code(workspace, references, title, uncertain_title, window, cx);
            });
            opened.log_err();
        });
    }

    fn render_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let tab = cx.weak_entity();
        let folding = ui::expand_collapse_buttons(move |expand, _, cx| {
            tab.update(cx, |tab, cx| tab.fold_all(!expand, cx)).ok();
        });
        h_flex()
            .flex_none()
            .h(rems(2.))
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .children(folding)
            .child(Divider::vertical().mx_1())
            .child(Label::new(self.summary.clone()).size(LabelSize::Small).color(Color::Muted))
            .when(self.unsure > 0, |this| {
                this.child(
                    Label::new(format!("{} uncertain", self.unsure)).size(LabelSize::Small).color(Color::Warning),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("show-code", "Show Code")
                    .label_size(LabelSize::Small)
                    .tooltip(Tooltip::text("Open the places with the code around them, to edit or search it"))
                    .on_click(cx.listener(|this, _, window, cx| this.show_code(window, cx))),
            )
    }

    fn render_row(&self, ix: usize, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = cx.theme().colors();
        let row = self.rows.get(ix)?;
        let depth = match row {
            Row::Header { header: (_, None), .. } => 0.,
            Row::Header { header: (group, _), .. } => f32::from(u8::from(has_title(*group))),
            Row::Match(index) => 2. + f32::from(u8::from(has_title(self.matches[*index].group))),
        };
        let indent = ROW_PADDING + INDENT * depth;
        let element = h_flex()
            .id(("usages-row", ix))
            .w_full()
            .h(rems(1.75))
            .pl(indent)
            .pr(ROW_PADDING)
            .gap(ROW_GAP)
            .text_sm()
            .when(self.selected == ix, |this| this.bg(colors.ghost_element_selected))
            .hover(|style| style.bg(colors.ghost_element_hover))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                this.activate(ix, event.modifiers().secondary(), window, cx);
            }));
        let chevron = |is_folded: bool| {
            let icon = if is_folded { IconName::ChevronRight } else { IconName::ChevronDown };
            Icon::new(icon).size(IconSize::XSmall).color(Color::Muted)
        };
        let count_label = |count: usize| Label::new(count.to_string()).color(Color::Muted).size(LabelSize::Small);
        Some(match row {
            Row::Header { header: (group, None), count, is_folded } => {
                let (title, color) = group.title(self.kind);
                // Its own color is hard to read on the selection.
                let color = if self.selected == ix { Color::Default } else { color };
                element
                    .child(chevron(*is_folded))
                    .child(Label::new(title).weight(gpui::FontWeight::SEMIBOLD).color(color).single_line())
                    .child(count_label(*count))
                    .into_any_element()
            }
            Row::Header { header: (_, Some(path)), count, is_folded } => {
                let icon = FileIcons::get_icon_for_file(path.path.as_std_path(), None, cx).map(Icon::from_path);
                let folder = path.path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
                element
                    .child(chevron(*is_folded))
                    .children(icon.map(|icon| icon.size(IconSize::Small).color(Color::Muted)))
                    .child(Label::new(path.path.file_name().unwrap_or_default().to_string()).single_line())
                    .when(*count > 0, |this| this.child(count_label(*count)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Label::new(folder).color(Color::Muted).size(LabelSize::Small).truncate_start()),
                    )
                    .into_any_element()
            }
            Row::Match(index) => {
                let found = &self.matches[*index];
                let number_width = self.line_number_width;
                let label = if found.is_initial_value { LABEL_WIDTH } else { Rems(0.) };
                let used = indent + ROW_PADDING + number_width + ROW_GAP * 2. + label;
                let width = self.width - used.to_pixels(window.rem_size());
                let (line, is_cut) = render_matched_line(found, width.max(Pixels::ZERO), window, cx);
                let number = Label::new(found.line_number.to_string()).size(LabelSize::Small).color(Color::Muted);
                element
                    .when(is_cut, |this| {
                        let line = SharedString::from(&found.display_text);
                        this.tooltip(move |_, cx| cx.new(|_| WholeLine(line.clone())).into())
                    })
                    .child(h_flex().flex_none().w(number_width).justify_end().child(number))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(line))
                    .when(found.is_initial_value, |this| {
                        let label = Label::new(INITIAL_VALUE).size(LabelSize::Small).color(Color::Muted);
                        this.child(div().flex_none().child(label))
                    })
                    .into_any_element()
            }
        })
    }
}

impl Render for UsagesTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only when it is drawn, so that typing in another tab doesn't read all the lines again.
        if self.is_stale && self.refresh.is_none() {
            self.refresh = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REFRESH_DELAY).await;
                this.update(cx, |this, cx| {
                    this.refresh = None;
                    this.list(cx);
                })
                .ok();
            }));
        }
        if self.width == Pixels::ZERO {
            self.width = window.viewport_size().width;
        }
        let tab = cx.entity();
        let measure = canvas(
            move |bounds, window, cx| {
                if tab.read(cx).width != bounds.size.width {
                    window.defer(cx, move |_, cx| {
                        tab.update(cx, |tab, cx| {
                            tab.width = bounds.size.width;
                            cx.notify();
                        });
                    });
                }
            },
            |_, (), _, _| {},
        );
        v_flex()
            .key_context("UsagesTab menu")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| this.select(this.selected + 1, cx)))
            .on_action(
                cx.listener(|this, _: &menu::SelectPrevious, _, cx| this.select(this.selected.saturating_sub(1), cx)),
            )
            .on_action(cx.listener(|this, _: &menu::SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectLast, _, cx| this.select(usize::MAX, cx)))
            .on_action(cx.listener(Self::select_child))
            .on_action(cx.listener(Self::select_parent))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                this.activate(this.selected, false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::SecondaryConfirm, window, cx| {
                this.activate(this.selected, true, window, cx);
            }))
            .size_full()
            .child(self.render_toolbar(cx))
            .child(
                div().relative().flex_1().min_h_0().child(measure.absolute().size_full()).child(
                    uniform_list(
                        "usages-rows",
                        self.rows.len(),
                        cx.processor(|this, range: Range<usize>, window, cx| {
                            range.filter_map(|ix| this.render_row(ix, window, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .size_full()
                    .track_scroll(&self.scroll_handle),
                ),
            )
    }
}

impl EventEmitter<()> for UsagesTab {}

impl Focusable for UsagesTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for UsagesTab {
    type Event = ();

    fn tab_content_text(&self, _: usize, _: &App) -> SharedString {
        let kind = match self.kind {
            LspPickerKind::References => "Usages",
            LspPickerKind::Definition => "Definitions",
            LspPickerKind::Declaration => "Declarations",
            LspPickerKind::Implementation => "Implementations",
            LspPickerKind::TypeDefinition => "Type definitions",
        };
        format!("{kind} of {}", self.found.name).into()
    }

    fn tab_icon(&self, _: &Window, _: &App) -> Option<Icon> {
        Some(Icon::new(IconName::ListTree))
    }

    fn show_toolbar(&self) -> bool {
        false
    }

    fn deactivated(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav_history) = &mut self.nav_history {
            nav_history.push::<()>(None, None, cx);
        }
    }

    fn set_nav_history(&mut self, nav_history: ItemNavHistory, _: &mut Window, _: &mut Context<Self>) {
        self.nav_history = Some(nav_history);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use project::UsageKind;
    use project::WorktreeId;
    use util::rel_path::RelPath;

    use super::*;

    const WRITE: Group = Group::Kind(Some(UsageKind::Write));
    const READ: Group = Group::Kind(Some(UsageKind::Read));
    const USAGES: [&str; 2] = ["usage", "usages"];

    fn path(path: &str) -> ProjectPath {
        let path = RelPath::new(Path::new(path)).unwrap().into_arc();
        ProjectPath { worktree_id: WorktreeId::from_usize(1), path }
    }

    fn places<'a>(places: &[(Group, &'a ProjectPath)]) -> Vec<Place<'a>> {
        places.iter().map(|(group, path)| Place { group: *group, path, is_counted: true }).collect()
    }

    /// `group/file:count`, `-` in front of a folded one, and the number of a place.
    fn shown(rows: &[Row]) -> Vec<String> {
        let name = |group: Group| group.title(LspPickerKind::References).0;
        let show = |row: &Row| match row {
            Row::Header { header: (group, path), count, is_folded } => {
                let file = path.as_ref().map(|path| format!("/{}", path.path.as_unix_str())).unwrap_or_default();
                format!("{}{}{file}:{count}", if *is_folded { "-" } else { "" }, name(*group))
            }
            Row::Match(index) => index.to_string(),
        };
        rows.iter().map(show).collect()
    }

    #[test]
    fn test_a_file_is_in_every_group_that_it_has_places_of() {
        let (a, b) = (path("a"), path("b"));
        let places = places(&[(WRITE, &a), (READ, &a), (READ, &a), (READ, &b), (Group::Import, &b)]);
        let all = rows(&places, &FxHashSet::default());
        let expected = [
            "Write:1",
            "Write/a:1",
            "0",
            "Read:3",
            "Read/a:2",
            "1",
            "2",
            "Read/b:1",
            "3",
            "Import:1",
            "Import/b:1",
            "4",
        ];
        assert_eq!(shown(&all), expected);
        // Folded in one group, it stays open in the other.
        let folded = FxHashSet::from_iter([(READ, Some(a.clone())), (Group::Import, None)]);
        let expected = ["Write:1", "Write/a:1", "0", "Read:3", "-Read/a:2", "Read/b:1", "3", "-Import:1"];
        assert_eq!(shown(&rows(&places, &folded)), expected);
    }

    #[test]
    fn test_places_of_an_unknown_kind_are_only_grouped_by_file() {
        let (a, b) = (path("a"), path("b"));
        let places = places(&[(Group::Kind(None), &a), (Group::Kind(None), &b), (Group::Unsure, &b)]);
        let rows = rows(&places, &FxHashSet::default());
        assert!(matches!(&rows[0], Row::Header { header: (_, Some(path)), .. } if *path == a));
        assert!(matches!(&rows[4], Row::Header { header: (Group::Unsure, None), .. }));
        assert_eq!(rows.len(), 7);
    }

    #[test]
    fn test_collapse_all_leaves_the_groups_or_the_files() {
        let a = path("a");
        let kinds = places(&[(WRITE, &a), (READ, &a)]);
        assert_eq!(shown(&rows(&kinds, &headers(&kinds))), ["-Write:1", "-Read:1"]);
        let files = places(&[(Group::Kind(None), &a)]);
        assert_eq!(headers(&files).len(), 1);
        assert_eq!(rows(&files, &headers(&files)).len(), 1);
    }

    #[test]
    fn test_summary_counts_only_certain_usages() {
        let (a, b) = (path("a"), path("b"));
        let mut all = places(&[(WRITE, &a), (WRITE, &a), (READ, &b), (Group::Unsure, &b), (Group::Declaration, &a)]);
        assert_eq!(summary(&all, USAGES), "3 usages in 2 files");
        all[0].is_counted = false;
        assert_eq!(summary(&all[..2], USAGES), "1 usage in 1 file");
        assert!(shown(&rows(&all[..2], &FxHashSet::default())).contains(&"Write:1".to_string()));
    }

    #[test]
    fn test_parent_row() {
        let a = path("a");
        let rows = rows(&places(&[(WRITE, &a), (READ, &a), (READ, &a)]), &FxHashSet::default());
        // Write, a, 0, Read, a, 1, 2
        let parents = [None, Some(0), Some(1), None, Some(3), Some(4), Some(4)];
        assert_eq!((0..rows.len()).map(|row| parent_row(&rows, row)).collect::<Vec<_>>(), parents);
    }
}
