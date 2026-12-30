//! The branch and tag labels of a commit, coloured by kind as in IntelliJ's log.

use std::cmp::Reverse;

use git::repository::Branch;
use git_ui_core::copy_name::COPY_BRANCH_NAME;
use gpui::App;
use gpui::Hsla;
use gpui::SharedString;
use itertools::Itertools as _;
use project::git_store::Repository;
use ui::Chip;
use ui::prelude::*;

use crate::commit_actions::split_remote;
use crate::git_graph::branch_filter_label as branch_name;

/// In the order the labels are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RefKind {
    /// The checked-out branch, or a detached `HEAD`.
    Head,
    Local,
    Remote,
    Tag,
}

impl RefKind {
    pub(crate) fn color(self, cx: &App) -> Hsla {
        match self {
            RefKind::Head => cx.theme().status().warning,
            RefKind::Local => cx.theme().colors().version_control_added,
            RefKind::Remote => cx.theme().colors().version_control_remote_branch,
            RefKind::Tag => cx.theme().colors().text_muted,
        }
    }
}

/// One label: a ref, or a local branch together with its remote branches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RefLabel {
    /// An icon for each.
    kinds: Vec<RefKind>,
    /// Every ref the label stands for; it shows the first.
    names: Vec<SharedString>,
}

impl RefLabel {
    pub(crate) fn kind(&self) -> RefKind {
        self.kinds[0]
    }

    pub(crate) fn name(&self) -> &SharedString {
        &self.names[0]
    }

    pub(crate) fn color(&self, cx: &App) -> Hsla {
        self.kinds[0].color(cx)
    }

    fn is_local(&self) -> bool {
        self.kinds.contains(&RefKind::Local)
    }

    pub(crate) fn is_branch(&self) -> bool {
        self.kind() != RefKind::Tag && self.name() != "HEAD"
    }

    /// The menu entry that copies the name; a detached `HEAD` has none.
    pub(crate) fn copy_title(&self) -> Option<&'static str> {
        match self.kind() {
            RefKind::Tag => Some("Copy Tag"),
            _ => self.is_branch().then_some(COPY_BRANCH_NAME),
        }
    }

    /// Every ref the label stands for, and which of them a click copies if it does.
    pub(crate) fn tooltip(&self, click_copies: bool) -> SharedString {
        let names = self.names.join("\n");
        if click_copies { format!("{names}\nClick to copy {}", self.name()).into() } else { names.into() }
    }

    pub(crate) fn render(&self, cx: &App) -> Chip {
        let is_head = self.kinds[0] == RefKind::Head;
        let color = self.color(cx);
        let background = cx.theme().colors().editor_background;
        let (fill, border) = if is_head { (0.2, 0.5) } else { (0.08, 0.35) };
        self.kinds.iter().fold(
            Chip::new(self.name().clone())
                .label_size(LabelSize::Small)
                .truncate()
                .bg_color(background.blend(color.opacity(fill)))
                .border_color(color.opacity(border)),
            |chip, kind| chip.icon(IconName::Tag, Color::Custom(kind.color(cx))),
        )
    }
}

/// The kind of a branch, or of a detached `HEAD`.
fn branch_kind(name: &str, head_branch: Option<&str>, remote_names: &[&str]) -> RefKind {
    if name == "HEAD" || Some(name) == head_branch {
        RefKind::Head
    } else if split_remote(name, remote_names).is_some() {
        RefKind::Remote
    } else {
        RefKind::Local
    }
}

/// The labels of a commit's `%D` decorations, one per ref: the checked-out branch, then local
/// branches, remote ones and tags. `origin/HEAD` is left out.
fn ref_labels(decorations: &[SharedString], head_branch: Option<&str>, remote_names: &[&str]) -> Vec<RefLabel> {
    let mut labels: Vec<RefLabel> = decorations
        .iter()
        .filter_map(|decoration| {
            let name = decoration.strip_prefix("HEAD -> ").unwrap_or(decoration);
            let (name, kinds) = if let Some(tag) = name.strip_prefix("tag: ") {
                (tag, vec![RefKind::Tag])
            } else if split_remote(name, remote_names).is_some_and(|(_, branch)| branch == "HEAD") {
                return None;
            } else {
                match branch_kind(name, head_branch, remote_names) {
                    RefKind::Head if name != "HEAD" => (name, vec![RefKind::Head, RefKind::Local]),
                    kind => (name, vec![kind]),
                }
            };
            Some(RefLabel { kinds, names: vec![name.to_string().into()] })
        })
        .collect();
    labels.sort_by_key(|label| label.kinds[0]);
    labels
}

/// The label a log row shows, with the branches that `are_paired` with it taken in, and the refs left over.
fn row_label(labels: Vec<RefLabel>, are_paired: impl Fn(&str, &str) -> bool) -> Option<(RefLabel, Vec<RefLabel>)> {
    let mut labels = labels.into_iter();
    let mut shown = labels.next()?;
    let first = shown.clone();
    let mut hidden = Vec::new();
    for label in labels {
        let is_paired = match (first.is_local(), label.is_local()) {
            (true, false) if label.kinds == [RefKind::Remote] => are_paired(first.name(), label.name()),
            (false, true) if first.kinds == [RefKind::Remote] => are_paired(label.name(), first.name()),
            _ => false,
        };
        if !is_paired {
            hidden.push(label);
            continue;
        }
        shown.kinds.extend(label.kinds);
        shown.kinds = shown.kinds.into_iter().unique().collect();
        shown.names.extend(label.names);
    }
    Some((shown, hidden))
}

/// Adds the branches that aren't among `labels` yet.
fn add_branch_labels(labels: &mut Vec<RefLabel>, branches: Vec<RefLabel>) {
    for branch in branches {
        let is_listed = |label: &RefLabel| label.kinds[0] != RefKind::Tag && label.name() == branch.name();
        if !labels.iter().any(is_listed) {
            labels.push(branch);
        }
    }
}

/// Which branch of the line that a log is about a commit starts, going down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum MainLine {
    Upstream,
    Lead,
}

/// What tells the kinds of a repository's refs apart, and the branch that a log is about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RefContext {
    head_branch: Option<String>,
    remote_names: Vec<String>,
    /// Local branches with the branch they are configured to track.
    upstreams: Vec<(String, String)>,
    /// The branch the log is limited to, else the checked-out one, or a detached `HEAD`.
    lead: String,
}

impl RefContext {
    pub(crate) fn new(repository: &Repository, branch_filter: Option<&SharedString>) -> Self {
        Self::from_branches(&repository.branch_list, repository.branch.as_ref(), branch_filter)
    }

    pub(crate) fn from_branches(
        branches: &[Branch],
        head: Option<&Branch>,
        branch_filter: Option<&SharedString>,
    ) -> Self {
        let remote_names = branches.iter().filter_map(|branch| branch.remote_name());
        let tracked = head.into_iter().chain(branches).filter_map(|branch| Some((branch, branch.upstream.as_ref()?)));
        let head_branch = head.map(|branch| branch.name().to_string());
        let lead = branch_filter.map(|ref_name| branch_name(ref_name).to_string());
        Self {
            remote_names: remote_names.sorted_unstable().dedup().map(String::from).collect(),
            upstreams: tracked
                .map(|(branch, upstream)| (branch.name().to_string(), branch_name(&upstream.ref_name).to_string()))
                .unique_by(|(branch, _)| branch.clone())
                .collect(),
            lead: lead.or_else(|| head_branch.clone()).unwrap_or_else(|| "HEAD".to_string()),
            head_branch,
        }
    }

    fn remote_names(&self) -> Vec<&str> {
        self.remote_names.iter().map(String::as_str).collect()
    }

    pub(crate) fn branch_kind(&self, name: &str) -> RefKind {
        branch_kind(name, self.head_branch.as_deref(), &self.remote_names())
    }

    pub(crate) fn labels(&self, decorations: &[SharedString]) -> Vec<RefLabel> {
        if decorations.is_empty() {
            return Vec::new();
        }
        ref_labels(decorations, self.head_branch.as_deref(), &self.remote_names())
    }

    /// The labels of the refs at a commit, then of the other `branches` it is on.
    pub(crate) fn commit_labels(&self, decorations: &[SharedString], branches: &[SharedString]) -> Vec<RefLabel> {
        let mut labels = self.labels(decorations);
        add_branch_labels(&mut labels, self.labels(branches));
        labels
    }

    /// The label of a log row: of the branch that the line below has its colour from, if that is here.
    pub(crate) fn row_label(&self, decorations: &[SharedString]) -> Option<(RefLabel, Vec<RefLabel>)> {
        let mut labels = self.labels(decorations);
        labels.sort_by_key(|label| Reverse(self.main_line_of(label)));
        row_label(labels, |local, remote| self.tracks(local, remote) || self.is_namesake(local, remote))
    }

    fn tracks(&self, local: &str, upstream: &str) -> bool {
        self.upstreams.iter().any(|(branch, tracked)| branch == local && tracked == upstream)
    }

    fn is_namesake(&self, local: &str, remote: &str) -> bool {
        split_remote(remote, &self.remote_names()).is_some_and(|(_, branch)| branch == local)
    }

    fn main_line_of(&self, label: &RefLabel) -> Option<MainLine> {
        if label.kinds[0] == RefKind::Tag {
            None
        } else if *label.name() == self.lead {
            Some(MainLine::Lead)
        } else {
            self.tracks(&self.lead, label.name()).then_some(MainLine::Upstream)
        }
    }

    /// Which branch of the log's main line is among a commit's labels, the lead before its upstream.
    pub(crate) fn main_line(&self, labels: &[RefLabel]) -> Option<MainLine> {
        labels.iter().filter_map(|label| self.main_line_of(label)).max()
    }

    pub(crate) fn main_line_kind(&self, line: MainLine) -> RefKind {
        let name = match line {
            MainLine::Lead => &self.lead,
            MainLine::Upstream => {
                let tracked = self.upstreams.iter().find(|(branch, _)| *branch == self.lead);
                tracked.map_or(&self.lead, |(_, upstream)| upstream)
            }
        };
        self.branch_kind(name)
    }
}

#[cfg(test)]
mod tests {
    use super::RefKind::*;
    use super::*;

    fn label(kinds: &[RefKind], names: &[&str]) -> RefLabel {
        RefLabel { kinds: kinds.to_vec(), names: names.iter().map(|name| name.to_string().into()).collect() }
    }

    fn labels(decorations: &[&str], head_branch: Option<&str>) -> Vec<RefLabel> {
        let decorations: Vec<SharedString> = decorations.iter().map(|name| name.to_string().into()).collect();
        ref_labels(&decorations, head_branch, &["origin", "fork"])
    }

    #[test]
    fn test_ref_labels() {
        let decorations = ["tag: v1", "origin/main", "origin/HEAD", "feature/a", "HEAD -> main"];
        assert_eq!(
            labels(&decorations, Some("main")),
            [
                label(&[Head, Local], &["main"]),
                label(&[Local], &["feature/a"]),
                label(&[Remote], &["origin/main"]),
                label(&[Tag], &["v1"]),
            ]
        );
        // Another branch was checked out since the log was read.
        assert_eq!(labels(&["HEAD -> main"], Some("other")), [label(&[Local], &["main"])]);
        assert_eq!(labels(&["main", "HEAD"], None), [label(&[Head], &["HEAD"]), label(&[Local], &["main"])]);
        assert_eq!(labels(&[], Some("main")), []);
    }

    fn branch(ref_name: &str, upstream: Option<&str>) -> Branch {
        Branch {
            is_head: false,
            ref_name: ref_name.to_string().into(),
            upstream: upstream.map(|name| git::repository::Upstream {
                ref_name: name.to_string().into(),
                tracking: git::repository::UpstreamTracking::Gone,
            }),
            most_recent_commit: None,
        }
    }

    /// `main` is checked out and tracks `origin/trunk`, not the branch of its name.
    fn context(branch_filter: Option<&str>) -> RefContext {
        let branches = [
            branch("refs/heads/main", Some("refs/remotes/origin/trunk")),
            branch("refs/heads/a", Some("refs/remotes/origin/a")),
            branch("refs/remotes/origin/trunk", None),
            branch("refs/remotes/fork/main", None),
        ];
        let filter = branch_filter.map(|name| SharedString::from(name.to_string()));
        RefContext::from_branches(&branches, branches.first(), filter.as_ref())
    }

    #[test]
    fn test_branch_kind() {
        let kinds = |context: RefContext| ["main", "a", "origin/a", "HEAD"].map(|name| context.branch_kind(name));
        assert_eq!(kinds(context(None)), [Head, Local, Remote, Head]);
        // The filter changes which branch leads, not the colours of the branches.
        assert_eq!(kinds(context(Some("refs/remotes/origin/a"))), [Head, Local, Remote, Head]);
    }

    #[test]
    fn test_main_line_kind() {
        let kinds = |filter| [MainLine::Lead, MainLine::Upstream].map(|line| context(filter).main_line_kind(line));
        assert_eq!(kinds(None), [Head, Remote]);
        assert_eq!(kinds(Some("refs/heads/a")), [Local, Remote]);
        assert_eq!(kinds(Some("refs/remotes/origin/trunk"))[0], Remote);
        assert_eq!(RefContext::from_branches(&[], None, None).main_line_kind(MainLine::Lead), Head);
    }

    #[test]
    fn test_main_line_is_the_configured_upstream() {
        let line = |names: &[&str]| {
            let names: Vec<SharedString> = names.iter().map(|name| name.to_string().into()).collect();
            let context = context(None);
            context.main_line(&context.labels(&names))
        };
        assert_eq!(line(&["origin/trunk", "HEAD -> main"]), Some(MainLine::Lead));
        assert_eq!(line(&["a", "origin/trunk"]), Some(MainLine::Upstream));
        assert_eq!(line(&["fork/main", "a", "tag: main", "origin/HEAD"]), None);
    }

    #[test]
    fn test_row_label() {
        let row = |filter, decorations: &[&str]| {
            let names: Vec<SharedString> = decorations.iter().map(|name| name.to_string().into()).collect();
            context(filter).row_label(&names)
        };
        // The upstream and the branches of its name go with a local branch.
        assert_eq!(
            row(None, &["HEAD -> main", "origin/trunk", "fork/main", "origin/next", "tag: v1"]),
            Some((
                label(&[Head, Local, Remote], &["main", "origin/trunk", "fork/main"]),
                vec![label(&[Remote], &["origin/next"]), label(&[Tag], &["v1"])]
            ))
        );
        assert_eq!(row(None, &["origin/a", "a"]), Some((label(&[Local, Remote], &["a", "origin/a"]), vec![])));
        // Remote branches alone don't take each other in.
        assert_eq!(
            row(None, &["origin/b", "fork/b"]),
            Some((label(&[Remote], &["origin/b"]), vec![label(&[Remote], &["fork/b"])]))
        );
        assert_eq!(row(None, &["origin/HEAD"]), None);

        // The label has the colour of the line below it.
        assert_eq!(
            row(None, &["a", "origin/trunk"]),
            Some((label(&[Remote], &["origin/trunk"]), vec![label(&[Local], &["a"])]))
        );
        let names = ["HEAD -> main", "a", "origin/trunk"];
        assert_eq!(
            row(Some("refs/remotes/origin/trunk"), &names),
            Some((label(&[Remote, Head, Local], &["origin/trunk", "main"]), vec![label(&[Local], &["a"])]))
        );
        assert_eq!(
            row(Some("refs/heads/a"), &names),
            Some((
                label(&[Local], &["a"]),
                vec![label(&[Head, Local], &["main"]), label(&[Remote], &["origin/trunk"])]
            ))
        );
    }

    #[test]
    fn test_commit_labels() {
        let head = branch("refs/heads/main", None);
        let context = RefContext::from_branches(&[branch("refs/remotes/origin/main", None)], Some(&head), None);
        let names =
            |names: &[&str]| -> Vec<SharedString> { names.iter().map(|name| name.to_string().into()).collect() };
        let branches = names(&["hotfix", "main", "origin/hotfix", "origin/main"]);

        // Below the tips: every branch, the checked-out one first.
        let all = [
            label(&[Head, Local], &["main"]),
            label(&[Local], &["hotfix"]),
            label(&[Remote], &["origin/hotfix"]),
            label(&[Remote], &["origin/main"]),
        ];
        assert_eq!(context.commit_labels(&[], &branches), all);

        // At a tip: its own refs first, none of them twice; a tag doesn't hide a branch of its name.
        let labels = context.commit_labels(&names(&["origin/hotfix", "tag: hotfix"]), &branches);
        assert_eq!(
            labels,
            [
                label(&[Remote], &["origin/hotfix"]),
                label(&[Tag], &["hotfix"]),
                label(&[Head, Local], &["main"]),
                label(&[Local], &["hotfix"]),
                label(&[Remote], &["origin/main"]),
            ]
        );
        assert_eq!(context.commit_labels(&names(&["HEAD -> main"]), &names(&["main"])), all[..1]);
        assert_eq!(context.commit_labels(&[], &[]), []);
    }

    #[test]
    fn test_ref_label_tooltip_lists_every_ref() {
        let paired = label(&[Local, Remote], &["a", "origin/a"]);
        assert_eq!(paired.tooltip(false).as_ref(), "a\norigin/a");
        assert_eq!(paired.tooltip(true).as_ref(), "a\norigin/a\nClick to copy a");
        assert_eq!(paired.name().as_ref(), "a");
    }

    #[test]
    fn test_copy_title() {
        let title = |kind, name: &str| label(&[kind], &[name]).copy_title();
        assert_eq!(title(Remote, "origin/a"), Some("Copy Branch Name"));
        assert_eq!(title(Head, "main"), Some("Copy Branch Name"));
        assert_eq!(title(Head, "HEAD"), None);
        assert_eq!(title(Tag, "HEAD"), Some("Copy Tag"));
    }
}
