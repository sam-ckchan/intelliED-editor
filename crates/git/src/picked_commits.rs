//! What some commits of the history changed, without what the commits between them did.
//!
//! Each commit's own change of a file is known exactly: its parent's version and its own. Two of them
//! are joined where one ends with the very text the next one starts from, so both sides are always
//! versions that were committed. A file that another commit changed in between has a part for each side
//! of that change, which keeps the other commit's lines out without guessing.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Context as _;
use anyhow::Result;
use async_macos::command::Stdio;
use futures::AsyncWriteExt as _;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use crate::Oid;
use crate::commit::CommitDiffObject;
use crate::commit::FileChange;
use crate::commit::parse_git_diff_raw_entry;
use crate::repository::GitBinary;

/// The commits that a part of a file's diff sums up, when the diff leaves out others between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileVersions {
    /// Oldest first, never empty: the diff starts before the first and ends at the last.
    pub commits: Arc<[Oid]>,
    /// One of them is a merge: its lines and those of the branch it merged can't be told apart.
    pub has_merge: bool,
}

impl FileVersions {
    pub fn oldest(&self) -> Oid {
        self.commits[0]
    }

    pub fn newest(&self) -> Oid {
        self.commits[self.commits.len() - 1]
    }
}

struct CommitChange<'a> {
    commit: Oid,
    path: &'a str,
    old: Option<CommitDiffObject<'a>>,
    new: Option<CommitDiffObject<'a>>,
    is_merge: bool,
}

struct Part<'a> {
    old: Option<CommitDiffObject<'a>>,
    new: Option<CommitDiffObject<'a>>,
    commits: Vec<Oid>,
    has_merge: bool,
}

/// A merge is listed with the files that differ from every parent, against its first one.
const CHANGES_ARGS: &[&str] =
    &["diff-tree", "--stdin", "-r", "-z", "--root", "-c", "--no-renames", "--raw", "--no-abbrev"];

/// Leaves out the files that git merged by itself, although they differ from every parent.
const MERGE_ARGS: &[&str] = &[
    "diff-tree",
    "--stdin",
    "-r",
    "-z",
    "--cc",
    "--patch",
    "--unified=0",
    "--no-renames",
    "--no-ext-diff",
    "--no-textconv",
];

/// The raw output of `CHANGES_ARGS` for `picked`, newest first, and the files each merge changed itself.
pub(crate) async fn load_picked_changes(
    git: &GitBinary,
    picked: &[Oid],
) -> Result<(String, FxHashMap<Oid, FxHashSet<String>>)> {
    let changes = run_with_commits(git, CHANGES_ARGS, picked).await?;
    let mut merges: Vec<Oid> =
        parse_changes(&changes)?.iter().filter(|change| change.is_merge).map(|change| change.commit).collect();
    merges.dedup();
    let own_files = if merges.is_empty() {
        FxHashMap::default()
    } else {
        parse_merged_files(&run_with_commits(git, MERGE_ARGS, &merges).await?)
    };
    Ok((changes, own_files))
}

async fn run_with_commits(git: &GitBinary, args: &[&str], commits: &[Oid]) -> Result<String> {
    let mut process = git
        .build_command(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting git diff-tree process")?;
    let mut stdin = process.stdin.take().context("no stdin for git diff-tree")?;
    let input = commits.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n") + "\n";
    // Together: git prints while it reads, and either pipe can fill up.
    let write = async move {
        stdin.write_all(input.as_bytes()).await?;
        stdin.flush().await
    };
    let (written, output) = futures::join!(write, process.output());
    let output = output?;
    anyhow::ensure!(output.status.success(), "git diff-tree failed: {}", String::from_utf8_lossy(&output.stderr));
    written?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Each commit's hash, then its changes: `:` and the metadata, then the path, all ended by NUL.
fn parse_changes(output: &str) -> Result<Vec<CommitChange<'_>>> {
    let mut changes = Vec::new();
    let mut commit = None;
    let mut parts = output.split('\0').filter(|part| !part.is_empty());
    while let Some(part) = parts.next() {
        if !part.starts_with(':') {
            commit = Some(part.trim().parse::<Oid>()?);
            continue;
        }
        let commit = commit.context("a change before any commit")?;
        let path = parts.next().context("raw diff is missing the path")?;
        let is_merge = part.starts_with("::");
        let (old, new) = if is_merge {
            parse_merge_entry(part)?
        } else {
            let entry = parse_git_diff_raw_entry(part, path)?;
            (entry.old_object, entry.new_object)
        };
        changes.push(CommitChange { commit, path, old, new, is_merge });
    }
    Ok(changes)
}

type Objects<'a> = (Option<CommitDiffObject<'a>>, Option<CommitDiffObject<'a>>);

/// A `:` for each parent, the modes of the parents and the merge, their object IDs, and the status.
fn parse_merge_entry(metadata: &str) -> Result<Objects<'_>> {
    let fields = metadata.trim_start_matches(':');
    let parents = metadata.len() - fields.len();
    let fields: Vec<&str> = fields.split_ascii_whitespace().collect();
    let object = |ix: usize| -> Result<_> {
        let mode = fields.get(ix).context("merge diff is missing a mode")?;
        let oid = fields.get(parents + 1 + ix).context("merge diff is missing an object ID")?;
        Ok(CommitDiffObject::new(mode, oid))
    };
    Ok((object(0)?, object(parents)?))
}

/// The files with a part of their own in each merge's `--cc` patch.
fn parse_merged_files(output: &str) -> FxHashMap<Oid, FxHashSet<String>> {
    let mut files: FxHashMap<Oid, FxHashSet<String>> = FxHashMap::default();
    let mut commit = None;
    // The patch's own lines all start with a space, `+`, `-` or `@`.
    for line in output.split(['\0', '\n']) {
        if let Some(path) = line.strip_prefix("diff --cc ") {
            if let Some(commit) = commit {
                files.entry(commit).or_default().insert(path.to_string());
            }
        } else if let Ok(oid) = line.parse::<Oid>() {
            commit = Some(oid);
        }
    }
    files
}

/// The files that the picked commits changed, by path, each in as many parts as other commits' changes
/// divide it into, oldest first. `changes` lists the commits newest first.
pub(crate) fn join_picked_changes<'a>(
    changes: &'a str,
    own_files: &FxHashMap<Oid, FxHashSet<String>>,
) -> Result<Vec<FileChange<'a>>> {
    let mut files: BTreeMap<&str, Vec<Part>> = BTreeMap::new();
    for change in parse_changes(changes)?.into_iter().rev() {
        let CommitChange { commit, path, old, new, is_merge } = change;
        if is_merge && !own_files.get(&commit).is_some_and(|files| files.contains(path)) {
            continue;
        }
        let parts = files.entry(path).or_default();
        let oid = |object: Option<CommitDiffObject<'a>>| object.map(|object| object.oid);
        match parts.iter_mut().rev().find(|part| oid(part.new) == oid(old)) {
            Some(part) => {
                part.new = new;
                part.commits.push(commit);
                part.has_merge |= is_merge;
            }
            None => parts.push(Part { old, new, commits: vec![commit], has_merge: is_merge }),
        }
    }
    let changes = files.into_iter().flat_map(|(path, parts)| {
        // Undone within the part, e.g. a file added and deleted again: as in a diff of the whole range.
        parts.into_iter().filter(|part| part.old != part.new).map(move |part| FileChange {
            path,
            old_object: part.old,
            new_object: part.new,
            versions: Some(FileVersions { commits: part.commits.into(), has_merge: part.has_merge }),
        })
    });
    Ok(changes.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccccccccccccccccc";
    const D: &str = "dddddddddddddddddddddddddddddddddddddddd";
    const NONE: &str = "0000000000000000000000000000000000000000";

    fn oid(digit: char) -> Oid {
        digit.to_string().repeat(40).parse().unwrap()
    }

    fn change(old: &str, new: &str, path: &str) -> String {
        let mode = |oid| if oid == NONE { "000000" } else { "100644" };
        format!(":{} {} {old} {new} M\0{path}\0", mode(old), mode(new))
    }

    /// `path old new commits` of every part, the objects and commits by their first digit.
    fn describe(changes: &[FileChange]) -> Vec<String> {
        let object = |object: Option<CommitDiffObject>| object.map_or("-".to_string(), |it| it.oid[..1].to_string());
        changes
            .iter()
            .map(|change| {
                let versions = change.versions.as_ref().unwrap();
                let commits: String =
                    versions.commits.iter().map(|commit| commit.to_string()[..1].to_string()).collect();
                format!("{} {}{} {commits}", change.path, object(change.old_object), object(change.new_object))
            })
            .collect()
    }

    fn join(commits: &[(char, &[String])]) -> Vec<String> {
        let output: Vec<_> =
            commits.iter().map(|(commit, changes)| format!("{}\0{}", oid(*commit), changes.concat())).collect();
        describe(&join_picked_changes(&output.concat(), &FxHashMap::default()).unwrap())
    }

    #[test]
    fn changes_that_follow_each_other_are_one_part() {
        let parts = join(&[('2', &[change(B, C, "f"), change(A, B, "g")]), ('1', &[change(A, B, "f")])]);
        assert_eq!(parts, ["f AC 12", "g AB 2"].map(|part| part.to_lowercase()));
    }

    #[test]
    fn a_change_by_another_commit_in_between_divides_a_file() {
        assert_eq!(join(&[('2', &[change(C, D, "f")]), ('1', &[change(A, B, "f")])]), ["f ab 1", "f cd 2"]);
        // Each goes on from its own version, whatever the order of the rows.
        let parts = join(&[('3', &[change(B, D, "f")]), ('2', &[change(A, C, "f")]), ('1', &[change(A, B, "f")])]);
        assert_eq!(parts, ["f ad 13", "f ac 2"]);
    }

    #[test]
    fn files_that_end_as_they_were_are_left_out() {
        let added = change(NONE, A, "f");
        assert!(join(&[('2', &[change(A, NONE, "f")]), ('1', std::slice::from_ref(&added))]).is_empty());
        // Another commit changed it before it was deleted: both changes are left.
        assert_eq!(join(&[('2', &[change(B, NONE, "f")]), ('1', &[added])]), ["f -a 1", "f b- 2"]);
        // Only the mode differs: a change, as in a diff of the whole range.
        let mode_only = format!(":100644 100755 {A} {A} M\0f\0");
        assert_eq!(join(&[('1', &[mode_only])]), ["f aa 1"]);
    }

    #[test]
    fn a_merge_has_only_the_files_it_changed_itself() {
        let output = format!(
            "{}\0::100644 100644 100644 {A} {B} {C} MM\0own\0::100644 100644 100644 {A} {B} {D} MM\0clean\0",
            oid('1')
        );
        let own_files = FxHashMap::from_iter([(oid('1'), FxHashSet::from_iter(["own".to_string()]))]);
        let changes = join_picked_changes(&output, &own_files).unwrap();
        assert_eq!(describe(&changes), ["own ac 1"]);
        assert!(changes[0].versions.as_ref().unwrap().has_merge);
    }

    #[test]
    fn parse_merge_entry_compares_with_the_first_parent() {
        let entry = format!(":::100644 100644 100644 000000 {A} {B} {C} {NONE} DDD");
        let (old, new) = parse_merge_entry(&entry).unwrap();
        assert_eq!((old.unwrap().oid, new), (A, None));
        parse_merge_entry("::100644").unwrap_err();
    }

    #[test]
    fn parse_merged_files_reads_the_headers_of_a_patch() {
        let (one, two) = (oid('1'), oid('2'));
        let output = format!(
            "{one}\0diff --cc a b.txt\nindex 1,2..3\n--- a/a b.txt\n+++ b/a b.txt\n@@@ -1,1 -1,1 +1,2 @@@\n \
             ++diff --cc x\n{two}\0"
        );
        let files = parse_merged_files(&output);
        assert_eq!(files[&one], FxHashSet::from_iter(["a b.txt".to_string()]));
        assert!(!files.contains_key(&two));
    }

    #[test]
    fn parse_changes_needs_a_commit_and_a_path() {
        assert!(parse_changes(&change(A, B, "f")).is_err());
        assert!(parse_changes(&format!("{}\0:100644 100644 {A} {B} M", oid('1'))).is_err());
        assert!(parse_changes("").unwrap().is_empty());
    }

    #[test]
    fn file_versions_start_and_end() {
        let versions = FileVersions { commits: vec![oid('1'), oid('2')].into(), has_merge: false };
        assert_eq!((versions.oldest(), versions.newest()), (oid('1'), oid('2')));
    }
}
