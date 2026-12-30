use std::iter;
use std::str::FromStr;

use anyhow::Context as _;
use anyhow::Result;
use gpui::SharedString;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use crate::Oid;
use crate::picked_commits::FileVersions;
use crate::repository::GitBinary;
use crate::status::StatusCode;

#[derive(Clone, Debug, Default)]
pub struct ParsedCommitMessage {
    pub message: SharedString,
}

pub(crate) async fn get_messages(git: &GitBinary, shas: &[Oid]) -> Result<FxHashMap<Oid, String>> {
    if shas.is_empty() {
        return Ok(FxHashMap::default());
    }

    let output = { get_messages_impl(git, shas).await? };

    Ok(shas.iter().copied().zip(output).collect::<FxHashMap<Oid, String>>())
}

pub(crate) async fn get_tag_names(git: &GitBinary, shas: &[Oid]) -> Result<FxHashMap<Oid, Vec<String>>> {
    if shas.is_empty() {
        return Ok(FxHashMap::default());
    }

    let output = git
        .build_command(&[
            "for-each-ref",
            "refs/tags",
            "--sort=-creatordate",
            "--format=%(objectname)%00%(*objectname)%00%(refname:short)",
        ])
        .output()
        .await
        .context("starting git for-each-ref process")?;
    anyhow::ensure!(
        output.status.success(),
        "'git for-each-ref' failed with error {:?}",
        String::from_utf8_lossy(&output.stderr)
    );

    Ok(parse_tag_names(&String::from_utf8_lossy(&output.stdout), shas))
}

fn parse_tag_names(output: &str, shas: &[Oid]) -> FxHashMap<Oid, Vec<String>> {
    let shas = shas.iter().copied().collect::<FxHashSet<_>>();
    let mut result = FxHashMap::<Oid, Vec<String>>::default();

    for line in output.lines() {
        let mut fields = line.split('\0');
        let object_sha = fields.next();
        let peeled_sha = fields.next().filter(|sha| !sha.is_empty());
        let Some(sha) = peeled_sha.or(object_sha).and_then(|sha| Oid::from_str(sha).ok()) else {
            continue;
        };
        let Some(tag_name) = fields.next().filter(|tag_name| !tag_name.is_empty()) else {
            continue;
        };
        result.entry(sha).or_default().push(tag_name.to_string());
    }

    result.retain(|sha, _| shas.contains(sha));
    result
}

async fn get_messages_impl(git: &GitBinary, shas: &[Oid]) -> Result<Vec<String>> {
    const MARKER: &str = "<MARKER>";
    let output = git
        .build_command(&["show"])
        .arg("-s")
        .arg(format!("--format=%B{}", MARKER))
        .args(shas.iter().map(ToString::to_string))
        .output()
        .await
        .context("starting git show process")?;
    anyhow::ensure!(
        output.status.success(),
        "'git show' failed with error {:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim()
        .split_terminator(MARKER)
        .map(|str| str.trim().replace("<", "&lt;").replace(">", "&gt;"))
        .collect::<Vec<_>>())
}

pub(crate) const GITLINK_MODE: &str = "160000";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommitDiffObjectKind {
    Blob,
    Gitlink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CommitDiffObject<'a> {
    pub oid: &'a str,
    pub mode: &'a str,
    pub kind: CommitDiffObjectKind,
}

impl<'a> CommitDiffObject<'a> {
    /// `None` for the all-zero ID of a side without the file.
    pub(crate) fn new(mode: &'a str, oid: &'a str) -> Option<Self> {
        let kind = if mode == GITLINK_MODE { CommitDiffObjectKind::Gitlink } else { CommitDiffObjectKind::Blob };
        (!oid.bytes().all(|byte| byte == b'0')).then_some(Self { oid, mode, kind })
    }
}

/// The two sides of a file in a diff, and the commits it sums up when it leaves out some between them.
#[derive(Debug)]
pub(crate) struct FileChange<'a> {
    pub path: &'a str,
    pub old_object: Option<CommitDiffObject<'a>>,
    pub new_object: Option<CommitDiffObject<'a>>,
    pub versions: Option<FileVersions>,
}

impl<'a> From<CommitDiffEntry<'a>> for FileChange<'a> {
    fn from(entry: CommitDiffEntry<'a>) -> Self {
        let CommitDiffEntry { path, old_object, new_object, .. } = entry;
        Self { path, old_object, new_object, versions: None }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CommitDiffEntry<'a> {
    pub path: &'a str,
    pub status: StatusCode,
    pub old_object: Option<CommitDiffObject<'a>>,
    pub new_object: Option<CommitDiffObject<'a>>,
}

/// Parses the output of `git diff --raw --no-abbrev -z`.
pub(crate) fn parse_git_diff_raw(content: &str) -> impl Iterator<Item = Result<CommitDiffEntry<'_>>> {
    let mut parts = content.split('\0');
    iter::from_fn(move || {
        let metadata = parts.next()?;
        if metadata.is_empty() {
            return None;
        }

        let path = match parts.next() {
            Some(path) => path,
            None => return Some(Err(anyhow::anyhow!("raw diff is missing the path"))),
        };
        Some(parse_git_diff_raw_entry(metadata, path))
    })
}

pub(crate) fn parse_git_diff_raw_entry<'a>(metadata: &'a str, path: &'a str) -> Result<CommitDiffEntry<'a>> {
    let mut fields =
        metadata.strip_prefix(':').context("raw diff metadata is missing its ':' prefix")?.split_ascii_whitespace();
    let old_mode = fields.next().context("raw diff is missing the old mode")?;
    let new_mode = fields.next().context("raw diff is missing the new mode")?;
    let old_oid = fields.next().context("raw diff is missing the old object ID")?;
    let new_oid = fields.next().context("raw diff is missing the new object ID")?;
    let status = match fields.next() {
        Some("M") => StatusCode::Modified,
        Some("T") => StatusCode::TypeChanged,
        Some("A") => StatusCode::Added,
        Some("D") => StatusCode::Deleted,
        Some(status) => anyhow::bail!("unsupported raw diff status {status}"),
        None => anyhow::bail!("raw diff is missing the status"),
    };

    Ok(CommitDiffEntry {
        path,
        status,
        old_object: CommitDiffObject::new(old_mode, old_oid),
        new_object: CommitDiffObject::new(new_mode, new_oid),
    })
}
