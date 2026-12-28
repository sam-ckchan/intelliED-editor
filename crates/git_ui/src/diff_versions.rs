//! The two versions of a file that a diff tab compares, for opening each from its line numbers.

use std::any::Any;
use std::sync::Arc;

use editor::Addon;
use editor::DiffSide;
use editor::DiffSides;
use git::Oid;
use git::repository::RepoPath;
use gpui::App;
use gpui::Entity;
use gpui::WeakEntity;
use language::BufferSnapshot;
use project::ProjectPath;
use project::WorktreeId;
use project::git_store::Repository;
use project::git_store::diff_buffer_list::DiffBase;
use project::git_store::diff_buffer_list::DiffBufferList;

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
        let parents =
            self.oldest().and_then(|oldest| repository.read(cx).loaded_commit_data(&oldest)).map(|data| &*data.parents);
        let older = older_revision(&self.sha, self.range.as_ref(), parents)
            .map(|revision| version(old_path, file.worktree_id(cx), &revision));
        let newer = format!("at {}", short_revision(&self.sha));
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
