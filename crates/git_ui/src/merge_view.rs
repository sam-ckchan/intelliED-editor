//! The merge editor, after IntelliJ's: your version, the result, and theirs side by side. The
//! result is a scratch buffer that starts as the base; Apply writes it to the file and stages it.

use std::any::TypeId;
use std::ops::Range;

use anyhow::Context as _;
use anyhow::Result;
use editor::Anchor;
use editor::Editor;
use editor::EditorEvent;
use editor::MultiBufferOffset;
use editor::RowHighlightOptions;
use editor::SelectionEffects;
use editor::scroll::Autoscroll;
use git::repository::RepoPath;
use gpui::App;
use gpui::AppContext as _;
use gpui::AsyncWindowContext;
use gpui::Context;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::Hsla;
use gpui::PathBuilder;
use gpui::Pixels;
use gpui::PromptLevel;
use gpui::Render;
use gpui::WeakEntity;
use gpui::Window;
use gpui::canvas;
use gpui::point;
use language::Buffer;
use language::BufferEvent;
use language::Capability;
use language::Point;
use language::TransactionId;
use language::language_settings::SoftWrap;
use project::git_store::Repository;
use rustc_hash::FxHashMap;
use ui::Tooltip;
use ui::prelude::*;
use workspace::Item;
use workspace::Workspace;

use crate::commit_actions::run_git;
use crate::conflicts_modal;
use crate::conflicts_modal::Operation;
use crate::git_panel::show_error_toast;
use crate::merge_model::ChangeKind;
use crate::merge_model::MergeChange;
use crate::merge_model::Progress;
use crate::merge_model::ResultEdit;
use crate::merge_model::Side;
use crate::merge_model::accept;
use crate::merge_model::ignore;
use crate::merge_model::map_row;
use crate::merge_model::merge_changes;

const DIVIDER_WIDTH: Pixels = px(44.);

/// Marks the rows of unsettled changes in the three editors.
struct MergeChangeRows;

pub(crate) struct MergeView {
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    path: RepoPath,
    /// The file in the project, which gets the result.
    file: Entity<Buffer>,
    yours: Entity<Editor>,
    result: Entity<Editor>,
    theirs: Entity<Editor>,
    /// The commit each side comes from.
    details: [SharedString; 2],
    changes: Vec<TrackedChange>,
    /// What each edit of the result by a button settled, for undo and redo.
    settled_by: FxHashMap<TransactionId, Vec<(usize, Progress, Progress)>>,
    /// The change the arrows last went to.
    current: Option<usize>,
    applying: bool,
}

struct TrackedChange {
    change: MergeChange,
    progress: Progress,
    /// Where the change is in the result; text typed at its edges is part of it.
    result: Range<Anchor>,
}

/// What a button does to one change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resolution {
    Accept(Side),
    Ignore(Side),
    /// Takes the word-level merge of a conflict.
    Merged,
}

impl MergeView {
    pub fn open(
        repo: Entity<Repository>,
        path: RepoPath,
        operation: Operation,
        workspace: WeakEntity<Workspace>,
        window: &Window,
        cx: &App,
    ) {
        window
            .spawn(cx, async move |cx| {
                if let Err(error) = Self::load(repo, path, &operation, workspace.clone(), cx).await
                    && let Some(workspace) = workspace.upgrade()
                {
                    cx.update(|_, cx| show_error_toast(workspace, "merge", error, cx)).ok();
                }
            })
            .detach();
    }

    async fn load(
        repo: Entity<Repository>,
        path: RepoPath,
        operation: &Operation,
        workspace: WeakEntity<Workspace>,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let mut versions = repo.update(cx, |repo, _| repo.load_conflict_versions(&path)).await??;
        let base = std::mem::take(&mut versions[0]);
        let yours = std::mem::take(&mut versions[operation.stage(Side::Yours) - 1]);
        let theirs = std::mem::take(&mut versions[operation.stage(Side::Theirs) - 1]);
        let mut details = [SharedString::from("Uncommitted changes"), SharedString::default()];
        for (side, detail) in [Side::Yours, Side::Theirs].into_iter().zip(&mut details) {
            if let Some(revision) = operation.revision(side) {
                let args = ["show", "--no-patch", "--format=%h %s", revision].map(str::to_owned).to_vec();
                let line = run_git(&repo, None, args, Vec::new(), cx).await.unwrap_or_default();
                *detail = line.trim().to_owned().into();
            }
        }
        let project_path = repo
            .read_with(cx, |repo, cx| repo.repo_path_to_project_path(&path, cx))
            .context("the file is outside the project")?;
        let file = workspace
            .update(cx, |workspace, cx| {
                workspace.project().update(cx, |project, cx| project.open_buffer(project_path, cx))
            })?
            .await?;
        let changes = {
            let (yours, base, theirs) = (yours.clone(), base.clone(), theirs.clone());
            cx.background_spawn(async move { merge_changes(&yours, &base, &theirs) }).await
        };
        workspace.update_in(cx, |workspace, window, cx| {
            let handle = cx.weak_entity();
            let view =
                cx.new(|cx| Self::new(repo, handle, path, file, [yours, base, theirs], details, changes, window, cx));
            workspace.add_item_to_active_pane(Box::new(view), None, true, window, cx);
        })
    }

    fn new(
        repo: Entity<Repository>,
        workspace: WeakEntity<Workspace>,
        path: RepoPath,
        file: Entity<Buffer>,
        texts: [String; 3],
        details: [SharedString; 2],
        changes: Vec<MergeChange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let [yours, result, theirs] = texts;
        let mut editor = |text: String, read_only: bool| {
            let buffer = cx.new(|cx| {
                let mut buffer = Buffer::local(text, cx);
                if let Some(registry) = file.read(cx).language_registry() {
                    buffer.set_language_registry(registry);
                }
                buffer.set_language(file.read(cx).language().cloned(), cx);
                if read_only {
                    buffer.set_capability(Capability::ReadOnly, cx);
                }
                buffer
            });
            cx.new(|cx| {
                let mut editor = Editor::for_buffer(buffer, None, window, cx);
                editor.set_read_only(read_only);
                editor.set_soft_wrap_mode(SoftWrap::None, cx);
                editor.set_show_wrap_guides(false, cx);
                editor.set_show_runnables(false, cx);
                editor.hide_minimap_by_default(window, cx);
                editor
            })
        };
        let (yours, result, theirs) = (editor(yours, true), editor(result, false), editor(theirs, true));

        for editor in [&yours, &result, &theirs] {
            cx.subscribe_in(editor, window, |this, editor, event, window, cx| match event {
                EditorEvent::ScrollPositionChanged { local: true, .. } => this.sync_scroll(editor, window, cx),
                EditorEvent::Edited { transaction_id } => this.replay(*transaction_id, false, cx),
                EditorEvent::TransactionUndone { transaction_id } => this.replay(*transaction_id, true, cx),
                _ => {}
            })
            .detach();
        }

        // A file that wasn't open yet gets its language a moment later.
        cx.subscribe(&file, |this, file, event, cx| {
            if !matches!(event, BufferEvent::LanguageChanged(_)) {
                return;
            }
            let language = file.read(cx).language().cloned();
            for editor in [&this.yours, &this.result, &this.theirs] {
                if let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() {
                    buffer.update(cx, |buffer, cx| buffer.set_language(language.clone(), cx));
                }
            }
        })
        .detach();

        let snapshot = result.read(cx).buffer().read(cx).snapshot(cx);
        let changes = changes
            .into_iter()
            .map(|change| TrackedChange {
                result: snapshot.anchor_before(MultiBufferOffset(change.base.start))
                    ..snapshot.anchor_after(MultiBufferOffset(change.base.end)),
                change,
                progress: Progress::default(),
            })
            .collect();
        let mut this = Self {
            repo,
            workspace,
            path,
            file,
            yours,
            result,
            theirs,
            details,
            changes,
            settled_by: FxHashMap::default(),
            current: None,
            applying: false,
        };
        this.highlight(cx);
        this.go_to_change(true, window, cx);
        this
    }

    const fn side(&self, side: Side) -> &Entity<Editor> {
        match side {
            Side::Yours => &self.yours,
            Side::Theirs => &self.theirs,
        }
    }

    /// A change's rows in a side's editor.
    fn side_rows(&self, change: &MergeChange, side: Side, cx: &App) -> Range<u32> {
        let snapshot = self.side(side).read(cx).buffer().read(cx).snapshot(cx);
        let range = change.range(side);
        rows(
            snapshot.offset_to_point(MultiBufferOffset(range.start))
                ..snapshot.offset_to_point(MultiBufferOffset(range.end)),
        )
    }

    /// A change's rows in the result.
    fn result_rows(&self, change: &TrackedChange, cx: &App) -> Range<u32> {
        use editor::ToPoint as _;
        let snapshot = self.result.read(cx).buffer().read(cx).snapshot(cx);
        rows(change.result.start.to_point(&snapshot)..change.result.end.to_point(&snapshot))
    }

    fn highlight(&self, cx: &mut Context<Self>) {
        let ranges = |side: Side, cx: &App| -> Vec<(Range<Anchor>, ChangeColor)> {
            let snapshot = self.side(side).read(cx).buffer().read(cx).snapshot(cx);
            self.changes
                .iter()
                .filter(|tracked| !tracked.progress.is_done(side) && tracked.change.changes(side))
                .map(|TrackedChange { change, .. }| {
                    let range = change.range(side);
                    let range = snapshot.anchor_before(MultiBufferOffset(range.start))
                        ..snapshot.anchor_before(MultiBufferOffset(range.end));
                    (range, change_color(change))
                })
                .collect()
        };
        let result = self
            .changes
            .iter()
            .filter(|tracked| !tracked.progress.is_settled())
            .map(|tracked| (tracked.result.clone(), change_color(&tracked.change)))
            .collect();
        for (editor, ranges) in
            [(&self.yours, ranges(Side::Yours, cx)), (&self.result, result), (&self.theirs, ranges(Side::Theirs, cx))]
        {
            editor.update(cx, |editor, cx| {
                editor.clear_row_highlights::<MergeChangeRows>();
                for (range, color) in ranges {
                    editor.highlight_rows::<MergeChangeRows>(range, color, RowHighlightOptions::default(), cx);
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Keeps the changes next to each other: the other two editors follow the one that scrolled.
    fn sync_scroll(&self, scrolled: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let row = |rows: Range<u32>| f64::from(rows.start)..f64::from(rows.end);
        let all_rows: Vec<[Range<f64>; 3]> = self
            .changes
            .iter()
            .map(|tracked| {
                [
                    row(self.side_rows(&tracked.change, Side::Yours, cx)),
                    row(self.result_rows(tracked, cx)),
                    row(self.side_rows(&tracked.change, Side::Theirs, cx)),
                ]
            })
            .collect();
        let editors = [&self.yours, &self.result, &self.theirs];
        let Some(from) = editors.iter().position(|editor| *editor == scrolled) else {
            return;
        };
        let position = scrolled.update(cx, |editor, cx| editor.scroll_position(cx));
        for (to, editor) in editors.into_iter().enumerate().filter(|(to, _)| *to != from) {
            let y = map_row(all_rows.iter().map(|rows| (rows[from].clone(), rows[to].clone())), position.y);
            editor.update(cx, |editor, cx| {
                // The follower's own event finds everything in place, which ends the exchange.
                editor.follow_scroll_position(point(position.x, y), window, cx);
            });
        }
    }

    /// Undo and redo bring back the text; this brings back what it settled.
    fn replay(&mut self, transaction: TransactionId, undone: bool, cx: &mut Context<Self>) {
        if let Some(settled) = self.settled_by.get(&transaction) {
            for (ix, before, after) in settled {
                self.changes[*ix].progress = if undone { *before } else { *after };
            }
        }
        self.highlight(cx);
    }

    fn resolve(&mut self, resolutions: Vec<(usize, Resolution)>, window: &mut Window, cx: &mut Context<Self>) {
        let mut settled = Vec::new();
        let mut edits = Vec::new();
        let text = |editor: &Entity<Editor>, range: &Range<usize>, cx: &App| -> String {
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            snapshot.text_for_range(MultiBufferOffset(range.start)..MultiBufferOffset(range.end)).collect()
        };
        for (ix, resolution) in resolutions {
            let TrackedChange { change, progress: before, result } = &self.changes[ix];
            let (yours, theirs) = (text(&self.yours, &change.yours, cx), text(&self.theirs, &change.theirs, cx));
            let (after, edit) = match resolution {
                Resolution::Ignore(side) => (ignore(change.kind, *before, side), None),
                Resolution::Accept(side) => {
                    let (text, other) = if side == Side::Yours { (yours, theirs) } else { (theirs, yours) };
                    let (after, edit) = accept(change.kind, *before, side, &text, &other);
                    (after, Some(edit))
                }
                Resolution::Merged => (Progress::SETTLED, change.merged.clone().map(ResultEdit::Replace)),
            };
            settled.push((ix, *before, after));
            edits.extend(edit.map(|edit| match edit {
                ResultEdit::Replace(text) => (result.clone(), text),
                ResultEdit::Append(text) => (result.end..result.end, text),
            }));
        }
        for (ix, _, after) in &settled {
            self.changes[*ix].progress = *after;
        }
        if !edits.is_empty() {
            let transaction = self.result.update(cx, |editor, cx| {
                // A step of its own in the undo history.
                editor.finalize_last_transaction(cx);
                let transaction = editor.transact(window, cx, |editor, _, cx| editor.edit(edits, cx));
                editor.finalize_last_transaction(cx);
                transaction
            });
            if let Some(transaction) = transaction {
                self.settled_by.insert(transaction, settled);
            }
        }
        // Undo is the result editor's.
        window.focus(&self.result.focus_handle(cx), cx);
        self.highlight(cx);
    }

    fn non_conflicting(&self, side: Option<Side>) -> Vec<(usize, Resolution)> {
        non_conflicting(self.changes.iter().map(|tracked| (&tracked.change, tracked.progress)), side)
    }

    /// The conflicts whose sides changed different words.
    fn simple_conflicts(&self) -> Vec<(usize, Resolution)> {
        self.changes
            .iter()
            .enumerate()
            .filter(|(_, tracked)| tracked.progress == Progress::default() && tracked.change.merged.is_some())
            .map(|(ix, _)| (ix, Resolution::Merged))
            .collect()
    }

    fn go_to_change(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<usize> = (0..self.changes.len()).filter(|ix| !self.changes[*ix].progress.is_settled()).collect();
        let Some(ix) = next_change(&open, self.current, forward) else {
            return;
        };
        self.current = Some(ix);
        let start = self.changes[ix].result.start;
        self.result.update(cx, |editor, cx| {
            editor.change_selections(SelectionEffects::scroll(Autoscroll::center()), window, cx, |selections| {
                selections.select_anchor_ranges([start..start]);
            });
        });
        cx.notify();
    }

    fn unsettled(&self) -> (usize, usize) {
        let open = || self.changes.iter().filter(|tracked| !tracked.progress.is_settled());
        (open().count(), open().filter(|tracked| tracked.change.kind == ChangeKind::Conflict).count())
    }

    /// Apply: asks first when changes are left, as the result then has the base there.
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (changes, _) = self.unsettled();
        let text = self.result.read(cx).text(cx);
        if changes == 0 {
            return self.finish(text, window, cx);
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Apply the result with unprocessed changes?",
            Some(&format!("{}. The result has neither side's change there.", status_text(changes, 0))),
            &["Apply", "Continue Merge"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| this.finish(text, window, cx))?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    /// Accept Yours / Accept Theirs for the whole file.
    fn accept_side(&mut self, side: Side, window: &Window, cx: &mut Context<Self>) {
        let text = self.side(side).read(cx).text(cx);
        self.finish(text, window, cx);
    }

    /// Writes and stages the file, then goes back to the Conflicts window.
    fn finish(&mut self, text: String, window: &Window, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.applying = true;
        cx.notify();
        let (repo, workspace, path, file) =
            (self.repo.clone(), self.workspace.clone(), self.path.clone(), self.file.clone());
        cx.spawn_in(window, async move |this, cx| {
            let applied: Result<()> = async {
                file.update(cx, |buffer, cx| buffer.set_text(text, cx));
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.project().update(cx, |project, cx| project.save_buffer(file.clone(), cx))
                    })?
                    .await?;
                let args = ["--literal-pathspecs", "add", "--", path.as_unix_str()].map(str::to_owned).to_vec();
                run_git(&repo, "stage the merged file", args, Vec::new(), cx).await?;
                Ok(())
            }
            .await;
            match applied {
                Ok(()) => this.update_in(cx, |this, window, cx| this.close(window, cx)),
                Err(error) => this.update(cx, |this, cx| {
                    this.applying = false;
                    if let Some(workspace) = this.workspace.upgrade() {
                        show_error_toast(workspace, "merge", error, cx);
                    }
                    cx.notify();
                }),
            }
        })
        .detach_and_log_err(cx);
    }

    /// Cancel leaves the file as it was; asks first when that loses work.
    fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        let touched = self.changes.iter().any(|tracked| tracked.progress != Progress::default())
            || self.result.read(cx).buffer().read(cx).is_dirty(cx);
        if !touched {
            return self.close(window, cx);
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard this merge?",
            Some("The file stays in conflict."),
            &["Discard", "Continue Merge"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| this.close(window, cx))?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    fn close(&self, window: &Window, cx: &Context<Self>) {
        let (repo, workspace, id) = (self.repo.clone(), self.workspace.clone(), cx.entity_id());
        window
            .spawn(cx, async move |cx| {
                workspace.update_in(cx, |workspace, window, cx| {
                    if let Some(pane) = workspace.pane_for_item_id(id) {
                        pane.update(cx, |pane, cx| pane.remove_item(id, true, true, window, cx));
                    }
                })?;
                conflicts_modal::show_remaining(&repo, &workspace, cx).await
            })
            .detach_and_log_err(cx);
    }

    /// The strip between a side and the result: bands joining each change's rows, and its buttons.
    fn render_divider(&self, side: Side, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let line_height =
            self.result.update(cx, |editor, cx| editor.style(cx).text.line_height_in_pixels(window.rem_size()));
        let side_top = self.side(side).update(cx, |editor, cx| editor.scroll_position(cx).y);
        let result_top = self.result.update(cx, |editor, cx| editor.scroll_position(cx).y);
        let height = window.viewport_size().height;
        let y = |row: u32, top: f64| line_height * (f64::from(row) - top) as f32;

        let mut bands = Vec::new();
        let mut buttons = Vec::new();
        for (ix, tracked) in self.changes.iter().enumerate() {
            let TrackedChange { change, progress, .. } = tracked;
            if progress.is_done(side) || !change.changes(side) {
                continue;
            }
            let (side_rows, result_rows) = (self.side_rows(change, side, cx), self.result_rows(tracked, cx));
            let at_side = y(side_rows.start, side_top)..y(side_rows.end, side_top);
            let at_result = y(result_rows.start, result_top)..y(result_rows.end, result_top);
            if at_side.end.max(at_result.end) < px(0.) || at_side.start.min(at_result.start) > height {
                continue;
            }
            let top = at_side.start;
            let (left, right) = if side == Side::Yours { (at_side, at_result) } else { (at_result, at_side) };
            bands.push((left, right, change_color(change)(cx)));

            let button = |name: &'static str, label: &'static str, tooltip: &'static str, resolution| {
                let color = cx.theme().colors();
                div()
                    .id((name, ix))
                    .w(px(18.))
                    .flex()
                    .justify_center()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(color.element_hover))
                    .child(Label::new(label))
                    .tooltip(Tooltip::text(tooltip))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.resolve(vec![(ix, resolution)], window, cx);
                    }))
            };
            let tooltip = if progress.accepted { "Append" } else { "Accept" };
            let row = h_flex().absolute().top(top).h(line_height).gap_0p5();
            buttons.push(match side {
                Side::Yours => row
                    .left_0p5()
                    .child(button("merge-ignore-yours", "×", "Ignore", Resolution::Ignore(side)))
                    .child(button("merge-accept-yours", "»", tooltip, Resolution::Accept(side))),
                Side::Theirs => row
                    .right_0p5()
                    .child(button("merge-accept-theirs", "«", tooltip, Resolution::Accept(side)))
                    .child(button("merge-ignore-theirs", "×", "Ignore", Resolution::Ignore(side))),
            });
        }
        div()
            .relative()
            .flex_none()
            .w(DIVIDER_WIDTH)
            .h_full()
            .overflow_hidden()
            .bg(cx.theme().colors().editor_gutter_background)
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let (x0, x1) = (bounds.left(), bounds.right());
                        let y = |y: Pixels| bounds.top() + y;
                        // A change with no rows on one side still shows as a line there.
                        let end = |rows: &Range<Pixels>| y(rows.end.max(rows.start + px(1.)));
                        for (left, right, color) in bands {
                            let mut path = PathBuilder::fill();
                            path.move_to(point(x0, y(left.start)));
                            s_curve(&mut path, point(x0, y(left.start)), point(x1, y(right.start)));
                            path.line_to(point(x1, end(&right)));
                            s_curve(&mut path, point(x1, end(&right)), point(x0, end(&left)));
                            path.close();
                            if let Ok(path) = path.build() {
                                window.paint_path(path, color);
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(buttons)
    }

    fn render_toolbar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (changes, conflicts) = self.unsettled();
        let apply = |id: &'static str, label: &'static str, tooltip: &'static str, side: Option<Side>| {
            Button::new(id, label)
                .label_size(LabelSize::Small)
                .disabled(self.non_conflicting(side).is_empty())
                .tooltip(Tooltip::text(tooltip))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let resolutions = this.non_conflicting(side);
                    this.resolve(resolutions, window, cx);
                }))
        };
        let arrow = |id: &'static str, icon: IconName, tooltip: &'static str, forward: bool| {
            IconButton::new(id, icon)
                .icon_size(IconSize::Small)
                .disabled(changes == 0)
                .tooltip(Tooltip::text(tooltip))
                .on_click(cx.listener(move |this, _, window, cx| this.go_to_change(forward, window, cx)))
        };
        h_flex()
            .h_8()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(arrow("merge-previous-change", IconName::ArrowUp, "Previous Change", false))
            .child(arrow("merge-next-change", IconName::ArrowDown, "Next Change", true))
            .child(Label::new("Apply non-conflicting changes:").size(LabelSize::Small).color(Color::Muted))
            .child(apply(
                "merge-apply-yours",
                "» Yours",
                "Apply Non-Conflicting Changes from the Left Side",
                Some(Side::Yours),
            ))
            .child(apply("merge-apply-all", "All", "Apply All Non-Conflicting Changes", None))
            .child(apply(
                "merge-apply-theirs",
                "Theirs «",
                "Apply Non-Conflicting Changes from the Right Side",
                Some(Side::Theirs),
            ))
            .child(
                Button::new("merge-resolve-simple", "Resolve Simple Conflicts")
                    .label_size(LabelSize::Small)
                    .disabled(self.simple_conflicts().is_empty())
                    .tooltip(Tooltip::text("Merge conflicts whose sides changed different words"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let resolutions = this.simple_conflicts();
                        this.resolve(resolutions, window, cx);
                    })),
            )
            .child(div().flex_1())
            .child(Label::new(status_text(changes, conflicts)).size(LabelSize::Small).color(if changes == 0 {
                Color::Success
            } else {
                Color::Muted
            }))
    }

    fn render_footer(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let accept = |id: &'static str, label: &'static str, side: Side| {
            Button::new(id, label)
                .disabled(self.applying)
                .tooltip(Tooltip::text("Use this version of the whole file"))
                .on_click(cx.listener(move |this, _, window, cx| this.accept_side(side, window, cx)))
        };
        h_flex()
            .h_10()
            .px_2()
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().colors().border_variant)
            .child(accept("merge-accept-all-yours", "Accept Yours", Side::Yours))
            .child(accept("merge-accept-all-theirs", "Accept Theirs", Side::Theirs))
            .child(div().flex_1())
            .child(
                Button::new("merge-cancel", "Cancel")
                    .disabled(self.applying)
                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
            )
            .child(
                Button::new("merge-apply", "Apply")
                    .style(ButtonStyle::Filled)
                    .disabled(self.applying)
                    .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))),
            )
    }
}

/// Leaves `from` and reaches `to` level, turning halfway.
fn s_curve(path: &mut PathBuilder, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>) {
    let quarter = (to.x - from.x) * 0.25;
    let middle = point(from.x + quarter * 2., from.y + (to.y - from.y) * 0.5);
    path.curve_to(middle, point(from.x + quarter, from.y));
    path.curve_to(to, point(to.x - quarter, to.y));
}

type ChangeColor = fn(&App) -> Hsla;

/// IntelliJ's colours: red for a conflict, green for added lines, gray for deleted ones, blue for others.
fn change_color(change: &MergeChange) -> ChangeColor {
    let deleted = [Side::Yours, Side::Theirs]
        .into_iter()
        .filter(|side| change.changes(*side))
        .all(|side| change.range(side).is_empty());
    if change.kind == ChangeKind::Conflict {
        |cx| cx.theme().colors().version_control_conflict.alpha(0.2)
    } else if change.base.is_empty() {
        |cx| cx.theme().colors().version_control_added.alpha(0.2)
    } else if deleted {
        |cx| cx.theme().colors().version_control_deleted.alpha(0.25)
    } else {
        |cx| cx.theme().colors().version_control_modified.alpha(0.2)
    }
}

/// The rows a range of whole lines covers; a last line without a line break counts too.
const fn rows(range: Range<Point>) -> Range<u32> {
    let end = if range.end.column > 0 { range.end.row + 1 } else { range.end.row };
    range.start.row..end
}

/// The open changes that one side alone made, or both made alike; only `side`'s if given.
fn non_conflicting<'a>(
    changes: impl Iterator<Item = (&'a MergeChange, Progress)>,
    side: Option<Side>,
) -> Vec<(usize, Resolution)> {
    changes
        .enumerate()
        .filter(|(_, (_, progress))| !progress.is_settled())
        .filter_map(|(ix, (change, _))| {
            let from = match change.kind {
                ChangeKind::One(changed) => changed,
                ChangeKind::Both => side.unwrap_or(Side::Yours),
                ChangeKind::Conflict => return None,
            };
            side.is_none_or(|side| side == from).then_some((ix, Resolution::Accept(from)))
        })
        .collect()
}

/// The open change after or before `current`, around the end.
fn next_change(open: &[usize], current: Option<usize>, forward: bool) -> Option<usize> {
    let Some(current) = current else {
        return open.first().copied();
    };
    if forward {
        open.iter().find(|ix| **ix > current).or_else(|| open.first()).copied()
    } else {
        open.iter().rfind(|ix| **ix < current).or_else(|| open.last()).copied()
    }
}

fn status_text(changes: usize, conflicts: usize) -> String {
    let count = |count: usize, noun: &str| format!("{count} {noun}{}", if count == 1 { "" } else { "s" });
    match (changes, conflicts) {
        (0, _) => "All changes processed".to_string(),
        (changes, 0) => format!("{} left", count(changes, "change")),
        (changes, conflicts) => format!("{} left, {}", count(changes, "change"), count(conflicts, "conflict")),
    }
}

impl EventEmitter<()> for MergeView {}

impl Focusable for MergeView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.result.focus_handle(cx)
    }
}

impl Item for MergeView {
    type Event = ();

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::GitMergeConflict).color(Color::Conflict))
    }

    fn tab_content_text(&self, _detail: usize, _: &App) -> SharedString {
        let name = self.path.as_std_path().file_name().map(|name| name.to_string_lossy().into_owned());
        format!("Merge {}", name.unwrap_or_default()).into()
    }

    fn tab_tooltip_text(&self, _: &App) -> Option<SharedString> {
        Some(self.path.as_unix_str().to_owned().into())
    }

    fn show_toolbar(&self) -> bool {
        false
    }

    fn act_as_type<'a>(&'a self, type_id: TypeId, handle: &'a Entity<Self>, _: &'a App) -> Option<gpui::AnyEntity> {
        if type_id == TypeId::of::<Self>() {
            Some(handle.clone().into())
        } else {
            (type_id == TypeId::of::<Editor>()).then(|| self.result.clone().into())
        }
    }
}

impl Render for MergeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = |title: &'static str, detail: SharedString| {
            h_flex()
                .flex_1()
                .min_w_0()
                .h_7()
                .px_2()
                .gap_2()
                .child(Label::new(title).size(LabelSize::Small))
                .child(Label::new(detail).size(LabelSize::Small).color(Color::Muted).truncate())
        };
        let gap = || div().flex_none().w(DIVIDER_WIDTH);
        let [yours, theirs] = self.details.clone();
        let pane = |editor: &Entity<Editor>| div().flex_1().min_w_0().h_full().child(editor.clone());
        v_flex()
            .size_full()
            .bg(cx.theme().colors().editor_background)
            .child(self.render_toolbar(cx))
            .child(
                h_flex()
                    .child(header("Yours", yours))
                    .child(gap())
                    .child(header("Result", self.path.as_unix_str().to_owned().into()))
                    .child(gap())
                    .child(header("Theirs", theirs)),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(pane(&self.yours))
                    .child(self.render_divider(Side::Yours, window, cx))
                    .child(pane(&self.result))
                    .child(self.render_divider(Side::Theirs, window, cx))
                    .child(pane(&self.theirs)),
            )
            .child(self.render_footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rows() {
        assert_eq!(rows(Point::new(1, 0)..Point::new(3, 0)), 1..3);
        assert_eq!(rows(Point::new(1, 0)..Point::new(1, 0)), 1..1);
        // The last line has no line break.
        assert_eq!(rows(Point::new(1, 0)..Point::new(2, 4)), 1..3);
    }

    #[test]
    fn test_non_conflicting() {
        // Yours alone, theirs alone, both alike, a conflict.
        let changes = merge_changes("A\nb\nc\nd\nE\nf\nG1\n", "a\nb\nc\nd\ne\nf\ng\n", "a\nb\nC\nd\nE\nf\nG2\n");
        let all = |side| non_conflicting(changes.iter().map(|change| (change, Progress::default())), side);
        assert_eq!(
            all(None),
            [
                (0, Resolution::Accept(Side::Yours)),
                (1, Resolution::Accept(Side::Theirs)),
                (2, Resolution::Accept(Side::Yours)),
            ]
        );
        assert_eq!(
            all(Some(Side::Theirs)),
            [(1, Resolution::Accept(Side::Theirs)), (2, Resolution::Accept(Side::Theirs))]
        );
        assert!(non_conflicting(changes.iter().map(|change| (change, Progress::SETTLED)), None).is_empty());
    }

    #[test]
    fn test_next_change() {
        let open = [1, 3, 4];
        assert_eq!(next_change(&open, None, true), Some(1));
        assert_eq!(next_change(&open, Some(1), true), Some(3));
        assert_eq!(next_change(&open, Some(4), true), Some(1));
        assert_eq!(next_change(&open, Some(3), false), Some(1));
        assert_eq!(next_change(&open, Some(1), false), Some(4));
        assert_eq!(next_change(&[], Some(1), true), None);
    }

    #[test]
    fn test_status_text() {
        assert_eq!(status_text(0, 0), "All changes processed");
        assert_eq!(status_text(1, 0), "1 change left");
        assert_eq!(status_text(3, 1), "3 changes left, 1 conflict");
    }
}
