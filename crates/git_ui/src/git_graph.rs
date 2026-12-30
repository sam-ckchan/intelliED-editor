use std::cell::Cell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::mem;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::OnceLock;

use anyhow::anyhow;
use ed_actions::buffer_search;
pub use ed_actions::git_graph::Open;
use ed_actions::mode::GitHistory;
use ed_actions::search::SelectNextMatch;
use ed_actions::search::SelectPreviousMatch;
use ed_actions::search::ToggleCaseSensitive;
use editor::Editor;
use editor::EditorEvent;
use editor::actions::Cancel;
use editor::actions::SelectAll;
use git::Oid;
use git::authors::Author;
use git::repository::Branch;
use git::repository::InitialGraphCommitData;
use git::repository::LogOrder;
use git::repository::LogSource;
use git::repository::ParentLink;
use git::repository::RepoPath;
use git::repository::SearchCommitArgs;
use git::repository::commit_hash_search_query;
use git_ui_core::copy_name::copy_name;
use git_ui_core::notifications::show_error_toast;
use gpui::Action;
use gpui::Anchor;
use gpui::AnyElement;
use gpui::AnyView;
use gpui::App;
use gpui::AppContext as _;
use gpui::Bounds;
use gpui::ClickEvent;
use gpui::ClipboardItem;
use gpui::DefiniteLength;
use gpui::DismissEvent;
use gpui::ElementId;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::Hsla;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::PathBuilder;
use gpui::Pixels;
use gpui::Point;
use gpui::ScrollStrategy;
use gpui::ScrollWheelEvent;
use gpui::SharedString;
use gpui::Subscription;
use gpui::Task;
use gpui::TextStyleRefinement;
use gpui::UniformListScrollHandle;
use gpui::WeakEntity;
use gpui::Window;
use gpui::actions;
use gpui::anchored;
use gpui::deferred;
use gpui::point;
use gpui::prelude::Context;
use gpui::prelude::FluentBuilder;
use gpui::prelude::InteractiveElement;
use gpui::prelude::IntoElement;
use gpui::prelude::ParentElement;
use gpui::prelude::Render;
use gpui::prelude::StatefulInteractiveElement;
use gpui::prelude::Styled;
use gpui::px;
use gpui::uniform_list;
use indexmap::IndexSet;
use language::LanguageRegistry;
use menu::SelectFirst;
use menu::SelectLast;
use menu::SelectNext;
use menu::SelectPrevious;
use picker::Picker;
use picker::PickerDelegate;
use project::ProjectPath;
use project::git_store::CommitDataState;
use project::git_store::GitGraphEvent;
use project::git_store::GitStore;
use project::git_store::GitStoreEvent;
use project::git_store::GraphDataResponse;
use project::git_store::Repository;
use project::git_store::RepositoryEvent;
use project::git_store::RepositoryId;
use rustc_hash::FxBuildHasher;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
use smallvec::SmallVec;
use smallvec::smallvec;
use time::OffsetDateTime;
use time::UtcOffset;
use time::format_description;
use time::format_description::BorrowedFormatItem;
use ui::Chip;
use ui::ColumnWidthConfig;
use ui::CommonAnimationExt as _;
use ui::ContextMenu;
use ui::HighlightedLabel;
use ui::ListItem;
use ui::ListItemSpacing;
use ui::PopoverMenu;
use ui::RedistributableColumnsState;
use ui::ScrollableHandle;
use ui::Table;
use ui::TableInteractionState;
use ui::TableResizeBehavior;
use ui::TintColor;
use ui::Tooltip;
use ui::bind_redistributable_columns;
use ui::prelude::ActiveTheme;
use ui::prelude::Button;
use ui::prelude::ButtonCommon;
use ui::prelude::ButtonStyle;
use ui::prelude::Clickable;
use ui::prelude::Color;
use ui::prelude::Disableable;
use ui::prelude::DynamicSpacing;
use ui::prelude::Icon;
use ui::prelude::IconButton;
use ui::prelude::IconName;
use ui::prelude::IconPosition;
use ui::prelude::IconSize;
use ui::prelude::Label;
use ui::prelude::LabelCommon;
use ui::prelude::LabelSize;
use ui::prelude::Rems;
use ui::prelude::TextSize;
use ui::prelude::Toggleable;
use ui::prelude::div;
use ui::prelude::h_flex;
use ui::prelude::rems;
use ui::prelude::v_flex;
use ui::redistribute_hidden_fractions;
use ui::render_redistributable_columns_resize_handles;
use ui::table_row::TableRow;
use util::ResultExt as _;
use workspace::ItemNavHistory;
use workspace::ModalView;
use workspace::Workspace;
use workspace::WorkspaceMode;
use workspace::item::Item;
use workspace::item::ItemEvent;
use workspace::item::ItemHandle;
use workspace::item::TabTooltipContent;

use crate::author_picker::AuthorPicker;
use crate::author_picker::filter_label;
use crate::branch_picker;
use crate::branch_tree::BranchTreeRow;
use crate::branch_tree::branch_tree_rows;
use crate::commit_actions;
use crate::commit_actions::BranchRef;
use crate::commit_actions::CommitTarget;
use crate::commit_context_menu::CheckoutRevision;
use crate::commit_context_menu::CherryPick;
use crate::commit_context_menu::CommitContextMenuData;
use crate::commit_context_menu::CompareWithLocal;
pub use crate::commit_context_menu::CopyCommitSha;
pub use crate::commit_context_menu::CopyCommitTag;
use crate::commit_context_menu::CreatePatch;
use crate::commit_context_menu::DropCommit;
use crate::commit_context_menu::FilterByUser;
use crate::commit_context_menu::GoToChildCommit;
use crate::commit_context_menu::GoToParentCommit;
use crate::commit_context_menu::NewBranch;
use crate::commit_context_menu::NewTag;
pub use crate::commit_context_menu::OpenCommitView;
use crate::commit_context_menu::PushUpToHere;
use crate::commit_context_menu::ResetCurrentBranchToHere;
use crate::commit_context_menu::RevertCommit;
use crate::commit_context_menu::UndoCommit;
use crate::commit_context_menu::branch_menu;
use crate::commit_context_menu::commit_context_menu;
use crate::commit_details_panel::CommitDetailsEvent;
use crate::commit_details_panel::CommitDetailsPanel;
use crate::commit_details_panel::CommitRange;
use crate::commit_details_panel::RangeEndRefs;
use crate::commit_details_panel::changed_file_row;
use crate::commit_details_panel::render_ref_label;
use crate::commit_view::CommitView;
use crate::commit_view::InitialFile;
use crate::commit_view::open_file_in_project;
use crate::create_tag_at_commit;
use crate::file_grouping::FileGrouping;
use crate::git_panel::GitPanel;
use crate::push_up_to::parse_unpushed;
use crate::push_up_to::push_up_to_here;
use crate::push_up_to::unpushed_args;
use crate::ref_labels::MainLine;
use crate::ref_labels::RefContext;
use crate::ref_labels::RefKind;
use crate::ref_labels::RefLabel;

const COMMIT_CIRCLE_RADIUS: Pixels = px(4.5);
const COMMIT_CIRCLE_STROKE_WIDTH: Pixels = px(1.5);
const COMMIT_CIRCLE_HALO_WIDTH: Pixels = px(2.0);
const LANE_WIDTH: Pixels = px(18.0);
const LEFT_PADDING: Pixels = px(12.0);
const LINE_WIDTH: Pixels = px(2.0);
const DASH: Pixels = px(3.0);
const DASH_GAP: Pixels = px(3.0);
const BRANCH_TREE_WIDTH: Pixels = px(240.0);
const COMMIT_TAG_LIST_WIDTH_IN_REMS: Rems = rems(10.);
const TABLE_COLUMN_COUNT: usize = 4;
/// Shows the short hash whole.
const COMMIT_HASH_MIN_WIDTH: Pixels = px(64.0);
const ROW_VERTICAL_PADDING: Pixels = px(4.0);

struct CommitTagPicker {
    picker: Entity<Picker<CommitTagPickerDelegate>>,
}

impl CommitTagPicker {
    fn new(tag_names: Vec<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let delegate = CommitTagPickerDelegate { picker: cx.entity().downgrade(), tag_names, selected_index: 0 };
        let picker = cx.new(|cx| {
            Picker::nonsearchable_uniform_list(delegate, window, cx).initial_width(COMMIT_TAG_LIST_WIDTH_IN_REMS)
        });
        Self { picker }
    }
}

impl EventEmitter<DismissEvent> for CommitTagPicker {}
impl ModalView for CommitTagPicker {}

impl Focusable for CommitTagPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl Render for CommitTagPicker {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().child(self.picker.clone())
    }
}

struct CommitTagPickerDelegate {
    picker: WeakEntity<CommitTagPicker>,
    tag_names: Vec<SharedString>,
    selected_index: usize,
}

impl PickerDelegate for CommitTagPickerDelegate {
    type ListItem = ListItem;

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        "Copy Tag".into()
    }

    fn match_count(&self) -> usize {
        self.tag_names.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn set_selected_index(&mut self, ix: usize, _window: &mut Window, _cx: &mut Context<Picker<Self>>) {
        self.selected_index = ix;
    }

    fn update_matches(&mut self, _query: String, _window: &mut Window, _cx: &mut Context<Picker<Self>>) -> Task<()> {
        Task::ready(())
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(tag_name) = self.tag_names.get(self.selected_index) {
            cx.write_to_clipboard(ClipboardItem::new_string(tag_name.to_string()));
        }
        self.dismissed(window, cx);
    }

    fn dismissed(&mut self, _window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.picker.update(cx, |_this, cx| cx.emit(DismissEvent)).ok();
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        Some(
            ListItem::new(ix)
                .inset(true)
                .spacing(ListItemSpacing::Sparse)
                .toggle_state(selected)
                .child(Label::new(self.tag_names.get(ix)?.clone())),
        )
    }
}

enum QueryState {
    Pending(SharedString),
    Confirmed((SharedString, Task<()>)),
    Empty,
}

impl QueryState {
    fn next_state(&mut self) {
        if let Self::Confirmed((query, _)) = self {
            *self = Self::Pending(mem::take(query))
        };
    }
}

struct SearchState {
    /// The search row is hidden until opened with `cmd-f`.
    shown: bool,
    case_sensitive: bool,
    editor: Entity<Editor>,
    state: QueryState,
    matches: IndexSet<Oid, FxBuildHasher>,
    selected_index: Option<usize>,
}

impl SearchState {
    fn confirmed_query(&self) -> Option<&str> {
        match &self.state {
            QueryState::Confirmed((query, _)) => Some(query.as_str()),
            _ => None,
        }
    }
}

/// Byte ranges of non-overlapping `query` occurrences in `text`, matching what
/// `git log --grep --fixed-strings` searched for.
pub(crate) fn search_match_ranges(text: &str, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return text.match_indices(query).map(|(start, matched)| start..start + matched.len()).collect();
    }

    let mut ranges = Vec::new();
    let mut start = 0;
    while let Some(rest) = text.get(start..).filter(|rest| !rest.is_empty()) {
        if let Some(len) = case_insensitive_prefix_len(rest, query) {
            ranges.push(start..start + len);
            start += len;
        } else {
            start += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    ranges
}

/// Byte length of the prefix of `haystack` that equals `needle` ignoring case.
fn case_insensitive_prefix_len(haystack: &str, needle: &str) -> Option<usize> {
    let mut haystack_chars = haystack.char_indices();
    for needle_char in needle.chars() {
        let (_, haystack_char) = haystack_chars.next()?;
        if !haystack_char.to_lowercase().eq(needle_char.to_lowercase()) {
            return None;
        }
    }
    Some(haystack_chars.next().map_or(haystack.len(), |(index, _)| index))
}

/// Highlighted prefix of a displayed `sha` when `query` was a commit hash search.
fn commit_hash_match_range(sha: &str, query: &str) -> Option<Range<usize>> {
    let hash_query = commit_hash_search_query(query)?;
    let len = hash_query.len().min(sha.len());
    sha.get(..len)?.eq_ignore_ascii_case(&hash_query[..len]).then_some(0..len)
}

actions!(
    git_graph,
    [
        /// Focuses the search field.
        FocusSearch,
        /// Focuses the next git graph tab stop.
        FocusNextTabStop,
        /// Focuses the previous git graph tab stop.
        FocusPreviousTabStop,
        /// Selects a commit half a page above the current selection.
        ScrollUp,
        /// Selects a commit half a page below the current selection.
        ScrollDown,
        /// Groups the selected commit's changed files by module, by folder or not at all, in turn.
        ToggleChangedFilesView,
        /// Rereads the repository's refs and reloads the commits.
        Refresh,
        /// Extends the selection to the commit above, for a combined diff.
        ExtendSelectionUp,
        /// Extends the selection to the commit below, for a combined diff.
        ExtendSelectionDown,
        /// Opens the combined diff of the selected range.
        OpenRangeDiff,
    ]
);

/// Opens the Git Graph Tab at a specific commit.
#[derive(Clone, PartialEq, serde::Deserialize, gpui::Action)]
#[action(namespace = git_graph)]
pub struct OpenAtCommit {
    pub sha: String,
    /// The commit's repository; the active repository when omitted.
    #[serde(default)]
    pub repo_id: Option<u64>,
}

fn timestamp_format() -> &'static [BorrowedFormatItem<'static>] {
    static FORMAT: OnceLock<Vec<BorrowedFormatItem<'static>>> = OnceLock::new();
    FORMAT.get_or_init(|| {
        format_description::parse("[day] [month repr:short] [year] [hour]:[minute]").unwrap_or_default()
    })
}

pub(crate) fn format_timestamp(timestamp: i64) -> String {
    let Ok(datetime) = OffsetDateTime::from_unix_timestamp(timestamp) else {
        return "Unknown".to_string();
    };

    let local_offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let local_datetime = datetime.to_offset(local_offset);

    local_datetime.format(timestamp_format()).unwrap_or_default()
}

/// The theme's accents a line without a branch label takes turns in; the rest are label colours.
const UNLABELED_LINE_COLORS: u32 = 4;

/// Painted in this order. The colour of a branch comes from `RefKind`, as that of its label does.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum LineColor {
    /// A line no branch points at, such as a merged branch that was deleted.
    Accent(u32),
    /// A line of other branches.
    Branch(RefKind),
    /// The line of the branch that the log is about: only it and its upstream colour it.
    Main(MainLine),
}

impl LineColor {
    fn resolve(self, refs: &RefContext, cx: &App) -> Hsla {
        match self {
            LineColor::Accent(index) => cx.theme().accents().color_for_index(index),
            LineColor::Branch(kind) => kind.color(cx),
            LineColor::Main(line) => refs.main_line_kind(line).color(cx),
        }
    }
}

#[derive(Debug)]
enum LaneState {
    Empty,
    Active {
        child: Oid,
        parent: Oid,
        is_direct: bool,
        color: Option<LineColor>,
        starting_row: usize,
        starting_col: usize,
        destination_column: Option<usize>,
        segments: SmallVec<[CommitLineSegment; 1]>,
    },
}

impl LaneState {
    fn take_commit_lines(
        &mut self,
        ending_row: usize,
        lane_column: usize,
        parent_column: usize,
        parent_color: LineColor,
    ) -> Option<CommitLine> {
        let state = mem::replace(self, LaneState::Empty);

        match state {
            LaneState::Active {
                #[allow(unused_variables)]
                parent,
                #[allow(unused_variables)]
                child,
                is_direct,
                color,
                starting_row,
                starting_col,
                destination_column,
                mut segments,
            } => {
                let final_destination = destination_column.unwrap_or(parent_column);
                let final_color = color.unwrap_or(parent_color);

                Some(CommitLine {
                    child_column: starting_col,
                    full_interval: starting_row..ending_row,
                    color: final_color,
                    is_direct,
                    segments: {
                        match segments.last_mut() {
                            Some(CommitLineSegment::Straight { to_row }) if *to_row == usize::MAX => {
                                if final_destination != lane_column {
                                    *to_row = ending_row - 1;

                                    let curved_line = CommitLineSegment::Curve {
                                        to_column: final_destination,
                                        on_row: ending_row,
                                        curve_kind: CurveKind::Checkout,
                                    };

                                    if *to_row == starting_row {
                                        let last_index = segments.len() - 1;
                                        segments[last_index] = curved_line;
                                    } else {
                                        segments.push(curved_line);
                                    }
                                } else {
                                    *to_row = ending_row;
                                }
                            }
                            Some(CommitLineSegment::Curve { on_row, to_column, curve_kind })
                                if *on_row == usize::MAX =>
                            {
                                if *to_column == usize::MAX {
                                    *to_column = final_destination;
                                }
                                if matches!(curve_kind, CurveKind::Merge) {
                                    *on_row = starting_row + 1;
                                    if *on_row < ending_row {
                                        if *to_column != final_destination {
                                            segments.push(CommitLineSegment::Straight { to_row: ending_row - 1 });
                                            segments.push(CommitLineSegment::Curve {
                                                to_column: final_destination,
                                                on_row: ending_row,
                                                curve_kind: CurveKind::Checkout,
                                            });
                                        } else {
                                            segments.push(CommitLineSegment::Straight { to_row: ending_row });
                                        }
                                    } else if *to_column != final_destination {
                                        segments.push(CommitLineSegment::Curve {
                                            to_column: final_destination,
                                            on_row: ending_row,
                                            curve_kind: CurveKind::Checkout,
                                        });
                                    }
                                } else {
                                    *on_row = ending_row;
                                    if *to_column != final_destination {
                                        segments.push(CommitLineSegment::Straight { to_row: ending_row });
                                        segments.push(CommitLineSegment::Curve {
                                            to_column: final_destination,
                                            on_row: ending_row,
                                            curve_kind: CurveKind::Checkout,
                                        });
                                    }
                                }
                            }
                            Some(CommitLineSegment::Curve { on_row, to_column, .. }) => {
                                if *on_row < ending_row {
                                    if *to_column != final_destination {
                                        segments.push(CommitLineSegment::Straight { to_row: ending_row - 1 });
                                        segments.push(CommitLineSegment::Curve {
                                            to_column: final_destination,
                                            on_row: ending_row,
                                            curve_kind: CurveKind::Checkout,
                                        });
                                    } else {
                                        segments.push(CommitLineSegment::Straight { to_row: ending_row });
                                    }
                                } else if *to_column != final_destination {
                                    segments.push(CommitLineSegment::Curve {
                                        to_column: final_destination,
                                        on_row: ending_row,
                                        curve_kind: CurveKind::Checkout,
                                    });
                                }
                            }
                            _ => {}
                        }

                        segments
                    },
                })
            }
            LaneState::Empty => None,
        }
    }

    const fn is_empty(&self) -> bool {
        match self {
            LaneState::Empty => true,
            LaneState::Active { .. } => false,
        }
    }
}

struct CommitEntry {
    data: Arc<InitialGraphCommitData>,
    lane: usize,
    color: LineColor,
}

type ActiveLaneIdx = usize;

enum AllCommitCount {
    NotLoaded,
    Loading(usize),
    FullyLoaded(usize),
}

#[derive(Debug)]
enum CurveKind {
    Merge,
    Checkout,
}

#[derive(Debug)]
enum CommitLineSegment {
    Straight { to_row: usize },
    Curve { to_column: usize, on_row: usize, curve_kind: CurveKind },
}

#[derive(Debug)]
struct CommitLine {
    child_column: usize,
    full_interval: Range<usize>,
    color: LineColor,
    /// Dashed if not, as commits between its ends are left out.
    is_direct: bool,
    segments: SmallVec<[CommitLineSegment; 1]>,
}

impl CommitLine {
    fn get_first_visible_segment_idx(&self, first_visible_row: usize) -> Option<(usize, usize)> {
        if first_visible_row > self.full_interval.end {
            return None;
        } else if first_visible_row <= self.full_interval.start {
            return Some((0, self.child_column));
        }

        let mut current_column = self.child_column;

        for (idx, segment) in self.segments.iter().enumerate() {
            match segment {
                CommitLineSegment::Straight { to_row } => {
                    if *to_row >= first_visible_row {
                        return Some((idx, current_column));
                    }
                }
                CommitLineSegment::Curve { to_column, on_row, .. } => {
                    if *on_row >= first_visible_row {
                        return Some((idx, current_column));
                    }
                    current_column = *to_column;
                }
            }
        }

        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CommitLineKey {
    child: Oid,
    parent: Oid,
}

struct GraphData {
    refs: RefContext,
    /// Of the whole log, when only some of its commits are shown.
    fixed_colors: Option<FxHashMap<Oid, LineColor>>,
    lane_states: SmallVec<[LaneState; 8]>,
    parent_to_lanes: FxHashMap<Oid, SmallVec<[usize; 1]>>,
    next_accent: u32,
    commits: Vec<Rc<CommitEntry>>,
    max_commit_count: AllCommitCount,
    max_lanes: usize,
    lines: Vec<Rc<CommitLine>>,
    active_commit_lines: FxHashMap<CommitLineKey, usize>,
    active_commit_lines_by_parent: FxHashMap<Oid, SmallVec<[usize; 1]>>,
}

impl GraphData {
    fn new() -> Self {
        GraphData {
            refs: RefContext::default(),
            fixed_colors: None,
            lane_states: SmallVec::default(),
            parent_to_lanes: FxHashMap::default(),
            next_accent: 0,
            commits: Vec::default(),
            max_commit_count: AllCommitCount::NotLoaded,
            max_lanes: 0,
            lines: Vec::default(),
            active_commit_lines: FxHashMap::default(),
            active_commit_lines_by_parent: FxHashMap::default(),
        }
    }

    fn clear(&mut self) {
        self.lane_states.clear();
        self.parent_to_lanes.clear();
        self.commits.clear();
        self.lines.clear();
        self.active_commit_lines.clear();
        self.active_commit_lines_by_parent.clear();
        self.next_accent = 0;
        self.max_commit_count = AllCommitCount::NotLoaded;
        self.max_lanes = 0;
    }

    fn first_empty_lane_idx(&mut self) -> ActiveLaneIdx {
        self.lane_states.iter().position(LaneState::is_empty).unwrap_or_else(|| {
            self.lane_states.push(LaneState::Empty);
            self.lane_states.len() - 1
        })
    }

    /// A line takes the colour of the last branch label above it. On the main line that is only its
    /// lead or the lead's upstream, and where lines meet it goes on in its colour, the lead's first.
    fn commit_color(&mut self, commit: &InitialGraphCommitData, lane: ActiveLaneIdx) -> LineColor {
        if let Some(color) = self.fixed_colors.as_ref().and_then(|colors| colors.get(&commit.sha)) {
            return *color;
        }
        let labels = self.refs.labels(&commit.ref_names);
        if let Some(line) = self.refs.main_line(&labels) {
            return LineColor::Main(line);
        }
        let lane_color = |lane: usize| match self.lane_states.get(lane) {
            Some(LaneState::Active { color, .. }) => *color,
            _ => None,
        };
        let meeting = self.parent_to_lanes.get(&commit.sha).into_iter().flatten();
        let main = meeting.filter_map(|lane| lane_color(*lane)).filter(|color| matches!(color, LineColor::Main(_)));
        if let Some(main) = main.max() {
            return main;
        }
        let label = labels.into_iter().find(|label| label.kind() != RefKind::Tag);
        label.map(|label| LineColor::Branch(label.kind())).or_else(|| lane_color(lane)).unwrap_or_else(|| {
            let accent = self.next_accent;
            self.next_accent = (accent + 1) % UNLABELED_LINE_COLORS;
            LineColor::Accent(accent)
        })
    }

    /// Colours the commits anew if they are about another branch, or a branch changed.
    fn set_refs(&mut self, refs: RefContext) {
        if self.refs == refs {
            return;
        }
        self.refs = refs;
        self.color_again();
    }

    fn set_fixed_colors(&mut self, colors: FxHashMap<Oid, LineColor>) {
        self.fixed_colors = Some(colors);
        self.color_again();
    }

    fn color_again(&mut self) {
        if self.commits.is_empty() {
            return;
        }
        let commits: Vec<_> = self.commits.iter().map(|commit| commit.data.clone()).collect();
        let count = mem::replace(&mut self.max_commit_count, AllCommitCount::NotLoaded);
        self.clear();
        self.add_commits(&commits);
        self.max_commit_count = count;
    }

    fn add_commits(&mut self, commits: &[Arc<InitialGraphCommitData>]) {
        self.commits.reserve(commits.len());
        self.lines.reserve(commits.len() / 2);

        for commit in commits {
            let commit_row = self.commits.len();

            let commit_lane = self.parent_to_lanes.get(&commit.sha).and_then(|lanes| lanes.iter().min().copied());

            let commit_lane = commit_lane.unwrap_or_else(|| self.first_empty_lane_idx());

            let commit_color = self.commit_color(commit, commit_lane);

            if let Some(lanes) = self.parent_to_lanes.remove(&commit.sha) {
                for lane_column in lanes {
                    let state = &mut self.lane_states[lane_column];

                    if let LaneState::Active { starting_row, segments, .. } = state
                        && let Some(CommitLineSegment::Curve { to_column, curve_kind: CurveKind::Merge, .. }) =
                            segments.first_mut()
                    {
                        let curve_row = *starting_row + 1;
                        let would_overlap = if lane_column != commit_lane && curve_row < commit_row {
                            self.commits[curve_row..commit_row].iter().any(|c| c.lane == commit_lane)
                        } else {
                            false
                        };

                        if would_overlap {
                            *to_column = lane_column;
                        }
                    }

                    if let Some(commit_line) =
                        state.take_commit_lines(commit_row, lane_column, commit_lane, commit_color)
                    {
                        self.lines.push(Rc::new(commit_line));
                    }
                }
            }

            commit.links().enumerate().for_each(|(parent_idx, ParentLink { parent, is_direct })| {
                if parent_idx == 0 {
                    self.lane_states[commit_lane] = LaneState::Active {
                        parent,
                        is_direct,
                        child: commit.sha,
                        color: Some(commit_color),
                        starting_col: commit_lane,
                        starting_row: commit_row,
                        destination_column: None,
                        segments: smallvec![CommitLineSegment::Straight { to_row: usize::MAX }],
                    };

                    self.parent_to_lanes.entry(parent).or_default().push(commit_lane);
                } else {
                    let new_lane = self.first_empty_lane_idx();

                    self.lane_states[new_lane] = LaneState::Active {
                        parent,
                        is_direct,
                        child: commit.sha,
                        color: None,
                        starting_col: commit_lane,
                        starting_row: commit_row,
                        destination_column: None,
                        segments: smallvec![CommitLineSegment::Curve {
                            to_column: usize::MAX,
                            on_row: usize::MAX,
                            curve_kind: CurveKind::Merge,
                        },],
                    };

                    self.parent_to_lanes.entry(parent).or_default().push(new_lane);
                }
            });

            self.max_lanes = self.max_lanes.max(self.lane_states.len());

            self.commits.push(Rc::new(CommitEntry { data: commit.clone(), lane: commit_lane, color: commit_color }));
        }

        self.max_commit_count = AllCommitCount::Loading(self.commits.len());
    }
}

/// The colour that each commit has in the whole log.
fn line_colors(refs: RefContext, commits: &[Arc<InitialGraphCommitData>]) -> FxHashMap<Oid, LineColor> {
    let mut graph = GraphData::new();
    graph.refs = refs;
    graph.add_commits(commits);
    graph.commits.iter().map(|commit| (commit.data.sha, commit.color)).collect()
}

/// The dashes of a line, as distances from its start. Those that end before `from` are left out, in
/// whole periods, so the others stay where they are while scrolling.
fn dashes(length: Pixels, from: Pixels) -> impl Iterator<Item = (Pixels, Pixels)> {
    let period = DASH + DASH_GAP;
    let skipped = (from / period).floor().max(0.) as usize;
    (skipped..).map(move |index| period * index as f32).take_while(move |start| *start < length).map(move |start| {
        let end = (start + DASH).min(length);
        (start, end)
    })
}

/// Draws a horizontal or vertical line. Not `PathBuilder::dash_array`: lyon panics measuring a path
/// with empty parts, which these lines have.
fn draw_straight(
    builder: &mut PathBuilder,
    start: Point<Pixels>,
    end: Point<Pixels>,
    is_dashed: bool,
    visible: Bounds<Pixels>,
) {
    if !is_dashed {
        builder.move_to(start);
        builder.line_to(end);
        return;
    }
    if start.x == end.x {
        let end_y = end.y.min(visible.bottom());
        for (from, to) in dashes(end_y - start.y, visible.top() - start.y) {
            builder.move_to(point(start.x, start.y + from));
            builder.line_to(point(start.x, start.y + to));
        }
    } else {
        let direction = if end.x > start.x { 1. } else { -1. };
        for (from, to) in dashes((end.x - start.x).abs(), px(0.)) {
            builder.move_to(point(start.x + from * direction, start.y));
            builder.line_to(point(start.x + to * direction, start.y));
        }
    }
}

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut workspace::Workspace, window, cx| {
        // Git History follows the folder picked in the title bar while shown.
        if let Some(window) = window {
            let git_store = workspace.project().read(cx).git_store().clone();
            cx.subscribe_in(&git_store, window, |workspace, _, event, window, cx| {
                if let GitStoreEvent::ActiveRepositoryChanged(Some(_)) = event
                    && workspace.mode() == WorkspaceMode::GitHistory
                {
                    show_active_repository_history(workspace, window, cx);
                }
            })
            .detach();
        }

        workspace.register_action(|workspace, _: &GitHistory, window, cx| {
            show_active_repository_history(workspace, window, cx);
        });
        workspace.register_action_renderer(|div, workspace, window, cx| {
            div.when_some(resolve_file_history_target(workspace, window, cx), |div, (repo_id, log_source)| {
                let git_store = workspace.project().read(cx).git_store().clone();
                let workspace = workspace.weak_handle();

                div.on_action(move |_: &git::FileHistory, window, cx| {
                    let git_store = git_store.clone();
                    workspace
                        .update(cx, |workspace, cx| {
                            open_or_reuse_graph(workspace, repo_id, git_store, log_source.clone(), None, window, cx);
                        })
                        .ok();
                })
            })
            .when(workspace.project().read(cx).active_repository(cx).is_some(), |div| {
                let workspace = workspace.weak_handle();

                div.on_action({
                    let workspace = workspace.clone();
                    move |_: &Open, window, cx| {
                        workspace
                            .update(cx, |workspace, cx| {
                                let Some(repo) = workspace.project().read(cx).active_repository(cx) else {
                                    return;
                                };
                                let selected_repo_id = repo.read(cx).id;

                                let git_store = workspace.project().read(cx).git_store().clone();
                                open_or_reuse_graph(
                                    workspace,
                                    selected_repo_id,
                                    git_store,
                                    LogSource::All,
                                    None,
                                    window,
                                    cx,
                                );
                            })
                            .ok();
                    }
                })
                .on_action(move |action: &OpenAtCommit, window, cx| {
                    let sha = action.sha.clone();
                    let requested_repo_id = action.repo_id.map(RepositoryId);
                    workspace
                        .update(cx, |workspace, cx| {
                            let active_repo_id =
                                workspace.project().read(cx).active_repository(cx).map(|repo| repo.read(cx).id);
                            let Some(selected_repo_id) = commit_graph_repo(requested_repo_id, active_repo_id) else {
                                return;
                            };

                            let git_store = workspace.project().read(cx).git_store().clone();
                            open_or_reuse_graph(
                                workspace,
                                selected_repo_id,
                                git_store,
                                LogSource::All,
                                Some(sha),
                                window,
                                cx,
                            );
                        })
                        .ok();
                })
            })
        });
    })
    .detach();
}

/// Resolves a `git::FileHistory` target from a known project path (used by
/// callers like `project_panel` that own a focused selection but cannot be
/// referenced from this module due to dependency direction).
pub fn resolve_file_history_target_from_project_path(
    workspace: &Workspace,
    project_path: &ProjectPath,
    cx: &App,
) -> Option<(RepositoryId, LogSource)> {
    let git_store = workspace.project().read(cx).git_store();
    let (repo, repo_path) = git_store.read(cx).repository_and_path_for_project_path(project_path, cx)?;
    let log_source = if repo_path.is_empty() { LogSource::All } else { LogSource::Path(repo_path) };
    Some((repo.read(cx).id, log_source))
}

fn resolve_file_history_target(workspace: &Workspace, window: &Window, cx: &App) -> Option<(RepositoryId, LogSource)> {
    if let Some(panel) = workspace.panel::<GitPanel>(cx)
        && panel.read(cx).focus_handle(cx).contains_focused(window, cx)
        && let Some((repository, repo_path)) = panel.read(cx).selected_file_history_target()
    {
        return Some((repository.read(cx).id, LogSource::Path(repo_path)));
    }

    let editor = workspace.active_item_as::<Editor>(cx)?;

    let file = editor.read(cx).file_at(editor.read(cx).selections.newest_anchor().head(), cx)?;
    let project_path = ProjectPath { worktree_id: file.worktree_id(cx), path: file.path().clone() };

    let git_store = workspace.project().read(cx).git_store();
    let (repo, repo_path) = git_store.read(cx).repository_and_path_for_project_path(&project_path, cx)?;
    Some((repo.read(cx).id, LogSource::Path(repo_path)))
}

/// Switches to Git History for the active repository: keeps the active history
/// tab if it belongs to that repository, otherwise shows its graph.
pub fn show_active_repository_history(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let project = workspace.project().read(cx);
    let active_repo_id = project.active_repository(cx).map(|repo| repo.read(cx).id);
    let git_store = project.git_store().clone();
    let shown_repo_id =
        workspace.git_history_pane().read(cx).active_item().and_then(|item| history_item_repo_id(item.as_ref(), cx));

    if let Some(repo_id) = graph_repo_to_show(active_repo_id, shown_repo_id) {
        open_or_reuse_graph(workspace, repo_id, git_store, LogSource::All, None, window, cx);
    } else if !workspace.git_history_is_empty(cx) {
        workspace.set_mode(WorkspaceMode::GitHistory, window, cx);
    }
}

/// The repository whose graph must be shown so Git History matches the active
/// repository, or `None` when the active history tab already shows it.
fn graph_repo_to_show(
    active_repo_id: Option<RepositoryId>,
    shown_repo_id: Option<RepositoryId>,
) -> Option<RepositoryId> {
    active_repo_id.filter(|active_repo_id| shown_repo_id != Some(*active_repo_id))
}

/// The repository whose graph shows a commit: its own when known, otherwise
/// the active one (e.g. a keybinding with only a sha).
fn commit_graph_repo(
    requested_repo_id: Option<RepositoryId>,
    active_repo_id: Option<RepositoryId>,
) -> Option<RepositoryId> {
    requested_repo_id.or(active_repo_id)
}

/// The repository a history tab belongs to: a graph's own, otherwise that of
/// the commit in its sidebar (commit views, revisions and their previews).
fn history_item_repo_id(item: &dyn ItemHandle, cx: &App) -> Option<RepositoryId> {
    if let Some(graph) = item.downcast::<GitGraph>() {
        return Some(graph.read(cx).repo_id);
    }
    let details = item.side_card(cx)?.downcast::<CommitDetailsPanel>().ok()?;
    details.read(cx).repository_id(cx)
}

/// Shows the git graph for `repo_id` and `log_source` in the git history
/// pane, reusing an open one, and switches the window to Git History mode.
pub fn open_or_reuse_graph(
    workspace: &mut Workspace,
    repo_id: RepositoryId,
    git_store: Entity<GitStore>,
    log_source: LogSource,
    sha: Option<String>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    // Reuse the graph in whichever history pane holds it.
    let existing = workspace.git_history_panes().into_iter().find_map(|pane| {
        let graph = pane.read(cx).items_of_type::<GitGraph>().find(|graph| {
            let graph = graph.read(cx);
            graph.repo_id == repo_id && graph.log_source == log_source
        })?;
        Some((pane.clone(), graph))
    });

    let git_graph = if let Some((pane, existing)) = existing {
        workspace.set_active_git_history_pane(&pane, window, cx);
        pane.update(cx, |pane, cx| {
            if let Some(ix) = pane.index_for_item(&existing) {
                pane.activate_item(ix, true, true, window, cx);
            }
        });
        existing
    } else {
        let workspace_handle = workspace.weak_handle();
        let languages = workspace.project().read(cx).languages().clone();
        let git_graph =
            cx.new(|cx| GitGraph::new(repo_id, git_store, workspace_handle, languages, Some(log_source), window, cx));
        // The repository-wide graph is always the first tab.
        let destination = is_repository_graph(&git_graph.read(cx).log_source).then_some(0);
        let pane = workspace.git_history_pane().clone();
        pane.update(cx, |pane, cx| pane.add_item(Box::new(git_graph.clone()), true, true, destination, window, cx));
        git_graph
    };
    workspace.set_mode(WorkspaceMode::GitHistory, window, cx);

    if let Some(sha) = sha {
        cx.defer(move |cx| {
            git_graph.update(cx, |graph, cx| {
                // The commit may not be on the filtered branch, or by someone else.
                graph.set_branch_filter(None, cx);
                graph.set_author_filter(Vec::new(), cx);
                graph.select_commit_by_sha(sha.as_str(), cx);
            });
        });
    }
}

/// Adds a tab to the Git tool window with the commits a pull brought in, leaving the focus in
/// the editor when it is there.
pub(crate) fn open_update_graph(
    workspace: &mut Workspace,
    repo_id: RepositoryId,
    commits: LogSource,
    title: SharedString,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let handle = workspace.weak_handle();
    let project = workspace.project().read(cx);
    let (git_store, languages) = (project.git_store().clone(), project.languages().clone());
    // The log stays one click away, also when it wasn't open yet.
    let has_log = workspace.git_history_panes().into_iter().any(|pane| {
        pane.read(cx).items_of_type::<GitGraph>().any(|graph| {
            let graph = graph.read(cx);
            graph.repo_id == repo_id && is_repository_graph(&graph.log_source)
        })
    });
    let mut new_graph = |source: LogSource, cx: &mut Context<Workspace>| {
        cx.new(|cx| {
            GitGraph::new(repo_id, git_store.clone(), handle.clone(), languages.clone(), Some(source), window, cx)
        })
    };
    let log = (!has_log).then(|| new_graph(LogSource::All, cx));
    let graph = new_graph(commits, cx);
    graph.update(cx, |graph, _| graph.title = Some(title));

    let pane = workspace.git_history_pane().clone();
    pane.update(cx, |pane, cx| {
        let focus = pane.has_focus(window, cx);
        if let Some(log) = log {
            pane.add_item(Box::new(log), false, false, Some(0), window, cx);
        }
        pane.add_item(Box::new(graph), focus, focus, None, window, cx);
    });
    workspace.show_git_tool_window(window, cx);
}

/// The commits a graph of `log_source` loads: one branch's when the
/// repository graph is filtered to it, and only those of `authors` if there are any.
fn graph_data_source(log_source: &LogSource, branch_filter: Option<&SharedString>, authors: &[Author]) -> LogSource {
    let source = match branch_filter {
        Some(ref_name) if is_repository_graph(log_source) => LogSource::Branch(ref_name.clone()),
        _ => log_source.clone(),
    };
    if authors.is_empty() {
        source
    } else {
        LogSource::ByAuthors { source: Arc::new(source), authors: authors.to_vec() }
    }
}

/// The branch filter left after the branch list changed: dropped when its
/// branch no longer exists.
fn kept_branch_filter(branch_filter: Option<SharedString>, branches: &[Branch]) -> Option<SharedString> {
    branch_filter.filter(|ref_name| branches.iter().any(|branch| branch.ref_name == *ref_name))
}

/// The branch Update acts on: the one the log is limited to, for a remote branch the local one that
/// tracks it, and otherwise the checked-out one.
fn update_target<'a>(filter: Option<&SharedString>, branches: &'a [Branch]) -> Option<&'a Branch> {
    let head = branches.iter().find(|branch| branch.is_head);
    let Some(filter) = filter else {
        return head;
    };
    let tracks = |branch: &&Branch| branch.upstream.as_ref().is_some_and(|upstream| upstream.ref_name == *filter);
    branches
        .iter()
        .find(|branch| branch.ref_name == *filter && !branch.is_remote())
        .or_else(|| head.filter(tracks))
        .or_else(|| branches.iter().find(tracks))
}

fn update_tooltip(branch: Option<&Branch>, filter: Option<&SharedString>, rebasing: bool) -> String {
    match (branch, filter) {
        _ if rebasing => "Finish the rebase first".to_string(),
        (Some(branch), _) if branch.is_head => format!("Update {} (Pull with Rebase)", branch.name()),
        (Some(branch), _) => format!("Update {} (Fast-Forward)", branch.name()),
        (None, Some(filter)) => format!("No local branch tracks {}", branch_filter_label(filter)),
        (None, None) => "No branch is checked out".to_string(),
    }
}

/// The widths of the graph, description, author, date and commit columns. A file history has no graph.
const fn default_column_fractions(is_path_history: bool) -> &'static [f32] {
    if is_path_history { &[0.65, 0.13, 0.15, 0.07] } else { &[0.10, 0.57, 0.12, 0.14, 0.07] }
}

/// The branch filter after a click on `clicked` in the branches tree: that
/// branch, or all branches when it was already the filter.
fn toggled_branch_filter(current: Option<&SharedString>, clicked: &SharedString) -> Option<SharedString> {
    (current != Some(clicked)).then(|| clicked.clone())
}

fn render_branch_tree_row(
    ix: usize,
    row: &BranchTreeRow,
    selected: Option<&SharedString>,
    refs: &RefContext,
    graph: WeakEntity<GitGraph>,
    cx: &App,
) -> AnyElement {
    let icon = |name: IconName, color: Color| Icon::new(name).size(IconSize::Small).color(color).into_any_element();
    // On its own background in a selected row, which would swallow some of the colours.
    let branch_icon = |ref_name: &SharedString, selected: bool| {
        let color = refs.branch_kind(branch_filter_label(ref_name)).color(cx);
        div()
            .flex_none()
            .rounded_xs()
            .when(selected, |this| this.bg(cx.theme().colors().panel_background))
            .child(icon(IconName::GitBranch, Color::Custom(color)))
            .into_any_element()
    };
    let filter_on_click = |ref_name: &SharedString| {
        let ref_name = ref_name.clone();
        let graph = graph.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            graph
                .update(cx, |graph, cx| {
                    let filter = toggled_branch_filter(graph.branch_filter.as_ref(), &ref_name);
                    graph.set_branch_filter(filter, cx);
                })
                .ok();
        }
    };
    let menu_on_right_click = |ref_name: &SharedString| {
        let ref_name = ref_name.clone();
        let graph = graph.clone();
        move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            graph
                .update(cx, |graph, cx| graph.deploy_branch_tree_context_menu(event.position, &ref_name, window, cx))
                .ok();
        }
    };
    let id = ElementId::NamedInteger("git-graph-branch-row".into(), ix as u64);
    match row {
        BranchTreeRow::Head { ref_name } => changed_file_row(
            id,
            0,
            false,
            [branch_icon(ref_name, false), Label::new("HEAD (Current Branch)").truncate().into_any_element()],
            cx,
        )
        .on_click(filter_on_click(ref_name))
        .on_mouse_down(MouseButton::Right, menu_on_right_click(ref_name))
        .into_any_element(),
        BranchTreeRow::Group { key, label, depth, expanded } => {
            let key = key.clone();
            let graph = graph.clone();
            changed_file_row(
                id,
                *depth,
                false,
                [
                    icon(if *expanded { IconName::ChevronDown } else { IconName::ChevronRight }, Color::Muted),
                    icon(if *expanded { IconName::FolderOpen } else { IconName::Folder }, Color::Muted),
                    Label::new(label.clone()).truncate().into_any_element(),
                ],
                cx,
            )
            .on_click(move |_, _, cx| {
                graph.update(cx, |graph, cx| graph.toggle_branch_tree_group(key.clone(), cx)).ok();
            })
            .into_any_element()
        }
        BranchTreeRow::Branch { ref_name, label, depth, is_head } => changed_file_row(
            id,
            *depth,
            selected == Some(ref_name),
            [
                // Lines the branch up under its folder's name, past the chevron.
                div().w(IconSize::Small.rems()).flex_none().into_any_element(),
                branch_icon(ref_name, selected == Some(ref_name)),
                Label::new(label.clone()).truncate().into_any_element(),
            ]
            .into_iter()
            .chain(is_head.then(|| {
                let color = if selected == Some(ref_name) { Color::Default } else { Color::Muted };
                Label::new("current").color(color).into_any_element()
            })),
            cx,
        )
        .on_click(filter_on_click(ref_name))
        .on_mouse_down(MouseButton::Right, menu_on_right_click(ref_name))
        .into_any_element(),
    }
}

/// A commit's row index, only once this graph has taken that row.
fn loaded_index(index: Option<usize>, loaded_commit_count: usize) -> Option<usize> {
    index.filter(|index| *index < loaded_commit_count)
}

fn new_commits_label(count: usize) -> String {
    if count == 1 { "1 new commit".to_string() } else { format!("{count} new commits") }
}

/// The branch name shown for a filter ref, without `refs/heads/` or `refs/remotes/`.
pub(crate) fn branch_filter_label(ref_name: &str) -> &str {
    ref_name.strip_prefix("refs/heads/").or_else(|| ref_name.strip_prefix("refs/remotes/")).unwrap_or(ref_name)
}

/// Whether a graph of `log_source` is the repository-wide one, a permanent
/// first tab in the history pane.
const fn is_repository_graph(log_source: &LogSource) -> bool {
    matches!(log_source, LogSource::All)
}

/// The path a file history reveals in each commit's changed files.
fn history_reveal_path(log_source: &LogSource) -> Option<RepoPath> {
    match log_source {
        LogSource::Path(path) => Some(path.clone()),
        LogSource::ByAuthors { source, .. } => history_reveal_path(source),
        LogSource::All | LogSource::Branch(_) | LogSource::Sha(_) | LogSource::Range { .. } => None,
    }
}

fn lane_center_x(bounds: Bounds<Pixels>, lane: f32) -> Pixels {
    bounds.origin.x + LEFT_PADDING + lane * LANE_WIDTH + LANE_WIDTH / 2.0
}

fn to_row_center(to_row: usize, row_height: Pixels, scroll_offset: Pixels, bounds: Bounds<Pixels>) -> Pixels {
    bounds.origin.y + to_row as f32 * row_height + row_height / 2.0 - scroll_offset
}

fn fill_circle(center_x: Pixels, center_y: Pixels, radius: Pixels, color: Hsla, window: &mut Window) {
    let mut builder = PathBuilder::fill();

    // Start at the rightmost point of the circle
    builder.move_to(point(center_x + radius, center_y));

    // Draw the circle using two arc_to calls (top half, then bottom half)
    builder.arc_to(point(radius, radius), px(0.), false, true, point(center_x - radius, center_y));
    builder.arc_to(point(radius, radius), px(0.), false, true, point(center_x + radius, center_y));
    builder.close();

    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn draw_commit_circle(center_x: Pixels, center_y: Pixels, color: Hsla, background: Hsla, window: &mut Window) {
    // Halo: clears space around the node so crossing lines don't touch it.
    fill_circle(center_x, center_y, COMMIT_CIRCLE_RADIUS + COMMIT_CIRCLE_HALO_WIDTH, background, window);

    // Outer ring in the branch color.
    fill_circle(center_x, center_y, COMMIT_CIRCLE_RADIUS, color, window);

    // Inner fill makes the node read as a ring rather than a solid dot.
    fill_circle(
        center_x,
        center_y,
        (COMMIT_CIRCLE_RADIUS - COMMIT_CIRCLE_STROKE_WIDTH).max(px(0.)),
        background,
        window,
    );
}

struct GitGraphContextMenu {
    menu: Entity<ContextMenu>,
    position: Point<Pixels>,
    target_entry_index: Option<usize>,
    _subscription: Subscription,
}

fn add_copy_entry(menu: ContextMenu, label: &RefLabel, workspace: WeakEntity<Workspace>) -> ContextMenu {
    let Some(title) = label.copy_title() else { return menu };
    let name = label.name().clone();
    menu.entry(title, None, move |_window, cx| copy_name(&name, &workspace, cx))
}

pub struct GitGraph {
    focus_handle: FocusHandle,
    /// The tab's name when it isn't the repository or file.
    title: Option<SharedString>,
    search_state: SearchState,
    graph_data: GraphData,
    git_store: Entity<GitStore>,
    workspace: WeakEntity<Workspace>,
    context_menu: Option<GitGraphContextMenu>,
    table_interaction_state: Entity<TableInteractionState>,
    column_widths: Entity<RedistributableColumnsState>,
    /// Per-column visibility mask owned by the view (not the resize state) so columns can be
    /// hidden regardless of whether the table is resizable. `true` means the column is hidden.
    column_visibility: TableRow<bool>,
    selected_entry_idx: Option<usize>,
    /// The other end of a range selection; `selected_entry_idx` is the end that moves.
    range_anchor_idx: Option<usize>,
    /// The rows picked one by one with cmd, at least two; `range_anchor_idx` is then another one of them.
    picked_rows: Option<BTreeSet<usize>>,
    /// The rows a range's combined diff sums up: its two ends until it has loaded.
    range_rows: Rc<FxHashSet<usize>>,
    hovered_entry_idx: Option<usize>,
    graph_canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    log_source: LogSource,
    log_order: LogOrder,
    commit_details: Entity<CommitDetailsPanel>,
    repo_id: RepositoryId,
    pending_select_sha: Option<Oid>,
    nav_history: Option<ItemNavHistory>,
    /// The branch ref (e.g. `refs/remotes/origin/main`) the repository graph is
    /// limited to; `None` shows all branches.
    branch_filter: Option<SharedString>,
    /// The people whose commits are shown; empty shows all.
    author_filter: Vec<Author>,
    /// Works out the line colours of a log limited to some authors.
    coloring: Option<Task<()>>,
    /// The newest commit before a reload, to count the commits it brought in.
    previous_newest_sha: Option<Oid>,
    /// Commits a reload added above the previous newest one, shown as a pill.
    new_commit_count: usize,
    refreshing: Option<Task<()>>,
    /// The commits of the current branch that aren't on its remote branch.
    unpushed: FxHashSet<Oid>,
    finding_unpushed: Task<()>,
    /// Groups collapsed in the branches tree, by `BranchTreeRow::Group::key`.
    branch_tree_collapsed: FxHashSet<SharedString>,
    branch_search_editor: Entity<Editor>,
    branch_tree_scroll_handle: UniformListScrollHandle,
}

impl GitGraph {
    fn invalidate_state(&mut self, cx: &mut Context<Self>) {
        self.graph_data.clear();
        self.graph_data.fixed_colors = None;
        self.coloring = None;
        self.search_state.matches.clear();
        self.search_state.selected_index = None;
        self.search_state.state.next_state();
        self.context_menu = None;
        cx.emit(ItemEvent::Edit);
        cx.notify();
    }

    /// The commits shown: the repository graph limited to `branch_filter`, or
    /// the graph's own source.
    fn data_source(&self) -> LogSource {
        graph_data_source(&self.log_source, self.branch_filter.as_ref(), &self.author_filter)
    }

    /// Reloads the commits after the repository changed. The selection follows
    /// its commit, not its row, since new commits shift the rows; the newest
    /// commit is remembered to count the ones the reload brings in.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let selected_sha =
            self.selected_entry_idx.and_then(|idx| self.graph_data.commits.get(idx)).map(|commit| commit.data.sha);
        self.pending_select_sha = selected_sha.or(self.pending_select_sha);
        self.previous_newest_sha =
            self.graph_data.commits.first().map(|commit| commit.data.sha).or(self.previous_newest_sha);
        self.new_commit_count = 0;
        self.selected_entry_idx = None;
        // Rows shift on a reload: a range collapses to the commit last picked.
        self.range_anchor_idx = None;
        self.picked_rows = None;
        self.range_rows = Rc::default();
        self.invalidate_state(cx);
    }

    /// Limits the repository graph to one branch, or shows all with `None`,
    /// keeping the selected commit when the branch has it.
    fn set_branch_filter(&mut self, ref_name: Option<SharedString>, cx: &mut Context<Self>) {
        if self.branch_filter == ref_name {
            return;
        }
        self.branch_filter = ref_name;
        self.reload(cx);
        self.previous_newest_sha = None;
    }

    /// Limits the log to the commits of these people, or shows all with none.
    fn set_author_filter(&mut self, authors: Vec<Author>, cx: &mut Context<Self>) {
        if self.author_filter == authors {
            return;
        }
        self.author_filter = authors;
        self.reload(cx);
        self.previous_newest_sha = None;
    }

    fn filter_by_user(&mut self, _: &FilterByUser, _: &mut Window, cx: &mut Context<Self>) {
        let (Some((commit, repository)), workspace) = (self.selected_commit_target(cx), self.workspace.clone()) else {
            return;
        };
        let authors = repository.update(cx, |repository, cx| repository.commit_authors(cx));
        cx.spawn(async move |this, cx| {
            let found = authors.await.log_err().and_then(|it| Some(it.author_of(&commit.sha)?.author().clone()));
            match found {
                Some(author) => this.update(cx, |this, cx| this.set_author_filter(vec![author], cx)).log_err(),
                None => workspace
                    .update(cx, |_, cx| {
                        show_error_toast(cx.entity(), "filter by user", anyhow!("The author isn't known"), cx);
                    })
                    .log_err(),
            }
        })
        .detach();
    }

    /// The lines of a limited log keep the colours they have in the whole log. That is gone through in
    /// the background; the graph is drawn when it is done.
    fn color_limited_log(&mut self, cx: &Context<Self>) {
        if self.author_filter.is_empty() {
            self.coloring = None;
            self.graph_data.fixed_colors = None;
            return;
        }
        if self.graph_data.fixed_colors.is_some() || self.coloring.is_some() {
            return;
        }
        let whole = self.get_repository(cx).and_then(|repository| {
            repository.read(cx).get_graph_data(self.data_source(), self.log_order)?.of_all_authors.clone()
        });
        let Some(whole) = whole else {
            return;
        };
        let refs = self.graph_data.refs.clone();
        let colors = cx.background_spawn(async move { line_colors(refs, &whole) });
        self.coloring = Some(cx.spawn(async move |this, cx| {
            let colors = colors.await;
            this.update(cx, |this, cx| {
                this.graph_data.set_fixed_colors(colors);
                this.coloring = None;
                cx.notify();
            })
            .log_err();
        }));
    }

    /// Rescans the project and then
    /// reloads the commits from git, for changes the file watcher missed, as
    /// on a virtiofs mount inside a VM.
    fn refresh(&mut self, _: &Refresh, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let rescan = workspace.read(cx).project().read(cx).worktree_store().read(cx).rescan_worktrees(cx);
        self.refreshing = Some(cx.spawn(async move |this, cx| {
            rescan.await.log_err();
            this.update(cx, |this, cx| {
                this.refreshing = None;
                if let Some(repository) = this.get_repository(cx) {
                    let data_source = this.data_source();
                    let log_order = this.log_order;
                    repository.update(cx, |repository, _| repository.forget_graph_data(&data_source, log_order));
                }
                this.reload(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    /// Counts the commits a reload added above the previous newest commit,
    /// once that commit is loaded.
    fn count_new_commits(&mut self, repository: &Entity<Repository>, cx: &App) {
        let Some(previous_newest_sha) = self.previous_newest_sha else {
            return;
        };
        let index = repository
            .read(cx)
            .get_graph_data(self.data_source(), self.log_order)
            .and_then(|data| data.commit_oid_to_index.get(&previous_newest_sha).copied());
        if let Some(index) = index {
            self.new_commit_count = index;
            self.previous_newest_sha = None;
        }
    }

    /// Commits taken from the repository's cache (e.g. after clearing the
    /// branch filter) arrive without load events, so the commit waiting to be
    /// selected, or else the newest one, is selected here.
    fn select_after_cached_load(&mut self, is_loading: bool, cx: &mut Context<Self>) {
        if let Some(oid) = self.pending_select_sha
            && let Some(repository) = self.get_repository(cx)
        {
            let index = repository
                .read(cx)
                .get_graph_data(self.data_source(), self.log_order)
                .and_then(|data| data.commit_oid_to_index.get(&oid).copied());
            if let Some(index) = loaded_index(index, self.graph_data.commits.len()) {
                self.pending_select_sha = None;
                self.select_entry(index, ScrollStrategy::Center, cx);
            } else if !is_loading {
                self.pending_select_sha = None;
            }
        }
        self.select_newest_if_unselected(cx);
    }

    /// Scrolls to and selects the newest commit, dismissing the new commits pill.
    fn show_new_commits(&mut self, cx: &mut Context<Self>) {
        self.new_commit_count = 0;
        self.pending_select_sha = None;
        self.select_entry(0, ScrollStrategy::Top, cx);
        cx.notify();
    }

    /// Computes the height of a single commit row in the git graph.
    ///
    /// The returned value is snapped to the nearest physical pixel. This is
    /// required so that the canvas's float math and the `uniform_list` layout
    /// (which snaps to device pixels) agree on row positions; otherwise rows
    /// drift apart as the user scrolls when `ui_font_size` is fractional.
    fn row_height(window: &Window, _cx: &App) -> Pixels {
        let rem_size = window.rem_size();
        let line_height = window.text_style().line_height_in_pixels(rem_size);
        let raw = line_height + ROW_VERTICAL_PADDING;
        let scale = window.scale_factor();

        (raw * scale).round() / scale
    }

    fn visible_row_count(&self, window: &Window, cx: &App) -> usize {
        let row_height = Self::row_height(window, cx);
        let viewport_height = self
            .table_interaction_state
            .read(cx)
            .scroll_handle
            .0
            .borrow()
            .last_item_size
            .map_or(window.viewport_size().height, |size| size.item.height);

        ((viewport_height / row_height).ceil() as usize).min(self.graph_data.commits.len())
    }

    fn graph_canvas_content_width(&self) -> Pixels {
        (LANE_WIDTH * self.graph_data.max_lanes.max(6) as f32) + LEFT_PADDING * 2.0
    }

    /// Returns the column fractions in display order:
    /// `[graph, description, author, date, commit]`.
    /// For path history there is no graph column, so its fraction is 0.
    fn preview_column_fractions(&self, window: &Window, cx: &App) -> [f32; 5] {
        let raw = self.column_widths.read(cx).preview_fractions(window.rem_size());
        let fractions = redistribute_hidden_fractions(&raw, Some(&self.column_visibility));

        // Hidden columns occupy no space in the layout, so report them as zero here even though
        // the shared redistribution helper preserves their stored width for when they return.
        let value = |idx: usize| {
            if self.column_visibility.get(idx).copied().unwrap_or(false) { 0.0 } else { fractions[idx] }
        };

        let is_path_history = matches!(self.log_source, LogSource::Path(_));
        let graph_fraction = if is_path_history { 0.0 } else { value(0) };
        let offset = if is_path_history { 0 } else { 1 };

        [graph_fraction, value(offset), value(offset + 1), value(offset + 2), value(offset + 3)]
    }

    fn table_column_width_config(&self, window: &Window, cx: &App) -> ColumnWidthConfig {
        let [_, description, author, date, commit] = self.preview_column_fractions(window, cx);
        let table_total = description + author + date + commit;

        let widths = if table_total > 0.0 {
            vec![
                DefiniteLength::Fraction(description / table_total),
                DefiniteLength::Fraction(author / table_total),
                DefiniteLength::Fraction(date / table_total),
                DefiniteLength::Fraction(commit / table_total),
            ]
        } else {
            vec![DefiniteLength::Fraction(0.25); 4]
        };

        ColumnWidthConfig::explicit(widths)
    }

    pub fn new(
        repo_id: RepositoryId,
        git_store: Entity<GitStore>,
        workspace: WeakEntity<Workspace>,
        languages: Arc<LanguageRegistry>,
        log_source: Option<LogSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        cx.on_focus(&focus_handle, window, |_, _, cx| cx.notify()).detach();

        let graph = GraphData::new();
        let log_source = log_source.unwrap_or_default();
        let log_order = LogOrder::default();

        cx.subscribe(&git_store, |this, _, event, cx| {
            if let GitStoreEvent::RepositoryUpdated(updated_repo_id, repo_event, _) = event
                && this.repo_id == *updated_repo_id
                && let Some(repository) = this.get_repository(cx)
            {
                this.on_repository_event(repository, repo_event, cx);
            }
        })
        .detach();

        let search_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Text or hash", window, cx);
            editor
        });

        let branch_search_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Branch", window, cx);
            editor
        });
        cx.subscribe(&branch_search_editor, |_, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                cx.notify();
            }
        })
        .detach();

        let table_interaction_state = cx.new(|cx| {
            let mut state = TableInteractionState::new(cx);
            state.focus_handle = state.focus_handle.tab_index(1).tab_stop(true);
            state
        });

        let fractions = default_column_fractions(matches!(log_source, LogSource::Path(_)));
        let column_count = fractions.len();
        let mut min_widths = vec![px(0.); column_count];
        min_widths[column_count - 1] = COMMIT_HASH_MIN_WIDTH;
        let column_widths = cx.new(|_cx| {
            RedistributableColumnsState::new(
                column_count,
                fractions.iter().copied().map(DefiniteLength::Fraction).collect(),
                vec![TableResizeBehavior::Resizable; column_count],
            )
            .with_min_widths(min_widths)
        });
        let column_visibility = TableRow::from_element(false, column_count);
        let commit_details = cx.new(|cx| CommitDetailsPanel::new(Some(languages), cx));
        cx.subscribe_in(&commit_details, window, Self::handle_commit_details_event).detach();
        // A range's commits arrive with its diff: highlight them once they do.
        cx.observe(&commit_details, |this, _, cx| {
            if this.range_anchor_idx.is_some() {
                this.sync_range_rows(cx);
                cx.notify();
            }
        })
        .detach();

        let mut this = GitGraph {
            focus_handle,
            title: None,
            git_store,
            search_state: SearchState {
                shown: false,
                case_sensitive: false,
                editor: search_editor,
                matches: IndexSet::default(),
                selected_index: None,
                state: QueryState::Empty,
            },
            workspace,
            graph_data: graph,
            context_menu: None,
            table_interaction_state,
            column_widths,
            column_visibility,
            selected_entry_idx: None,
            range_anchor_idx: None,
            picked_rows: None,
            range_rows: Rc::default(),
            hovered_entry_idx: None,
            graph_canvas_bounds: Rc::new(Cell::new(None)),
            log_source,
            log_order,
            commit_details,
            repo_id,
            pending_select_sha: None,
            nav_history: None,
            branch_filter: None,
            author_filter: Vec::new(),
            coloring: None,
            previous_newest_sha: None,
            new_commit_count: 0,
            refreshing: None,
            unpushed: FxHashSet::default(),
            finding_unpushed: Task::ready(()),
            branch_tree_collapsed: FxHashSet::default(),
            branch_search_editor,
            branch_tree_scroll_handle: UniformListScrollHandle::new(),
        };

        this.fetch_initial_graph_data(cx);
        this.find_unpushed(cx);
        this
    }

    fn find_unpushed(&mut self, cx: &Context<Self>) {
        let Some(repository) = self.get_repository(cx) else {
            return;
        };
        self.finding_unpushed = cx.spawn(async move |this, cx| {
            let found = repository.update(cx, |repository, _| {
                let upstream = repository.branch.as_ref().and_then(|branch| branch.upstream.as_ref());
                let upstream = upstream.filter(|upstream| upstream.tracking.status().is_some());
                let args = unpushed_args(upstream.map(|upstream| upstream.ref_name.as_ref()));
                repository.send_job(None, move |state, _| async move {
                    state.backend.run_command(args, Vec::new(), state.environment).await
                })
            });
            // Fails in a repository without commits.
            let found = found.await.ok().and_then(Result::ok).unwrap_or_default();
            this.update(cx, |this, _| this.unpushed = parse_unpushed(&found).collect()).ok();
        });
    }

    fn on_repository_event(&mut self, repository: Entity<Repository>, event: &RepositoryEvent, cx: &mut Context<Self>) {
        match event {
            RepositoryEvent::GraphEvent((source, order), event)
                if *source == self.data_source() && order == &self.log_order =>
            {
                match event {
                    GitGraphEvent::FullyLoaded => {
                        self.count_new_commits(&repository, cx);
                        self.previous_newest_sha = None;
                        if let Some(pending_sha_index) = self.pending_select_sha.take().and_then(|oid| {
                            repository
                                .read(cx)
                                .get_graph_data(source.clone(), *order)
                                .and_then(|data| data.commit_oid_to_index.get(&oid).copied())
                        }) {
                            self.select_entry(pending_sha_index, ScrollStrategy::Nearest, cx);
                        }
                        self.select_newest_if_unselected(cx);
                        let count = match self.graph_data.max_commit_count {
                            AllCommitCount::FullyLoaded(count) | AllCommitCount::Loading(count) => count,
                            AllCommitCount::NotLoaded => 0,
                        };
                        self.graph_data.max_commit_count = AllCommitCount::FullyLoaded(count);
                        cx.notify();
                    }
                    GitGraphEvent::LoadingError => {
                        cx.notify();
                    }
                    GitGraphEvent::CountUpdated(commit_count) => {
                        let old_count = self.graph_data.commits.len();

                        if let Some(pending_selection_index) = repository.update(cx, |repository, cx| {
                            let GraphDataResponse { commits, is_loading, error: _ } =
                                repository.graph_data(source.clone(), *order, old_count..*commit_count, cx);
                            self.graph_data.add_commits(commits);

                            let pending_sha_index = self.pending_select_sha.and_then(|oid| {
                                repository
                                    .get_graph_data(source.clone(), *order)
                                    .and_then(|data| data.commit_oid_to_index.get(&oid).copied())
                            });

                            if !is_loading && pending_sha_index.is_none() {
                                self.pending_select_sha.take();
                            }

                            pending_sha_index
                        }) {
                            self.select_entry(pending_selection_index, ScrollStrategy::Nearest, cx);
                            self.pending_select_sha.take();
                        }
                        self.count_new_commits(&repository, cx);
                        self.select_newest_if_unselected(cx);

                        cx.notify();
                    }
                }
            }
            RepositoryEvent::TagsChanged => {
                self.reload(cx);
            }
            RepositoryEvent::HeadChanged | RepositoryEvent::BranchListChanged => {
                // Only invalidate if we scanned atleast once,
                // meaning we are not inside the initial repo loading state
                // NOTE: this fixes an loading performance regression
                self.find_unpushed(cx);
                if repository.read(cx).scan_id > 1 {
                    self.branch_filter =
                        kept_branch_filter(self.branch_filter.take(), &repository.read(cx).branch_list);
                    self.reload(cx);
                }
            }
            RepositoryEvent::StashEntriesChanged if *self.data_source().of_all_authors() == LogSource::All => {
                // Stash entries initial's scan id is 2, so we don't want to invalidate the graph before that
                if repository.read(cx).scan_id > 2 {
                    self.reload(cx);
                }
            }
            RepositoryEvent::GraphEvent(_, _) => {}
            _ => {}
        }
    }

    /// Takes whatever commits the repository already has cached. A graph reopened
    /// on a loaded repository gets no further load events, so the newest commit
    /// is selected here too.
    fn fetch_initial_graph_data(&mut self, cx: &mut Context<Self>) {
        if let Some(repository) = self.get_repository(cx) {
            repository.update(cx, |repository, cx| {
                let commits = repository.graph_data(self.data_source(), self.log_order, 0..usize::MAX, cx).commits;
                self.graph_data.add_commits(commits);
            });
        }
        self.select_newest_if_unselected(cx);
    }

    fn get_repository(&self, cx: &App) -> Option<Entity<Repository>> {
        let git_store = self.git_store.read(cx);
        git_store.repositories().get(&self.repo_id).cloned()
    }

    fn render_ref_count_chip(&self, hidden_refs: Vec<RefLabel>, commit_idx: usize, cx: &Context<Self>) -> AnyElement {
        let hidden_refs_text =
            hidden_refs.iter().map(|label| format!("- {}", label.name())).collect::<Vec<_>>().join("\n");
        let chip_id = SharedString::from(format!("git-graph-ref-count-chip-{commit_idx}"));

        div()
            .id(chip_id)
            .flex_none()
            .cursor_pointer()
            .child(Chip::new(format!("+{}", hidden_refs.len())).label_size(LabelSize::Small).label_color(Color::Muted))
            .tooltip(move |_window, cx| Tooltip::simple(hidden_refs_text.clone(), cx))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();

                    this.deploy_hidden_refs_context_menu(event.position, commit_idx, hidden_refs.clone(), window, cx);
                }),
            )
            .into_any_element()
    }

    /// The commit's ref labels, at the end of its subject as in IntelliJ's log:
    /// one label (the checked-out branch if it is among them) plus a "+N"
    /// counter for the refs it doesn't stand for, so the subject keeps its room.
    fn render_ref_labels(&self, commit_idx: usize, cx: &Context<Self>) -> Vec<AnyElement> {
        let commit = self.graph_data.commits.get(commit_idx);
        let Some((label, hidden_refs)) =
            commit.and_then(|commit| self.graph_data.refs.row_label(&commit.data.ref_names))
        else {
            return Vec::new();
        };
        let this = cx.weak_entity();
        let id = SharedString::from(format!("git-graph-ref-chip-{commit_idx}-{}", label.name()));
        let clicked = label.clone();
        let deploy_menu = move |position, window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| {
                this.deploy_ref_context_menu(position, commit_idx, clicked.clone(), window, cx);
            })
            .ok();
        };
        // A click selects the commit, as anywhere in the row.
        let mut labels = vec![render_ref_label(&label, id, deploy_menu, None, cx)];
        if !hidden_refs.is_empty() {
            labels.push(self.render_ref_count_chip(hidden_refs, commit_idx, cx));
        }
        labels
    }

    fn render_table_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Vec<AnyElement>> {
        let repository = self.get_repository(cx);
        let row_height = Self::row_height(window, cx);

        // We fetch data outside the visible viewport to avoid loading entries when
        // users scroll through the git graph
        if let Some(repository) = repository.as_ref() {
            const FETCH_RANGE: usize = 100;
            repository.update(cx, |repository, cx| {
                self.graph_data.commits[range.start.saturating_sub(FETCH_RANGE)
                    ..(range.end + FETCH_RANGE).min(self.graph_data.commits.len().saturating_sub(1))]
                    .iter()
                    .for_each(|commit| {
                        repository.fetch_commit_data(commit.data.sha, false, cx);
                    });
            });
        }

        range
            .map(|idx| {
                let Some((commit, repository)) = self.graph_data.commits.get(idx).zip(repository.as_ref()) else {
                    return (0..4).map(|_| div().h(row_height).into_any_element()).collect();
                };

                let data = repository
                    .update(cx, |repository, cx| repository.fetch_commit_data(commit.data.sha, false, cx).clone());

                let short_sha = commit.data.sha.display_short();
                let mut formatted_time = String::new();
                let subject: SharedString;
                let author_name: Option<SharedString>;

                if let CommitDataState::Loaded(ref data) = data {
                    subject = data.subject.clone();
                    author_name = (!data.author_name.is_empty()).then(|| data.author_name.clone());
                    formatted_time = format_timestamp(data.commit_timestamp);
                } else {
                    subject = "Loading…".into();
                    author_name = None;
                }

                let is_selected = self.selected_entry_idx == Some(idx) || self.range_rows.contains(&idx);
                let is_matched = self.search_state.matches.contains(&commit.data.sha);
                let column_label = |label: SharedString| {
                    Label::new(label).when(!is_selected, |c| c.color(Color::Muted)).truncate().into_any_element()
                };

                let query = is_matched.then(|| self.search_state.confirmed_query()).flatten();
                let subject_label = if let Some(query) = query {
                    let highlight_ranges = search_match_ranges(&subject, query, self.search_state.case_sensitive);
                    HighlightedLabel::from_ranges(subject, highlight_ranges).truncate().into_any_element()
                } else {
                    Label::new(subject).truncate().into_any_element()
                };
                let sha_label = if let Some(query) = query {
                    let highlight_ranges = commit_hash_match_range(&short_sha, query).into_iter().collect();
                    HighlightedLabel::from_ranges(short_sha, highlight_ranges)
                        .size(LabelSize::Small)
                        .when(!is_selected, |c| c.color(Color::Muted))
                        .truncate()
                        .into_any_element()
                } else {
                    Label::new(short_sha)
                        .size(LabelSize::Small)
                        .when(!is_selected, |c| c.color(Color::Muted))
                        .truncate()
                        .into_any_element()
                };

                vec![
                    div()
                        .id(ElementId::NamedInteger("commit-subject".into(), idx as u64))
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .gap_2()
                                .overflow_hidden()
                                .child(div().flex_1().min_w_0().overflow_hidden().child(subject_label))
                                .children(self.render_ref_labels(idx, cx)),
                        )
                        .into_any_element(),
                    h_flex()
                        .id(ElementId::NamedInteger("commit-author".into(), idx as u64))
                        .overflow_hidden()
                        .when_some(author_name, |this, author_name| this.child(column_label(author_name)))
                        .into_any_element(),
                    column_label(formatted_time.into()),
                    // The small text is lower in its row, level with the rest.
                    div().pt_px().child(sha_label).into_any_element(),
                ]
            })
            .collect()
    }

    /// Selects the newest commit once commits arrive (cached on open, or from
    /// load events), so the details sidebar is always shown. A pending selection
    /// (e.g. "Show in Git History") wins.
    fn select_newest_if_unselected(&mut self, cx: &mut Context<Self>) {
        if let Some(idx) = newest_commit_to_select(
            self.selected_entry_idx,
            self.pending_select_sha.is_some(),
            self.graph_data.commits.len(),
        ) {
            self.select_entry(idx, ScrollStrategy::Top, cx);
        }
    }

    fn handle_commit_details_event(
        &mut self,
        _: &Entity<CommitDetailsPanel>,
        event: &CommitDetailsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            CommitDetailsEvent::OpenFile(repo_path) => {
                let (Some(sha), Some(repository)) = (self.commit_details.read(cx).sha(), self.get_repository(cx))
                else {
                    return;
                };
                if self.open_range_view(Some(InitialFile::Scroll(repo_path.clone())), window, cx) {
                    return;
                }
                CommitView::open_at_file(
                    sha.to_string(),
                    repository.downgrade(),
                    self.workspace.clone(),
                    repo_path.clone(),
                    self.commit_details.read(cx).diff(),
                    window,
                    cx,
                );
            }
            CommitDetailsEvent::OpenFullFile(repo_path) => {
                let (Some(sha), Some(repository)) = (self.commit_details.read(cx).sha(), self.get_repository(cx))
                else {
                    return;
                };
                if self.open_range_view(Some(InitialFile::FullDiff(repo_path.clone())), window, cx) {
                    return;
                }
                CommitView::open_full_file(
                    sha.to_string(),
                    repository.downgrade(),
                    self.workspace.clone(),
                    repo_path.clone(),
                    self.commit_details.read(cx).diff(),
                    window,
                    cx,
                );
            }
            CommitDetailsEvent::OpenRevision(repo_path) => {
                let (Some(sha), Some(repository)) = (self.commit_details.read(cx).sha(), self.get_repository(cx))
                else {
                    return;
                };
                if self.open_range_view(Some(InitialFile::Revision(repo_path.clone())), window, cx) {
                    return;
                }
                CommitView::open_revision(
                    sha.to_string(),
                    repository.downgrade(),
                    self.workspace.clone(),
                    repo_path.clone(),
                    self.commit_details.read(cx).diff(),
                    window,
                    cx,
                );
            }
            CommitDetailsEvent::OpenFileInProject(repo_path) => {
                if let Some(repository) = self.get_repository(cx) {
                    open_file_in_project(&self.workspace, &repository, repo_path, window, cx);
                }
            }
            CommitDetailsEvent::CopyRefName(name) => copy_name(name, &self.workspace, cx),
            CommitDetailsEvent::SelectCommit(sha) => self.select_commit_by_sha(*sha, cx),
        }
    }

    fn select_first(&mut self, _: &SelectFirst, _window: &mut Window, cx: &mut Context<Self>) {
        self.select_entry(0, ScrollStrategy::Nearest, cx);
    }

    fn select_prev(&mut self, _: &SelectPrevious, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected_entry_idx) = &self.selected_entry_idx {
            self.select_entry(selected_entry_idx.saturating_sub(1), ScrollStrategy::Nearest, cx);
        } else {
            self.select_first(&SelectFirst, window, cx);
        }
    }

    fn select_next(&mut self, _: &SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected_entry_idx) = &self.selected_entry_idx {
            self.select_entry(
                selected_entry_idx.saturating_add(1).min(self.graph_data.commits.len().saturating_sub(1)),
                ScrollStrategy::Nearest,
                cx,
            );
        } else {
            self.select_prev(&SelectPrevious, window, cx);
        }
    }

    fn select_last(&mut self, _: &SelectLast, _window: &mut Window, cx: &mut Context<Self>) {
        self.select_entry(self.graph_data.commits.len().saturating_sub(1), ScrollStrategy::Nearest, cx);
    }

    fn scroll_up(&mut self, _: &ScrollUp, window: &mut Window, cx: &mut Context<Self>) {
        let step = (self.visible_row_count(window, cx) / 2).max(1);
        let target_idx = self.selected_entry_idx.unwrap_or(0).saturating_sub(step);

        self.select_entry(target_idx, ScrollStrategy::Nearest, cx);
    }

    fn scroll_down(&mut self, _: &ScrollDown, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last_entry_idx) = self.graph_data.commits.len().checked_sub(1) else {
            return;
        };

        let step = (self.visible_row_count(window, cx) / 2).max(1);
        let target_idx = self.selected_entry_idx.unwrap_or(0).saturating_add(step).min(last_entry_idx);

        self.select_entry(target_idx, ScrollStrategy::Nearest, cx);
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.open_selected_commit_view(window, cx);
    }

    fn toggle_changed_files_view(&mut self, _: &ToggleChangedFilesView, _window: &mut Window, cx: &mut Context<Self>) {
        self.commit_details.update(cx, |details, cx| details.set_grouping(FileGrouping::get(cx).next(), cx));
        cx.notify();
    }

    fn search(&mut self, query: SharedString, cx: &mut Context<Self>) {
        let Some(repo) = self.get_repository(cx) else {
            return;
        };

        self.search_state.matches.clear();
        self.search_state.selected_index = None;
        self.search_state.editor.update(cx, |editor, _cx| {
            editor.set_text_style_refinement(TextStyleRefinement::default());
        });

        if query.as_str().is_empty() {
            self.search_state.state = QueryState::Empty;
            self.update_commit_message_search_highlights(cx);
            cx.notify();
            return;
        }

        let (request_tx, request_rx) = async_channel::unbounded::<Oid>();

        repo.update(cx, |repo, cx| {
            repo.search_commits(
                self.data_source(),
                SearchCommitArgs { query: query.clone(), case_sensitive: self.search_state.case_sensitive },
                request_tx,
                cx,
            );
        });

        let search_task = cx.spawn(async move |this, cx| {
            while let Ok(first_oid) = request_rx.recv().await {
                let mut pending_oids = vec![first_oid];
                while let Ok(oid) = request_rx.try_recv() {
                    pending_oids.push(oid);
                }

                this.update(cx, |this, cx| {
                    if this.search_state.selected_index.is_none() {
                        this.search_state.selected_index = Some(0);
                        this.select_commit_by_sha(first_oid, cx);
                    }

                    this.search_state.matches.extend(pending_oids);
                    cx.notify();
                })
                .ok();
            }

            this.update(cx, |this, cx| {
                if this.search_state.matches.is_empty() {
                    this.search_state.editor.update(cx, |editor, cx| {
                        editor.set_text_style_refinement(TextStyleRefinement {
                            color: Some(Color::Error.color(cx)),
                            ..Default::default()
                        });
                    });
                }
            })
            .ok();
        });

        self.search_state.state = QueryState::Confirmed((query, search_task));
        self.update_commit_message_search_highlights(cx);
        cx.emit(ItemEvent::Edit);
    }

    fn confirm_search(&mut self, _: &menu::Confirm, _window: &mut Window, cx: &mut Context<Self>) {
        self.search_state.shown = true;
        let query = self.search_state.editor.read(cx).text(cx).into();
        self.search(query, cx);
    }

    fn show_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_shown = mem::replace(&mut self.search_state.shown, true);
        self.search_state.editor.update(cx, |editor, cx| editor.focus_handle(cx).focus(window, cx));
        self.activate_search_editor_if_focused(window, cx);
        if !was_shown {
            let query = self.search_state.editor.read(cx).text(cx).into();
            self.search(query, cx);
        }
        cx.notify();
    }

    /// Hides the search row and its matches; the query is kept for next time.
    fn hide_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_state.shown {
            return;
        }
        self.search_state.shown = false;
        self.search_state.matches.clear();
        self.search_state.selected_index = None;
        self.search_state.state = QueryState::Empty;
        self.update_commit_message_search_highlights(cx);
        if self.search_state.editor.focus_handle(cx).contains_focused(window, cx) {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn activate_search_editor_if_focused(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_state.editor.update(cx, |editor, cx| {
            if editor.is_focused(window) {
                editor.select_all(&SelectAll, window, cx);
                editor.show_cursor(cx);
            }
        });
    }

    fn focus_next_tab_stop(&mut self, _: &FocusNextTabStop, window: &mut Window, cx: &mut Context<Self>) {
        let table_focus_handle = &self.table_interaction_state.read(cx).focus_handle;
        if self.focus_handle.is_focused(window) || table_focus_handle.is_focused(window) {
            // From the log to the changed files beside it.
            self.commit_details.update(cx, |details, cx| details.focus_files(window, cx));
        } else {
            window.focus_next(cx);
            self.activate_search_editor_if_focused(window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn focus_previous_tab_stop(&mut self, _: &FocusPreviousTabStop, window: &mut Window, cx: &mut Context<Self>) {
        window.focus_prev(cx);
        self.activate_search_editor_if_focused(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn select_entry(&mut self, idx: usize, scroll_strategy: ScrollStrategy, cx: &mut Context<Self>) {
        let unchanged = self.selected_entry_idx == Some(idx) && self.range_anchor_idx.is_none();
        if unchanged || idx >= self.graph_data.commits.len() {
            return;
        }
        self.range_anchor_idx = None;
        self.picked_rows = None;
        self.move_selection(idx, scroll_strategy, cx);
    }

    /// Moves the selection to `idx` keeping its other end, so the sidebar shows
    /// the combined diff of the commits between the two.
    fn extend_selection(&mut self, idx: usize, scroll_strategy: ScrollStrategy, cx: &mut Context<Self>) {
        if idx >= self.graph_data.commits.len() {
            return;
        }
        // From the row picked last, or on from the range's other end.
        let anchor = self.range_anchor_idx.filter(|_| self.picked_rows.is_none());
        let anchor = anchor.or(self.selected_entry_idx).unwrap_or(idx);
        self.picked_rows = None;
        self.range_anchor_idx = (anchor != idx).then_some(anchor);
        self.move_selection(idx, scroll_strategy, cx);
    }

    /// Adds the row at `idx` to the selected ones, or takes it out.
    fn toggle_selection(&mut self, idx: usize, scroll_strategy: ScrollStrategy, cx: &mut Context<Self>) {
        let Some(selected) = self.selected_entry_idx.filter(|_| idx < self.graph_data.commits.len()) else {
            self.select_entry(idx, scroll_strategy, cx);
            return;
        };
        let rows = match (&self.picked_rows, self.range_ends()) {
            (Some(rows), _) => rows.clone(),
            // Until it has loaded, the rows of a range are only its ends.
            (None, Some((newer, older))) if !self.is_range_loaded(cx) => (newer..=older).collect(),
            (None, Some(_)) => self.range_rows.iter().copied().collect(),
            (None, None) => BTreeSet::from([selected]),
        };
        let (rows, selected) = toggled_rows(rows, idx);
        let Some(anchor) = rows.iter().copied().find(|row| *row != selected) else {
            self.select_entry(selected, scroll_strategy, cx);
            return;
        };
        self.range_anchor_idx = Some(anchor);
        self.picked_rows = Some(rows);
        self.move_selection(selected, scroll_strategy, cx);
    }

    fn is_range_loaded(&self, cx: &App) -> bool {
        self.commit_details.read(cx).range().is_some_and(|range| !range.commits.is_empty())
    }

    /// The upper and the lower end of the selected rows; `None` for a single commit.
    fn range_ends(&self) -> Option<(usize, usize)> {
        match &self.picked_rows {
            Some(rows) => Some((*rows.first()?, *rows.last()?)),
            None => range_ends(self.range_anchor_idx, self.selected_entry_idx),
        }
    }

    /// The rows that the changes shown are limited to; `None` for all from the older end to the newer one.
    fn limiting_rows(&self) -> Option<Vec<usize>> {
        limiting_rows(self.range_ends()?, self.picked_rows.as_ref(), hides_commits(&self.data_source()))
    }

    fn extend_selection_up(&mut self, _: &ExtendSelectionUp, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(idx) = self.selected_entry_idx {
            self.extend_selection(idx.saturating_sub(1), ScrollStrategy::Nearest, cx);
        }
    }

    fn extend_selection_down(&mut self, _: &ExtendSelectionDown, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(idx) = self.selected_entry_idx {
            self.extend_selection(idx.saturating_add(1), ScrollStrategy::Nearest, cx);
        }
    }

    /// The rows of the range's ends until it has loaded, then of every commit it sums up.
    fn sync_range_rows(&mut self, cx: &App) {
        let Some((newer, older)) = self.range_ends() else {
            self.range_rows = Rc::default();
            return;
        };
        if let Some(rows) = self.limiting_rows() {
            self.range_rows = Rc::new(rows.into_iter().collect());
            return;
        }
        let commits = self.commit_details.read(cx).range().map(|range| Arc::clone(&range.commits));
        let repository = self.get_repository(cx);
        let graph_data =
            repository.as_ref().and_then(|repo| repo.read(cx).get_graph_data(self.data_source(), self.log_order));
        let rows = range_row_set(newer, older, commits.as_deref().unwrap_or_default(), |oid| {
            let data = graph_data?;
            data.commit_oid_to_index.get(oid).copied()
        });
        self.range_rows = Rc::new(rows);
    }

    fn move_selection(&mut self, idx: usize, scroll_strategy: ScrollStrategy, cx: &mut Context<Self>) {
        if idx < self.new_commit_count {
            self.new_commit_count = 0;
        }
        if self.selected_entry_idx.replace(idx).is_none() {
            cx.emit(ItemEvent::UpdateTab);
        }
        self.table_interaction_state.update(cx, |state, cx| {
            state.scroll_handle.scroll_to_item(idx, scroll_strategy);
            cx.notify();
        });

        let (Some(commit), Some(repository)) = (self.graph_data.commits.get(idx), self.get_repository(cx)) else {
            return;
        };
        let sha = commit.data.sha;
        let ref_names = commit.data.ref_names.clone();
        let history_path = history_reveal_path(&self.log_source);
        let picked = self.limiting_rows().unwrap_or_default();
        let picked = picked.into_iter().filter_map(|row| Some(self.graph_data.commits.get(row)?.data.sha)).collect();
        let range = self.range_ends().and_then(|(newer, older)| {
            let (newer, older) = (self.graph_data.commits.get(newer)?, self.graph_data.commits.get(older)?);
            let refs = |commit: &CommitEntry| RangeEndRefs { names: commit.data.ref_names.clone(), nearest: None };
            let range = CommitRange {
                older_refs: refs(older),
                newer_refs: refs(newer),
                picked,
                ..CommitRange::unloaded(older.data.sha)
            };
            Some((newer.data.sha, range))
        });
        self.commit_details.update(cx, |details, cx| {
            if let Some((newer, range)) = range {
                details.set_range(&repository, newer, range, cx);
            } else {
                details.set_commit(&repository, sha, ref_names, cx);
                details.load_diff(cx);
            }
            if let Some(path) = history_path {
                details.reveal_file(&path, cx);
            }
        });
        self.sync_range_rows(cx);

        cx.emit(ItemEvent::Edit);
        cx.notify();
    }

    fn update_commit_message_search_highlights(&self, cx: &mut Context<Self>) {
        let query = self.search_state.confirmed_query().map(str::to_string);
        let case_sensitive = self.search_state.case_sensitive;
        self.commit_details.update(cx, |details, cx| {
            details.set_search_highlight(query.as_deref(), case_sensitive, cx);
        });
    }

    fn select_previous_match(&mut self, cx: &mut Context<Self>) {
        if self.search_state.matches.is_empty() {
            return;
        }

        let mut prev_selection = self.search_state.selected_index.unwrap_or_default();

        if prev_selection == 0 {
            prev_selection = self.search_state.matches.len() - 1;
        } else {
            prev_selection -= 1;
        }

        let Some(&oid) = self.search_state.matches.get_index(prev_selection) else {
            return;
        };

        self.search_state.selected_index = Some(prev_selection);
        self.select_commit_by_sha(oid, cx);
    }

    fn select_next_match(&mut self, cx: &mut Context<Self>) {
        if self.search_state.matches.is_empty() {
            return;
        }

        let mut next_selection = self.search_state.selected_index.map(|index| index + 1).unwrap_or_default();

        if next_selection >= self.search_state.matches.len() {
            next_selection = 0;
        }

        let Some(&oid) = self.search_state.matches.get_index(next_selection) else {
            return;
        };

        self.search_state.selected_index = Some(next_selection);
        self.select_commit_by_sha(oid, cx);
    }

    pub fn select_commit_by_sha(&mut self, sha: impl TryInto<Oid>, cx: &mut Context<Self>) {
        fn inner(this: &mut GitGraph, oid: Oid, cx: &mut Context<GitGraph>) {
            let Some(selected_repository) = this.get_repository(cx) else {
                return;
            };

            let index = selected_repository
                .read(cx)
                .get_graph_data(this.data_source(), this.log_order)
                .and_then(|data| data.commit_oid_to_index.get(&oid))
                .copied();
            // The repository may know the commit before this graph took its row
            // (e.g. right after a reload); select it once the row is here.
            let Some(index) = loaded_index(index, this.graph_data.commits.len()) else {
                this.pending_select_sha = Some(oid);
                return;
            };

            this.pending_select_sha = None;
            this.select_entry(index, ScrollStrategy::Center, cx);
        }

        if let Ok(oid) = sha.try_into() {
            inner(self, oid, cx);
        }
    }

    fn open_selected_commit_view(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected_entry_index) = self.selected_entry_idx else {
            return;
        };
        let history_file = history_reveal_path(&self.log_source).map(InitialFile::Scroll);
        if !self.open_range_view(history_file, window, cx) {
            self.open_commit_view(selected_entry_index, window, cx);
        }
    }

    fn open_range_diff(&mut self, _: &OpenRangeDiff, window: &mut Window, cx: &mut Context<Self>) {
        self.open_selected_commit_view(window, cx);
    }

    /// Opens the selected range's combined diff, returning false when a single commit is selected.
    fn open_range_view(&self, initial_file: Option<InitialFile>, window: &Window, cx: &mut Context<Self>) -> bool {
        let details = self.commit_details.read(cx);
        let (Some(sha), Some(range), Some(repository)) =
            (details.sha(), details.range().cloned(), self.get_repository(cx))
        else {
            return false;
        };
        CommitView::open_range(
            sha.to_string(),
            range,
            repository.downgrade(),
            self.workspace.clone(),
            initial_file,
            details.diff(),
            window,
            cx,
        );
        true
    }

    /// What git takes for the selected range, e.g. in `git diff`.
    fn selected_range_revision(&self, cx: &App) -> Option<String> {
        let details = self.commit_details.read(cx);
        Some(details.range()?.revision(&details.sha()?.to_string()))
    }

    fn open_commit_view(&self, entry_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(commit_entry) = self.graph_data.commits.get(entry_index) else {
            return;
        };

        let Some(repository) = self.get_repository(cx) else {
            return;
        };

        CommitView::open(
            commit_entry.data.sha.to_string(),
            repository.downgrade(),
            self.workspace.clone(),
            None,
            None,
            window,
            cx,
        );
    }

    fn copy_commit_sha(&self, entry_index: usize, cx: &Context<Self>) {
        let Some(commit) = self.graph_data.commits.get(entry_index) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(commit.data.sha.to_string()));
    }

    fn copy_selected_commit_sha(&mut self, _: &CopyCommitSha, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(revision) = self.selected_range_revision(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(revision));
            return;
        }
        let Some(selected_entry_index) = self.selected_entry_idx else {
            return;
        };
        self.copy_commit_sha(selected_entry_index, cx);
    }

    fn copy_commit_tag(&self, entry_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(commit) = self.graph_data.commits.get(entry_index) else {
            return;
        };

        let tag_names = commit
            .data
            .tag_names()
            .into_iter()
            .map(|tag_name| SharedString::from(tag_name.to_string()))
            .collect::<Vec<_>>();

        match tag_names.as_slice() {
            [] => {}
            [tag_name] => cx.write_to_clipboard(ClipboardItem::new_string(tag_name.to_string())),
            _ => {
                self.workspace
                    .update(cx, |workspace, cx| {
                        workspace.toggle_modal(window, cx, |window, cx| CommitTagPicker::new(tag_names, window, cx));
                    })
                    .ok();
            }
        }
    }

    fn copy_selected_commit_tag(&mut self, _: &CopyCommitTag, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(selected_entry_index), None) = (self.selected_entry_idx, self.range_anchor_idx) else {
            return;
        };
        self.copy_commit_tag(selected_entry_index, window, cx);
    }

    fn deploy_ref_context_menu(
        &mut self,
        position: Point<Pixels>,
        index: usize,
        label: RefLabel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.graph_data.commits.get(index).is_none() {
            return;
        }

        let workspace = self.workspace.clone();
        let context_menu = ContextMenu::build(window, cx, move |menu, _, _| {
            add_copy_entry(menu.header(label.name().clone()), &label, workspace)
        });

        self.set_context_menu(context_menu, position, Some(index), window, cx);
    }

    /// Builds a context menu listing the refs that aren't shown inline in the
    /// gutter. Each ref is a submenu exposing that ref's actions, so users can
    /// still act on refs hidden behind the "+N" badge.
    fn deploy_hidden_refs_context_menu(
        &mut self,
        position: Point<Pixels>,
        index: usize,
        hidden_refs: Vec<RefLabel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.graph_data.commits.get(index).is_none() {
            return;
        }

        let workspace = self.workspace.clone();
        let context_menu = ContextMenu::build(window, cx, move |mut menu, _window, _| {
            menu = menu.header("Refs");
            for label in hidden_refs.into_iter().filter(|label| label.copy_title().is_some()) {
                let workspace = workspace.clone();
                menu = menu.submenu(label.name().clone(), move |submenu, _window, _cx| {
                    add_copy_entry(submenu, &label, workspace.clone())
                });
            }
            menu
        });

        self.set_context_menu(context_menu, position, Some(index), window, cx);
    }

    /// The selected commit, as the commit actions see it. They act on one commit, so a range has none.
    fn selected_commit_target(&self, cx: &App) -> Option<(CommitTarget, Entity<Repository>)> {
        if self.range_anchor_idx.is_some() {
            return None;
        }
        let commit = self.selected_entry_idx.and_then(|index| self.graph_data.commits.get(index))?;
        let repository = self.get_repository(cx)?;
        let sha = commit.data.sha;
        let is_head = repository.read(cx).head_commit.as_ref().is_some_and(|head| head.sha.as_ref() == sha.to_string());
        Some((CommitTarget { sha, parent_count: commit.data.parents.len(), is_head }, repository))
    }

    /// The row of the nearest loaded child of the commit at `index` (children are listed above it).
    fn child_index(&self, index: usize) -> Option<usize> {
        let sha = self.graph_data.commits.get(index)?.data.sha;
        let is_child = |commit: &Rc<CommitEntry>| commit.data.links().any(|link| link.parent == sha);
        self.graph_data.commits.get(..index)?.iter().rposition(is_child)
    }

    /// The row of the first parent of the commit at `index`, when it is loaded.
    fn parent_index(&self, index: usize, cx: &App) -> Option<usize> {
        let parent = self.graph_data.commits.get(index)?.data.links().next()?.parent;
        let repository = self.get_repository(cx)?;
        let index = repository
            .read(cx)
            .get_graph_data(self.data_source(), self.log_order)
            .and_then(|data| data.commit_oid_to_index.get(&parent))
            .copied()?;
        (index < self.graph_data.commits.len()).then_some(index)
    }

    fn go_to_child_commit(&mut self, _: &GoToChildCommit, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_entry_idx.and_then(|index| self.child_index(index)) {
            self.select_entry(index, ScrollStrategy::Nearest, cx);
        }
    }

    fn go_to_parent_commit(&mut self, _: &GoToParentCommit, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_entry_idx.and_then(|index| self.parent_index(index, cx)) {
            self.select_entry(index, ScrollStrategy::Nearest, cx);
        }
    }

    /// Runs `action` on the selected commit.
    fn with_selected_commit(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        action: impl FnOnce(&CommitTarget, Entity<Repository>, WeakEntity<Workspace>, &mut Window, &mut App),
    ) {
        if let Some((target, repository)) = self.selected_commit_target(cx) {
            action(&target, repository, self.workspace.clone(), window, cx);
        }
    }

    /// Runs `action` on the selected commit inside the workspace.
    fn with_selected_commit_in_workspace(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        action: impl FnOnce(&CommitTarget, Entity<Repository>, &mut Workspace, &mut Window, &mut Context<Workspace>),
    ) {
        if let Some((target, repository)) = self.selected_commit_target(cx) {
            self.workspace.update(cx, |workspace, cx| action(&target, repository, workspace, window, cx)).log_err();
        }
    }

    /// The branches tree's right-click menu: the branch's IntelliJ menu, led by Update and
    /// Push for the checked-out branch.
    fn deploy_branch_tree_context_menu(
        &mut self,
        position: Point<Pixels>,
        ref_name: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = self.get_repository(cx) else {
            return;
        };
        let (branch, current, busy) = {
            let repo = repository.read(cx);
            let Some(branch) = repo.branch_list.iter().find(|branch| &branch.ref_name == ref_name) else {
                return;
            };
            (
                BranchRef::from_branch(branch),
                repo.branch.as_ref().map(|branch| branch.name().to_string()),
                repo.merge.rebase_in_progress,
            )
        };
        let focus_handle = self.focus_handle.clone();
        let workspace = self.workspace.clone();
        let context_menu = ContextMenu::build(window, cx, move |menu, _, _| {
            let menu = menu.context(focus_handle).when(branch.is_current, |menu| {
                menu.action_disabled_when(busy, "Update", git::Pull.boxed_clone())
                    .action_disabled_when(busy, "Push…", git::Push.boxed_clone())
                    .separator()
            });
            branch_menu(menu, branch, current, busy, repository, workspace)
        });
        self.set_context_menu(context_menu, position, None, window, cx);
    }

    fn deploy_entry_context_menu(
        &mut self,
        position: Point<Pixels>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.graph_data.commits.len() {
            return;
        }
        // On a commit of the selected range, the menu is the range's.
        if self.range_anchor_idx.is_some() && self.range_rows.contains(&index) {
            let header = self.commit_details.read(cx).range().map(CommitRange::summary).unwrap_or_default();
            let focus_handle = self.focus_handle.clone();
            let context_menu = ContextMenu::build(window, cx, |menu, _, _| {
                menu.context(focus_handle)
                    .header(header)
                    .action("Show Diff", OpenRangeDiff.boxed_clone())
                    .action("Copy Revision Range", CopyCommitSha.boxed_clone())
            });
            self.set_context_menu(context_menu, position, None, window, cx);
            return;
        }
        // As in IntelliJ, right-clicking selects the commit the menu acts on.
        self.select_entry(index, ScrollStrategy::Nearest, cx);
        let Some((target, repository)) = self.selected_commit_target(cx) else {
            return;
        };
        let commit = &self.graph_data.commits[index];
        let context_menu = commit_context_menu(
            CommitContextMenuData {
                tag_names: commit
                    .data
                    .tag_names()
                    .into_iter()
                    .map(|tag_name| SharedString::from(tag_name.to_string()))
                    .collect(),
                is_head: target.is_head,
                has_parent: target.parent_count > 0,
                has_parent_in_log: commit.data.links().next().is_some(),
                has_child: self.child_index(index).is_some(),
                is_unpushed: self.unpushed.contains(&target.sha),
                rebase_in_progress: repository.read(cx).merge.rebase_in_progress,
                branches: {
                    let repo = repository.read(cx);
                    let remote_names: Vec<&str> =
                        repo.branch_list.iter().filter_map(|branch| branch.remote_name()).collect();
                    BranchRef::from_decorations(&commit.data.ref_names, &remote_names)
                },
                current_branch: repository.read(cx).branch.as_ref().map(|branch| branch.name().to_string()),
                repository: repository.clone(),
                workspace: self.workspace.clone(),
            },
            self.focus_handle.clone(),
            window,
            cx,
        );
        self.set_context_menu(context_menu, position, Some(index), window, cx);
    }

    fn set_context_menu(
        &mut self,
        context_menu: Entity<ContextMenu>,
        position: Point<Pixels>,
        target_entry_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&context_menu.focus_handle(cx), cx);

        let subscription = cx.subscribe_in(&context_menu, window, |this, _, _: &DismissEvent, window, cx| {
            if this
                .context_menu
                .as_ref()
                .is_some_and(|context_menu| context_menu.menu.focus_handle(cx).contains_focused(window, cx))
            {
                cx.focus_self(window);
            }
            this.context_menu.take();
            cx.notify();
        });
        self.context_menu =
            Some(GitGraphContextMenu { menu: context_menu, position, target_entry_index, _subscription: subscription });
        cx.notify();
    }

    fn toggle_column_visibility(&mut self, col_idx: usize, cx: &mut Context<Self>) {
        if let Some(slot) = self.column_visibility.as_mut_slice().get_mut(col_idx) {
            *slot = !*slot;
            // Column visibility is persisted per item, so schedule a workspace serialization.
            cx.emit(ItemEvent::Edit);
        }
    }

    fn deploy_header_context_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let is_path_history = matches!(self.log_source, LogSource::Path(_));
        let columns: &[&str] = if is_path_history {
            &["Description", "Author", "Date", "Commit"]
        } else {
            &["Graph", "Description", "Author", "Date", "Commit"]
        };

        let filter = self.column_visibility.clone();
        let visible_count = filter.as_slice().iter().filter(|filtered| !**filtered).count();

        let focus_handle = self.focus_handle.clone();
        let git_graph = cx.entity();
        let context_menu = ContextMenu::build(window, cx, |mut context_menu, _window, _cx| {
            context_menu = context_menu.context(focus_handle).header("Columns");
            for (col_idx, label) in columns.iter().enumerate() {
                let is_visible = !filter.get(col_idx).copied().unwrap_or(false);
                // Disable hiding the last remaining visible column.
                let can_toggle = !is_visible || visible_count > 1;
                let git_graph = git_graph.clone();
                context_menu = context_menu.toggleable_entry_disabled_when(
                    label.to_string(),
                    is_visible,
                    !can_toggle,
                    IconPosition::End,
                    None,
                    move |_window, cx| {
                        git_graph.update(cx, |this, cx| {
                            this.toggle_column_visibility(col_idx, cx);
                            cx.notify();
                        });
                    },
                );
            }
            context_menu
        });

        self.set_context_menu(context_menu, position, None, window, cx);
    }

    /// IntelliJ's Update, of the branch the log is limited to or else the checked-out one.
    fn render_update_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let panel = self.workspace.upgrade().and_then(|workspace| workspace.read(cx).panel::<GitPanel>(cx));
        let updating = panel.is_some_and(|panel| panel.read(cx).has_pending_remote_operation());
        if updating {
            return h_flex()
                .id("git-graph-updating")
                .size(IconSize::Medium.square(window, cx))
                .justify_center()
                .child(Icon::new(IconName::ArrowCircle).color(Color::Muted).with_rotate_animation(2))
                .into_any_element();
        }
        let filter = self.branch_filter.as_ref();
        let repository = self.get_repository(cx);
        let (branch, rebasing) = repository.as_ref().map_or((None, false), |repo| {
            let repo = repo.read(cx);
            (update_target(filter, &repo.branch_list).cloned(), repo.merge.rebase_in_progress)
        });
        let tooltip = update_tooltip(branch.as_ref(), filter, rebasing);
        let workspace = self.workspace.clone();
        IconButton::new("git-graph-update", IconName::ArrowDownLeft)
            .shape(ui::IconButtonShape::Square)
            .icon_color(Color::Accent)
            .disabled(branch.is_none() || rebasing)
            .tooltip(Tooltip::text(tooltip))
            .on_click(move |_, window, cx| {
                let panel = workspace.upgrade().and_then(|workspace| workspace.read(cx).panel::<GitPanel>(cx));
                if let (Some(panel), Some(repository), Some(branch)) = (panel, repository.clone(), &branch) {
                    panel.update(cx, |panel, cx| panel.update_branch(repository, &branch.ref_name, window, cx));
                }
            })
            .into_any_element()
    }

    fn render_search_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let color = cx.theme().colors();
        let query_focus_handle = self.search_state.editor.focus_handle(cx).tab_index(1).tab_stop(true);

        h_flex()
            .key_context("GitGraphSearchBar")
            .tab_index(1)
            .tab_group()
            .tab_stop(false)
            .min_w_0()
            .gap_1()
            .child(
                h_flex()
                    .id("git-graph-search-field")
                    .h_7()
                    .w_64()
                    // Gives its room to the filters' names.
                    .flex_shrink(1.)
                    .min_w_24()
                    .pl_2()
                    .pr_1()
                    .gap_1()
                    .track_focus(&query_focus_handle)
                    .border_1()
                    .border_color(color.border_variant)
                    .rounded_md()
                    .bg(color.toolbar_background)
                    .on_action(cx.listener(Self::confirm_search))
                    .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                        this.hide_search(window, cx);
                    }))
                    .child(self.search_state.editor.clone())
                    .child({
                        let focus_handle = query_focus_handle.clone();
                        IconButton::new("git-graph-search-case-sensitive", IconName::CaseSensitive)
                            .shape(ui::IconButtonShape::Square)
                            .toggle_state(self.search_state.case_sensitive)
                            .on_click({
                                let focus_handle = query_focus_handle.clone();
                                move |_, window, cx| {
                                    if !focus_handle.is_focused(window) {
                                        window.focus(&focus_handle, cx);
                                    }
                                    window.dispatch_action(ToggleCaseSensitive.boxed_clone(), cx);
                                }
                            })
                            .tooltip(move |_window, cx| {
                                Tooltip::for_action_in(
                                    "Match Case Sensitivity",
                                    &ToggleCaseSensitive,
                                    &focus_handle,
                                    cx,
                                )
                            })
                    }),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    // Match navigation only while a search is active.
                    .when(!self.search_state.shown, |this| this.hidden())
                    .child({
                        let focus_handle = self.focus_handle.clone();
                        IconButton::new("git-graph-search-prev", IconName::ChevronLeft)
                            .shape(ui::IconButtonShape::Square)
                            .tooltip(move |_, cx| {
                                Tooltip::for_action_in("Select Previous Match", &SelectPreviousMatch, &focus_handle, cx)
                            })
                            .map(|this| {
                                if self.search_state.matches.is_empty() {
                                    this.disabled(true)
                                } else {
                                    this.disabled(false).on_click(cx.listener(|this, _, _, cx| {
                                        this.select_previous_match(cx);
                                    }))
                                }
                            })
                    })
                    .child({
                        let focus_handle = self.focus_handle.clone();
                        IconButton::new("git-graph-search-next", IconName::ChevronRight)
                            .shape(ui::IconButtonShape::Square)
                            .tooltip(move |_, cx| {
                                Tooltip::for_action_in("Select Next Match", &SelectNextMatch, &focus_handle, cx)
                            })
                            .map(|this| {
                                if self.search_state.matches.is_empty() {
                                    this.disabled(true)
                                } else {
                                    this.disabled(false).on_click(cx.listener(|this, _, _, cx| {
                                        this.select_next_match(cx);
                                    }))
                                }
                            })
                    })
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Label::new(format!(
                                    "{}/{}",
                                    self.search_state.selected_index.map(|index| index + 1).unwrap_or(0),
                                    self.search_state.matches.len()
                                ))
                                .size(LabelSize::Small)
                                .when(self.search_state.matches.is_empty(), |this| this.color(Color::Disabled)),
                            )
                            .when(
                                matches!(
                                    &self.search_state.state,
                                    QueryState::Confirmed((_, task)) if !task.is_ready()
                                ),
                                |this| {
                                    this.child(
                                        Icon::new(IconName::ArrowCircle)
                                            .color(Color::Accent)
                                            .size(IconSize::Small)
                                            .with_rotate_animation(2)
                                            .into_any_element(),
                                    )
                                },
                            ),
                    ),
            )
    }

    /// The row above the graph, as in IntelliJ's log: the "Text or hash" search
    /// field, the branch filter (repository graph only), then refresh at the end.
    fn render_toolbar(&self, is_loading: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let icon_button_size = IconSize::Medium.square(window, cx);
        let focus_handle = self.focus_handle.clone();

        let row = h_flex()
            .h_8()
            .gap_1()
            .when(is_repository_graph(&self.log_source), |this| this.child(self.render_update_button(window, cx)))
            .child(self.render_search_bar(cx))
            .when(is_repository_graph(&self.log_source), |this| this.child(self.render_branch_filter(cx)))
            .child(self.render_author_filter(cx))
            .child(div().flex_1())
            .child(if is_loading {
                h_flex()
                    .id("git-graph-refreshing")
                    .size(icon_button_size)
                    .justify_center()
                    .child(
                        Icon::new(IconName::ArrowCircle)
                            .size(IconSize::Medium)
                            .color(Color::Muted)
                            .with_rotate_animation(2),
                    )
                    .tooltip(Tooltip::text("Loading Commits"))
                    .into_any_element()
            } else {
                IconButton::new("git-graph-refresh", IconName::ArrowCircle)
                    .shape(ui::IconButtonShape::Square)
                    .tooltip(move |_, cx| Tooltip::for_action_in("Refresh", &Refresh, &focus_handle, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.refresh(&Refresh, window, cx)))
                    .into_any_element()
            });

        // Same metrics as the pane toolbar (`workspace::Toolbar`), so this row
        // matches the buffer search bar and diff toolbars.
        div()
            .w_full()
            .py(DynamicSpacing::Base06.rems())
            .px(DynamicSpacing::Base08.rems())
            .bg(cx.theme().colors().toolbar_background)
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            // The table has no header row; its column menu opens from here.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.deploy_header_context_menu(event.position, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(row)
    }

    /// The branch the repository graph is limited to, picked from the branch
    /// list, with a button to show all branches again.
    fn render_branch_filter(&self, cx: &Context<Self>) -> impl IntoElement {
        let repository = self.get_repository(cx);
        let workspace = self.workspace.clone();
        let graph = cx.weak_entity();
        let branch_filter = self.branch_filter.clone();
        let label: SharedString = branch_filter
            .as_deref()
            .map_or_else(|| "Branch".into(), |ref_name| branch_filter_label(ref_name).to_string().into());

        h_flex()
            .flex_none()
            .gap_0p5()
            .child(
                PopoverMenu::new("git-graph-branch-filter-menu")
                    .menu({
                        let branch_filter = branch_filter.clone();
                        move |window, cx| {
                            let graph = graph.clone();
                            let on_select = Arc::new(move |branch: Branch, _: &mut Window, cx: &mut App| {
                                graph
                                    .update(cx, |graph, cx| graph.set_branch_filter(Some(branch.ref_name.clone()), cx))
                                    .ok();
                            });
                            Some(branch_picker::select_popover(
                                workspace.clone(),
                                repository.clone(),
                                branch_filter.clone(),
                                on_select,
                                window,
                                cx,
                            ))
                        }
                    })
                    .trigger_with_tooltip(
                        Button::new("git-graph-branch-filter", label)
                            .when(branch_filter.is_some(), |this| this.color(Color::Accent))
                            .end_icon(Icon::new(IconName::ChevronDown).size(IconSize::Small).color(Color::Muted)),
                        Tooltip::text("Filter by Branch"),
                    ),
            )
            .when(branch_filter.is_some(), |this| {
                this.child(
                    IconButton::new("git-graph-clear-branch-filter", IconName::Close)
                        .shape(ui::IconButtonShape::Square)
                        .tooltip(Tooltip::text("Show All Branches"))
                        .on_click(cx.listener(|this, _, _, cx| this.set_branch_filter(None, cx))),
                )
            })
    }

    /// The people the log is limited to, with a button to show everyone's commits again.
    fn render_author_filter(&self, cx: &Context<Self>) -> impl IntoElement {
        let repository = self.get_repository(cx);
        let graph = cx.weak_entity();
        let chosen = self.author_filter.clone();
        let is_active = !chosen.is_empty();

        h_flex()
            .flex_none()
            .gap_0p5()
            .child(
                PopoverMenu::new("git-graph-author-filter-menu")
                    .menu({
                        let chosen = chosen.clone();
                        move |window, cx| {
                            let graph = graph.clone();
                            let on_change = Arc::new(move |authors: Vec<Author>, _: &mut Window, cx: &mut App| {
                                graph.update(cx, |graph, cx| graph.set_author_filter(authors, cx)).ok();
                            });
                            let repository = repository.as_ref()?;
                            let picker =
                                cx.new(|cx| AuthorPicker::new(repository, chosen.clone(), on_change, window, cx));
                            picker.focus_handle(cx).focus(window, cx);
                            Some(picker)
                        }
                    })
                    .trigger_with_tooltip(
                        Button::new("git-graph-author-filter", filter_label(&chosen))
                            .when(is_active, |this| this.color(Color::Accent))
                            .end_icon(Icon::new(IconName::ChevronDown).size(IconSize::Small).color(Color::Muted)),
                        Tooltip::text("Filter by User"),
                    ),
            )
            .when(is_active, |this| {
                this.child(
                    IconButton::new("git-graph-clear-author-filter", IconName::Close)
                        .shape(ui::IconButtonShape::Square)
                        .tooltip(Tooltip::text("Show All Users"))
                        .on_click(cx.listener(|this, _, _, cx| this.set_author_filter(Vec::new(), cx))),
                )
            })
    }

    /// IntelliJ's branches tree, left of the log: the current branch, then
    /// local and remote branches in folders. Clicking a branch limits the log
    /// to it; clicking it again shows all branches.
    fn render_branch_tree(&self, cx: &Context<Self>) -> impl IntoElement {
        let branches =
            self.get_repository(cx).map(|repository| repository.read(cx).branch_list.clone()).unwrap_or_default();
        let query = self.branch_search_editor.read(cx).text(cx);
        let rows = Rc::new(branch_tree_rows(&branches, &query, &self.branch_tree_collapsed));
        let selected = self.branch_filter.clone();
        let refs = self.graph_data.refs.clone();
        let graph = cx.weak_entity();
        let colors = cx.theme().colors();

        v_flex()
            .id("git-graph-branches")
            .flex_none()
            .w(BRANCH_TREE_WIDTH)
            .h_full()
            .border_r_1()
            .border_color(colors.border_variant)
            .child(
                div()
                    .w_full()
                    .py(DynamicSpacing::Base06.rems())
                    .px(DynamicSpacing::Base08.rems())
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        h_flex().h_8().child(
                            h_flex()
                                .id("git-graph-branch-search-field")
                                .h_7()
                                .w_full()
                                .px_2()
                                .gap_1()
                                .border_1()
                                .border_color(colors.border_variant)
                                .rounded_md()
                                .child(Icon::new(IconName::MagnifyingGlass).size(IconSize::Small).color(Color::Muted))
                                .child(self.branch_search_editor.clone()),
                        ),
                    ),
            )
            .child(
                uniform_list("git-graph-branch-rows", rows.len(), move |range, _window, cx| {
                    range
                        .map(|ix| render_branch_tree_row(ix, &rows[ix], selected.as_ref(), &refs, graph.clone(), cx))
                        .collect()
                })
                .flex_1()
                .min_h_0()
                .track_scroll(&self.branch_tree_scroll_handle),
            )
    }

    fn toggle_branch_tree_group(&mut self, key: SharedString, cx: &mut Context<Self>) {
        if !self.branch_tree_collapsed.remove(&key) {
            self.branch_tree_collapsed.insert(key);
        }
        cx.notify();
    }

    /// Floats over the top of the commits after a reload brought in new ones;
    /// clicking it selects the newest commit.
    fn render_new_commits_pill(&self, cx: &Context<Self>) -> impl IntoElement {
        let count = self.new_commit_count;
        let label = new_commits_label(count);

        h_flex().absolute().top_2().left_0().right_0().justify_center().child(
            Button::new("git-graph-new-commits", label)
                .label_size(LabelSize::Small)
                .style(ButtonStyle::Tinted(TintColor::Accent))
                .start_icon(Icon::new(IconName::ArrowUp).size(IconSize::XSmall))
                .on_click(cx.listener(|this, _, _, cx| this.show_new_commits(cx))),
        )
    }

    fn render_loading_spinner(&self, cx: &App) -> AnyElement {
        let rems = TextSize::Large.rems(cx);
        Icon::new(IconName::LoadCircle)
            .size(IconSize::Custom(rems))
            .color(Color::Accent)
            .with_rotate_animation(3)
            .into_any_element()
    }

    fn render_graph_canvas(&self, window: &Window, cx: &Context<GitGraph>) -> impl IntoElement {
        let row_height = Self::row_height(window, cx);
        let visible_row_count = self.visible_row_count(window, cx);
        let table_state = self.table_interaction_state.read(cx);
        let viewport_height = table_state
            .scroll_handle
            .0
            .borrow()
            .last_item_size
            .map(|size| size.item.height)
            .unwrap_or(window.viewport_size().height);
        let loaded_commit_count = self.graph_data.commits.len();

        let content_height = row_height * loaded_commit_count;
        let max_scroll = (content_height - viewport_height).max(px(0.));
        let scroll_offset_y = (-table_state.scroll_offset().y).clamp(px(0.), max_scroll);

        let first_visible_row = (scroll_offset_y / row_height).floor() as usize;
        let vertical_scroll_offset = scroll_offset_y - (first_visible_row as f32 * row_height);

        let graph_content_width = self.graph_canvas_content_width();
        let last_visible_row = first_visible_row + visible_row_count + 1;

        let viewport_range =
            first_visible_row.min(loaded_commit_count.saturating_sub(1))..(last_visible_row).min(loaded_commit_count);
        let rows = self.graph_data.commits[viewport_range.clone()].to_vec();
        // The colours of a limited log are still being worked out.
        let is_colored = self.author_filter.is_empty() || self.graph_data.fixed_colors.is_some();
        let commit_lines: Vec<_> = self
            .graph_data
            .lines
            .iter()
            .filter(|line| {
                is_colored
                    && line.full_interval.start <= viewport_range.end
                    && line.full_interval.end >= viewport_range.start
            })
            .cloned()
            .collect();

        let mut colors: FxHashMap<LineColor, Hsla> = FxHashMap::default();
        for color in rows.iter().map(|row| row.color).chain(commit_lines.iter().map(|line| line.color)) {
            colors.entry(color).or_insert_with(|| color.resolve(&self.graph_data.refs, cx));
        }

        let mut lines: BTreeMap<LineColor, Vec<_>> = BTreeMap::new();

        let hovered_entry_idx = self.hovered_entry_idx;
        let selected_entry_idx = self.selected_entry_idx;
        let range_rows = self.range_rows.clone();
        let context_menu_target_index = self.context_menu.as_ref().and_then(|menu| menu.target_entry_index);
        let is_focused = self.focus_handle.is_focused(window);
        let graph_canvas_bounds = self.graph_canvas_bounds.clone();

        gpui::canvas(
            move |_bounds, _window, _cx| {},
            move |bounds: Bounds<Pixels>, _: (), window: &mut Window, cx: &mut App| {
                graph_canvas_bounds.set(Some(bounds));

                window.paint_layer(bounds, |window| {
                    let theme = cx.theme();
                    let background = theme.colors().editor_background;

                    let hover_bg = theme.colors().element_hover.opacity(0.6);
                    let selected_bg =
                        if is_focused { theme.colors().element_selected } else { theme.colors().element_hover };

                    for visible_row_idx in 0..rows.len() {
                        let absolute_row_idx = first_visible_row + visible_row_idx;
                        let is_hovered = hovered_entry_idx == Some(absolute_row_idx);
                        let is_selected =
                            selected_entry_idx == Some(absolute_row_idx) || range_rows.contains(&absolute_row_idx);
                        let is_context_menu_target = context_menu_target_index == Some(absolute_row_idx);

                        if is_hovered || is_selected || is_context_menu_target {
                            let row_y = bounds.origin.y + visible_row_idx as f32 * row_height - vertical_scroll_offset;
                            let row_bounds = Bounds::new(
                                point(bounds.origin.x, row_y),
                                gpui::Size { width: bounds.size.width, height: row_height },
                            );

                            let bg_color = if is_selected || is_context_menu_target { selected_bg } else { hover_bg };
                            window.paint_quad(gpui::fill(row_bounds, bg_color));
                        }
                    }

                    for line in commit_lines {
                        let Some((start_segment_idx, start_column)) =
                            line.get_first_visible_segment_idx(first_visible_row)
                        else {
                            continue;
                        };

                        let line_x = lane_center_x(bounds, start_column as f32);

                        let start_row =
                            (line.full_interval.start as u32).cast_signed() - (first_visible_row as u32).cast_signed();

                        let from_y = bounds.origin.y + start_row as f32 * row_height + row_height / 2.0
                            - vertical_scroll_offset
                            + COMMIT_CIRCLE_RADIUS;

                        let mut current_row = from_y;
                        let mut current_column = line_x;

                        let mut builder = PathBuilder::stroke(LINE_WIDTH);
                        let is_dashed = !line.is_direct;
                        builder.move_to(point(line_x, current_row));

                        let segments = &line.segments[start_segment_idx..];
                        let desired_curve_height = row_height / 3.0;
                        let desired_curve_width = LANE_WIDTH / 3.0;

                        for (segment_idx, segment) in segments.iter().enumerate() {
                            let is_last = segment_idx + 1 == segments.len();

                            match segment {
                                CommitLineSegment::Straight { to_row } => {
                                    let mut dest_row = to_row_center(
                                        to_row - first_visible_row,
                                        row_height,
                                        vertical_scroll_offset,
                                        bounds,
                                    );
                                    if is_last {
                                        dest_row -= COMMIT_CIRCLE_RADIUS;
                                    }

                                    let dest_point = point(current_column, dest_row);
                                    let start_point = point(current_column, current_row);

                                    current_row = dest_point.y;
                                    draw_straight(&mut builder, start_point, dest_point, is_dashed, bounds);
                                    builder.move_to(dest_point);
                                }
                                CommitLineSegment::Curve { to_column, on_row, curve_kind } => {
                                    let mut to_column = lane_center_x(bounds, *to_column as f32);

                                    let mut to_row = to_row_center(
                                        *on_row - first_visible_row,
                                        row_height,
                                        vertical_scroll_offset,
                                        bounds,
                                    );

                                    // This means that this branch was a checkout
                                    let going_right = to_column > current_column;
                                    let column_shift = if going_right {
                                        COMMIT_CIRCLE_RADIUS + COMMIT_CIRCLE_STROKE_WIDTH
                                    } else {
                                        -COMMIT_CIRCLE_RADIUS - COMMIT_CIRCLE_STROKE_WIDTH
                                    };

                                    match curve_kind {
                                        CurveKind::Checkout => {
                                            if is_last {
                                                to_column -= column_shift;
                                            }

                                            let available_curve_width = (to_column - current_column).abs();
                                            let available_curve_height = (to_row - current_row).abs();
                                            let curve_width = desired_curve_width.min(available_curve_width);
                                            let curve_height = desired_curve_height.min(available_curve_height);
                                            let signed_curve_width =
                                                if going_right { curve_width } else { -curve_width };
                                            let curve_start = point(current_column, to_row - curve_height);
                                            let curve_end = point(current_column + signed_curve_width, to_row);
                                            let curve_control = point(current_column, to_row);

                                            let line_start = point(current_column, current_row);
                                            draw_straight(&mut builder, line_start, curve_start, is_dashed, bounds);
                                            builder.move_to(curve_start);
                                            builder.curve_to(curve_end, curve_control);
                                            let line_end = point(to_column, to_row);
                                            draw_straight(&mut builder, curve_end, line_end, is_dashed, bounds);
                                        }
                                        CurveKind::Merge => {
                                            if is_last {
                                                to_row -= COMMIT_CIRCLE_RADIUS;
                                            }

                                            let merge_start = point(
                                                current_column + column_shift,
                                                current_row - COMMIT_CIRCLE_RADIUS,
                                            );
                                            let available_curve_width = (to_column - merge_start.x).abs();
                                            let available_curve_height = (to_row - merge_start.y).abs();
                                            let curve_width = desired_curve_width.min(available_curve_width);
                                            let curve_height = desired_curve_height.min(available_curve_height);
                                            let signed_curve_width =
                                                if going_right { curve_width } else { -curve_width };
                                            let curve_start = point(to_column - signed_curve_width, merge_start.y);
                                            let curve_end = point(to_column, merge_start.y + curve_height);
                                            let curve_control = point(to_column, merge_start.y);

                                            draw_straight(&mut builder, merge_start, curve_start, is_dashed, bounds);
                                            builder.move_to(curve_start);
                                            builder.curve_to(curve_end, curve_control);
                                            let line_end = point(to_column, to_row);
                                            draw_straight(&mut builder, curve_end, line_end, is_dashed, bounds);
                                        }
                                    }
                                    current_row = to_row;
                                    current_column = to_column;
                                    builder.move_to(point(current_column, current_row));
                                }
                            }
                        }

                        builder.close();
                        lines.entry(line.color).or_default().push(builder);
                    }

                    for (color, builders) in lines {
                        let line_color = colors[&color];

                        for builder in builders {
                            if let Ok(path) = builder.build() {
                                // we paint each color on it's own layer to stop overlapping lines
                                // of different colors changing the color of a line
                                window.paint_layer(bounds, |window| {
                                    window.paint_path(path, line_color);
                                });
                            }
                        }
                    }

                    // Commit nodes are painted last so they sit on top of the
                    // connector lines, keeping each commit a clear, distinct point.
                    for (row_idx, row) in rows.into_iter().enumerate() {
                        let absolute_row_idx = first_visible_row + row_idx;
                        let row_color = colors[&row.color];
                        let row_y_center =
                            bounds.origin.y + row_idx as f32 * row_height + row_height / 2.0 - vertical_scroll_offset;

                        let commit_x = lane_center_x(bounds, row.lane as f32);

                        // Match the node halo to the row's effective background so
                        // the ring blends seamlessly on hovered/selected rows.
                        let node_background = if selected_entry_idx == Some(absolute_row_idx)
                            || range_rows.contains(&absolute_row_idx)
                            || context_menu_target_index == Some(absolute_row_idx)
                        {
                            background.blend(selected_bg)
                        } else if hovered_entry_idx == Some(absolute_row_idx) {
                            background.blend(hover_bg)
                        } else {
                            background
                        };

                        draw_commit_circle(commit_x, row_y_center, row_color, node_background, window);
                    }
                })
            },
        )
        .w_full()
        .min_w(graph_content_width)
        .h_full()
    }

    /// Renders the branch/tag ref labels as an overlay anchored to the left of
    /// the graph column, positioned at the row of the commit each ref points to
    /// (i.e. just before that commit's node). This mirrors the scroll math used
    /// by `render_graph_canvas` so the labels stay in sync as the graph scrolls.
    fn row_at_position(&self, position_y: Pixels, window: &Window, cx: &Context<Self>) -> Option<usize> {
        let canvas_bounds = self.graph_canvas_bounds.get()?;
        let table_state = self.table_interaction_state.read(cx);
        let scroll_offset_y = -table_state.scroll_offset().y;

        let local_y = position_y - canvas_bounds.origin.y;

        if local_y >= px(0.) && local_y < canvas_bounds.size.height {
            let absolute_y = local_y + scroll_offset_y;
            let row_height = Self::row_height(window, cx);
            let absolute_row = (absolute_y / row_height).floor() as usize;

            if absolute_row < self.graph_data.commits.len() {
                return Some(absolute_row);
            }
        }

        None
    }

    fn handle_graph_mouse_move(&mut self, event: &gpui::MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.row_at_position(event.position.y, window, cx) {
            if self.hovered_entry_idx != Some(row) {
                self.hovered_entry_idx = Some(row);
                cx.notify();
            }
        } else if self.hovered_entry_idx.is_some() {
            self.hovered_entry_idx = None;
            cx.notify();
        }
    }

    fn handle_entry_click(
        &mut self,
        entry_idx: usize,
        event: &ClickEvent,
        scroll_strategy: ScrollStrategy,
        focus_handle: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Right-clicks open the context menu, not the details panel.
        if event.is_right_click() {
            return;
        }

        if let Some(focus_handle) = focus_handle {
            focus_handle.focus(window, cx);
        }

        // Shift picks the other end of a range, cmd a single row more or less.
        let modifiers = event.modifiers();
        if modifiers.shift {
            self.extend_selection(entry_idx, scroll_strategy, cx);
        } else if modifiers.platform {
            // The second click of a double click opens the diff, and takes nothing out again.
            if event.click_count() == 1 {
                self.toggle_selection(entry_idx, scroll_strategy, cx);
            }
        } else {
            self.select_entry(entry_idx, scroll_strategy, cx);
        }

        if event.click_count() >= 2 {
            self.open_selected_commit_view(window, cx);
        }
    }

    fn handle_graph_click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.row_at_position(event.position().y, window, cx) {
            self.handle_entry_click(row, event, ScrollStrategy::Nearest, None, window, cx);
        }
    }

    fn handle_entry_secondary_mouse_down(
        &mut self,
        entry_idx: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.deploy_entry_context_menu(event.position, entry_idx, window, cx);
        cx.stop_propagation();
    }

    fn handle_graph_secondary_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.row_at_position(event.position.y, window, cx) else {
            return;
        };

        self.handle_entry_secondary_mouse_down(row, event, window, cx);
    }

    fn handle_graph_scroll(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let line_height = window.line_height();
        let delta = event.delta.pixel_delta(line_height);

        let table_state = self.table_interaction_state.read(cx);
        let current_offset = table_state.scroll_offset();

        let viewport_height = table_state.scroll_handle.viewport().size.height;

        let commit_count = match self.graph_data.max_commit_count {
            AllCommitCount::Loading(count) => count,
            AllCommitCount::FullyLoaded(count) => count,
            AllCommitCount::NotLoaded => self.graph_data.commits.len(),
        };
        let content_height = Self::row_height(window, cx) * commit_count;
        let max_vertical_scroll = (viewport_height - content_height).min(px(0.));

        let new_y = (current_offset.y + delta.y).clamp(max_vertical_scroll, px(0.));
        let new_offset = Point::new(current_offset.x, new_y);

        if new_offset != current_offset {
            table_state.set_scroll_offset(new_offset);
            cx.notify();
        }
    }

    fn commit_count_and_loading_state(&mut self, cx: &mut Context<Self>) -> (usize, bool) {
        match self.graph_data.max_commit_count {
            AllCommitCount::FullyLoaded(count) => (count, false),
            AllCommitCount::Loading(count) => {
                let is_loading = self
                    .get_repository(cx)
                    .map(|repository| {
                        repository.update(cx, |repository, cx| {
                            repository.graph_data(self.data_source(), self.log_order, 0..0, cx).is_loading
                        })
                    })
                    .unwrap_or(false);

                (count, is_loading)
            }
            AllCommitCount::NotLoaded => {
                let (commit_count, is_loading) = if let Some(repository) = self.get_repository(cx) {
                    repository.update(cx, |repository, cx| {
                        // Start loading the graph data if we haven't started already
                        let GraphDataResponse { commits, is_loading, error: _ } =
                            repository.graph_data(self.data_source(), self.log_order, 0..usize::MAX, cx);
                        self.graph_data.add_commits(commits);
                        (commits.len(), is_loading)
                    })
                } else {
                    (0, false)
                };
                self.select_after_cached_load(is_loading, cx);

                (commit_count, is_loading)
            }
        }
    }
}

impl Render for GitGraph {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(repository) = self.get_repository(cx) {
            let refs = RefContext::new(repository.read(cx), self.branch_filter.as_ref());
            if self.graph_data.refs != refs {
                self.graph_data.fixed_colors = None;
                self.coloring = None;
            }
            self.graph_data.set_refs(refs);
        }
        self.color_limited_log(cx);

        // This happens when we changed branches, we should refresh our search as well
        if let QueryState::Pending(query) = &mut self.search_state.state {
            let query = mem::take(query);
            self.search_state.state = QueryState::Empty;
            self.search(query, cx);
        }
        let (commit_count, is_loading) = self.commit_count_and_loading_state(cx);

        let error = self.get_repository(cx).and_then(|repo| {
            repo.read(cx).get_graph_data(self.data_source(), self.log_order).and_then(|data| data.error.clone())
        });

        let content = if commit_count == 0 {
            let message = if let Some(error) = &error {
                format!("Error loading: {}", error)
            } else if is_loading {
                "Loading".to_string()
            } else {
                "No commits found".to_string()
            };
            let label = Label::new(message).color(Color::Muted).size(LabelSize::Large);

            h_flex()
                .size_full()
                .gap_1()
                .justify_center()
                .child(label)
                .when(is_loading && error.is_none(), |this| this.child(self.render_loading_spinner(cx)))
        } else {
            let is_path_history = matches!(self.log_source, LogSource::Path(_));
            let column_filter = self.column_visibility.clone();

            // The graph column (index 0) only exists in the non-path-history layout and is
            // rendered as a separate canvas outside the table.
            let graph_visible = is_path_history || !column_filter.get(0usize).copied().unwrap_or(false);

            let table_offset = if is_path_history { 0 } else { 1 };
            let table_filter = column_filter
                .as_slice()
                .get(table_offset..table_offset + TABLE_COLUMN_COUNT)
                .map(|slice| TableRow::from_vec(slice.to_vec(), TABLE_COLUMN_COUNT))
                .unwrap_or_else(|| TableRow::from_element(false, TABLE_COLUMN_COUNT));

            let [graph_fraction, description_fraction, author_fraction, date_fraction, commit_fraction] =
                self.preview_column_fractions(window, cx);
            let table_fraction = description_fraction + author_fraction + date_fraction + commit_fraction;
            let table_width_config = self.table_column_width_config(window, cx);

            let table_collapsed = table_fraction <= f32::EPSILON;
            let graph_content_width = self.graph_canvas_content_width();

            h_flex().size_full().child(v_flex().flex_1().min_w_0().size_full().flex().flex_col().child({
                let row_height = Self::row_height(window, cx);
                let selected_entry_idx = self.selected_entry_idx;
                let range_rows = self.range_rows.clone();
                let hovered_entry_idx = self.hovered_entry_idx;
                let context_menu_target_index = self.context_menu.as_ref().and_then(|menu| menu.target_entry_index);
                let weak_self = cx.weak_entity();
                let focus_handle = self.focus_handle.clone();
                let table_focus_handle = self.table_interaction_state.read(cx).focus_handle.clone();

                let graph_canvas = div()
                    .id("graph-canvas")
                    .size_full()
                    .overflow_hidden()
                    .child(div().size_full().child(self.render_graph_canvas(window, cx)));

                let commits_table = Table::new(4)
                    .interactable(&self.table_interaction_state)
                    .hide_row_borders()
                    .hide_row_hover()
                    .width_config(table_width_config)
                    .column_filter(table_filter)
                    .map_row(move |(index, row), window, cx| {
                        let is_selected = selected_entry_idx == Some(index) || range_rows.contains(&index);
                        let is_hovered = hovered_entry_idx == Some(index);
                        let is_context_menu_target = context_menu_target_index == Some(index);
                        let table_focus_handle = table_focus_handle.clone();
                        let is_focused = focus_handle.is_focused(window) || table_focus_handle.is_focused(window);
                        let weak = weak_self.clone();
                        let weak_for_hover = weak.clone();
                        let weak_for_context_menu = weak.clone();

                        let hover_bg = cx.theme().colors().element_hover.opacity(0.6);
                        let selected_bg = if is_focused {
                            cx.theme().colors().element_selected
                        } else {
                            cx.theme().colors().element_hover
                        };

                        row.h(row_height)
                            .cursor_pointer()
                            .when(is_selected || is_context_menu_target, |row| row.bg(selected_bg))
                            .when(is_hovered && !is_selected && !is_context_menu_target, |row| row.bg(hover_bg))
                            .on_hover(move |&is_hovered, _, cx| {
                                weak_for_hover
                                    .update(cx, |this, cx| {
                                        if is_hovered {
                                            if this.hovered_entry_idx != Some(index) {
                                                this.hovered_entry_idx = Some(index);
                                                cx.notify();
                                            }
                                        } else if this.hovered_entry_idx == Some(index) {
                                            this.hovered_entry_idx = None;
                                            cx.notify();
                                        }
                                    })
                                    .ok();
                            })
                            .on_click(move |event, window, cx| {
                                weak.update(cx, |this, cx| {
                                    this.handle_entry_click(
                                        index,
                                        event,
                                        ScrollStrategy::Center,
                                        Some(&table_focus_handle),
                                        window,
                                        cx,
                                    );
                                })
                                .ok();
                            })
                            .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                                weak_for_context_menu
                                    .update(cx, |this, cx| {
                                        this.handle_entry_secondary_mouse_down(index, event, window, cx);
                                    })
                                    .ok();
                            })
                            .into_any_element()
                    })
                    .uniform_list("git-graph-commits", commit_count, cx.processor(Self::render_table_rows));

                bind_redistributable_columns(
                    div()
                        .relative()
                        .flex_1()
                        .w_full()
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .size_full()
                                .when(!is_path_history && graph_visible, |this| {
                                    this.child(
                                        h_flex()
                                            .id("graph-column")
                                            .map(|this| {
                                                if table_collapsed {
                                                    this.w(graph_content_width)
                                                } else {
                                                    this.w(DefiniteLength::Fraction(graph_fraction))
                                                }
                                            })
                                            .h_full()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .on_scroll_wheel(cx.listener(Self::handle_graph_scroll))
                                            .on_mouse_move(cx.listener(Self::handle_graph_mouse_move))
                                            .on_click(cx.listener(Self::handle_graph_click))
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(Self::handle_graph_secondary_mouse_down),
                                            )
                                            .on_hover(cx.listener(|this, &is_hovered: &bool, _, cx| {
                                                if !is_hovered && this.hovered_entry_idx.is_some() {
                                                    this.hovered_entry_idx = None;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .relative()
                                                    .flex_1()
                                                    .h_full()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .child(graph_canvas),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .tab_index(2)
                                        .tab_group()
                                        .tab_stop(false)
                                        .map(|this| {
                                            if table_collapsed {
                                                this.flex_1()
                                            } else {
                                                this.w(DefiniteLength::Fraction(table_fraction))
                                            }
                                        })
                                        .h_full()
                                        .min_w_0()
                                        .child(commits_table),
                                ),
                        )
                        .child(render_redistributable_columns_resize_handles(
                            &self.column_widths,
                            Some(&self.column_visibility),
                            window,
                            cx,
                        )),
                    self.column_widths.clone(),
                    Some(self.column_visibility.clone()),
                )
            }))
        };

        div()
            .key_context("GitGraph")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().colors().editor_background)
            .on_action(cx.listener(|this, _: &OpenCommitView, window, cx| {
                this.open_selected_commit_view(window, cx);
            }))
            .on_action(cx.listener(Self::copy_selected_commit_sha))
            .on_action(cx.listener(|this, _: &CreatePatch, window, cx| {
                this.with_selected_commit(window, cx, commit_actions::create_patch)
            }))
            .on_action(cx.listener(|this, _: &CherryPick, window, cx| {
                this.with_selected_commit(window, cx, commit_actions::cherry_pick)
            }))
            .on_action(cx.listener(|this, _: &CheckoutRevision, window, cx| {
                this.with_selected_commit(window, cx, commit_actions::checkout)
            }))
            .on_action(cx.listener(|this, _: &CompareWithLocal, window, cx| {
                this.with_selected_commit_in_workspace(window, cx, commit_actions::compare_with_local)
            }))
            .on_action(cx.listener(|this, _: &ResetCurrentBranchToHere, window, cx| {
                this.with_selected_commit(window, cx, commit_actions::reset_current_branch)
            }))
            .on_action(cx.listener(|this, _: &RevertCommit, window, cx| {
                this.with_selected_commit(window, cx, commit_actions::revert)
            }))
            .on_action(cx.listener(|this, _: &UndoCommit, window, cx| {
                this.with_selected_commit(window, cx, |target, repository, workspace, window, cx| {
                    if target.is_head && target.parent_count > 0 {
                        commit_actions::undo_commit(repository, workspace, window, cx);
                    }
                })
            }))
            .on_action(cx.listener(|this, _: &DropCommit, window, cx| {
                this.with_selected_commit(window, cx, commit_actions::drop_commit)
            }))
            .on_action(
                cx.listener(|this, _: &PushUpToHere, window, cx| {
                    this.with_selected_commit(window, cx, push_up_to_here)
                }),
            )
            .on_action(cx.listener(|this, _: &NewBranch, window, cx| {
                this.with_selected_commit_in_workspace(window, cx, commit_actions::new_branch)
            }))
            .on_action(cx.listener(|this, _: &NewTag, window, cx| {
                this.with_selected_commit_in_workspace(window, cx, |target, repository, workspace, window, cx| {
                    create_tag_at_commit(target.sha, false, repository, workspace, window, cx);
                })
            }))
            .on_action(cx.listener(Self::go_to_child_commit))
            .on_action(cx.listener(Self::go_to_parent_commit))
            .on_action(cx.listener(Self::filter_by_user))
            .on_action(cx.listener(Self::copy_selected_commit_tag))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| this.show_search(window, cx)))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::extend_selection_up))
            .on_action(cx.listener(Self::extend_selection_down))
            .on_action(cx.listener(Self::open_range_diff))
            .on_action(cx.listener(Self::scroll_up))
            .on_action(cx.listener(Self::scroll_down))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::toggle_changed_files_view))
            .on_action(cx.listener(Self::focus_next_tab_stop))
            .on_action(cx.listener(Self::focus_previous_tab_stop))
            .on_action(cx.listener(|this, _: &SelectNextMatch, _window, cx| {
                this.select_next_match(cx);
            }))
            .on_action(cx.listener(|this, _: &SelectPreviousMatch, _window, cx| {
                this.select_previous_match(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleCaseSensitive, _window, cx| {
                this.search_state.case_sensitive = !this.search_state.case_sensitive;
                this.search_state.state.next_state();
                cx.emit(ItemEvent::Edit);
                cx.notify();
            }))
            .child(
                h_flex()
                    .size_full()
                    .when(is_repository_graph(&self.log_source), |this| this.child(self.render_branch_tree(cx)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.render_toolbar(is_loading || self.refreshing.is_some(), window, cx))
                            .child(
                                div().relative().flex_1().child(content).when(self.new_commit_count > 0, |this| {
                                    this.child(self.render_new_commits_pill(cx))
                                }),
                            ),
                    ),
            )
            .children(self.context_menu.as_ref().map(|context_menu| {
                deferred(
                    anchored().position(context_menu.position).anchor(Anchor::TopLeft).child(context_menu.menu.clone()),
                )
                .with_priority(1)
            }))
            .on_action(cx.listener(|this, _: &buffer_search::Deploy, window, cx| {
                this.show_search(window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &buffer_search::Dismiss, window, cx| {
                this.hide_search(window, cx);
                cx.stop_propagation();
            }))
    }
}

impl EventEmitter<ItemEvent> for GitGraph {}

impl Focusable for GitGraph {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.search_state.shown {
            self.search_state.editor.read(cx).focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

impl Item for GitGraph {
    type Event = ItemEvent;

    fn side_card(&self, cx: &App) -> Option<AnyView> {
        // While a reload reselects the commit, keep showing its details.
        let reselecting = self.pending_select_sha.is_some() && self.commit_details.read(cx).repository_id(cx).is_some();
        (self.selected_entry_idx.is_some() || reselecting).then(|| self.commit_details.clone().into())
    }

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::GitGraph))
    }

    fn is_permanent(&self, _: &App) -> bool {
        is_repository_graph(&self.log_source)
    }

    fn tab_tooltip_content(&self, cx: &App) -> Option<TabTooltipContent> {
        let repo_name = self.get_repository(cx).and_then(|repo| {
            repo.read(cx).work_directory_abs_path.file_name().map(|name| name.to_string_lossy().to_string())
        });
        let path_history_path = match &self.log_source {
            LogSource::Path(path) => Some(path.as_unix_str().to_string()),
            _ => None,
        };

        let title = self
            .title
            .clone()
            .unwrap_or_else(|| if path_history_path.is_some() { "Path History".into() } else { "Git History".into() });

        Some(TabTooltipContent::Custom(Box::new(Tooltip::element({
            move |_, _| {
                v_flex()
                    .child(Label::new(title.clone()))
                    .when_some(path_history_path.clone(), |this, path| {
                        this.child(Label::new(path).color(Color::Muted).size(LabelSize::Small))
                    })
                    .when_some(repo_name.clone(), |this, name| {
                        this.child(Label::new(name).color(Color::Muted).size(LabelSize::Small))
                    })
                    .into_any_element()
            }
        }))))
    }

    fn tab_content_text(&self, _detail: usize, cx: &App) -> SharedString {
        if let Some(title) = &self.title {
            return title.clone();
        }
        if let LogSource::Path(path) = &self.log_source {
            return path
                .as_ref()
                .file_name()
                .map(|name| SharedString::from(name.to_string()))
                .unwrap_or_else(|| SharedString::from(path.as_unix_str().to_string()));
        }

        self.get_repository(cx)
            .and_then(|repo| {
                repo.read(cx).work_directory_abs_path.file_name().map(|name| name.to_string_lossy().to_string())
            })
            .map_or_else(|| "Git Graph".into(), SharedString::from)
    }

    fn show_toolbar(&self) -> bool {
        false
    }

    fn to_item_events(event: &Self::Event, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }

    fn deactivated(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav_history) = self.nav_history.as_mut() {
            nav_history.push::<()>(None, None, cx);
        }
    }

    fn set_nav_history(&mut self, nav_history: ItemNavHistory, _window: &mut Window, _cx: &mut Context<Self>) {
        self.nav_history = Some(nav_history);
    }
}

/// The rows of a range selection, newer (upper) first; `None` for a single commit.
fn range_ends(anchor: Option<usize>, selected: Option<usize>) -> Option<(usize, usize)> {
    let (anchor, selected) = (anchor?, selected?);
    (anchor != selected).then(|| (anchor.min(selected), anchor.max(selected)))
}

/// `rows` with the one at `idx` put in or taken out, but never the last one, and the row that then
/// counts as selected last: `idx`, or the closest one left.
fn toggled_rows(mut rows: BTreeSet<usize>, idx: usize) -> (BTreeSet<usize>, usize) {
    if !rows.remove(&idx) || rows.is_empty() {
        rows.insert(idx);
    }
    let selected = rows.iter().copied().min_by_key(|row| row.abs_diff(idx)).unwrap_or(idx);
    (rows, selected)
}

/// Whether a log of `source` can leave out commits between two that it shows. One of a branch has
/// everything that its commits follow from.
const fn hides_commits(source: &LogSource) -> bool {
    match source {
        LogSource::All | LogSource::Branch(_) | LogSource::Sha(_) => false,
        LogSource::Range { .. } | LogSource::Path(_) | LogSource::ByAuthors { .. } => true,
    }
}

/// The rows to limit a selection's changes to, from the top: every one that is selected when the log
/// hides commits or a row between the ends isn't.
fn limiting_rows(
    (newer, older): (usize, usize),
    picked: Option<&BTreeSet<usize>>,
    hides_commits: bool,
) -> Option<Vec<usize>> {
    match picked {
        Some(rows) if hides_commits || rows.len() != older - newer + 1 => Some(rows.iter().copied().collect()),
        None if hides_commits => Some((newer..=older).collect()),
        _ => None,
    }
}

/// The rows highlighted for a range: its ends and the loaded `commits` that have a row.
fn range_row_set(
    newer: usize,
    older: usize,
    commits: &[Oid],
    row_of: impl Fn(&Oid) -> Option<usize>,
) -> FxHashSet<usize> {
    [newer, older].into_iter().chain(commits.iter().filter_map(row_of)).collect()
}

/// The commit to select when nothing is selected yet: the newest one, unless a
/// specific commit is still being loaded for selection.
fn newest_commit_to_select(selected: Option<usize>, has_pending: bool, commit_count: usize) -> Option<usize> {
    (selected.is_none() && !has_pending && commit_count > 0).then_some(0)
}

#[cfg(test)]
mod tests {

    use git::repository::Branch;

    use super::AllCommitCount;
    use super::Arc;
    use super::GraphData;
    use super::InitialGraphCommitData;
    use super::LineColor;
    use super::LogSource;
    use super::MainLine;
    use super::Oid;
    use super::Range;
    use super::RefContext;
    use super::RefKind;
    use super::RepoPath;
    use super::RepositoryId;
    use super::SharedString;
    use super::branch_filter_label;
    use super::case_insensitive_prefix_len;
    use super::commit_graph_repo;
    use super::commit_hash_match_range;
    use super::graph_data_source;
    use super::graph_repo_to_show;
    use super::history_reveal_path;
    use super::is_repository_graph;
    use super::kept_branch_filter;
    use super::loaded_index;
    use super::new_commits_label;
    use super::newest_commit_to_select;
    use super::range_ends;
    use super::range_row_set;
    use super::search_match_ranges;

    type TestCommit<'a> = (u8, &'a [u8], &'a [&'a str]);

    const LOCAL: LineColor = LineColor::Branch(RefKind::Local);
    const REMOTE: LineColor = LineColor::Branch(RefKind::Remote);

    /// `main` is checked out; `main` and `topic` track the branch of their name at `origin`.
    fn refs(branch_filter: Option<&str>) -> RefContext {
        let branch = |name: &str| Branch {
            is_head: name == "main",
            ref_name: format!("refs/heads/{name}").into(),
            upstream: Some(git::repository::Upstream {
                ref_name: format!("refs/remotes/origin/{name}").into(),
                tracking: git::repository::UpstreamTracking::Gone,
            }),
            most_recent_commit: None,
        };
        let remote = |name: &str| Branch {
            is_head: false,
            ref_name: format!("refs/remotes/{name}").into(),
            upstream: None,
            most_recent_commit: None,
        };
        let old = Branch { upstream: None, ..branch("old") };
        let branches = [branch("main"), branch("topic"), old, remote("origin/main"), remote("origin/topic")];
        let filter = branch_filter.map(|name| SharedString::from(name.to_string()));
        RefContext::from_branches(&branches, branches.first(), filter.as_ref())
    }

    /// The colour of each commit, newest first, given as (name, parents, decorations).
    fn commit_colors(refs: RefContext, commits: &[TestCommit]) -> Vec<LineColor> {
        let mut graph = GraphData::new();
        graph.set_refs(refs);
        graph.add_commits(&test_commits(commits));
        graph.commits.iter().map(|commit| commit.color).collect()
    }

    fn test_commits(commits: &[TestCommit]) -> Vec<Arc<InitialGraphCommitData>> {
        let oid = |id: u8| Oid::from_bytes(&[id; 20]).unwrap();
        commits
            .iter()
            .map(|(id, parents, refs)| {
                Arc::new(InitialGraphCommitData {
                    sha: oid(*id),
                    parents: parents.iter().map(|id| oid(*id)).collect(),
                    links: None,
                    ref_names: refs.iter().map(|name| SharedString::from(name.to_string())).collect(),
                })
            })
            .collect()
    }

    /// Four commits in a row with these labels, as the lead (`L`), its upstream (`U`) or otherwise (`-`).
    fn row(branch_filter: Option<&str>, labels: [&[&str]; 4]) -> String {
        let [a, b, c, d] = labels;
        let commits: [TestCommit; 4] = [(4, &[3], a), (3, &[2], b), (2, &[1], c), (1, &[], d)];
        let colors = commit_colors(refs(branch_filter), &commits);
        let letter = |color: LineColor| match color {
            LineColor::Main(MainLine::Lead) => 'L',
            LineColor::Main(MainLine::Upstream) => 'U',
            _ => '-',
        };
        colors.into_iter().map(letter).collect()
    }

    const IN_SYNC: [&[&str]; 4] = [&["HEAD -> main", "origin/main", "origin/HEAD"], &["old"], &["tag: v1"], &[]];
    const AHEAD: [&[&str]; 4] = [&["HEAD -> main"], &["old"], &["origin/main", "tag: v1"], &[]];
    const BEHIND: [&[&str]; 4] = [&["origin/main"], &["old"], &["HEAD -> main"], &["topic"]];

    #[test]
    fn test_only_the_current_branch_and_its_upstream_colour_its_line() {
        assert_eq!(row(None, IN_SYNC), "LLLL");
        assert_eq!(row(None, AHEAD), "LLUU");
        assert_eq!(row(None, BEHIND), "UULL");
    }

    #[test]
    fn test_the_filtered_branch_colours_its_line() {
        let main = Some("refs/heads/main");
        assert_eq!([row(main, IN_SYNC), row(main, AHEAD), row(main, BEHIND)], ["LLLL", "LLUU", "UULL"]);
        // A remote branch has no upstream: its line keeps its colour, past the local branch too.
        let remote = Some("refs/remotes/origin/main");
        assert_eq!([row(remote, IN_SYNC), row(remote, BEHIND)], ["LLLL", "LLLL"]);
        let topic: [&[&str]; 4] = [&["topic"], &["origin/topic"], &["HEAD -> main", "origin/main"], &[]];
        assert_eq!(row(Some("refs/heads/topic"), topic), "LUUU");
        // Without an upstream.
        assert_eq!(row(Some("refs/heads/old"), [&["old"], &["origin/main"], &["HEAD -> main"], &[]]), "LLLL");
    }

    #[test]
    fn test_detached_head_colours_its_line() {
        let labels = |head| {
            let commits: [TestCommit; 3] = [(3, &[2], &["origin/main", "main"]), (2, &[1], head), (1, &[], &["old"])];
            commit_colors(RefContext::from_branches(&[], None, None), &commits)
        };
        let lead = LineColor::Main(MainLine::Lead);
        assert_eq!(labels(&["HEAD"]), [LOCAL, lead, lead]);
        assert_eq!(labels(&[]), [LOCAL, LOCAL, LOCAL]);
    }

    #[test]
    fn test_diverged_lines_go_on_in_the_colour_of_the_current_branch() {
        let (lead, upstream) = (LineColor::Main(MainLine::Lead), LineColor::Main(MainLine::Upstream));
        // Whichever of them is newer, and so has the first lane.
        assert_eq!(
            commit_colors(refs(None), &[(3, &[1], &["origin/main"]), (2, &[1], &["HEAD -> main"]), (1, &[], &["old"])]),
            [upstream, lead, lead]
        );
        assert_eq!(
            commit_colors(refs(None), &[(3, &[1], &["HEAD -> main"]), (2, &[1], &["origin/main"]), (1, &[], &[])]),
            [lead, upstream, lead]
        );
    }

    #[test]
    fn test_lines_of_other_branches_keep_their_colour() {
        let lead = LineColor::Main(MainLine::Lead);
        // `topic` is newer, so it has the first lane; both fork from 1.
        assert_eq!(
            commit_colors(
                refs(None),
                &[
                    (5, &[4], &["topic"]),
                    (4, &[1], &["origin/topic"]),
                    (3, &[1], &["HEAD -> main"]),
                    (2, &[1], &["old"]),
                    (1, &[], &[]),
                ]
            ),
            [LOCAL, REMOTE, lead, LOCAL, lead]
        );
        assert_eq!(
            commit_colors(refs(None), &[(3, &[1], &["topic"]), (2, &[1], &["origin/topic"]), (1, &[], &[])]),
            [LOCAL, REMOTE, LOCAL]
        );
    }

    #[test]
    fn test_merged_lines_without_a_branch_take_turns_in_the_accents() {
        let lead = LineColor::Main(MainLine::Lead);
        assert_eq!(
            commit_colors(
                refs(None),
                &[(6, &[4, 5], &["HEAD -> main"]), (5, &[4], &[]), (4, &[1, 3], &[]), (3, &[1], &[]), (1, &[], &[]),]
            ),
            [lead, LineColor::Accent(0), lead, LineColor::Accent(1), lead]
        );
    }

    #[test]
    fn test_set_refs_colours_the_commits_anew() {
        let [a, b, c, d] = AHEAD;
        let mut graph = GraphData::new();
        graph.set_refs(refs(None));
        graph.add_commits(&test_commits(&[(4, &[3], a), (3, &[2], b), (2, &[1], c), (1, &[], d)]));
        graph.max_commit_count = AllCommitCount::FullyLoaded(4);
        let colors = |graph: &GraphData| graph.commits.iter().map(|commit| commit.color).collect::<Vec<_>>();
        let before = colors(&graph);
        graph.set_refs(refs(Some("refs/remotes/origin/main")));
        assert_ne!(colors(&graph), before);
        assert_eq!((graph.commits.len(), graph.lines.len()), (4, 3));
        assert!(matches!(graph.max_commit_count, AllCommitCount::FullyLoaded(4)));
        graph.set_refs(refs(None));
        assert_eq!(colors(&graph), before);
    }

    #[test]
    fn test_history_reveal_path() {
        let path = RepoPath::new("crates/ui/src/ui_input.rs").unwrap();
        assert_eq!(history_reveal_path(&LogSource::Path(path.clone())), Some(path));
        assert_eq!(history_reveal_path(&LogSource::All), None);
        assert_eq!(history_reveal_path(&LogSource::Branch("main".into())), None);
    }

    #[test]
    fn test_graph_data_source() {
        let main = SharedString::from("refs/remotes/origin/main");
        let path = LogSource::Path(RepoPath::new("README.md").unwrap());
        assert_eq!(graph_data_source(&LogSource::All, None, &[]), LogSource::All);
        assert_eq!(graph_data_source(&LogSource::All, Some(&main), &[]), LogSource::Branch(main.clone()));
        assert_eq!(graph_data_source(&path, Some(&main), &[]), path);
        assert_eq!(graph_data_source(&path, None, &[]), path);
    }

    #[test]
    fn test_authors_limit_the_source() {
        let authors = [git::authors::Author::new("Ann", "a@x")];
        let limited = graph_data_source(&LogSource::All, Some(&"refs/heads/main".into()), &authors);
        assert_eq!(limited.of_all_authors(), &LogSource::Branch("refs/heads/main".into()));
        assert!(matches!(limited, LogSource::ByAuthors { authors: by, .. } if by == authors));
    }

    #[test]
    fn test_a_limited_log_keeps_its_colours_and_tells_where_commits_are_left_out() {
        let commits: [TestCommit; 4] =
            [(4, &[3], &["HEAD -> main"]), (3, &[2], &[]), (2, &[1], &["old"]), (1, &[], &[])];
        let commits = test_commits(&commits);
        let refs = refs(None);
        let whole = super::line_colors(refs.clone(), &commits);
        let mut graph = GraphData::new();
        graph.set_refs(refs);
        graph.add_commits(&git::authors::limited_log(&commits, |oid| [3, 1].contains(&oid.as_bytes()[0])));
        // The label of the branch isn't in the list.
        assert_ne!(graph.commits[0].color, LineColor::Main(MainLine::Lead));
        graph.set_fixed_colors(whole);
        assert!(graph.commits.iter().all(|commit| commit.color == LineColor::Main(MainLine::Lead)));
        assert_eq!(graph.lines.iter().map(|line| line.is_direct).collect::<Vec<_>>(), [false]);
    }

    #[test]
    fn test_dashes() {
        let px = gpui::px;
        assert_eq!(super::dashes(px(8.), px(-20.)).collect::<Vec<_>>(), [(px(0.), px(3.)), (px(6.), px(8.))]);
        // Whole dashes and gaps are left out, so they stay where they are while scrolling.
        assert_eq!(
            super::dashes(px(1012.), px(1000.)).collect::<Vec<_>>(),
            [(px(996.), px(999.)), (px(1002.), px(1005.)), (px(1008.), px(1011.))]
        );
        assert_eq!(super::dashes(px(-4.), px(0.)).count(), 0);
    }

    #[test]
    fn test_branch_filter_label() {
        assert_eq!(branch_filter_label("refs/heads/feat/table"), "feat/table");
        assert_eq!(branch_filter_label("refs/remotes/origin/main"), "origin/main");
        assert_eq!(branch_filter_label("main"), "main");
    }

    #[test]
    fn test_default_column_fractions() {
        for (is_path_history, columns) in [(false, super::TABLE_COLUMN_COUNT + 1), (true, super::TABLE_COLUMN_COUNT)] {
            let fractions = super::default_column_fractions(is_path_history);
            assert_eq!(fractions.len(), columns);
            assert!((fractions.iter().sum::<f32>() - 1.).abs() < 0.001);
        }
    }

    #[test]
    fn test_toggled_branch_filter() {
        let main: gpui::SharedString = "refs/heads/main".into();
        let other: gpui::SharedString = "refs/heads/other".into();
        assert_eq!(super::toggled_branch_filter(None, &main), Some(main.clone()));
        assert_eq!(super::toggled_branch_filter(Some(&other), &main), Some(main.clone()));
        assert_eq!(super::toggled_branch_filter(Some(&main), &main), None);
    }

    #[test]
    fn test_update_target() {
        let branch = |ref_name: &str, upstream: Option<&str>, is_head| Branch {
            is_head,
            ref_name: ref_name.to_string().into(),
            upstream: upstream.map(|name| git::repository::Upstream {
                ref_name: name.to_string().into(),
                tracking: git::repository::UpstreamTracking::Gone,
            }),
            most_recent_commit: None,
        };
        let branches = [
            branch("refs/heads/copy", Some("refs/remotes/origin/master"), false),
            branch("refs/heads/fix", Some("refs/remotes/origin/hotfix"), false),
            branch("refs/heads/master", Some("refs/remotes/origin/master"), true),
            branch("refs/remotes/origin/hotfix", None, false),
            branch("refs/remotes/origin/master", None, false),
            branch("refs/remotes/origin/other", None, false),
        ];
        let target = |filter: Option<&str>| {
            let filter = filter.map(|filter| SharedString::from(filter.to_string()));
            let target = super::update_target(filter.as_ref(), &branches);
            (target.map(Branch::name), super::update_tooltip(target, filter.as_ref(), false))
        };
        assert_eq!(target(None), (Some("master"), "Update master (Pull with Rebase)".into()));
        assert_eq!(target(Some("refs/heads/fix")), (Some("fix"), "Update fix (Fast-Forward)".into()));
        assert_eq!(target(Some("refs/remotes/origin/hotfix")).0, Some("fix"));
        assert_eq!(target(Some("refs/remotes/origin/master")).0, Some("master"));
        assert_eq!(target(Some("refs/remotes/origin/other")), (None, "No local branch tracks origin/other".into()));
        assert!(super::update_target(None, &branches[..2]).is_none());
        assert_eq!(super::update_tooltip(None, None, false), "No branch is checked out");
        assert_eq!(super::update_tooltip(None, None, true), "Finish the rebase first");
    }

    #[test]
    fn test_kept_branch_filter() {
        let branch = |ref_name: &str| Branch {
            is_head: false,
            ref_name: ref_name.to_string().into(),
            upstream: None,
            most_recent_commit: None,
        };
        let branches = [branch("refs/heads/main"), branch("refs/remotes/origin/main")];
        let origin_main = SharedString::from("refs/remotes/origin/main");
        assert_eq!(kept_branch_filter(Some(origin_main.clone()), &branches), Some(origin_main));
        assert_eq!(kept_branch_filter(Some("refs/heads/gone".into()), &branches), None);
        assert_eq!(kept_branch_filter(None, &branches), None);
    }

    #[test]
    fn test_loaded_index() {
        assert_eq!(loaded_index(Some(2), 3), Some(2));
        assert_eq!(loaded_index(Some(3), 3), None);
        assert_eq!(loaded_index(Some(0), 0), None);
        assert_eq!(loaded_index(None, 3), None);
    }

    #[test]
    fn test_new_commits_label() {
        assert_eq!(new_commits_label(1), "1 new commit");
        assert_eq!(new_commits_label(3), "3 new commits");
    }

    #[test]
    fn test_is_repository_graph() {
        assert!(is_repository_graph(&LogSource::All));
        assert!(!is_repository_graph(&LogSource::Branch("main".into())));
        assert!(!is_repository_graph(&LogSource::Path(RepoPath::new("README.md").unwrap())));
    }

    #[test]
    fn test_commit_graph_repo() {
        let a = RepositoryId(1);
        let b = RepositoryId(2);
        assert_eq!(commit_graph_repo(Some(b), Some(a)), Some(b));
        assert_eq!(commit_graph_repo(Some(b), None), Some(b));
        assert_eq!(commit_graph_repo(None, Some(a)), Some(a));
        assert_eq!(commit_graph_repo(None, None), None);
    }

    #[test]
    fn test_graph_repo_to_show() {
        let a = RepositoryId(1);
        let b = RepositoryId(2);
        assert_eq!(graph_repo_to_show(Some(a), Some(a)), None);
        assert_eq!(graph_repo_to_show(Some(b), Some(a)), Some(b));
        assert_eq!(graph_repo_to_show(Some(a), None), Some(a));
        assert_eq!(graph_repo_to_show(None, Some(a)), None);
        assert_eq!(graph_repo_to_show(None, None), None);
    }

    #[test]
    fn test_range_ends_orders_the_rows_newer_first() {
        assert_eq!(range_ends(Some(5), Some(2)), Some((2, 5)));
        assert_eq!(range_ends(Some(2), Some(5)), Some((2, 5)));
        assert_eq!(range_ends(Some(3), Some(3)), None);
        assert_eq!(range_ends(None, Some(3)), None);
        assert_eq!(range_ends(Some(3), None), None);
    }

    #[test]
    fn test_toggled_rows() {
        let toggled = |rows: &[usize], idx| {
            let (rows, selected) = super::toggled_rows(rows.iter().copied().collect(), idx);
            (rows.into_iter().collect::<Vec<_>>(), selected)
        };
        assert_eq!(toggled(&[2], 5), (vec![2, 5], 5));
        assert_eq!(toggled(&[2, 5, 9], 5), (vec![2, 9], 2));
        assert_eq!(toggled(&[2, 5], 2), (vec![5], 5));
        // Something stays selected.
        assert_eq!(toggled(&[2], 2), (vec![2], 2));
    }

    #[test]
    fn test_limiting_rows() {
        let picked = |rows: &[usize]| Some(rows.iter().copied().collect::<std::collections::BTreeSet<_>>());
        // A whole range of a log that hides nothing is git's own range.
        assert_eq!(super::limiting_rows((2, 5), None, false), None);
        assert_eq!(super::limiting_rows((2, 4), picked(&[2, 3, 4]).as_ref(), false), None);
        assert_eq!(super::limiting_rows((2, 4), picked(&[2, 4]).as_ref(), false), Some(vec![2, 4]));
        assert_eq!(super::limiting_rows((2, 5), None, true), Some(vec![2, 3, 4, 5]));
        assert_eq!(super::limiting_rows((2, 5), picked(&[2, 3, 5]).as_ref(), true), Some(vec![2, 3, 5]));
    }

    #[test]
    fn test_hides_commits() {
        let oid = "1".repeat(40).parse::<Oid>().unwrap();
        assert!(!super::hides_commits(&LogSource::All));
        assert!(!super::hides_commits(&LogSource::Branch("refs/heads/main".into())));
        assert!(super::hides_commits(&LogSource::Range { older: oid, newer: oid }));
        assert!(super::hides_commits(&LogSource::Path(RepoPath::new("a.rs").unwrap())));
        let by_authors = LogSource::ByAuthors { source: Arc::new(LogSource::All), authors: Vec::new() };
        assert!(super::hides_commits(&by_authors));
    }

    #[test]
    fn test_range_row_set_has_the_ends_and_the_commits_with_a_row() {
        let oid = |hex: char| hex.to_string().repeat(40).parse::<Oid>().unwrap();
        let (a, b, unknown) = (oid('a'), oid('b'), oid('c'));
        let row_of = |commit: &Oid| {
            if *commit == a {
                Some(4)
            } else if *commit == b {
                Some(9)
            } else {
                None
            }
        };

        let rows = range_row_set(1, 6, &[], row_of);
        assert_eq!(rows, [1, 6].into_iter().collect());

        // A row between the ends that the diff doesn't sum up (3) stays out.
        let rows = range_row_set(1, 6, &[a, b, unknown], row_of);
        assert_eq!(rows, [1, 4, 6, 9].into_iter().collect());
    }

    #[test]
    fn test_newest_commit_to_select() {
        assert_eq!(newest_commit_to_select(None, false, 3), Some(0));
        assert_eq!(newest_commit_to_select(Some(2), false, 3), None);
        assert_eq!(newest_commit_to_select(None, true, 3), None);
        assert_eq!(newest_commit_to_select(None, false, 0), None);
    }

    #[test]
    fn test_search_match_ranges() {
        assert_eq!(search_match_ranges("Fix fix FIX", "fix", true), vec![4..7]);
        assert_eq!(search_match_ranges("Fix fix FIX", "fix", false), vec![0..3, 4..7, 8..11]);
        assert_eq!(search_match_ranges("aaaa", "aa", false), vec![0..2, 2..4]);
        assert_eq!(search_match_ranges("anything", "", false), Vec::<Range<usize>>::new());
        assert_eq!(search_match_ranges("no match", "xyz", false), Vec::<Range<usize>>::new());
        // Lowercasing `İ` changes its byte length; ranges must stay in original offsets.
        assert_eq!(search_match_ranges("İx fix", "fix", false), vec![4..7]);
        assert_eq!(search_match_ranges("Ünïcode ÜNÏ", "ünï", false), vec![0..5, 10..15]);
    }

    #[test]
    fn test_case_insensitive_prefix_len() {
        assert_eq!(case_insensitive_prefix_len("FooBar", "foo"), Some(3));
        assert_eq!(case_insensitive_prefix_len("Foo", "foo"), Some(3));
        assert_eq!(case_insensitive_prefix_len("Fo", "foo"), None);
        assert_eq!(case_insensitive_prefix_len("Bar", "foo"), None);
        assert_eq!(case_insensitive_prefix_len("ÄBC", "äb"), Some(3));
    }

    #[test]
    fn test_commit_hash_match_range() {
        assert_eq!(commit_hash_match_range("abc1234", "ABC1234"), Some(0..7));
        assert_eq!(commit_hash_match_range("abc1234", "abc1234def"), Some(0..7));
        assert_eq!(commit_hash_match_range("abc1234", "abc1235"), None);
        assert_eq!(commit_hash_match_range("abc1234", "abc"), None);
        assert_eq!(commit_hash_match_range("abc1234", "fix bug"), None);
    }
}
