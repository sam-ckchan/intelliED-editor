//! Icons in the gutter beside declarations that are implemented or overridden, or that implement or
//! override something. They are found together with the usage counts.

use std::collections::BTreeMap;
use std::ops::Range;

use anyhow::Result;
use gpui::AnyElement;
use gpui::Task;
use gpui::WeakEntity;
use multi_buffer::MultiBufferSnapshot;
use project::References;
use project::java_implementations::Direction;
use project::java_implementations::Relation;
use ui::ButtonLike;
use ui::Tooltip;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::Workspace;

use crate::Anchor;
use crate::DisplayPoint;
use crate::DisplayRow;
use crate::Editor;
use crate::EditorSnapshot;
use crate::Navigated;
use crate::references::ListKind;
use crate::references::name_at;
use crate::references::show_message;

/// The width of one icon.
pub(crate) const SLOT_COLUMNS: f32 = 2.5;

#[derive(Default)]
pub(crate) struct Relations {
    all: Vec<(Range<Anchor>, Relation)>,
    /// The most icons that a line has.
    slots: usize,
}

pub(crate) struct RelationIcon {
    pub(crate) row: DisplayRow,
    pub(crate) slot: usize,
    /// Of the relation.
    pub(crate) index: usize,
}

impl Relations {
    pub(crate) fn new(found: Vec<(Range<text::Anchor>, Relation)>, snapshot: &MultiBufferSnapshot) -> Self {
        let anchored = found.into_iter().filter_map(|(name, it)| Some((snapshot.anchor_range_in_buffer(name)?, it)));
        let all: Vec<_> = anchored.collect();
        let rows = all.iter().map(|(name, it)| (row_of(name, snapshot), it.direction));
        let slots = by_row(rows).values().map(Vec::len).max().unwrap_or_default();
        Self { all, slots }
    }
}

/// `None` if the name was deleted.
fn row_of(name: &Range<Anchor>, snapshot: &MultiBufferSnapshot) -> Option<u32> {
    let point = |anchor| snapshot.summary_for_anchor::<language::Point>(anchor);
    let (start, end) = (point(&name.start), point(&name.end));
    (start != end).then_some(start.row)
}

/// The relations to show on each row, by their index. A row that declares several things shows the
/// first of each direction.
fn by_row(relations: impl Iterator<Item = (Option<u32>, Direction)>) -> BTreeMap<u32, Vec<usize>> {
    let mut rows: BTreeMap<u32, Vec<(usize, Direction)>> = BTreeMap::default();
    for (index, (row, direction)) in relations.enumerate() {
        let Some(row) = row else { continue };
        let shown = rows.entry(row).or_default();
        if !shown.iter().any(|(_, other)| *other == direction) {
            shown.push((index, direction));
        }
    }
    rows.into_iter().map(|(row, shown)| (row, shown.into_iter().map(|(index, _)| index).collect())).collect()
}

const fn icon_path(relation: &Relation) -> &'static str {
    match (relation.direction, relation.is_implementation) {
        (Direction::Down, true) => "icons/java/implemented.svg",
        (Direction::Down, false) => "icons/java/overridden.svg",
        (Direction::Up, true) => "icons/java/implements.svg",
        (Direction::Up, false) => "icons/java/overrides.svg",
    }
}

impl Editor {
    /// How many icons there is room for. Files that can have icons always have room for one, so that the
    /// code doesn't move when the first arrive.
    pub(crate) fn relation_slots(&self, cx: &App) -> usize {
        let buffer = self.buffer.read(cx).as_singleton();
        let project = self.project.as_ref().filter(|_| self.lsp_data_enabled());
        let shows_icons = project.zip(buffer).is_some_and(|(it, buffer)| it.read(cx).shows_relations(&buffer, cx));
        if shows_icons { self.usage_counts.relations.slots.max(1) } else { 0 }
    }

    pub(crate) fn relation_icons(&self, rows: &Range<DisplayRow>, snapshot: &EditorSnapshot) -> Vec<RelationIcon> {
        let buffer = snapshot.buffer_snapshot();
        let relations = self.usage_counts.relations.all.iter();
        let mut icons = Vec::new();
        for (row, shown) in by_row(relations.map(|(name, it)| (row_of(name, buffer), it.direction))) {
            let display_row = snapshot.point_to_display_point(language::Point::new(row, 0), text::Bias::Left).row();
            let is_folded =
                snapshot.display_point_to_point(DisplayPoint::new(display_row, 0), text::Bias::Left).row != row;
            if !is_folded && rows.contains(&display_row) {
                let shown = shown.into_iter().take(snapshot.relation_slots).enumerate();
                icons.extend(shown.map(|(slot, index)| RelationIcon { row: display_row, slot, index }));
            }
        }
        icons
    }

    pub(crate) fn render_relation(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let (name, relation) = &self.usage_counts.relations.all[index];
        let (position, direction) = (name.start, relation.direction);
        ButtonLike::new(("relation", index))
            .size(ButtonSize::None)
            .style(ButtonStyle::Transparent)
            .child(Icon::from_path(icon_path(relation)).size(IconSize::Small))
            .tooltip(Tooltip::text(relation.text.clone()))
            .on_click(cx.listener(move |editor, _, window, cx| {
                window.focus(&editor.focus_handle, cx);
                editor.go_to_related(position, direction, window, cx);
            }))
            .into_any_element()
    }

    /// Goes to what implements or overrides the name at `position`, or to what it implements or
    /// overrides. Another search, Escape or closing the editor stops it. `false` where that isn't shown.
    pub(crate) fn go_to_related(
        &mut self,
        position: Anchor,
        direction: Direction,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((buffer, position)) = self.semantics_position(position, cx) else {
            return false;
        };
        let related = self.semantics_provider.as_ref().and_then(|it| it.related(&buffer, position, direction, cx));
        let Some((related, workspace)) = related.zip(self.workspace()) else {
            return false;
        };
        let workspace = workspace.downgrade();
        self.related_search = Some(cx.spawn_in(window, async move |editor, cx| {
            let found = related.await;
            let opened = editor.update_in(cx, |editor, window, cx| {
                let name = name_at(&buffer, position, cx);
                editor.show_related(found, name, direction, &workspace, window, cx)
            });
            if let Ok(Some(opened)) = opened {
                opened.await.log_err();
            }
            editor.update(cx, |editor, _| editor.related_search = None).ok();
        }));
        true
    }

    fn show_related(
        &mut self,
        found: Result<References>,
        name: String,
        direction: Direction,
        workspace: &WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<Navigated>>> {
        let mut found = match found {
            Ok(found) => found,
            Err(error) => {
                show_message(error.to_string(), workspace, cx);
                return None;
            }
        };
        if found.is_cut_off {
            let count = found.usages.len() + found.unsure.len();
            show_message(
                format!("There are more than these {count}. Not all libraries were looked through"),
                workspace,
                cx,
            );
        }
        if found.unsure.is_empty() && found.usages.len() == 1 {
            return found.usages.pop().map(|only| self.open_location(only.location, false, window, cx));
        }
        let kind = match direction {
            Direction::Down => ListKind::Implementations,
            Direction::Up => ListKind::Overridden,
        };
        Self::open_list(found, kind, name, window, cx);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_by_row() {
        use Direction::*;
        let relations = [(Some(4), Down), (Some(4), Up), (Some(2), Down), (Some(2), Down), (None, Up)];
        let rows = by_row(relations.into_iter());
        assert_eq!(rows.into_iter().collect::<Vec<_>>(), [(2, vec![2]), (4, vec![0, 1])]);
    }

    #[test]
    fn test_icon_path() {
        let path =
            |direction, is_implementation| icon_path(&Relation { direction, is_implementation, text: String::new() });
        assert_eq!(path(Direction::Down, true), "icons/java/implemented.svg");
        assert_eq!(path(Direction::Up, false), "icons/java/overrides.svg");
    }
}
