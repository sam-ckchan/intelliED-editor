use std::any::Any;
use std::cmp;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::fmt;
use std::iter;
use std::mem;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use anyhow::Result;
use ed_actions::command_palette::Toggle;
use ed_actions::editor::RevealInFileManager;
use ed_actions::workspace::CopyPath;
use ed_actions::workspace::CopyRelativePath;
use gpui::Action;
use gpui::AnyElement;
use gpui::App;
use gpui::AppContext as _;
use gpui::AsyncWindowContext;
use gpui::ClickEvent;
use gpui::ClipboardItem;
use gpui::Context;
use gpui::Div;
use gpui::DragMoveEvent;
use gpui::Entity;
use gpui::EntityId;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::FocusOutEvent;
use gpui::Focusable;
use gpui::KeyContext;
use gpui::MouseButton;
use gpui::NavigationDirection;
use gpui::Pixels;
use gpui::Point;
use gpui::PromptLevel;
use gpui::Render;
use gpui::ScrollHandle;
use gpui::Stateful;
use gpui::Subscription;
use gpui::Task;
use gpui::TaskExt;
use gpui::WeakEntity;
use gpui::WeakFocusHandle;
use gpui::Window;
use gpui::actions;
use gpui::prelude::Element;
use gpui::prelude::FluentBuilder;
use gpui::prelude::InteractiveElement;
use gpui::prelude::IntoElement;
use gpui::prelude::ParentElement;
use gpui::prelude::RenderOnce;
use gpui::prelude::StatefulInteractiveElement;
use gpui::prelude::Styled;
use itertools::Itertools;
use parking_lot::Mutex;
use project::DirectoryLister;
use project::Project;
use project::ProjectEntryId;
use project::ProjectPath;
use project::WorktreeId;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
use serde::Deserialize;
use theme::ThemeColors;
use ui::ContextMenu;
use ui::ContextMenuEntry;
use ui::ContextMenuItem;
use ui::IconButtonShape;
use ui::Indicator;
use ui::KeyBinding;
use ui::Tab;
use ui::TabBar;
use ui::Tooltip;
use ui::font;
use ui::prelude::ActiveTheme;
use ui::prelude::ButtonCommon;
use ui::prelude::ButtonSize;
use ui::prelude::ButtonStyle;
use ui::prelude::Clickable;
use ui::prelude::Color;
use ui::prelude::DefiniteLength;
use ui::prelude::DynamicSpacing;
use ui::prelude::ElementId;
use ui::prelude::FixedWidth;
use ui::prelude::Icon;
use ui::prelude::IconButton;
use ui::prelude::IconName;
use ui::prelude::IconSize;
use ui::prelude::Label;
use ui::prelude::LabelCommon;
use ui::prelude::StyledExt;
use ui::prelude::Toggleable;
use ui::prelude::VisibleOnHover;
use ui::prelude::div;
use ui::prelude::h_flex;
use ui::prelude::px;
use ui::prelude::relative;
use ui::prelude::v_flex;
use ui::right_click_menu;
use ui::utils;
use util::ResultExt;
use util::disambiguate;
use util::markdown::MarkdownInlineCode;
use util::truncate_and_remove_front;

use crate::CloseWindow;
use crate::NewFile;
use crate::OpenInTerminal;
use crate::OpenTerminal;
use crate::SplitDirection;
use crate::ToggleFileFinder;
use crate::ToggleZoom;
use crate::Workspace;
use crate::WorkspaceItemBuilder;
use crate::ZoomIn;
use crate::ZoomOut;
use crate::invalid_item_view::InvalidItemView;
use crate::item::Item;
use crate::item::ItemBufferKind;
use crate::item::ItemHandle;
use crate::item::ProjectItemKind;
use crate::item::SaveOptions;
use crate::item::TabContentParams;
use crate::item::TabTooltipContent;
use crate::item::WeakItemHandle;
use crate::move_item;
use crate::notifications::NotifyResultExt;
use crate::preview;
use crate::preview::PreviewMode;
use crate::toolbar::Toolbar;

/// A selected entry in e.g. project panel.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SelectedEntry {
    pub worktree_id: WorktreeId,
    pub entry_id: ProjectEntryId,
}

/// A group of selected entries from project panel.
#[derive(Debug)]
pub struct DraggedSelection {
    pub active_selection: SelectedEntry,
    pub marked_selections: Arc<[SelectedEntry]>,
}

impl DraggedSelection {
    pub fn items<'a>(&'a self) -> Box<dyn Iterator<Item = &'a SelectedEntry> + 'a> {
        if self.marked_selections.contains(&self.active_selection) {
            Box::new(self.marked_selections.iter())
        } else {
            Box::new(iter::once(&self.active_selection))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveIntent {
    /// write all files (even if unchanged)
    /// prompt before overwriting on-disk changes
    Save,
    /// same as Save, but always formats regardless of the format_on_save setting
    FormatAndSave,
    /// same as Save, but without auto formatting
    SaveWithoutFormat,
    /// write any files that have local changes
    /// prompt before overwriting on-disk changes
    SaveAll,
    /// always prompt for a new path
    SaveAs,
    /// prompt "you have unsaved changes" before writing
    Close,
    /// write all dirty files, don't prompt on conflict
    Overwrite,
    /// skip all save-related behavior
    Skip,
}

/// Activates a specific item in the pane by its index.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
pub struct ActivateItem(pub usize);

/// Closes the currently active item in the pane.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields)]
pub struct CloseActiveItem {
    #[serde(default)]
    pub save_intent: Option<SaveIntent>,
    #[serde(default)]
    pub close_pinned: bool,
}

/// Closes all inactive items in the pane.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields)]
pub struct CloseOtherItems {
    #[serde(default)]
    pub save_intent: Option<SaveIntent>,
    #[serde(default)]
    pub close_pinned: bool,
}

/// Closes all multibuffers in the pane.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields)]
pub struct CloseMultibufferItems {
    #[serde(default)]
    pub save_intent: Option<SaveIntent>,
    #[serde(default)]
    pub close_pinned: bool,
}

/// Closes all items in the pane.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields)]
pub struct CloseAllItems {
    #[serde(default)]
    pub save_intent: Option<SaveIntent>,
    #[serde(default)]
    pub close_pinned: bool,
}

/// Closes all items to the right of the current item.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields)]
pub struct CloseItemsToTheRight {
    #[serde(default)]
    pub close_pinned: bool,
}

/// Closes all items to the left of the current item.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields)]
pub struct CloseItemsToTheLeft {
    #[serde(default)]
    pub close_pinned: bool,
}

/// Reveals the current item in the project panel.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields)]
pub struct RevealInProjectPanel {
    #[serde(skip)]
    pub entry_id: Option<u64>,
}

/// Opens the search interface with the specified configuration.
#[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields)]
pub struct DeploySearch {
    #[serde(default)]
    pub replace_enabled: bool,
    #[serde(default)]
    pub included_files: Option<String>,
    #[serde(default)]
    pub excluded_files: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub regex: Option<bool>,
    #[serde(default)]
    pub case_sensitive: Option<bool>,
    #[serde(default)]
    pub whole_word: Option<bool>,
    #[serde(default)]
    pub include_ignored: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub enum SplitMode {
    /// Move the active tab into a new pane. A lone tab stays and an empty pane
    /// opens on the other side; terminals open a new shell beside it instead.
    #[default]
    MovePane,
    /// Open an empty pane; terminals open a new shell in the active one's folder.
    EmptyPane,
}

macro_rules! split_structs {
    ($($name:ident => $doc:literal),* $(,)?) => {
        $(
            #[doc = $doc]
            #[derive(Clone, PartialEq, Debug, Deserialize, Default, Action)]
            #[action(namespace = pane)]
            #[serde(deny_unknown_fields, default)]
            pub struct $name {
                pub mode: SplitMode,
            }
        )*
    };
}

split_structs!(
    SplitLeft => "Splits the pane to the left.",
    SplitRight => "Splits the pane to the right.",
    SplitUp => "Splits the pane upward.",
    SplitDown => "Splits the pane downward.",
    SplitHorizontal => "Splits the pane horizontally.",
    SplitVertical => "Splits the pane vertically."
);

/// Activates the previous item in the pane.
#[derive(Clone, PartialEq, Debug, Deserialize, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields, default)]
pub struct ActivatePreviousItem {
    /// Whether to wrap from the first item to the last item.
    pub wrap_around: bool,
}

impl Default for ActivatePreviousItem {
    fn default() -> Self {
        Self { wrap_around: true }
    }
}

/// Activates the next item in the pane.
#[derive(Clone, PartialEq, Debug, Deserialize, Action)]
#[action(namespace = pane)]
#[serde(deny_unknown_fields, default)]
pub struct ActivateNextItem {
    /// Whether to wrap from the last item to the first item.
    pub wrap_around: bool,
}

impl Default for ActivateNextItem {
    fn default() -> Self {
        Self { wrap_around: true }
    }
}

actions!(
    pane,
    [
        /// Activates the last item in the pane.
        ActivateLastItem,
        /// Switches to the alternate file.
        AlternateFile,
        /// Navigates back in the tag stack.
        GoToOlderTag,
        /// Navigates forward in the tag stack.
        GoToNewerTag,
        /// Joins this pane into the next pane.
        JoinIntoNext,
        /// Joins all panes into one.
        JoinAll,
        /// Reopens the most recently closed item.
        ReopenClosedItem,
        /// Swaps the current item with the one to the left.
        SwapItemLeft,
        /// Swaps the current item with the one to the right.
        SwapItemRight,
        /// Toggles preview mode for the current tab.
        TogglePreviewTab,
        /// Toggles pin status for the current tab.
        TogglePinTab,
        /// Unpins all tabs in the pane.
        UnpinAllTabs,
    ]
);

const MAX_NAVIGATION_HISTORY_LEN: usize = 1024;
const TAB_DROP_MARKER_WIDTH: Pixels = px(2.);
/// Size of the split drop targets on a pane's edges, as a fraction of its smaller dimension.
const DROP_TARGET_SIZE: f32 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabDropSide {
    Before,
    After,
}

/// Splitting a pane with its own only tab would just move the pane, so it offers no split zones.
const fn drags_out_only_tab(from_this_pane: bool, items_len: usize) -> bool {
    from_this_pane && items_len <= 1
}

/// Which side of the tab at `ix` a drop lands on; `dragged_ix` is the dragged tab's index when it
/// comes from the same pane. `None` when the tab would stay where it is.
fn tab_drop_side(dragged_ix: Option<usize>, ix: usize) -> Option<TabDropSide> {
    match dragged_ix.map(|dragged_ix| dragged_ix.cmp(&ix)) {
        None | Some(cmp::Ordering::Greater) => Some(TabDropSide::Before),
        Some(cmp::Ordering::Less) => Some(TabDropSide::After),
        Some(cmp::Ordering::Equal) => None,
    }
}

pub enum Event {
    AddItem { item: Box<dyn ItemHandle> },
    ActivateItem { local: bool, focus_changed: bool },
    Remove { focus_on_pane: Option<Entity<Pane>> },
    RemovedItem { item: Box<dyn ItemHandle> },
    Split { direction: SplitDirection, mode: SplitMode },
    ItemPinned,
    ItemUnpinned,
    JoinAll,
    JoinIntoNext,
    ChangeItemTitle,
    Focus,
    ZoomIn,
    ZoomOut,
    UserSavedItem { item: Box<dyn WeakItemHandle>, save_intent: SaveIntent },
}

impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::AddItem { item } => f.debug_struct("AddItem").field("item", &item.item_id()).finish(),
            Event::ActivateItem { local, .. } => f.debug_struct("ActivateItem").field("local", local).finish(),
            Event::Remove { .. } => f.write_str("Remove"),
            Event::RemovedItem { item } => f.debug_struct("RemovedItem").field("item", &item.item_id()).finish(),
            Event::Split { direction, mode } => {
                f.debug_struct("Split").field("direction", direction).field("mode", mode).finish()
            }
            Event::JoinAll => f.write_str("JoinAll"),
            Event::JoinIntoNext => f.write_str("JoinIntoNext"),
            Event::ChangeItemTitle => f.write_str("ChangeItemTitle"),
            Event::Focus => f.write_str("Focus"),
            Event::ZoomIn => f.write_str("ZoomIn"),
            Event::ZoomOut => f.write_str("ZoomOut"),
            Event::UserSavedItem { item, save_intent } => {
                f.debug_struct("UserSavedItem").field("item", &item.id()).field("save_intent", save_intent).finish()
            }
            Event::ItemPinned => f.write_str("ItemPinned"),
            Event::ItemUnpinned => f.write_str("ItemUnpinned"),
        }
    }
}

/// A container for 0 to many items that are open in the workspace.
/// Treats all items uniformly via the [`ItemHandle`] trait, whether it's an editor, search results multibuffer, terminal or something else,
/// responsible for managing item tabs, focus and zoom states and drag and drop features.
/// Can be split, see `PaneGroup` for more details.
pub struct Pane {
    #[allow(clippy::type_complexity)]
    alternate_file_items: (Option<Box<dyn WeakItemHandle>>, Option<Box<dyn WeakItemHandle>>),
    focus_handle: FocusHandle,
    items: Vec<Box<dyn ItemHandle>>,
    activation_history: Vec<ActivationHistoryEntry>,
    next_activation_timestamp: Arc<AtomicUsize>,
    zoomed: bool,
    was_focused: bool,
    active_item_index: usize,
    preview_item_id: Option<EntityId>,
    last_focus_handle_by_item: FxHashMap<EntityId, WeakFocusHandle>,
    nav_history: NavHistory,
    toolbar: Entity<Toolbar>,
    pub(crate) workspace: WeakEntity<Workspace>,
    project: WeakEntity<Project>,
    pub drag_split_direction: Option<SplitDirection>,
    #[allow(clippy::type_complexity)]
    can_drop_predicate: Option<Arc<dyn Fn(&dyn Any, &mut Window, &mut App) -> bool>>,
    #[allow(clippy::type_complexity)]
    can_split_predicate: Option<Arc<dyn Fn(&mut Self, &dyn Any, &mut Window, &mut Context<Self>) -> bool>>,
    can_toggle_zoom: bool,
    #[allow(clippy::type_complexity)]
    render_tab_bar_buttons:
        Rc<dyn Fn(&mut Pane, &mut Window, &mut Context<Pane>) -> (Option<AnyElement>, Option<AnyElement>)>,
    #[allow(clippy::type_complexity)]
    render_tab_bar: Rc<dyn Fn(&mut Pane, &mut Window, &mut Context<Pane>) -> AnyElement>,
    _subscriptions: Vec<Subscription>,
    tab_bar_scroll_handle: ScrollHandle,
    /// This is set to true if a user scroll has occurred more recently than a system scroll
    /// We want to suppress certain system scrolls when the user has intentionally scrolled
    suppress_scroll: bool,
    double_click_dispatch_action: Box<dyn Action>,
    save_modals_spawned: FxHashSet<EntityId>,
    close_pane_if_empty: bool,
    empty_pane_hints: EmptyPaneHints,
    /// Every tab is read-only, so the tab menu leaves out entries about
    /// saving or editing.
    read_only_tabs: bool,
    pinned_tab_count: usize,
    zoom_out_on_close: bool,
    /// If a certain project item wants to get recreated with specific data, it can persist its data before the recreation here.
    pub project_item_restoration_data: FxHashMap<ProjectItemKind, Box<dyn Any + Send>>,

    pub in_center_group: bool,
}

pub struct ActivationHistoryEntry {
    pub entity_id: EntityId,
    pub timestamp: usize,
}

#[derive(Clone)]
pub struct ItemNavHistory {
    history: NavHistory,
    item: Arc<dyn WeakItemHandle>,
}

#[derive(Clone)]
pub struct NavHistory(Arc<Mutex<NavHistoryState>>);

#[derive(Clone)]
struct NavHistoryState {
    mode: NavigationMode,
    backward_stack: VecDeque<NavigationEntry>,
    forward_stack: VecDeque<NavigationEntry>,
    closed_stack: VecDeque<NavigationEntry>,
    tag_stack: VecDeque<TagStackEntry>,
    tag_stack_pos: usize,
    paths_by_item: FxHashMap<EntityId, (ProjectPath, Option<PathBuf>)>,
    workspace: WeakEntity<Workspace>,
    next_timestamp: Arc<AtomicUsize>,
    /// The preview tab of every pane sharing this history.
    preview_item_ids: FxHashSet<EntityId>,
}

#[derive(Debug, Default, Copy, Clone)]
pub enum NavigationMode {
    #[default]
    Normal,
    GoingBack,
    GoingForward,
    ClosingItem,
    ReopeningClosedItem,
    Disabled,
}

#[derive(Debug, Default, Copy, Clone)]
pub enum TagNavigationMode {
    #[default]
    Older,
    Newer,
}

#[derive(Clone)]
pub struct NavigationEntry {
    pub item: Arc<dyn WeakItemHandle + Send + Sync>,
    pub data: Option<Arc<dyn Any + Send + Sync>>,
    pub timestamp: usize,
    pub is_preview: bool,
    /// Row position for Neovim-style deduplication. When set, entries with the
    /// same item and row are considered duplicates and deduplicated.
    pub row: Option<u32>,
}

#[derive(Clone)]
pub struct TagStackEntry {
    pub origin: NavigationEntry,
    pub target: NavigationEntry,
}

#[derive(Clone)]
pub struct DraggedTab {
    pub pane: Entity<Pane>,
    pub item: Box<dyn ItemHandle>,
    pub ix: usize,
    pub detail: usize,
    pub is_active: bool,
}

impl EventEmitter<Event> for Pane {}

pub enum Side {
    Left,
    Right,
}

#[derive(Copy, Clone)]
enum PinOperation {
    Pin,
    Unpin,
}

impl Pane {
    #[allow(clippy::type_complexity)]
    pub fn new(
        workspace: WeakEntity<Workspace>,
        project: Entity<Project>,
        next_timestamp: Arc<AtomicUsize>,
        can_drop_predicate: Option<Arc<dyn Fn(&dyn Any, &mut Window, &mut App) -> bool + 'static>>,
        double_click_dispatch_action: Box<dyn Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();

        let toolbar = cx.new(|_| Toolbar::new());
        let subscriptions = vec![
            cx.observe(&toolbar, |_, _, cx| cx.notify()),
            cx.on_focus(&focus_handle, window, Pane::focus_in),
            cx.on_focus_in(&focus_handle, window, Pane::focus_in),
            cx.on_focus_out(&focus_handle, window, Pane::focus_out),
        ];

        Self {
            alternate_file_items: (None, None),
            focus_handle,
            items: Vec::new(),
            activation_history: Vec::new(),
            next_activation_timestamp: next_timestamp.clone(),
            was_focused: false,
            zoomed: false,
            active_item_index: 0,
            preview_item_id: None,
            last_focus_handle_by_item: FxHashMap::default(),
            nav_history: NavHistory::new(workspace.clone(), next_timestamp),
            toolbar,
            tab_bar_scroll_handle: ScrollHandle::new(),
            suppress_scroll: false,
            drag_split_direction: None,
            workspace,
            project: project.downgrade(),
            can_drop_predicate,
            can_split_predicate: None,
            can_toggle_zoom: true,
            render_tab_bar_buttons: Rc::new(default_render_tab_bar_buttons),
            render_tab_bar: Rc::new(Self::render_tab_bar),
            _subscriptions: subscriptions,
            double_click_dispatch_action,
            save_modals_spawned: FxHashSet::default(),
            close_pane_if_empty: true,
            empty_pane_hints: EmptyPaneHints::Files,
            read_only_tabs: false,
            pinned_tab_count: 0,
            zoom_out_on_close: true,
            project_item_restoration_data: FxHashMap::default(),
            in_center_group: false,
        }
    }

    fn alternate_file(&mut self, _: &AlternateFile, window: &mut Window, cx: &mut Context<Pane>) {
        let (_, alternative) = &self.alternate_file_items;
        if let Some(alternative) = alternative {
            let existing = self.items().find_position(|item| item.item_id() == alternative.id());
            if let Some((ix, _)) = existing {
                self.activate_item(ix, true, true, window, cx);
            } else if let Some(upgraded) = alternative.upgrade() {
                self.add_item(upgraded, true, true, None, window, cx);
            }
        }
    }

    pub fn track_alternate_file_items(&mut self) {
        if let Some(item) = self.active_item().map(|item| item.downgrade_item()) {
            let (current, _) = &self.alternate_file_items;
            match current {
                Some(current) => {
                    if current.id() != item.id() {
                        self.alternate_file_items = (Some(item), self.alternate_file_items.0.take());
                    }
                }
                None => {
                    self.alternate_file_items = (Some(item), None);
                }
            }
        }
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        // We not only check whether our focus handle contains focus, but also
        // whether the active item might have focus, because we might have just activated an item
        // that hasn't rendered yet.
        // Before the next render, we might transfer focus
        // to the item, and `focus_handle.contains_focus` returns false because the `active_item`
        // is not hooked up to us in the dispatch tree.
        self.focus_handle.contains_focused(window, cx)
            || self.active_item().is_some_and(|item| item.item_focus_handle(cx).contains_focused(window, cx))
    }

    fn focus_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.was_focused {
            self.was_focused = true;
            self.update_history(self.active_item_index);
            if !self.suppress_scroll && self.items.get(self.active_item_index).is_some() {
                self.update_active_tab(self.active_item_index);
            }
            cx.emit(Event::Focus);
            cx.notify();
        }

        if let Some(active_item) = self.active_item() {
            if self.focus_handle.is_focused(window) {
                // Schedule a redraw next frame, so that the focus changes below take effect
                cx.on_next_frame(window, |_, _, cx| {
                    cx.notify();
                });

                // Pane was focused directly. We need to either focus a view inside the active item,
                // or focus the active item itself
                if let Some(weak_last_focus_handle) = self.last_focus_handle_by_item.get(&active_item.item_id())
                    && let Some(focus_handle) = weak_last_focus_handle.upgrade()
                {
                    focus_handle.focus(window, cx);
                    return;
                }

                active_item.item_focus_handle(cx).focus(window, cx);
            } else if let Some(focused) = window.focused(cx) {
                self.last_focus_handle_by_item.insert(active_item.item_id(), focused.downgrade());
            }
        }
    }

    fn focus_out(&mut self, _event: FocusOutEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.was_focused = false;
        cx.notify();
    }

    pub const fn active_item_index(&self) -> usize {
        self.active_item_index
    }

    pub const fn is_active_item_pinned(&self) -> bool {
        self.is_tab_pinned(self.active_item_index)
    }

    pub fn activation_history(&self) -> &[ActivationHistoryEntry] {
        &self.activation_history
    }

    #[allow(clippy::type_complexity)]
    pub fn set_can_split(
        &mut self,
        can_split_predicate: Option<
            Arc<dyn Fn(&mut Self, &dyn Any, &mut Window, &mut Context<Self>) -> bool + 'static>,
        >,
    ) {
        self.can_split_predicate = can_split_predicate;
    }

    pub fn set_can_navigate(&mut self, can_navigate: bool, cx: &mut Context<Self>) {
        self.toolbar.update(cx, |toolbar, cx| {
            toolbar.set_can_navigate(can_navigate, cx);
        });
        cx.notify();
    }

    pub fn set_render_tab_bar_buttons<F>(&mut self, cx: &mut Context<Self>, render: F)
    where
        F: 'static + Fn(&mut Pane, &mut Window, &mut Context<Pane>) -> (Option<AnyElement>, Option<AnyElement>),
    {
        self.render_tab_bar_buttons = Rc::new(render);
        cx.notify();
    }

    pub fn nav_history_for_item<T: Item>(&self, item: &Entity<T>) -> ItemNavHistory {
        ItemNavHistory { history: self.nav_history.clone(), item: Arc::new(item.downgrade()) }
    }

    pub const fn nav_history(&self) -> &NavHistory {
        &self.nav_history
    }

    pub const fn nav_history_mut(&mut self) -> &mut NavHistory {
        &mut self.nav_history
    }

    /// Makes the pane record into `history`, shared with the workspace's other content panes.
    pub fn set_nav_history(&mut self, history: NavHistory) {
        self.nav_history = history;
    }

    pub fn disable_history(&mut self) {
        self.nav_history.disable();
    }

    pub fn enable_history(&mut self) {
        self.nav_history.enable();
    }

    pub fn go_to_older_tag(&mut self, _: &GoToOlderTag, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(workspace) = self.workspace.upgrade() {
            window.defer(cx, move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.navigate_tag_history(TagNavigationMode::Older, window, cx).detach_and_log_err(cx)
                })
            })
        }
    }

    pub fn go_to_newer_tag(&mut self, _: &GoToNewerTag, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(workspace) = self.workspace.upgrade() {
            window.defer(cx, move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.navigate_tag_history(TagNavigationMode::Newer, window, cx).detach_and_log_err(cx)
                })
            })
        }
    }

    pub const fn preview_item_id(&self) -> Option<EntityId> {
        self.preview_item_id
    }

    pub fn preview_item(&self) -> Option<Box<dyn ItemHandle>> {
        self.preview_item_id.and_then(|id| self.items.iter().find(|item| item.item_id() == id)).cloned()
    }

    pub fn preview_item_idx(&self) -> Option<usize> {
        if let Some(preview_item_id) = self.preview_item_id {
            self.items.iter().position(|item| item.item_id() == preview_item_id)
        } else {
            None
        }
    }

    pub fn is_active_preview_item(&self, item_id: EntityId) -> bool {
        self.preview_item_id == Some(item_id)
    }

    /// Promotes the item with the given ID to not be a preview item.
    /// This does nothing if it wasn't already a preview item.
    pub fn unpreview_item_if_preview(&mut self, item_id: EntityId) {
        if self.is_active_preview_item(item_id) {
            self.nav_history.set_preview_item(self.preview_item_id.take(), None);
        }
    }

    /// Marks the item with the given ID as the preview item.
    ///
    /// The old preview item (if there was one) is closed and its index is returned.
    pub fn replace_preview_item_id(
        &mut self,
        item_id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let idx = self.close_current_preview_item(window, cx);
        self.set_preview_item_id(Some(item_id));
        idx
    }

    /// Marks the item with the given ID as the preview item.
    ///
    /// This is a low-level method. Prefer `unpreview_item_if_preview()` or `set_new_preview_item()`.
    pub(crate) fn set_preview_item_id(&mut self, item_id: Option<EntityId>) {
        let old_item_id = mem::replace(&mut self.preview_item_id, item_id);
        self.nav_history.set_preview_item(old_item_id, item_id);
    }

    pub const fn set_read_only_tabs(&mut self, read_only_tabs: bool) {
        self.read_only_tabs = read_only_tabs;
    }

    /// Should only be used when deserializing a pane.
    pub const fn set_pinned_count(&mut self, count: usize) {
        self.pinned_tab_count = count;
    }

    pub const fn pinned_count(&self) -> usize {
        self.pinned_tab_count
    }

    pub fn handle_item_edit(&mut self, item_id: EntityId, cx: &App) {
        if let Some(preview_item) = self.preview_item()
            && preview_item.item_id() == item_id
            && !preview_item.preserve_preview(cx)
        {
            self.unpreview_item_if_preview(item_id);
        }
    }

    pub(crate) fn open_item(
        &mut self,
        project_entry_id: Option<ProjectEntryId>,
        project_path: ProjectPath,
        focus_item: bool,
        allow_preview: bool,
        activate: bool,
        suggested_position: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
        build_item: WorkspaceItemBuilder,
    ) -> Box<dyn ItemHandle> {
        let mut existing_item = None;
        if let Some(project_entry_id) = project_entry_id {
            for (index, item) in self.items.iter().enumerate() {
                if item.buffer_kind(cx) == ItemBufferKind::Singleton
                    && item.project_entry_ids(cx).as_slice() == [project_entry_id]
                {
                    let item = item.boxed_clone();
                    existing_item = Some((index, item));
                    break;
                }
            }
        } else {
            for (index, item) in self.items.iter().enumerate() {
                if item.buffer_kind(cx) == ItemBufferKind::Singleton
                    && item.project_path(cx).as_ref() == Some(&project_path)
                {
                    let item = item.boxed_clone();
                    existing_item = Some((index, item));
                    break;
                }
            }
        }

        let preview_was_active = self.preview_item_idx() == Some(self.active_item_index);

        let set_up_existing_item = |index: usize, pane: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if !allow_preview && let Some(item) = pane.items.get(index) {
                pane.unpreview_item_if_preview(item.item_id());
            }
            if activate {
                pane.activate_item(index, focus_item, focus_item, window, cx);
            }
        };
        let set_up_new_item = |new_item: Box<dyn ItemHandle>,
                               destination_index: Option<usize>,
                               pane: &mut Self,
                               window: &mut Window,
                               cx: &mut Context<Self>| {
            let new_item_id = new_item.item_id();

            if allow_preview && preview_was_active {
                pane.set_preview_item_id(Some(new_item_id));
            }

            pane.add_item_inner(new_item, true, focus_item, activate, destination_index, window, cx);

            if allow_preview && !preview_was_active {
                pane.set_preview_item_id(Some(new_item_id));
            }
        };

        if let Some((index, existing_item)) = existing_item {
            set_up_existing_item(index, self, window, cx);
            existing_item
        } else {
            // If the item is being opened as preview and we have an existing preview tab,
            // open the new item in the position of the existing preview tab.
            let destination_index =
                if allow_preview { self.close_current_preview_item(window, cx) } else { suggested_position };

            let new_item = build_item(self, window, cx);
            // A special case that won't ever get a `project_entry_id` but has to be deduplicated nonetheless.
            if let Some(invalid_buffer_view) = new_item.downcast::<InvalidItemView>() {
                let mut already_open_view = None;
                let mut views_to_close = FxHashSet::default();
                for existing_error_view in self
                    .items_of_type::<InvalidItemView>()
                    .filter(|item| item.read(cx).abs_path == invalid_buffer_view.read(cx).abs_path)
                {
                    if already_open_view.is_none()
                        && existing_error_view.read(cx).error == invalid_buffer_view.read(cx).error
                    {
                        already_open_view = Some(existing_error_view);
                    } else {
                        views_to_close.insert(existing_error_view.item_id());
                    }
                }

                let resulting_item = match already_open_view {
                    Some(already_open_view) => {
                        if let Some(index) = self.index_for_item_id(already_open_view.item_id()) {
                            set_up_existing_item(index, self, window, cx);
                        }
                        Box::new(already_open_view) as Box<_>
                    }
                    None => {
                        set_up_new_item(new_item.clone(), destination_index, self, window, cx);
                        new_item
                    }
                };

                self.close_items(window, cx, SaveIntent::Skip, &|existing_item| {
                    views_to_close.contains(&existing_item)
                })
                .detach();

                resulting_item
            } else {
                set_up_new_item(new_item.clone(), destination_index, self, window, cx);
                new_item
            }
        }
    }

    pub fn close_current_preview_item(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let item_idx = self.preview_item_idx()?;
        let id = self.preview_item_id()?;
        self.preview_item_id = None;

        let prev_active_item_index = self.active_item_index;
        self.remove_item(id, false, false, window, cx);
        self.active_item_index = prev_active_item_index;
        if item_idx < prev_active_item_index {
            self.active_item_index -= 1;
        }
        self.nav_history.set_preview_item(Some(id), None);

        if item_idx < self.items.len() { Some(item_idx) } else { None }
    }

    pub fn add_item_inner(
        &mut self,
        item: Box<dyn ItemHandle>,
        activate_pane: bool,
        focus_item: bool,
        activate: bool,
        destination_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut replaces_existing_item_in_pane = false;

        if item.buffer_kind(cx) == ItemBufferKind::Singleton
            && let Some(&entry_id) = item.project_entry_ids(cx).first()
        {
            let Some(project) = self.project.upgrade() else {
                return;
            };

            let project = project.read(cx);
            if let Some(project_path) = project.path_for_entry(entry_id, cx) {
                let abs_path = project.absolute_path(&project_path, cx);
                self.nav_history.0.lock().paths_by_item.insert(item.item_id(), (project_path, abs_path));
            }
        }
        // If no destination index is specified, add or move the item after the
        // active item (or at the start of tab bar, if the active item is pinned)
        let mut insertion_index = {
            cmp::min(
                if let Some(destination_index) = destination_index {
                    destination_index
                } else {
                    cmp::max(self.active_item_index + 1, self.pinned_count())
                },
                self.items.len(),
            )
        };

        // Does the item already exist?
        let project_entry_id = if item.buffer_kind(cx) == ItemBufferKind::Singleton {
            item.project_entry_ids(cx).first().copied()
        } else {
            None
        };

        let existing_item_index = self.items.iter().position(|existing_item| {
            if existing_item.item_id() == item.item_id() {
                true
            } else if existing_item.buffer_kind(cx) == ItemBufferKind::Singleton {
                existing_item
                    .project_entry_ids(cx)
                    .first()
                    .is_some_and(|existing_entry_id| Some(existing_entry_id) == project_entry_id.as_ref())
            } else {
                false
            }
        });
        if let Some(existing_item_index) = existing_item_index {
            // If the item already exists, move it to the desired destination and activate it

            if existing_item_index != insertion_index {
                let existing_item_is_active = existing_item_index == self.active_item_index;

                // If the caller didn't specify a destination and the added item is already
                // the active one, don't move it
                if existing_item_is_active && destination_index.is_none() {
                    insertion_index = existing_item_index;
                } else {
                    let removed_item = self.items.remove(existing_item_index);
                    if existing_item_index < self.active_item_index {
                        self.active_item_index -= 1;
                    }
                    insertion_index = insertion_index.min(self.items.len());

                    self.items.insert(insertion_index, item.clone());

                    if existing_item_is_active {
                        self.active_item_index = insertion_index;
                    } else if insertion_index <= self.active_item_index {
                        self.active_item_index += 1;
                    }

                    if removed_item.item_id() != item.item_id() {
                        replaces_existing_item_in_pane = true;
                    }
                }

                cx.notify();
            }

            if activate {
                self.activate_item(insertion_index, activate_pane, focus_item, window, cx);
            }
        } else {
            self.items.insert(insertion_index, item.clone());
            cx.notify();

            if activate {
                if insertion_index <= self.active_item_index && self.preview_item_idx() != Some(self.active_item_index)
                {
                    self.active_item_index += 1;
                }

                self.activate_item(insertion_index, activate_pane, focus_item, window, cx);
            }
        }

        // Only new or replacing items count as added: listeners such as markdown auto preview would otherwise treat
        // reordering a tab as a fresh open.
        if existing_item_index.is_none() || replaces_existing_item_in_pane {
            cx.emit(Event::AddItem { item });
        }
    }

    pub fn add_item(
        &mut self,
        item: Box<dyn ItemHandle>,
        activate_pane: bool,
        focus_item: bool,
        destination_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_item_inner(item, activate_pane, focus_item, true, destination_index, window, cx)
    }

    pub fn items_len(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self) -> impl DoubleEndedIterator<Item = &Box<dyn ItemHandle>> {
        self.items.iter()
    }

    pub fn items_of_type<T: Render>(&self) -> impl '_ + Iterator<Item = Entity<T>> {
        self.items.iter().filter_map(|item| item.to_any_view().downcast().ok())
    }

    pub fn active_item(&self) -> Option<Box<dyn ItemHandle>> {
        self.items.get(self.active_item_index).cloned()
    }

    fn active_item_id(&self) -> EntityId {
        self.items[self.active_item_index].item_id()
    }

    pub fn pixel_position_of_cursor(&self, cx: &App) -> Option<Point<Pixels>> {
        self.items.get(self.active_item_index)?.pixel_position_of_cursor(cx)
    }

    pub fn item_for_entry(&self, entry_id: ProjectEntryId, cx: &App) -> Option<Box<dyn ItemHandle>> {
        self.items.iter().find_map(|item| {
            if item.buffer_kind(cx) == ItemBufferKind::Singleton
                && (item.project_entry_ids(cx).as_slice() == [entry_id])
            {
                Some(item.boxed_clone())
            } else {
                None
            }
        })
    }

    pub fn item_for_path(&self, project_path: ProjectPath, cx: &App) -> Option<Box<dyn ItemHandle>> {
        self.items.iter().find_map(move |item| {
            if item.buffer_kind(cx) == ItemBufferKind::Singleton
                && (item.project_path(cx).as_slice() == [project_path.clone()])
            {
                Some(item.boxed_clone())
            } else {
                None
            }
        })
    }

    pub fn index_for_item(&self, item: &dyn ItemHandle) -> Option<usize> {
        self.index_for_item_id(item.item_id())
    }

    fn index_for_item_id(&self, item_id: EntityId) -> Option<usize> {
        self.items.iter().position(|i| i.item_id() == item_id)
    }

    pub fn item_for_index(&self, ix: usize) -> Option<&dyn ItemHandle> {
        self.items.get(ix).map(|i| i.as_ref())
    }

    pub fn toggle_zoom(&mut self, _: &ToggleZoom, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_toggle_zoom {
            cx.propagate();
        } else if self.zoomed {
            cx.emit(Event::ZoomOut);
        } else if !self.items.is_empty() {
            if !self.focus_handle.contains_focused(window, cx) {
                cx.focus_self(window);
            }
            cx.emit(Event::ZoomIn);
        }
    }

    pub fn zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_toggle_zoom {
            cx.propagate();
        } else if !self.zoomed && !self.items.is_empty() {
            if !self.focus_handle.contains_focused(window, cx) {
                cx.focus_self(window);
            }
            cx.emit(Event::ZoomIn);
        }
    }

    pub fn zoom_out(&mut self, _: &ZoomOut, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_toggle_zoom {
            cx.propagate();
        } else if self.zoomed {
            cx.emit(Event::ZoomOut);
        }
    }

    pub fn activate_item(
        &mut self,
        index: usize,
        activate_pane: bool,
        focus_item: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use NavigationMode::GoingBack;
        use NavigationMode::GoingForward;
        if index < self.items.len() {
            let prev_active_item_ix = mem::replace(&mut self.active_item_index, index);
            if (prev_active_item_ix != self.active_item_index
                || matches!(self.nav_history.mode(), GoingBack | GoingForward))
                && let Some(prev_item) = self.items.get(prev_active_item_ix)
            {
                prev_item.deactivated(window, cx);
            }
            self.update_history(index);
            self.update_toolbar(window, cx);
            self.update_status_bar(window, cx);

            if focus_item {
                self.focus_active_item(window, cx);
            }

            cx.emit(Event::ActivateItem { local: activate_pane, focus_changed: focus_item });

            self.update_active_tab(index);
            cx.notify();
        }
    }

    fn update_active_tab(&mut self, index: usize) {
        if !self.is_tab_pinned(index) {
            self.suppress_scroll = false;
            self.tab_bar_scroll_handle.scroll_to_item(index - self.pinned_tab_count);
        }
    }

    fn update_history(&mut self, index: usize) {
        if let Some(newly_active_item) = self.items.get(index) {
            self.activation_history.retain(|entry| entry.entity_id != newly_active_item.item_id());
            self.activation_history.push(ActivationHistoryEntry {
                entity_id: newly_active_item.item_id(),
                timestamp: self.next_activation_timestamp.fetch_add(1, Ordering::SeqCst),
            });
        }
    }

    pub fn activate_previous_item(
        &mut self,
        action: &ActivatePreviousItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut index = self.active_item_index;
        if index > 0 {
            index -= 1;
        } else if action.wrap_around && !self.items.is_empty() {
            index = self.items.len() - 1;
        }
        self.activate_item(index, true, true, window, cx);
    }

    pub fn activate_next_item(&mut self, action: &ActivateNextItem, window: &mut Window, cx: &mut Context<Self>) {
        let mut index = self.active_item_index;
        if index + 1 < self.items.len() {
            index += 1;
        } else if action.wrap_around {
            index = 0;
        }
        self.activate_item(index, true, true, window, cx);
    }

    pub fn swap_item_left(&mut self, _: &SwapItemLeft, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active_item_index;
        if index == 0 {
            return;
        }

        self.items.swap(index, index - 1);
        self.activate_item(index - 1, true, true, window, cx);
    }

    pub fn swap_item_right(&mut self, _: &SwapItemRight, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active_item_index;
        if index + 1 >= self.items.len() {
            return;
        }

        self.items.swap(index, index + 1);
        self.activate_item(index + 1, true, true, window, cx);
    }

    pub fn activate_last_item(&mut self, _: &ActivateLastItem, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.items.len().saturating_sub(1);
        self.activate_item(index, true, true, window, cx);
    }

    pub fn close_active_item(
        &mut self,
        action: &CloseActiveItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        if self.items.is_empty() {
            window.dispatch_action(Box::new(CloseWindow), cx);

            return Task::ready(Ok(()));
        }
        if self.is_tab_pinned(self.active_item_index) && !action.close_pinned {
            // Activate any non-pinned tab in same pane
            let non_pinned_tab_index =
                self.items().enumerate().find(|(index, _item)| !self.is_tab_pinned(*index)).map(|(index, _item)| index);
            if let Some(index) = non_pinned_tab_index {
                self.activate_item(index, false, false, window, cx);
                return Task::ready(Ok(()));
            }

            // Activate any non-pinned tab in different pane
            let current_pane = cx.entity();
            cx.defer_in(window, move |this, window, cx| {
                this.workspace
                    .update(cx, |workspace, cx| {
                        let panes = workspace.center.panes();
                        let pane_with_unpinned_tab = panes.iter().find(|pane| {
                            if **pane == &current_pane {
                                return false;
                            }
                            pane.read(cx).has_unpinned_tabs()
                        });
                        if let Some(pane) = pane_with_unpinned_tab {
                            pane.update(cx, |pane, cx| pane.activate_unpinned_tab(window, cx));
                        }
                    })
                    .ok();
            });

            return Task::ready(Ok(()));
        };

        let active_item_id = self.active_item_id();

        self.close_item_by_id(active_item_id, action.save_intent.unwrap_or(SaveIntent::Close), window, cx)
    }

    pub fn close_item_by_id(
        &mut self,
        item_id_to_close: EntityId,
        save_intent: SaveIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.close_items(window, cx, save_intent, &move |view_id| view_id == item_id_to_close)
    }

    pub fn close_items_for_project_path(
        &mut self,
        project_path: &ProjectPath,
        save_intent: SaveIntent,
        close_pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        let pinned_item_ids = self.pinned_item_ids();
        let matching_item_ids: Vec<_> = self
            .items()
            .filter(|item| item.project_path(cx).as_ref() == Some(project_path))
            .map(|item| item.item_id())
            .collect();
        self.close_items(window, cx, save_intent, &move |item_id| {
            matching_item_ids.contains(&item_id) && (close_pinned || !pinned_item_ids.contains(&item_id))
        })
    }

    pub fn close_other_items(
        &mut self,
        action: &CloseOtherItems,
        target_item_id: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        if self.items.is_empty() {
            return Task::ready(Ok(()));
        }

        let active_item_id = match target_item_id {
            Some(result) => result,
            None => self.active_item_id(),
        };

        self.unpreview_item_if_preview(active_item_id);

        let pinned_item_ids = self.pinned_item_ids();

        self.close_items(window, cx, action.save_intent.unwrap_or(SaveIntent::Close), &move |item_id| {
            item_id != active_item_id && (action.close_pinned || !pinned_item_ids.contains(&item_id))
        })
    }

    pub fn close_multibuffer_items(
        &mut self,
        action: &CloseMultibufferItems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        if self.items.is_empty() {
            return Task::ready(Ok(()));
        }

        let pinned_item_ids = self.pinned_item_ids();
        let multibuffer_items = self.multibuffer_item_ids(cx);

        self.close_items(window, cx, action.save_intent.unwrap_or(SaveIntent::Close), &move |item_id| {
            (action.close_pinned || !pinned_item_ids.contains(&item_id)) && multibuffer_items.contains(&item_id)
        })
    }

    pub fn close_items_to_the_left_by_id(
        &mut self,
        item_id: Option<EntityId>,
        action: &CloseItemsToTheLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.close_items_to_the_side_by_id(item_id, Side::Left, action.close_pinned, window, cx)
    }

    pub fn close_items_to_the_right_by_id(
        &mut self,
        item_id: Option<EntityId>,
        action: &CloseItemsToTheRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.close_items_to_the_side_by_id(item_id, Side::Right, action.close_pinned, window, cx)
    }

    pub fn close_items_to_the_side_by_id(
        &mut self,
        item_id: Option<EntityId>,
        side: Side,
        close_pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        if self.items.is_empty() {
            return Task::ready(Ok(()));
        }

        let item_id = item_id.unwrap_or_else(|| self.active_item_id());
        let to_the_side_item_ids = self.to_the_side_item_ids(item_id, side);
        let pinned_item_ids = self.pinned_item_ids();

        self.close_items(window, cx, SaveIntent::Close, &move |item_id| {
            to_the_side_item_ids.contains(&item_id) && (close_pinned || !pinned_item_ids.contains(&item_id))
        })
    }

    pub fn close_all_items(
        &mut self,
        action: &CloseAllItems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        if self.items.is_empty() {
            return Task::ready(Ok(()));
        }

        let pinned_item_ids = self.pinned_item_ids();

        self.close_items(window, cx, action.save_intent.unwrap_or(SaveIntent::Close), &|item_id| {
            action.close_pinned || !pinned_item_ids.contains(&item_id)
        })
    }

    // Usually when you close an item that has unsaved changes, we prompt you to
    // save it. That said, if you still have the buffer open in a different pane
    // we can close this one without fear of losing data.
    pub fn skip_save_on_close(item: &dyn ItemHandle, workspace: &Workspace, cx: &App) -> bool {
        let mut dirty_project_item_ids = Vec::new();
        item.for_each_project_item(cx, &mut |project_item_id, project_item| {
            if project_item.is_dirty() {
                dirty_project_item_ids.push(project_item_id);
            }
        });
        if dirty_project_item_ids.is_empty() {
            return !(item.buffer_kind(cx) == ItemBufferKind::Singleton && item.is_dirty(cx));
        }

        for open_item in workspace.items(cx) {
            if open_item.item_id() == item.item_id() {
                continue;
            }
            if open_item.buffer_kind(cx) != ItemBufferKind::Singleton {
                continue;
            }
            let other_project_item_ids = open_item.project_item_model_ids(cx);
            dirty_project_item_ids.retain(|id| !other_project_item_ids.contains(id));
        }
        dirty_project_item_ids.is_empty()
    }

    pub(super) fn file_names_for_prompt(items: &mut dyn Iterator<Item = &Box<dyn ItemHandle>>, cx: &App) -> String {
        let mut file_names = BTreeSet::default();
        for item in items {
            item.for_each_project_item(cx, &mut |_, project_item| {
                if !project_item.is_dirty() {
                    return;
                }
                let filename =
                    project_item.project_path(cx).and_then(|path| path.path.file_name().map(ToOwned::to_owned));
                file_names.insert(filename.unwrap_or("untitled".to_string()));
            });
        }
        if file_names.len() > 6 {
            format!("{}\n.. and {} more", file_names.iter().take(5).join("\n"), file_names.len() - 5)
        } else {
            file_names.into_iter().join("\n")
        }
    }

    pub fn close_items(
        &self,
        window: &mut Window,
        cx: &mut Context<Pane>,
        mut save_intent: SaveIntent,
        should_close: &dyn Fn(EntityId) -> bool,
    ) -> Task<Result<()>> {
        // Find the items to close.
        let mut items_to_close = Vec::new();
        for item in &self.items {
            if should_close(item.item_id()) && !item.is_permanent(cx) {
                items_to_close.push(item.boxed_clone());
            }
        }

        let active_item_id = self.active_item().map(|item| item.item_id());

        items_to_close.sort_by_key(|item| {
            let path = item.project_path(cx);
            // Put the currently active item at the end, because if the currently active item is not closed last
            // closing the currently active item will cause the focus to switch to another item
            // This will cause ed to expand the content of the currently active item
            //
            // Beyond that sort in order of project path, with untitled files and multibuffers coming last.
            (active_item_id == Some(item.item_id()), path.is_none(), path)
        });

        let workspace = self.workspace.clone();
        let Some(project) = self.project.upgrade() else {
            return Task::ready(Ok(()));
        };
        cx.spawn_in(window, async move |pane, cx| {
            let dirty_items = workspace.update(cx, |workspace, cx| {
                items_to_close
                    .iter()
                    .filter(|item| item.is_dirty(cx) && !Self::skip_save_on_close(item.as_ref(), workspace, cx))
                    .map(|item| item.boxed_clone())
                    .collect::<Vec<_>>()
            })?;

            if save_intent == SaveIntent::Close && dirty_items.len() > 1 {
                let answer = pane.update_in(cx, |_, window, cx| {
                    let detail = Self::file_names_for_prompt(&mut dirty_items.iter(), cx);
                    window.prompt(
                        PromptLevel::Warning,
                        "Do you want to save changes to the following files?",
                        Some(&detail),
                        &["Save all", "Discard all", "Cancel"],
                        cx,
                    )
                })?;
                match answer.await {
                    Ok(0) => save_intent = SaveIntent::SaveAll,
                    Ok(1) => save_intent = SaveIntent::Skip,
                    Ok(2) => return Ok(()),
                    _ => {}
                }
            }

            for item_to_close in items_to_close {
                let mut should_close = true;
                let mut should_save = true;
                if save_intent == SaveIntent::Close {
                    workspace.update(cx, |workspace, cx| {
                        if Self::skip_save_on_close(item_to_close.as_ref(), workspace, cx) {
                            should_save = false;
                        }
                    })?;
                }

                if should_save {
                    let Some(pane_handle) = pane.upgrade() else {
                        return Ok(());
                    };
                    match Self::save_item(project.clone(), pane_handle, &*item_to_close, save_intent, cx).await {
                        Ok(success) => {
                            if !success {
                                should_close = false;
                            }
                        }
                        Err(err) => {
                            let answer = pane.update_in(cx, |_, window, cx| {
                                let detail = Self::file_names_for_prompt(&mut [&item_to_close].into_iter(), cx);
                                window.prompt(
                                    PromptLevel::Warning,
                                    &format!("Unable to save file: {err}"),
                                    Some(&detail),
                                    &["Close Without Saving", "Cancel"],
                                    cx,
                                )
                            })?;
                            match answer.await {
                                Ok(0) => {}
                                Ok(1..) | Err(_) => should_close = false,
                            }
                        }
                    }
                }

                // Remove the item from the pane.
                if should_close {
                    pane.update_in(cx, |pane, window, cx| {
                        pane.remove_item(item_to_close.item_id(), false, pane.close_pane_if_empty, window, cx);
                    })
                    .ok();
                }
            }

            pane.update(cx, |_, cx| cx.notify()).ok();
            Ok(())
        })
    }

    pub fn take_active_item(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Box<dyn ItemHandle>> {
        let item = self.active_item()?;
        self.remove_item(item.item_id(), false, false, window, cx);
        Some(item)
    }

    pub fn remove_item(
        &mut self,
        item_id: EntityId,
        activate_pane: bool,
        close_pane_if_empty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item_index) = self.index_for_item_id(item_id) else {
            return;
        };
        self._remove_item(item_index, activate_pane, close_pane_if_empty, None, window, cx)
    }

    pub fn remove_item_and_focus_on_pane(
        &mut self,
        item_index: usize,
        activate_pane: bool,
        focus_on_pane_if_closed: Entity<Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._remove_item(item_index, activate_pane, true, Some(focus_on_pane_if_closed), window, cx)
    }

    fn _remove_item(
        &mut self,
        item_index: usize,
        activate_pane: bool,
        close_pane_if_empty: bool,
        focus_on_pane_if_closed: Option<Entity<Pane>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activation_history.retain(|entry| entry.entity_id != self.items[item_index].item_id());

        if self.is_tab_pinned(item_index) {
            self.pinned_tab_count -= 1;
        }
        if item_index == self.active_item_index {
            let index_to_activate =
                self.activation_history
                    .pop()
                    .and_then(|last_activated_item| {
                        self.items.iter().enumerate().find_map(|(index, item)| {
                            (item.item_id() == last_activated_item.entity_id).then_some(index)
                        })
                    })
                    // No valid activation history entry, so activate the item to the left.
                    .unwrap_or_else(|| item_index.min(self.items.len()).saturating_sub(1));

            let should_activate = activate_pane || self.has_focus(window, cx);
            if self.items.len() == 1 && should_activate {
                self.focus_handle.focus(window, cx);
            } else {
                self.activate_item(index_to_activate, should_activate, should_activate, window, cx);
            }
        }

        let item = self.items.remove(item_index);

        cx.emit(Event::RemovedItem { item: item.clone() });
        if self.items.is_empty() {
            item.deactivated(window, cx);
            if close_pane_if_empty {
                self.update_toolbar(window, cx);
                cx.emit(Event::Remove { focus_on_pane: focus_on_pane_if_closed });
            }
        }

        if item_index < self.active_item_index {
            self.active_item_index -= 1;
        }

        let mode = self.nav_history.mode();
        self.nav_history.set_mode(NavigationMode::ClosingItem);
        item.deactivated(window, cx);
        item.on_removed(cx);
        self.nav_history.set_mode(mode);
        self.unpreview_item_if_preview(item.item_id());

        if let Some(path) = item.project_path(cx) {
            let abs_path =
                self.nav_history.0.lock().paths_by_item.get(&item.item_id()).and_then(|(_, abs_path)| abs_path.clone());

            self.nav_history.0.lock().paths_by_item.insert(item.item_id(), (path, abs_path));
        } else {
            self.nav_history.0.lock().paths_by_item.remove(&item.item_id());
        }

        if self.zoom_out_on_close && self.items.is_empty() && close_pane_if_empty && self.zoomed {
            cx.emit(Event::ZoomOut);
        }

        cx.notify();
    }

    pub async fn save_item(
        project: Entity<Project>,
        pane: Entity<Pane>,
        item: &dyn ItemHandle,
        save_intent: SaveIntent,
        cx: &mut AsyncWindowContext,
    ) -> Result<bool> {
        const CONFLICT_MESSAGE: &str =
            "This file has changed on disk since you started editing it. Do you want to overwrite it?";

        const DELETED_MESSAGE: &str =
            "This file has been deleted on disk since you started editing it. Do you want to recreate it?";
        if save_intent == SaveIntent::Skip {
            let is_saveable_singleton =
                cx.update(|_window, cx| item.can_save(cx) && item.buffer_kind(cx) == ItemBufferKind::Singleton)?;
            if is_saveable_singleton {
                pane.update_in(cx, |_, window, cx| item.reload(project, window, cx))?.await.log_err();
            }
            return Ok(true);
        };
        let Some(item_ix) = pane.read_with(cx, |pane, _| pane.index_for_item(item)) else {
            return Ok(true);
        };

        if (save_intent == SaveIntent::Save
            || save_intent == SaveIntent::FormatAndSave
            || save_intent == SaveIntent::SaveWithoutFormat)
            && cx.update(|_window, cx| !item.capability(cx).editable())?
        {
            return Ok(true);
        }

        let (mut has_conflict, mut is_dirty, mut can_save, can_save_as, is_singleton, has_deleted_file) =
            cx.update(|_window, cx| {
                (
                    item.has_conflict(cx),
                    item.is_dirty(cx),
                    item.can_save(cx),
                    item.can_save_as(cx),
                    item.buffer_kind(cx) == ItemBufferKind::Singleton,
                    item.has_deleted_file(cx),
                )
            })?;

        // when saving a single buffer, we ignore whether or not it's dirty.
        if save_intent == SaveIntent::Save
            || save_intent == SaveIntent::FormatAndSave
            || save_intent == SaveIntent::SaveWithoutFormat
        {
            is_dirty = true;
        }

        if save_intent == SaveIntent::SaveAs {
            is_dirty = true;
            has_conflict = false;
            can_save = false;
        }

        if save_intent == SaveIntent::Overwrite {
            has_conflict = false;
        }

        let should_format = save_intent != SaveIntent::SaveWithoutFormat;
        let force_format = save_intent == SaveIntent::FormatAndSave;

        if has_conflict && can_save {
            if has_deleted_file && is_singleton {
                let answer = pane.update_in(cx, |pane, window, cx| {
                    pane.activate_item(item_ix, true, true, window, cx);
                    window.prompt(PromptLevel::Warning, DELETED_MESSAGE, None, &["Save", "Close", "Cancel"], cx)
                })?;
                match answer.await {
                    Ok(0) => {
                        pane.update_in(cx, |_, window, cx| {
                            item.save(
                                SaveOptions { format: should_format, force_format, autosave: false },
                                project,
                                window,
                                cx,
                            )
                        })?
                        .await?
                    }
                    Ok(1) => {
                        pane.update_in(cx, |pane, window, cx| {
                            pane.remove_item(item.item_id(), false, true, window, cx)
                        })?;
                    }
                    _ => return Ok(false),
                }
                return Ok(true);
            } else {
                let answer = pane.update_in(cx, |pane, window, cx| {
                    pane.activate_item(item_ix, true, true, window, cx);
                    window.prompt(
                        PromptLevel::Warning,
                        CONFLICT_MESSAGE,
                        None,
                        &["Overwrite", "Discard Edits", "Cancel"],
                        cx,
                    )
                })?;
                match answer.await {
                    Ok(0) => {
                        pane.update_in(cx, |_, window, cx| {
                            item.save(
                                SaveOptions { format: should_format, force_format, autosave: false },
                                project,
                                window,
                                cx,
                            )
                        })?
                        .await?
                    }
                    Ok(1) => pane.update_in(cx, |_, window, cx| item.reload(project, window, cx))?.await?,
                    _ => return Ok(false),
                }
            }
        } else if is_dirty && (can_save || can_save_as) {
            if save_intent == SaveIntent::Close {
                let will_autosave = cx.update(|_window, cx| item.can_autosave(cx))?;
                if !will_autosave {
                    let item_id = item.item_id();
                    let answer_task = pane.update_in(cx, |pane, window, cx| {
                        if pane.save_modals_spawned.insert(item_id) {
                            pane.activate_item(item_ix, true, true, window, cx);
                            let prompt = dirty_message_for(item.project_path(cx));
                            Some(window.prompt(
                                PromptLevel::Warning,
                                &prompt,
                                None,
                                &["Save", "Don't Save", "Cancel"],
                                cx,
                            ))
                        } else {
                            None
                        }
                    })?;
                    if let Some(answer_task) = answer_task {
                        let answer = answer_task.await;
                        pane.update(cx, |pane, _| {
                            if !pane.save_modals_spawned.remove(&item_id) {
                                log::error!(
                                    "save modal was not present in spawned modals after awaiting for its answer"
                                )
                            }
                        });
                        match answer {
                            Ok(0) => {}
                            Ok(1) => {
                                // Don't save this file - reload from disk to discard changes
                                pane.update_in(cx, |pane, _, cx| {
                                    if pane.is_tab_pinned(item_ix) && !item.can_save(cx) {
                                        pane.pinned_tab_count -= 1;
                                    }
                                })
                                .log_err();
                                if can_save && is_singleton {
                                    pane.update_in(cx, |_, window, cx| item.reload(project.clone(), window, cx))?
                                        .await
                                        .log_err();
                                }
                                return Ok(true);
                            }
                            _ => return Ok(false), // Cancel
                        }
                    } else {
                        return Ok(false);
                    }
                }
            }

            if can_save {
                pane.update_in(cx, |pane, window, cx| {
                    pane.unpreview_item_if_preview(item.item_id());
                    item.save(SaveOptions { format: should_format, force_format, autosave: false }, project, window, cx)
                })?
                .await?;
            } else if can_save_as && is_singleton {
                let suggested_name = cx.update(|_window, cx| item.suggested_filename(cx).to_string())?;
                let new_path = pane.update_in(cx, |pane, window, cx| {
                    pane.activate_item(item_ix, true, true, window, cx);
                    pane.workspace.update(cx, |workspace, cx| {
                        let lister = DirectoryLister(workspace.project().clone());
                        workspace.prompt_for_new_path(lister, Some(suggested_name), window, cx)
                    })
                })??;
                let Some(new_path) = new_path.await.ok().flatten().into_iter().flatten().next() else {
                    return Ok(false);
                };

                let project_path = pane.update(cx, |pane, cx| {
                    pane.project.update(cx, |project, cx| project.find_or_create_worktree(new_path, true, cx)).ok()
                });
                let save_task = if let Some(project_path) = project_path {
                    let (worktree, path) = project_path.await?;
                    let worktree_id = worktree.read_with(cx, |worktree, _| worktree.id());
                    let new_path = ProjectPath { worktree_id, path };

                    pane.update_in(cx, |pane, window, cx| {
                        if let Some(item) = pane.item_for_path(new_path.clone(), cx) {
                            pane.remove_item(item.item_id(), false, false, window, cx);
                        }

                        item.save_as(project.clone(), new_path, window, cx)
                    })?
                } else {
                    return Ok(false);
                };

                save_task.await?;
                if should_format {
                    pane.update_in(cx, |pane, window, cx| {
                        pane.unpreview_item_if_preview(item.item_id());
                        item.save(SaveOptions { format: true, autosave: false, force_format }, project, window, cx)
                    })?
                    .await?;
                }
                return Ok(true);
            }
        }

        Ok(pane.update(cx, |_, cx| {
            cx.emit(Event::UserSavedItem { item: item.downgrade_item(), save_intent });
            true
        }))
    }

    pub fn autosave_item(
        item: &dyn ItemHandle,
        project: Entity<Project>,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        if item.can_autosave(cx) {
            item.save(SaveOptions { format: true, force_format: false, autosave: true }, project, window, cx)
        } else {
            Task::ready(Ok(()))
        }
    }

    pub fn focus_active_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(active_item) = self.active_item() {
            let focus_handle = active_item.item_focus_handle(cx);
            window.focus(&focus_handle, cx);
        }
    }

    pub fn split(&mut self, direction: SplitDirection, mode: SplitMode, cx: &mut Context<Self>) {
        cx.emit(Event::Split { direction, mode });
    }

    /// Opens `item`'s preview in this pane or beside it. Deferred, since opening
    /// one updates this pane.
    fn open_preview(&self, item: Box<dyn ItemHandle>, to_the_side: bool, window: &Window, cx: &mut Context<Pane>) {
        let workspace = self.workspace.clone();
        let pane = cx.entity();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    preview::open_preview(workspace, item.as_ref(), pane, to_the_side, window, cx);
                })
                .ok();
        });
    }

    fn show_preview_mode(&self, mode: PreviewMode, window: &Window, cx: &mut Context<Pane>) {
        let Some(item) = self.active_item() else {
            return;
        };
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    preview::set_preview_mode(workspace, item.as_ref(), mode, window, cx);
                })
                .ok();
        });
    }

    pub const fn toolbar(&self) -> &Entity<Toolbar> {
        &self.toolbar
    }

    pub fn remove_navigation_history_paths(&mut self, project_paths: &FxHashSet<ProjectPath>, cx: &mut Context<Self>) {
        let open_item_ids = self.items.iter().map(|item| item.item_id()).collect::<FxHashSet<_>>();
        let mut item_ids = FxHashSet::default();
        self.nav_history.for_each_entry(cx, &mut |entry, (path, _)| {
            if project_paths.contains(&path) && !open_item_ids.contains(&entry.item.id()) {
                item_ids.insert(entry.item.id());
            }
        });
        if item_ids.is_empty() {
            return;
        }
        self.nav_history.remove_items(&item_ids);
        self.nav_history.0.lock().did_update(cx);
    }

    pub fn handle_deleted_project_item(
        &mut self,
        entry_id: ProjectEntryId,
        window: &mut Window,
        cx: &mut Context<Pane>,
    ) -> Option<()> {
        let item_id = self.items().find_map(|item| {
            if item.buffer_kind(cx) == ItemBufferKind::Singleton && item.project_entry_ids(cx).as_slice() == [entry_id]
            {
                Some(item.item_id())
            } else {
                None
            }
        })?;

        self.remove_item(item_id, false, true, window, cx);
        self.nav_history.remove_item(item_id);

        Some(())
    }

    fn update_toolbar(&self, window: &mut Window, cx: &mut Context<Self>) {
        let active_item = self.items.get(self.active_item_index).map(|item| item.as_ref());
        self.toolbar.update(cx, |toolbar, cx| {
            toolbar.set_active_item(active_item, window, cx);
        });
    }

    fn update_status_bar(&self, window: &Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let pane = cx.entity();

        window.defer(cx, move |window, cx| {
            let Ok(status_bar) = workspace.read_with(cx, |workspace, _| workspace.status_bar.clone()) else {
                return;
            };

            status_bar.update(cx, move |status_bar, cx| {
                status_bar.set_active_pane(&pane, window, cx);
            });
        });
    }

    fn entry_abs_path(&self, entry: ProjectEntryId, cx: &App) -> Option<PathBuf> {
        let worktree = self.workspace.upgrade()?.read(cx).project().read(cx).worktree_for_entry(entry, cx)?.read(cx);
        let entry = worktree.entry_for_id(entry)?;
        Some(match &entry.canonical_path {
            Some(canonical_path) => canonical_path.to_path_buf(),
            None => worktree.absolutize(&entry.path),
        })
    }

    pub const fn icon_color(selected: bool) -> Color {
        if selected { Color::Default } else { Color::Muted }
    }

    fn toggle_pin_tab(&mut self, _: &TogglePinTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let active_tab_ix = self.active_item_index();
        if self.is_tab_pinned(active_tab_ix) {
            self.unpin_tab_at(active_tab_ix, window, cx);
        } else {
            self.pin_tab_at(active_tab_ix, window, cx);
        }
    }

    fn unpin_all_tabs(&mut self, _: &UnpinAllTabs, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }

        let pinned_item_ids = self.pinned_item_ids().into_iter().rev();

        for pinned_item_id in pinned_item_ids {
            if let Some(ix) = self.index_for_item_id(pinned_item_id) {
                self.unpin_tab_at(ix, window, cx);
            }
        }
    }

    fn pin_tab_at(&mut self, ix: usize, window: &Window, cx: &mut Context<Self>) {
        self.change_tab_pin_state(ix, PinOperation::Pin, window, cx);
    }

    fn unpin_tab_at(&mut self, ix: usize, window: &Window, cx: &mut Context<Self>) {
        self.change_tab_pin_state(ix, PinOperation::Unpin, window, cx);
    }

    fn change_tab_pin_state(&mut self, ix: usize, operation: PinOperation, window: &Window, cx: &mut Context<Self>) {
        (|| {
            let pane = cx.entity();

            let destination_index = match operation {
                PinOperation::Pin => self.pinned_tab_count.min(ix),
                PinOperation::Unpin => self.pinned_tab_count.checked_sub(1)?,
            };

            let id = self.item_for_index(ix)?.item_id();
            let should_activate = ix == self.active_item_index;

            if matches!(operation, PinOperation::Pin) {
                self.unpreview_item_if_preview(id);
            }

            match operation {
                PinOperation::Pin => self.pinned_tab_count += 1,
                PinOperation::Unpin => self.pinned_tab_count -= 1,
            }

            if ix == destination_index {
                cx.notify();
            } else {
                self.workspace
                    .update(cx, |_, cx| {
                        cx.defer_in(window, move |_, window, cx| {
                            move_item(&pane, &pane, id, destination_index, should_activate, window, cx);
                        });
                    })
                    .ok()?;
            }

            let event = match operation {
                PinOperation::Pin => Event::ItemPinned,
                PinOperation::Unpin => Event::ItemUnpinned,
            };

            cx.emit(event);

            Some(())
        })();
    }

    const fn is_tab_pinned(&self, ix: usize) -> bool {
        self.pinned_tab_count > ix
    }

    fn has_unpinned_tabs(&self) -> bool {
        self.pinned_tab_count < self.items.len()
    }

    fn activate_unpinned_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let Some(index) =
            self.items().enumerate().find_map(|(index, _item)| (!self.is_tab_pinned(index)).then_some(index))
        else {
            return;
        };
        self.activate_item(index, true, true, window, cx);
    }

    fn render_tab(
        &self,
        ix: usize,
        item: &dyn ItemHandle,
        detail: usize,
        focus_handle: &FocusHandle,
        window: &Window,
        cx: &Context<Pane>,
    ) -> impl IntoElement + use<> {
        let is_active = ix == self.active_item_index;
        let is_preview = self.preview_item_id.map(|id| id == item.item_id()).unwrap_or(false);

        let label = item.tab_content(
            TabContentParams {
                detail: Some(detail),
                selected: is_active,
                preview: is_preview,
                deemphasized: !self.has_focus(window, cx),
                max_title_len: None,
                truncate_title_middle: false,
            },
            window,
            cx,
        );

        let capability = item.capability(cx);
        // The lock takes the leading icon slot, so read-only looks the same on every tab kind.
        let icon = if capability.editable() { item.tab_icon(window, cx) } else { Some(Icon::new(IconName::FileLock)) }
            .map(|icon| icon.size(IconSize::Small).color(Color::Muted));

        let indicator = render_item_indicator(item.boxed_clone(), cx);
        let tab_tooltip_content = item.tab_tooltip_content(cx);
        let item_id = item.item_id();
        let is_pinned = self.is_tab_pinned(ix);
        let is_permanent = item.is_permanent(cx);

        let tab = Tab::new(ix)
            .toggle_state(is_active)
            .in_focused_pane(self.has_focus(window, cx))
            .on_click(cx.listener({
                let item_handle = item.boxed_clone();
                move |pane: &mut Self, event: &ClickEvent, window, cx| {
                    if event.click_count() > 1 {
                        pane.unpreview_item_if_preview(item_id);
                        let extra_actions = item_handle.tab_extra_context_menu_actions(window, cx);
                        if let Some((_, action)) =
                            extra_actions.into_iter().find(|(label, _)| label.as_ref() == "Rename")
                        {
                            // Dispatch action directly through the focus handle to avoid
                            // relay_action's intermediate focus step which can interfere
                            // with inline editors.
                            let focus_handle = item_handle.item_focus_handle(cx);
                            focus_handle.dispatch_action(&*action, window, cx);
                            return;
                        }
                    }
                    pane.activate_item(ix, true, true, window, cx)
                }
            }))
            .on_aux_click(cx.listener(move |pane: &mut Self, event: &ClickEvent, window, cx| {
                if !event.is_middle_click() || is_pinned {
                    return;
                }

                pane.close_item_by_id(item_id, SaveIntent::Close, window, cx).detach_and_log_err(cx);
                cx.stop_propagation();
            }))
            .overlay(self.render_tab_drop_marker(TabDropSide::Before, Some(ix), cx))
            .overlay(self.render_tab_drop_marker(TabDropSide::After, Some(ix), cx))
            .on_drag(
                DraggedTab { item: item.boxed_clone(), pane: cx.entity(), detail, is_active, ix },
                |tab, _, _, cx| cx.new(|_| tab.clone()),
            )
            .when_some(self.can_drop_predicate.clone(), |this, p| this.can_drop(move |a, window, cx| p(a, window, cx)))
            .on_drop(cx.listener(move |this, dragged_tab: &DraggedTab, window, cx| {
                this.drag_split_direction = None;
                this.handle_tab_drop(dragged_tab, ix, false, window, cx)
            }))
            .on_drop(cx.listener(move |this, selection: &DraggedSelection, window, cx| {
                this.drag_split_direction = None;
                this.handle_dragged_selection_drop(selection, Some(ix), window, cx)
            }))
            .start_slot::<Indicator>(indicator)
            .when(!is_permanent, |this| {
                let end_slot = if is_pinned {
                    IconButton::new("unpin tab", IconName::Pin)
                        .shape(IconButtonShape::Square)
                        .icon_color(Color::Muted)
                        .size(ButtonSize::None)
                        .icon_size(IconSize::Small)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.unpin_tab_at(ix, window, cx);
                        }))
                        .map(|this| {
                            if is_active {
                                let focus_handle = focus_handle.clone();
                                this.tooltip(move |window, cx| {
                                    Tooltip::for_action_in(
                                        "Unpin Tab",
                                        &TogglePinTab,
                                        &window.focused(cx).unwrap_or_else(|| focus_handle.clone()),
                                        cx,
                                    )
                                })
                            } else {
                                this.tooltip(Tooltip::text("Unpin Tab"))
                            }
                        })
                } else {
                    // Quiet close button: no fill and no tooltip, only the icon
                    // brightening on hover.
                    IconButton::new("close tab", IconName::Close)
                        .visible_on_hover("")
                        .shape(IconButtonShape::Square)
                        .style(ButtonStyle::Transparent)
                        .icon_color(Color::Muted)
                        .hover_color(Color::Default)
                        .size(ButtonSize::None)
                        .icon_size(IconSize::Small)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.close_item_by_id(item_id, SaveIntent::Close, window, cx).detach_and_log_err(cx);
                        }))
                };
                this.end_slot(end_slot)
            })
            .child(h_flex().id(("pane-tab-content", ix)).gap_1().children(icon).child(label).map(|this| {
                match tab_tooltip_content {
                    Some(TabTooltipContent::Text(text)) => {
                        if capability.editable() {
                            this.tooltip(Tooltip::text(text))
                        } else {
                            this.tooltip(move |_, cx| {
                                let text = text.clone();
                                Tooltip::with_meta(text, None, "Read-Only Tab", cx)
                            })
                        }
                    }
                    Some(TabTooltipContent::Custom(element_fn)) => {
                        this.tooltip(move |window, cx| element_fn(window, cx))
                    }
                    None => this,
                }
            }));

        let single_entry_to_resolve = (self.items[ix].buffer_kind(cx) == ItemBufferKind::Singleton)
            .then(|| self.items[ix].project_entry_ids(cx).first().copied())
            .flatten();

        let total_items = self.items.len();
        let has_multibuffer_items = self.items.iter().any(|item| item.buffer_kind(cx) == ItemBufferKind::Multibuffer);
        let has_items_to_left = ix > 0;
        let has_items_to_right = ix < total_items - 1;
        let is_pinned = self.is_tab_pinned(ix);
        let read_only_tabs = self.read_only_tabs;

        let pane = cx.entity().downgrade();
        let menu_context = item.item_focus_handle(cx);
        let item_handle = item.boxed_clone();

        right_click_menu(ix).trigger(|_, _, _| tab).menu(move |window, cx| {
            let pane = pane.clone();
            let menu_context = menu_context.clone();
            let extra_actions = item_handle.tab_extra_context_menu_actions(window, cx);
            let has_preview = preview::has_preview(item_handle.as_ref(), cx);
            let preview_label = match preview::preview_mode(item_handle.as_ref(), cx) {
                Some(PreviewMode::Preview) => "Show Source",
                _ => "Open Preview",
            };
            let item_handle = item_handle.boxed_clone();
            ContextMenu::build(window, cx, move |mut menu, window, cx| {
                let close_active_item_action = CloseActiveItem { save_intent: None, close_pinned: true };
                let close_inactive_items_action = CloseOtherItems { save_intent: None, close_pinned: false };
                let close_multibuffers_action = CloseMultibufferItems { save_intent: None, close_pinned: false };
                let close_items_to_the_left_action = CloseItemsToTheLeft { close_pinned: false };
                let close_items_to_the_right_action = CloseItemsToTheRight { close_pinned: false };
                let close_all_items_action = CloseAllItems { save_intent: None, close_pinned: false };
                if let Some(pane) = pane.upgrade() {
                    menu = menu
                        .item(ContextMenuItem::Entry(
                            ContextMenuEntry::new("Close")
                                .action(Box::new(close_active_item_action))
                                .disabled(is_permanent)
                                .handler(window.handler_for(&pane, move |pane, window, cx| {
                                    pane.close_item_by_id(item_id, SaveIntent::Close, window, cx)
                                        .detach_and_log_err(cx);
                                })),
                        ))
                        .item(ContextMenuItem::Entry(
                            ContextMenuEntry::new("Close Others")
                                .action(Box::new(close_inactive_items_action.clone()))
                                .disabled(total_items == 1)
                                .handler(window.handler_for(&pane, move |pane, window, cx| {
                                    pane.close_other_items(&close_inactive_items_action, Some(item_id), window, cx)
                                        .detach_and_log_err(cx);
                                })),
                        ))
                        // We make this optional, instead of using disabled as to not overwhelm the context menu unnecessarily
                        .extend((has_multibuffer_items && !read_only_tabs).then(|| {
                            ContextMenuItem::Entry(
                                ContextMenuEntry::new("Close Multibuffers")
                                    .action(Box::new(close_multibuffers_action.clone()))
                                    .handler(window.handler_for(&pane, move |pane, window, cx| {
                                        pane.close_multibuffer_items(&close_multibuffers_action, window, cx)
                                            .detach_and_log_err(cx);
                                    })),
                            )
                        }))
                        .separator()
                        .item(ContextMenuItem::Entry(
                            ContextMenuEntry::new("Close Left")
                                .action(Box::new(close_items_to_the_left_action.clone()))
                                .disabled(!has_items_to_left)
                                .handler(window.handler_for(&pane, move |pane, window, cx| {
                                    pane.close_items_to_the_left_by_id(
                                        Some(item_id),
                                        &close_items_to_the_left_action,
                                        window,
                                        cx,
                                    )
                                    .detach_and_log_err(cx);
                                })),
                        ))
                        .item(ContextMenuItem::Entry(
                            ContextMenuEntry::new("Close Right")
                                .action(Box::new(close_items_to_the_right_action.clone()))
                                .disabled(!has_items_to_right)
                                .handler(window.handler_for(&pane, move |pane, window, cx| {
                                    pane.close_items_to_the_right_by_id(
                                        Some(item_id),
                                        &close_items_to_the_right_action,
                                        window,
                                        cx,
                                    )
                                    .detach_and_log_err(cx);
                                })),
                        ))
                        .separator()
                        .entry(
                            "Close All",
                            Some(Box::new(close_all_items_action.clone())),
                            window.handler_for(&pane, move |pane, window, cx| {
                                pane.close_all_items(&close_all_items_action, window, cx).detach_and_log_err(cx)
                            }),
                        );

                    let pin_tab_entries = |menu: ContextMenu| {
                        if is_permanent {
                            return menu;
                        }
                        menu.separator().map(|this| {
                            if is_pinned {
                                this.entry(
                                    "Unpin Tab",
                                    Some(TogglePinTab.boxed_clone()),
                                    window.handler_for(&pane, move |pane, window, cx| {
                                        pane.unpin_tab_at(ix, window, cx);
                                    }),
                                )
                            } else {
                                this.entry(
                                    "Pin Tab",
                                    Some(TogglePinTab.boxed_clone()),
                                    window.handler_for(&pane, move |pane, window, cx| {
                                        pane.pin_tab_at(ix, window, cx);
                                    }),
                                )
                            }
                        })
                    };

                    if let Some(entry) = single_entry_to_resolve {
                        let project_path =
                            pane.read(cx).item_for_entry(entry, cx).and_then(|item| item.project_path(cx));
                        let worktree = project_path.as_ref().and_then(|project_path| {
                            pane.read(cx).project.upgrade()?.read(cx).worktree_for_id(project_path.worktree_id, cx)
                        });
                        let has_relative_path = worktree
                            .as_ref()
                            .is_some_and(|worktree| worktree.read(cx).root_entry().is_some_and(|entry| entry.is_dir()));

                        let entry_abs_path = pane.read(cx).entry_abs_path(entry, cx);
                        let reveal_path = entry_abs_path.clone();
                        let parent_abs_path =
                            entry_abs_path.as_deref().and_then(|abs_path| Some(abs_path.parent()?.to_path_buf()));
                        let relative_path = project_path
                            .as_ref()
                            .map(|project_path| project_path.path.clone())
                            .filter(|_| has_relative_path);

                        let visible_in_project_panel =
                            relative_path.is_some() && worktree.is_some_and(|worktree| worktree.read(cx).is_visible());
                        let entry_id = entry.to_usize() as u64;

                        menu = menu
                            .separator()
                            .when_some(entry_abs_path, |menu, abs_path| {
                                menu.entry(
                                    "Copy Path",
                                    Some(Box::new(CopyPath)),
                                    window.handler_for(&pane, move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            abs_path.to_string_lossy().into_owned(),
                                        ));
                                    }),
                                )
                            })
                            .when_some(relative_path, |menu, relative_path| {
                                menu.entry(
                                    "Copy Relative Path",
                                    Some(Box::new(CopyRelativePath)),
                                    window.handler_for(&pane, move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            relative_path.display().to_string(),
                                        ));
                                    }),
                                )
                            })
                            .map(|menu| {
                                menu.when_some(reveal_path, |menu, reveal_path| {
                                    menu.separator().entry(
                                        utils::reveal_in_file_manager_label(),
                                        Some(Box::new(RevealInFileManager)),
                                        window.handler_for(&pane, move |pane, _, cx| {
                                            if let Some(project) = pane.project.upgrade() {
                                                project.update(cx, |project, cx| {
                                                    project.reveal_path(&reveal_path, cx);
                                                });
                                            } else {
                                                cx.reveal_path(&reveal_path);
                                            }
                                        }),
                                    )
                                })
                            })
                            .map(pin_tab_entries)
                            .when(visible_in_project_panel, |menu| {
                                menu.entry(
                                    "Reveal In Project Panel",
                                    Some(Box::new(RevealInProjectPanel::default())),
                                    window.handler_for(&pane, move |pane, _, cx| {
                                        pane.project
                                            .update(cx, |_, cx| {
                                                cx.emit(project::Event::RevealInProjectPanel(
                                                    ProjectEntryId::from_usize(entry_id as usize),
                                                ))
                                            })
                                            .ok();
                                    }),
                                )
                            })
                            .when_some(parent_abs_path, |menu, parent_abs_path| {
                                menu.entry(
                                    "Open in Terminal",
                                    Some(Box::new(OpenInTerminal)),
                                    window.handler_for(&pane, move |_, window, cx| {
                                        window.dispatch_action(
                                            OpenTerminal { working_directory: parent_abs_path.clone() }.boxed_clone(),
                                            cx,
                                        );
                                    }),
                                )
                            });
                    } else {
                        menu = menu.map(pin_tab_entries);
                    }
                };

                // Add custom item-specific actions
                if !extra_actions.is_empty() || has_preview {
                    menu = menu.separator();
                }
                if has_preview && let Some(pane) = pane.upgrade() {
                    let item_handle = item_handle.boxed_clone();
                    menu = menu.entry(
                        preview_label,
                        Some(Box::new(preview::OpenPreview)),
                        window.handler_for(&pane, move |pane, window, cx| {
                            pane.open_preview(item_handle.boxed_clone(), false, window, cx);
                        }),
                    );
                }
                for (label, action) in extra_actions {
                    menu = menu.action(label, action);
                }

                menu.context(menu_context)
            })
        })
    }

    /// A thin accent bar in the gap on `side` of a tab (or tab-bar strip), shown while a drag that
    /// would land there is over it. With `target_ix`, a dragged tab only shows the side it lands on.
    fn render_tab_drop_marker(&self, side: TabDropSide, target_ix: Option<usize>, cx: &Context<Pane>) -> Div {
        let pane_id = cx.entity_id();
        let offset = -(Tab::spacing(cx) + TAB_DROP_MARKER_WIDTH) / 2.;
        div()
            .absolute()
            .inset_0()
            .invisible()
            .when_some(self.can_drop_predicate.clone(), |this, p| this.can_drop(move |a, window, cx| p(a, window, cx)))
            .drag_over::<DraggedTab>(move |style, dragged_tab: &DraggedTab, _, _| {
                let lands_here = match target_ix {
                    Some(ix) => {
                        let dragged_ix = (dragged_tab.pane.entity_id() == pane_id).then_some(dragged_tab.ix);
                        tab_drop_side(dragged_ix, ix) == Some(side)
                    }
                    None => true,
                };
                if lands_here { style.visible() } else { style }
            })
            .drag_over::<DraggedSelection>(
                move |style, _, _, _| {
                    if side == TabDropSide::Before { style.visible() } else { style }
                },
            )
            .child(
                div()
                    .absolute()
                    .top(relative(0.2))
                    .bottom(relative(0.2))
                    .w(TAB_DROP_MARKER_WIDTH)
                    .rounded_full()
                    .bg(cx.theme().colors().drop_target_border())
                    .map(|bar| match side {
                        TabDropSide::Before => bar.left(offset),
                        TabDropSide::After => bar.right(offset),
                    }),
            )
    }

    /// Outlined, filled box marking a drop target area; callers set the corner radius.
    fn drop_target_style<E: Styled>(colors: &ThemeColors) -> impl FnOnce(E) -> E + use<E> {
        let (border, background) = (colors.drop_target_border(), colors.drop_target_background());
        move |el| el.border_1().border_color(border).bg(background)
    }

    /// The pane's island: rounded, in the editor colour, with its content inset
    /// just enough to keep square content corners inside the rounded edge.
    fn island_style<E: Styled>(colors: &ThemeColors) -> impl FnOnce(E) -> E + use<E> {
        let bg = colors.editor_background;
        move |el| el.rounded(crate::ISLAND_RADIUS).bg(bg).p(crate::ISLAND_INSET)
    }

    /// Painted over the island's content: an island-coloured ring filling the
    /// inset whose inner edge is concentric with the island, so content painted
    /// into a corner (active line, minimap, diff backgrounds) follows its curve.
    /// GPUI clips to rectangles only; this works because
    /// `ISLAND_INSET >= radius * (1 - 1/sqrt 2)`.
    fn island_corner_mask_style<E: Styled>(colors: &ThemeColors) -> impl FnOnce(E) -> E + use<E> {
        let bg = colors.editor_background;
        move |el| el.absolute().inset_0().rounded(crate::ISLAND_RADIUS).border(crate::ISLAND_INSET).border_color(bg)
    }

    fn render_tab_bar(&mut self, window: &mut Window, cx: &mut Context<Pane>) -> AnyElement {
        if self.workspace.upgrade().is_none() {
            return gpui::Empty.into_any();
        }

        let focus_handle = self.focus_handle.clone();

        let mut tab_items = self
            .items
            .iter()
            .enumerate()
            .zip(tab_details(&self.items, window, cx))
            .map(|((ix, item), detail)| {
                self.render_tab(ix, &**item, detail, &focus_handle, window, cx).into_any_element()
            })
            .collect::<Vec<_>>();
        let tab_count = tab_items.len();
        if self.is_tab_pinned(tab_count) {
            log::warn!(
                "Pinned tab count ({}) exceeds actual tab count ({}). \
                This should not happen. If possible, add reproduction steps, \
                in a comment, to https://github.com/zed-industries/zed/issues/33342",
                self.pinned_tab_count,
                tab_count
            );
            self.pinned_tab_count = tab_count;
        }
        let unpinned_tabs = tab_items.split_off(self.pinned_tab_count);
        let pinned_tabs = tab_items;

        let render_tab_buttons = self.render_tab_bar_buttons.clone();
        let (left_children, right_children) = render_tab_buttons(self, window, cx);
        TabBar::new("tab_bar")
            .start_children(left_children)
            .end_children(right_children)
            .children(pinned_tabs.len().ne(&0).then(|| {
                let max_scroll = self.tab_bar_scroll_handle.max_offset().x;
                // We need to check both because offset returns delta values even when the scroll handle is not scrollable
                let is_scrolled = self.tab_bar_scroll_handle.offset().x < px(0.);
                // Avoid flickering when max_offset is very small (< 2px).
                // The border adds 1-2px which can push max_offset back to 0, creating a loop.
                let is_scrollable = max_scroll > px(2.0);
                let has_active_unpinned_tab = self.active_item_index >= self.pinned_tab_count;
                h_flex().children(pinned_tabs).when(is_scrollable && is_scrolled, |this| {
                    this.when(has_active_unpinned_tab, |this| this.border_r_2())
                        .when(!has_active_unpinned_tab, |this| this.border_r_1())
                        .border_color(cx.theme().colors().border)
                })
            }))
            .child(self.render_unpinned_tabs_container(unpinned_tabs, tab_count, cx))
            .into_any_element()
    }

    fn render_unpinned_tabs_container(
        &self,
        unpinned_tabs: Vec<AnyElement>,
        tab_count: usize,
        cx: &Context<Pane>,
    ) -> impl IntoElement {
        h_flex()
            .id("unpinned tabs")
            .overflow_x_scroll()
            .w_full()
            .track_scroll(&self.tab_bar_scroll_handle)
            .on_scroll_wheel(cx.listener(|this, _, _, _| {
                this.suppress_scroll = true;
            }))
            .children(unpinned_tabs)
            .child(self.render_tab_bar_drop_target(tab_count, cx))
    }

    fn render_tab_bar_drop_target(&self, tab_count: usize, cx: &Context<Pane>) -> impl IntoElement {
        div()
            .id("tab_bar_drop_target")
            .min_w_6()
            .h(Tab::container_height(cx))
            .flex_grow_1()
            // HACK: This empty child is currently necessary to force the drop target to appear
            // despite us setting a min width above.
            .child("")
            .relative()
            .child(self.render_tab_drop_marker(TabDropSide::Before, None, cx))
            .on_drop(cx.listener(move |this, dragged_tab: &DraggedTab, window, cx| {
                this.drag_split_direction = None;
                this.handle_tab_drop(dragged_tab, this.items.len(), false, window, cx)
            }))
            .on_drop(cx.listener(move |this, selection: &DraggedSelection, window, cx| {
                this.drag_split_direction = None;
                this.handle_project_entry_drop(&selection.active_selection.entry_id, Some(tab_count), window, cx)
            }))
            .map(|this| self.tab_bar_empty_space_behaviour(this, cx))
    }

    /// A double click on empty tab bar space runs the pane's double-click action.
    fn tab_bar_empty_space_behaviour(&self, element: Stateful<Div>, cx: &Context<Pane>) -> Stateful<Div> {
        element.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if event.click_count() == 2 {
                window.dispatch_action(this.double_click_dispatch_action.boxed_clone(), cx);
            }
        }))
    }

    /// Keybinding hints shown in an empty pane, styled like the project search landing page.
    fn render_empty_pane_hints(&self, cx: &App) -> impl IntoElement {
        let focus_handle = self.focus_handle.clone();
        let hints = empty_pane_hints(self.empty_pane_hints);
        let drop_hint = (self.empty_pane_hints == EmptyPaneHints::Files)
            .then(|| Label::new("Drop files here to open them").color(Color::Muted));
        // IntelliJ's empty editor: action names right-aligned against their shortcuts in the accent.
        let row = || h_flex().h_7().items_center();
        v_flex()
            .gap_2()
            .items_center()
            .child(
                h_flex()
                    .gap_3()
                    .child(v_flex().items_end().children(hints.iter().map(|(id, label, action)| {
                        let action = action.boxed_clone();
                        row()
                            .id(*id)
                            .cursor_pointer()
                            .child(Label::new(*label).color(Color::Muted))
                            .on_click(move |_event, window, cx| window.dispatch_action(action.boxed_clone(), cx))
                    })))
                    .child(v_flex().items_start().children(hints.iter().map(|(_, _, action)| {
                        row().child(KeyBinding::for_action_in(action.as_ref(), &focus_handle, cx).color(Color::Accent))
                    }))),
            )
            .children(drop_hint)
    }

    pub fn set_zoomed(&mut self, zoomed: bool, cx: &mut Context<Self>) {
        self.zoomed = zoomed;
        cx.notify();
    }

    pub const fn is_zoomed(&self) -> bool {
        self.zoomed
    }

    fn handle_drag_move<T: 'static>(&mut self, event: &DragMoveEvent<T>, window: &mut Window, cx: &mut Context<Self>) {
        let can_split_predicate = self.can_split_predicate.take();
        let can_split = match &can_split_predicate {
            Some(can_split_predicate) => can_split_predicate(self, event.dragged_item(), window, cx),
            None => false,
        };
        self.can_split_predicate = can_split_predicate;
        let from_this_pane =
            event.dragged_item().downcast_ref::<DraggedTab>().is_some_and(|tab| tab.pane == cx.entity());
        if !can_split || drags_out_only_tab(from_this_pane, self.items_len()) {
            self.drag_split_direction = None;
            return;
        }

        let rect = event.bounds.size;

        let size = event.bounds.size.width.min(event.bounds.size.height) * DROP_TARGET_SIZE;

        let relative_cursor =
            Point::new(event.event.position.x - event.bounds.left(), event.event.position.y - event.bounds.top());

        let direction = if relative_cursor.x < size
            || relative_cursor.x > rect.width - size
            || relative_cursor.y < size
            || relative_cursor.y > rect.height - size
        {
            [SplitDirection::Up, SplitDirection::Right, SplitDirection::Down, SplitDirection::Left]
                .iter()
                .min_by_key(|side| match side {
                    SplitDirection::Up => relative_cursor.y,
                    SplitDirection::Right => rect.width - relative_cursor.x,
                    SplitDirection::Down => rect.height - relative_cursor.y,
                    SplitDirection::Left => relative_cursor.x,
                })
                .copied()
        } else {
            None
        };

        if direction != self.drag_split_direction {
            self.drag_split_direction = direction;
        }
    }

    pub fn handle_tab_drop(
        &mut self,
        dragged_tab: &DraggedTab,
        ix: usize,
        is_pane_target: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_pane_target
            && ix == self.active_item_index
            && let Some(active_item) = self.active_item()
            && active_item.handle_drop(self, dragged_tab, window, cx)
        {
            return;
        }

        let mut to_pane = cx.entity();
        let split_direction = self.drag_split_direction;
        let item_id = dragged_tab.item.item_id();
        self.unpreview_item_if_preview(item_id);

        let from_pane = dragged_tab.pane.clone();

        self.workspace
            .update(cx, |_, cx| {
                cx.defer_in(window, move |workspace, window, cx| {
                    if let Some(split_direction) = split_direction {
                        to_pane = workspace.split_pane(to_pane, split_direction, window, cx);
                    }
                    let was_pinned_in_from_pane = from_pane.read_with(cx, |pane, _| {
                        pane.index_for_item_id(item_id).is_some_and(|ix| pane.is_tab_pinned(ix))
                    });
                    let to_pane_old_length = to_pane.read(cx).items.len();
                    move_item(&from_pane, &to_pane, item_id, ix, true, window, cx);
                    to_pane.update(cx, |this, _| {
                        if to_pane == from_pane {
                            let actual_ix = this.items.iter().position(|item| item.item_id() == item_id).unwrap_or(0);

                            let is_pinned_in_to_pane = this.is_tab_pinned(actual_ix);

                            if !was_pinned_in_from_pane && is_pinned_in_to_pane {
                                this.pinned_tab_count += 1;
                            } else if was_pinned_in_from_pane && !is_pinned_in_to_pane {
                                this.pinned_tab_count -= 1;
                            }
                        } else if this.items.len() >= to_pane_old_length {
                            let is_pinned_in_to_pane = this.is_tab_pinned(ix);
                            let item_created_pane = to_pane_old_length == 0;
                            let is_first_position = ix == 0;
                            let was_dropped_at_beginning = item_created_pane || is_first_position;
                            let should_remain_pinned =
                                is_pinned_in_to_pane || (was_pinned_in_from_pane && was_dropped_at_beginning);

                            if should_remain_pinned {
                                this.pinned_tab_count += 1;
                            }
                        }
                    });
                });
            })
            .log_err();
    }

    fn handle_dragged_selection_drop(
        &self,
        dragged_selection: &DraggedSelection,
        dragged_onto: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(active_item) = self.active_item()
            && active_item.handle_drop(self, dragged_selection, window, cx)
        {
            return;
        }

        self.handle_project_entry_drop(&dragged_selection.active_selection.entry_id, dragged_onto, window, cx);
    }

    fn handle_project_entry_drop(
        &self,
        project_entry_id: &ProjectEntryId,
        target: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(active_item) = self.active_item()
            && active_item.handle_drop(self, project_entry_id, window, cx)
        {
            return;
        }

        let mut to_pane = cx.entity();
        let split_direction = self.drag_split_direction;
        let project_entry_id = *project_entry_id;
        self.workspace
            .update(cx, |_, cx| {
                cx.defer_in(window, move |workspace, window, cx| {
                    if let Some(project_path) = workspace.project().read(cx).path_for_entry(project_entry_id, cx) {
                        let is_directory = workspace
                            .project()
                            .read(cx)
                            .entry_for_path(&project_path, cx)
                            .is_some_and(|entry| entry.is_dir());
                        if is_directory {
                            return;
                        }
                        let load_path_task = workspace.load_path(project_path.clone(), window, cx);
                        cx.spawn_in(window, async move |workspace, cx| {
                            if let Some((project_entry_id, build_item)) =
                                load_path_task.await.notify_workspace_async_err(workspace.clone(), cx)
                            {
                                let (to_pane, new_item_handle) = workspace
                                    .update_in(cx, |workspace, window, cx| {
                                        if let Some(split_direction) = split_direction {
                                            to_pane = workspace.split_pane(to_pane, split_direction, window, cx);
                                        }
                                        let new_item_handle = to_pane.update(cx, |pane, cx| {
                                            pane.open_item(
                                                project_entry_id,
                                                project_path,
                                                true,
                                                false,
                                                true,
                                                target,
                                                window,
                                                cx,
                                                build_item,
                                            )
                                        });
                                        (to_pane, new_item_handle)
                                    })
                                    .log_err()?;
                                to_pane
                                    .update_in(cx, |this, window, cx| {
                                        let Some(index) = this.index_for_item(&*new_item_handle) else {
                                            return;
                                        };

                                        if target.is_some_and(|target| this.is_tab_pinned(target)) {
                                            this.pin_tab_at(index, window, cx);
                                        }
                                    })
                                    .ok()?
                            }
                            Some(())
                        })
                        .detach();
                    };
                });
            })
            .log_err();
    }

    fn pinned_item_ids(&self) -> Vec<EntityId> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                if self.is_tab_pinned(index) {
                    return Some(item.item_id());
                }

                None
            })
            .collect()
    }

    fn to_the_side_item_ids(&self, item_id: EntityId, side: Side) -> Vec<EntityId> {
        match side {
            Side::Left => {
                self.items().take_while(|item| item.item_id() != item_id).map(|item| item.item_id()).collect()
            }
            Side::Right => {
                self.items().rev().take_while(|item| item.item_id() != item_id).map(|item| item.item_id()).collect()
            }
        }
    }

    fn multibuffer_item_ids(&self, cx: &Context<Pane>) -> Vec<EntityId> {
        self.items()
            .filter(|item| item.buffer_kind(cx) == ItemBufferKind::Multibuffer)
            .map(|item| item.item_id())
            .collect()
    }

    pub const fn drag_split_direction(&self) -> Option<SplitDirection> {
        self.drag_split_direction
    }

    pub const fn set_empty_pane_hints(&mut self, empty_pane_hints: EmptyPaneHints) {
        self.empty_pane_hints = empty_pane_hints;
    }

    pub const fn set_zoom_out_on_close(&mut self, zoom_out_on_close: bool) {
        self.zoom_out_on_close = zoom_out_on_close;
    }
}

/// Size of a top-row icon button's square target. The window header and the
/// tab bar ends share it, so both sides of the window's top row match.
pub const TOP_ROW_BUTTON_SIZE: Pixels = px(28.);

/// An icon button for the window's top row: a 16px icon in a 28px square.
pub fn top_row_icon_button(id: impl Into<ElementId>, icon: IconName) -> IconButton {
    IconButton::new(id, icon).icon_size(IconSize::Medium).size(ButtonSize::Medium).width(TOP_ROW_BUTTON_SIZE)
}

/// The preview and Zoom buttons, shared by every pane tab bar so they look and
/// behave the same everywhere. Zoom stays rightmost, so hidden preview buttons
/// don't move it. There are no split buttons: panes split by dragging a tab to an edge.
pub fn render_tab_bar_pane_buttons(pane: &Pane, cx: &mut Context<Pane>) -> Vec<AnyElement> {
    let mut buttons = preview::render_tab_bar_preview_buttons(pane, cx);
    buttons.push(render_tab_bar_zoom_button(pane, cx));
    buttons
}

/// The Zoom button alone, for panes that can zoom but never split.
pub fn render_tab_bar_zoom_button(pane: &Pane, cx: &mut Context<Pane>) -> AnyElement {
    let zoomed = pane.is_zoomed();
    top_row_icon_button("toggle_zoom", IconName::Maximize)
        .toggle_state(zoomed)
        .selected_icon(IconName::Minimize)
        .on_click(cx.listener(|pane, _, window, cx| {
            pane.toggle_zoom(&ToggleZoom, window, cx);
        }))
        .tooltip(move |_window, cx| Tooltip::for_action(if zoomed { "Zoom Out" } else { "Zoom In" }, &ToggleZoom, cx))
        .into_any_element()
}

/// Which actions an empty pane offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyPaneHints {
    /// Editor panes: opening files.
    Files,
    /// Terminal mode panes: a new terminal.
    Terminal,
}

/// Rows of the empty pane's hints, top to bottom: id, label, action.
fn empty_pane_hints(hints: EmptyPaneHints) -> Vec<(&'static str, &'static str, Box<dyn Action>)> {
    let find_action = ("empty-pane-find-action", "Find Action", Toggle.boxed_clone());
    match hints {
        EmptyPaneHints::Files => vec![
            ("empty-pane-go-to-file", "Go to File", ToggleFileFinder::default().boxed_clone()),
            find_action,
            ("empty-pane-find-in-files", "Find in Files", DeploySearch::default().boxed_clone()),
            ("empty-pane-new-file", "New File", NewFile.boxed_clone()),
        ],
        EmptyPaneHints::Terminal => {
            vec![("empty-pane-new-terminal", "New Terminal", crate::NewTerminal.boxed_clone()), find_action]
        }
    }
}

/// Center (editor) panes get a "+" left of the shared buttons that opens an
/// untitled file in the pane: a top-row tab bar's empty space acts as a
/// titlebar, so a double click there can't create one.
pub fn set_editor_tab_bar_buttons(pane: &mut Pane, cx: &mut Context<Pane>) {
    pane.set_render_tab_bar_buttons(cx, |pane, window, cx| {
        if !pane.has_focus(window, cx) {
            return (None, None);
        }
        let right_children = h_flex()
            .gap(DynamicSpacing::Base04.rems())
            .child(
                top_row_icon_button("new_file", IconName::Plus)
                    .on_click(|_, window, cx| window.dispatch_action(NewFile.boxed_clone(), cx))
                    .tooltip(Tooltip::for_action_title("New File", &NewFile)),
            )
            .children(render_tab_bar_pane_buttons(pane, cx))
            .into_any_element()
            .into();
        (None, right_children)
    });
}

fn default_render_tab_bar_buttons(
    pane: &mut Pane,
    window: &mut Window,
    cx: &mut Context<Pane>,
) -> (Option<AnyElement>, Option<AnyElement>) {
    if !pane.has_focus(window, cx) {
        return (None, None);
    }
    // Ideally we would return a vec of elements here to pass directly to the [TabBar]'s
    // `end_slot`, but due to needing a view here that isn't possible.
    let right_children = h_flex()
        // Instead we need to replicate the spacing from the [TabBar]'s `end_slot` here.
        .gap(DynamicSpacing::Base04.rems())
        .children(render_tab_bar_pane_buttons(pane, cx))
        .into_any_element()
        .into();
    (None, right_children)
}

impl Focusable for Pane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut key_context = KeyContext::new_with_defaults();
        key_context.add("Pane");
        if self.active_item().is_none() {
            key_context.add("EmptyPane");
        }

        if self.project.upgrade().is_none() {
            return div().track_focus(&self.focus_handle(cx));
        }

        let has_preview = self.active_item().is_some_and(|item| preview::has_preview(item.as_ref(), cx));
        let has_preview_modes =
            self.active_item().is_some_and(|item| preview::preview_mode(item.as_ref(), cx).is_some());

        v_flex()
            .key_context(key_context)
            .track_focus(&self.focus_handle(cx))
            .size_full()
            .flex_none()
            .overflow_hidden()
            .when(has_preview, |this| {
                this.on_action(cx.listener(|pane, _: &preview::OpenPreview, window, cx| {
                    if let Some(item) = pane.active_item() {
                        pane.open_preview(item, false, window, cx);
                    }
                }))
                .on_action(cx.listener(|pane, _: &preview::OpenPreviewToTheSide, window, cx| {
                    if let Some(item) = pane.active_item() {
                        pane.open_preview(item, true, window, cx);
                    }
                }))
            })
            .when(has_preview_modes, |this| {
                this.on_action(cx.listener(|pane, _: &preview::ShowSource, window, cx| {
                    pane.show_preview_mode(PreviewMode::Source, window, cx);
                }))
                .on_action(cx.listener(|pane, _: &preview::ShowSourceAndPreview, window, cx| {
                    pane.show_preview_mode(PreviewMode::SideBySide, window, cx);
                }))
                .on_action(cx.listener(|pane, _: &preview::ShowPreview, window, cx| {
                    pane.show_preview_mode(PreviewMode::Preview, window, cx);
                }))
            })
            .on_action(cx.listener(|pane, split: &SplitLeft, _, cx| pane.split(SplitDirection::Left, split.mode, cx)))
            .on_action(cx.listener(|pane, split: &SplitUp, _, cx| pane.split(SplitDirection::Up, split.mode, cx)))
            .on_action(
                cx.listener(|pane, split: &SplitHorizontal, _, cx| pane.split(SplitDirection::Down, split.mode, cx)),
            )
            .on_action(
                cx.listener(|pane, split: &SplitVertical, _, cx| pane.split(SplitDirection::Right, split.mode, cx)),
            )
            .on_action(cx.listener(|pane, split: &SplitRight, _, cx| pane.split(SplitDirection::Right, split.mode, cx)))
            .on_action(cx.listener(|pane, split: &SplitDown, _, cx| pane.split(SplitDirection::Down, split.mode, cx)))
            .on_action(cx.listener(|_, _: &JoinIntoNext, _, cx| {
                cx.emit(Event::JoinIntoNext);
            }))
            .on_action(cx.listener(|_, _: &JoinAll, _, cx| {
                cx.emit(Event::JoinAll);
            }))
            .on_action(cx.listener(Pane::toggle_zoom))
            .on_action(cx.listener(Pane::zoom_in))
            .on_action(cx.listener(Pane::zoom_out))
            .on_action(cx.listener(Self::go_to_older_tag))
            .on_action(cx.listener(Self::go_to_newer_tag))
            .on_action(cx.listener(|pane: &mut Pane, action: &ActivateItem, window, cx| {
                pane.activate_item(action.0.min(pane.items.len().saturating_sub(1)), true, true, window, cx);
            }))
            .on_action(cx.listener(Self::alternate_file))
            .on_action(cx.listener(Self::activate_last_item))
            .on_action(cx.listener(Self::activate_previous_item))
            .on_action(cx.listener(Self::activate_next_item))
            .on_action(cx.listener(Self::swap_item_left))
            .on_action(cx.listener(Self::swap_item_right))
            .on_action(cx.listener(Self::toggle_pin_tab))
            .on_action(cx.listener(Self::unpin_all_tabs))
            .on_action(cx.listener(|pane: &mut Pane, _: &TogglePreviewTab, window, cx| {
                if let Some(active_item_id) = pane.active_item().map(|i| i.item_id()) {
                    if pane.is_active_preview_item(active_item_id) {
                        pane.unpreview_item_if_preview(active_item_id);
                    } else {
                        pane.replace_preview_item_id(active_item_id, window, cx);
                    }
                }
            }))
            .on_action(cx.listener(|pane: &mut Self, action: &CloseActiveItem, window, cx| {
                pane.close_active_item(action, window, cx).detach_and_log_err(cx)
            }))
            .on_action(cx.listener(|pane: &mut Self, action: &CloseOtherItems, window, cx| {
                pane.close_other_items(action, None, window, cx).detach_and_log_err(cx);
            }))
            .on_action(cx.listener(|pane: &mut Self, action: &CloseItemsToTheLeft, window, cx| {
                pane.close_items_to_the_left_by_id(None, action, window, cx).detach_and_log_err(cx)
            }))
            .on_action(cx.listener(|pane: &mut Self, action: &CloseItemsToTheRight, window, cx| {
                pane.close_items_to_the_right_by_id(None, action, window, cx).detach_and_log_err(cx)
            }))
            .on_action(cx.listener(|pane: &mut Self, action: &CloseAllItems, window, cx| {
                pane.close_all_items(action, window, cx).detach_and_log_err(cx)
            }))
            .on_action(cx.listener(|pane: &mut Self, action: &CloseMultibufferItems, window, cx| {
                pane.close_multibuffer_items(action, window, cx).detach_and_log_err(cx)
            }))
            .on_action(cx.listener(|pane: &mut Self, action: &RevealInProjectPanel, _window, cx| {
                let entry_id = action.entry_id.map(|id| ProjectEntryId::from_usize(id as usize));
                let active_project_path = pane.active_item().and_then(|item| item.project_path(cx));

                pane.project
                    .update(cx, |project, cx| {
                        let entry_id = entry_id.or_else(|| {
                            active_project_path
                                .as_ref()
                                .and_then(|path| project.entry_for_path(path, cx))
                                .map(|entry| entry.id)
                        });
                        if let Some(entry_id) = entry_id
                            && project
                                .worktree_for_entry(entry_id, cx)
                                .is_some_and(|worktree| worktree.read(cx).is_visible())
                        {
                            return cx.emit(project::Event::RevealInProjectPanel(entry_id));
                        }

                        // When no entry is found, which is the case when
                        // working with an unsaved buffer, or the worktree
                        // is not visible, for example, a file that doesn't
                        // belong to an open project, we can't reveal the
                        // entry but we still want to activate the project
                        // panel.
                        cx.emit(project::Event::ActivateProjectPanel);
                    })
                    .log_err();
            }))
            .on_action(cx.listener(|_, _: &menu::Cancel, window, cx| {
                if cx.stop_active_drag(window) {
                } else {
                    cx.propagate();
                }
            }))
            .child({
                // main content
                let content = div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .group("")
                    .overflow_hidden()
                    .on_drag_move::<DraggedTab>(cx.listener(Self::handle_drag_move))
                    .on_drag_move::<DraggedSelection>(cx.listener(Self::handle_drag_move))
                    .map(|div| {
                        if let Some(item) = self.active_item() {
                            div.id("pane_placeholder")
                                .v_flex()
                                .size_full()
                                .overflow_hidden()
                                .child(self.toolbar.clone())
                                .child(item.to_any_view())
                        } else {
                            div.id("pane_placeholder")
                                .h_flex()
                                .size_full()
                                .justify_center()
                                .items_center()
                                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                    if event.click_count() == 2 {
                                        window.dispatch_action(this.double_click_dispatch_action.boxed_clone(), cx);
                                    }
                                }))
                                .child(self.render_empty_pane_hints(cx))
                        }
                    })
                    .child(
                        // drag target
                        div()
                            .invisible()
                            .absolute()
                            .rounded(crate::ISLAND_RADIUS)
                            .map(Self::drop_target_style(cx.theme().colors()))
                            .group_drag_over::<DraggedTab>("", |style| style.visible())
                            .group_drag_over::<DraggedSelection>("", |style| style.visible())
                            .when_some(self.can_drop_predicate.clone(), |this, p| {
                                this.can_drop(move |a, window, cx| p(a, window, cx))
                            })
                            .on_drop(cx.listener(move |this, dragged_tab, window, cx| {
                                this.handle_tab_drop(dragged_tab, this.active_item_index(), true, window, cx)
                            }))
                            .on_drop(cx.listener(move |this, selection: &DraggedSelection, window, cx| {
                                this.handle_dragged_selection_drop(selection, None, window, cx)
                            }))
                            .map(|div| {
                                let size = DefiniteLength::Fraction(0.5);
                                match self.drag_split_direction {
                                    None => div.top_0().right_0().bottom_0().left_0(),
                                    Some(SplitDirection::Up) => div.top_0().left_0().right_0().h(size),
                                    Some(SplitDirection::Down) => div.left_0().bottom_0().right_0().h(size),
                                    Some(SplitDirection::Left) => div.top_0().left_0().bottom_0().w(size),
                                    Some(SplitDirection::Right) => div.top_0().bottom_0().right_0().w(size),
                                }
                            }),
                    );
                // The island: the tab row above the content, rounded on the frame.
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .map(Self::island_style(cx.theme().colors()))
                    .when(self.active_item().is_some(), |island| {
                        island.child((self.render_tab_bar.clone())(self, window, cx))
                    })
                    .child(content)
                    .child(div().map(Self::island_corner_mask_style(cx.theme().colors())))
            })
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|pane, _, window, cx| {
                    if let Some(workspace) = pane.workspace.upgrade() {
                        window.defer(cx, move |window, cx| {
                            workspace.update(cx, |workspace, cx| workspace.go_back(window, cx).detach_and_log_err(cx))
                        })
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|pane, _, window, cx| {
                    if let Some(workspace) = pane.workspace.upgrade() {
                        window.defer(cx, move |window, cx| {
                            workspace
                                .update(cx, |workspace, cx| workspace.go_forward(window, cx).detach_and_log_err(cx))
                        })
                    }
                }),
            )
    }
}

impl ItemNavHistory {
    pub fn is_preview_item(&self) -> bool {
        self.history.0.lock().preview_item_ids.contains(&self.item.id())
    }

    pub fn push<D: 'static + Any + Send + Sync>(&mut self, data: Option<D>, row: Option<u32>, cx: &mut App) {
        if self.item.upgrade().is_some_and(|item| item.include_in_nav_history()) {
            let is_preview_item = self.is_preview_item();
            self.history.push(data, self.item.clone(), is_preview_item, row, cx);
        }
    }

    pub fn navigation_entry(&self, data: Option<Arc<dyn Any + Send + Sync>>) -> NavigationEntry {
        NavigationEntry { item: self.item.clone(), data, timestamp: 0, is_preview: self.is_preview_item(), row: None }
    }

    pub fn push_tag(&mut self, origin: Option<NavigationEntry>, target: Option<NavigationEntry>) {
        if let (Some(origin_entry), Some(target_entry)) = (origin, target) {
            self.history.push_tag(origin_entry, target_entry);
        }
    }
}

impl NavHistory {
    pub fn new(workspace: WeakEntity<Workspace>, next_timestamp: Arc<AtomicUsize>) -> NavHistory {
        NavHistory(Arc::new(Mutex::new(NavHistoryState {
            mode: NavigationMode::Normal,
            backward_stack: VecDeque::default(),
            forward_stack: VecDeque::default(),
            closed_stack: VecDeque::default(),
            tag_stack: VecDeque::default(),
            tag_stack_pos: Default::default(),
            paths_by_item: FxHashMap::default(),
            workspace,
            next_timestamp,
            preview_item_ids: FxHashSet::default(),
        })))
    }

    pub fn can_go_back(&self) -> bool {
        !self.0.lock().backward_stack.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.0.lock().forward_stack.is_empty()
    }

    /// Replaces one pane's preview tab, `old` with `new`, among the preview tabs of all
    /// panes sharing this history.
    fn set_preview_item(&self, old: Option<EntityId>, new: Option<EntityId>) {
        let mut state = self.0.lock();
        if let Some(old) = old {
            state.preview_item_ids.remove(&old);
        }
        if let Some(new) = new {
            state.preview_item_ids.insert(new);
        }
    }

    #[allow(clippy::type_complexity)]
    pub fn for_each_entry(&self, cx: &App, f: &mut dyn FnMut(&NavigationEntry, (ProjectPath, Option<PathBuf>))) {
        let borrowed_history = self.0.lock();
        borrowed_history
            .forward_stack
            .iter()
            .chain(borrowed_history.backward_stack.iter())
            .chain(borrowed_history.closed_stack.iter())
            .for_each(|entry| {
                if let Some(project_and_abs_path) = borrowed_history.paths_by_item.get(&entry.item.id()) {
                    f(entry, project_and_abs_path.clone());
                } else if let Some(item) = entry.item.upgrade()
                    && let Some(path) = item.project_path(cx)
                {
                    f(entry, (path, None));
                }
            })
    }

    pub fn set_mode(&mut self, mode: NavigationMode) {
        self.0.lock().mode = mode;
    }

    pub fn mode(&self) -> NavigationMode {
        self.0.lock().mode
    }

    pub fn disable(&mut self) {
        self.0.lock().mode = NavigationMode::Disabled;
    }

    pub fn enable(&mut self) {
        self.0.lock().mode = NavigationMode::Normal;
    }

    pub fn clear(&mut self, cx: &mut App) {
        let mut state = self.0.lock();

        if state.backward_stack.is_empty()
            && state.forward_stack.is_empty()
            && state.closed_stack.is_empty()
            && state.paths_by_item.is_empty()
            && state.tag_stack.is_empty()
        {
            return;
        }

        state.mode = NavigationMode::Normal;
        state.backward_stack.clear();
        state.forward_stack.clear();
        state.closed_stack.clear();
        state.paths_by_item.clear();
        state.tag_stack.clear();
        state.tag_stack_pos = 0;
        state.did_update(cx);
    }

    pub fn pop(&mut self, mode: NavigationMode, cx: &mut App) -> Option<NavigationEntry> {
        let mut state = self.0.lock();
        let entry = match mode {
            NavigationMode::Normal | NavigationMode::Disabled | NavigationMode::ClosingItem => {
                return None;
            }
            NavigationMode::GoingBack => &mut state.backward_stack,
            NavigationMode::GoingForward => &mut state.forward_stack,
            NavigationMode::ReopeningClosedItem => &mut state.closed_stack,
        }
        .pop_back();
        if entry.is_some() {
            state.did_update(cx);
        }
        entry
    }

    pub fn push<D: 'static + Any + Send + Sync>(
        &mut self,
        data: Option<D>,
        item: Arc<dyn WeakItemHandle + Send + Sync>,
        is_preview: bool,
        row: Option<u32>,
        cx: &mut App,
    ) {
        let state = &mut *self.0.lock();
        let new_item_id = item.id();

        let is_same_location = |entry: &NavigationEntry| entry.item.id() == new_item_id && entry.row == row;

        match state.mode {
            NavigationMode::Disabled => {}
            NavigationMode::Normal | NavigationMode::ReopeningClosedItem => {
                state.backward_stack.retain(|entry| !is_same_location(entry));

                if state.backward_stack.len() >= MAX_NAVIGATION_HISTORY_LEN {
                    state.backward_stack.pop_front();
                }
                state.backward_stack.push_back(NavigationEntry {
                    item,
                    data: data.map(|data| Arc::new(data) as Arc<dyn Any + Send + Sync>),
                    timestamp: state.next_timestamp.fetch_add(1, Ordering::SeqCst),
                    is_preview,
                    row,
                });
                state.forward_stack.clear();
            }
            NavigationMode::GoingBack => {
                state.forward_stack.retain(|entry| !is_same_location(entry));

                if state.forward_stack.len() >= MAX_NAVIGATION_HISTORY_LEN {
                    state.forward_stack.pop_front();
                }
                state.forward_stack.push_back(NavigationEntry {
                    item,
                    data: data.map(|data| Arc::new(data) as Arc<dyn Any + Send + Sync>),
                    timestamp: state.next_timestamp.fetch_add(1, Ordering::SeqCst),
                    is_preview,
                    row,
                });
            }
            NavigationMode::GoingForward => {
                state.backward_stack.retain(|entry| !is_same_location(entry));

                if state.backward_stack.len() >= MAX_NAVIGATION_HISTORY_LEN {
                    state.backward_stack.pop_front();
                }
                state.backward_stack.push_back(NavigationEntry {
                    item,
                    data: data.map(|data| Arc::new(data) as Arc<dyn Any + Send + Sync>),
                    timestamp: state.next_timestamp.fetch_add(1, Ordering::SeqCst),
                    is_preview,
                    row,
                });
            }
            NavigationMode::ClosingItem if is_preview => return,
            NavigationMode::ClosingItem => {
                if state.closed_stack.len() >= MAX_NAVIGATION_HISTORY_LEN {
                    state.closed_stack.pop_front();
                }
                state.closed_stack.push_back(NavigationEntry {
                    item,
                    data: data.map(|data| Arc::new(data) as Arc<dyn Any + Send + Sync>),
                    timestamp: state.next_timestamp.fetch_add(1, Ordering::SeqCst),
                    is_preview,
                    row,
                });
            }
        }
        state.did_update(cx);
    }

    pub fn remove_item(&mut self, item_id: EntityId) {
        let mut state = self.0.lock();
        state.paths_by_item.remove(&item_id);
        state.retain_entries(|id| id != item_id);
    }

    pub fn remove_items(&mut self, item_ids: &FxHashSet<EntityId>) {
        let mut state = self.0.lock();
        for item_id in item_ids {
            state.paths_by_item.remove(item_id);
        }
        state.retain_entries(|id| !item_ids.contains(&id));
    }

    pub fn rename_item(&mut self, item_id: EntityId, project_path: ProjectPath, abs_path: Option<PathBuf>) {
        let mut state = self.0.lock();
        let path_for_item = state.paths_by_item.get_mut(&item_id);
        if let Some(path_for_item) = path_for_item {
            path_for_item.0 = project_path;
            path_for_item.1 = abs_path;
        }
    }

    pub fn path_for_item(&self, item_id: EntityId) -> Option<(ProjectPath, Option<PathBuf>)> {
        self.0.lock().paths_by_item.get(&item_id).cloned()
    }

    pub fn push_tag(&mut self, origin: NavigationEntry, target: NavigationEntry) {
        let mut state = self.0.lock();
        let truncate_to = state.tag_stack_pos;
        state.tag_stack.truncate(truncate_to);
        state.tag_stack.push_back(TagStackEntry { origin, target });
        state.tag_stack_pos = state.tag_stack.len();
    }

    pub fn pop_tag(&mut self, mode: TagNavigationMode) -> Option<NavigationEntry> {
        let mut state = self.0.lock();
        match mode {
            TagNavigationMode::Older => {
                if state.tag_stack_pos > 0 {
                    state.tag_stack_pos -= 1;
                    state.tag_stack.get(state.tag_stack_pos).map(|e| e.origin.clone())
                } else {
                    None
                }
            }
            TagNavigationMode::Newer => {
                let entry = state.tag_stack.get(state.tag_stack_pos).map(|e| e.target.clone());
                if state.tag_stack_pos < state.tag_stack.len() {
                    state.tag_stack_pos += 1;
                }
                entry
            }
        }
    }
}

impl NavHistoryState {
    /// Redraws the workspace, whose title bar shows whether back and forward can go anywhere.
    pub fn did_update(&self, cx: &mut App) {
        if let Some(workspace) = self.workspace.upgrade() {
            cx.defer(move |cx| workspace.update(cx, |_, cx| cx.notify()));
        }
    }

    fn retain_entries(&mut self, retain: impl Fn(EntityId) -> bool) {
        self.backward_stack.retain(|entry| retain(entry.item.id()));
        self.forward_stack.retain(|entry| retain(entry.item.id()));
        self.closed_stack.retain(|entry| retain(entry.item.id()));
        // Keep the tag stack position pointing at the same entry.
        let old_position = self.tag_stack_pos;
        let mut index = 0;
        self.tag_stack.retain(|entry| {
            let keep = retain(entry.origin.item.id()) && retain(entry.target.item.id());
            if index < old_position && !keep {
                self.tag_stack_pos -= 1;
            }
            index += 1;
            keep
        });
    }
}

fn dirty_message_for(buffer_path: Option<ProjectPath>) -> String {
    let path = buffer_path.as_ref().and_then(|p| {
        let path = p.path.display();
        if path.is_empty() { None } else { Some(path) }
    });
    match path {
        Some(path) => {
            let path = truncate_and_remove_front(path, 80);
            format!("{} contains unsaved edits. Do you want to save it?", MarkdownInlineCode(path.as_str()))
        }
        None => "This buffer contains unsaved edits. Do you want to save it?".to_string(),
    }
}

pub fn tab_details(items: &[Box<dyn ItemHandle>], _window: &Window, cx: &App) -> Vec<usize> {
    disambiguate::compute_disambiguation_details(items, |item, detail| item.tab_content_text(detail, cx))
}

pub fn render_item_indicator(item: Box<dyn ItemHandle>, cx: &App) -> Option<Indicator> {
    let indicator_color = match (item.has_conflict(cx), item.is_dirty(cx)) {
        (true, _) => Color::Warning,
        (_, true) => Color::Accent,
        (false, false) => return None,
    };

    Some(Indicator::dot().color(indicator_color))
}

impl Render for DraggedTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui_font = font::ui_font().clone();
        let label = self.item.tab_content(
            TabContentParams {
                detail: Some(self.detail),
                selected: false,
                preview: false,
                deemphasized: false,
                max_title_len: None,
                truncate_title_middle: false,
            },
            window,
            cx,
        );
        let icon = self.item.tab_icon(window, cx).map(|icon| icon.size(IconSize::Small).color(Color::Muted));
        Tab::new("")
            .floating()
            .toggle_state(self.is_active)
            .children(icon)
            .child(label)
            .render(window, cx)
            .font(ui_font)
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::SQRT_2;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use gpui::EntityId;
    use gpui::StyleRefinement;
    use gpui::Styled;
    use gpui::WeakEntity;
    use gpui::px;
    use theme::built_in;

    use super::EmptyPaneHints;
    use super::NavHistory;
    use super::Pane;
    use super::TabDropSide;
    use super::drags_out_only_tab;
    use super::empty_pane_hints;
    use super::tab_drop_side;

    #[test]
    fn split_actions_move_by_default_and_reject_clone() {
        assert_eq!(super::SplitRight::default().mode, super::SplitMode::MovePane);
        let empty: super::SplitDown = serde_json::from_str(r#"{"mode":"EmptyPane"}"#).unwrap();
        assert_eq!(empty.mode, super::SplitMode::EmptyPane);
        serde_json::from_str::<super::SplitDown>(r#"{"mode":"ClonePane"}"#).unwrap_err();
    }

    #[test]
    fn test_island_style() {
        let colors = built_in::theme().colors();
        let mut styled = Pane::island_style(colors)(StyleRefinement::default());
        let style = styled.style();
        assert_eq!(style.background, Some(colors.editor_background.into()));
        assert_eq!(style.corner_radii.top_left, Some(crate::ISLAND_RADIUS.into()));
        assert_eq!(style.padding.top, Some(crate::ISLAND_INSET.into()));
    }

    #[test]
    fn test_island_corner_mask_style() {
        let colors = built_in::theme().colors();
        let style = Pane::island_corner_mask_style(colors)(StyleRefinement::default());
        assert_eq!(style.border_color, Some(colors.editor_background));
        assert_eq!(style.background, None);
        assert_eq!(style.border_widths.top, Some(crate::ISLAND_INSET.into()));
        assert_eq!(style.corner_radii.top_left, Some(crate::ISLAND_RADIUS.into()));
    }

    #[test]
    fn island_inset_covers_square_content_corners() {
        let inner = f32::from(crate::ISLAND_RADIUS - crate::ISLAND_INSET);
        assert!(inner * SQRT_2 <= f32::from(crate::ISLAND_RADIUS));
    }

    #[test]
    fn test_drags_out_only_tab() {
        assert!(drags_out_only_tab(true, 1));
        assert!(!drags_out_only_tab(true, 2));
        assert!(!drags_out_only_tab(false, 1));
        assert!(!drags_out_only_tab(false, 0));
    }

    #[test]
    fn test_empty_pane_hints() {
        let hints = empty_pane_hints(EmptyPaneHints::Files);
        let labels: Vec<_> = hints.iter().map(|(_, label, _)| *label).collect();
        assert_eq!(labels, ["Go to File", "Find Action", "Find in Files", "New File"]);
        assert!(hints[3].2.partial_eq(&crate::NewFile));

        let hints = empty_pane_hints(EmptyPaneHints::Terminal);
        let labels: Vec<_> = hints.iter().map(|(_, label, _)| *label).collect();
        assert_eq!(labels, ["New Terminal", "Find Action"]);
        assert!(hints[0].2.partial_eq(&crate::NewTerminal));
    }

    #[test]
    fn test_tab_drop_side() {
        assert_eq!(tab_drop_side(None, 2), Some(TabDropSide::Before));
        assert_eq!(tab_drop_side(Some(4), 2), Some(TabDropSide::Before));
        assert_eq!(tab_drop_side(Some(0), 2), Some(TabDropSide::After));
        assert_eq!(tab_drop_side(Some(2), 2), None);
    }

    #[test]
    fn test_shared_nav_history_tracks_each_panes_preview() {
        let history = NavHistory::new(WeakEntity::new_invalid(), Arc::new(AtomicUsize::new(0)));
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());

        let (left_preview, right_preview, next_left_preview) =
            (EntityId::from(1), EntityId::from(2), EntityId::from(3));
        history.set_preview_item(None, Some(left_preview));
        history.set_preview_item(None, Some(right_preview));
        // Replacing one pane's preview leaves the other pane's alone.
        history.set_preview_item(Some(left_preview), Some(next_left_preview));
        let preview_item_ids = history.0.lock().preview_item_ids.clone();
        assert!(!preview_item_ids.contains(&left_preview));
        assert!(preview_item_ids.contains(&right_preview));
        assert!(preview_item_ids.contains(&next_left_preview));

        history.set_preview_item(Some(right_preview), None);
        assert!(!history.0.lock().preview_item_ids.contains(&right_preview));
    }

    #[test]
    fn test_drop_target_style() {
        let colors = built_in::theme().colors();
        let style = Pane::drop_target_style(colors)(StyleRefinement::default().rounded(px(8.)));

        assert_eq!(style.border_color, Some(colors.drop_target_border()));
        assert_eq!(style.background, Some(colors.drop_target_background().into()));
        assert_eq!(style.border_widths.top, Some(px(1.).into()));
        assert_eq!(style.border_widths.left, Some(px(1.).into()));
        assert_eq!(style.corner_radii.top_left, Some(px(8.).into()));
    }
}
