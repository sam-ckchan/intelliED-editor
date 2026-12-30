//! What a diff tab compares, in its toolbar: the worktree, the branch, and old → new.

use git::Oid;
use gpui::App;
use gpui::Context;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::IntoElement;
use gpui::Render;
use gpui::SharedString;
use gpui::Subscription;
use gpui::WeakEntity;
use gpui::Window;
use project::git_store::CommitDataState;
use project::git_store::Repository;
use project::git_store::diff_buffer_list::DiffBase;
use ui::Tooltip;
use ui::prelude::*;
use workspace::ItemHandle;
use workspace::ToolbarItemEvent;
use workspace::ToolbarItemLocation;
use workspace::ToolbarItemView;

use crate::branch_diff::BranchDiff;
use crate::commit_details_panel::CommitRange;
use crate::commit_details_panel::RangeEndRefs;
use crate::commit_view::CommitView;
use crate::diff_multibuffer::DiffMultibuffer;
use crate::project_diff::ProjectDiff;
use crate::ref_labels::RefContext;
use crate::solo_diff_view::SoloDiffView;
use crate::staged_diff::StagedDiff;
use crate::unstaged_diff::UnstagedDiff;

pub(crate) const WORKING_TREE: &str = "Working tree";
pub(crate) const STAGED: &str = "Staged";
/// Branches the tooltip lists before "and N more".
const MAX_TOOLTIP_BRANCHES: usize = 10;

/// The two sides, and what they are in words for the tooltip.
#[derive(Debug, PartialEq)]
struct Sides {
    old: String,
    new: String,
    separator: &'static str,
    /// How many commits a range sums up.
    note: Option<String>,
    explanation: String,
}

impl Sides {
    fn new(old: impl Into<String>, new: impl Into<String>, explanation: impl Into<String>) -> Self {
        Self { old: old.into(), new: new.into(), separator: "→", note: None, explanation: explanation.into() }
    }

    fn label(&self) -> String {
        format!("{} {} {}", self.old, self.separator, self.new)
    }
}

/// `parents` is `None` until they are known.
fn commit_sides(sha: &str, parents: Option<&[Oid]>) -> Sides {
    let new = short_revision(sha);
    match parents {
        None => Sides::new("…", new, format!("What commit {new} changed")),
        Some([]) => Sides::new("nothing", new, format!("Commit {new} is the first one: every file in it is new")),
        Some([parent]) => {
            let old = parent.display_short();
            Sides::new(&old, new, format!("What commit {new} changed, against the commit before it, {old}"))
        }
        Some([parent, ..]) => {
            let old = parent.display_short();
            Sides::new(&old, new, format!("What merge commit {new} brought in, against its first parent, {old}"))
        }
    }
}

fn range_sides(newer: &str, range: &CommitRange) -> Sides {
    let (older, new) = (range.older.display_short(), short_revision(newer));
    if range.is_compare {
        let explanation = format!("The files at {older} against those at {new}: neither commit follows from the other");
        return Sides::new(older, new, explanation);
    }
    let summary = range.summary();
    if range.has_gaps {
        let explanation = format!(
            "What the {summary} selected changed, from {older} to {new}, without the commits between them that \
             aren't. Each file says which of them changed it"
        );
        return Sides { separator: "…", note: Some(summary), ..Sides::new(older, new, explanation) };
    }
    let explanation = format!(
        "What {summary} changed together, from {older} to {new}: the files before {older} (written {older}^) \
         against those at {new}"
    );
    Sides { note: Some(summary), ..Sides::new(format!("{older}^"), new, explanation) }
}

/// `head` is the short hash of the checked-out commit, if there is one.
fn local_sides(base: &DiffBase, head: Option<&str>) -> Sides {
    let head = head.map_or_else(|| "nothing".to_string(), |head| format!("HEAD {head}"));
    match base {
        DiffBase::Head => {
            Sides::new(head, WORKING_TREE, "Every uncommitted change: the last commit against the files on disk")
        }
        DiffBase::Index => {
            Sides::new(STAGED, WORKING_TREE, "What isn't staged: the staged files against the files on disk")
        }
        DiffBase::Staged => {
            Sides::new(head, STAGED, "What the next commit takes: the last commit against the staged files")
        }
        DiffBase::Merge { base_ref } => {
            let base_ref = short_revision(base_ref);
            let explanation = format!(
                "Everything since this branch left {base_ref}, uncommitted changes included: the last commit \
                 they share against the files on disk"
            );
            Sides::new(base_ref, WORKING_TREE, explanation)
        }
    }
}

/// `revision` cut to a short hash when it is a full one; a branch or tag stays as it is.
pub(crate) fn short_revision(revision: &str) -> &str {
    let is_full_sha = revision.len() == 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
    if is_full_sha { &revision[..git::SHORT_SHA_LENGTH] } else { revision }
}

/// The branch shown, and all of them for the tooltip.
#[derive(Debug, PartialEq)]
struct Branches {
    label: String,
    all: String,
}

impl Branches {
    fn one(name: impl Into<String>) -> Self {
        let name = name.into();
        Self { label: name.clone(), all: name }
    }

    /// `shown` leads `branches`, in which `hidden` have no other mention in the toolbar.
    fn new(shown: &str, hidden: usize, branches: &[SharedString]) -> Self {
        let label = if hidden > 0 { format!("{shown} +{hidden}") } else { shown.to_string() };
        let listed = branches[..branches.len().min(MAX_TOOLTIP_BRANCHES)].join(", ");
        let all = match branches.len().saturating_sub(MAX_TOOLTIP_BRANCHES) {
            0 => listed,
            unlisted => format!("{listed} and {unlisted} more"),
        };
        Self { label, all }
    }
}

struct Comparison {
    /// The folder of the worktree.
    worktree: String,
    is_linked_worktree: bool,
    branches: Option<Branches>,
    sides: Sides,
    tooltip: SharedString,
}

impl Comparison {
    fn new(repository: &Repository, branches: Option<Branches>, sides: Sides, renamed: Option<String>) -> Self {
        let work_dir = &repository.work_directory_abs_path;
        let is_linked_worktree = repository.is_linked_worktree();
        let mut lines = vec![format!("{}  ({})", sides.label(), sides.explanation)];
        lines.extend(renamed);
        lines.extend(branches.as_ref().map(|branches| format!("Branch: {}", branches.all)));
        lines.push(match repository.main_worktree_abs_path().filter(|_| is_linked_worktree) {
            Some(main) => format!("Worktree: {} (of {})", work_dir.display(), main.display()),
            None => format!("Project: {}", work_dir.display()),
        });
        Self {
            worktree: work_dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            is_linked_worktree,
            branches,
            sides,
            tooltip: lines.join("\n").into(),
        }
    }

    fn of_commit(view: &Entity<CommitView>, cx: &mut App) -> Self {
        let commit_view = view.read(cx);
        let (sha, range) = (commit_view.sha().clone(), commit_view.range().cloned());
        let renamed =
            commit_view.renamed().map(|(old, new)| format!("Renamed: {} → {}", old.as_unix_str(), new.as_unix_str()));
        let details = commit_view.details().clone();
        let repository = commit_view.repository().clone();

        let sides = match &range {
            Some(range) => range_sides(&sha, range),
            None => {
                let data = sha.parse::<Oid>().ok().map(|sha| {
                    repository.update(cx, |repository, cx| repository.fetch_commit_data(sha, false, cx).clone())
                });
                match data {
                    Some(CommitDataState::Loaded(data)) => commit_sides(&sha, Some(&data.parents)),
                    _ => commit_sides(&sha, None),
                }
            }
        };
        let branches = match range.filter(|range| range.is_compare) {
            // Two lines of commits, each with its own.
            Some(range) => {
                let context = RefContext::new(repository.read(cx), None);
                let name = |refs: &RangeEndRefs| {
                    context
                        .row_label(&refs.names)
                        .map(|(label, _)| label.name().clone())
                        .or_else(|| refs.nearest.clone())
                };
                name(&range.older_refs)
                    .zip(name(&range.newer_refs))
                    .map(|(older, newer)| Branches::one(format!("{older} → {newer}")))
            }
            None => details.read(cx).branches().and_then(|branches| {
                let (label, hidden) = RefContext::new(repository.read(cx), None).row_label(branches)?;
                Some(Branches::new(label.name(), hidden.len(), branches))
            }),
        };
        Self::new(repository.read(cx), branches, sides, renamed)
    }

    fn of_local(repository: &Repository, base: &DiffBase) -> Self {
        let head = repository.head_commit.as_ref().map(|commit| short_revision(&commit.sha));
        let branch = repository.branch.as_ref().map_or("detached HEAD", |branch| branch.name());
        Self::new(repository, Some(Branches::one(branch)), local_sides(base, head), None)
    }

    fn render(self) -> impl IntoElement {
        let part = |icon: IconName, text: String| {
            h_flex()
                .min_w_0()
                .gap_1()
                .child(Icon::new(icon).size(IconSize::Small).color(Color::Muted))
                .child(Label::new(text).size(LabelSize::Small).color(Color::Muted).truncate())
        };
        let worktree_icon = if self.is_linked_worktree { IconName::GitWorktree } else { IconName::Folder };
        let tooltip = self.tooltip;
        h_flex()
            .id("diff-comparison")
            .min_w_0()
            .h_full()
            .pl_3()
            .gap_3()
            .overflow_hidden()
            .child(
                h_flex()
                    .flex_none()
                    .gap_1p5()
                    .child(Label::new(self.sides.label()).size(LabelSize::Small))
                    .children(self.sides.note.map(|note| Label::new(note).size(LabelSize::Small).color(Color::Muted))),
            )
            .children(self.branches.map(|branches| part(IconName::GitBranch, branches.label)))
            .child(part(worktree_icon, self.worktree))
            .tooltip(move |_, cx| Tooltip::simple(tooltip.clone(), cx))
    }
}

enum ComparedItem {
    Commit(WeakEntity<CommitView>),
    Local(WeakEntity<DiffMultibuffer>),
    LocalFile(WeakEntity<SoloDiffView>),
}

impl ComparedItem {
    fn comparison(&self, cx: &mut App) -> Option<Comparison> {
        match self {
            Self::Commit(view) => Some(Comparison::of_commit(&view.upgrade()?, cx)),
            Self::Local(diff) => {
                let diff = diff.upgrade()?;
                let diff = diff.read(cx);
                Some(Comparison::of_local(diff.repo(cx)?.read(cx), diff.diff_base(cx)))
            }
            Self::LocalFile(diff) => {
                let diff = diff.upgrade()?;
                Some(Comparison::of_local(diff.read(cx).repository().read(cx), &DiffBase::Head))
            }
        }
    }
}

#[derive(Default)]
pub struct DiffComparisonToolbar {
    item: Option<ComparedItem>,
    _subscriptions: Vec<Subscription>,
}

impl DiffComparisonToolbar {
    fn set_item(&mut self, item: &dyn ItemHandle, cx: &mut Context<Self>) {
        // Branches and parents load after the tab opens; HEAD moves with the repository.
        if let Some(view) = item.act_as::<CommitView>(cx) {
            let (details, repository) = (view.read(cx).details().clone(), view.read(cx).repository().clone());
            self._subscriptions = vec![
                cx.observe(&view, |_, _, cx| cx.notify()),
                cx.observe(&details, |_, _, cx| cx.notify()),
                cx.observe(&repository, |_, _, cx| cx.notify()),
            ];
            self.item = Some(ComparedItem::Commit(view.downgrade()));
        } else if let Some(diff) = item.act_as::<SoloDiffView>(cx) {
            let repository = diff.read(cx).repository().clone();
            self._subscriptions = vec![cx.observe(&repository, |_, _, cx| cx.notify())];
            self.item = Some(ComparedItem::LocalFile(diff.downgrade()));
        } else if let Some(diff) = local_diff(item, cx) {
            self._subscriptions = vec![cx.observe(&diff, |_, _, cx| cx.notify())];
            self._subscriptions
                .extend(diff.read(cx).repo(cx).map(|repository| cx.observe(&repository, |_, _, cx| cx.notify())));
            self.item = Some(ComparedItem::Local(diff.downgrade()));
        }
    }
}

fn local_diff(item: &dyn ItemHandle, cx: &App) -> Option<Entity<DiffMultibuffer>> {
    let project_diff = item.act_as::<ProjectDiff>(cx).map(|item| item.read(cx).diff_multibuffer().clone());
    project_diff
        .or_else(|| item.act_as::<StagedDiff>(cx).map(|item| item.read(cx).diff_multibuffer().clone()))
        .or_else(|| item.act_as::<UnstagedDiff>(cx).map(|item| item.read(cx).diff_multibuffer().clone()))
        .or_else(|| item.act_as::<BranchDiff>(cx).map(|item| item.read(cx).diff_multibuffer().clone()))
}

impl EventEmitter<ToolbarItemEvent> for DiffComparisonToolbar {}

impl ToolbarItemView for DiffComparisonToolbar {
    fn set_active_pane_item(
        &mut self,
        active_pane_item: Option<&dyn ItemHandle>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> ToolbarItemLocation {
        self.item = None;
        self._subscriptions.clear();
        if let Some(item) = active_pane_item {
            self.set_item(item, cx);
        }
        if self.item.is_some() { ToolbarItemLocation::PrimaryLeft } else { ToolbarItemLocation::Hidden }
    }
}

impl Render for DiffComparisonToolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().min_w_0().children(self.item.as_ref().and_then(|item| item.comparison(cx)).map(Comparison::render))
    }
}

#[cfg(test)]
mod tests {
    use git::Oid;
    use gpui::SharedString;
    use project::git_store::diff_buffer_list::DiffBase;

    use super::Branches;
    use super::commit_sides;
    use super::local_sides;
    use super::range_sides;
    use super::short_revision;
    use crate::commit_details_panel::CommitRange;

    const OLD: &str = "1111111111111111111111111111111111111111";
    const NEW: &str = "2222222222222222222222222222222222222222";

    fn oid(sha: &str) -> Oid {
        sha.parse().unwrap()
    }

    #[test]
    fn test_commit_sides() {
        assert_eq!(commit_sides(NEW, None).label(), "… → 2222222");
        assert_eq!(commit_sides(NEW, Some(&[oid(OLD)])).label(), "1111111 → 2222222");
        assert_eq!(commit_sides(NEW, Some(&[])).label(), "nothing → 2222222");
        let merge = commit_sides(NEW, Some(&[oid(OLD), oid(NEW)]));
        assert_eq!(merge.label(), "1111111 → 2222222");
        assert!(merge.explanation.contains("first parent"));
    }

    #[test]
    fn test_range_sides() {
        let commits = vec![oid(NEW), oid(OLD)].into();
        let range = CommitRange { commits, ..CommitRange::unloaded(oid(OLD)) };
        let sides = range_sides(NEW, &range);
        // The older commit is part of the range, so the old side is what was before it.
        assert_eq!(sides.label(), "1111111^ → 2222222");
        assert_eq!(sides.note.as_deref(), Some("2 commits"));

        // No single version on either side.
        let sides = range_sides(NEW, &CommitRange { has_gaps: true, ..range.clone() });
        assert_eq!(sides.label(), "1111111 … 2222222");
        assert_eq!(sides.note.as_deref(), Some("2 commits"));

        let sides = range_sides(NEW, &CommitRange { is_compare: true, ..range });
        assert_eq!(sides.label(), "1111111 → 2222222");
        assert_eq!(sides.note, None);
    }

    #[test]
    fn test_local_sides() {
        assert_eq!(local_sides(&DiffBase::Head, Some("1111111")).label(), "HEAD 1111111 → Working tree");
        assert_eq!(local_sides(&DiffBase::Head, None).label(), "nothing → Working tree");
        assert_eq!(local_sides(&DiffBase::Index, Some("1111111")).label(), "Staged → Working tree");
        assert_eq!(local_sides(&DiffBase::Staged, Some("1111111")).label(), "HEAD 1111111 → Staged");
        assert_eq!(local_sides(&DiffBase::Merge { base_ref: "main".into() }, None).label(), "main → Working tree");
        assert_eq!(local_sides(&DiffBase::Merge { base_ref: OLD.into() }, None).label(), "1111111 → Working tree");
    }

    #[test]
    fn test_short_revision() {
        assert_eq!(short_revision(OLD), "1111111");
        assert_eq!(short_revision("origin/main"), "origin/main");
        assert_eq!(short_revision("abc"), "abc");
    }

    #[test]
    fn test_branches() {
        let names: Vec<SharedString> = (0..12).map(|ix| format!("b{ix}").into()).collect();
        let branches = Branches::new("b0", 1, &names[..2]);
        assert_eq!((branches.label.as_str(), branches.all.as_str()), ("b0 +1", "b0, b1"));
        let branches = Branches::new("b0", 0, &names[..1]);
        assert_eq!((branches.label.as_str(), branches.all.as_str()), ("b0", "b0"));
        assert!(Branches::new("b0", 11, &names).all.ends_with("b9 and 2 more"));
    }
}
