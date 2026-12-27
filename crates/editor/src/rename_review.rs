//! The tab that shows what a Java rename would change, before any file is touched. Single usages or
//! files can be left out; the rest is then changed and saved at once.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;

use anyhow::Result;
use gpui::Entity;
use gpui::FontWeight;
use gpui::HighlightStyle;
use gpui::StrikethroughStyle;
use gpui::Task;
use gpui::px;
use language::Buffer;
use project::InlayId;
use project::java_rename::JavaRenameReview;
use project::java_rename::Places;
use text::Point;
use text::ToPoint as _;
use ui::ButtonStyle;
use ui::Divider;
use ui::TintColor;
use ui::Tooltip;
use ui::prelude::*;
use workspace::SaveIntent;
use workspace::Workspace;

use crate::BufferId;
use crate::Editor;
use crate::HighlightKey;
use crate::MultibufferSelectionMode;
use crate::actions::ApplyRename;
use crate::actions::ToggleRenameFile;
use crate::actions::ToggleRenameUsage;
use crate::hover_links::InlayHighlight;
use crate::inlays::Inlay;
use crate::inlays::InlayContent;

pub(crate) struct RenameReview {
    old_name: String,
    new_name: String,
    /// By usage, in the order of the tab.
    left_out: Vec<bool>,
    unsure: Places,
    moved: Option<(PathBuf, PathBuf)>,
    applying: bool,
}

impl RenameReview {
    pub(crate) fn is_left_out(&self, index: usize) -> bool {
        self.left_out.get(index).copied().unwrap_or_default()
    }
}

type Locations = HashMap<Entity<Buffer>, Vec<Range<Point>>>;

fn locations(places: &Places, cx: &App) -> Locations {
    let points = |(buffer, ranges): &(Entity<Buffer>, Vec<Range<text::Anchor>>)| {
        let snapshot = buffer.read(cx).snapshot();
        let ranges = ranges.iter().map(|range| range.start.to_point(&snapshot)..range.end.to_point(&snapshot));
        (buffer.clone(), ranges.collect())
    };
    places.iter().map(points).collect()
}

/// Leaves the usages at `indices` out, or takes them in when all of them are out.
fn toggle(left_out: &mut [bool], indices: &[usize]) {
    let leave_out = indices.iter().any(|index| !left_out[*index]);
    for index in indices {
        left_out[*index] = leave_out;
    }
}

fn unsure_label(count: usize) -> String {
    if count == 1 { "1 place is uncertain".to_string() } else { format!("{count} places are uncertain") }
}

impl Editor {
    /// Shows a planned rename in a tab of its own.
    pub(crate) fn open_rename_review(
        review: JavaRenameReview,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let JavaRenameReview { old_name, new_name, usages, unsure, moved } = review;
        let title = format!("Rename: {old_name} → {new_name}");
        let usages = locations(&usages, cx);
        let mode = MultibufferSelectionMode::First;
        let opened = Self::open_locations_in_multibuffer(workspace, usages, title, false, mode, window, cx);
        let Some((editor, _)) = opened else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let count = editor.occurrences.as_ref().map_or(0, |occurrences| occurrences.ranges.len());
            let left_out = vec![false; count];
            editor.rename_review = Some(RenameReview { old_name, new_name, left_out, unsure, moved, applying: false });
            editor.set_read_only(true);
            editor.show_rename_review(cx);
        });
    }

    /// Strikes the old names through and puts the new ones behind them.
    fn show_rename_review(&mut self, cx: &mut Context<Self>) {
        let (Some(review), Some(occurrences)) = (&self.rename_review, &self.occurrences) else {
            return;
        };
        let ranges = occurrences.ranges.clone();
        let included = || ranges.iter().enumerate().filter(|(index, _)| !review.left_out[*index]);
        let old: Vec<_> = included().map(|(_, range)| range.clone()).collect();
        let new: Vec<_> = included()
            .map(|(index, range)| Inlay {
                id: InlayId::Rename(index),
                position: range.end,
                content: InlayContent::Text(format!(" {}", review.new_name).as_str().into()),
            })
            .collect();
        let highlights = new.iter().map(|inlay| InlayHighlight {
            inlay: inlay.id,
            inlay_position: inlay.position,
            range: 0..inlay.text().len(),
        });
        let highlights = highlights.collect();
        let struck = StrikethroughStyle { thickness: px(1.), color: None };
        let old_style = HighlightStyle { strikethrough: Some(struck), ..Default::default() };
        let new_style = HighlightStyle {
            color: Some(cx.theme().status().created),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let shown: Vec<_> = (0..ranges.len()).map(InlayId::Rename).collect();
        self.splice_inlays(&shown, new, cx);
        self.highlight_text(HighlightKey::RenameReview, old, old_style, cx);
        self.highlight_inlays(HighlightKey::RenameReview, highlights, new_style, cx);
        self.highlight_occurrences(cx);
    }

    pub(crate) fn toggle_rename_usage(&mut self, _: &ToggleRenameUsage, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(current) = self.occurrences.as_ref().map(|occurrences| occurrences.current) {
            self.toggle_in_review(&[current], cx);
        }
    }

    pub(crate) fn toggle_rename_file(&mut self, _: &ToggleRenameFile, _: &mut Window, cx: &mut Context<Self>) {
        let Some(occurrences) = &self.occurrences else {
            return;
        };
        let buffers = self.occurrence_buffers(cx);
        let current = buffers.get(occurrences.current).copied();
        let same: Vec<_> = (0..buffers.len()).filter(|index| current == Some(buffers[*index])).collect();
        self.toggle_in_review(&same, cx);
    }

    fn occurrence_buffers(&self, cx: &App) -> Vec<Option<BufferId>> {
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let ranges = self.occurrences.iter().flat_map(|occurrences| occurrences.ranges.iter());
        ranges.map(|range| Some(snapshot.anchor_to_buffer_anchor(range.start)?.0.buffer_id)).collect()
    }

    fn toggle_in_review(&mut self, indices: &[usize], cx: &mut Context<Self>) {
        if let Some(review) = self.rename_review.as_mut().filter(|review| !review.applying) {
            toggle(&mut review.left_out, indices);
            self.show_rename_review(cx);
        }
    }

    /// Changes and saves everything that isn't left out, and closes the tab.
    pub(crate) fn apply_rename(
        &mut self,
        _: &ApplyRename,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        let (project, workspace) = (self.project.clone()?, self.workspace()?.downgrade());
        let occurrences = self.occurrences.clone()?;
        let review = self.rename_review.as_mut().filter(|review| !review.applying)?;
        let mut usages = Places::new();
        for (range, _) in occurrences.ranges.iter().zip(&review.left_out).filter(|(_, left_out)| !**left_out) {
            let buffer = self.buffer.read(cx);
            let (Some((source, start)), Some((_, end))) =
                (buffer.text_anchor_for_position(range.start, cx), buffer.text_anchor_for_position(range.end, cx))
            else {
                continue;
            };
            match usages.last_mut().filter(|(last, _)| *last == source) {
                Some((_, ranges)) => ranges.push(start..end),
                None => usages.push((source, vec![start..end])),
            }
        }
        if usages.is_empty() {
            return Some(Task::ready(Err(anyhow::anyhow!("Every usage is left out, so there is nothing to rename"))));
        }
        review.applying = true;
        // The file keeps its name when nothing in it is renamed.
        let moved = review.moved.clone().filter(|(from, _)| {
            let path = |source: &Entity<Buffer>| Some(source.read(cx).file()?.as_local()?.abs_path(cx));
            usages.iter().any(|(source, _)| path(source).as_ref() == Some(from))
        });
        let names = (review.old_name.clone(), review.new_name.clone());
        let unsure: usize = review.unsure.iter().map(|(_, ranges)| ranges.len()).sum();
        let unsaved_before = project.read(cx).unsaved_buffers(cx);
        let applied = project
            .update(cx, |project, cx| project.apply_java_rename(names.0.clone(), names.1.clone(), usages, moved, cx));
        Some(cx.spawn_in(window, async move |editor, cx| {
            let transaction = match applied.await {
                Ok(transaction) => transaction,
                Err(error) => {
                    editor.update(cx, |editor, _| {
                        if let Some(review) = &mut editor.rename_review {
                            review.applying = false;
                        }
                    })?;
                    return Err(error);
                }
            };
            let saved = Self::save_rename(
                &editor,
                names,
                transaction,
                &unsaved_before,
                unsure,
                &project,
                workspace.clone(),
                cx,
            );
            saved.await?;
            workspace.update_in(cx, |workspace, window, cx| {
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                if let Some(pane) = workspace.pane_for(&editor) {
                    pane.update(cx, |pane, cx| {
                        pane.close_item_by_id(editor.entity_id(), SaveIntent::Skip, window, cx).detach_and_log_err(cx);
                    });
                }
            })
        }))
    }

    pub(crate) fn cancel_rename_review(&self, window: &Window, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        let Some(workspace) = self.workspace() else {
            return;
        };
        let editor = cx.entity();
        window.defer(cx, move |window, cx| {
            workspace.update(cx, |workspace, cx| {
                if let Some(pane) = workspace.pane_for(&editor) {
                    pane.update(cx, |pane, cx| {
                        pane.close_item_by_id(id, SaveIntent::Skip, window, cx).detach_and_log_err(cx);
                    });
                }
            });
        });
    }

    fn open_unsure_places(&self, window: &Window, cx: &mut Context<Self>) {
        let (Some(review), Some(workspace)) = (&self.rename_review, self.workspace()) else {
            return;
        };
        let places = locations(&review.unsure, cx);
        let title = format!("Not renamed: {}", review.old_name);
        window.defer(cx, move |window, cx| {
            workspace.update(cx, |workspace, cx| {
                let mode = MultibufferSelectionMode::First;
                Self::open_locations_in_multibuffer(workspace, places, title, false, mode, window, cx);
            });
        });
    }
}

/// The review's part of the toolbar.
pub(crate) fn review_buttons(editor: &Entity<Editor>, cx: &App) -> Option<AnyElement> {
    let view = editor.read(cx);
    let (review, occurrences) = (view.rename_review.as_ref()?, view.occurrences.as_ref()?);
    let left_out = review.left_out.iter().filter(|left_out| **left_out).count();
    let (total, included) = (review.left_out.len(), review.left_out.len() - left_out);
    let is_out = review.is_left_out(occurrences.current);
    let unsure = review.unsure.iter().map(|(_, ranges)| ranges.len()).sum();
    let button = |id: &'static str, label: String, run: fn(&mut Editor, &mut Window, &mut Context<Editor>)| {
        let editor = editor.clone();
        Button::new(id, label).label_size(LabelSize::Small).on_click(move |_, window, cx| {
            editor.update(cx, |editor, cx| run(editor, window, cx));
        })
    };
    let action = |tooltip: &'static str, action: &dyn gpui::Action| {
        let action = action.boxed_clone();
        let focus = view.focus_handle.clone();
        move |_: &mut Window, cx: &mut App| Tooltip::for_action_in(tooltip, &*action, &focus, cx)
    };
    let moves = review.moved.as_ref().and_then(|(from, to)| {
        let name = |path: &PathBuf| Some(path.file_name()?.to_string_lossy().into_owned());
        Some(format!("{} becomes {}", name(from)?, name(to)?))
    });
    let label = if is_out { "Take In" } else { "Leave Out" };
    let buttons = h_flex()
        .min_w_0()
        .gap_1()
        .child(Divider::vertical().mx_1())
        .child(
            button("toggle-rename-usage", label.to_string(), |editor, window, cx| {
                editor.toggle_rename_usage(&ToggleRenameUsage, window, cx)
            })
            .tooltip(action("Leave this usage out of the rename, or take it in again", &ToggleRenameUsage)),
        )
        .child(
            button("toggle-rename-file", "Whole File".to_string(), |editor, window, cx| {
                editor.toggle_rename_file(&ToggleRenameFile, window, cx)
            })
            .tooltip(action("Leave all usages in this file out, or take them in again", &ToggleRenameFile)),
        )
        .child(Divider::vertical().mx_1())
        .child(
            button("apply-rename", format!("Rename {included} of {total}"), |editor, window, cx| {
                if let Some(task) = editor.apply_rename(&ApplyRename, window, cx) {
                    editor.detach_and_notify_err(task, window, cx);
                }
            })
            .style(ButtonStyle::Tinted(TintColor::Accent))
            .disabled(included == 0 || review.applying)
            .tooltip(action("Change and save the files", &ApplyRename)),
        )
        .child(button("cancel-rename", "Cancel".to_string(), |editor, window, cx| {
            editor.cancel_rename_review(window, cx)
        }))
        .when(unsure > 0, |this| {
            this.child(
                button("unsure-places", unsure_label(unsure), |editor, window, cx| {
                    editor.open_unsure_places(window, cx)
                })
                .color(Color::Warning)
                .tooltip(Tooltip::text("The name may mean the same thing there. These places are not renamed")),
            )
        })
        .children(moves.map(|moves| Label::new(moves).size(LabelSize::Small).color(Color::Muted).truncate()));
    Some(buttons.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_toggle_leaves_out_first_and_takes_in_when_all_are_out() {
        let mut left_out = [false, true, false, false];
        toggle(&mut left_out, &[1, 2]);
        assert_eq!(left_out, [false, true, true, false]);
        toggle(&mut left_out, &[1, 2]);
        assert_eq!(left_out, [false; 4]);
        toggle(&mut left_out, &[3]);
        assert_eq!(left_out, [false, false, false, true]);
    }

    #[test]
    fn test_unsure_label() {
        assert_eq!(unsure_label(1), "1 place is uncertain");
        assert_eq!(unsure_label(3), "3 places are uncertain");
    }
}
