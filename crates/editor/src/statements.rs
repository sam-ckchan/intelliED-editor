use std::ops::Range;

use language::statements;
use language::statements::MoveStatement;
use language::statements::Swap;

use super::Buffer;
use super::Context;
use super::Crease;
use super::Editor;
use super::EditorMode;
use super::Entity;
use super::GoToNextMethod;
use super::GoToPreviousMethod;
use super::MoveLineDown;
use super::MoveLineUp;
use super::MoveStatementDown;
use super::MoveStatementUp;
use super::Point;
use super::SelectionEffects;
use super::ToPoint;
use super::Window;

impl Editor {
    pub(super) fn move_statement_up(&mut self, _: &MoveStatementUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_statement(false, window, cx);
    }

    pub(super) fn move_statement_down(&mut self, _: &MoveStatementDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_statement(true, window, cx);
    }

    fn move_statement(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.code_buffer(cx) else {
            cx.propagate();
            return;
        };
        if self.read_only(cx) {
            return;
        }
        let snapshot = buffer.read(cx).snapshot();
        let text = snapshot.text();
        let display_map = self.display_snapshot(cx);
        let multibuffer = display_map.buffer_snapshot();
        let to_buffer = |point: Point| Some(multibuffer.point_to_buffer_point(point)?.1);

        // Several carets move their lines.
        let selections = self.selections.all::<Point>(&display_map);
        let selection = match selections.as_slice() {
            [selection] => to_buffer(selection.start).zip(to_buffer(selection.end)).map(|range| (range, selection)),
            _ => None,
        };
        let moved = selection.and_then(|((start, end), selection)| {
            let tree = statements::parse(snapshot.language()?, &text)?;
            let rows = selected_rows(start, end);
            Some((statements::move_statement(tree.root_node(), &text, rows, down)?, start..end, selection.reversed))
        });
        let (swap, selected, reversed) = match moved {
            Some((MoveStatement::Swap(swap), selected, reversed)) => (swap, selected, reversed),
            Some((MoveStatement::Stays, ..)) => return,
            None if down => return self.move_line_down(&MoveLineDown, window, cx),
            None => return self.move_line_up(&MoveLineUp, window, cx),
        };

        let edits = swap_edits(&swap, &text, down);
        // The moved lines stay in place and keep their folds; the neighbour is written again.
        let neighbour = if down { &swap.below } else { &swap.above };
        let neighbour_range = Point::new(neighbour.start as u32, 0)
            ..Point::new(neighbour.end as u32 - 1, snapshot.line_len(neighbour.end as u32 - 1));
        let to_anchor = |point: Point, editor: &Self, cx: &Context<Self>| {
            editor.buffer.read(cx).buffer_point_to_anchor(&buffer, point, cx)
        };
        let neighbour_anchors =
            to_anchor(neighbour_range.start, self, cx).zip(to_anchor(neighbour_range.end, self, cx));
        let folds: Vec<_> = neighbour_anchors
            .iter()
            .flat_map(|(start, end)| display_map.folds_in_range(*start..*end))
            .filter_map(|fold| {
                let start = to_buffer(fold.range.start.to_point(multibuffer))?;
                let end = to_buffer(fold.range.end.to_point(multibuffer))?;
                Some((start..end, fold.placeholder.clone()))
            })
            .collect();

        self.transact(window, cx, |this, window, cx| {
            if let Some((start, end)) = neighbour_anchors {
                this.unfold_ranges(&[start..end], true, false, cx);
            }
            buffer.update(cx, |buffer, cx| buffer.edit(edits, None, cx));
            let folds = folds
                .into_iter()
                .filter_map(|(range, placeholder)| {
                    let start = to_anchor(shifted(range.start, &swap, !down), this, cx)?;
                    let end = to_anchor(shifted(range.end, &swap, !down), this, cx)?;
                    Some(Crease::simple(start..end, placeholder))
                })
                .collect();
            this.fold_creases(folds, false, window, cx);
            let start = to_anchor(shifted(selected.start, &swap, down), this, cx);
            let end = to_anchor(shifted(selected.end, &swap, down), this, cx);
            if let Some((start, end)) = start.zip(end) {
                let range = if reversed { end..start } else { start..end };
                this.change_selections(SelectionEffects::default(), window, cx, |s| s.select_anchor_ranges([range]));
            }
        });
    }

    pub(super) fn go_to_next_method(&mut self, _: &GoToNextMethod, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_neighbouring_method(true, window, cx);
    }

    pub(super) fn go_to_previous_method(
        &mut self,
        _: &GoToPreviousMethod,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_neighbouring_method(false, window, cx);
    }

    fn go_to_neighbouring_method(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.code_buffer(cx).map(|buffer| buffer.read(cx).snapshot());
        let Some((snapshot, tree)) = snapshot.and_then(|snapshot| {
            let tree = statements::parse(snapshot.language()?, &snapshot.text())?;
            Some((snapshot, tree))
        }) else {
            cx.propagate();
            return;
        };
        let display_map = self.display_snapshot(cx);
        let head = self.selections.newest::<Point>(&display_map).head();
        let Some((_, head)) = display_map.buffer_snapshot().point_to_buffer_point(head) else {
            return;
        };
        let offset = snapshot.point_to_offset(head);
        if let Some(name) = statements::neighbouring_method(tree.root_node(), offset, next) {
            self.go_to_singleton_buffer_point_silently(snapshot.offset_to_point(name), window, cx);
        }
    }

    /// The file of a code editor, not of an input field or a view on several files.
    fn code_buffer(&self, cx: &Context<Self>) -> Option<Entity<Buffer>> {
        self.buffer.read(cx).as_singleton().filter(|_| matches!(self.mode, EditorMode::Full { .. }))
    }
}

/// The selected lines, end inclusive, without the one where a selection of whole lines ends.
fn selected_rows(start: Point, end: Point) -> Range<usize> {
    let ends_before_line = end.column == 0 && end.row > start.row;
    start.row as usize..(end.row - u32::from(ends_before_line)) as usize
}

/// Where a position in one of the two blocks is after the swap.
const fn shifted(point: Point, swap: &Swap, down: bool) -> Point {
    let row = if down {
        point.row as usize + swap.below.end - swap.above.end
    } else {
        point.row as usize - (swap.below.start - swap.above.start)
    };
    Point::new(row as u32, point.column)
}

/// Writes the neighbour on the other side of the moved lines, which only change by a separator.
fn swap_edits(swap: &Swap, text: &str, down: bool) -> Vec<(Range<usize>, String)> {
    let line_starts: Vec<usize> =
        std::iter::once(0).chain(text.match_indices('\n').map(|(index, _)| index + 1)).collect();
    let line_end = |row: usize| line_starts.get(row + 1).map_or(text.len(), |start| start - 1);
    let new_lines: Vec<&str> = swap.text.split('\n').collect();

    let (moved, new_moved) = if down {
        (&swap.above, new_lines.len() - swap.above.len()..new_lines.len())
    } else {
        (&swap.below, 0..swap.below.len())
    };
    let mut edits: Vec<_> = moved
        .clone()
        .zip(&new_lines[new_moved.clone()])
        .filter(|(row, line)| text[line_starts[*row]..line_end(*row)] != ***line)
        .map(|(row, line)| (line_starts[row]..line_end(row), line.to_string()))
        .collect();
    if down {
        let start = line_starts[moved.start];
        edits.insert(0, (start..start, new_lines[..new_moved.start].join("\n") + "\n"));
        edits.push((line_end(moved.end - 1)..line_end(swap.below.end - 1), String::new()));
    } else {
        let end = line_end(moved.end - 1);
        edits.insert(0, (line_starts[swap.above.start]..line_starts[moved.start], String::new()));
        edits.push((end..end, format!("\n{}", new_lines[new_moved.end..].join("\n"))));
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, edits: Vec<(Range<usize>, String)>) -> String {
        let mut result = text.to_string();
        for (range, new) in edits.into_iter().rev() {
            result.replace_range(range, &new);
        }
        result
    }

    #[test]
    fn test_swap_edits_write_the_swapped_text() {
        for (head, tail) in [("", ""), ("[\n", "\n]"), ("[\n", "\n]\n")] {
            let text = format!("{head}a,\nb,\n\nc{tail}");
            let first = head.lines().count();
            let swap = Swap { above: first..first + 2, below: first + 3..first + 4, text: "c,\n\na,\nb".into() };
            let expected = format!("{head}c,\n\na,\nb{tail}");
            assert_eq!(apply(&text, swap_edits(&swap, &text, true)), expected);
            assert_eq!(apply(&text, swap_edits(&swap, &text, false)), expected);
        }
    }

    #[test]
    fn test_moved_lines_are_not_written_again() {
        let text = "one {\n}\ntwo\n";
        let swap = Swap { above: 0..2, below: 2..3, text: "two\none {\n}".into() };
        assert_eq!(swap_edits(&swap, text, true), [(0..0, "two\n".to_string()), (7..11, String::new())]);
        assert_eq!(swap_edits(&swap, text, false), [(0..8, String::new()), (11..11, "\none {\n}".to_string())]);
    }

    #[test]
    fn test_shifted_follows_its_block() {
        let swap = Swap { above: 1..4, below: 5..6, text: String::new() };
        assert_eq!(shifted(Point::new(2, 3), &swap, true), Point::new(4, 3));
        assert_eq!(shifted(Point::new(5, 3), &swap, false), Point::new(1, 3));
    }

    #[test]
    fn test_selected_rows_leave_out_an_untouched_last_line() {
        assert_eq!(selected_rows(Point::new(2, 4), Point::new(2, 4)), 2..2);
        assert_eq!(selected_rows(Point::new(2, 0), Point::new(2, 0)), 2..2);
        assert_eq!(selected_rows(Point::new(2, 0), Point::new(4, 0)), 2..3);
        assert_eq!(selected_rows(Point::new(2, 0), Point::new(4, 1)), 2..4);
    }
}
