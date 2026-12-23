//! The three-way merge behind the merge editor, after IntelliJ's: the result starts as the base,
//! and every change the sides made to it waits there to be accepted or ignored.

use std::ops::Range;

use language::line_diff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Yours,
    Theirs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeKind {
    /// Only one side changed the base.
    One(Side),
    /// Both sides made the same change.
    Both,
    Conflict,
}

/// One stretch of the base that a side changed: whole lines, as byte ranges of each version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MergeChange {
    pub yours: Range<usize>,
    pub base: Range<usize>,
    pub theirs: Range<usize>,
    pub kind: ChangeKind,
    /// The word-level merge of a conflict whose sides changed different words.
    pub merged: Option<String>,
}

impl MergeChange {
    pub const fn range(&self, side: Side) -> &Range<usize> {
        match side {
            Side::Yours => &self.yours,
            Side::Theirs => &self.theirs,
        }
    }

    /// Whether `side` differs from the base here.
    pub fn changes(&self, side: Side) -> bool {
        match self.kind {
            ChangeKind::One(changed) => changed == side,
            ChangeKind::Both | ChangeKind::Conflict => true,
        }
    }
}

/// How far a change is settled: each side was accepted or ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    pub yours: bool,
    pub theirs: bool,
    /// One side of a conflict was accepted: accepting the other one appends it.
    pub accepted: bool,
}

impl Progress {
    pub const SETTLED: Self = Self { yours: true, theirs: true, accepted: true };

    pub const fn is_settled(self) -> bool {
        self.yours && self.theirs
    }

    pub const fn is_done(self, side: Side) -> bool {
        match side {
            Side::Yours => self.yours,
            Side::Theirs => self.theirs,
        }
    }

    const fn with_done(mut self, side: Side) -> Self {
        match side {
            Side::Yours => self.yours = true,
            Side::Theirs => self.theirs = true,
        }
        self
    }
}

/// What accepting a side does to the change's text in the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ResultEdit {
    Replace(String),
    Append(String),
}

/// Takes `side` of the change, whose text is `text`. A conflict stays open for the other side,
/// unless that side has no text to add.
pub(crate) fn accept(
    kind: ChangeKind,
    progress: Progress,
    side: Side,
    text: &str,
    other_text: &str,
) -> (Progress, ResultEdit) {
    let edit =
        if progress.accepted { ResultEdit::Append(text.to_string()) } else { ResultEdit::Replace(text.to_string()) };
    let progress = if kind == ChangeKind::Conflict && !progress.accepted && !other_text.is_empty() {
        Progress { accepted: true, ..progress.with_done(side) }
    } else {
        Progress::SETTLED
    };
    (progress, edit)
}

/// Leaves out what `side` did; the result keeps what it has.
pub(crate) fn ignore(kind: ChangeKind, progress: Progress, side: Side) -> Progress {
    if kind == ChangeKind::Conflict {
        progress.with_done(side)
    } else {
        Progress { yours: true, theirs: true, ..progress }
    }
}

/// A stretch of tokens changed by either side.
#[derive(Debug, PartialEq, Eq)]
struct Cluster {
    yours: Range<usize>,
    base: Range<usize>,
    theirs: Range<usize>,
}

/// Joins the edits of both sides into clusters. Edits that overlap or touch form one, so edits of
/// neighbouring lines conflict, as in git and IntelliJ.
fn clusters(yours: &[(Range<u32>, Range<u32>)], theirs: &[(Range<u32>, Range<u32>)]) -> Vec<Cluster> {
    let growth = |edit: &(Range<u32>, Range<u32>)| edit.1.len().cast_signed() - edit.0.len().cast_signed();
    let mut sides = [yours.iter().peekable(), theirs.iter().peekable()];
    // How far each side's tokens are shifted from the base's by the edits so far.
    let mut shift = [0isize; 2];
    let mut clusters = Vec::new();
    while let Some(start) = sides.iter_mut().filter_map(|side| side.peek().map(|edit| edit.0.start)).min() {
        let mut end = start;
        let before = shift;
        loop {
            let mut grew = false;
            for (side, shift) in sides.iter_mut().zip(&mut shift) {
                while let Some(edit) = side.next_if(|edit| edit.0.start <= end) {
                    end = end.max(edit.0.end);
                    *shift += growth(edit);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let (start, end) = (start as usize, end as usize);
        let side = |ix: usize| start.saturating_add_signed(before[ix])..end.saturating_add_signed(shift[ix]);
        clusters.push(Cluster { yours: side(0), base: start..end, theirs: side(1) });
    }
    clusters
}

/// `None` when neither side changed the text.
fn classify(yours: &str, base: &str, theirs: &str) -> Option<ChangeKind> {
    match (yours == base, theirs == base) {
        (true, true) => None,
        (true, false) => Some(ChangeKind::One(Side::Theirs)),
        (false, true) => Some(ChangeKind::One(Side::Yours)),
        (false, false) if yours == theirs => Some(ChangeKind::Both),
        (false, false) => Some(ChangeKind::Conflict),
    }
}

/// The byte offset where each line starts, and the end of the text.
fn line_offsets(text: &str) -> Vec<usize> {
    let mut offset = 0;
    let mut offsets = vec![0];
    for line in text.split_inclusive('\n') {
        offset += line.len();
        offsets.push(offset);
    }
    offsets
}

/// The changes between the versions, in document order. The texts have `\n` line endings.
pub(crate) fn merge_changes(yours: &str, base: &str, theirs: &str) -> Vec<MergeChange> {
    let offsets = [yours, base, theirs].map(line_offsets);
    let bytes = |version: usize, lines: Range<usize>| {
        let at = |line: usize| offsets[version][line.min(offsets[version].len() - 1)];
        at(lines.start)..at(lines.end)
    };
    clusters(&line_diff(base, yours), &line_diff(base, theirs))
        .into_iter()
        .filter_map(|cluster| {
            let ranges = (bytes(0, cluster.yours), bytes(1, cluster.base), bytes(2, cluster.theirs));
            let texts = (&yours[ranges.0.clone()], &base[ranges.1.clone()], &theirs[ranges.2.clone()]);
            let kind = classify(texts.0, texts.1, texts.2)?;
            let merged = (kind == ChangeKind::Conflict).then(|| merge_words(texts.0, texts.1, texts.2)).flatten();
            Some(MergeChange { yours: ranges.0, base: ranges.1, theirs: ranges.2, kind, merged })
        })
        .collect()
}

/// Words, line breaks, runs of blanks, and other characters one by one.
fn split_words(text: &str) -> Vec<&str> {
    let class = |c: char| match c {
        '\n' => 0,
        c if c.is_alphanumeric() || c == '_' => 1,
        c if c.is_whitespace() => 2,
        _ => 3,
    };
    let mut words = Vec::new();
    let mut start = 0;
    let mut previous = None;
    for (index, c) in text.char_indices() {
        if previous.is_some_and(|previous| previous != class(c) || matches!(previous, 0 | 3)) {
            words.push(&text[start..index]);
            start = index;
        }
        previous = Some(class(c));
    }
    if start < text.len() {
        words.push(&text[start..]);
    }
    words
}

/// Merges the versions word by word, when no word was changed by both sides differently.
fn merge_words(yours: &str, base: &str, theirs: &str) -> Option<String> {
    if yours.is_empty() || base.is_empty() || theirs.is_empty() {
        return None;
    }
    let words = [yours, base, theirs].map(split_words);
    // One word per line, for the line diff; a line break becomes a two-character "word" of its own.
    let lines = |words: &[&str]| -> String {
        words.iter().flat_map(|word| [if *word == "\n" { "\\n" } else { word }, "\n"]).collect()
    };
    let (yours, base, theirs) = (lines(&words[0]), lines(&words[1]), lines(&words[2]));
    let text = |version: usize, range: Range<usize>| words[version].get(range).map(|words| words.concat());
    let mut merged = String::new();
    let mut end = 0;
    for cluster in clusters(&line_diff(&base, &yours), &line_diff(&base, &theirs)) {
        merged += &text(1, end..cluster.base.start)?;
        end = cluster.base.end;
        let (yours, base, theirs) = (text(0, cluster.yours)?, text(1, cluster.base)?, text(2, cluster.theirs)?);
        merged += match classify(&yours, &base, &theirs) {
            Some(ChangeKind::Conflict) => return None,
            Some(ChangeKind::One(Side::Theirs)) => &theirs,
            _ => &yours,
        };
    }
    merged += &text(1, end..words[1].len())?;
    Some(merged)
}

/// The row of another pane that belongs next to `row`, given the changes' rows in both panes.
pub(crate) fn map_row(changes: impl IntoIterator<Item = (Range<f64>, Range<f64>)>, row: f64) -> f64 {
    let (mut from_end, mut to_end) = (0., 0.);
    for (from, to) in changes {
        if row < from.start {
            break;
        }
        if row < from.end {
            let part = (row - from.start) / (from.end - from.start);
            return to.start + part * (to.end - to.start);
        }
        (from_end, to_end) = (from.end, to.end);
    }
    to_end + row - from_end
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

    fn kinds(yours: &str, base: &str, theirs: &str) -> Vec<(ChangeKind, String, String, String)> {
        merge_changes(yours, base, theirs)
            .into_iter()
            .map(|change| {
                (change.kind, yours[change.yours].into(), base[change.base].into(), theirs[change.theirs].into())
            })
            .collect()
    }

    #[test]
    fn test_merge_changes_classifies_each_stretch() {
        let yours = "ONE\ntwo\nthree\nfour mine\nfive\nsix\nseven\nnew\n";
        let theirs = "one\ntwo\nadded\nthree\nfour yours\nfive\nseven\nnew\n";
        assert_eq!(
            kinds(yours, BASE, theirs),
            [
                (ChangeKind::One(Side::Yours), "ONE\n".into(), "one\n".into(), "one\n".into()),
                (ChangeKind::One(Side::Theirs), String::new(), String::new(), "added\n".into()),
                (ChangeKind::Conflict, "four mine\n".into(), "four\n".into(), "four yours\n".into()),
                (ChangeKind::One(Side::Theirs), "six\n".into(), "six\n".into(), String::new()),
                (ChangeKind::Both, "new\n".into(), String::new(), "new\n".into()),
            ]
        );
        assert!(merge_changes(BASE, BASE, BASE).is_empty());
    }

    #[test]
    fn test_merge_changes_without_a_base_or_final_newline() {
        // Both sides added the file.
        assert_eq!(kinds("a\n", "", "b\n"), [(ChangeKind::Conflict, "a\n".into(), String::new(), "b\n".into())]);
        assert_eq!(kinds("a\nb", "a\nx", "a\nc"), [(ChangeKind::Conflict, "b".into(), "x".into(), "c".into())]);
    }

    #[test]
    fn test_clusters_join_touching_edits() {
        // Base line 1 by one side and line 2 by the other touch; line 5 is apart.
        let found = clusters(&[(1..2, 1..3), (5..5, 6..7)], &[(2..3, 2..2)]);
        assert_eq!(
            found,
            [Cluster { yours: 1..4, base: 1..3, theirs: 1..2 }, Cluster { yours: 6..7, base: 5..5, theirs: 4..4 },]
        );
    }

    #[test]
    fn test_conflict_with_different_words_merges() {
        let changes =
            merge_changes("int total(long a, int b)\n", "int sum(int a, int b)\n", "int sum(int a, long b)\n");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].merged.as_deref(), Some("int total(long a, long b)\n"));
        assert_eq!(merge_words("a = 2\n", "a = 1\n", "a = 3\n"), None);
        assert_eq!(merge_words("", "a\n", "b\n"), None);
        assert_eq!(merge_words("x\\n\nb\n", "a\nb\n", "a\nc\n").as_deref(), Some("x\\n\nc\n"));
    }

    #[test]
    fn test_split_words() {
        assert_eq!(split_words("foo_1  = (b)\n\n"), ["foo_1", "  ", "=", " ", "(", "b", ")", "\n", "\n"]);
        assert!(split_words("").is_empty());
    }

    #[test]
    fn test_line_offsets() {
        assert_eq!(line_offsets("ab\nc"), [0, 3, 4]);
        assert_eq!(line_offsets(""), [0]);
    }

    #[test]
    fn test_accept_and_ignore() {
        let open = Progress::default();
        // A one-sided change is settled at once.
        let one = ChangeKind::One(Side::Theirs);
        assert_eq!(accept(one, open, Side::Theirs, "t", "b"), (Progress::SETTLED, ResultEdit::Replace("t".into())));
        assert!(ignore(one, open, Side::Theirs).is_settled());
        // A conflict takes one side, then the other after it.
        let (progress, edit) = accept(ChangeKind::Conflict, open, Side::Yours, "y", "t");
        assert_eq!(edit, ResultEdit::Replace("y".into()));
        assert!(progress.is_done(Side::Yours) && !progress.is_done(Side::Theirs) && !progress.is_settled());
        assert_eq!(
            accept(ChangeKind::Conflict, progress, Side::Theirs, "t", "y"),
            (Progress::SETTLED, ResultEdit::Append("t".into()))
        );
        assert!(ignore(ChangeKind::Conflict, progress, Side::Theirs).is_settled());
        // Ignoring one side first leaves the other to replace the base.
        let ignored = ignore(ChangeKind::Conflict, open, Side::Yours);
        assert!(!ignored.is_settled());
        let accepted = accept(ChangeKind::Conflict, ignored, Side::Theirs, "t", "y");
        assert_eq!(accepted.1, ResultEdit::Replace("t".into()));
        assert!(accepted.0.is_settled());
        // The other side deleted the lines: nothing to append.
        assert!(accept(ChangeKind::Conflict, open, Side::Yours, "y", "").0.is_settled());
    }

    #[test]
    fn test_change_ranges() {
        let change = &merge_changes("a\nx\n", "a\n", "a\n")[0];
        assert_eq!((change.range(Side::Yours), change.range(Side::Theirs)), (&(2..4), &(2..2)));
        assert!(change.changes(Side::Yours) && !change.changes(Side::Theirs));
    }

    #[test]
    fn test_map_row() {
        // Rows 2..4 here are rows 2..6 there; 8..8 here is 10..13 there.
        let changes = [(2.0..4.0, 2.0..6.0), (8.0..8.0, 10.0..13.0)];
        let map = |row| map_row(changes.clone(), row);
        assert_eq!((map(1.0), map(3.0), map(5.0), map(9.0)), (1.0, 4.0, 7.0, 14.0));
        assert_eq!(map_row([], 7.5), 7.5);
    }
}
