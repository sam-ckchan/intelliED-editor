//! What a row shows of a line that is too long for it.

use std::ops::Range;

pub(crate) const ELLIPSIS: &str = "…";

/// The part of `text` that fits into `width` with an ellipsis on the sides that are cut. The match is
/// always in it, with what follows it for up to a third of the row. `x` is where an index of the
/// text is drawn.
pub(crate) fn visible_part(
    text: &str,
    matched: &Range<usize>,
    width: f32,
    ellipsis: f32,
    x: impl Fn(usize) -> f32,
) -> Range<usize> {
    let whole = x(text.len());
    if whole <= width {
        return 0..text.len();
    }
    let indices: Vec<usize> = text.char_indices().map(|(index, _)| index).chain([text.len()]).collect();
    let match_end = x(matched.end);
    let following = (whole - match_end).min(width / 3.);
    let mut needed = match_end + following;
    if needed < whole {
        needed += ellipsis;
    }
    let mut start = 0;
    let mut left = 0.;
    if needed > width {
        let cut = needed + ellipsis - width;
        let first = indices.get(indices.partition_point(|index| x(*index) < cut));
        start = first.copied().unwrap_or(text.len()).min(matched.start);
        left = x(start) - if start > 0 { ellipsis } else { 0. };
    }
    if whole - left <= width {
        return start..text.len();
    }
    let fitting = indices.partition_point(|index| x(*index) <= left + width - ellipsis);
    start..indices[fitting.saturating_sub(1)].max(start)
}

/// Where `range` of a text is in its shown `part`, which starts after `prefix` bytes.
pub(crate) fn shown_range(range: &Range<usize>, part: &Range<usize>, prefix: usize) -> Option<Range<usize>> {
    let shown = range.start.max(part.start)..range.end.min(part.end);
    (!shown.is_empty()).then(|| shown.start - part.start + prefix..shown.end - part.start + prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The row in a font where every character is 1 wide.
    fn row(text: &str, matched: &str, width: usize) -> String {
        let start = text.find(matched).unwrap();
        let x = |index: usize| text[..index].chars().count() as f32;
        let part = visible_part(text, &(start..start + matched.len()), width as f32, 1., x);
        let mut row = text[part.clone()].to_string();
        if part.start > 0 {
            row.insert_str(0, ELLIPSIS);
        }
        if part.end < text.len() {
            row.push_str(ELLIPSIS);
        }
        assert!(row.chars().count() <= width, "{row}");
        row
    }

    #[test]
    fn test_a_line_that_fits_is_whole() {
        assert_eq!(row("a.find(id)", "find", 10), "a.find(id)");
    }

    #[test]
    fn test_the_start_is_cut_for_the_match() {
        assert_eq!(row("Map<String, View> views = service.find(ids);", "find", 20), "… service.find(ids);");
    }

    #[test]
    fn test_only_the_end_is_cut_when_the_match_is_early() {
        assert_eq!(row("find(first, second, third, fourth);", "find", 20), "find(first, second,…");
        assert_eq!(row("a = find(first, second, third, fourth);", "find", 20), "a = find(first, sec…");
    }

    #[test]
    fn test_both_ends_are_cut() {
        // A third of the row is left for what follows.
        assert_eq!(row("aaaaaaaaaaaaaaaaaaaaaaaafindbbbbbbbbbbbbbbbbbbbb", "find", 21), "…aaaaaaaafindbbbbbbb…");
    }

    #[test]
    fn test_a_match_that_is_too_long_shows_its_start() {
        assert_eq!(row("the = aVeryLongNameOfAMethod()", "aVeryLongNameOfAMethod", 10), "…aVeryLon…");
    }

    #[test]
    fn test_characters_stay_whole() {
        assert_eq!(row("名字名字名字名字.find(x)", "find", 12), "…字名字.find(x)");
    }

    #[test]
    fn test_a_row_without_room() {
        assert_eq!(visible_part("abc.find()", &(4..8), 0., 1., |index| index as f32), 4..4);
        assert_eq!(visible_part("return count", &(7..12), 0., 1., |index| index as f32), 7..7);
    }

    #[test]
    fn test_shown_range() {
        assert_eq!(shown_range(&(12..16), &(10..20), 3), Some(5..9));
        assert_eq!(shown_range(&(5..12), &(10..20), 3), Some(3..5));
        assert_eq!(shown_range(&(18..30), &(10..20), 0), Some(8..10));
        assert_eq!(shown_range(&(0..10), &(10..20), 3), None);
    }
}
