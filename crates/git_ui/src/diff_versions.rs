//! The two versions of a file that a diff tab compares, for opening each from its line numbers.

use std::any::Any;
use std::sync::Arc;

use editor::Addon;
use editor::DiffSide;
use editor::DiffSides;
use git::Oid;
use git::picked_commits::FileVersions;
use git::repository::RepoPath;
use gpui::App;
use gpui::Entity;
use gpui::WeakEntity;
use language::BufferId;
use language::BufferSnapshot;
use project::ProjectPath;
use project::WorktreeId;
use project::git_store::CommitFile;
use project::git_store::Repository;
use project::git_store::diff_buffer_list::DiffBase;
use project::git_store::diff_buffer_list::DiffBufferList;
use rustc_hash::FxHashMap;

use crate::commit_details_panel::CommitRange;
use crate::commit_view::GitBlob;
use crate::diff_comparison::STAGED;
use crate::diff_comparison::short_revision;

/// `path` as it was at `revision`, which the tab's title starts with.
fn version(path: RepoPath, worktree_id: WorktreeId, revision: &str) -> DiffSide {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string());
    let label = if revision == STAGED { "as staged".to_string() } else { format!("at {revision}") };
    let display_name = format!("{revision} - {name}");
    let file = Arc::new(GitBlob { path, worktree_id, is_deleted: false, is_binary: false, display_name });
    DiffSide { file, version: Some(label.into()) }
}

/// What a commit's or a range's diff compares.
pub(crate) struct CommitVersions {
    pub(crate) repository: WeakEntity<Repository>,
    pub(crate) sha: String,
    pub(crate) range: Option<CommitRange>,
    /// The old and the new path of the file, when this shows a renamed one alone.
    pub(crate) renamed: Option<(RepoPath, RepoPath)>,
    /// What each file compares, when the range has gaps.
    pub(crate) parts: FxHashMap<BufferId, FilePart>,
}

/// Commits a file header's tooltip lists before "and N more".
const MAX_TOOLTIP_COMMITS: usize = 10;

/// One of the parts that other commits' changes divide a file into, in a diff of picked commits.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FilePart {
    pub(crate) versions: FileVersions,
    /// From 1.
    pub(crate) number: usize,
    pub(crate) count: usize,
}

impl FilePart {
    /// The part that `files[ix]` is, with the parts of a file next to each other.
    pub(crate) fn of(files: &[CommitFile], ix: usize) -> Option<Self> {
        let versions = files[ix].versions.clone()?;
        let is_same_file = |file: &&CommitFile| file.path == files[ix].path;
        let before = files[..ix].iter().rev().take_while(is_same_file).count();
        let after = files[ix + 1..].iter().take_while(is_same_file).count();
        Some(Self { versions, number: before + 1, count: before + 1 + after })
    }

    /// The commits, for the file's header.
    pub(crate) fn label(&self) -> String {
        let (oldest, newest) = (self.versions.oldest().display_short(), self.versions.newest().display_short());
        let commits = match self.versions.commits.len() {
            1 => newest,
            2 => format!("{oldest}, {newest}"),
            count => format!("{oldest} … {newest}, {count} commits"),
        };
        let merge = if self.versions.has_merge { ", with merged lines" } else { "" };
        match self.count {
            1 => format!("{commits}{merge}"),
            count => format!("Part {} of {count}: {commits}{merge}", self.number),
        }
    }

    pub(crate) fn explanation(&self) -> String {
        let commits: Vec<_> = self.versions.commits.iter().take(MAX_TOOLTIP_COMMITS).map(Oid::display_short).collect();
        let more = match self.versions.commits.len().saturating_sub(MAX_TOOLTIP_COMMITS) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        let mut lines = vec![format!("What the selected commits changed here: {}{more}", commits.join(", "))];
        if self.count > 1 {
            lines.push("Other commits changed the file between its parts. Those changes are left out.".to_string());
        }
        if self.versions.has_merge {
            lines.push("A merge is among them: what it brought in can't be told apart from its own lines.".to_string());
        }
        lines.join("\n")
    }
}

impl CommitVersions {
    /// The oldest commit whose changes are in the diff.
    pub(crate) fn oldest(&self) -> Option<Oid> {
        self.range.as_ref().map_or_else(|| self.sha.parse().ok(), |range| Some(range.older))
    }

    pub(crate) fn sides(&self, buffer: &BufferSnapshot, cx: &App) -> Option<DiffSides> {
        let file = buffer.file()?;
        let path = RepoPath::from_rel_path(file.path());
        let old_path = match &self.renamed {
            Some((old, new)) if *new == path => old.clone(),
            _ => path,
        };
        let repository = self.repository.upgrade()?;
        let part = self.parts.get(&buffer.buffer_id()).map(|part| &part.versions);
        let oldest = part.map_or_else(|| self.oldest(), |versions| Some(versions.oldest()));
        let parents =
            oldest.and_then(|oldest| repository.read(cx).loaded_commit_data(&oldest)).map(|data| &*data.parents);
        let (older, newer) = match part {
            Some(versions) => {
                (older_revision(&versions.oldest().to_string(), None, parents), versions.newest().display_short())
            }
            None => (older_revision(&self.sha, self.range.as_ref(), parents), short_revision(&self.sha).to_string()),
        };
        let older = older.map(|revision| version(old_path, file.worktree_id(cx), &revision));
        let newer = format!("at {newer}");
        Some(DiffSides { older, newer: DiffSide { file: file.clone(), version: Some(newer.into()) } })
    }
}

/// The commit whose files are on the left: the one before the commit, or before the range, whose
/// `parents` are `None` until they are read. The first commit has none.
fn older_revision(sha: &str, range: Option<&CommitRange>, parents: Option<&[Oid]>) -> Option<String> {
    let oldest = match range {
        Some(range) if range.is_compare => return Some(range.older.display_short()),
        Some(range) => range.older.display_short(),
        None => short_revision(sha).to_string(),
    };
    match parents {
        Some(parents) => parents.first().map(Oid::display_short),
        None => Some(format!("{oldest}^")),
    }
}

/// Opens both sides of a diff of local changes.
pub(crate) enum LocalVersions {
    List(Entity<DiffBufferList>),
    /// One file, the last commit against the disk.
    File(Entity<Repository>),
}

impl Addon for LocalVersions {
    fn to_any(&self) -> &dyn Any {
        self
    }

    fn diff_sides(&self, buffer: &BufferSnapshot, cx: &App) -> Option<DiffSides> {
        let (repository, base) = match self {
            Self::List(list) => (list.read(cx).repo()?, list.read(cx).diff_base()),
            Self::File(repository) => (repository, &DiffBase::Head),
        };
        let repository = repository.read(cx);
        let file = buffer.file()?;
        let worktree_id = file.worktree_id(cx);
        let path = repository.project_path_to_repo_path(&ProjectPath { worktree_id, path: file.path().clone() }, cx)?;
        let head = repository.head_commit.as_ref().map(|commit| commit.sha.as_ref());
        let older = local_base(base, head).map(|revision| version(path, worktree_id, revision));
        let newer = DiffSide { file: file.clone(), version: (*base == DiffBase::Staged).then(|| "as staged".into()) };
        Some(DiffSides { older, newer })
    }
}

/// `head` is the checked-out commit, if there is one.
fn local_base<'a>(base: &'a DiffBase, head: Option<&'a str>) -> Option<&'a str> {
    match base {
        DiffBase::Head | DiffBase::Staged => head.map(short_revision),
        DiffBase::Index => Some(STAGED),
        DiffBase::Merge { base_ref } => Some(short_revision(base_ref)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "266b2f2000000000000000000000000000000000";
    const OLDER: &str = "aef4775000000000000000000000000000000000";

    #[test]
    fn test_older_revision() {
        let older: Oid = OLDER.parse().unwrap();
        assert_eq!(older_revision(SHA, None, Some(&[older])).as_deref(), Some("aef4775"));
        assert_eq!(older_revision(SHA, None, None).as_deref(), Some("266b2f2^"));
        // The first commit.
        assert_eq!(older_revision(SHA, None, Some(&[])), None);

        let range = |is_compare| CommitRange { is_compare, ..CommitRange::unloaded(older) };
        assert_eq!(older_revision(SHA, Some(&range(false)), None).as_deref(), Some("aef4775^"));
        assert_eq!(older_revision(SHA, Some(&range(true)), Some(&[])).as_deref(), Some("aef4775"));
    }

    #[test]
    fn test_file_part() {
        let oid = |digit: char| digit.to_string().repeat(40).parse::<Oid>().unwrap();
        let file = |path: &str, commits: &str, has_merge| CommitFile {
            path: RepoPath::new(path).unwrap(),
            old_text: None,
            new_text: None,
            is_binary: false,
            versions: Some(FileVersions { commits: commits.chars().map(oid).collect(), has_merge }),
        };
        let mut files =
            vec![file("a", "1", false), file("b", "12", false), file("b", "456", true), file("c", "7", false)];
        let labels: Vec<_> = (0..4).map(|ix| FilePart::of(&files, ix).unwrap().label()).collect();
        assert_eq!(
            labels,
            [
                "1111111",
                "Part 1 of 2: 1111111, 2222222",
                "Part 2 of 2: 4444444 … 6666666, 3 commits, with merged lines",
                "7777777",
            ]
        );
        let explanation = |ix| FilePart::of(&files, ix).unwrap().explanation();
        assert_eq!(explanation(0), "What the selected commits changed here: 1111111");
        assert!(explanation(1).contains("left out") && !explanation(1).contains("merge"));
        assert!(explanation(2).contains("merge"));

        let many = [file("a", &"1".repeat(12), false)];
        assert!(FilePart::of(&many, 0).unwrap().explanation().ends_with("1111111 and 2 more"));

        files[0].versions = None;
        assert_eq!(FilePart::of(&files, 0), None);
    }

    #[test]
    fn test_local_base() {
        assert_eq!(local_base(&DiffBase::Head, Some(SHA)), Some("266b2f2"));
        assert_eq!(local_base(&DiffBase::Staged, None), None);
        assert_eq!(local_base(&DiffBase::Index, None), Some("Staged"));
        assert_eq!(local_base(&DiffBase::Merge { base_ref: "main".into() }, Some(SHA)), Some("main"));
    }

    #[test]
    fn test_version() {
        let side = |revision| version(RepoPath::new("src/index.tsx").unwrap(), WorktreeId::from_usize(1), revision);
        assert_eq!(side("aef4775").version.unwrap(), "at aef4775");
        assert_eq!(side(STAGED).version.unwrap(), "as staged");
        assert_eq!(side("aef4775").file.path().as_unix_str(), "src/index.tsx");
    }
}
