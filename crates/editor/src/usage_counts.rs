//! How often the classes, methods and fields of a file are used, at the end of the lines that
//! declare them. Counted in the background while the file is shown, together with the relations.

use std::ops::Range;
use std::time::Duration;

use gpui::Task;
use gpui::TaskExt as _;
use language::Point;
use multi_buffer::MultiBufferRow;
use multi_buffer::MultiBufferSnapshot;
use project::InlayId;
use project::PathChange;
use project::Project;
use project::UpdatedEntriesSet;
use project::WorktreeId;
use project::java_counts::DeclarationMarks;
use text::ToPoint as _;
use ui::prelude::*;
use util::ResultExt as _;
use util::rel_path::RelPath;

use crate::Anchor;
use crate::Editor;
use crate::inlays::Inlay;
use crate::inlays::InlayContent;
use crate::relations::Relations;

/// Changes are counted once they stop for this long.
const PAUSE: Duration = Duration::from_secs(2);
/// Between the code and the number.
const GAP: &str = "  ";

pub(crate) struct UsageCounts {
    /// The numbers may be out of date: count again after this pause.
    due: Option<Duration>,
    /// Stops when dropped.
    counting: Option<Task<()>>,
    /// By the number in their `InlayId`.
    shown: Vec<Shown>,
    pub(crate) hovered: Option<usize>,
    pub(crate) relations: Relations,
}

impl Default for UsageCounts {
    fn default() -> Self {
        Self {
            due: Some(Duration::ZERO),
            counting: None,
            shown: Vec::new(),
            hovered: None,
            relations: Relations::default(),
        }
    }
}

struct Shown {
    name: Range<Anchor>,
    /// Where the number is, `None` while the name is deleted.
    line_end: Option<Anchor>,
    text: String,
}

impl Shown {
    fn inlay(&self, index: usize) -> Option<Inlay> {
        let text = format!("{GAP}{}", self.text);
        let content = InlayContent::Text(text.as_str().into());
        Some(Inlay { id: InlayId::Usages(index), position: self.line_end?, content })
    }
}

/// Whether a click at `offset` of an inlay's text is on the number.
pub(crate) const fn is_on_number(offset: usize) -> bool {
    offset >= GAP.len()
}

/// The numbers to show, given with the rows of their names. A row that declares several things has none.
fn one_per_row<T>(counts: Vec<(u32, Option<T>)>) -> Vec<T> {
    let rows: Vec<u32> = counts.iter().map(|(row, _)| *row).collect();
    let is_alone = |row: u32| rows.iter().filter(|other| **other == row).count() == 1;
    counts.into_iter().filter(|(row, _)| is_alone(*row)).filter_map(|(_, count)| count).collect()
}

fn line_end(row: u32, snapshot: &MultiBufferSnapshot) -> Point {
    Point::new(row, snapshot.line_len(MultiBufferRow(row)))
}

fn may_change_counts(path: &RelPath, change: PathChange) -> bool {
    let name = path.file_name().unwrap_or_default();
    change != PathChange::Loaded
        && (name.ends_with(".java") || name.ends_with(".gradle") || name.ends_with(".gradle.kts"))
}

impl Editor {
    /// Counts if it is due. Called when the editor is drawn, so files in the background wait.
    pub(crate) fn refresh_usage_counts(&mut self, cx: &Context<Self>) {
        let Some(pause) = self.usage_counts.due.take() else {
            return;
        };
        let (Some(buffer), Some(provider), true) =
            (self.buffer.read(cx).as_singleton(), self.semantics_provider.clone(), self.lsp_data_enabled())
        else {
            return;
        };
        // An older version of a file isn't what the project uses.
        if project::File::from_dyn(buffer.read(cx).file()).is_none() {
            return;
        }
        let is_rust = Project::is_rust(&buffer, cx);
        if !is_rust && !Project::is_java(&buffer, cx) {
            return;
        }
        self.usage_counts.counting = Some(cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(pause).await;
            // A language server takes seconds for a large file, so what is on the screen comes first.
            let visible = editor.update(cx, |editor, cx| {
                let is_new = is_rust && editor.usage_counts.shown.is_empty();
                is_new.then(|| editor.visible_buffer_ranges(cx).pop()).flatten()
            });
            let visible = visible.ok().flatten().map(|(buffer, range, _)| buffer.anchor_range_inside(range));
            let all = buffer.read_with(cx, |buffer, _| text::Anchor::min_max_range_for_buffer(buffer.buffer_id()));
            for within in visible.into_iter().chain([all]) {
                let Some(marks) = cx.update(|cx| provider.declaration_marks(&buffer, within, cx)) else {
                    return;
                };
                if let Some(marks) = marks.await.log_err() {
                    editor.update(cx, |editor, cx| editor.show_declaration_marks(marks, cx)).ok();
                }
            }
        }));
    }

    fn show_declaration_marks(&mut self, marks: DeclarationMarks, cx: &mut Context<Self>) {
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let Some(buffer) = snapshot.as_singleton() else {
            return;
        };
        self.usage_counts.relations = Relations::new(marks.relations, &snapshot);
        let counts = marks.counts.into_iter().filter_map(|count| {
            let row = count.name.end.to_point(buffer).row;
            let name = snapshot.anchor_range_in_buffer(count.name)?;
            let line_end = Some(snapshot.anchor_after(line_end(row, &snapshot)));
            Some((row, count.text.map(|text| Shown { name, line_end, text })))
        });
        let shown = one_per_row(counts.collect());
        let new = shown.iter().enumerate().filter_map(|(index, shown)| shown.inlay(index)).collect();
        let old: Vec<_> = (0..self.usage_counts.shown.len()).map(InlayId::Usages).collect();
        self.usage_counts.shown = shown;
        self.usage_counts.hovered = None;
        self.splice_inlays(&old, new, cx);
    }

    /// Keeps the numbers at the ends of their lines, until they are counted again.
    pub(crate) fn usage_counts_edited(&mut self, cx: &mut Context<Self>) {
        self.usage_counts.due = Some(PAUSE);
        self.usage_counts.counting = None;
        if self.usage_counts.shown.is_empty() {
            return;
        }
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let (mut changed, mut moved) = (Vec::new(), Vec::new());
        for (index, shown) in self.usage_counts.shown.iter_mut().enumerate() {
            let point = |anchor: &Anchor| snapshot.summary_for_anchor::<Point>(anchor);
            let end = point(&shown.name.end);
            let line_end = (point(&shown.name.start) != end).then(|| line_end(end.row, &snapshot));
            // The text that an anchor is on may be gone, and the inlay with it.
            let is_lost = shown.line_end.is_some_and(|anchor| !anchor.is_valid(&snapshot));
            if is_lost || shown.line_end.as_ref().map(point) != line_end {
                shown.line_end = line_end.map(|end| snapshot.anchor_after(end));
                changed.push(InlayId::Usages(index));
                moved.extend(shown.inlay(index));
            }
        }
        if !changed.is_empty() {
            self.splice_inlays(&changed, moved, cx);
        }
    }

    pub(crate) fn usage_counts_changed_on_disk(
        &mut self,
        worktree: WorktreeId,
        changes: &UpdatedEntriesSet,
        cx: &mut Context<Self>,
    ) {
        let buffer = self.buffer.read(cx).as_singleton().filter(|buffer| Project::is_java(buffer, cx));
        let Some(file) = buffer.and_then(|buffer| buffer.read(cx).file().cloned()) else {
            return;
        };
        // The icons of a library take a search through all libraries, so they wait until it is opened again.
        let worktree_of_file =
            self.project.as_ref().and_then(|it| it.read(cx).worktree_for_id(file.worktree_id(cx), cx));
        if worktree_of_file.is_some_and(|it| !it.read(cx).is_visible()) {
            return;
        }
        // This file is counted from what the editor shows, which has its own event.
        let is_own = |path: &RelPath| file.worktree_id(cx) == worktree && file.path().as_ref() == path;
        if changes.iter().any(|(path, _, change)| may_change_counts(path, *change) && !is_own(path)) {
            self.usage_counts.due = Some(PAUSE);
            self.usage_counts.counting = None;
            cx.notify();
        }
    }

    pub(crate) fn rust_usage_counts_changed(&mut self, cx: &mut Context<Self>) {
        if self.buffer.read(cx).as_singleton().is_some_and(|buffer| Project::is_rust(&buffer, cx)) {
            self.usage_counts.due = Some(PAUSE);
            self.usage_counts.counting = None;
            cx.notify();
        }
    }

    pub(crate) fn reset_usage_counts(&mut self, cx: &mut Context<Self>) {
        let old: Vec<_> = (0..self.usage_counts.shown.len()).map(InlayId::Usages).collect();
        self.usage_counts = UsageCounts::default();
        if !old.is_empty() {
            self.splice_inlays(&old, Vec::new(), cx);
        }
    }

    pub(crate) fn open_counted_usages(&self, index: usize, window: &Window, cx: &mut Context<Self>) {
        if let Some(shown) = self.usage_counts.shown.get(index) {
            self.go_to_usages(shown.name.start, window, cx).detach_and_log_err(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_one_per_row() {
        let counts = vec![(1, Some("a")), (3, Some("b")), (3, None), (5, None), (7, Some("c"))];
        assert_eq!(one_per_row(counts), ["a", "c"]);
    }

    #[test]
    fn test_is_on_number() {
        assert_eq!([0, 1, 2].map(is_on_number), [false, false, true]);
    }

    #[test]
    fn test_may_change_counts() {
        let may = |path: &str, change| may_change_counts(RelPath::from_unix_str(path).unwrap(), change);
        assert!(may("a/B.java", PathChange::Updated));
        assert!(may("a/build.gradle.kts", PathChange::Removed));
        assert!(!may("a/notes.md", PathChange::Updated));
        // Found while the project opens: counting waits for that already.
        assert!(!may("a/B.java", PathChange::Loaded));
    }
}
