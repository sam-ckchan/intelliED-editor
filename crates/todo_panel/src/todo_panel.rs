//! The TODO tool window (left dock), as in IntelliJ: the project's lines that match a pattern, by
//! file, limited to some folders if asked. See `spec/ui-layout.md`.

mod scan;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use editor::Editor;
use editor::EditorEvent;
use file_icons::FileIcons;
use gpui::Action;
use gpui::App;
use gpui::AppContext as _;
use gpui::AsyncWindowContext;
use gpui::Context;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::HighlightStyle;
use gpui::Render;
use gpui::ScrollStrategy;
use gpui::StyledText;
use gpui::Subscription;
use gpui::Task;
use gpui::UniformListScrollHandle;
use gpui::WeakEntity;
use gpui::Window;
use gpui::actions;
use gpui::uniform_list;
use language::Point;
use project::Event as ProjectEvent;
use project::Project;
use project::ProjectPath;
use regex::Regex;
use theme::ActiveTheme as _;
use ui::Tooltip;
use ui::prelude::*;
use util::ResultExt as _;
use util::paths::PathMatcher;
use workspace::Workspace;
use workspace::dock::DockPosition;
use workspace::dock::Panel;
use workspace::dock::PanelEvent;

use crate::scan::DEFAULT_PATTERN;
use crate::scan::ScannedFile;
use crate::scan::TodoItem;
use crate::scan::passes_filter;
use crate::scan::path_filter;
use crate::scan::pattern_regex;
use crate::scan::scan_files;

actions!(
    todo_panel,
    [
        /// Shows or hides the TODO tool window.
        ToggleFocus,
    ]
);

const FILTER_DEBOUNCE: Duration = Duration::from_millis(250);
const CHANGE_DEBOUNCE: Duration = Duration::from_millis(500);
/// More changed files than this at once are a checkout or the first load: scan everything.
const MAX_CHANGED_FILES: usize = 500;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &ToggleFocus, window, cx| {
            workspace.toggle_panel_focus::<TodoPanel>(window, cx);
        });
    })
    .detach();
}

/// Holds the pattern while it isn't the default one.
fn pattern_file() -> PathBuf {
    paths::data_dir().join("todo-pattern")
}

fn save_pattern(pattern: &str, file: &std::path::Path) -> std::io::Result<()> {
    if pattern != DEFAULT_PATTERN && !pattern.trim().is_empty() {
        return std::fs::write(file, pattern);
    }
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    File { path: ProjectPath, count: usize, collapsed: bool },
    Item { path: ProjectPath, item: TodoItem },
}

/// The visible rows: each file, then its items unless it is collapsed.
fn rows(files: &BTreeMap<ProjectPath, ScannedFile>, collapsed: &BTreeSet<ProjectPath>) -> Vec<Row> {
    let mut rows = Vec::new();
    for (path, file) in files {
        let collapsed = collapsed.contains(path);
        rows.push(Row::File { path: path.clone(), count: file.items.len(), collapsed });
        if !collapsed {
            rows.extend(file.items.iter().map(|item| Row::Item { path: path.clone(), item: item.clone() }));
        }
    }
    rows
}

/// IntelliJ's "Found 12 TODO items in 5 files".
fn summary(items: usize, files: usize) -> String {
    let plural = |count: usize| if count == 1 { "" } else { "s" };
    if items == 0 {
        return "No TODO items found".into();
    }
    format!("Found {items} TODO item{} in {files} file{}", plural(items), plural(files))
}

/// The row `step` away from `selected`; the first or last one when nothing is selected.
fn row_after(selected: Option<usize>, step: isize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match selected {
        None if step < 0 => last,
        None => 0,
        Some(selected) => selected.saturating_add_signed(step).min(last),
    })
}

pub struct TodoPanel {
    focus_handle: FocusHandle,
    workspace: WeakEntity<Workspace>,
    project: Entity<Project>,
    pattern_editor: Entity<Editor>,
    folder_editor: Entity<Editor>,
    regex: Regex,
    folders: PathMatcher,
    /// What is wrong with the pattern or the folders; the last valid ones stay in use.
    filter_error: Option<SharedString>,
    files: BTreeMap<ProjectPath, ScannedFile>,
    collapsed: BTreeSet<ProjectPath>,
    rows: Vec<Row>,
    selected: Option<usize>,
    scroll_handle: UniformListScrollHandle,
    active: bool,
    /// Something changed since the last scan while the tool window was hidden.
    stale: bool,
    scanning: bool,
    changed: BTreeSet<ProjectPath>,
    scan_task: Option<Task<()>>,
    filter_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl TodoPanel {
    pub async fn load(workspace: WeakEntity<Workspace>, mut cx: AsyncWindowContext) -> anyhow::Result<Entity<Self>> {
        let pattern = cx
            .background_spawn(async { std::fs::read_to_string(pattern_file()).ok() })
            .await
            .filter(|pattern| pattern_regex(pattern).is_ok())
            .unwrap_or_else(|| DEFAULT_PATTERN.to_string());
        workspace.update_in(&mut cx, |workspace, window, cx| {
            let project = workspace.project().clone();
            let workspace = workspace.weak_handle();
            cx.new(|cx| Self::new(pattern, project, workspace, window, cx))
        })
    }

    fn new(
        pattern: String,
        project: Entity<Project>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let regex =
            pattern_regex(&pattern).or_else(|_| pattern_regex(DEFAULT_PATTERN)).expect("the default pattern is valid");
        let pattern_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text(DEFAULT_PATTERN, window, cx);
            editor.set_text(pattern, window, cx);
            editor
        });
        let folder_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("All folders (e.g. src/main, *.java)", window, cx);
            editor
        });
        let on_edit = |this: &mut Self, _: Entity<Editor>, event: &EditorEvent, cx: &mut Context<Self>| {
            if matches!(event, EditorEvent::BufferEdited) {
                this.filter_edited(cx);
            }
        };
        let subscriptions = vec![
            cx.subscribe(&pattern_editor, on_edit),
            cx.subscribe(&folder_editor, on_edit),
            cx.subscribe(&project, |this, _, event, cx| this.on_project_event(event, cx)),
        ];
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            project,
            pattern_editor,
            folder_editor,
            regex,
            folders: PathMatcher::default(),
            filter_error: None,
            files: BTreeMap::new(),
            collapsed: BTreeSet::new(),
            rows: Vec::new(),
            selected: None,
            scroll_handle: UniformListScrollHandle::new(),
            active: false,
            stale: true,
            scanning: false,
            changed: BTreeSet::new(),
            scan_task: None,
            filter_task: None,
            _subscriptions: subscriptions,
        }
    }

    fn filter_edited(&mut self, cx: &Context<Self>) {
        self.filter_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FILTER_DEBOUNCE).await;
            this.update(cx, |this, cx| this.apply_filter(cx)).ok();
        }));
    }

    fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let pattern = self.pattern_editor.read(cx).text(cx);
        let folders = path_filter(&self.folder_editor.read(cx).text(cx));
        self.filter_error = match (pattern_regex(&pattern), folders) {
            (Err(error), _) => Some(format!("Pattern: {}", last_line(&error.to_string())).into()),
            (_, Err(error)) => Some(format!("Folders: {}", last_line(&error.to_string())).into()),
            (Ok(regex), Ok(folders)) => {
                if regex.as_str() != self.regex.as_str() {
                    cx.background_spawn(async move { save_pattern(&pattern, &pattern_file()).log_err() }).detach();
                }
                self.regex = regex;
                self.folders = folders;
                self.scan_all(Duration::ZERO, cx);
                None
            }
        };
        cx.notify();
    }

    fn on_project_event(&mut self, event: &ProjectEvent, cx: &mut Context<Self>) {
        match event {
            ProjectEvent::WorktreeUpdatedEntries(worktree_id, changes) => {
                if !self.active {
                    self.stale = true;
                    return;
                }
                let changed: Vec<_> = changes
                    .iter()
                    .map(|(path, ..)| ProjectPath { worktree_id: *worktree_id, path: path.clone() })
                    .filter(|path| self.files.contains_key(path) || !self.is_ignored(path, cx))
                    .collect();
                if !changed.is_empty() {
                    self.changed.extend(changed);
                    // A running full scan takes them up when it is done.
                    if !self.scanning {
                        self.scan_changed_or_all(cx);
                    }
                }
            }
            ProjectEvent::WorktreeAdded(_) | ProjectEvent::WorktreeRemoved(_) => {
                self.stale = true;
                if self.active {
                    self.scan_all(CHANGE_DEBOUNCE, cx);
                }
            }
            _ => {}
        }
    }

    /// Build output, which changes all the time.
    fn is_ignored(&self, path: &ProjectPath, cx: &App) -> bool {
        self.project.read(cx).entry_for_path(path, cx).is_some_and(|entry| entry.is_ignored)
    }

    fn scan_changed_or_all(&mut self, cx: &mut Context<Self>) {
        if self.changed.len() > MAX_CHANGED_FILES {
            self.scan_all(CHANGE_DEBOUNCE, cx);
        } else {
            self.scan_changed(cx);
        }
    }

    /// The file at `path` if the tool window looks into it: not ignored by git, not a library's.
    fn file_to_scan(&self, path: &ProjectPath, cx: &App) -> Option<(ProjectPath, PathBuf)> {
        let worktree = self.project.read(cx).worktree_for_id(path.worktree_id, cx)?.read(cx);
        if !worktree.is_visible() || worktree.library_name().is_some() || !passes_filter(&self.folders, &path.path) {
            return None;
        }
        let entry = worktree.entry_for_path(&path.path)?;
        (entry.is_file() && !entry.is_ignored).then(|| (path.clone(), worktree.absolutize(&path.path)))
    }

    fn all_files(&self, cx: &App) -> Vec<(ProjectPath, PathBuf)> {
        self.project
            .read(cx)
            .visible_worktrees(cx)
            .map(|worktree| worktree.read(cx))
            .filter(|worktree| worktree.library_name().is_none())
            .flat_map(|worktree| {
                worktree.files(false, 0).filter(|entry| passes_filter(&self.folders, &entry.path)).map(|entry| {
                    let path = ProjectPath { worktree_id: worktree.id(), path: entry.path.clone() };
                    (path, worktree.absolutize(&entry.path))
                })
            })
            .collect()
    }

    fn scan_all(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.scanning = true;
        self.scan_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let Ok((files, regex)) = this.update(cx, |this, cx| {
                this.stale = false;
                this.changed.clear();
                (this.all_files(cx), this.regex.clone())
            }) else {
                return;
            };
            let scanned = scan_files(files, regex, cx.background_executor().clone()).await;
            this.update(cx, |this, cx| {
                this.files.clear();
                this.scanning = false;
                this.take_scanned(scanned, cx);
                if !this.changed.is_empty() {
                    this.scan_changed_or_all(cx);
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn scan_changed(&mut self, cx: &Context<Self>) {
        self.scan_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHANGE_DEBOUNCE).await;
            let Ok((changed, files, regex)) = this.read_with(cx, |this, cx| {
                let files = this.changed.iter().filter_map(|path| this.file_to_scan(path, cx)).collect();
                (this.changed.clone(), files, this.regex.clone())
            }) else {
                return;
            };
            let scanned = scan_files(files, regex, cx.background_executor().clone()).await;
            this.update(cx, |this, cx| {
                // Paths leave the set only here, so a scan replaced by a later one loses none.
                for path in &changed {
                    this.changed.remove(path);
                    this.files.remove(path);
                }
                this.take_scanned(scanned, cx);
            })
            .ok();
        }));
    }

    fn take_scanned(&mut self, scanned: Vec<ScannedFile>, cx: &mut Context<Self>) {
        self.files
            .extend(scanned.into_iter().filter(|file| !file.items.is_empty()).map(|file| (file.path.clone(), file)));
        self.update_rows(cx);
    }

    /// Lists the rows anew, keeping the selection on the same file or line.
    fn update_rows(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected.and_then(|ix| self.rows.get(ix)).cloned();
        self.rows = rows(&self.files, &self.collapsed);
        self.selected = selected.and_then(|selected| {
            self.rows.iter().position(|row| match (row, &selected) {
                (Row::File { path, .. }, Row::File { path: selected, .. }) => path == selected,
                (row, selected) => row == selected,
            })
        });
        cx.notify();
    }

    fn collapse_all(&mut self, cx: &mut Context<Self>) {
        // A second click expands them again.
        self.collapsed = if self.collapsed.len() < self.files.len() {
            self.files.keys().cloned().collect()
        } else {
            BTreeSet::new()
        };
        self.update_rows(cx);
    }

    fn reset_pattern(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.pattern_editor.update(cx, |editor, cx| editor.set_text(DEFAULT_PATTERN, window, cx));
    }

    fn select(&mut self, step: isize, cx: &mut Context<Self>) {
        self.selected = row_after(self.selected, step, self.rows.len());
        if let Some(selected) = self.selected {
            self.scroll_handle.scroll_to_item(selected, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn select_next(&mut self, _: &menu::SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.select(1, cx);
    }

    fn select_previous(&mut self, _: &menu::SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.select(-1, cx);
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected {
            self.activate_row(selected, window, cx);
        }
    }

    /// Folds or unfolds a file, or opens an item's line.
    fn activate_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(ix);
        cx.notify();
        let (path, item) = match self.rows.get(ix) {
            Some(Row::File { path, collapsed, .. }) => {
                if *collapsed {
                    self.collapsed.remove(path);
                } else {
                    self.collapsed.insert(path.clone());
                }
                self.update_rows(cx);
                return;
            }
            Some(Row::Item { path, item }) => (path.clone(), item.clone()),
            None => return,
        };
        let Ok(open) = self
            .workspace
            .update(cx, |workspace, cx| workspace.open_path_preview(path, None, true, true, true, window, cx))
        else {
            return;
        };
        cx.spawn_in(window, async move |_, cx| {
            let editor = open.await.log_err()?.downcast::<Editor>()?;
            editor
                .update_in(cx, |editor, window, cx| {
                    editor.go_to_singleton_buffer_point(Point::new(item.line, item.column), window, cx);
                })
                .ok()
        })
        .detach();
    }

    fn render_row(&self, ix: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = cx.theme().colors();
        let row = h_flex()
            .id(("todo-row", ix))
            .w_full()
            .h(rems(1.75))
            .pr_2()
            .gap_1p5()
            .when(self.selected == Some(ix), |row| row.bg(colors.ghost_element_selected))
            .hover(|style| style.bg(colors.ghost_element_hover))
            .on_click(cx.listener(move |this, _, window, cx| this.activate_row(ix, window, cx)));
        Some(match self.rows.get(ix)? {
            Row::File { path, count, collapsed } => {
                let file = self.files.get(path)?;
                let chevron = if *collapsed { IconName::ChevronRight } else { IconName::ChevronDown };
                let icon = FileIcons::get_icon_for_file(&file.abs_path, None, cx).map(Icon::from_path);
                let folder = path.path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
                row.pl_2()
                    .child(Icon::new(chevron).size(IconSize::XSmall).color(Color::Muted))
                    .children(icon.map(|icon| icon.size(IconSize::Small).color(Color::Muted)))
                    .child(Label::new(path.path.file_name().unwrap_or_default().to_string()).single_line())
                    .child(Label::new(count.to_string()).color(Color::Muted).size(LabelSize::Small))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Label::new(folder).color(Color::Muted).size(LabelSize::Small).truncate_start()),
                    )
                    .into_any_element()
            }
            Row::Item { item, .. } => {
                let highlight = HighlightStyle { color: Some(cx.theme().status().warning), ..Default::default() };
                row.pl_8()
                    .child(
                        div()
                            .flex_none()
                            .child(Label::new((item.line + 1).to_string()).color(Color::Muted).size(LabelSize::Small)),
                    )
                    .child(
                        div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(
                            StyledText::new(item.text.clone()).with_highlights([(item.matched.clone(), highlight)]),
                        ),
                    )
                    .into_any_element()
            }
        })
    }

    fn render_filters(&self, cx: &Context<Self>) -> impl IntoElement {
        let border = cx.theme().colors().border;
        let field = |icon: IconName, tooltip: &'static str, editor: &Entity<Editor>| {
            h_flex()
                .id(tooltip)
                .w_full()
                .h_7()
                .px_1p5()
                .gap_1p5()
                .border_1()
                .border_color(border)
                .rounded_md()
                .tooltip(Tooltip::text(tooltip))
                .child(Icon::new(icon).size(IconSize::Small).color(Color::Muted))
                .child(div().flex_1().min_w_0().child(editor.clone()))
        };
        let is_default = self.pattern_editor.read(cx).text(cx) == DEFAULT_PATTERN;
        v_flex()
            .flex_none()
            .px_2()
            .pb_1()
            .gap_1()
            .child(field(IconName::Regex, "Pattern: a regular expression, ignoring case", &self.pattern_editor).when(
                !is_default,
                |field| {
                    field.child(
                        IconButton::new("todo-reset-pattern", IconName::Undo)
                            .icon_size(IconSize::Small)
                            .icon_color(Color::Muted)
                            .tooltip(Tooltip::text("Reset to TODO and FIXME"))
                            .on_click(cx.listener(|this, _, window, cx| this.reset_pattern(window, cx))),
                    )
                },
            ))
            .child(field(IconName::Folder, "Folders, files or globs, separated by commas", &self.folder_editor))
            .child(match &self.filter_error {
                Some(error) => Label::new(error.clone()).color(Color::Error).size(LabelSize::Small),
                None if self.scanning && self.files.is_empty() => {
                    Label::new("Searching…").color(Color::Muted).size(LabelSize::Small)
                }
                None => {
                    let items = self.files.values().map(|file| file.items.len()).sum();
                    Label::new(summary(items, self.files.len())).color(Color::Muted).size(LabelSize::Small)
                }
            })
    }
}

/// The reason in a multi-line error of the regex and glob parsers.
fn last_line(error: &str) -> &str {
    error.lines().last().unwrap_or_default().trim().trim_start_matches("error: ")
}

impl Render for TodoPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("TodoPanel menu")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::confirm))
            .size_full()
            .child(self.render_filters(cx))
            .child(
                uniform_list(
                    "todo-rows",
                    self.rows.len(),
                    cx.processor(|this, range: Range<usize>, _, cx| {
                        range.filter_map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .min_h_0()
                .track_scroll(&self.scroll_handle),
            )
    }
}

impl EventEmitter<PanelEvent> for TodoPanel {}

impl Focusable for TodoPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Panel for TodoPanel {
    fn persistent_name() -> &'static str {
        "TODO Panel"
    }

    fn panel_key() -> &'static str {
        "TodoPanel"
    }

    fn position(&self, _: &Window, _: &App) -> DockPosition {
        DockPosition::Left
    }

    fn default_size(&self, _: &Window, _: &App) -> Pixels {
        px(340.)
    }

    fn icon(&self, _: &Window, _: &App) -> Option<IconName> {
        Some(IconName::ListTodo)
    }

    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        Some("TODO")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }

    fn render_header_buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let button = |id: &'static str, icon: IconName, tooltip: &'static str| {
            IconButton::new(id, icon)
                .icon_size(IconSize::Small)
                .icon_color(Color::Muted)
                .tooltip(Tooltip::text(tooltip))
        };
        Some(
            h_flex()
                .gap_0p5()
                .child(
                    button("todo-refresh", IconName::RotateCw, "Refresh")
                        .on_click(cx.listener(|this, _, _, cx| this.scan_all(Duration::ZERO, cx))),
                )
                .child(
                    button("todo-collapse-all", IconName::ChevronDownUp, "Collapse or Expand All")
                        .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
                )
                .into_any_element(),
        )
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        if active && self.stale {
            self.scan_all(Duration::ZERO, cx);
        }
    }

    fn activation_priority(&self) -> u32 {
        7
    }
}

#[cfg(test)]
mod tests {
    use project::WorktreeId;
    use util::rel_path::RelPath;

    use super::*;

    fn file(path: &str, items: usize) -> (ProjectPath, ScannedFile) {
        let path = ProjectPath {
            worktree_id: WorktreeId::from_usize(1),
            path: RelPath::new(std::path::Path::new(path)).unwrap().into_arc(),
        };
        let item = |line| TodoItem { line, column: 0, text: "TODO".into(), matched: 0..4 };
        let items = (0..items as u32).map(item).collect();
        (path.clone(), ScannedFile { path, abs_path: PathBuf::new(), items })
    }

    #[test]
    fn test_rows() {
        let files = BTreeMap::from([file("a", 2), file("b", 1)]);
        assert_eq!(rows(&files, &BTreeSet::new()).len(), 5);
        let collapsed = BTreeSet::from([file("a", 0).0]);
        let rows = rows(&files, &collapsed);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], Row::File { path: file("a", 0).0, count: 2, collapsed: true });
        assert!(matches!(&rows[2], Row::Item { path, .. } if *path == file("b", 0).0));
    }

    #[test]
    fn test_summary() {
        assert_eq!(summary(0, 0), "No TODO items found");
        assert_eq!(summary(1, 1), "Found 1 TODO item in 1 file");
        assert_eq!(summary(12, 5), "Found 12 TODO items in 5 files");
    }

    #[test]
    fn test_row_after() {
        assert_eq!(row_after(None, 1, 3), Some(0));
        assert_eq!(row_after(None, -1, 3), Some(2));
        assert_eq!(row_after(Some(2), 1, 3), Some(2));
        assert_eq!(row_after(Some(0), -1, 3), Some(0));
        assert_eq!(row_after(Some(1), 1, 0), None);
    }

    #[test]
    fn test_save_pattern() {
        let file = std::env::temp_dir().join(format!("todo-pattern-{}", std::process::id()));
        save_pattern(DEFAULT_PATTERN, &file).unwrap();
        assert!(!file.exists());
        save_pattern("hack", &file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "hack");
        save_pattern(DEFAULT_PATTERN, &file).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn test_last_line() {
        let error = pattern_regex("(").unwrap_err().to_string();
        assert_eq!(last_line(&error), "unclosed group");
        assert_eq!(last_line(""), "");
    }
}
