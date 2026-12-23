//! The branch and tag labels of a commit, coloured by kind as in IntelliJ's log.

use gpui::App;
use gpui::Hsla;
use gpui::SharedString;
use project::git_store::Repository;
use ui::Chip;
use ui::prelude::*;

use crate::commit_actions::split_remote;

/// In the order the labels are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RefKind {
    /// The checked-out branch, or a detached `HEAD`.
    Head,
    Local,
    Remote,
    Tag,
}

impl RefKind {
    fn color(self, cx: &App) -> Hsla {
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
    pub(crate) fn name(&self) -> &SharedString {
        &self.names[0]
    }

    pub(crate) fn color(&self, cx: &App) -> Hsla {
        self.kinds[0].color(cx)
    }

    pub(crate) fn tooltip(&self) -> SharedString {
        self.names.join("\n").into()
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

/// The labels of a commit's `%D` decorations, one per ref: the checked-out branch, then local
/// branches, remote ones and tags. `origin/HEAD` is left out.
fn ref_labels(decorations: &[SharedString], head_branch: Option<&str>, remote_names: &[&str]) -> Vec<RefLabel> {
    let mut labels: Vec<RefLabel> = decorations
        .iter()
        .filter_map(|decoration| {
            let name = decoration.strip_prefix("HEAD -> ").unwrap_or(decoration);
            let (name, kinds) = if let Some(tag) = name.strip_prefix("tag: ") {
                (tag, vec![RefKind::Tag])
            } else if name == "HEAD" {
                (name, vec![RefKind::Head])
            } else if Some(name) == head_branch {
                (name, vec![RefKind::Head, RefKind::Local])
            } else if let Some((_, branch)) = split_remote(name, remote_names) {
                if branch == "HEAD" {
                    return None;
                }
                (name, vec![RefKind::Remote])
            } else {
                (name, vec![RefKind::Local])
            };
            Some(RefLabel { kinds, names: vec![name.to_string().into()] })
        })
        .collect();
    labels.sort_by_key(|label| label.kinds[0]);
    labels
}

/// The label a log row shows, with a local branch taking in its remote branches, and the refs left over.
fn row_label(labels: Vec<RefLabel>, remote_names: &[&str]) -> Option<(RefLabel, Vec<SharedString>)> {
    let mut labels = labels.into_iter();
    let mut shown = labels.next()?;
    let mut hidden = Vec::new();
    for label in labels {
        let is_its_remote = shown.kinds.contains(&RefKind::Local)
            && label.kinds == [RefKind::Remote]
            && split_remote(label.name(), remote_names).is_some_and(|(_, branch)| branch == shown.name().as_ref());
        if !is_its_remote {
            hidden.extend(label.names);
            continue;
        }
        if !shown.kinds.contains(&RefKind::Remote) {
            shown.kinds.push(RefKind::Remote);
        }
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

/// What tells the kinds of a repository's refs apart.
pub(crate) struct RefContext {
    head_branch: Option<String>,
    remote_names: Vec<String>,
}

impl RefContext {
    pub(crate) fn new(repository: &Repository) -> Self {
        let mut remote_names: Vec<&str> =
            repository.branch_list.iter().filter_map(|branch| branch.remote_name()).collect();
        remote_names.sort_unstable();
        remote_names.dedup();
        Self {
            head_branch: repository.branch.as_ref().map(|branch| branch.name().to_string()),
            remote_names: remote_names.into_iter().map(String::from).collect(),
        }
    }

    fn remote_names(&self) -> Vec<&str> {
        self.remote_names.iter().map(String::as_str).collect()
    }

    pub(crate) fn labels(&self, decorations: &[SharedString]) -> Vec<RefLabel> {
        ref_labels(decorations, self.head_branch.as_deref(), &self.remote_names())
    }

    /// The labels of the refs at a commit, then of the other `branches` it is on.
    pub(crate) fn commit_labels(&self, decorations: &[SharedString], branches: &[SharedString]) -> Vec<RefLabel> {
        let mut labels = self.labels(decorations);
        add_branch_labels(&mut labels, self.labels(branches));
        labels
    }

    pub(crate) fn row_label(&self, decorations: &[SharedString]) -> Option<(RefLabel, Vec<SharedString>)> {
        row_label(self.labels(decorations), &self.remote_names())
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

    #[test]
    fn test_row_label() {
        let row = |decorations: &[&str], head| row_label(labels(decorations, head), &["origin", "fork"]);
        assert_eq!(
            row(&["HEAD -> main", "origin/main", "fork/main", "origin/next", "tag: v1"], Some("main")),
            Some((
                label(&[Head, Local, Remote], &["main", "origin/main", "fork/main"]),
                vec!["origin/next".into(), "v1".into()]
            ))
        );
        assert_eq!(row(&["origin/a", "a"], Some("main")), Some((label(&[Local, Remote], &["a", "origin/a"]), vec![])));
        // Remote branches alone don't take each other in.
        assert_eq!(row(&["origin/a", "fork/a"], None), Some((label(&[Remote], &["origin/a"]), vec!["fork/a".into()])));
        assert_eq!(row(&["origin/HEAD"], None), None);
    }

    #[test]
    fn test_commit_labels() {
        let context =
            RefContext { head_branch: Some("main".into()), remote_names: vec!["origin".into(), "fork".into()] };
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
        assert_eq!(label(&[Local, Remote], &["a", "origin/a"]).tooltip().as_ref(), "a\norigin/a");
        assert_eq!(label(&[Local, Remote], &["a", "origin/a"]).name().as_ref(), "a");
    }
}
