//! What a line of a diff opens, from its number: the version of the file on the side the line is on.

use std::sync::Arc;

use buffer_diff::BufferDiff;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::SharedString;
use gpui::Window;
use language::Buffer;
use language::Capability;
use language::DiskState;
use language::File;
use language::Point;
use language::TextBuffer;
use multi_buffer::MultiBufferPoint;
use multi_buffer::MultiBufferRow;
use rustc_hash::FxHashMap;
use text::BufferId;
use text::ToOffset as _;
use util::rel_path::RelPath;

use crate::BufferOffset;
use crate::Editor;

/// The two versions of a file that a diff compares.
pub struct DiffSides {
    /// `None` when there is nothing to open, e.g. a side that isn't a file's version.
    pub older: Option<DiffSide>,
    pub newer: DiffSide,
}

pub struct DiffSide {
    pub file: Arc<dyn File>,
    /// Which version it is, e.g. "at 266b2f2". `None` for the file on disk.
    pub version: Option<SharedString>,
}

impl DiffSide {
    fn label(&self) -> SharedString {
        open_label(self.file.path(), self.version.as_deref())
    }
}

fn open_label(path: &RelPath, version: Option<&str>) -> SharedString {
    let name = path.file_name().unwrap_or_default();
    match version {
        Some(version) => format!("Open {name} {version}").into(),
        None => format!("Open {name}").into(),
    }
}

/// Where a line of a multibuffer comes from.
enum LineSource {
    File(Entity<Buffer>, Point),
    /// The text that a diff compares its file with.
    Older(Entity<BufferDiff>, Point),
}

impl LineSource {
    /// Whether the file isn't there on this side: added or deleted, it still has an empty line.
    fn is_missing(&self, cx: &App) -> bool {
        match self {
            Self::File(buffer, _) => is_deleted(buffer.read(cx)),
            Self::Older(diff, _) => !diff.read(cx).base_text_exists(),
        }
    }
}

impl Editor {
    fn line_source(&self, point: MultiBufferPoint, cx: &App) -> Option<LineSource> {
        let multibuffer = self.buffer.read(cx);
        let snapshot = multibuffer.snapshot(cx);
        let (buffer, point) = snapshot.point_to_buffer_point(point)?;
        let id = buffer.buffer_id();
        // On the left of a split diff the buffers are the older texts, and the diffs are on the right.
        let is_left = self.diff_hunk_action_target.is_some();
        if !is_left && let Some(buffer) = multibuffer.buffer(id) {
            return Some(LineSource::File(buffer, point));
        }
        let newer = self.newer_side(cx)?.buffer.read(cx);
        let diff = newer
            .all_buffers_iter()
            .filter_map(|buffer| newer.diff_for(buffer.read(cx).buffer_id()))
            .find(|diff| diff.read(cx).base_text_buffer().read(cx).buffer_id() == id)?;
        Some(LineSource::Older(diff, point))
    }

    /// The editor with the diff's files: this one, or the one on the right of a split diff.
    fn newer_side<'a>(&'a self, cx: &'a App) -> Option<&'a Self> {
        match &self.diff_hunk_action_target {
            Some(right) => Some(right.upgrade()?.read(cx)),
            None => Some(self),
        }
    }

    fn sides_of_buffer(&self, id: BufferId, cx: &App) -> Option<DiffSides> {
        let newer = self.newer_side(cx)?;
        let buffer = newer.buffer.read(cx).buffer(id)?.read(cx).snapshot();
        newer.addons.values().find_map(|addon| addon.diff_sides(&buffer, cx))
    }

    /// Says what a click on the number of `row` opens.
    pub(crate) fn line_number_tooltip(&self, row: MultiBufferRow, cx: &App) -> SharedString {
        self.line_source(MultiBufferPoint::new(row.0, 0), cx)
            .and_then(|source| self.source_label(&source, cx))
            .unwrap_or_else(|| "Open File".into())
    }

    fn source_label(&self, source: &LineSource, cx: &App) -> Option<SharedString> {
        let newer = match source {
            LineSource::File(buffer, _) => buffer.clone(),
            LineSource::Older(diff, _) => self.newer_side(cx)?.buffer.read(cx).buffer(diff.read(cx).buffer_id)?,
        };
        let newer = newer.read(cx);
        let file = newer.file()?;
        let Some(sides) = self.sides_of_buffer(newer.buffer_id(), cx) else {
            return Some(open_label(file.path(), None));
        };
        if source.is_missing(cx) {
            let side = if matches!(source, LineSource::File(..)) { "newer" } else { "older" };
            return Some(format!("{} isn't in the {side} version", file.path().file_name()?).into());
        }
        match source {
            LineSource::File(..) => Some(sides.newer.label()),
            LineSource::Older(..) => sides.older.map(|older| older.label()),
        }
    }

    /// Opens the version of the file that `row` is from, at that line.
    pub(crate) fn open_line(
        &self,
        row: MultiBufferRow,
        line_offset_from_top: u32,
        split: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.line_source(MultiBufferPoint::new(row.0, 0), cx) else {
            return;
        };
        let newer_id = match &source {
            LineSource::File(buffer, _) => buffer.read(cx).buffer_id(),
            LineSource::Older(diff, _) => diff.read(cx).buffer_id,
        };
        if source.is_missing(cx) && self.sides_of_buffer(newer_id, cx).is_some() {
            return;
        }
        match source {
            LineSource::File(buffer, point) => {
                self.open_file_side(&buffer, point, Some(line_offset_from_top), split, window, cx);
            }
            LineSource::Older(diff, point) => {
                if self.open_older_side(&diff, point, Some(line_offset_from_top), split, window, cx) {
                    return;
                }
                // Not versions of one file: the left side then opens what the line became.
                let base = diff.read(cx).base_text_buffer().clone();
                let offset = BufferOffset(base.read(cx).point_to_offset(point));
                let selections = FxHashMap::from_iter([(base, (vec![offset..offset], Some(line_offset_from_top)))]);
                self.open_selections_by_buffer(selections, None, split, window, cx);
            }
        }
    }

    /// Opens `buffer` at `point`, or what it was before when it was deleted.
    pub(crate) fn open_file_side(
        &self,
        buffer: &Entity<Buffer>,
        point: Point,
        line_offset_from_top: Option<u32>,
        split: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let id = buffer.read(cx).buffer_id();
        if is_deleted(buffer.read(cx))
            && let Some(diff) = self.buffer.read(cx).diff_for(id)
            && self.open_older_side(&diff, Point::zero(), None, split, window, cx)
        {
            return;
        }
        let other_side =
            self.sides_of_buffer(id, cx).and_then(|sides| sides.older).map(|older| older.file.path().clone());
        let offset = BufferOffset(buffer.read(cx).point_to_offset(point));
        let selections = FxHashMap::from_iter([(buffer.clone(), (vec![offset..offset], line_offset_from_top))]);
        self.open_selections_by_buffer(selections, other_side, split, window, cx);
    }

    /// Returns false when the diff's older side can't be opened.
    fn open_older_side(
        &self,
        diff: &Entity<BufferDiff>,
        point: Point,
        line_offset_from_top: Option<u32>,
        split: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(workspace) = self.newer_side(cx).and_then(Self::workspace) else {
            return false;
        };
        let Some(sides) = self.sides_of_buffer(diff.read(cx).buffer_id, cx) else {
            return false;
        };
        let Some(older) = sides.older.filter(|_| diff.read(cx).base_text_exists()) else {
            return false;
        };
        let text = diff.read(cx).base_text_buffer().clone();
        let buffer = older_version(&text, older.file, cx);
        let snapshot = buffer.read(cx).snapshot();
        let offset = BufferOffset(snapshot.clip_point(point, text::Bias::Left).to_offset(&snapshot));
        let selections = FxHashMap::from_iter([(buffer, (vec![offset..offset], line_offset_from_top))]);
        let other_side = Some(sides.newer.file.path().clone());
        Self::open_buffers_in_workspace(workspace.downgrade(), selections, other_side, split, window, cx);
        true
    }
}

/// Whether the version has no file.
fn is_deleted(buffer: &Buffer) -> bool {
    buffer.file().is_some_and(|file| is_gone(file.disk_state()))
}

/// A file that is gone from the disk opens as a new one.
const fn is_gone(state: DiskState) -> bool {
    match state {
        DiskState::New | DiskState::Deleted => true,
        DiskState::Present { .. } => false,
        DiskState::Historic { was_deleted } => was_deleted,
    }
}

/// The text a diff compares with, as `file`: a copy, since the diff's own changes with the repository.
fn older_version(text: &Entity<Buffer>, file: Arc<dyn File>, cx: &mut App) -> Entity<Buffer> {
    let base = text.read(cx);
    let (rope, line_ending) = (base.as_rope().clone(), base.line_ending());
    let (language, registry) = (base.language().cloned(), base.language_registry());
    cx.new(|cx| {
        let text = TextBuffer::new_normalized(cx.entity_id().as_non_zero_u64().into(), line_ending, rope);
        let mut buffer = Buffer::build(text, Some(file), Capability::ReadWrite, cx);
        if let Some(registry) = registry {
            buffer.set_language_registry(registry);
        }
        buffer.set_language_async(language, cx);
        buffer
    })
}

/// Whether two buffers are the same version of a file, each read on its own.
pub(crate) fn is_same_version(a: &Buffer, b: &Buffer, cx: &App) -> bool {
    let (Some(a_file), Some(b_file)) = (a.file(), b.file()) else {
        return false;
    };
    let is_version = |file: &Arc<dyn File>| project::File::from_dyn(Some(file)).is_none();
    is_version(a_file)
        && is_version(b_file)
        && a_file.path() == b_file.path()
        && a_file.file_name(cx) == b_file.file_name(cx)
        && a_file.worktree_id(cx) == b_file.worktree_id(cx)
        && a.as_rope().len() == b.as_rope().len()
        && a.as_rope().chars().eq(b.as_rope().chars())
}

/// Whether `editor` shows a version of one of the files at `paths`.
pub(crate) fn shows_one_of(editor: &Editor, paths: &[&Arc<RelPath>], cx: &App) -> bool {
    editor
        .buffer()
        .read(cx)
        .as_singleton()
        .is_some_and(|buffer| buffer.read(cx).file().is_some_and(|file| paths.contains(&file.path())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_open_label() {
        let path = RelPath::from_unix_str("src/index.tsx").unwrap();
        assert_eq!(open_label(path, Some("at aef4775")), "Open index.tsx at aef4775");
        assert_eq!(open_label(path, None), "Open index.tsx");
    }

    #[test]
    fn test_is_gone() {
        assert!(is_gone(DiskState::New) && is_gone(DiskState::Historic { was_deleted: true }));
        assert!(!is_gone(DiskState::Historic { was_deleted: false }));
    }
}
