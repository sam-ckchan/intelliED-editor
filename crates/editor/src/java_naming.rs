//! Typing the name of what was just extracted, at all its places at once.

use std::ops::Range;
use std::sync::Arc;

use gpui::Context;
use gpui::Entity;
use gpui::Window;
use language::Buffer;
use language::Selection;
use language::TransactionId;
use multi_buffer::Anchor;
use project::Project;

use crate::Editor;
use crate::SelectionEffects;

pub(crate) struct Naming {
    buffer: Entity<Buffer>,
    /// The undo step that what is typed belongs to.
    step: TransactionId,
    /// Where the name is, the declaration first.
    places: Vec<Range<text::Anchor>>,
}

impl Editor {
    /// Selects the new name everywhere. Undo goes back to `before`.
    pub(crate) fn start_naming(
        &mut self,
        buffer: Entity<Buffer>,
        step: TransactionId,
        places: Vec<Range<text::Anchor>>,
        before: Arc<[Selection<Anchor>]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection_history.insert_transaction(step, before, None);
        // Only there is the step one of this editor's own.
        if self.buffer.read(cx).as_singleton().as_ref() != Some(&buffer) {
            return;
        }
        let naming = Naming { buffer, step, places };
        let ranges = self.naming_ranges(&naming, cx);
        self.java_naming = None;
        self.change_selections(SelectionEffects::no_scroll(), window, cx, |s| s.select_anchor_ranges(ranges));
        self.java_naming = Some(naming);
    }

    fn naming_ranges(&self, naming: &Naming, cx: &Context<Self>) -> Vec<Range<Anchor>> {
        let snapshot = self.buffer.read(cx).snapshot(cx);
        naming.places.iter().filter_map(|place| snapshot.anchor_range_in_buffer(place.clone())).collect()
    }

    /// Ends the naming once something else is selected.
    pub(crate) fn check_naming(&mut self, cx: &mut Context<Self>) {
        let Some(naming) = &self.java_naming else { return };
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let places = self.naming_ranges(naming, cx);
        let selections = self.selections.disjoint_anchors();
        let is_in = |place: &Range<Anchor>, selection: &Selection<Anchor>| {
            place.start.cmp(&selection.start, &snapshot).is_le() && place.end.cmp(&selection.end, &snapshot).is_ge()
        };
        let is_same = selections.len() == places.len()
            && selections.iter().all(|selection| places.iter().any(|place| is_in(place, selection)));
        if !is_same || self.selections.pending_anchor().is_some() {
            self.java_naming = None;
            self.finalize_last_transaction(cx);
        }
    }

    /// Makes what was typed part of the undo step of the extraction.
    pub(crate) fn group_naming(&mut self, cx: &mut Context<Self>) {
        let Some(step) = self.java_naming.as_ref().map(|naming| naming.step) else { return };
        self.group_until_transaction(step, cx);
        if let Some(transaction) = self.selection_history.transaction_mut(step) {
            transaction.redo = Some(self.selections.disjoint_anchors_arc());
        }
    }

    /// Enter and Escape: one cursor after the name, where the expression was. Enter keeps on asking while the name can't
    /// stay.
    pub(crate) fn end_naming(&mut self, is_checked: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(naming) = &self.java_naming else { return false };
        if is_checked && let Some(refusal) = Project::java_name_refusal(&naming.buffer, &naming.places, cx) {
            self.say(format!("Choose another name: {refusal}"), cx);
            return true;
        }
        let ranges = self.naming_ranges(naming, cx);
        self.java_naming = None;
        self.finalize_last_transaction(cx);
        if let Some(place) = ranges.get(1).or(ranges.first()) {
            let end = place.end;
            self.change_selections(SelectionEffects::default(), window, cx, |s| s.select_anchor_ranges([end..end]));
        }
        true
    }
}
