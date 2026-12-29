//! The matches in a tab that lists code locations (references, implementations, several
//! definitions): their highlight, and the toolbar that steps through them.

use std::collections::HashMap;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use gpui::Entity;
use gpui::EventEmitter;
use gpui::Focusable as _;
use gpui::Subscription;
use text::ToOffset as _;
use ui::Divider;
use ui::Tooltip;
use ui::prelude::*;
use workspace::ToolbarItemEvent;
use workspace::ToolbarItemLocation;
use workspace::ToolbarItemView;
use workspace::item::ItemHandle;

use crate::Anchor;
use crate::Autoscroll;
use crate::BufferId;
use crate::Editor;
use crate::HighlightKey;
use crate::SelectionEffects;
use crate::ToOffset as _;
use crate::references::PlacesApart;
use crate::rename_review::review_buttons;

#[derive(Clone)]
pub(crate) struct Occurrences {
    /// In the order of the tab.
    pub(crate) ranges: Arc<[Range<Anchor>]>,
    pub(crate) current: usize,
    by_buffer: HashMap<BufferId, usize>,
    pub(crate) unsure: Option<PlacesApart>,
    /// The usages that change the value, if there are others too.
    pub(crate) writes: Option<PlacesApart>,
    /// Which of `ranges` are in `writes`.
    written: Arc<[bool]>,
}

impl Occurrences {
    pub(crate) fn count_in(&self, buffer: BufferId) -> usize {
        self.by_buffer.get(&buffer).copied().unwrap_or_default()
    }
}

impl Editor {
    pub(crate) fn set_occurrences(&mut self, ranges: &[Range<Anchor>], cx: &mut Context<Self>) {
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let mut by_buffer = HashMap::new();
        for range in ranges {
            if let Some((anchor, _)) = snapshot.anchor_to_buffer_anchor(range.start) {
                *by_buffer.entry(anchor.buffer_id).or_default() += 1;
            }
        }
        self.occurrences = Some(Occurrences {
            ranges: ranges.into(),
            current: 0,
            by_buffer,
            unsure: None,
            writes: None,
            written: vec![false; ranges.len()].into(),
        });
        self.highlight_occurrences(cx);
        self.follow_occurrence(cx);
    }

    pub(crate) fn set_written_occurrences(&mut self, writes: PlacesApart, cx: &mut Context<Self>) {
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let mut starts = HashSet::new();
        for (buffer, ranges) in &writes.places {
            let buffer = buffer.read(cx);
            starts.extend(ranges.iter().map(|range| (buffer.buffer_id(), range.start.to_offset(buffer))));
        }
        let Some(occurrences) = &mut self.occurrences else {
            return;
        };
        let is_written = |range: &Range<Anchor>| {
            let start = snapshot.anchor_to_buffer_anchor(range.start);
            start.is_some_and(|(anchor, buffer)| starts.contains(&(anchor.buffer_id, anchor.to_offset(buffer))))
        };
        occurrences.written = occurrences.ranges.iter().map(is_written).collect();
        occurrences.writes = Some(writes);
        self.highlight_occurrences(cx);
    }

    pub(crate) fn copy_occurrences(&mut self, other: &Self, cx: &mut Context<Self>) {
        if other.occurrences.is_some() {
            self.occurrences.clone_from(&other.occurrences);
            self.highlight_occurrences(cx);
        }
    }

    pub(crate) fn highlight_occurrences(&mut self, cx: &mut Context<Self>) {
        let Some(Occurrences { ranges, current, written, .. }) = self.occurrences.clone() else {
            return;
        };
        let review = self.rename_review.as_ref();
        let left_out: Vec<_> = (0..ranges.len()).map(|index| review.is_some_and(|it| it.is_left_out(index))).collect();
        self.highlight_background(
            HighlightKey::Occurrences,
            &ranges,
            move |index, theme| {
                let colors = theme.colors();
                if left_out[*index] {
                    // Out of the rename: only an outline of where the caret is.
                    if *index == current {
                        colors.editor_document_highlight_read_background
                    } else {
                        gpui::transparent_black()
                    }
                } else if *index == current {
                    colors.editor_occurrence_current_background
                } else if written[*index] {
                    colors.editor_document_highlight_write_background
                } else {
                    colors.editor_occurrence_background
                }
            },
            cx,
        );
    }

    /// Makes the match at the caret, or the last one before it, the current one.
    pub(crate) fn follow_occurrence(&mut self, cx: &mut Context<Self>) {
        let Some(occurrences) = &self.occurrences else {
            return;
        };
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let head = self.selections.newest_anchor().head();
        let started = occurrences.ranges.partition_point(|range| range.start.cmp(&head, &snapshot).is_le());
        let current = started.saturating_sub(1);
        if occurrences.current != current {
            self.occurrences.as_mut().unwrap().current = current;
            self.highlight_occurrences(cx);
        }
    }

    pub(crate) fn go_to_occurrence(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(occurrences) = &self.occurrences else {
            return;
        };
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let offsets: Vec<_> = occurrences
            .ranges
            .iter()
            .map(|range| range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot))
            .collect();
        let head = self.selections.newest_anchor().head();
        let folded = snapshot
            .anchor_to_buffer_anchor(head)
            .is_some_and(|(anchor, _)| self.is_buffer_folded(anchor.buffer_id, cx));
        // Folding a file takes the caret out of it: the step is then from the current match.
        let current = offsets.get(occurrences.current).filter(|_| folded);
        let head = current.map_or_else(|| head.to_offset(&snapshot), |current| current.start);
        let Some(target) = neighbouring_occurrence(&offsets, head, next) else {
            return;
        };
        let start = occurrences.ranges[target].start;
        if let Some((anchor, _)) = snapshot.anchor_to_buffer_anchor(start) {
            self.unfold_buffer(anchor.buffer_id, cx);
        }
        self.change_selections(SelectionEffects::scroll(Autoscroll::center()).unfold(), window, cx, |selections| {
            selections.select_anchor_ranges([start..start]);
        });
    }
}

/// The match after the caret, or the one before the match it is in, from the other end if there
/// is none. A match whose text was deleted is passed over.
fn neighbouring_occurrence<T: Copy + Ord>(ranges: &[Range<T>], caret: T, next: bool) -> Option<usize> {
    let mut left = ranges.iter().enumerate().filter(|(_, range)| range.start < range.end);
    let found = if next {
        left.clone().find(|(_, range)| range.start > caret).or_else(|| left.next())
    } else {
        left.clone().rfind(|(_, range)| range.end < caret).or_else(|| left.next_back())
    };
    found.map(|(index, _)| index)
}

/// Expand All, Collapse All and the steps from match to match.
#[derive(Default)]
pub struct OccurrencesToolbar {
    editor: Option<(Entity<Editor>, Subscription)>,
}

impl EventEmitter<ToolbarItemEvent> for OccurrencesToolbar {}

impl ToolbarItemView for OccurrencesToolbar {
    fn set_active_pane_item(
        &mut self,
        item: Option<&dyn ItemHandle>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> ToolbarItemLocation {
        self.editor = item
            .and_then(|item| item.downcast::<Editor>())
            .filter(|editor| editor.read(cx).occurrences.is_some())
            .map(|editor| {
                let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
                (editor, subscription)
            });
        if self.editor.is_some() { ToolbarItemLocation::PrimaryLeft } else { ToolbarItemLocation::Hidden }
    }
}

impl Render for OccurrencesToolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((editor, _)) = &self.editor else {
            return gpui::Empty.into_any_element();
        };
        let Some(occurrences) = &editor.read(cx).occurrences else {
            return gpui::Empty.into_any_element();
        };
        let position = format!("{} of {}", occurrences.current + 1, occurrences.ranges.len());
        let folding = ui::expand_collapse_buttons({
            let editor = editor.downgrade();
            move |expand, window, cx| {
                editor.update(cx, |editor, cx| editor.fold_all_files(!expand, window, cx)).ok();
            }
        });
        let step = |id: &'static str, icon: IconName, tooltip: &'static str, next: bool| {
            let editor = editor.downgrade();
            IconButton::new(id, icon).icon_size(IconSize::Small).tooltip(Tooltip::text(tooltip)).on_click(
                move |_, window, cx| {
                    editor
                        .update(cx, |editor, cx| {
                            window.focus(&editor.focus_handle(cx), cx);
                            editor.go_to_occurrence(next, window, cx);
                        })
                        .ok();
                },
            )
        };
        h_flex()
            .min_w_0()
            .pl_0p5()
            .gap_1()
            .children(folding)
            .child(Divider::vertical().mx_1())
            .child(step("previous-occurrence", IconName::ArrowUp, "Previous Occurrence", false))
            .child(step("next-occurrence", IconName::ArrowDown, "Next Occurrence", true))
            .child(Label::new(position).size(LabelSize::Small).color(Color::Muted))
            .children(review_buttons(editor, cx))
            .children(occurrences.writes.as_ref().map(|writes| places_button("writes", Color::Accent, writes, editor)))
            .children(
                occurrences
                    .unsure
                    .as_ref()
                    .map(|unsure| places_button("unsure-places", Color::Warning, unsure, editor)),
            )
            .into_any_element()
    }
}

fn places_button(id: &'static str, color: Color, places: &PlacesApart, editor: &Entity<Editor>) -> Button {
    let editor = editor.downgrade();
    let opened = places.clone();
    Button::new(id, places.label.clone())
        .label_size(LabelSize::Small)
        .color(color)
        .tooltip(Tooltip::text(places.tooltip))
        .on_click(move |_, window, cx| {
            editor.update(cx, |editor, cx| editor.open_places_apart(opened.clone(), window, cx)).ok();
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_neighbouring_occurrence_steps_and_wraps() {
        let ranges = [2..5, 8..11, 20..23];
        let next = |caret| neighbouring_occurrence(&ranges, caret, true);
        let previous = |caret| neighbouring_occurrence(&ranges, caret, false);
        assert_eq!([next(0), next(2), next(6), next(8), next(20)], [Some(0), Some(1), Some(1), Some(2), Some(0)]);
        // From the start, the middle or the end of a match to the one before it.
        assert_eq!([previous(8), previous(9), previous(11)], [Some(0); 3]);
        assert_eq!([previous(12), previous(2), previous(0)], [Some(1), Some(2), Some(2)]);
    }

    #[test]
    fn test_neighbouring_occurrence_skips_deleted_matches() {
        assert_eq!(neighbouring_occurrence(&[2..5, 8..8, 20..23], 2, true), Some(2));
        assert_eq!(neighbouring_occurrence(&[2..5, 8..8, 20..23], 20, false), Some(0));
        assert_eq!(neighbouring_occurrence(&[4..4], 1, true), None);
    }
}
