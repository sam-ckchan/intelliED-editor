use std::borrow::Cow;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::env;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fmt;
use std::fmt::Formatter;
use std::fs;
use std::io::ErrorKind;
use std::ops::Deref;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::process::Output;
use std::str::FromStr;
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::anyhow;
use anyhow::bail;
use async_channel::Sender;
use async_macos::command::Command;
use async_macos::command::Stdio;
use async_macos::command::new_command;
use file_content::ByteContent;
use file_content::decode_byte_header;
use futures::AsyncWriteExt;
use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::BoxFuture;
use futures::io::AsyncBufRead;
use futures::io::AsyncBufReadExt;
use futures::io::AsyncReadExt;
use futures::io::BufReader;
use futures::io::BufWriter;
use gpui::AppContext as _;
use gpui::AsyncApp;
use gpui::BackgroundExecutor;
use gpui::SharedString;
use gpui::Task;
use rope::Rope;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use smallvec::SmallVec;
use text::LineEnding;
use thiserror::Error;
use util::ResultExt;
use util::paths;
use util::rel_path::RelPath;
use util::shell::ShellKind;

use crate::Oid;
use crate::SHA256_HEX_LENGTH;
use crate::SHORT_SHA_LENGTH;
use crate::authors::Author;
use crate::authors::CommitAuthors;
use crate::blame::Blame;
use crate::commit::CommitDiffObject;
use crate::commit::CommitDiffObjectKind;
use crate::commit::FileChange;
use crate::commit::parse_git_diff_raw;
use crate::picked_commits::FileVersions;
use crate::picked_commits::join_picked_changes;
use crate::picked_commits::load_picked_changes;
use crate::stash::GitStash;
use crate::status;
use crate::status::DiffTreeType;
use crate::status::FileStatus;
use crate::status::GitDiffStat;
use crate::status::GitStatus;
use crate::status::StatusCode;
use crate::status::TrackedStatus;
use crate::status::TreeDiff;
use crate::status::TreeDiffStatus;

/// Format string used in graph log to get initial data for the git graph
/// %H - Full commit hash
/// %P - Parent hashes
/// %D - Ref names
/// %x00 - Null byte separator, used to split up commit data
static GRAPH_COMMIT_FORMAT: &str = "--format=%H%x00%P%x00%D";

/// Used to get commits that match with a search
/// %H - Full commit hash
static SEARCH_COMMIT_FORMAT: &str = "--format=%H";
/// With `.mailmap` applied.
static AUTHOR_FORMAT: &str = "--format=%H%x00%aN%x00%aE";

/// Number of commits to load per chunk for the git graph.
pub const GRAPH_CHUNK_SIZE: usize = 1000;

/// Given the git common directory (from `commondir()`), derive the original
/// repository's working directory.
///
/// For a standard checkout, `common_dir` is `<work_dir>/.git`, so the parent
/// is the working directory. For a git worktree, `common_dir` is the **main**
/// repo's `.git` directory, so the parent is the original repo's working directory.
///
/// Returns `None` if `common_dir` doesn't end with `.git` (e.g. bare repos),
/// because there is no working-tree root to resolve to in that case.
pub fn original_repo_path_from_common_dir(common_dir: &Path) -> Option<PathBuf> {
    if common_dir.file_name() == Some(OsStr::new(".git")) { common_dir.parent().map(|p| p.to_path_buf()) } else { None }
}

fn linked_worktree_git_dir(worktree_path: &Path) -> Result<PathBuf> {
    let dot_git_path = worktree_path.join(".git");
    let git_file =
        fs::read_to_string(&dot_git_path).with_context(|| format!("failed to read {}", dot_git_path.display()))?;
    let git_dir = git_file.strip_prefix("gitdir:").context("worktree .git file missing gitdir pointer")?.trim();
    Ok(worktree_path.join(git_dir))
}

fn normalize_git_metadata_path(path: PathBuf) -> Result<PathBuf> {
    paths::normalize_lexically(&path).map_err(|_| anyhow!("git metadata path escapes its filesystem root: {path:?}"))
}

/// Commit data needed for the git graph visualization.
#[derive(Debug, Clone)]
pub struct CommitData {
    pub sha: Oid,
    /// Most commits have a single parent, so we use a SmallVec to avoid allocations.
    pub parents: SmallVec<[Oid; 1]>,
    pub author_name: SharedString,
    pub author_email: SharedString,
    pub commit_timestamp: i64,
    pub subject: SharedString,
    pub message: SharedString,
}

#[derive(Debug)]
pub struct InitialGraphCommitData {
    pub sha: Oid,
    pub parents: SmallVec<[Oid; 1]>,
    pub ref_names: Vec<SharedString>,
    /// In a log limited to some authors, what the commit is drawn above instead of its parents.
    pub links: Option<Box<[ParentLink]>>,
}

/// From a commit to one shown below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParentLink {
    pub parent: Oid,
    /// Whether that is a parent, with no hidden commits between them.
    pub is_direct: bool,
}

impl InitialGraphCommitData {
    pub fn links(&self) -> impl Iterator<Item = ParentLink> + '_ {
        let parents: &[Oid] = if self.links.is_some() { &[] } else { &self.parents };
        let parents = parents.iter().map(|parent| ParentLink { parent: *parent, is_direct: true });
        self.links.iter().flatten().copied().chain(parents)
    }

    pub fn tag_names(&self) -> Vec<&str> {
        self.ref_names
            .iter()
            .filter_map(|ref_name| {
                let tag_name = ref_name.strip_prefix("tag: ")?;

                if tag_name.is_empty() {
                    return None;
                }

                Some(tag_name)
            })
            .collect()
    }
}

struct CommitDataRequest {
    sha: Oid,
    response_tx: oneshot::Sender<Result<CommitData>>,
}

pub struct CommitDataReader {
    request_tx: async_channel::Sender<CommitDataRequest>,
    _task: Task<()>,
}

impl CommitDataReader {
    pub async fn read(&self, sha: Oid) -> Result<CommitData> {
        let (response_tx, response_rx) = oneshot::channel();
        self.request_tx
            .send(CommitDataRequest { sha, response_tx })
            .await
            .map_err(|_| anyhow!("commit data reader task closed"))?;
        response_rx.await.map_err(|_| anyhow!("commit data reader task dropped response"))?
    }
}

fn parse_cat_file_commit(sha: Oid, content: &str) -> Option<CommitData> {
    let mut parents = SmallVec::new();
    let mut author_name = SharedString::default();
    let mut author_email = SharedString::default();
    let mut commit_timestamp = 0i64;
    let mut in_headers = true;
    let mut subject = None;
    let mut message_lines = Vec::new();

    for line in content.lines() {
        if in_headers {
            if line.is_empty() {
                in_headers = false;
                continue;
            }

            if let Some(parent_sha) = line.strip_prefix("parent ") {
                if let Ok(oid) = Oid::from_str(parent_sha.trim()) {
                    parents.push(oid);
                }
            } else if let Some(author_line) = line.strip_prefix("author ")
                && let Some((name_email, _timestamp_tz)) = author_line.rsplit_once(' ')
                && let Some((name_email, timestamp_str)) = name_email.rsplit_once(' ')
            {
                if let Ok(ts) = timestamp_str.parse::<i64>() {
                    commit_timestamp = ts;
                }
                if let Some((name, email)) = name_email.rsplit_once(" <") {
                    author_name = SharedString::from(name.to_string());
                    author_email = SharedString::from(email.trim_end_matches('>').to_string());
                }
            }
        } else {
            if subject.is_none() {
                subject = Some(SharedString::from(line.to_string()));
            }
            message_lines.push(line);
        }
    }

    Some(CommitData {
        sha,
        parents,
        author_name,
        author_email,
        commit_timestamp,
        subject: subject.unwrap_or_default(),
        message: SharedString::from(message_lines.join("\n")),
    })
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Branch {
    pub is_head: bool,
    pub ref_name: SharedString,
    pub upstream: Option<Upstream>,
    pub most_recent_commit: Option<CommitSummary>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchesScanResult {
    pub branches: Vec<Branch>,
    pub error: Option<SharedString>,
}

impl From<Vec<Branch>> for BranchesScanResult {
    fn from(branches: Vec<Branch>) -> Self {
        Self { branches, error: None }
    }
}

impl Branch {
    pub fn name(&self) -> &str {
        self.ref_name
            .as_ref()
            .strip_prefix("refs/heads/")
            .or_else(|| self.ref_name.as_ref().strip_prefix("refs/remotes/"))
            .unwrap_or(self.ref_name.as_ref())
    }

    pub fn is_remote(&self) -> bool {
        self.ref_name.starts_with("refs/remotes/")
    }

    pub fn remote_name(&self) -> Option<&str> {
        self.ref_name.strip_prefix("refs/remotes/").and_then(|stripped| stripped.split("/").next())
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub ref_name: Option<SharedString>,
    // todo(git_worktree) This type should be a Oid
    pub sha: SharedString,
    pub is_main: bool,
    pub is_bare: bool,
}

/// Describes how a new worktree should choose or create its checked-out HEAD.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum CreateWorktreeTarget {
    /// Check out an existing local branch in the new worktree.
    ExistingBranch {
        /// The existing local branch to check out.
        branch_name: String,
    },
    /// Create a new local branch for the new worktree.
    NewBranch {
        /// The new local branch to create and check out.
        branch_name: String,
        /// The commit or ref to create the branch from. Uses `HEAD` when `None`.
        base_sha: Option<String>,
    },
    /// Check out a commit or ref in detached HEAD state.
    Detached {
        /// The commit or ref to check out. Uses `HEAD` when `None`.
        base_sha: Option<String>,
    },
}

impl CreateWorktreeTarget {
    pub fn branch_name(&self) -> Option<&str> {
        match self {
            Self::ExistingBranch { branch_name } | Self::NewBranch { branch_name, .. } => Some(branch_name),
            Self::Detached { .. } => None,
        }
    }
}

impl Worktree {
    /// Returns the branch name if the worktree is attached to a branch.
    pub fn branch_name(&self) -> Option<&str> {
        self.ref_name.as_ref().map(|ref_name| {
            ref_name.strip_prefix("refs/heads/").or_else(|| ref_name.strip_prefix("refs/remotes/")).unwrap_or(ref_name)
        })
    }

    /// Returns a display name for the worktree, suitable for use in the UI.
    ///
    /// If the worktree is attached to a branch, returns the branch name.
    /// Otherwise, returns the short SHA of the worktree's HEAD commit.
    pub fn display_name(&self) -> &str {
        self.branch_name().unwrap_or(&self.sha[..self.sha.len().min(SHORT_SHA_LENGTH)])
    }

    pub fn directory_name(&self, name_anchor_path: Option<&Path>) -> String {
        if self.is_main {
            return "main worktree".to_string();
        }

        let dir_name = self.path.file_name().and_then(|name| name.to_str()).unwrap_or(self.display_name());

        if let Some(name_anchor_path) = name_anchor_path {
            let name_anchor_dir = name_anchor_path.file_name().and_then(|name| name.to_str());
            if name_anchor_dir == Some(dir_name)
                && let Some(parent_name) =
                    self.path.parent().and_then(|parent| parent.file_name()).and_then(|name| name.to_str())
            {
                return parent_name.to_string();
            }
        }

        dir_name.to_string()
    }
}

pub fn parse_worktrees_from_str<T: AsRef<str>>(raw_worktrees: T, main_worktree_path: Option<&Path>) -> Vec<Worktree> {
    let mut worktrees = Vec::new();
    let normalized = raw_worktrees.as_ref().replace("\r\n", "\n");
    let entries = normalized.split("\n\n");
    for entry in entries {
        let mut path = None;
        let mut sha = None;
        let mut ref_name = None;

        let mut is_bare = false;

        for line in entry.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("worktree ") {
                path = Some(rest.to_string());
            } else if let Some(rest) = line.strip_prefix("HEAD ") {
                sha = Some(rest.to_string());
            } else if let Some(rest) = line.strip_prefix("branch ") {
                ref_name = Some(rest.to_string());
            } else if line == "bare" {
                is_bare = true;
            }
            // Ignore other lines: detached, locked, prunable, etc.
        }

        if let (Some(path), Some(sha)) = (path, sha) {
            let path = PathBuf::from(path);
            let is_main = main_worktree_path.is_some_and(|main_worktree_path| path == main_worktree_path);
            worktrees.push(Worktree { path, ref_name: ref_name.map(Into::into), sha: sha.into(), is_main, is_bare });
        }
    }

    worktrees
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Upstream {
    pub ref_name: SharedString,
    pub tracking: UpstreamTracking,
}

impl Upstream {
    pub fn is_remote(&self) -> bool {
        self.remote_name().is_some()
    }

    pub fn remote_name(&self) -> Option<&str> {
        self.ref_name.strip_prefix("refs/remotes/").and_then(|stripped| stripped.split("/").next())
    }

    pub fn branch_name(&self) -> Option<&str> {
        self.ref_name.strip_prefix("refs/remotes/").and_then(|stripped| stripped.split_once('/').map(|(_, name)| name))
    }
}

#[derive(Clone, Copy, Default)]
pub struct CommitOptions {
    pub amend: bool,
    pub signoff: bool,
    pub allow_empty: bool,
    pub no_verify: bool,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum UpstreamTracking {
    /// Remote ref not present in local repository.
    Gone,
    /// Remote ref present in local repository (fetched from remote).
    Tracked(UpstreamTrackingStatus),
}

impl From<UpstreamTrackingStatus> for UpstreamTracking {
    fn from(status: UpstreamTrackingStatus) -> Self {
        UpstreamTracking::Tracked(status)
    }
}

impl UpstreamTracking {
    pub const fn status(&self) -> Option<UpstreamTrackingStatus> {
        match self {
            UpstreamTracking::Gone => None,
            UpstreamTracking::Tracked(status) => Some(*status),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteCommandOutput {
    pub stdout: String,
    pub stderr: String,
}

impl RemoteCommandOutput {
    pub const fn is_empty(&self) -> bool {
        self.stdout.is_empty() && self.stderr.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct UpstreamTrackingStatus {
    pub ahead: u32,
    pub behind: u32,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct CommitSummary {
    pub sha: SharedString,
    pub subject: SharedString,
    /// This is a unix timestamp
    pub commit_timestamp: i64,
    pub author_name: SharedString,
    pub has_parent: bool,
}

#[derive(Clone, Debug, Default, Hash, PartialEq, Eq)]
pub struct CommitDetails {
    pub sha: SharedString,
    pub message: SharedString,
    pub commit_timestamp: i64,
    pub author_email: SharedString,
    pub author_name: SharedString,
}

#[derive(Debug)]
pub struct CommitDiff {
    pub files: Vec<CommitFile>,
    pub is_shallow_boundary: bool,
}

/// The combined diff of the commits between two picked in the history, or of only some of them.
#[derive(Debug)]
pub struct CommitRangeDiff {
    /// The commits the diff sums up, newest first: only the two picked for `is_compare`.
    pub commits: Vec<Oid>,
    /// The older commit is not an ancestor of the newer: the diff compares their trees.
    pub is_compare: bool,
    /// Commits between the two are left out: every file has its own `versions`, and one that such a
    /// commit changed in between is there more than once.
    pub has_gaps: bool,
    pub diff: CommitDiff,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileHistoryChangedFileSets {
    pub file_sets: Vec<Vec<RepoPath>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CommitFileStatus {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug)]
pub struct CommitFile {
    pub path: RepoPath,
    pub old_content: Option<Vec<u8>>,
    pub new_content: Option<Vec<u8>>,
    pub is_binary: bool,
    /// The commits summed up, in a diff with gaps: see `CommitRangeDiff::has_gaps`.
    pub versions: Option<FileVersions>,
}

impl CommitFile {
    pub const fn status(&self) -> CommitFileStatus {
        match (&self.old_content, &self.new_content) {
            (None, Some(_)) => CommitFileStatus::Added,
            (Some(_), None) => CommitFileStatus::Deleted,
            _ => CommitFileStatus::Modified,
        }
    }
}

impl CommitDetails {
    pub fn short_sha(&self) -> SharedString {
        self.sha[..SHORT_SHA_LENGTH].to_string().into()
    }
}

pub fn is_binary_content(content: &[u8]) -> bool {
    let check_len = content.len().min(8000);
    content[..check_len].contains(&0)
}

struct LoadedCommitObject {
    content: Vec<u8>,
    is_binary: bool,
}

async fn read_commit_blob<R: AsyncBufRead + Unpin>(
    stdout: &mut R,
    info_line: &mut String,
    newline: &mut [u8; 1],
) -> Result<LoadedCommitObject> {
    info_line.clear();
    stdout.read_line(info_line).await?;

    let len = info_line
        .trim_end()
        .parse()
        .with_context(|| format!("invalid object size output from cat-file {info_line}"))?;

    let mut bytes = vec![0; len];
    stdout.read_exact(&mut bytes).await?;
    stdout.read_exact(newline).await?;

    let is_binary = is_binary_content(&bytes) || decode_byte_header(&bytes).1 == ByteContent::Binary;
    Ok(LoadedCommitObject { content: bytes, is_binary })
}

async fn load_commit_object<R: AsyncBufRead + Unpin>(
    object: Option<CommitDiffObject<'_>>,
    stdout: &mut R,
    info_line: &mut String,
    newline: &mut [u8; 1],
) -> Result<Option<LoadedCommitObject>> {
    match object {
        Some(object) if object.kind == CommitDiffObjectKind::Gitlink => Ok(Some(LoadedCommitObject {
            content: format!("Subproject commit {}\n", object.oid).into_bytes(),
            is_binary: false,
        })),
        Some(_) => Ok(Some(read_commit_blob(stdout, info_line, newline).await?)),
        None => Ok(None),
    }
}

/// Reads both sides of every change in `raw_diff` (`--raw --no-abbrev -z`).
async fn load_changed_files(git: &GitBinary, raw_diff: &str) -> Result<Vec<CommitFile>> {
    let changes = parse_git_diff_raw(raw_diff).map(|change| change.map(FileChange::from)).collect::<Result<_>>()?;
    load_changed_objects(git, changes).await
}

/// Reads both sides of every change through one `cat-file`.
async fn load_changed_objects(git: &GitBinary, changes: Vec<FileChange<'_>>) -> Result<Vec<CommitFile>> {
    let mut cat_file_process = git
        .build_command(&["cat-file", "--batch=%(objectsize)"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting git cat-file process")?;

    let mut files = Vec::<CommitFile>::new();
    let stdin = cat_file_process.stdin.take().context("git cat-file process has no stdin")?;
    let stdout = cat_file_process.stdout.take().context("git cat-file process has no stdout")?;
    let mut stdin = BufWriter::with_capacity(512, stdin);
    let mut stdout = BufReader::new(stdout);
    let mut info_line = String::new();
    let mut newline = *b"\0";
    for change in changes {
        let path = change.path;
        // git-show outputs `/`-delimited paths even on Windows.
        let Some(rel_path) = RelPath::from_unix_str(path).log_err() else {
            continue;
        };

        let objects = [change.new_object, change.old_object];
        let mut has_blobs = false;
        for object in objects.iter().flatten() {
            if object.kind == CommitDiffObjectKind::Blob {
                stdin.write_all(object.oid.as_bytes()).await?;
                stdin.write_all(b"\n").await?;
                has_blobs = true;
            }
        }
        if has_blobs {
            stdin.flush().await?;
        }

        let [new_object, old_object] = objects;
        let new_object = load_commit_object(new_object, &mut stdout, &mut info_line, &mut newline).await?;
        let old_object = load_commit_object(old_object, &mut stdout, &mut info_line, &mut newline).await?;
        let is_binary = new_object.as_ref().is_some_and(|object| object.is_binary)
            || old_object.as_ref().is_some_and(|object| object.is_binary);
        let new_content = new_object.map(|object| object.content);
        let old_content = old_object.map(|object| object.content);

        files.push(CommitFile {
            path: RepoPath(Arc::from(rel_path)),
            old_content,
            new_content,
            is_binary,
            versions: change.versions,
        })
    }

    Ok(files)
}

/// The tree diff a range shows, in the format `load_changed_files` reads.
const fn commit_range_diff_args<'a>(base: &'a str, newer: &'a str) -> [&'a str; 8] {
    ["diff-tree", "-r", "-z", "--no-renames", "--raw", "--no-abbrev", base, newer]
}

/// `picked`, newest first, limits the diff to those commits: `older` and `newer` are its ends. Empty for
/// all of them.
async fn load_range_diff(git: &GitBinary, older: &str, newer: &str, picked: &[Oid]) -> Result<CommitRangeDiff> {
    let ancestry = git
        .build_command(&["merge-base", "--is-ancestor", older, newer])
        .output()
        .await
        .context("starting git merge-base process")?;
    // Exit code 1 is "not an ancestor"; anything else is a failure.
    let is_compare = match ancestry.status.code() {
        Some(0) => false,
        Some(1) => true,
        _ => anyhow::bail!("git merge-base failed: {}", String::from_utf8_lossy(&ancestry.stderr)),
    };
    let (base, commits) = if is_compare {
        (older.to_owned(), [newer, older].into_iter().filter_map(|sha| sha.parse().ok()).collect())
    } else {
        // A root commit has no parent: its range starts from the empty tree.
        let (base, rev_list_range) = match git.run(&["rev-parse", "--verify", "--quiet", &format!("{older}^")]).await {
            Ok(parent) => (parent.clone(), format!("{parent}..{newer}")),
            Err(_) => (git.run(&["hash-object", "-t", "tree", "/dev/null"]).await?, newer.to_owned()),
        };
        (base, parse_rev_list(&git.run(&["rev-list", &rev_list_range]).await?))
    };
    if leaves_out_commits(&commits, picked) || (is_compare && !picked.is_empty()) {
        let (changes, own_files) = load_picked_changes(git, picked).await?;
        let files = load_changed_objects(git, join_picked_changes(&changes, &own_files)?).await?;
        let diff = CommitDiff { files, is_shallow_boundary: false };
        return Ok(CommitRangeDiff { commits: picked.to_vec(), is_compare: false, has_gaps: true, diff });
    }
    let diff_output = git
        .build_command(&commit_range_diff_args(&base, newer))
        .stdin(Stdio::null())
        .output()
        .await
        .context("starting git diff-tree process")?;
    anyhow::ensure!(
        diff_output.status.success(),
        "git diff-tree failed: {}",
        String::from_utf8_lossy(&diff_output.stderr)
    );
    let files = load_changed_files(git, &String::from_utf8_lossy(&diff_output.stdout)).await?;
    let diff = CommitDiff { files, is_shallow_boundary: false };
    Ok(CommitRangeDiff { commits, is_compare, has_gaps: false, diff })
}

/// Whether `picked` isn't all of a range's `commits`; empty stands for all.
fn leaves_out_commits(commits: &[Oid], picked: &[Oid]) -> bool {
    let picked: HashSet<_> = picked.iter().collect();
    !picked.is_empty() && (picked.len() != commits.len() || commits.iter().any(|commit| !picked.contains(commit)))
}

/// Names `commit` after a local or remote branch, never a tag or a remote's `HEAD` alias.
const fn nearest_branch_args(commit: &str) -> [&str; 7] {
    [
        "name-rev",
        "--name-only",
        "--no-undefined",
        "--refs=refs/heads/*",
        "--refs=refs/remotes/*",
        "--exclude=refs/remotes/*/HEAD",
        commit,
    ]
}

/// `gpui/main~3` from name-rev's `remotes/gpui/main~3`; `None` for no name.
fn parse_name_rev(output: &str) -> Option<String> {
    let name = output.trim();
    let name = name.strip_prefix("remotes/").unwrap_or(name);
    (!name.is_empty() && name != "undefined").then(|| name.to_string())
}

async fn load_nearest_branch(git: &GitBinary, commit: &str) -> Result<Option<String>> {
    let output = git
        .build_command(&nearest_branch_args(commit))
        .stdin(Stdio::null())
        .output()
        .await
        .context("starting git name-rev process")?;
    // A commit on no branch is a failure to git, not to the caller.
    Ok(output.status.success().then(|| parse_name_rev(&String::from_utf8_lossy(&output.stdout))).flatten())
}

/// `main`, then `origin/main`, from `for-each-ref`'s full names; `origin/HEAD` is no branch of its own.
fn parse_branch_names(output: &str) -> Vec<String> {
    let (local, remote): (Vec<_>, Vec<_>) = output.lines().partition(|name| name.starts_with("refs/heads/"));
    let local = local.into_iter().filter_map(|name| name.strip_prefix("refs/heads/"));
    let remote = remote
        .into_iter()
        .filter_map(|name| name.strip_prefix("refs/remotes/"))
        .filter(|name| !name.ends_with("/HEAD"));
    local.chain(remote).map(String::from).collect()
}

async fn load_branches_containing(git: &GitBinary, commit: &str) -> Result<Vec<String>> {
    let output = git
        .build_command(&["for-each-ref", "--format=%(refname)", "--contains", commit, "refs/heads", "refs/remotes"])
        .stdin(Stdio::null())
        // Without a commit graph this can take a while: stop when another commit is selected.
        .kill_on_drop(true)
        .output()
        .await
        .context("starting git for-each-ref process")?;
    anyhow::ensure!(output.status.success(), "git for-each-ref failed: {}", String::from_utf8_lossy(&output.stderr));
    Ok(parse_branch_names(&String::from_utf8_lossy(&output.stdout)))
}

/// The commits `git rev-list` printed, in its order; lines that are no SHA are skipped.
fn parse_rev_list(output: &str) -> Vec<Oid> {
    output.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

/// A branch before a pull, to tell afterwards what the pull brought in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BranchBeforePull {
    pub head: Oid,
    /// Unix time the branch last took in its upstream, or was created here.
    pub updated_at: Option<i64>,
}

/// The time of the newest pull, fetch or merge of `upstream` in a branch's reflog, newest entry first,
/// or else of its oldest entry. Lines are `branch@{<unix time>}`, NUL, subject.
fn parse_last_update(reflog: &str, upstream: &str) -> Option<i64> {
    let merge = format!("merge {upstream}:");
    let entries = || {
        reflog.lines().filter_map(|line| {
            let (selector, subject) = line.split_once('\0')?;
            let time = selector.rsplit_once("@{")?.1.strip_suffix('}')?;
            Some((time.parse::<i64>().ok()?, subject))
        })
    };
    let is_update =
        |subject: &str| subject.starts_with("pull") || subject.starts_with("fetch") || subject.starts_with(&merge);
    entries().find(|(_, subject)| is_update(subject)).or_else(|| entries().next_back()).map(|(time, _)| time)
}

async fn load_branch_before_pull(git: &GitBinary, branch: &str, upstream: &str) -> Result<BranchBeforePull> {
    let branch = format!("refs/heads/{branch}");
    let head = git.run(&["rev-parse", "--verify", &branch]).await?.parse()?;
    // A repository can have reflogs turned off.
    let reflog = git.run(&["reflog", "show", "--date=unix", "--format=%gd%x00%gs", &branch, "--"]).await;
    Ok(BranchBeforePull { head, updated_at: reflog.ok().and_then(|reflog| parse_last_update(&reflog, upstream)) })
}

/// Fetches the upstream of a branch that isn't checked out and fast-forwards the branch to it.
/// Commits of its own are no obstacle while the upstream has nothing new.
async fn update_branch(
    git: GitBinary,
    env: Arc<FxHashMap<String, String>>,
    branch: &str,
    remote: &str,
    upstream: &str,
) -> Result<RemoteCommandOutput> {
    let local_ref = format!("refs/heads/{branch}");
    let on_remote = git.run(&["config", "--get", &format!("branch.{branch}.merge")]).await;
    let on_remote = on_remote.map_or_else(|_| local_ref.clone(), |merge| merge.trim().to_string());
    let fetch = |from: &str, refspec: &str| {
        let mut command = git.build_command(&["fetch", from, refspec]);
        command.disclaim().envs(env.iter()).stdout(Stdio::piped()).stderr(Stdio::piped());
        run_git_command(git.clone(), env.clone(), command)
    };
    let output = fetch(remote, &on_remote).await?;

    let is_ancestor =
        async |older: &str, newer: &str| git.run(&["merge-base", "--is-ancestor", older, newer]).await.is_ok();
    if is_ancestor(upstream, &local_ref).await {
        return Ok(output);
    }
    anyhow::ensure!(
        is_ancestor(&local_ref, upstream).await,
        "'{branch}' has commits that are not in {upstream}. Check it out to update it."
    );
    // Unlike `update-ref`, this leaves a branch checked out in another worktree alone.
    fetch(".", &format!("{upstream}:{local_ref}")).await
}

/// The commits `newer` has and `older` doesn't, `newer` itself first.
async fn load_commits_between(git: &GitBinary, older: Oid, newer: &str) -> Result<Vec<Oid>> {
    let range = format!("{older}..{newer}");
    Ok(parse_rev_list(&git.run(&["rev-list", &range, "--"]).await?))
}

async fn read_shallow_file(shallow_file_path: &Path) -> Result<Option<String>> {
    match async_macos::fs::read_to_string(shallow_file_path).await {
        Ok(contents) => Ok(Some(contents)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("reading shallow file"),
    }
}

async fn is_shallow_boundary_commit(git: &GitBinary, shallow_file_path: &Path, commit: &str) -> Result<bool> {
    let Some(shallow_contents) = read_shallow_file(shallow_file_path).await? else {
        return Ok(false);
    };

    let oid = git
        .run(&["rev-parse", "--verify", &format!("{commit}^{{commit}}")])
        .await
        .context("resolving commit for shallow boundary check")?;
    Ok(shallow_contents.lines().any(|line| line.trim() == oid.trim()))
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct Remote {
    pub name: SharedString,
}

/// How to leave a rebase that stopped on conflicts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebaseAction {
    Continue,
    Abort,
}

impl RebaseAction {
    pub const fn flag(self) -> &'static str {
        match self {
            RebaseAction::Continue => "--continue",
            RebaseAction::Abort => "--abort",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            RebaseAction::Continue => "rebase continue",
            RebaseAction::Abort => "rebase abort",
        }
    }
}

pub enum ResetMode {
    /// Reset the branch pointer, leave index and worktree unchanged (this will make it look like things that were
    /// committed are now staged).
    Soft,
    /// Reset the branch pointer and index, leave worktree unchanged (this makes it look as though things that were
    /// committed are now unstaged).
    Mixed,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub enum FetchOptions {
    All,
    Unshallow,
    Remote(Remote),
}

impl FetchOptions {
    pub fn name(&self) -> SharedString {
        match self {
            Self::All => "Fetch all remotes".into(),
            Self::Unshallow => "Fetch missing history".into(),
            Self::Remote(remote) => remote.name.clone(),
        }
    }
}

impl fmt::Display for FetchOptions {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            FetchOptions::All => write!(f, "--all"),
            FetchOptions::Unshallow => write!(f, "--unshallow"),
            FetchOptions::Remote(remote) => write!(f, "{}", remote.name),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Copy)]
pub enum LogOrder {
    #[default]
    DateOrder,
    TopoOrder,
    AuthorDateOrder,
    ReverseChronological,
}

impl LogOrder {
    pub const fn as_arg(&self) -> &'static str {
        match self {
            LogOrder::DateOrder => "--date-order",
            LogOrder::TopoOrder => "--topo-order",
            LogOrder::AuthorDateOrder => "--author-date-order",
            LogOrder::ReverseChronological => "--reverse",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogSource {
    #[default]
    All,
    Branch(SharedString),
    Sha(Oid),
    /// The commits `newer` has and `older` doesn't.
    Range {
        older: Oid,
        newer: Oid,
    },
    Path(RepoPath),
    /// Only the commits that some people wrote. Git gives the whole `source`.
    ByAuthors {
        source: Arc<LogSource>,
        authors: Vec<Author>,
    },
}

impl LogSource {
    /// The source without a limit to some authors.
    pub fn of_all_authors(&self) -> &LogSource {
        if let LogSource::ByAuthors { source, .. } = self { source.of_all_authors() } else { self }
    }

    fn get_args(&self) -> Vec<Cow<'_, str>> {
        let mut args = match self {
            LogSource::ByAuthors { source, .. } => return source.get_args(),
            LogSource::All => vec![
                Cow::Borrowed("--ignore-missing"), // needed in case of unborn HEAD
                Cow::Borrowed("--branches"),
                Cow::Borrowed("--remotes"),
                Cow::Borrowed("--tags"),
                Cow::Borrowed("HEAD"),
            ],
            LogSource::Branch(branch) => vec![Cow::Borrowed(branch.as_str())],
            LogSource::Sha(oid) => vec![Cow::Owned(oid.to_string())],
            LogSource::Range { older, newer } => vec![Cow::Owned(format!("{older}..{newer}"))],
            LogSource::Path(path) => {
                vec![Cow::Borrowed("--follow"), Cow::Borrowed("--"), Cow::Borrowed(path.as_unix_str())]
            }
        };
        // Without a terminator git cannot tell a branch named `docs/rewrite` from a
        // `docs/rewrite` directory in the working tree, and refuses the argument as
        // ambiguous. `Path` states its own separator before the path it passes.
        if !matches!(self, LogSource::Path(_)) {
            args.push(Cow::Borrowed("--"));
        }
        args
    }
}

pub struct SearchCommitArgs {
    pub query: SharedString,
    pub case_sensitive: bool,
}

pub fn commit_hash_search_query(query: &str) -> Option<&str> {
    let query = query.trim();
    (SHORT_SHA_LENGTH..=SHA256_HEX_LENGTH)
        .contains(&query.len())
        .then_some(query)
        .filter(|query| query.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// One argument, so git never reads a query like `-q` or `--` as an option of `log`.
fn commit_grep_arg(query: &str) -> String {
    format!("--grep={query}")
}

pub const fn delete_branch_flag(is_remote_tracking_ref: bool, force: bool) -> &'static str {
    match (is_remote_tracking_ref, force) {
        (true, true) => "-Dr",
        (true, false) => "-dr",
        (false, true) => "-D",
        (false, false) => "-d",
    }
}

pub trait GitRepository: Send + Sync {
    /// Returns the contents of an entry in the repository's index, or None if there is no entry for the given path.
    ///
    /// Also returns `None` for symlinks.
    fn load_index_text(&self, path: RepoPath) -> BoxFuture<'_, Option<Vec<u8>>> {
        let future = self.load_revisions(vec![format!(":{}", path.as_unix_str())]);
        async move { future.await.ok()?.pop()? }.boxed()
    }

    /// Returns the contents of an entry in the repository's HEAD, or None if HEAD does not exist or has no entry for the given path.
    ///
    /// Also returns `None` for symlinks.
    fn load_committed_text(&self, path: RepoPath) -> BoxFuture<'_, Option<Vec<u8>>> {
        let future = self.load_revisions(vec![format!("HEAD:{}", path.as_unix_str())]);
        async move { future.await.ok()?.pop()? }.boxed()
    }
    fn load_blob_content(&self, oid: Oid) -> BoxFuture<'_, Result<Vec<u8>>>;

    fn set_index_text(
        &self,
        path: RepoPath,
        content: Option<Vec<u8>>,
        env: Arc<FxHashMap<String, String>>,
        is_executable: bool,
    ) -> BoxFuture<'_, anyhow::Result<()>>;

    /// Returns the URL of the remote with the given name.
    fn remote_url(&self, name: &str) -> BoxFuture<'_, Option<String>> {
        let name = name.to_string();
        let fut = self.remote_urls();
        async move { fut.await.remove(&name) }.boxed()
    }

    /// Returns the URL of all remotes.
    fn remote_urls(&self) -> BoxFuture<'_, FxHashMap<String, String>>;

    /// Resolve a list of refs to SHAs.
    fn revparse_batch(&self, revs: Vec<String>) -> BoxFuture<'_, Result<Vec<Option<String>>>>;

    fn load_revisions(&self, revisions: Vec<String>) -> BoxFuture<'_, Result<Vec<Option<Vec<u8>>>>>;

    fn head_sha(&self) -> BoxFuture<'_, Option<String>> {
        async move { self.revparse_batch(vec!["HEAD".into()]).await.unwrap_or_default().into_iter().next().flatten() }
            .boxed()
    }

    fn merge_message(&self) -> BoxFuture<'_, Option<String>>;

    fn status(&self, path_prefixes: &[RepoPath]) -> Task<Result<GitStatus>>;
    fn diff_tree(&self, request: DiffTreeType) -> BoxFuture<'_, Result<TreeDiff>>;

    fn stash_entries(&self) -> BoxFuture<'static, Result<GitStash>>;

    fn check_access(&self) -> BoxFuture<'_, Result<()>> {
        async move { Ok(()) }.boxed()
    }

    fn branches(&self) -> BoxFuture<'_, Result<BranchesScanResult>>;

    fn change_branch(&self, name: String) -> BoxFuture<'_, Result<()>>;
    fn create_branch(&self, name: String, base_branch: Option<String>) -> BoxFuture<'_, Result<()>>;
    fn rename_branch(&self, branch: String, new_name: String) -> BoxFuture<'_, Result<()>>;

    fn delete_branch(&self, is_remote: bool, name: String, force: bool) -> BoxFuture<'_, Result<()>>;

    fn worktrees(&self) -> BoxFuture<'_, Result<Vec<Worktree>>>;

    /// Returns the creation time of a linked worktree's git metadata
    /// directory (`.git/worktrees/<name>/`), resolved via the worktree's
    /// `.git` file.
    ///
    /// The metadata directory is created by `git worktree add` and removed
    /// by `git worktree remove`, so its creation time identifies a
    /// particular incarnation of the worktree: if the worktree is removed
    /// and recreated at the same path, the creation time changes.
    ///
    /// Returns `Ok(None)` when the worktree directory does not exist at
    /// all, and an error when the directory exists but the time cannot be
    /// determined (e.g. on filesystems without birthtime support); callers
    /// should fail safe in the error case.
    fn worktree_created_at(&self, worktree_path: PathBuf) -> BoxFuture<'_, Result<Option<SystemTime>>>;

    fn create_worktree(&self, target: CreateWorktreeTarget, path: PathBuf) -> BoxFuture<'_, Result<()>>;

    fn checkout_branch_in_worktree(
        &self,
        branch_name: String,
        worktree_path: PathBuf,
        create: bool,
    ) -> BoxFuture<'_, Result<()>>;

    fn remove_worktree(&self, path: PathBuf, force: bool) -> BoxFuture<'_, Result<()>>;

    fn rename_worktree(&self, old_path: PathBuf, new_path: PathBuf) -> BoxFuture<'_, Result<()>>;

    fn reset(&self, commit: String, mode: ResetMode, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>>;

    fn checkout_files(
        &self,
        commit: String,
        paths: Vec<RepoPath>,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<()>>;

    fn show(&self, commit: String) -> BoxFuture<'_, Result<CommitDetails>>;

    fn load_commit(
        &self,
        commit: String,
        ignore_shallow_boundary: bool,
        cx: AsyncApp,
    ) -> BoxFuture<'_, Result<CommitDiff>>;

    /// The branch `commit` is closest to, as `branch~N` (`git name-rev`); `None` when on no branch.
    fn nearest_branch(&self, commit: String) -> BoxFuture<'_, Result<Option<String>>>;

    /// The local and remote branches `commit` is on, local ones first.
    fn branches_containing(&self, commit: String) -> BoxFuture<'_, Result<Vec<String>>>;

    /// `branch` as it is before a pull from `upstream` (`origin/main`).
    fn branch_before_pull(&self, branch: String, upstream: String) -> BoxFuture<'_, Result<BranchBeforePull>>;

    /// The commits `newer` has and `older` doesn't, `newer` itself first.
    fn commits_between(&self, older: Oid, newer: String) -> BoxFuture<'_, Result<Vec<Oid>>>;

    /// The changes from before `older` up to `newer`, or between the two when
    /// `older` is not an ancestor of `newer`. Only those of `picked`, newest first, unless it is empty.
    fn load_commit_range(
        &self,
        older: String,
        newer: String,
        picked: Arc<[Oid]>,
        cx: AsyncApp,
    ) -> BoxFuture<'_, Result<CommitRangeDiff>>;
    fn blame(&self, path: RepoPath, content: Rope, line_ending: LineEnding) -> BoxFuture<'_, Result<Blame>>;

    fn blame_at_revision(&self, path: RepoPath, revision: Oid) -> BoxFuture<'_, Result<Blame>>;

    /// Returns the absolute path to the repository. For worktrees, this will be the path to the
    /// worktree's gitdir within the main repository (typically `.git/worktrees/<name>`).
    fn path(&self) -> PathBuf;

    fn main_repository_path(&self) -> PathBuf;

    /// Updates the index to match the worktree at the given paths.
    ///
    /// If any of the paths have been deleted from the worktree, they will be removed from the index if found there.
    fn stage_paths(&self, paths: Vec<RepoPath>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>>;
    /// Updates the index to match HEAD at the given paths.
    ///
    /// If any of the paths were previously staged but do not exist in HEAD, they will be removed from the index.
    fn unstage_paths(&self, paths: Vec<RepoPath>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>>;

    fn commit(
        &self,
        message: SharedString,
        name_and_email: Option<(SharedString, SharedString)>,
        options: CommitOptions,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<()>>;

    fn stash_paths(
        &self,
        paths: Vec<RepoPath>,
        message: Option<String>,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<()>>;

    fn stash_staged(&self, message: Option<String>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>>;

    /// A binary-safe patch of `tracked` paths' changes against HEAD (staged and
    /// unstaged together) followed by `untracked` files as new files.
    fn create_patch(
        &self,
        tracked: Vec<RepoPath>,
        untracked: Vec<RepoPath>,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<String>>;

    /// Applies the patch file at `patch` to the working tree (not the index), or
    /// reverts it with `reverse`. All or nothing: a hunk that doesn't apply changes nothing.
    fn apply_patch(
        &self,
        patch: PathBuf,
        reverse: bool,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<()>>;

    fn stash_pop(&self, index: Option<usize>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>>;

    /// Runs `git <args>` in the working tree, with `extra_env` on top of `env`,
    /// and returns its stdout. Fails with git's output when it exits non-zero.
    /// For one-shot porcelain commands (cherry-pick, revert, rebase, ...).
    fn run_command(
        &self,
        args: Vec<String>,
        extra_env: Vec<(String, String)>,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<String>>;

    fn stash_apply(&self, index: Option<usize>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>>;

    fn stash_drop(&self, index: Option<usize>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>>;

    fn push(
        &self,
        branch_name: String,
        remote_branch_name: String,
        upstream_name: String,
        options: Option<PushOptions>,
        env: Arc<FxHashMap<String, String>>,
        // This method takes an AsyncApp to ensure it's invoked on the main thread,
        // otherwise git-credentials-manager won't work.
        cx: AsyncApp,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>>;

    fn pull(
        &self,
        branch_name: Option<String>,
        upstream_name: String,
        env: Arc<FxHashMap<String, String>>,
        // This method takes an AsyncApp to ensure it's invoked on the main thread,
        // otherwise git-credentials-manager won't work.
        cx: AsyncApp,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>>;

    /// Fast-forwards a branch that isn't checked out to its upstream (`origin/main`), fetched first.
    fn update_branch(
        &self,
        branch: String,
        remote: String,
        upstream: String,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>>;

    fn rebase(
        &self,
        action: RebaseAction,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>>;

    fn fetch(
        &self,
        fetch_options: FetchOptions,
        env: Arc<FxHashMap<String, String>>,
        // This method takes an AsyncApp to ensure it's invoked on the main thread,
        // otherwise git-credentials-manager won't work.
        cx: AsyncApp,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>>;

    fn get_push_remote(&self, branch: String) -> BoxFuture<'_, Result<Option<Remote>>>;

    fn get_branch_remote(&self, branch: String) -> BoxFuture<'_, Result<Option<Remote>>>;

    fn get_all_remotes(&self) -> BoxFuture<'_, Result<Vec<Remote>>>;

    fn remove_remote(&self, name: String) -> BoxFuture<'_, Result<()>>;

    fn create_remote(&self, name: String, url: String) -> BoxFuture<'_, Result<()>>;

    /// returns a list of remote branches that contain HEAD
    fn check_for_pushed_commit(&self) -> BoxFuture<'_, Result<Vec<SharedString>>>;

    /// Run git diff
    fn diff(&self, diff: DiffType) -> BoxFuture<'_, Result<String>>;

    fn diff_stat(&self, diff: DiffStatType, path_prefixes: &[RepoPath]) -> BoxFuture<'static, Result<GitDiffStat>>;

    fn load_commit_template(&self) -> BoxFuture<'_, Result<Option<GitCommitTemplate>>>;

    fn default_branch(&self, include_remote_name: bool) -> BoxFuture<'_, Result<Option<SharedString>>>;

    /// Runs `git rev-list --parents` to get the commit graph structure.
    /// Returns commit SHAs and their parent SHAs for building the graph visualization.
    fn initial_graph_data(
        &self,
        log_source: LogSource,
        log_order: LogOrder,
        request_tx: Sender<Vec<Arc<InitialGraphCommitData>>>,
    ) -> BoxFuture<'_, Result<()>>;

    fn search_commits(
        &self,
        log_source: LogSource,
        search_args: SearchCommitArgs,
        request_tx: Sender<Oid>,
    ) -> BoxFuture<'_, Result<()>>;

    /// The authors of all commits that the log of the repository shows.
    fn commit_authors(&self) -> BoxFuture<'_, Result<CommitAuthors>>;

    fn file_history_changed_files(
        &self,
        paths: Vec<RepoPath>,
        commit_limit: usize,
    ) -> BoxFuture<'_, Result<Vec<FileHistoryChangedFileSets>>>;

    fn commit_data_reader(&self) -> Result<CommitDataReader>;

    fn create_ref(&self, ref_name: String, commit: String) -> BoxFuture<'_, Result<()>>;
    fn update_ref(&self, ref_name: String, commit: String) -> BoxFuture<'_, Result<()>>;

    fn delete_ref(&self, ref_name: String) -> BoxFuture<'_, Result<()>>;

    fn repair_worktrees(&self) -> BoxFuture<'_, Result<()>>;
}

pub enum DiffType {
    HeadToIndex,
    HeadToWorktree,
    MergeBase { base_ref: SharedString },
}

#[derive(Clone, Copy)]
pub enum DiffStatType {
    HeadToIndex,
    HeadToWorktree,
    IndexToWorktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum PushOptions {
    SetUpstream,
    Force,
}

impl fmt::Debug for dyn GitRepository {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("dyn GitRepository<...>").finish()
    }
}

pub struct RealGitRepository {
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    /// `None` only for bare repositories, which do not have a working directory.
    pub working_directory: Option<PathBuf>,
    pub git_binary_path: PathBuf,
    executor: BackgroundExecutor,
}

#[derive(Debug)]
pub enum RefEdit {
    Create { ref_name: String, commit: String },
    Update { ref_name: String, commit: String },
    Delete { ref_name: String },
}

impl RefEdit {
    fn into_args(self) -> Vec<OsString> {
        match self {
            Self::Create { ref_name, commit } => {
                vec!["update-ref".into(), ref_name.into(), commit.into(), "".into()]
            }
            Self::Update { ref_name, commit } => {
                vec!["update-ref".into(), ref_name.into(), commit.into()]
            }
            Self::Delete { ref_name } => {
                vec!["update-ref".into(), "-d".into(), ref_name.into()]
            }
        }
    }
}

impl RealGitRepository {
    pub fn new(dotgit_path: &Path, git_binary_path: Option<PathBuf>, executor: BackgroundExecutor) -> Result<Self> {
        let git_binary_path = git_binary_path.context("git not found on $PATH")?;
        log::info!("opening git repository at {dotgit_path:?} using git binary {git_binary_path:?}");
        let dotgit_parent = dotgit_path.parent().context(".git has no parent")?;
        let has_working_directory = dotgit_path.is_file() || dotgit_path.file_name() == Some(OsStr::new(".git"));
        let working_directory =
            if has_working_directory { Some(normalize_git_metadata_path(dotgit_parent.to_path_buf())?) } else { None };

        let git_dir = if dotgit_path.is_file() {
            let content = fs::read_to_string(dotgit_path).context("reading .git worktree file")?;
            let path_str =
                content.strip_prefix("gitdir: ").context("expected .git file to start with 'gitdir: '")?.trim();
            let resolved = PathBuf::from(path_str);
            let resolved = if resolved.is_absolute() { resolved } else { dotgit_parent.join(resolved) };
            normalize_git_metadata_path(resolved)?
        } else {
            normalize_git_metadata_path(dotgit_path.to_path_buf())?
        };

        let common_dir = {
            let commondir_file = git_dir.join("commondir");
            if commondir_file.is_file() {
                let content = fs::read_to_string(&commondir_file).context("reading commondir file")?;
                let path_str = content.trim();
                let resolved = PathBuf::from(path_str);
                let resolved = if resolved.is_absolute() { resolved } else { git_dir.join(resolved) };
                normalize_git_metadata_path(resolved)?
            } else {
                git_dir.clone()
            }
        };

        Ok(Self { git_dir, common_dir, working_directory, git_binary_path, executor })
    }

    fn working_directory(&self) -> Result<PathBuf> {
        self.working_directory.clone().context("bare repositories do not have a working directory")
    }

    fn command_directory(&self) -> PathBuf {
        self.working_directory.clone().unwrap_or_else(|| self.git_dir.clone())
    }

    fn git_binary_in_worktree(&self) -> Result<GitBinary> {
        Ok(GitBinary::new(self.git_binary_path.clone(), self.working_directory()?))
    }

    fn git_binary(&self) -> GitBinary {
        GitBinary::new(self.git_binary_path.clone(), self.command_directory())
    }

    fn edit_ref(&self, edit: RefEdit) -> BoxFuture<'_, Result<()>> {
        let git_binary = self.git_binary();
        self.executor
            .spawn(async move {
                let git = git_binary;
                let args = edit.into_args();
                git.run(&args).await?;
                Ok(())
            })
            .boxed()
    }
}

#[derive(Debug)]
pub struct GitCommitter {
    pub name: Option<String>,
    pub email: Option<String>,
}

#[derive(Clone, Debug)]
pub struct GitCommitTemplate {
    pub template: String,
}

fn parse_remote_urls(stdout: &str) -> FxHashMap<String, String> {
    let mut urls = FxHashMap::default();
    for line in stdout.lines() {
        if let Some((line, suffix)) = line.rsplit_once(" (fetch)")
            && (suffix.is_empty() || suffix.starts_with(" [") && suffix.ends_with(']'))
            && let Some((name, url)) = line.split_once(char::is_whitespace)
        {
            urls.insert(name.to_string(), url.trim_start().to_string());
        }
    }
    urls
}

impl GitRepository for RealGitRepository {
    fn path(&self) -> PathBuf {
        self.git_dir.clone()
    }

    fn main_repository_path(&self) -> PathBuf {
        self.common_dir.clone()
    }

    fn show(&self, commit: String) -> BoxFuture<'_, Result<CommitDetails>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let output = git
                    .build_command(&[
                        "show",
                        "--no-patch",
                        "--format=%H%x00%B%x00%at%x00%ae%x00%an%x00",
                        &commit,
                        // `commit` reaches here as whatever the user typed, so it can name
                        // a branch that also names a path in the working tree.
                        "--",
                    ])
                    .output()
                    .await?;
                let output = std::str::from_utf8(&output.stdout)?;
                let fields = output.split('\0').collect::<Vec<_>>();
                if fields.len() != 6 {
                    bail!("unexpected git-show output for {commit:?}: {output:?}")
                }
                let sha = fields[0].to_string().into();
                let message = fields[1].to_string().into();
                let commit_timestamp = fields[2].parse()?;
                let author_email = fields[3].to_string().into();
                let author_name = fields[4].to_string().into();
                Ok(CommitDetails { sha, message, commit_timestamp, author_email, author_name })
            })
            .boxed()
    }

    fn load_commit(
        &self,
        commit: String,
        ignore_shallow_boundary: bool,
        cx: AsyncApp,
    ) -> BoxFuture<'_, Result<CommitDiff>> {
        let git = self.git_binary();
        let shallow_file_path = self.common_dir.join("shallow");
        cx.background_spawn(async move {
            if !ignore_shallow_boundary && is_shallow_boundary_commit(&git, &shallow_file_path, &commit).await? {
                return Ok(CommitDiff { files: Vec::new(), is_shallow_boundary: true });
            }

            let show_output = git
                .build_command(&["show", "--format=", "-z", "--no-renames", "--raw", "--no-abbrev", "--first-parent"])
                .arg(&commit)
                .arg("--")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await
                .context("starting git show process")?;
            anyhow::ensure!(
                show_output.status.success(),
                "git show failed: {}",
                String::from_utf8_lossy(&show_output.stderr)
            );

            let files = load_changed_files(&git, &String::from_utf8_lossy(&show_output.stdout)).await?;
            Ok(CommitDiff { files, is_shallow_boundary: false })
        })
        .boxed()
    }

    fn nearest_branch(&self, commit: String) -> BoxFuture<'_, Result<Option<String>>> {
        let git = self.git_binary();
        self.executor.spawn(async move { load_nearest_branch(&git, &commit).await }).boxed()
    }

    fn branches_containing(&self, commit: String) -> BoxFuture<'_, Result<Vec<String>>> {
        let git = self.git_binary();
        self.executor.spawn(async move { load_branches_containing(&git, &commit).await }).boxed()
    }

    fn branch_before_pull(&self, branch: String, upstream: String) -> BoxFuture<'_, Result<BranchBeforePull>> {
        let git = self.git_binary();
        self.executor.spawn(async move { load_branch_before_pull(&git, &branch, &upstream).await }).boxed()
    }

    fn commits_between(&self, older: Oid, newer: String) -> BoxFuture<'_, Result<Vec<Oid>>> {
        let git = self.git_binary();
        self.executor.spawn(async move { load_commits_between(&git, older, &newer).await }).boxed()
    }

    fn load_commit_range(
        &self,
        older: String,
        newer: String,
        picked: Arc<[Oid]>,
        cx: AsyncApp,
    ) -> BoxFuture<'_, Result<CommitRangeDiff>> {
        let git = self.git_binary();
        cx.background_spawn(async move { load_range_diff(&git, &older, &newer, &picked).await }).boxed()
    }

    fn reset(&self, commit: String, mode: ResetMode, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        async move {
            let git = git?;
            let mode_flag = match mode {
                ResetMode::Mixed => "--mixed",
                ResetMode::Soft => "--soft",
            };

            let output = git.build_command(&["reset", mode_flag, &commit]).envs(env.iter()).output().await?;
            anyhow::ensure!(output.status.success(), "Failed to reset:\n{}", String::from_utf8_lossy(&output.stderr),);
            Ok(())
        }
        .boxed()
    }

    fn checkout_files(
        &self,
        commit: String,
        paths: Vec<RepoPath>,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        async move {
            let git = git?;
            if paths.is_empty() {
                return Ok(());
            }

            let output = git
                .build_command(&["checkout", &commit, "--"])
                .envs(env.iter())
                .args(paths.iter().map(|path| path.as_unix_str()))
                .output()
                .await?;
            anyhow::ensure!(
                output.status.success(),
                "Failed to checkout files:\n{}",
                String::from_utf8_lossy(&output.stderr),
            );
            Ok(())
        }
        .boxed()
    }

    fn load_blob_content(&self, oid: Oid) -> BoxFuture<'_, Result<Vec<u8>>> {
        let git_binary = self.git_binary();
        let oid_str = oid.to_string();
        self.executor
            .spawn(async move {
                let mut command = git_binary.build_command(&["cat-file", "blob", &oid_str]);
                let output = command.output().await?;
                anyhow::ensure!(
                    output.status.success(),
                    GitBinaryCommandError {
                        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
                        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
                        status: output.status,
                    }
                );
                Ok(output.stdout)
            })
            .boxed()
    }

    fn load_commit_template(&self) -> BoxFuture<'_, Result<Option<GitCommitTemplate>>> {
        let working_directory = self.working_directory();
        let git_binary = self.git_binary_in_worktree();

        self.executor
            .spawn(async move {
                let working_directory = working_directory?;
                let git_binary = git_binary?;
                let output = git_binary
                    .build_command(&["config", "--get", "commit.template"])
                    .output()
                    .await
                    .context("failed to run git config --get commit.template")?;

                let raw_path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !output.status.success() || raw_path.is_empty() {
                    return Ok(None);
                }

                let path = PathBuf::from(&raw_path);
                let path = if let Some(path) = raw_path.strip_prefix("~/") {
                    paths::home_dir().join(path)
                } else if path.is_relative() {
                    working_directory.join(path)
                } else {
                    path
                };

                let template = match fs::read_to_string(&path) {
                    Ok(s) if !s.trim().is_empty() => Some(s),
                    Err(err) => {
                        log::warn!("failed to read commit template {}: {}", path.display(), err);
                        None
                    }
                    _ => None,
                };

                Ok(template.map(|template| GitCommitTemplate { template }))
            })
            .boxed()
    }

    fn set_index_text(
        &self,
        path: RepoPath,
        content: Option<Vec<u8>>,
        env: Arc<FxHashMap<String, String>>,
        is_executable: bool,
    ) -> BoxFuture<'_, anyhow::Result<()>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let mode = if is_executable { "100755" } else { "100644" };

                if let Some(content) = content {
                    let mut child = git
                        .build_command(&["hash-object", "-w", "--stdin", "--path", path.as_unix_str()])
                        .envs(env.iter())
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()?;
                    let mut stdin = child.stdin.take().context("hash-object has no stdin")?;
                    stdin.write_all(&content).await?;
                    stdin.flush().await?;
                    drop(stdin);
                    let output = child.output().await?;
                    anyhow::ensure!(
                        output.status.success(),
                        GitBinaryCommandError {
                            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
                            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
                            status: output.status,
                        }
                    );
                    let sha = str::from_utf8(&output.stdout)?.trim();

                    log::debug!("indexing SHA: {sha}, path {path:?}");

                    let output = git
                        .build_command(&["update-index", "--add", "--cacheinfo", mode, sha])
                        .envs(env.iter())
                        .arg(path.as_unix_str())
                        .output()
                        .await?;

                    anyhow::ensure!(
                        output.status.success(),
                        "Failed to stage:\n{}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                } else {
                    log::debug!("removing path {path:?} from the index");
                    let output = git
                        .build_command(&["update-index", "--force-remove", "--"])
                        .envs(env.iter())
                        .arg(path.as_unix_str())
                        .output()
                        .await?;
                    anyhow::ensure!(
                        output.status.success(),
                        "Failed to unstage:\n{}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                }

                Ok(())
            })
            .boxed()
    }

    fn remote_urls(&self) -> BoxFuture<'_, FxHashMap<String, String>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                if let Ok(stdout) = git.run(&["remote", "-v"]).await {
                    parse_remote_urls(&stdout)
                } else {
                    FxHashMap::default()
                }
            })
            .boxed()
    }

    fn revparse_batch(&self, revs: Vec<String>) -> BoxFuture<'_, Result<Vec<Option<String>>>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let mut process = git
                    .build_command(&["cat-file", "--batch-check=%(objectname)"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;

                let stdin = process.stdin.take().context("no stdin for git cat-file subprocess")?;
                let mut stdin = BufWriter::new(stdin);
                for rev in &revs {
                    stdin.write_all(rev.as_bytes()).await?;
                    stdin.write_all(b"\n").await?;
                }
                stdin.flush().await?;
                drop(stdin);

                let output = process.output().await?;
                let output = std::str::from_utf8(&output.stdout)?;
                let shas = output
                    .lines()
                    .map(|line| if line.ends_with("missing") { None } else { Some(line.to_string()) })
                    .collect::<Vec<_>>();

                if shas.len() != revs.len() {
                    // In an octopus merge, git cat-file still only outputs the first sha from MERGE_HEAD.
                    bail!("unexpected number of shas")
                }

                Ok(shas)
            })
            .boxed()
    }

    fn load_revisions(&self, revisions: Vec<String>) -> BoxFuture<'_, Result<Vec<Option<Vec<u8>>>>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                if revisions.is_empty() {
                    return Ok(Vec::new());
                }
                if let Some(revision) = revisions.iter().find(|revision| revision.contains('\n')) {
                    anyhow::bail!(
                        "revision spec {revision:?} contains a newline and cannot be passed to git cat-file --batch"
                    );
                }

                let mut process = git
                    .build_command(&["cat-file", "--batch"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true)
                    .spawn()?;

                let mut stdin = BufWriter::new(process.stdin.take().context("no stdin")?);
                let mut stdout = BufReader::new(process.stdout.take().context("no stdout")?);
                let mut newline = [0u8; 1];

                let mut header_bytes = Vec::new();
                let mut results = Vec::with_capacity(revisions.len());
                for rev in &revisions {
                    stdin.write_all(rev.as_bytes()).await?;
                    stdin.write_all(b"\n").await?;
                    stdin.flush().await?;

                    header_bytes.clear();
                    stdout.read_until(b'\n', &mut header_bytes).await?;
                    let header_line = String::from_utf8_lossy(&header_bytes);

                    let parts: Vec<&str> = header_line.trim().split(' ').collect();
                    match parts[..] {
                        [.., "missing"] => {
                            results.push(None);
                        }
                        [_, object_type, size_str] => {
                            let size: usize =
                                size_str.parse().with_context(|| format!("invalid object size: {size_str}"))?;

                            let mut content = vec![0u8; size];
                            stdout.read_exact(&mut content).await?;
                            stdout.read_exact(&mut newline).await?;

                            if object_type == "blob" {
                                results.push(Some(content));
                            } else {
                                results.push(None);
                            }
                        }
                        _ => bail!("invalid cat-file header: {header_line}"),
                    }
                }

                drop(stdin);
                process.output().await?;
                Ok(results)
            })
            .boxed()
    }

    fn merge_message(&self) -> BoxFuture<'_, Option<String>> {
        let path = self.path().join("MERGE_MSG");
        self.executor.spawn(async move { fs::read_to_string(&path).ok() }).boxed()
    }

    fn status(&self, path_prefixes: &[RepoPath]) -> Task<Result<GitStatus>> {
        let git = self.git_binary_in_worktree();
        let args = git_status_args(path_prefixes);
        log::debug!("Checking for git status in {path_prefixes:?}");
        self.executor.spawn(async move {
            let git = git?;
            let output = git.build_command(&args).output().await?;
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout);
                stdout.parse()
            } else {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git status failed: {stderr}");
            }
        })
    }

    fn check_access(&self) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                git?.run(&["rev-parse"]).await?;
                Ok(())
            })
            .boxed()
    }

    fn diff_tree(&self, request: DiffTreeType) -> BoxFuture<'_, Result<TreeDiff>> {
        let git = self.git_binary_in_worktree();
        let working_directory = self.working_directory.clone();
        let merge_base_ref = match &request {
            DiffTreeType::MergeBaseWithWorktree { base } => Some(base.clone()),
            DiffTreeType::MergeBase { .. } | DiffTreeType::Since { .. } => None,
        };

        let args = match request {
            DiffTreeType::MergeBase { base, head } => [
                "diff-tree",
                "-r",
                "-z",
                "--abbrev=64",
                "--no-renames",
                "--merge-base",
                base.as_str(),
                head.as_str(),
                "--",
            ]
            .map(OsString::from)
            .to_vec(),
            DiffTreeType::MergeBaseWithWorktree { base } => {
                ["diff", "--raw", "-z", "--abbrev=64", "--no-renames", "--merge-base", base.as_str(), "--"]
                    .map(OsString::from)
                    .to_vec()
            }
            DiffTreeType::Since { base, head } => {
                ["diff-tree", "-r", "-z", "--abbrev=64", "--no-renames", base.as_str(), head.as_str(), "--"]
                    .map(OsString::from)
                    .to_vec()
            }
        };

        self.executor
            .spawn(async move {
                let git = git?;
                let output = git.build_command(&args).output().await?;
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    anyhow::bail!("git diff-tree failed: {stderr}");
                }

                let stdout = String::from_utf8_lossy(&output.stdout);
                let mut tree_diff = stdout.parse::<TreeDiff>()?;
                let Some(merge_base_ref) = merge_base_ref else {
                    return Ok(tree_diff);
                };
                let Some(working_directory) = working_directory else {
                    return Ok(tree_diff);
                };
                if !tree_diff.entries.values().any(|status| matches!(status, TreeDiffStatus::Deleted { .. })) {
                    return Ok(tree_diff);
                }

                let status_output = git.build_command(&git_status_args(&[])).output().await?;
                if !status_output.status.success() {
                    let stderr = String::from_utf8_lossy(&status_output.stderr);
                    anyhow::bail!("git status failed: {stderr}");
                }
                let status = String::from_utf8_lossy(&status_output.stdout).parse::<GitStatus>()?;
                // Files the diff reports as deleted but that exist on disk
                // (deleted from the index or from a commit, then recreated).
                // `git diff` compares them against the index, so compare their
                // disk contents against the merge base ourselves.
                let recreated: Vec<(RepoPath, Oid)> = status
                    .entries
                    .iter()
                    .filter(|(_, status)| {
                        matches!(
                            *status,
                            FileStatus::Untracked
                                | FileStatus::Tracked(TrackedStatus {
                                    index_status: StatusCode::Deleted,
                                    worktree_status: StatusCode::Added,
                                })
                        )
                    })
                    .filter_map(|(path, _)| match tree_diff.entries.get(path) {
                        Some(TreeDiffStatus::Deleted { old }) => Some((path.clone(), *old)),
                        _ => None,
                    })
                    .collect();
                if recreated.is_empty() {
                    return Ok(tree_diff);
                }

                let merge_base_output =
                    git.build_command(&["merge-base", merge_base_ref.as_ref(), "HEAD"]).output().await?;
                if !merge_base_output.status.success() {
                    let stderr = String::from_utf8_lossy(&merge_base_output.stderr);
                    anyhow::bail!("git merge-base failed: {stderr}");
                }
                let merge_base = String::from_utf8_lossy(&merge_base_output.stdout);
                let merge_base = merge_base.trim();

                for (path, old) in recreated {
                    let full_path = working_directory.join(path.as_std_path());
                    let metadata = match async_macos::fs::symlink_metadata(&full_path).await {
                        Ok(metadata) => metadata,
                        Err(_) => continue,
                    };
                    let base_entry = git
                        .build_command(&["ls-tree", merge_base, "--", path.as_unix_str()].map(OsString::from))
                        .output()
                        .await?;
                    if !base_entry.status.success() {
                        continue;
                    }
                    let base_mode = String::from_utf8_lossy(&base_entry.stdout);
                    let Some(base_mode) = base_mode.split_ascii_whitespace().next() else {
                        continue;
                    };
                    let current_mode = if metadata.file_type().is_symlink() {
                        "120000"
                    } else {
                        {
                            use std::os::unix::fs::PermissionsExt as _;
                            if metadata.permissions().mode() & 0o111 == 0 { "100644" } else { "100755" }
                        }
                    };
                    if current_mode != base_mode {
                        tree_diff.entries.insert(path.clone(), TreeDiffStatus::Modified { old });
                        continue;
                    }

                    let hash_output = if metadata.file_type().is_symlink() {
                        let target = async_macos::fs::read_link(&full_path).await?;
                        let mut child = git
                            .build_command(&["hash-object", "--stdin"])
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .spawn()?;
                        let mut stdin = child.stdin.take().context("hash-object has no stdin")?;
                        stdin.write_all(target.as_os_str().as_encoded_bytes()).await?;
                        stdin.flush().await?;
                        drop(stdin);
                        child.output().await?
                    } else {
                        git.build_command(&[
                            OsString::from("hash-object"),
                            OsString::from(format!("--path={}", path.as_unix_str())),
                            OsString::from("--"),
                            full_path.into_os_string(),
                        ])
                        .output()
                        .await?
                    };
                    if !hash_output.status.success() {
                        continue;
                    }
                    let worktree_oid = String::from_utf8_lossy(&hash_output.stdout);
                    if worktree_oid.trim() == old.to_string() {
                        tree_diff.entries.remove(&path);
                    } else {
                        tree_diff.entries.insert(path.clone(), TreeDiffStatus::Modified { old });
                    }
                }
                Ok(tree_diff)
            })
            .boxed()
    }

    fn stash_entries(&self) -> BoxFuture<'static, Result<GitStash>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                // `%gs` is the reflog subject, which external renames (`git stash store -m`) update;
                // the stash commit's own subject (`%s`) never changes.
                let output =
                    git.build_command(&["stash", "list", "--pretty=format:%gd%x00%H%x00%ct%x00%gs"]).output().await?;
                if output.status.success() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    stdout.parse()
                } else {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    anyhow::bail!("git stash list failed: {stderr}");
                }
            })
            .boxed()
    }

    fn branches(&self) -> BoxFuture<'_, Result<BranchesScanResult>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let fields = [
                    "%(HEAD)",
                    "%(objectname)",
                    "%(parent)",
                    "%(refname)",
                    "%(upstream)",
                    "%(upstream:track)",
                    "%(committerdate:unix)",
                    "%(authorname)",
                    "%(contents:subject)",
                ]
                .join("%00");
                let args = vec!["for-each-ref", "refs/heads/**/*", "refs/remotes/**/*", "--format", &fields];
                let output = git.build_command(&args).output().await?;

                let error = if output.status.success() {
                    None
                } else {
                    let error = format_branch_scan_error(&output);
                    log::warn!("failed to get git branches with commit metadata: {error}");
                    Some(error.into())
                };

                let input = String::from_utf8_lossy(&output.stdout);
                let mut branches = parse_branch_input(&input)?;
                if branches.is_empty() {
                    let args = vec!["symbolic-ref", "--quiet", "HEAD"];

                    let output = git.build_command(&args).output().await?;

                    // git symbolic-ref returns a non-0 exit code if HEAD points
                    // to something other than a branch
                    if output.status.success() {
                        let name = String::from_utf8_lossy(&output.stdout).trim().to_string();

                        branches.push(Branch {
                            ref_name: name.into(),
                            is_head: true,
                            upstream: None,
                            most_recent_commit: None,
                        });
                    }
                }

                Ok(BranchesScanResult { branches, error })
            })
            .boxed()
    }

    fn worktrees(&self) -> BoxFuture<'_, Result<Vec<Worktree>>> {
        let git = self.git_binary();
        let main_worktree_path = original_repo_path_from_common_dir(&self.common_dir);
        self.executor
            .spawn(async move {
                let output = git.build_command(&["worktree", "list", "--porcelain"]).output().await?;
                if output.status.success() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    Ok(parse_worktrees_from_str(&stdout, main_worktree_path.as_deref()))
                } else {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    anyhow::bail!("git worktree list failed: {stderr}");
                }
            })
            .boxed()
    }

    fn worktree_created_at(&self, worktree_path: PathBuf) -> BoxFuture<'_, Result<Option<SystemTime>>> {
        self.executor
            .spawn(async move {
                match fs::metadata(&worktree_path) {
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        return Ok(None);
                    }
                    Err(error) => {
                        return Err(error).with_context(|| format!("failed to stat {}", worktree_path.display()));
                    }
                    Ok(_) => {}
                }
                let git_dir = linked_worktree_git_dir(&worktree_path)?;
                let metadata =
                    fs::metadata(&git_dir).with_context(|| format!("failed to stat {}", git_dir.display()))?;
                let created_at = metadata
                    .created()
                    .with_context(|| format!("creation time unavailable for {}", git_dir.display()))?;
                Ok(Some(created_at))
            })
            .boxed()
    }

    fn create_worktree(&self, target: CreateWorktreeTarget, path: PathBuf) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary();
        let mut args = vec![OsString::from("worktree"), OsString::from("add")];

        match &target {
            CreateWorktreeTarget::ExistingBranch { branch_name } => {
                args.push(OsString::from("--"));
                args.push(OsString::from(path.as_os_str()));
                args.push(OsString::from(branch_name));
            }
            CreateWorktreeTarget::NewBranch { branch_name, base_sha: start_point } => {
                args.push(OsString::from("-b"));
                args.push(OsString::from(branch_name));
                args.push(OsString::from("--"));
                args.push(OsString::from(path.as_os_str()));
                args.push(OsString::from(start_point.as_deref().unwrap_or("HEAD")));
            }
            CreateWorktreeTarget::Detached { base_sha: start_point } => {
                args.push(OsString::from("--detach"));
                args.push(OsString::from("--"));
                args.push(OsString::from(path.as_os_str()));
                args.push(OsString::from(start_point.as_deref().unwrap_or("HEAD")));
            }
        }

        self.executor
            .spawn(async move {
                fs::create_dir_all(path.parent().unwrap_or(&path))?;
                let output = git.build_command(&args).output().await?;
                if output.status.success() {
                    Ok(())
                } else {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    anyhow::bail!("git worktree add failed: {stderr}");
                }
            })
            .boxed()
    }

    fn remove_worktree(&self, path: PathBuf, force: bool) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary();

        self.executor
            .spawn(async move {
                let mut args: Vec<OsString> = vec!["worktree".into(), "remove".into()];
                if force {
                    args.push("--force".into());
                }
                args.push("--".into());
                args.push(path.as_os_str().into());
                git.run(&args).await?;
                anyhow::Ok(())
            })
            .boxed()
    }

    fn rename_worktree(&self, old_path: PathBuf, new_path: PathBuf) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary();

        self.executor
            .spawn(async move {
                let args: Vec<OsString> = vec![
                    "worktree".into(),
                    "move".into(),
                    "--".into(),
                    old_path.as_os_str().into(),
                    new_path.as_os_str().into(),
                ];
                git.run(&args).await?;
                anyhow::Ok(())
            })
            .boxed()
    }

    fn checkout_branch_in_worktree(
        &self,
        branch_name: String,
        worktree_path: PathBuf,
        create: bool,
    ) -> BoxFuture<'_, Result<()>> {
        let git_binary = GitBinary::new(self.git_binary_path.clone(), worktree_path);

        self.executor
            .spawn(async move {
                if create {
                    git_binary.run(&["checkout", "-b", &branch_name]).await?;
                } else {
                    git_binary.run(&["checkout", &branch_name]).await?;
                }
                anyhow::Ok(())
            })
            .boxed()
    }

    fn change_branch(&self, name: String) -> BoxFuture<'_, Result<()>> {
        let git_binary = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git_binary = git_binary?;
                let local_ref = format!("refs/heads/{name}");
                if git_binary.run(&["show-ref", "--verify", "--quiet", &local_ref]).await.is_ok() {
                    git_binary.run(&["checkout", &name]).await?;
                    return anyhow::Ok(());
                }

                let remote_ref = format!("refs/remotes/{name}");
                if git_binary.run(&["show-ref", "--verify", "--quiet", &remote_ref]).await.is_ok() {
                    let name = match git_binary.run(&["symbolic-ref", &remote_ref]).await {
                        Ok(resolved) => resolved.strip_prefix("refs/remotes/").map(str::to_owned).unwrap_or(name),
                        Err(_) => name,
                    };
                    let (_, branch_name) = name.split_once('/').context("Unexpected branch format")?;
                    let local_branch_ref = format!("refs/heads/{branch_name}");
                    if git_binary.run(&["show-ref", "--verify", "--quiet", &local_branch_ref]).await.is_ok() {
                        git_binary.run(&["branch", "--set-upstream-to", &name, branch_name]).await?;
                    } else {
                        git_binary.run(&["branch", "--track", branch_name, &name]).await?;
                    }

                    git_binary.run(&["checkout", branch_name]).await?;
                    return anyhow::Ok(());
                }

                anyhow::bail!("Branch '{}' not found", name);
            })
            .boxed()
    }

    fn create_branch(&self, name: String, base_branch: Option<String>) -> BoxFuture<'_, Result<()>> {
        let git_binary = self.git_binary_in_worktree();

        self.executor
            .spawn(async move {
                let git_binary = git_binary?;
                let mut args = vec!["switch", "-c", &name];
                let base_branch_str;
                if let Some(ref base) = base_branch {
                    base_branch_str = base.clone();
                    args.push(&base_branch_str);
                }

                git_binary.run(&args).await?;
                anyhow::Ok(())
            })
            .boxed()
    }

    fn rename_branch(&self, branch: String, new_name: String) -> BoxFuture<'_, Result<()>> {
        let git_binary = self.git_binary_in_worktree();

        self.executor
            .spawn(async move {
                let git_binary = git_binary?;
                git_binary.run(&["branch", "-m", &branch, &new_name]).await?;
                anyhow::Ok(())
            })
            .boxed()
    }

    fn delete_branch(&self, is_remote: bool, name: String, force: bool) -> BoxFuture<'_, Result<()>> {
        let git_binary = self.git_binary_in_worktree();

        self.executor
            .spawn(async move {
                let git_binary = git_binary?;
                let flag = delete_branch_flag(is_remote, force);
                git_binary.run(&["branch", flag, &name]).await?;
                anyhow::Ok(())
            })
            .boxed()
    }

    fn blame(&self, path: RepoPath, content: Rope, line_ending: LineEnding) -> BoxFuture<'_, Result<Blame>> {
        let git = self.git_binary_in_worktree();
        let shallow_file_path = self.common_dir.join("shallow");

        self.executor
            .spawn(async move {
                let git = git?;
                let blame = Blame::for_path(&git, &path, &content, line_ending).await?;
                Ok(blame.with_shallow_commits(read_shallow_file(&shallow_file_path).await?.as_deref()))
            })
            .boxed()
    }

    fn blame_at_revision(&self, path: RepoPath, revision: Oid) -> BoxFuture<'_, Result<Blame>> {
        let git = self.git_binary_in_worktree();
        let shallow_file_path = self.common_dir.join("shallow");

        self.executor
            .spawn(async move {
                let git = git?;
                let blame = Blame::for_path_at_revision(&git, &path, revision).await?;
                Ok(blame.with_shallow_commits(read_shallow_file(&shallow_file_path).await?.as_deref()))
            })
            .boxed()
    }

    fn diff(&self, diff: DiffType) -> BoxFuture<'_, Result<String>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                let output = match diff {
                    DiffType::HeadToIndex => git.build_command(&["diff", "--staged"]).output().await?,
                    DiffType::HeadToWorktree => git.build_command(&["diff"]).output().await?,
                    DiffType::MergeBase { base_ref } => {
                        git.build_command(&["diff", "--merge-base", base_ref.as_ref(), "--"]).output().await?
                    }
                };

                anyhow::ensure!(
                    output.status.success(),
                    "Failed to run git diff:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(String::from_utf8_lossy(&output.stdout).to_string())
            })
            .boxed()
    }

    fn diff_stat(&self, diff: DiffStatType, path_prefixes: &[RepoPath]) -> BoxFuture<'static, Result<GitDiffStat>> {
        let path_prefixes = path_prefixes.to_vec();
        let git_binary = self.git_binary_in_worktree();

        self.executor
            .spawn(async move {
                let git_binary = git_binary?;
                let mut args: Vec<String> = vec!["diff".into(), "--numstat".into(), "--no-renames".into()];
                match diff {
                    DiffStatType::HeadToIndex => args.extend(["--cached".into(), "HEAD".into()]),
                    DiffStatType::HeadToWorktree => args.push("HEAD".into()),
                    DiffStatType::IndexToWorktree => {}
                }
                if !path_prefixes.is_empty() {
                    args.push("--".into());
                    args.extend(path_prefixes.iter().map(|p| p.as_std_path().to_string_lossy().into_owned()));
                }
                let output = git_binary.run(&args).await?;
                Ok(status::parse_numstat(&output))
            })
            .boxed()
    }

    fn stage_paths(&self, paths: Vec<RepoPath>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                if !paths.is_empty() {
                    let output = git
                        .build_command(&["update-index", "--add", "--remove", "--"])
                        .envs(env.iter())
                        .args(paths.iter().map(|p| p.as_unix_str()))
                        .output()
                        .await?;
                    anyhow::ensure!(
                        output.status.success(),
                        "Failed to stage paths:\n{}",
                        String::from_utf8_lossy(&output.stderr),
                    );
                }
                Ok(())
            })
            .boxed()
    }

    fn unstage_paths(&self, paths: Vec<RepoPath>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();

        self.executor
            .spawn(async move {
                let git = git?;
                if !paths.is_empty() {
                    let output = git
                        .build_command(&["reset", "--quiet", "--"])
                        .envs(env.iter())
                        .args(paths.iter().map(|p| p.as_std_path()))
                        .output()
                        .await?;

                    anyhow::ensure!(
                        output.status.success(),
                        "Failed to unstage:\n{}",
                        String::from_utf8_lossy(&output.stderr),
                    );
                }
                Ok(())
            })
            .boxed()
    }

    fn stash_paths(
        &self,
        paths: Vec<RepoPath>,
        message: Option<String>,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                let mut args = vec!["stash", "push", "--quiet", "--include-untracked"];
                if let Some(message) = message.as_deref() {
                    args.extend_from_slice(&["--message", message]);
                }
                args.push("--");
                let output = git
                    .build_command(&args)
                    .envs(env.iter())
                    .args(paths.iter().map(|p| p.as_unix_str()))
                    .output()
                    .await?;

                anyhow::ensure!(
                    output.status.success(),
                    "Failed to stash:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(())
            })
            .boxed()
    }

    fn stash_staged(&self, message: Option<String>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                // `--staged` cannot be expressed as a pathspec: a partially staged
                // file would otherwise have its unstaged hunks stashed too.
                let mut args = vec!["stash", "push", "--quiet", "--staged"];
                if let Some(message) = message.as_deref() {
                    args.extend_from_slice(&["--message", message]);
                }
                let output = git.build_command(&args).envs(env.iter()).output().await?;

                anyhow::ensure!(
                    output.status.success(),
                    "Failed to stash staged changes (requires git 2.35 or newer):\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(())
            })
            .boxed()
    }

    fn stash_pop(&self, index: Option<usize>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                let mut args = vec!["stash".to_string(), "pop".to_string()];
                if let Some(index) = index {
                    args.push(format!("stash@{{{}}}", index));
                }
                let output = git.build_command(&args).envs(env.iter()).output().await?;

                anyhow::ensure!(
                    output.status.success(),
                    "Failed to stash pop:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(())
            })
            .boxed()
    }

    fn stash_apply(&self, index: Option<usize>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                let mut args = vec!["stash".to_string(), "apply".to_string()];
                if let Some(index) = index {
                    args.push(format!("stash@{{{}}}", index));
                }
                let output = git.build_command(&args).envs(env.iter()).output().await?;

                anyhow::ensure!(
                    output.status.success(),
                    "Failed to apply stash:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(())
            })
            .boxed()
    }

    fn run_command(
        &self,
        args: Vec<String>,
        extra_env: Vec<(String, String)>,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<String>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                let output = git.build_command(&args).envs(env.iter()).envs(extra_env).output().await?;
                anyhow::ensure!(
                    output.status.success(),
                    "{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(String::from_utf8_lossy(&output.stdout).into_owned())
            })
            .boxed()
    }

    fn create_patch(
        &self,
        tracked: Vec<RepoPath>,
        untracked: Vec<RepoPath>,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<String>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                let mut patch = String::new();
                if !tracked.is_empty() {
                    let output = git
                        .build_command(&patch_diff_args(false))
                        .envs(env.iter())
                        .args(tracked.iter().map(|p| p.as_unix_str()))
                        .output()
                        .await?;
                    anyhow::ensure!(
                        output.status.success(),
                        "Failed to create patch:\n{}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                    patch.push_str(&String::from_utf8(output.stdout)?);
                }
                for path in &untracked {
                    let output = git
                        .build_command(&patch_diff_args(true))
                        .envs(env.iter())
                        .args(["/dev/null", path.as_unix_str()])
                        .output()
                        .await?;
                    // `--no-index` exits with 1 when the files differ, which they always do here.
                    anyhow::ensure!(
                        output.status.code() == Some(1),
                        "Failed to create patch for {}:\n{}",
                        path.as_unix_str(),
                        String::from_utf8_lossy(&output.stderr)
                    );
                    patch.push_str(&String::from_utf8(output.stdout)?);
                }
                Ok(patch)
            })
            .boxed()
    }

    fn apply_patch(
        &self,
        patch: PathBuf,
        reverse: bool,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                let output =
                    git.build_command(&apply_patch_args(reverse)).envs(env.iter()).arg(&patch).output().await?;
                anyhow::ensure!(
                    output.status.success(),
                    "Failed to apply patch:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(())
            })
            .boxed()
    }

    fn stash_drop(&self, index: Option<usize>, env: Arc<FxHashMap<String, String>>) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                let git = git?;
                let mut args = vec!["stash".to_string(), "drop".to_string()];
                if let Some(index) = index {
                    args.push(format!("stash@{{{}}}", index));
                }
                let output = git.build_command(&args).envs(env.iter()).output().await?;

                anyhow::ensure!(
                    output.status.success(),
                    "Failed to stash drop:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(())
            })
            .boxed()
    }

    fn commit(
        &self,
        message: SharedString,
        name_and_email: Option<(SharedString, SharedString)>,
        options: CommitOptions,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary_in_worktree();
        async move {
            let git = git?;
            let mut cmd = git.build_command(&["commit", "--quiet", "-m"]);
            cmd.envs(env.iter())
                .arg(message.to_string())
                .arg("--cleanup=strip")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            if options.amend {
                cmd.arg("--amend");
            }

            if options.signoff {
                cmd.arg("--signoff");
            }

            if options.allow_empty {
                cmd.arg("--allow-empty");
            }

            if options.no_verify {
                cmd.arg("--no-verify");
            }

            if let Some((name, email)) = name_and_email {
                cmd.arg("--author").arg(format!("{name} <{email}>"));
            }

            run_git_command(git, env, cmd).await?;

            Ok(())
        }
        .boxed()
    }

    fn create_ref(&self, ref_name: String, commit: String) -> BoxFuture<'_, Result<()>> {
        self.edit_ref(RefEdit::Create { ref_name, commit })
    }

    fn update_ref(&self, ref_name: String, commit: String) -> BoxFuture<'_, Result<()>> {
        self.edit_ref(RefEdit::Update { ref_name, commit })
    }

    fn delete_ref(&self, ref_name: String) -> BoxFuture<'_, Result<()>> {
        self.edit_ref(RefEdit::Delete { ref_name })
    }

    fn repair_worktrees(&self) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let args: Vec<OsString> = vec!["worktree".into(), "repair".into()];
                git.run(&args).await?;
                Ok(())
            })
            .boxed()
    }

    fn push(
        &self,
        branch_name: String,
        remote_branch_name: String,
        remote_name: String,
        options: Option<PushOptions>,
        env: Arc<FxHashMap<String, String>>,
        _cx: AsyncApp,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>> {
        let working_directory = self.command_directory();
        let git_binary_path = self.git_binary_path.clone();
        async move {
            let git = GitBinary::new(git_binary_path, working_directory);
            let mut command = git.build_command(&["push"]);
            command
                .disclaim()
                .envs(env.iter())
                .args(options.map(|option| match option {
                    PushOptions::SetUpstream => "--set-upstream",
                    PushOptions::Force => "--force-with-lease",
                }))
                .arg(remote_name)
                .arg(format!("{}:{}", branch_name, remote_branch_name))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            run_git_command(git, env, command).await
        }
        .boxed()
    }

    fn pull(
        &self,
        branch_name: Option<String>,
        remote_name: String,
        env: Arc<FxHashMap<String, String>>,
        _cx: AsyncApp,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>> {
        let working_directory = self.command_directory();
        let git_binary_path = self.git_binary_path.clone();
        async move {
            let git = GitBinary::new(git_binary_path, working_directory);
            let mut command = git.build_command(PULL_ARGS);
            command.disclaim().envs(env.iter());
            command.arg(remote_name).args(branch_name).stdout(Stdio::piped()).stderr(Stdio::piped());

            run_git_command(git, env, command).await
        }
        .boxed()
    }

    fn update_branch(
        &self,
        branch: String,
        remote: String,
        upstream: String,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>> {
        let git = GitBinary::new(self.git_binary_path.clone(), self.command_directory());
        async move { update_branch(git, env, &branch, &remote, &upstream).await }.boxed()
    }

    fn rebase(
        &self,
        action: RebaseAction,
        env: Arc<FxHashMap<String, String>>,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>> {
        let working_directory = self.command_directory();
        let git_binary_path = self.git_binary_path.clone();
        async move {
            let git = GitBinary::new(git_binary_path, working_directory);
            let mut command = git.build_command(&["rebase", action.flag()]);
            // `--continue` would otherwise open an editor for the commit message.
            command.envs(env.iter()).env("GIT_EDITOR", "true").stdout(Stdio::piped()).stderr(Stdio::piped());

            run_git_command(git, env, command).await
        }
        .boxed()
    }

    fn fetch(
        &self,
        fetch_options: FetchOptions,
        env: Arc<FxHashMap<String, String>>,
        _cx: AsyncApp,
    ) -> BoxFuture<'_, Result<RemoteCommandOutput>> {
        let working_directory = self.command_directory();
        let remote_name = format!("{}", fetch_options);
        let git_binary_path = self.git_binary_path.clone();
        async move {
            let git = GitBinary::new(git_binary_path, working_directory);
            let mut command = git.build_command(&["fetch", &remote_name]);
            command.disclaim().envs(env.iter()).stdout(Stdio::piped()).stderr(Stdio::piped());

            run_git_command(git, env, command).await
        }
        .boxed()
    }

    fn get_push_remote(&self, branch: String) -> BoxFuture<'_, Result<Option<Remote>>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let output = git
                    .build_command(&["rev-parse", "--abbrev-ref"])
                    .arg(format!("{branch}@{{push}}"))
                    .output()
                    .await?;
                if !output.status.success() {
                    return Ok(None);
                }
                let remote_name = String::from_utf8_lossy(&output.stdout)
                    .split('/')
                    .next()
                    .map(|name| Remote { name: name.trim().to_string().into() });

                Ok(remote_name)
            })
            .boxed()
    }

    fn get_branch_remote(&self, branch: String) -> BoxFuture<'_, Result<Option<Remote>>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let output =
                    git.build_command(&["config", "--get"]).arg(format!("branch.{branch}.remote")).output().await?;
                if !output.status.success() {
                    return Ok(None);
                }

                let remote_name = String::from_utf8_lossy(&output.stdout);
                Ok(Some(Remote { name: remote_name.trim().to_string().into() }))
            })
            .boxed()
    }

    fn get_all_remotes(&self) -> BoxFuture<'_, Result<Vec<Remote>>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let output = git.build_command(&["remote", "-v"]).output().await?;

                anyhow::ensure!(
                    output.status.success(),
                    "Failed to get all remotes:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let remote_names: HashSet<Remote> = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .filter(|line| !line.is_empty())
                    .filter_map(|line| {
                        let mut split_line = line.split_whitespace();
                        let remote_name = split_line.next()?;

                        Some(Remote { name: remote_name.trim().to_string().into() })
                    })
                    .collect();

                Ok(remote_names.into_iter().collect())
            })
            .boxed()
    }

    fn remove_remote(&self, name: String) -> BoxFuture<'_, Result<()>> {
        let git_binary = self.git_binary();
        self.executor
            .spawn(async move {
                git_binary.run(&["remote", "remove", &name]).await?;
                Ok(())
            })
            .boxed()
    }

    fn create_remote(&self, name: String, url: String) -> BoxFuture<'_, Result<()>> {
        let git_binary = self.git_binary();
        self.executor
            .spawn(async move {
                git_binary.run(&["remote", "add", &name, &url]).await?;
                Ok(())
            })
            .boxed()
    }

    fn check_for_pushed_commit(&self) -> BoxFuture<'_, Result<Vec<SharedString>>> {
        let git = self.git_binary_in_worktree();
        self.executor
            .spawn(async move {
                // This command outputs a list of remote tracking refs, e.g.:
                // refs/remotes/origin/HEAD
                // refs/remotes/origin/main
                let Ok(output) =
                    git?.run(&["for-each-ref", "--format=%(refname)", "--contains", "HEAD", "refs/remotes/"]).await
                else {
                    return Ok(Vec::new());
                };

                Ok(output
                    .lines()
                    .map(|line| line.trim())
                    .filter(|line| !line.ends_with("/HEAD"))
                    .filter_map(|line| line.strip_prefix("refs/remotes/"))
                    .map(SharedString::from)
                    .collect())
            })
            .boxed()
    }

    fn default_branch(&self, include_remote_name: bool) -> BoxFuture<'_, Result<Option<SharedString>>> {
        let git = self.git_binary();
        self.executor
            .spawn(async move {
                let output = git
                    .run(&[
                        "for-each-ref",
                        "--format=%(refname)\t%(symref)",
                        "refs/remotes/upstream/HEAD",
                        "refs/remotes/origin/HEAD",
                        "refs/heads/",
                    ])
                    .await
                    .unwrap_or_default();
                let refs: FxHashMap<&str, &str> = output.lines().filter_map(|line| line.split_once('\t')).collect();

                if let Some(target) = refs.get("refs/remotes/upstream/HEAD") {
                    let strip_prefix = if include_remote_name { "refs/remotes/" } else { "refs/remotes/upstream/" };
                    if let Some(branch) = target.strip_prefix(strip_prefix) {
                        return Ok(Some(branch.into()));
                    }
                }

                if let Some(target) = refs.get("refs/remotes/origin/HEAD") {
                    let strip_prefix = if include_remote_name { "refs/remotes/" } else { "refs/remotes/origin/" };
                    if let Some(branch) = target.strip_prefix(strip_prefix) {
                        return Ok(Some(branch.into()));
                    }
                }

                let local_branch_exists = |branch: &str| refs.contains_key(format!("refs/heads/{branch}").as_str());

                if let Ok(default_branch) = git.run(&["config", "init.defaultBranch"]).await
                    && local_branch_exists(&default_branch)
                {
                    return Ok(Some(default_branch.into()));
                }

                if local_branch_exists("main") {
                    return Ok(Some("main".into()));
                }

                if local_branch_exists("master") {
                    return Ok(Some("master".into()));
                }

                Ok(None)
            })
            .boxed()
    }

    fn initial_graph_data(
        &self,
        log_source: LogSource,
        log_order: LogOrder,
        request_tx: Sender<Vec<Arc<InitialGraphCommitData>>>,
    ) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary();

        async move {
            let log_source_args = log_source.get_args();
            let mut git_log_command = vec!["log", GRAPH_COMMIT_FORMAT, log_order.as_arg()];
            git_log_command.extend(log_source_args.iter().map(|arg| arg.as_ref()));
            let mut command = git.build_command(&git_log_command);
            command.stdout(Stdio::piped());
            command.stderr(Stdio::piped());

            let mut child = command.spawn()?;
            let stdout = child.stdout.take().context("failed to get stdout")?;
            let stderr = child.stderr.take().context("failed to get stderr")?;
            let mut reader = BufReader::new(stdout);

            let mut line_buffer = String::new();
            let mut lines: Vec<String> = Vec::with_capacity(GRAPH_CHUNK_SIZE);

            loop {
                line_buffer.clear();
                let bytes_read = reader.read_line(&mut line_buffer).await?;

                if bytes_read == 0 {
                    if !lines.is_empty() {
                        let commits = parse_initial_graph_output(lines.iter().map(|s| s.as_str()));
                        if request_tx.send(commits).await.is_err() {
                            log::warn!("initial_graph_data: receiver dropped while sending commits");
                        }
                    }
                    break;
                }

                let line = line_buffer.trim_end_matches('\n').to_string();
                lines.push(line);

                if lines.len() >= GRAPH_CHUNK_SIZE {
                    let commits = parse_initial_graph_output(lines.iter().map(|s| s.as_str()));
                    if request_tx.send(commits).await.is_err() {
                        log::warn!("initial_graph_data: receiver dropped while streaming commits");
                        break;
                    }
                    lines.clear();
                }
            }

            let status = child.status().await?;
            if !status.success() {
                let mut stderr_output = String::new();
                BufReader::new(stderr).read_to_string(&mut stderr_output).await.log_err();

                if stderr_output.is_empty() {
                    anyhow::bail!("git log command failed with {}", status);
                } else {
                    anyhow::bail!("git log command failed with {}: {}", status, stderr_output);
                }
            }
            Ok(())
        }
        .boxed()
    }

    fn search_commits(
        &self,
        log_source: LogSource,
        search_args: SearchCommitArgs,
        request_tx: Sender<Oid>,
    ) -> BoxFuture<'_, Result<()>> {
        let git = self.git_binary();

        async move {
            let log_source_args = log_source.get_args();
            let grep_arg = commit_grep_arg(search_args.query.as_str());
            let mut args = vec!["log", SEARCH_COMMIT_FORMAT];
            let hash_query =
                commit_hash_search_query(search_args.query.as_str()).map(|query| query.to_ascii_lowercase());

            if hash_query.is_none() {
                args.push("--fixed-strings");

                if !search_args.case_sensitive {
                    args.push("--regexp-ignore-case");
                }

                args.push(&grep_arg);
            }

            args.extend(log_source_args.iter().map(|arg| arg.as_ref()));
            let mut command = git.build_command(&args);
            command.stdout(Stdio::piped());
            command.stderr(Stdio::null());

            let mut child = command.spawn()?;
            let stdout = child.stdout.take().context("failed to get stdout")?;
            let mut reader = BufReader::new(stdout);

            let mut line_buffer = String::new();

            loop {
                line_buffer.clear();
                let bytes_read = reader.read_line(&mut line_buffer).await?;

                if bytes_read == 0 {
                    break;
                }

                let sha = line_buffer.trim_end_matches('\n');
                if let Some(hash_query) = hash_query.as_ref()
                    && !sha.to_ascii_lowercase().starts_with(hash_query)
                {
                    continue;
                }

                if let Ok(oid) = Oid::from_str(sha)
                    && request_tx.send(oid).await.is_err()
                {
                    break;
                }
            }

            child.status().await?;
            Ok(())
        }
        .boxed()
    }

    fn commit_authors(&self) -> BoxFuture<'_, Result<CommitAuthors>> {
        let git = self.git_binary();
        async move {
            let source = LogSource::All.get_args();
            let mut args = vec!["log", AUTHOR_FORMAT];
            args.extend(source.iter().map(|arg| arg.as_ref()));
            // Without a configured name and address this fails, and nobody is "me".
            let me = async {
                let ident = git.run(&["var", "GIT_AUTHOR_IDENT"]).await.ok()?;
                let ident = ident.rsplit_once('>')?.0.to_string() + ">";
                Author::parse(&git.run(&["check-mailmap", &ident]).await.ok()?)
            };
            let (log, me) = futures::future::join(git.run_raw(&args), me).await;
            Ok(CommitAuthors::parse(&log?, me))
        }
        .boxed()
    }

    fn file_history_changed_files(
        &self,
        paths: Vec<RepoPath>,
        commit_limit: usize,
    ) -> BoxFuture<'_, Result<Vec<FileHistoryChangedFileSets>>> {
        let git = self.git_binary();
        let shallow_file_path = self.common_dir.join("shallow");

        async move {
            if paths.is_empty() {
                return Ok(Vec::new());
            }

            if commit_limit == 0 {
                return Ok(vec![FileHistoryChangedFileSets::default(); paths.len()]);
            }

            let max_count_arg = format!("--max-count={commit_limit}");
            let mut args = [
                "log",
                max_count_arg.as_str(),
                "--full-diff",
                "--no-renames",
                "--name-only",
                "-z",
                "--format=%x1e%H",
                "--",
            ]
            .map(OsString::from)
            .to_vec();
            args.extend(paths.iter().map(|path| OsString::from(path.as_unix_str())));

            let output = git.build_command(&args).output().await?;
            anyhow::ensure!(output.status.success(), "git log failed:\n{}", String::from_utf8_lossy(&output.stderr));

            let shallow_boundary_oids = read_shallow_file(&shallow_file_path)
                .await?
                .map(|contents| contents.lines().map(|line| line.trim().to_string()).collect::<HashSet<_>>())
                .unwrap_or_default();

            let stdout = String::from_utf8_lossy(&output.stdout);
            Ok(parse_file_history_changed_files_output(&stdout, &paths, &shallow_boundary_oids))
        }
        .boxed()
    }

    fn commit_data_reader(&self) -> Result<CommitDataReader> {
        let git_binary = self.git_binary();

        let (request_tx, request_rx) = async_channel::bounded::<CommitDataRequest>(64);

        let task = self.executor.spawn(async move {
            if let Err(error) = run_commit_data_reader(git_binary, request_rx).await {
                log::error!("commit data reader failed: {error:?}");
            }
        });

        Ok(CommitDataReader { request_tx, _task: task })
    }
}

async fn run_commit_data_reader(git: GitBinary, request_rx: async_channel::Receiver<CommitDataRequest>) -> Result<()> {
    let mut process = git
        .build_command(&["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting git cat-file --batch process")?;

    let mut stdin = BufWriter::new(process.stdin.take().context("no stdin")?);
    let mut stdout = BufReader::new(process.stdout.take().context("no stdout")?);

    const MAX_BATCH_SIZE: usize = 64;

    while let Ok(first_request) = request_rx.recv().await {
        let mut pending_requests = vec![first_request];

        while pending_requests.len() < MAX_BATCH_SIZE {
            match request_rx.try_recv() {
                Ok(request) => pending_requests.push(request),
                Err(_) => break,
            }
        }

        for request in &pending_requests {
            stdin.write_all(request.sha.to_string().as_bytes()).await?;
            stdin.write_all(b"\n").await?;
        }
        stdin.flush().await?;

        for request in pending_requests {
            let result = read_single_commit_response(&mut stdout, &request.sha).await;
            request.response_tx.send(result).ok();
        }
    }

    drop(stdin);
    process.kill().ok();

    Ok(())
}

async fn read_single_commit_response<R: AsyncBufRead + Unpin>(stdout: &mut R, sha: &Oid) -> Result<CommitData> {
    let mut header_bytes = Vec::new();
    stdout.read_until(b'\n', &mut header_bytes).await?;
    let header_line = String::from_utf8_lossy(&header_bytes);

    let parts: Vec<&str> = header_line.trim().split(' ').collect();
    if parts.len() < 3 {
        bail!("invalid cat-file header: {header_line}");
    }

    let object_type = parts[1];
    if object_type == "missing" {
        bail!("object not found: {}", sha);
    }

    if object_type != "commit" {
        bail!("expected commit object, got {object_type}");
    }

    let size: usize = parts[2].parse().with_context(|| format!("invalid object size: {}", parts[2]))?;

    let mut content = vec![0u8; size];
    stdout.read_exact(&mut content).await?;

    let mut newline = [0u8; 1];
    stdout.read_exact(&mut newline).await?;

    let content_str = String::from_utf8_lossy(&content);
    parse_cat_file_commit(*sha, &content_str).ok_or_else(|| anyhow!("failed to parse commit {}", sha))
}

fn parse_file_history_changed_files_output(
    output: &str,
    queried_paths: &[RepoPath],
    shallow_boundary_oids: &HashSet<String>,
) -> Vec<FileHistoryChangedFileSets> {
    let mut histories = vec![FileHistoryChangedFileSets::default(); queried_paths.len()];

    for record in output.split('\x1e') {
        let mut fields = record.split('\0');
        let sha = fields.next().unwrap_or_default().trim();
        if shallow_boundary_oids.contains(sha) {
            continue;
        }
        let changed_files = fields
            .filter_map(|field| {
                let path = field.trim_start_matches('\n');
                if path.is_empty() {
                    return None;
                }
                RepoPath::new(path).ok()
            })
            .collect::<BTreeSet<_>>();

        if changed_files.is_empty() {
            continue;
        }

        let file_set = changed_files.iter().cloned().collect::<Vec<_>>();
        for (index, queried_path) in queried_paths.iter().enumerate() {
            if changed_files.contains(queried_path) {
                histories[index].file_sets.push(file_set.clone());
            }
        }
    }

    histories
}

fn parse_initial_graph_output<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<Arc<InitialGraphCommitData>> {
    lines
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            // Format: "SHA\x00PARENT1 PARENT2...\x00REF1, REF2, ..."
            let mut parts = line.split('\x00');

            let sha = Oid::from_str(parts.next()?).ok()?;
            let parents_str = parts.next()?;
            let parents = parents_str.split_whitespace().filter_map(|p| Oid::from_str(p).ok()).collect();

            let ref_names_str = parts.next().unwrap_or("");
            let ref_names = if ref_names_str.is_empty() {
                Vec::new()
            } else {
                ref_names_str
                    .split(", ")
                    .filter(|decoration| *decoration != "grafted" && *decoration != "replaced")
                    .map(|s| SharedString::from(s.to_string()))
                    .collect()
            };

            Some(Arc::new(InitialGraphCommitData { sha, parents, ref_names, links: None }))
        })
        .collect()
}

fn git_status_args(path_prefixes: &[RepoPath]) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("status"),
        OsString::from("--porcelain=v1"),
        OsString::from("--untracked-files=all"),
        OsString::from("--no-renames"),
        OsString::from("-z"),
        OsString::from("--"),
    ];
    args.extend(path_prefixes.iter().map(|path_prefix| {
        if path_prefix.is_empty() { Path::new(".").into() } else { path_prefix.as_std_path().into() }
    }));
    args
}

/// `git diff` arguments for a patch `git apply` can always read back, whatever
/// the user's diff config (prefixes, colour, external tools, textconv, renames).
/// `no_index` diffs an untracked file against `/dev/null`; both are followed by paths.
fn patch_diff_args(no_index: bool) -> Vec<&'static str> {
    let mut args = vec![
        "-c",
        "core.quotePath=false",
        "diff",
        "--binary",
        "--full-index",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--no-relative",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ];
    if no_index {
        args.extend(["--no-index", "--"]);
    } else {
        args.extend(["HEAD", "--"]);
    }
    args
}

/// `git apply` arguments, followed by the patch file. Text before the first
/// `diff --git` line (a shelf's header) is skipped by git.
fn apply_patch_args(reverse: bool) -> Vec<&'static str> {
    let mut args = vec!["apply", "--binary", "--whitespace=nowarn"];
    if reverse {
        args.push("--reverse");
    }
    args
}

#[derive(Clone)]
pub(crate) struct GitBinary {
    git_binary_path: PathBuf,
    working_directory: PathBuf,
    envs: FxHashMap<String, String>,
}

impl GitBinary {
    pub(crate) fn new(git_binary_path: PathBuf, working_directory: PathBuf) -> Self {
        Self { git_binary_path, working_directory, envs: FxHashMap::default() }
    }

    fn envs(mut self, envs: FxHashMap<String, String>) -> Self {
        self.envs = envs;
        self
    }

    pub async fn run<S>(&self, args: &[S]) -> Result<String>
    where
        S: AsRef<OsStr>,
    {
        let mut stdout = self.run_raw(args).await?;
        if stdout.ends_with('\n') {
            stdout.pop();
        }
        Ok(stdout)
    }

    /// Returns the result of the command without trimming the trailing newline.
    pub async fn run_raw<S>(&self, args: &[S]) -> Result<String>
    where
        S: AsRef<OsStr>,
    {
        let mut command = self.build_command(args);
        let output = command.output().await?;
        anyhow::ensure!(
            output.status.success(),
            GitBinaryCommandError {
                stdout: String::from_utf8_lossy(&output.stdout).to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).to_string(),
                status: output.status,
            }
        );
        Ok(String::from_utf8(output.stdout)?)
    }

    #[allow(clippy::disallowed_methods)]
    pub(crate) fn build_command<S>(&self, args: &[S]) -> Command
    where
        S: AsRef<OsStr>,
    {
        let mut command = new_command(&self.git_binary_path);
        command.current_dir(&self.working_directory);
        // Disabled to stop malicious actors from running arbitrary commands via fsmonitor hooks
        command.args(["-c", "core.fsmonitor=false"]);
        // Prepended signature lines would corrupt our --format parsers.
        command.args(["-c", "log.showSignature=false"]);
        command.arg("--no-optional-locks");
        // Internal commands must be non-interactive so background tasks never block on user input.
        command.arg("--no-pager");

        command.args(args);

        command.envs(&self.envs);
        command
    }
}

#[derive(Error, Debug)]
#[error("Git command failed:\n{stdout}{stderr}\n")]
struct GitBinaryCommandError {
    stdout: String,
    stderr: String,
    status: ExitStatus,
}

/// Always rebase, and let git stash and reapply uncommitted changes itself so
/// a mid-rebase stop keeps track of them.
const PULL_ARGS: &[&str] = &["pull", "--rebase", "--autostash"];

async fn run_git_command(
    git: GitBinary,
    env: Arc<FxHashMap<String, String>>,
    mut command: Command,
) -> Result<RemoteCommandOutput> {
    let git = git.envs((*env).clone());
    // GPG can launch pinentry independently of Git, including while rebasing.
    // Allow cached/unprotected keys, but fail when a passphrase is needed.
    let signing_dir = tempfile::Builder::new().prefix("ed-git-signing").tempdir()?;
    let config_count = env
        .get("GIT_CONFIG_COUNT")
        .cloned()
        .or_else(|| env::var("GIT_CONFIG_COUNT").ok())
        .unwrap_or_else(|| "0".to_string())
        .parse::<usize>()
        .context("Invalid GIT_CONFIG_COUNT")?;
    for (offset, (key, default_program)) in
        [("gpg.openpgp.program", "gpg"), ("gpg.x509.program", "gpgsm")].into_iter().enumerate()
    {
        let program = match git.run(&["config", "--get", key]).await {
            Ok(program) => program,
            Err(_) if key == "gpg.openpgp.program" => {
                git.run(&["config", "--get", "gpg.program"]).await.unwrap_or_else(|_| default_program.to_string())
            }
            Err(_) => default_program.to_string(),
        };
        let program = ShellKind::Posix.try_quote(&program).context("Failed to quote signing program")?;
        let wrapper = signing_dir.path().join(default_program);
        async_macos::fs::write(&wrapper, format!("#!/bin/sh\nexec {program} --batch --pinentry-mode error \"$@\"\n"))
            .await?;
        util::fs::make_file_executable(&wrapper).await?;
        let index = config_count + offset;
        command.env(format!("GIT_CONFIG_KEY_{index}"), key).env(format!("GIT_CONFIG_VALUE_{index}"), &wrapper);
    }
    command.env("GIT_CONFIG_COUNT", (config_count + 2).to_string());
    // Override inherited prompt helpers as well as terminal input.
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/false")
        .env("SSH_ASKPASS", "/usr/bin/false")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null());
    let output = command.output().await?;
    anyhow::ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    Ok(RemoteCommandOutput {
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    })
}

#[derive(Clone, Ord, Hash, PartialOrd, Eq, PartialEq)]
pub struct RepoPath(Arc<RelPath>);

impl fmt::Debug for RepoPath {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl RepoPath {
    pub fn new<S: AsRef<str> + ?Sized>(s: &S) -> Result<Self> {
        let rel_path = RelPath::from_unix_str(s.as_ref())?;
        Ok(Self::from_rel_path(rel_path))
    }

    pub fn from_rel_path(path: &RelPath) -> RepoPath {
        Self(Arc::from(path))
    }

    pub fn as_std_path(&self) -> &Path {
        if self.is_empty() { Path::new(".") } else { self.0.as_std_path() }
    }
}

impl AsRef<Arc<RelPath>> for RepoPath {
    fn as_ref(&self) -> &Arc<RelPath> {
        &self.0
    }
}

impl Deref for RepoPath {
    type Target = RelPath;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

fn parse_branch_input(input: &str) -> Result<Vec<Branch>> {
    let mut branches = Vec::new();
    for line in input.split('\n') {
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split('\x00');
        let Some(head) = fields.next() else {
            continue;
        };
        let Some(head_sha) = fields.next().map(|f| f.to_string().into()) else {
            continue;
        };
        let Some(parent_sha) = fields.next().map(|f| f.to_string()) else {
            continue;
        };
        let Some(ref_name) = fields.next().map(|f| f.to_string().into()) else {
            continue;
        };
        let Some(upstream_name) = fields.next().map(|f| f.to_string()) else {
            continue;
        };
        let Some(upstream_tracking) = fields.next().and_then(|f| parse_upstream_track(f).ok()) else {
            continue;
        };
        let Some(commiterdate) = fields.next().and_then(|f| f.parse::<i64>().ok()) else {
            continue;
        };
        let Some(author_name) = fields.next().map(|f| f.to_string().into()) else {
            continue;
        };
        let Some(subject) = fields.next().map(|f| f.to_string().into()) else {
            continue;
        };

        branches.push(Branch {
            is_head: head == "*",
            ref_name,
            most_recent_commit: Some(CommitSummary {
                sha: head_sha,
                subject,
                commit_timestamp: commiterdate,
                author_name,
                has_parent: !parent_sha.is_empty(),
            }),
            upstream: if upstream_name.is_empty() {
                None
            } else {
                Some(Upstream { ref_name: upstream_name.into(), tracking: upstream_tracking })
            },
        })
    }

    Ok(branches)
}

fn format_branch_scan_error(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().replace('\n', " ");
    if stderr.is_empty() { format!("git for-each-ref exited with {}", output.status) } else { stderr }
}

fn parse_upstream_track(upstream_track: &str) -> Result<UpstreamTracking> {
    if upstream_track.is_empty() {
        return Ok(UpstreamTracking::Tracked(UpstreamTrackingStatus { ahead: 0, behind: 0 }));
    }

    let upstream_track = upstream_track.strip_prefix("[").context("missing [")?;
    let upstream_track = upstream_track.strip_suffix("]").context("missing [")?;
    let mut ahead: u32 = 0;
    let mut behind: u32 = 0;
    for component in upstream_track.split(", ") {
        if component == "gone" {
            return Ok(UpstreamTracking::Gone);
        }
        if let Some(ahead_num) = component.strip_prefix("ahead ") {
            ahead = ahead_num.parse::<u32>()?;
        }
        if let Some(behind_num) = component.strip_prefix("behind ") {
            behind = behind_num.parse::<u32>()?;
        }
    }
    Ok(UpstreamTracking::Tracked(UpstreamTrackingStatus { ahead, behind }))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::PathBuf;

    use futures::executor::block_on;

    use super::GitBinary;
    use super::PULL_ARGS;
    use super::RebaseAction;

    fn command_args(args: &[&str]) -> Vec<String> {
        let git = GitBinary::new(PathBuf::from("git"), PathBuf::from("/repo"));
        let command = git.build_command(args);
        command.get_args().map(OsStr::to_string_lossy).map(String::from).collect()
    }

    #[test]
    fn commit_range_diff_args_compare_two_trees() {
        assert_eq!(
            super::commit_range_diff_args("base", "head"),
            ["diff-tree", "-r", "-z", "--no-renames", "--raw", "--no-abbrev", "base", "head"]
        );
    }

    #[test]
    fn parse_rev_list_keeps_order_and_skips_other_lines() {
        let newer = "1111111111111111111111111111111111111111";
        let older = "2222222222222222222222222222222222222222";
        let commits = super::parse_rev_list(&format!("{newer}\nnot a sha\n{older}\n"));
        assert_eq!(commits, [newer.parse().unwrap(), older.parse().unwrap()]);
        assert!(super::parse_rev_list("").is_empty());
    }

    /// A repository with commits `one`, `two`, `three` on `main` and `other` branched off `one`.
    struct TestRepo {
        dir: tempfile::TempDir,
    }

    impl TestRepo {
        fn new() -> Self {
            let repo = Self { dir: tempfile::tempdir().unwrap() };
            repo.git(&["init", "-q", "-b", "main"]);
            repo.commit("one", "a.txt", "1\n");
            repo.git(&["branch", "other"]);
            repo.commit("two", "a.txt", "2\n");
            repo.commit("three", "b.txt", "3\n");
            repo.git(&["switch", "-q", "other"]);
            repo.commit("other", "c.txt", "4\n");
            repo
        }

        fn binary(&self) -> GitBinary {
            GitBinary::new(PathBuf::from("git"), self.dir.path().to_owned())
        }

        fn git(&self, args: &[&str]) -> String {
            let config = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
            block_on(self.binary().run(&[&config[..], args].concat())).unwrap()
        }

        fn commit(&self, message: &str, file: &str, content: &str) {
            std::fs::write(self.dir.path().join(file), content).unwrap();
            self.git(&["add", "."]);
            self.git(&["commit", "-q", "-m", message]);
        }
    }

    #[test]
    fn nearest_branch_args_name_branches_only() {
        let args = super::nearest_branch_args("abc");
        assert_eq!(args[0], "name-rev");
        assert_eq!(args[6], "abc");
        assert!(args.contains(&"--refs=refs/heads/*") && args.contains(&"--refs=refs/remotes/*"));
        assert!(args.contains(&"--exclude=refs/remotes/*/HEAD"));
    }

    #[test]
    fn parse_name_rev_drops_the_remotes_prefix() {
        assert_eq!(super::parse_name_rev("remotes/gpui/main~3\n").as_deref(), Some("gpui/main~3"));
        assert_eq!(super::parse_name_rev("main\n").as_deref(), Some("main"));
        assert_eq!(super::parse_name_rev("undefined\n"), None);
        assert_eq!(super::parse_name_rev(""), None);
    }

    #[test]
    fn load_nearest_branch_counts_from_the_closest_branch() {
        let repo = TestRepo::new();
        let nearest =
            |commit: &str| block_on(super::load_nearest_branch(&repo.binary(), &repo.git(&["rev-parse", commit])));
        assert_eq!(nearest("main").unwrap().as_deref(), Some("main"));
        assert_eq!(nearest("main~1").unwrap().as_deref(), Some("main~1"));

        // A commit no branch reaches has no name.
        repo.git(&["switch", "-q", "--detach"]);
        repo.commit("detached", "d.txt", "5\n");
        assert_eq!(nearest("HEAD").unwrap(), None);
    }

    #[test]
    fn parse_branch_names_puts_local_branches_first() {
        let refs = "refs/heads/a/b\nrefs/heads/main\nrefs/remotes/origin/HEAD\nrefs/remotes/origin/main\n";
        assert_eq!(super::parse_branch_names(refs), ["a/b", "main", "origin/main"]);
        assert!(super::parse_branch_names("").is_empty());
    }

    #[test]
    fn load_branches_containing_lists_every_branch_a_commit_is_on() {
        let repo = TestRepo::new();
        let branches = |commit: &str| {
            block_on(super::load_branches_containing(&repo.binary(), &repo.git(&["rev-parse", commit]))).unwrap()
        };
        repo.git(&["branch", "older", "main~1"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "main"]);
        repo.git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        assert_eq!(branches("main"), ["main", "origin/main"]);
        assert_eq!(branches("main~1"), ["main", "older", "origin/main"]);

        repo.git(&["switch", "-q", "--detach"]);
        repo.commit("detached", "d.txt", "5\n");
        assert!(branches("HEAD").is_empty());
        block_on(super::load_branches_containing(&repo.binary(), "missing")).unwrap_err();
    }

    #[test]
    fn parse_last_update_finds_the_newest_pull() {
        let reflog = "main@{50}\0commit: x\nmain@{40}\0pull --rebase --autostash origin: Fast-forward\n\
                      main@{30}\0merge origin/main: Fast-forward\nmain@{10}\0clone: from u\n";
        assert_eq!(super::parse_last_update(reflog, "origin/main"), Some(40));
        let merged = "main@{30}\0merge topic: Fast-forward\nmain@{20}\0merge origin/main: Fast-forward\n";
        assert_eq!(super::parse_last_update(merged, "origin/main"), Some(20));
        let fetched = "main@{30}\0fetch . origin/main:main: fast-forward\nmain@{20}\0pull: Fast-forward\n";
        assert_eq!(super::parse_last_update(fetched, "origin/main"), Some(30));
        // Never updated: since it was created.
        assert_eq!(super::parse_last_update("main@{50}\0commit: x\nmain@{10}\0clone: from u\n", "o/m"), Some(10));
        assert_eq!(super::parse_last_update("", "origin/main"), None);
    }

    #[test]
    fn branch_before_pull_and_the_commits_it_brings() {
        let repo = TestRepo::new();
        let before = block_on(super::load_branch_before_pull(&repo.binary(), "other", "main")).unwrap();
        assert_eq!(before.head.to_string(), repo.git(&["rev-parse", "other"]));
        assert!(before.updated_at.is_some());

        let between = |newer: &str| block_on(super::load_commits_between(&repo.binary(), before.head, newer)).unwrap();
        let expected: Vec<String> = repo.git(&["rev-list", "main", "^other"]).lines().map(String::from).collect();
        assert_eq!(expected.len(), 2);
        assert_eq!(between("main").iter().map(ToString::to_string).collect::<Vec<_>>(), expected);
        assert_eq!(between("other"), []);
        block_on(super::load_branch_before_pull(&repo.binary(), "missing", "main")).unwrap_err();
    }

    #[test]
    fn update_branch_fast_forwards_to_the_upstream_of_another_name() {
        let remote = TestRepo::new();
        let repo = TestRepo::new();
        repo.git(&["remote", "add", "origin", &remote.dir.path().to_string_lossy()]);
        repo.git(&["fetch", "-q", "origin"]);
        repo.git(&["branch", "hotfix", "origin/other"]);
        repo.git(&["branch", "-q", "--set-upstream-to=origin/other", "hotfix"]);
        repo.git(&["switch", "-q", "main"]);
        let update = |branch: &str, upstream: &str| {
            block_on(super::update_branch(repo.binary(), super::Arc::default(), branch, "origin", upstream))
        };
        let sha = |repo: &TestRepo, revision: &str| repo.git(&["rev-parse", revision]);
        let main = sha(&repo, "main");

        remote.commit("remote", "d.txt", "5\n");
        update("hotfix", "origin/other").unwrap();
        assert_eq!(sha(&repo, "hotfix"), sha(&remote, "other"));
        assert_eq!(sha(&repo, "main"), main);
        let before = block_on(super::load_branch_before_pull(&repo.binary(), "hotfix", "origin/other")).unwrap();
        assert!(before.updated_at.is_some());

        // Ahead only: nothing new, and its own commit stays.
        repo.git(&["switch", "-q", "hotfix"]);
        repo.commit("local", "e.txt", "6\n");
        repo.git(&["switch", "-q", "main"]);
        let local = sha(&repo, "hotfix");
        update("hotfix", "origin/other").unwrap();
        assert_eq!(sha(&repo, "hotfix"), local);

        remote.commit("remote 2", "d.txt", "7\n");
        let error = update("hotfix", "origin/other").unwrap_err().to_string();
        assert!(error.contains("'hotfix' has commits that are not in origin/other"), "{error}");
        assert_eq!(sha(&repo, "hotfix"), local);

        // No upstream, and no branch of that name on the remote.
        repo.git(&["branch", "local-only"]);
        update("local-only", "origin/local-only").unwrap_err();
    }

    #[test]
    fn range_log_source_args() {
        let oid = |byte| super::Oid::from_bytes(&[byte; 20]).unwrap();
        let range = super::LogSource::Range { older: oid(1), newer: oid(2) };
        assert_eq!(range.get_args(), [format!("{}..{}", oid(1), oid(2)), "--".to_string()]);
    }

    #[test]
    fn load_range_diff_sums_up_the_commits_between_two() {
        let repo = TestRepo::new();
        let sha = |revision: &str| repo.git(&["rev-parse", revision]);
        let load = |older: &str, newer: &str| {
            let range = block_on(super::load_range_diff(&repo.binary(), &sha(older), &sha(newer), &[])).unwrap();
            let text = |content: Option<Vec<u8>>| content.map(|content| String::from_utf8(content).unwrap());
            let files: Vec<_> = range
                .diff
                .files
                .into_iter()
                .map(|file| (file.path.as_unix_str().to_owned(), text(file.old_content), text(file.new_content)))
                .collect();
            (range.commits, range.is_compare, files)
        };
        let oid = |revision: &str| sha(revision).parse::<crate::Oid>().unwrap();
        let file = |path: &str, old: Option<&str>, new: Option<&str>| {
            (path.to_owned(), old.map(str::to_owned), new.map(str::to_owned))
        };

        // From before the older commit, so its own change is included.
        let (commits, is_compare, files) = load("main~1", "main");
        assert_eq!((commits, is_compare), (vec![oid("main"), oid("main~1")], false));
        assert_eq!(files, [file("a.txt", Some("1\n"), Some("2\n")), file("b.txt", None, Some("3\n"))]);

        // The root commit has no parent: everything is added.
        let (commits, _, files) = load("main~2", "main");
        assert_eq!(commits.len(), 3);
        assert_eq!(files, [file("a.txt", None, Some("2\n")), file("b.txt", None, Some("3\n"))]);

        // Commits of two branches are compared tree to tree.
        let (commits, is_compare, files) = load("other", "main");
        assert_eq!((commits, is_compare), (vec![oid("main"), oid("other")], true));
        assert_eq!(
            files,
            [
                file("a.txt", Some("1\n"), Some("2\n")),
                file("b.txt", None, Some("3\n")),
                file("c.txt", Some("4\n"), None)
            ]
        );
    }

    #[test]
    fn leaves_out_commits_of_the_range() {
        let [a, b, c] = ['a', 'b', 'c'].map(|digit| digit.to_string().repeat(40).parse::<super::Oid>().unwrap());
        assert!(!super::leaves_out_commits(&[a, b], &[]));
        assert!(!super::leaves_out_commits(&[a, b], &[b, a]));
        assert!(super::leaves_out_commits(&[a, b, c], &[a, c]));
        // As many, but one of them on another branch.
        assert!(super::leaves_out_commits(&[a, b], &[a, c]));
    }

    /// Commits of two people on the same lines, a merge, a file added and deleted, and a root commit.
    #[test]
    fn load_range_diff_of_picked_commits_leaves_out_the_others() {
        let repo = TestRepo::new();
        repo.git(&["switch", "-q", "main"]);
        let mut commits = std::collections::HashMap::new();
        let mut commit = |name: &'static str, file: &str, content: &str| {
            repo.commit(name, file, content);
            commits.insert(name, repo.git(&["rev-parse", "HEAD"]));
        };
        commit("mine 1", "f.txt", "one\nmine\n");
        commit("mine 2", "f.txt", "one\nmine\nmine 2\n");
        commit("theirs", "f.txt", "one\nmine\ntheirs\nmine 2\n");
        commit("mine 3", "f.txt", "one\ntheirs\nmine 2\n");
        commit("add", "gone.txt", "x\n");
        commit("theirs 2", "b.txt", "theirs\n");
        std::fs::remove_file(repo.dir.path().join("gone.txt")).unwrap();
        commit("delete", "g.txt", "mine\n");
        commits.insert("root", repo.git(&["rev-parse", "main~9"]));
        let pick = |names: &[&str]| {
            let picked: Vec<super::Oid> = names.iter().map(|name| commits[name].parse().unwrap()).collect();
            let (newer, older) = (commits[names[0]].as_str(), commits[names[names.len() - 1]].as_str());
            let range = block_on(super::load_range_diff(&repo.binary(), older, newer, &picked)).unwrap();
            assert_eq!(range.commits, picked);
            assert!(!range.is_compare);
            let text = |content: Option<Vec<u8>>| content.map_or("-".into(), |it| String::from_utf8(it).unwrap());
            let files: Vec<String> = range
                .diff
                .files
                .into_iter()
                .map(|file| {
                    let count = file.versions.map_or(0, |versions| versions.commits.len());
                    format!(
                        "{} {count}: {} > {}",
                        file.path.as_unix_str(),
                        text(file.old_content),
                        text(file.new_content)
                    )
                    .replace('\n', "|")
                })
                .collect();
            (range.has_gaps, files)
        };

        // Nothing between them: the plain range.
        assert_eq!(pick(&["mine 2", "mine 1"]), (false, vec!["f.txt 0: - > one|mine|mine 2|".to_string()]));
        // Another commit changed the file in between: in two parts, without its line as a change.
        let first = "f.txt 2: - > one|mine|mine 2|".to_string();
        let second = "f.txt 1: one|mine|theirs|mine 2| > one|theirs|mine 2|".to_string();
        assert_eq!(pick(&["mine 3", "mine 2", "mine 1"]), (true, vec![first, second]));
        // A file added and deleted again is gone, and what others did in between isn't there.
        assert_eq!(pick(&["delete", "add"]), (true, vec!["g.txt 1: - > mine|".to_string()]));
        // The root commit adds its files.
        let root = "a.txt 1: - > 1|".to_string();
        assert_eq!(pick(&["delete", "add", "root"]), (true, vec![root, "g.txt 1: - > mine|".to_string()]));
    }

    #[test]
    fn load_range_diff_of_picked_merges_shows_only_what_they_changed() {
        let repo = TestRepo::new();
        let lines = |changed: &[(usize, &str)]| -> String {
            (0..9).map(|ix| changed.iter().find(|(row, _)| *row == ix).map_or("=\n", |(_, line)| line)).collect()
        };
        repo.git(&["switch", "-q", "main"]);
        repo.commit("base", "f.txt", &lines(&[]));
        repo.git(&["switch", "-q", "-c", "side"]);
        repo.commit("side", "f.txt", &lines(&[(8, "side\n")]));
        repo.commit("side 2", "side.txt", "side\n");
        repo.git(&["switch", "-q", "main"]);
        repo.commit("mine", "f.txt", &lines(&[(0, "mine\n")]));
        // Git merges the two changes of the file by itself.
        repo.git(&["merge", "-q", "-m", "clean", "side"]);
        let clean = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["switch", "-q", "-c", "side3"]);
        repo.commit("side 3", "f.txt", &lines(&[(0, "side 3\n"), (8, "side\n")]));
        repo.git(&["switch", "-q", "main"]);
        repo.commit("mine 2", "f.txt", &lines(&[(0, "mine 2\n"), (8, "side\n")]));
        let mine = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["merge", "-q", "-s", "ours", "--no-commit", "side3"]);
        repo.commit("resolved", "f.txt", &lines(&[(0, "both\n"), (8, "side\n")]));
        let resolved = repo.git(&["rev-parse", "HEAD"]);

        let pick = |newer: &str, older: &str| {
            let picked = [newer, older].map(|sha| sha.parse().unwrap());
            let range = block_on(super::load_range_diff(&repo.binary(), older, newer, &picked)).unwrap();
            assert!(range.has_gaps);
            range.diff.files
        };
        let root = repo.git(&["rev-parse", "main~7"]);
        // What came from the branch is that branch's: nothing of the merge itself is left.
        let files = pick(&clean, &root);
        assert_eq!(files.iter().map(|file| file.path.as_unix_str()).collect::<Vec<_>>(), ["a.txt"]);
        let files = pick(&resolved, &mine);
        let [file] = files.as_slice() else { panic!("{files:?}") };
        let versions = file.versions.as_ref().unwrap();
        assert!(versions.has_merge);
        assert_eq!((versions.oldest().to_string(), versions.newest().to_string()), (mine, resolved));
    }

    #[test]
    fn commit_grep_arg_keeps_option_like_queries_in_one_argument() {
        assert_eq!(super::commit_grep_arg("fix"), "--grep=fix");
        assert_eq!(super::commit_grep_arg("-q"), "--grep=-q");
        assert_eq!(super::commit_grep_arg("--"), "--grep=--");
    }

    #[test]
    fn test_build_command_keeps_user_git_config() {
        let args = command_args(&["commit", "-m", "msg"]);
        assert!(!args.iter().any(|arg| arg.starts_with("core.hooksPath") || arg.starts_with("credential.helper")));
        assert_eq!(args[args.len() - 3..], ["commit", "-m", "msg"]);

        let args = command_args(&["diff", "HEAD"]);
        assert!(!args.iter().any(|arg| arg == "--no-ext-diff"));
        assert_eq!(args[args.len() - 2..], ["diff", "HEAD"]);
    }

    #[test]
    fn test_rebase_action() {
        assert_eq!(RebaseAction::Continue.flag(), "--continue");
        assert_eq!(RebaseAction::Abort.flag(), "--abort");
        assert_eq!(RebaseAction::Continue.name(), "rebase continue");
        assert_eq!(RebaseAction::Abort.name(), "rebase abort");
    }

    /// Runs git in `dir` with `args` and returns its output, as `GitBinary` would.
    #[allow(clippy::disallowed_methods)]
    fn git(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
        std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@e", "-c", "diff.noprefix=true", "-c", "color.ui=always"])
            .args(args)
            .output()
            .unwrap()
    }

    #[test]
    fn test_patch_args_round_trip_shelf() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("modified.txt"), "a\n").unwrap();
        std::fs::write(root.join("deleted.txt"), "d\n").unwrap();
        std::fs::write(root.join("image.bin"), [0u8, 1, 2, 255]).unwrap();
        git(root, &["init", "-q"]);
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "init"]);

        std::fs::write(root.join("modified.txt"), "a\nb\n").unwrap();
        git(root, &["add", "modified.txt"]);
        std::fs::write(root.join("modified.txt"), "a\nb\nc\n").unwrap();
        std::fs::remove_file(root.join("deleted.txt")).unwrap();
        std::fs::write(root.join("image.bin"), [9u8, 0, 8]).unwrap();
        std::fs::write(root.join("staged new.txt"), "s\n").unwrap();
        git(root, &["add", "staged new.txt"]);
        std::fs::write(root.join("untracked.txt"), "u\n").unwrap();

        let tracked = ["modified.txt", "deleted.txt", "image.bin", "staged new.txt"];
        let mut patch = String::from("Subject: --- not a diff\n\n");
        let mut args = super::patch_diff_args(false);
        args.extend(tracked);
        let output = git(root, &args);
        assert!(output.status.success());
        patch.push_str(&String::from_utf8(output.stdout).unwrap());
        let mut args = super::patch_diff_args(true);
        args.extend(["/dev/null", "untracked.txt"]);
        let output = git(root, &args);
        assert_eq!(output.status.code(), Some(1));
        patch.push_str(&String::from_utf8(output.stdout).unwrap());
        let patch_file = dir.path().join(".git/shelved.patch");
        std::fs::write(&patch_file, patch).unwrap();

        let mut args = super::apply_patch_args(true);
        args.push(patch_file.to_str().unwrap());
        assert!(git(root, &args).status.success());
        let mut args = vec!["reset", "--quiet", "--"];
        args.extend(tracked);
        assert!(git(root, &args).status.success());
        assert_eq!(git(root, &["status", "--porcelain"]).stdout, b"");

        let mut args = super::apply_patch_args(false);
        args.push(patch_file.to_str().unwrap());
        assert!(git(root, &args).status.success());
        assert_eq!(std::fs::read_to_string(root.join("modified.txt")).unwrap(), "a\nb\nc\n");
        assert!(!root.join("deleted.txt").exists());
        assert_eq!(std::fs::read(root.join("image.bin")).unwrap(), [9u8, 0, 8]);
        assert_eq!(std::fs::read_to_string(root.join("staged new.txt")).unwrap(), "s\n");
        assert_eq!(std::fs::read_to_string(root.join("untracked.txt")).unwrap(), "u\n");
    }

    #[test]
    fn test_pull_rebases_with_autostash() {
        let args = command_args(PULL_ARGS);
        assert_eq!(args[args.len() - 3..], ["pull", "--rebase", "--autostash"]);
    }
}
