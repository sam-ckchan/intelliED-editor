mod popup_size;
mod usages_tab;
mod visible_part;

use std::cmp::Reverse;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use editor::Editor;
use editor::GotoDefinitionKind;
use editor::ListKind;
use editor::OpenResultsIn;
use editor::ReferencesPicker;
use editor::UsagesOpener;
use editor::actions::FindAllReferences;
use editor::actions::GoToDeclaration;
use editor::actions::GoToDefinition;
use editor::actions::GoToImplementation;
use editor::actions::GoToTypeDefinition;
use editor::hover_links::HoverLink;
use file_icons::FileIcons;
use fuzzy::StringMatchCandidate;
use gpui::AnyElement;
use gpui::App;
use gpui::AppContext;
use gpui::AsyncWindowContext;
use gpui::ClickEvent;
use gpui::Context;
use gpui::DismissEvent;
use gpui::DragMoveEvent;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::HighlightStyle;
use gpui::LineLayout;
use gpui::MouseButton;
use gpui::Pixels;
use gpui::Rems;
use gpui::StyledText;
use gpui::Subscription;
use gpui::Task;
use gpui::TaskExt as _;
use gpui::TextRun;
use gpui::TextStyle;
use gpui::WeakEntity;
use gpui::prelude::InteractiveElement;
use gpui::prelude::IntoElement;
use gpui::prelude::ParentElement;
use gpui::prelude::Render;
use gpui::prelude::StatefulInteractiveElement;
use gpui::prelude::Styled;
use gpui::px;
use language::Buffer;
use language::HighlightId;
use language::LanguageAwareStyling;
use picker::DEFAULT_MODAL_WIDTH;
use picker::Picker;
use picker::PickerDelegate;
use popup_size::ChosenSize;
use popup_size::Edge;
use popup_size::max_size;
use project::Location;
use project::LocationLink;
use project::ProjectPath;
use project::References;
use project::Usage;
use project::UsageKind;
use rustc_hash::FxHashMap;
use text::Anchor;
use text::Point;
use ui::Button;
use ui::Divider;
use ui::FluentBuilder;
use ui::IconButton;
use ui::ListItem;
use ui::ListItemSpacing;
use ui::TextSize;
use ui::Tooltip;
use ui::font;
use ui::prelude::ActiveTheme;
use ui::prelude::ButtonCommon as _;
use ui::prelude::Clickable as _;
use ui::prelude::Color;
use ui::prelude::DynamicSpacing;
use ui::prelude::Icon;
use ui::prelude::IconName;
use ui::prelude::IconSize;
use ui::prelude::Label;
use ui::prelude::LabelCommon;
use ui::prelude::LabelSize;
use ui::prelude::SharedString;
use ui::prelude::Toggleable;
use ui::prelude::Window;
use ui::prelude::div;
use ui::prelude::h_flex;
use ui::prelude::relative;
use ui::prelude::rems;
use ui::tooltip_container;
use usages_tab::UsagesTab;
use util::ResultExt as _;
use visible_part::ELLIPSIS;
use visible_part::shown_range;
use visible_part::visible_part;
use workspace::ModalView;
use workspace::Toast;
use workspace::Workspace;
use workspace::notifications::NotificationId;
use workspace::pane::NavigationEntry;

pub fn init(cx: &mut App) {
    popup_size::init(cx);
    cx.set_global(ReferencesPicker(|references, kind, name, editor, window, cx| {
        let Some(workspace) = editor.upgrade().and_then(|editor| editor.read(cx).workspace()) else {
            return;
        };
        let matches = build_location_matches(&references, false, cx);
        let found = Found { references, name };
        let kind = match kind {
            ListKind::Usages => LspPickerKind::References,
            ListKind::Implementations => LspPickerKind::Implementation,
            ListKind::Overridden => LspPickerKind::Declaration,
        };
        workspace.update(cx, |workspace, cx| {
            workspace.toggle_modal(window, cx, |window, cx| {
                LspLocationsPicker::new(kind, found, matches, editor, None, window, cx)
            });
        });
    }));
    cx.set_global(UsagesOpener(|references, name, workspace, window, cx| {
        UsagesTab::open(LspPickerKind::References, Found { references, name }, workspace, window, cx);
    }));
    cx.observe_new(register).detach();
}

/// Registers handlers for the navigation actions on each full editor. When the
/// action resolves to [`OpenResultsIn::Picker`], we open the filterable picker;
/// otherwise we `cx.propagate()` so the editor's own handler runs and builds a
/// multibuffer.
fn register(editor: &mut Editor, _window: Option<&mut Window>, cx: &mut Context<Editor>) {
    if !editor.mode().is_full() {
        return;
    }
    let handle = cx.entity().downgrade();
    editor
        .register_action({
            let handle = handle.clone();
            move |action: &GoToDefinition, window, cx| {
                handle_nav_action(action.open_results_in, LspPickerKind::Definition, &handle, window, cx);
            }
        })
        .detach();
    editor
        .register_action({
            let handle = handle.clone();
            move |action: &GoToDeclaration, window, cx| {
                handle_nav_action(action.open_results_in, LspPickerKind::Declaration, &handle, window, cx);
            }
        })
        .detach();
    editor
        .register_action({
            let handle = handle.clone();
            move |action: &GoToImplementation, window, cx| {
                handle_nav_action(action.open_results_in, LspPickerKind::Implementation, &handle, window, cx);
            }
        })
        .detach();
    editor
        .register_action({
            let handle = handle.clone();
            move |action: &GoToTypeDefinition, window, cx| {
                handle_nav_action(action.open_results_in, LspPickerKind::TypeDefinition, &handle, window, cx);
            }
        })
        .detach();
    editor
        .register_action(move |action: &FindAllReferences, window, cx| {
            handle_nav_action(action.open_results_in, LspPickerKind::References, &handle, window, cx);
        })
        .detach();
}

/// Either opens the picker for the editor, or propagates the action so the
/// editor's built-in (multibuffer) handler runs. A `None` argument falls back to
/// opening the multibuffer.
fn handle_nav_action(
    open_results_in: Option<OpenResultsIn>,
    kind: LspPickerKind,
    editor: &WeakEntity<Editor>,
    window: &Window,
    cx: &mut App,
) {
    if open_results_in != Some(OpenResultsIn::Picker) {
        cx.propagate();
        return;
    }
    LspLocationsPicker::open_for_editor(kind, editor.clone(), window, cx);
}

/// Runs the LSP query for `kind` and returns the raw locations. Returns `None`
/// (and reports any error) when there is nothing to query, so the caller stops
/// without an empty-results toast. Deduplication and dropping fileless results
/// happen later in [`build_location_matches`].
async fn run_picker_query(
    kind: LspPickerKind,
    editor: &WeakEntity<Editor>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Option<References> {
    let query = editor.update(cx, |editor, cx| kind.run_query(editor, cx)).ok().flatten()?;
    match query.await {
        Ok(locations) => Some(locations),
        Err(error) => {
            log::error!("LSP {kind:?} query failed: {error:#}");
            workspace.update(cx, |workspace, cx| workspace.show_error(error, cx)).log_err();
            None
        }
    }
}

/// Runs the query for `kind` and builds the displayable, deduped matches.
async fn run_picker_matches(
    kind: LspPickerKind,
    editor: &WeakEntity<Editor>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Option<(Found, Vec<LocationMatch>)> {
    let references = run_picker_query(kind, editor, workspace, cx).await?;
    editor
        .update(cx, |editor, cx| {
            let matches = build_location_matches(&references, false, cx);
            (Found { references, name: editor.name_at_caret(cx) }, matches)
        })
        .ok()
}

/// What a list shows, kept to show it in a tab too.
struct Found {
    references: References,
    /// The name that it is about.
    name: String,
}

fn show_no_results_toast(workspace: &WeakEntity<Workspace>, kind: LspPickerKind, cx: &mut AsyncWindowContext) {
    workspace
        .update(cx, |workspace, cx| {
            struct NoLspResults;
            workspace
                .show_toast(Toast::new(NotificationId::unique::<NoLspResults>(), kind.empty_message()).autohide(), cx);
        })
        .log_err();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LspPickerKind {
    References,
    Definition,
    Declaration,
    Implementation,
    TypeDefinition,
}

impl LspPickerKind {
    /// How one result is called, and several.
    const fn nouns(self) -> [&'static str; 2] {
        match self {
            LspPickerKind::References => ["usage", "usages"],
            LspPickerKind::Definition => ["definition", "definitions"],
            LspPickerKind::Declaration => ["declaration", "declarations"],
            LspPickerKind::Implementation => ["implementation", "implementations"],
            LspPickerKind::TypeDefinition => ["type definition", "type definitions"],
        }
    }

    const fn placeholder(self) -> &'static str {
        match self {
            LspPickerKind::References => "Filter references…",
            LspPickerKind::Definition => "Filter definitions…",
            LspPickerKind::Declaration => "Filter declarations…",
            LspPickerKind::Implementation => "Filter implementations…",
            LspPickerKind::TypeDefinition => "Filter type definitions…",
        }
    }

    /// Above the places that aren't certain.
    const fn unsure_title(self) -> &'static str {
        match self {
            LspPickerKind::Implementation => "Uncertain: the supertype or signature may be another one",
            _ => "Uncertain: the name may mean the same thing here",
        }
    }

    /// Message shown when the query produces no results, so the command does not
    /// appear to silently do nothing.
    const fn empty_message(self) -> &'static str {
        match self {
            LspPickerKind::References => "No references found",
            LspPickerKind::Definition => "No definitions found",
            LspPickerKind::Declaration => "No declarations found",
            LspPickerKind::Implementation => "No implementations found",
            LspPickerKind::TypeDefinition => "No type definitions found",
        }
    }

    /// Runs the query for this kind against the active editor, returning the raw
    /// locations to populate the picker.
    fn run_query(self, editor: &mut Editor, cx: &mut Context<Editor>) -> Option<Task<anyhow::Result<References>>> {
        let kind = match self {
            LspPickerKind::References => return editor.find_all_references_locations(cx),
            LspPickerKind::Definition => GotoDefinitionKind::Symbol,
            LspPickerKind::Declaration => GotoDefinitionKind::Declaration,
            LspPickerKind::Implementation => GotoDefinitionKind::Implementation,
            LspPickerKind::TypeDefinition => GotoDefinitionKind::Type,
        };
        let locations = editor.definition_locations_of_kind(kind, cx)?;
        Some(cx.spawn(async move |_, _| {
            let usages = locations.await?.into_iter().map(Usage::from).collect();
            Ok(References { usages, ..References::default() })
        }))
    }
}

pub struct LspLocationsPicker {
    picker: Entity<Picker<LspLocationsDelegate>>,
    _subscription: Subscription,
}

impl LspLocationsPicker {
    fn open_for_editor(kind: LspPickerKind, editor: WeakEntity<Editor>, window: &Window, cx: &mut App) {
        let Some(editor) = editor.upgrade() else {
            return;
        };
        let Some(workspace) = editor.read(cx).workspace() else {
            return;
        };
        workspace.update(cx, |_, cx| Self::open(kind, editor, window, cx));
    }

    /// Opens the picker for `kind`: runs a fresh LSP query and shows the
    /// results. An empty definitions query falls back to references, matching
    /// [`Editor::go_to_definition`].
    fn open(kind: LspPickerKind, editor: Entity<Editor>, window: &Window, cx: &Context<Workspace>) {
        let editor = editor.downgrade();
        cx.spawn_in(window, async move |workspace, cx| {
            // The kind the user invoked, kept for user-facing messages even if
            // the query below falls back to references.
            let invoked_kind = kind;
            let mut kind = kind;

            // Count on the built matches (not raw locations): they are deduped by
            // range and exclude fileless results, so a single distinct result
            // jumps directly and a fileless-only result reports "no results"
            // instead of opening a blank picker.
            let Some((mut found, mut matches)) = run_picker_matches(kind, &editor, &workspace, cx).await else {
                return;
            };

            if matches.is_empty() && kind == LspPickerKind::Definition {
                kind = LspPickerKind::References;
                let Some(references) = run_picker_matches(kind, &editor, &workspace, cx).await else {
                    return;
                };
                (found, matches) = references;
            }

            if matches.is_empty() {
                show_no_results_toast(&workspace, invoked_kind, cx);
                return;
            }

            if matches.len() == 1 {
                if let Some(location_match) = matches.into_iter().next() {
                    let location = Location { buffer: location_match.buffer, range: location_match.anchor_range };
                    if let Ok(task) =
                        editor.update_in(cx, |editor, window, cx| editor.open_location(location, false, window, cx))
                    {
                        task.await.log_err();
                    }
                }
                return;
            }

            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.toggle_modal(window, cx, |window, cx| {
                        Self::new(kind, found, matches, editor, None, window, cx)
                    });
                })
                .log_err();
        })
        .detach();
    }

    fn new(
        kind: LspPickerKind,
        found: Found,
        matches: Vec<LocationMatch>,
        editor: WeakEntity<Editor>,
        origin: Option<NavigationEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let delegate = LspLocationsDelegate::new(kind, found, matches, editor, origin, window, cx);
        let picker = cx.new(|cx| Picker::list(delegate, window, cx));
        let subscription = cx.subscribe(&picker, |_, _, _: &DismissEvent, cx| {
            cx.emit(DismissEvent);
        });
        Self { picker, _subscription: subscription }
    }
}

impl ModalView for LspLocationsPicker {}

impl EventEmitter<DismissEvent> for LspLocationsPicker {}

impl Focusable for LspLocationsPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl Render for LspLocationsPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (width, height) = popup_size(self.picker.read(cx).delegate.needed_width, window, cx);
        self.picker.update(cx, |picker, _| picker.set_size(width, height));
        div()
            .relative()
            .child(self.picker.clone())
            .on_drag_move(cx.listener(|_, event: &DragMoveEvent<Edge>, window, cx| {
                let edge = *event.drag(cx);
                let max = max_size(window.viewport_size(), MODAL_TOP.to_pixels(window.rem_size()));
                ChosenSize::get(cx).dragged(edge, event.bounds, event.event.position, max).set(cx);
                cx.notify();
            }))
            .children(Edge::ALL.map(|edge| Self::render_handle(edge, cx)))
    }
}

/// Where the workspace shows its modals.
const MODAL_TOP: Rems = Rems(5.);
/// How far the area that an edge can be dragged by goes into the popup, and out of it.
const HANDLE_INSIDE: Pixels = px(3.);
const HANDLE_OUTSIDE: Pixels = px(5.);
const CORNER: Pixels = px(14.);

fn popup_size(needed_width: Pixels, window: &Window, cx: &App) -> (Pixels, Option<Pixels>) {
    let max = max_size(window.viewport_size(), MODAL_TOP.to_pixels(window.rem_size()));
    ChosenSize::get(cx).fitted(needed_width, max)
}

impl LspLocationsPicker {
    fn render_handle(edge: Edge, cx: &Context<Self>) -> impl IntoElement + use<> {
        let thickness = HANDLE_INSIDE + HANDLE_OUTSIDE;
        div()
            .id(match edge {
                Edge::Left => "resize-left",
                Edge::Right => "resize-right",
                Edge::Bottom => "resize-bottom",
                Edge::BottomLeft => "resize-bottom-left",
                Edge::BottomRight => "resize-bottom-right",
            })
            .absolute()
            .occlude()
            .map(|this| match edge {
                Edge::Left => this.left(-HANDLE_OUTSIDE).top_0().bottom_0().w(thickness).cursor_ew_resize(),
                Edge::Right => this.right(-HANDLE_OUTSIDE).top_0().bottom_0().w(thickness).cursor_ew_resize(),
                Edge::Bottom => this.bottom(-HANDLE_OUTSIDE).left_0().right_0().h(thickness).cursor_ns_resize(),
                Edge::BottomLeft => {
                    this.bottom(-HANDLE_OUTSIDE).left(-HANDLE_OUTSIDE).size(CORNER).cursor_nesw_resize()
                }
                Edge::BottomRight => {
                    this.bottom(-HANDLE_OUTSIDE).right(-HANDLE_OUTSIDE).size(CORNER).cursor_nwse_resize()
                }
            })
            // Not a click outside, which would close the popup.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    ChosenSize::default().set(cx);
                    cx.notify();
                }
            }))
            .on_drag(edge, |_, _, _, cx| cx.new(|_| gpui::Empty))
    }
}

/// A part of the list with a title of its own, in the order that they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Group {
    Kind(Option<UsageKind>),
    /// It may not belong to the results.
    Unsure,
    // These two are no usages, and only in the tab.
    Import,
    Declaration,
}

struct LocationMatch {
    group: Group,
    is_write: bool,
    /// The declaration that gives the value, which isn't counted as a usage.
    is_initial_value: bool,
    path: ProjectPath,
    buffer: Entity<Buffer>,
    anchor_range: Range<Anchor>,
    range: Range<usize>,
    display_text: String,
    syntax_highlights: Vec<(Range<usize>, HighlightId)>,
    match_range: Range<usize>,
    line_number: u32,
}

/// A row in the grouped display list: a non-selectable file header, a match, a
/// separator between file groups, or the title of a group with its number of usages. `selected_index` indexes into this list.
enum Entry {
    Header(ProjectPath),
    Match(usize),
    Separator,
    Title(Group, usize),
}

struct LspLocationsDelegate {
    kind: LspPickerKind,
    /// `None` once it was handed to the tab.
    found: Option<Found>,
    editor: WeakEntity<Editor>,
    origin: Option<NavigationEntry>,
    all_matches: Vec<LocationMatch>,
    candidates: Arc<[StringMatchCandidate]>,
    matches: Vec<usize>,
    entries: Vec<Entry>,
    selected_index: usize,
    max_line_number: u32,
    /// For the longest row to show whole.
    needed_width: Pixels,
    /// The usages do different things, so each kind has a title.
    has_kinds: bool,
    only_writes: bool,
}

impl LspLocationsDelegate {
    fn new(
        kind: LspPickerKind,
        found: Found,
        all_matches: Vec<LocationMatch>,
        editor: WeakEntity<Editor>,
        origin: Option<NavigationEntry>,
        window: &Window,
        cx: &App,
    ) -> Self {
        // Match against the line text and the file path, mirroring the fuzzy
        // matching every other ed picker uses.
        let candidates = all_matches
            .iter()
            .enumerate()
            .map(|(index, location_match)| {
                StringMatchCandidate::new(
                    index,
                    &format!("{} {}", location_match.display_text, location_match.path.path.as_unix_str()),
                )
            })
            .collect();
        let matches = (0..all_matches.len()).collect();
        let has_kinds = has_several_kinds(all_matches.iter().map(|it| it.group));
        let mut this = Self {
            kind,
            found: Some(found),
            editor,
            origin,
            all_matches,
            candidates,
            matches,
            entries: Vec::new(),
            selected_index: 0,
            max_line_number: 0,
            needed_width: Pixels::ZERO,
            has_kinds,
            only_writes: false,
        };
        this.rebuild_entries();
        this.needed_width = this.measure_width(window, cx);
        this
    }

    /// Rebuilds the grouped [`Self::entries`] from the filtered [`Self::matches`]:
    /// one title per kind of usage, one header per file, its matches, and a separator before
    /// every group after the first. Selection snaps to the first selectable row.
    fn rebuild_entries(&mut self) {
        let mut entries = Vec::with_capacity(self.matches.len());
        let mut last_path: Option<&ProjectPath> = None;
        let mut last_group = None;
        let mut max_line_number = 0;
        let shown = |index: &&usize| !self.only_writes || self.all_matches[**index].is_write;
        for &match_index in self.matches.iter().filter(shown) {
            let location_match = &self.all_matches[match_index];
            let group = location_match.group;
            let is_new_group = last_group.replace(group) != Some(group);
            if last_path != Some(&location_match.path) || is_new_group {
                if last_path.is_some() {
                    entries.push(Entry::Separator);
                }
                if is_new_group && (self.has_kinds || group == Group::Unsure) {
                    let usages = self.matches.iter().filter(shown).map(|index| &self.all_matches[*index]);
                    let count = usages.filter(|it| it.group == group && !it.is_initial_value).count();
                    entries.push(Entry::Title(group, count));
                }
                entries.push(Entry::Header(location_match.path.clone()));
                last_path = Some(&location_match.path);
            }
            max_line_number = max_line_number.max(location_match.line_number);
            entries.push(Entry::Match(match_index));
        }
        self.entries = entries;
        self.max_line_number = max_line_number;
        self.selected_index = first_selected(&self.entries, |index| self.all_matches[index].is_initial_value);
    }

    fn measure_width(&self, window: &Window, cx: &App) -> Pixels {
        // The longest in bytes may not be the widest, but that is among the first.
        let mut lines: Vec<&str> = self.all_matches.iter().map(|it| it.display_text.as_str()).collect();
        lines.sort_unstable_by_key(|line| Reverse(line.len()));
        let widths = lines.into_iter().take(20).map(|line| shape_code(line, window, cx).width);
        let widest_line = widths.fold(Pixels::ZERO, Pixels::max) + self.row_padding(window, cx);
        let paths = self.all_matches.iter().map(|it| it.path.path.as_unix_str());
        let longest_path = paths.max_by_key(|path| path.len()).unwrap_or_default().to_string();
        let run = TextRun { len: longest_path.len(), font: font::ui_font().clone(), ..TextRun::default() };
        let font_size = TextSize::Small.rems(cx).to_pixels(window.rem_size());
        let path = window.text_system().layout_line(longest_path, font_size, &[run], None).width;
        let widest_path = path + PATH_PADDING.to_pixels(window.rem_size());
        // Room for rounding.
        (widest_line.max(widest_path) + px(2.)).max(DEFAULT_MODAL_WIDTH.to_pixels(window.rem_size()))
    }

    fn line_number_width(&self) -> Rems {
        rems((self.max_line_number.max(1).ilog10() + 1) as f32 * 0.5)
    }

    /// What a row needs besides the code: the paddings of a `ListItem` and the line number.
    fn row_padding(&self, window: &Window, cx: &App) -> Pixels {
        let paddings = (DynamicSpacing::Base04.px(cx) + DynamicSpacing::Base06.px(cx)) * 2.;
        paddings + (self.line_number_width() + LINE_NUMBER_GAP).to_pixels(window.rem_size())
    }

    fn selected_location_match(&self) -> Option<&LocationMatch> {
        match self.entries.get(self.selected_index)? {
            Entry::Match(match_index) => self.all_matches.get(*match_index),
            Entry::Header(_) | Entry::Separator | Entry::Title(..) => None,
        }
    }

    fn open_in_tab(&mut self, window: &Window, cx: &mut Context<Picker<Self>>) {
        let workspace = self.editor.upgrade().and_then(|editor| editor.read(cx).workspace());
        let Some((workspace, found)) = workspace.zip(self.found.take()) else {
            return;
        };
        let kind = self.kind;
        cx.emit(DismissEvent);
        window.defer(cx, move |window, cx| UsagesTab::open(kind, found, &workspace, window, cx));
    }

    fn open_selected(&mut self, split: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(location_match) = self.selected_location_match() else {
            return;
        };
        let location = Location { buffer: location_match.buffer.clone(), range: location_match.anchor_range.clone() };
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        editor
            .update(cx, |editor, cx| {
                if let Some(origin) = self.origin.take() {
                    editor.navigate_to_hover_links(
                        None,
                        vec![HoverLink::Text(LocationLink { origin: None, target: location })],
                        Some(origin),
                        split,
                        window,
                        cx,
                    )
                } else {
                    editor.open_location(location, split, window, cx)
                }
            })
            .detach_and_log_err(cx);
        cx.emit(DismissEvent);
    }
}

/// `in_tab`: with the imports and the declaration, and without places whose text was deleted since.
fn build_location_matches(references: &References, in_tab: bool, cx: &App) -> Vec<LocationMatch> {
    use gpui::EntityId;
    let mut snapshots: FxHashMap<EntityId, language::BufferSnapshot> = FxHashMap::default();
    let count = references.usages.len() + references.unsure.len();
    let mut matches = Vec::with_capacity(count + 1);
    let is_write = |usage: &Usage| usage.kind == Some(UsageKind::Write);
    let certain = references.usages.iter().map(|it| (&it.location, Group::Kind(it.kind), is_write(it), false));
    let unsure = references.unsure.iter().map(|it| (&it.location, Group::Unsure, is_write(it), false));
    // A single usage is gone to, not listed.
    let initial = references.initial_value.iter().filter(|_| count > 1);
    let initial = initial.map(|location| (location, Group::Kind(Some(UsageKind::Write)), true, true));
    let imports = references.imports.iter().map(|location| (location, Group::Import, false, false));
    let declared_at = references.declared_at.iter().map(|location| (location, Group::Declaration, false, false));
    let named = imports.chain(declared_at).filter(|_| in_tab);

    for (location, group, is_write, is_initial_value) in certain.chain(unsure).chain(initial).chain(named) {
        let snapshot =
            snapshots.entry(location.buffer.entity_id()).or_insert_with(|| location.buffer.read(cx).snapshot());

        let Some(file) = snapshot.file() else {
            continue;
        };
        let path = ProjectPath { worktree_id: file.worktree_id(cx), path: file.path().clone() };

        let start_offset: usize = snapshot.summary_for_anchor(&location.range.start);
        let end_offset: usize = snapshot.summary_for_anchor(&location.range.end);
        if in_tab && start_offset == end_offset && location.range.start != location.range.end {
            continue;
        }
        let row = snapshot.offset_to_point(start_offset).row;
        let line_start = snapshot.point_to_offset(Point::new(row, 0));
        let line_end = snapshot.point_to_offset(Point::new(row, snapshot.line_len(row)));
        let full_line: String = snapshot.text_for_range(line_start..line_end).collect();

        // The row shows the line with leading indentation trimmed. Offsets below
        // are relative to that displayed text.
        let display_text = full_line.trim_start().to_string();
        let visible_start = line_end.saturating_sub(display_text.len());
        let visible_end = line_end;

        // Precompute syntax highlights for the displayed text so rendering a row
        // never re-snapshots the buffer or re-runs highlighting.
        let mut syntax_highlights = Vec::new();
        let mut offset = 0;
        for chunk in
            snapshot.chunks(visible_start..visible_end, LanguageAwareStyling { tree_sitter: true, diagnostics: false })
        {
            let chunk_len = chunk.text.len();
            if let Some(id) = chunk.syntax_highlight_id {
                syntax_highlights.push((offset..offset + chunk_len, id));
            }
            offset += chunk_len;
        }

        // The match span, clamped into the displayed text. `clamp` bounds each
        // endpoint to the line; `min`/`max` then keep the range well-ordered even
        // for a malformed/inverted LSP range (clamping alone preserves bounds but
        // not `start <= end`).
        let clamped_start = start_offset.clamp(visible_start, visible_end) - visible_start;
        let clamped_end = end_offset.clamp(visible_start, visible_end) - visible_start;
        let match_range = clamped_start.min(clamped_end)..clamped_start.max(clamped_end);

        matches.push(LocationMatch {
            group,
            is_write,
            is_initial_value,
            path,
            buffer: location.buffer.clone(),
            anchor_range: location.range.clone(),
            range: start_offset..end_offset,
            display_text,
            syntax_highlights,
            match_range,
            line_number: row + 1,
        });
    }

    // Group by file and order by position so the grouped display list is stable,
    // then drop exact-duplicate ranges a server may report more than once.
    matches.sort_by(|a, b| (a.group, &a.path, a.range.start).cmp(&(b.group, &b.path, b.range.start)));
    matches.dedup_by(|a, b| a.group == b.group && a.path == b.path && a.range == b.range);
    matches
}

/// Whether the certain usages are of more than one kind.
fn has_several_kinds(mut groups: impl Iterator<Item = Group>) -> bool {
    let first = groups.next();
    groups.any(|group| group != Group::Unsure && Some(group) != first)
}

const fn kind_title(kind: UsageKind) -> &'static str {
    match kind {
        UsageKind::Write => "Write",
        UsageKind::Read => "Read",
        UsageKind::Declaration => "Declared as type",
        UsageKind::New => "New instance",
        UsageKind::Call => "Call",
        UsageKind::Reference => "Method reference",
        UsageKind::Other => "Other",
        UsageKind::Unknown => "Unknown: the code around it can't be read",
    }
}

impl Group {
    fn title(self, kind: LspPickerKind) -> (&'static str, Color) {
        match self {
            Group::Kind(Some(UsageKind::Write)) => (kind_title(UsageKind::Write), Color::Accent),
            Group::Kind(Some(UsageKind::Unknown)) => (kind_title(UsageKind::Unknown), Color::Warning),
            Group::Kind(kind) => (kind.map_or("Other", kind_title), Color::Default),
            Group::Unsure => (kind.unsure_title(), Color::Warning),
            Group::Import => ("Import", Color::Default),
            Group::Declaration => ("Declaration", Color::Default),
        }
    }
}

impl LspLocationsDelegate {
    fn render_title(&self, group: Group, count: usize) -> impl IntoElement + use<> {
        let (title, color) = group.title(self.kind);
        h_flex()
            .px_2()
            .gap_1p5()
            .child(Label::new(title).weight(gpui::FontWeight::SEMIBOLD).color(color))
            .child(Label::new(count.to_string()).color(Color::Muted))
    }
}

/// The first usage rather than the declaration that sets the value, as the caret often comes from there.
fn first_selected(entries: &[Entry], is_initial_value: impl Fn(usize) -> bool) -> usize {
    let mut matches = entries.iter().enumerate().filter_map(|(row, entry)| match entry {
        Entry::Match(index) => Some((row, *index)),
        _ => None,
    });
    let first = matches.next();
    let usage = first.into_iter().chain(matches).find(|(_, index)| !is_initial_value(*index));
    usage.or(first).map_or(0, |(row, _)| row)
}

impl PickerDelegate for LspLocationsDelegate {
    type ListItem = AnyElement;

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        self.kind.placeholder().into()
    }

    fn searchbar_trailer(&self, _window: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let has_writes = self.has_kinds && self.all_matches.iter().any(|it| it.is_write);
        let only_writes = has_writes.then(|| {
            Button::new("only-writes", "Only Writes")
                .label_size(LabelSize::Small)
                .toggle_state(self.only_writes)
                .on_click(cx.listener(|picker, _, window, cx| {
                    picker.delegate.only_writes = !picker.delegate.only_writes;
                    picker.refresh(window, cx);
                    picker.focus(window, cx);
                }))
        });
        let open_in_tab = IconButton::new("open-in-tab", IconName::ArrowUpRight)
            .icon_size(IconSize::Small)
            .tooltip(Tooltip::text("Open in New Tab"))
            .on_click(cx.listener(|picker, _, window, cx| picker.delegate.open_in_tab(window, cx)));
        Some(h_flex().gap_1().children(only_writes).child(open_in_tab).into_any_element())
    }

    fn match_count(&self) -> usize {
        self.entries.len()
    }

    fn can_select(&self, ix: usize, _window: &mut Window, _cx: &mut Context<Picker<Self>>) -> bool {
        matches!(self.entries.get(ix), Some(Entry::Match(_)))
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn select_on_hover(&self) -> bool {
        false
    }

    fn set_selected_index(&mut self, ix: usize, _window: &mut Window, _cx: &mut Context<Picker<Self>>) {
        self.selected_index = ix;
    }

    fn update_matches(&mut self, query: String, _window: &mut Window, cx: &mut Context<Picker<Self>>) -> Task<()> {
        let query = query.trim().to_owned();
        let candidates = self.candidates.clone();
        cx.spawn(async move |picker, cx| {
            let matches = if query.is_empty() {
                (0..candidates.len()).collect()
            } else {
                let string_matches = fuzzy::match_strings(
                    &candidates,
                    &query,
                    false,
                    true,
                    candidates.len(),
                    &AtomicBool::default(),
                    cx.background_executor().clone(),
                )
                .await;
                let mut indices =
                    string_matches.into_iter().map(|string_match| string_match.candidate_id).collect::<Vec<_>>();
                // Restore the file-grouped, positional order (fuzzy returns by score).
                indices.sort_unstable();
                indices
            };
            picker
                .update(cx, |picker, cx| {
                    picker.delegate.matches = matches;
                    picker.delegate.rebuild_entries();
                    cx.notify();
                })
                .ok();
        })
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.open_selected(secondary, window, cx);
    }

    fn dismissed(&mut self, _window: &mut Window, cx: &mut Context<Picker<Self>>) {
        cx.emit(DismissEvent);
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        match self.entries.get(ix)? {
            Entry::Separator => {
                Some(div().py(DynamicSpacing::Base04.rems()).child(Divider::horizontal()).into_any_element())
            }
            Entry::Title(group, count) => Some(self.render_title(*group, *count).into_any_element()),
            Entry::Header(path) => {
                let file_name = path.path.file_name().map(|name| name.to_string()).unwrap_or_default();
                let directory =
                    path.path.parent().map(|parent| parent.display()).map(SharedString::new).unwrap_or_default();
                let abs_path = self
                    .editor
                    .upgrade()
                    .and_then(|editor| editor.read(cx).project()?.read(cx).absolute_path(path, cx))
                    .unwrap_or_else(|| path.path.as_std_path().to_path_buf());
                let file_icon = FileIcons::get_icon_for_file(&abs_path, None, cx)
                    .map(|icon| Icon::from_path(icon).color(Color::Muted).size(IconSize::Small));
                Some(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .px(DynamicSpacing::Base06.rems())
                        .py_1()
                        .gap_1p5()
                        .children(file_icon)
                        .child(div().flex_none().child(Label::new(file_name).size(LabelSize::Small)))
                        .when(!directory.is_empty(), |this| {
                            let directory = Label::new(directory).size(LabelSize::Small).color(Color::Muted);
                            this.child(div().min_w_0().child(directory.truncate_start()))
                        })
                        .into_any_element(),
                )
            }
            Entry::Match(match_index) => {
                let location_match = self.all_matches.get(*match_index)?;
                let width = popup_size(self.needed_width, window, cx).0 - self.row_padding(window, cx);
                let (line, is_cut) = render_matched_line(location_match, width, window, cx);
                Some(
                    ListItem::new(ix)
                        .spacing(ListItemSpacing::Sparse)
                        .inset(true)
                        .toggle_state(selected)
                        .when(is_cut, |this| {
                            let line = SharedString::from(&location_match.display_text);
                            this.tooltip(move |_, cx| cx.new(|_| WholeLine(line.clone())).into())
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(LINE_NUMBER_GAP)
                                .text_sm()
                                .child(
                                    h_flex().flex_none().w(self.line_number_width()).justify_end().child(
                                        Label::new(location_match.line_number.to_string())
                                            .color(Color::Custom(cx.theme().colors().text_muted.opacity(0.5))),
                                    ),
                                )
                                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(line))
                                .when(location_match.is_initial_value, |this| {
                                    let label = Label::new(INITIAL_VALUE).size(LabelSize::Small).color(Color::Muted);
                                    this.child(div().flex_none().child(label))
                                }),
                        )
                        .into_any_element(),
                )
            }
        }
    }
}

/// Beside a declaration that gives the value.
const INITIAL_VALUE: &str = "initial value";
const LINE_NUMBER_GAP: Rems = Rems(0.625);
/// The icon, the gaps and the paddings of a file's row.
const PATH_PADDING: Rems = Rems(3.);

/// The size that a row's text is drawn in, as set by `text_sm`.
const CODE_SIZE: Rems = Rems(0.875);

fn code_style(cx: &App) -> TextStyle {
    TextStyle {
        color: cx.theme().colors().text,
        font_family: font::buffer_font().family.clone(),
        font_features: font::buffer_font().features.clone(),
        font_fallbacks: font::buffer_font().fallbacks.clone(),
        font_size: font::buffer_font_size(cx).into(),
        font_weight: font::buffer_font().weight,
        line_height: relative(1.),
        ..Default::default()
    }
}

fn shape_code(text: &str, window: &Window, cx: &App) -> Arc<LineLayout> {
    let run = code_style(cx).to_run(text.len());
    window.text_system().layout_line(text, CODE_SIZE.to_pixels(window.rem_size()), &[run], None)
}

/// Renders what fits into `width` of the precomputed line, resolving the stored syntax highlight
/// ids against the current theme and overlaying the match with a highlighted
/// background and bold weight. Also returns whether something was left out.
fn render_matched_line(location_match: &LocationMatch, width: Pixels, window: &Window, cx: &App) -> (StyledText, bool) {
    let text = &location_match.display_text;
    let line = shape_code(text, window, cx);
    let ellipsis = shape_code(ELLIPSIS, window, cx).width;
    let x = |index| line.x_for_index(index).into();
    let part = visible_part(text, &location_match.match_range, width.into(), ellipsis.into(), x);
    let is_start_cut = part.start > 0;
    let is_end_cut = part.end < text.len();
    let before = if is_start_cut { ELLIPSIS } else { "" };
    let after = if is_end_cut { ELLIPSIS } else { "" };
    let shown = format!("{before}{}{after}", &text[part.clone()]);

    let syntax_theme = cx.theme().syntax();
    let syntax_highlights = location_match
        .syntax_highlights
        .iter()
        .filter_map(|(range, id)| Some((shown_range(range, &part, before.len())?, syntax_theme.get(*id).copied()?)))
        .collect::<Vec<_>>();

    let match_style = HighlightStyle {
        background_color: Some(if location_match.is_write {
            cx.theme().colors().editor_document_highlight_write_background
        } else {
            cx.theme().colors().search_match_background
        }),
        font_weight: Some(gpui::FontWeight::BOLD),
        ..Default::default()
    };
    let match_highlight =
        shown_range(&location_match.match_range, &part, before.len()).map(|range| (range, match_style));

    let highlights = gpui::combine_highlights(syntax_highlights, match_highlight);
    (StyledText::new(shown).with_default_highlights(&code_style(cx), highlights), is_start_cut || is_end_cut)
}

/// The tooltip of a row that shows only a part of its line.
struct WholeLine(SharedString);

impl Render for WholeLine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let max_width = window.viewport_size().width * 0.8;
        let line = div().max_w(max_width).font(font::buffer_font().clone()).text_sm().child(self.0.clone());
        tooltip_container(cx, |this, _| this.child(line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kinds_have_titles_only_if_there_are_several() {
        let kind = |kind| Group::Kind(Some(kind));
        assert!(has_several_kinds([kind(UsageKind::Write), kind(UsageKind::Read)].into_iter()));
        assert!(!has_several_kinds([kind(UsageKind::Call), kind(UsageKind::Call), Group::Unsure].into_iter()));
        assert!(!has_several_kinds([Group::Kind(None), Group::Kind(None)].into_iter()));
        assert!(!has_several_kinds([Group::Unsure].into_iter()));
    }

    #[test]
    fn test_writes_come_first_and_what_is_no_usage_last() {
        let mut groups = [
            Group::Declaration,
            Group::Import,
            Group::Unsure,
            Group::Kind(Some(UsageKind::Unknown)),
            Group::Kind(Some(UsageKind::Read)),
            Group::Kind(Some(UsageKind::Write)),
        ];
        groups.sort();
        assert_eq!(groups[0], Group::Kind(Some(UsageKind::Write)));
        assert_eq!(groups[3..], [Group::Unsure, Group::Import, Group::Declaration]);
    }

    #[test]
    fn test_kind_titles_differ() {
        use UsageKind::*;
        let titles = [Write, Read, Declaration, New, Call, Reference, Other, Unknown].map(kind_title);
        assert!((1..titles.len()).all(|index| !titles[..index].contains(&titles[index])));
    }

    #[test]
    fn test_the_first_usage_is_selected() {
        let entries = [Entry::Separator, Entry::Match(0), Entry::Match(1)];
        assert_eq!(first_selected(&entries, |_| false), 1);
        assert_eq!(first_selected(&entries, |index| index == 0), 2);
        assert_eq!(first_selected(&entries[..2], |index| index == 0), 1);
        assert_eq!(first_selected(&[], |_| false), 0);
    }
}
