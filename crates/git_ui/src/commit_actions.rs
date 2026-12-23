//! What IntelliJ's Git log context menu does to a commit: cherry-pick,
//! revert, reset, reword, drop, branch, ... Each runs git once through the
//! repository's job queue (so it never races other git work) and reports
//! failures with git's own output.

use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use git::Oid;
use gpui::App;
use gpui::AppContext as _;
use gpui::AsyncWindowContext;
use gpui::Entity;
use gpui::PromptLevel;
use gpui::SharedString;
use gpui::WeakEntity;
use gpui::Window;
use project::git_store::Repository;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::Workspace;

use crate::branch_diff::BranchDiff;
use crate::branch_worktree::offer_worktree_on_branch;
use crate::conflicts_modal::show_conflicts;
use crate::git_panel::show_error_toast;
use crate::text_prompt;

/// The commit a menu entry acts on, with what the menu needs to know about it.
#[derive(Clone)]
pub(crate) struct CommitTarget {
    pub sha: Oid,
    pub parent_count: usize,
    pub is_head: bool,
}

impl CommitTarget {
    const fn is_merge(&self) -> bool {
        self.parent_count > 1
    }
}

/// `git reset` modes offered by Reset Current Branch to Here, as in IntelliJ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResetKind {
    Soft,
    Mixed,
    Hard,
    Keep,
}

impl ResetKind {
    const ALL: [ResetKind; 4] = [ResetKind::Soft, ResetKind::Mixed, ResetKind::Hard, ResetKind::Keep];

    const fn label(self) -> &'static str {
        match self {
            ResetKind::Soft => "Soft",
            ResetKind::Mixed => "Mixed",
            ResetKind::Hard => "Hard",
            ResetKind::Keep => "Keep",
        }
    }

    const fn flag(self) -> &'static str {
        match self {
            ResetKind::Soft => "--soft",
            ResetKind::Mixed => "--mixed",
            ResetKind::Hard => "--hard",
            ResetKind::Keep => "--keep",
        }
    }
}

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(ToString::to_string).collect()
}

fn cherry_pick_args(target: &CommitTarget) -> Vec<String> {
    let sha = target.sha.to_string();
    if target.is_merge() { args(&["cherry-pick", "-m", "1", &sha]) } else { args(&["cherry-pick", &sha]) }
}

fn revert_args(target: &CommitTarget) -> Vec<String> {
    let sha = target.sha.to_string();
    if target.is_merge() {
        args(&["revert", "--no-edit", "-m", "1", &sha])
    } else {
        args(&["revert", "--no-edit", &sha])
    }
}

/// A non-interactive `git rebase -i` that turns the first todo line (the
/// commit itself, when it has no merges after it) from `pick` into `command`.
/// Uncommitted changes are stashed around it.
fn rewrite_args(target: &CommitTarget, command: &str) -> (Vec<String>, Vec<(String, String)>) {
    let sha = target.sha.to_string();
    let base = if target.parent_count == 0 { "--root".to_string() } else { format!("{sha}^") };
    let rebase = args(&[
        "-c",
        "rebase.abbreviateCommands=false",
        "-c",
        "rebase.updateRefs=false",
        "rebase",
        "--interactive",
        "--autostash",
        "--no-autosquash",
        &base,
    ]);
    let short = &sha[..7];
    let editor = format!("sed -i.intellied -e '1s/^pick \\({short}[0-9a-f]*\\) /{command} \\1 /'");
    (rebase, vec![("GIT_SEQUENCE_EDITOR".to_string(), editor)])
}

/// Where a reworded message waits for git to pick it up.
fn message_file(repo: &Repository) -> PathBuf {
    repo.repository_dir_abs_path.join("intellied").join("COMMIT_MESSAGE")
}

/// Runs git in `repo` and returns its stdout.
pub(crate) async fn run_git(
    repo: &Entity<Repository>,
    status: impl Into<Option<&'static str>>,
    args: Vec<String>,
    extra_env: Vec<(String, String)>,
    cx: &mut AsyncWindowContext,
) -> Result<String> {
    let status = status.into().map(Into::into);
    repo.update(cx, |repo, _| {
        repo.send_job(status, move |state, _| async move {
            state.backend.run_command(args, extra_env, state.environment).await
        })
    })
    .await?
}

/// Runs a single git command and reports a failure as a toast titled `action`.
pub(crate) fn run(
    action: &'static str,
    args: Vec<String>,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    run_with_env(action, args, Vec::new(), repo, workspace, window, cx);
}

fn run_with_env(
    action: &'static str,
    args: Vec<String>,
    env: Vec<(String, String)>,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    window.spawn(cx, async move |cx| run_reporting(action, args, env, &repo, &workspace, cx).await).detach();
}

async fn run_reporting(
    action: &'static str,
    args: Vec<String>,
    env: Vec<(String, String)>,
    repo: &Entity<Repository>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) {
    if let Err(error) = run_git(repo, action, args, env, cx).await
        && !show_conflicts(repo, workspace, cx).await
        && let Some(workspace) = workspace.upgrade()
    {
        cx.update(|_, cx| show_error_toast(workspace, action, error, cx)).ok();
    }
}

/// Runs a git command that checks `branch` out, unless another worktree has it open.
fn run_checkout(
    action: &'static str,
    branch: &BranchRef,
    args: Vec<String>,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    let local_name = branch.local_name().to_string();
    window
        .spawn(cx, async move |cx| {
            if !offer_worktree_on_branch(&local_name, &repo, &workspace, cx).await {
                run_reporting(action, args, Vec::new(), &repo, &workspace, cx).await;
            }
        })
        .detach();
}

pub(crate) fn cherry_pick(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    run("cherry-pick", cherry_pick_args(target), repo, workspace, window, cx);
}

pub(crate) fn revert(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    run("revert", revert_args(target), repo, workspace, window, cx);
}

pub(crate) fn checkout(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    run("checkout", args(&["checkout", "--detach", &target.sha.to_string()]), repo, workspace, window, cx);
}

/// Undo Commit: the last commit's changes go back to the index, as `git reset --soft HEAD~1`.
pub(crate) fn undo_commit(repo: Entity<Repository>, workspace: WeakEntity<Workspace>, window: &Window, cx: &App) {
    run("undo commit", args(&["reset", "--soft", "HEAD~1"]), repo, workspace, window, cx);
}

/// Asks for a reset mode, then moves the current branch to the commit.
pub(crate) fn reset_current_branch(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let sha = target.sha.to_string();
    let mut buttons: Vec<&str> = ResetKind::ALL.iter().map(|kind| kind.label()).collect();
    buttons.push("Cancel");
    let answer = window.prompt(
        PromptLevel::Info,
        &format!("Reset the current branch to {}?", target.sha.display_short()),
        Some(
            "Soft: keep all changes, staged.\nMixed: keep all changes, unstaged.\nHard: discard all changes.\nKeep: \
             discard the commits' changes, keep local ones.",
        ),
        &buttons,
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            let Some(kind) = answer.await.ok().and_then(|ix| ResetKind::ALL.get(ix).copied()) else {
                return;
            };
            let args = args(&["reset", kind.flag(), &sha]);
            if let Err(error) = run_git(&repo, "reset", args, Vec::new(), cx).await
                && let Some(workspace) = workspace.upgrade()
            {
                cx.update(|_, cx| show_error_toast(workspace, "reset", error, cx)).ok();
            }
        })
        .detach();
}

/// Compare with Local: the diff from the commit (its merge base with HEAD, when
/// it isn't on the current branch) to the working tree.
pub(crate) fn compare_with_local(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let project = workspace.project().clone();
    BranchDiff::deploy_branch_diff_with_base_ref(
        workspace,
        project,
        repo,
        SharedString::from(target.sha.to_string()),
        window,
        cx,
    );
}

/// New Branch: asks for a name, then creates the branch at the commit and checks it out.
pub(crate) fn new_branch(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    new_branch_from(target.sha.to_string(), target.sha.display_short(), repo, workspace, window, cx);
}

/// Asks for a name, then creates a branch at `start` and checks it out.
pub(crate) fn new_branch_from(
    start: String,
    start_label: String,
    repo: Entity<Repository>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let workspace_handle = cx.weak_entity();
    text_prompt::prompt_for_text(
        workspace,
        format!("New Branch from {start_label}"),
        String::new(),
        false,
        move |name, window, cx| {
            if !name.is_empty() {
                run("create branch", args(&["checkout", "-b", &name, &start]), repo, workspace_handle, window, cx);
            }
        },
        window,
        cx,
    );
}

/// A branch pointing at the right-clicked commit, for its "Branch 'name'" submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BranchRef {
    /// As git shows it: `main`, or `origin/main` for a remote branch.
    pub name: String,
    /// The remote and the branch name on it, for a remote branch.
    pub remote: Option<(String, String)>,
    pub is_current: bool,
}

/// A remote branch's remote and its name there; `None` for a local branch. The longest matching remote
/// wins, in case one remote's name prefixes another's.
pub(crate) fn split_remote<'a>(name: &'a str, remote_names: &[&'a str]) -> Option<(&'a str, &'a str)> {
    remote_names
        .iter()
        .filter_map(|remote| Some((*remote, name.strip_prefix(remote)?.strip_prefix('/')?)))
        .max_by_key(|(remote, _)| remote.len())
}

impl BranchRef {
    /// The branch menu's view of one of the repository's branches.
    pub fn from_branch(branch: &git::repository::Branch) -> Self {
        let name = branch.name().to_string();
        let remote = branch.remote_name().map(|remote| {
            let short = name.strip_prefix(remote).and_then(|rest| rest.strip_prefix('/')).unwrap_or(&name);
            (remote.to_string(), short.to_string())
        });
        Self { name, remote, is_current: branch.is_head }
    }

    /// The branches in a commit's `%D` decorations (`HEAD -> main`, `origin/main`, `tag: v1`, ...).
    /// `remote_names` are the repository's remotes; `origin/HEAD`, a detached `HEAD` and tags are left out.
    pub fn from_decorations(decorations: &[SharedString], remote_names: &[&str]) -> Vec<Self> {
        decorations
            .iter()
            .filter_map(|decoration| {
                let (name, is_current) = match decoration.strip_prefix("HEAD -> ") {
                    Some(name) => (name, true),
                    None => (decoration.as_ref(), false),
                };
                if name == "HEAD" || name.starts_with("tag: ") || name.ends_with("/HEAD") {
                    return None;
                }
                let remote =
                    split_remote(name, remote_names).map(|(remote, branch)| (remote.to_string(), branch.to_string()));
                Some(BranchRef { name: name.to_string(), remote, is_current })
            })
            .collect()
    }

    pub const fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    /// The local branch that checking this one out ends up on.
    pub fn local_name(&self) -> &str {
        self.remote.as_ref().map_or(&self.name, |(_, branch)| branch)
    }

    /// Checkout: a local branch is switched to; a remote one through `git switch`, which
    /// switches to the local branch of that name or creates one tracking the remote.
    fn checkout_args(&self) -> Vec<String> {
        match &self.remote {
            Some((_, branch)) => args(&["switch", branch]),
            None => args(&["checkout", &self.name]),
        }
    }

    /// Checkout and Rebase onto `current`: checks out this (local) branch and rebases it.
    fn checkout_and_rebase_args(&self, current: &str) -> Vec<String> {
        args(&["rebase", "--autostash", current, &self.name])
    }

    /// Rebase the current branch onto this one.
    fn rebase_current_args(&self) -> Vec<String> {
        args(&["rebase", "--autostash", &self.name])
    }

    /// Merge this branch into the current one.
    fn merge_args(&self) -> Vec<String> {
        args(&["merge", "--no-edit", "--autostash", &self.name])
    }

    /// Pull this remote branch into the current one, by rebase or merge.
    fn pull_args(&self, rebase: bool) -> Option<Vec<String>> {
        let (remote, branch) = self.remote.as_ref()?;
        Some(args(&["pull", if rebase { "--rebase" } else { "--no-rebase" }, "--autostash", remote, branch]))
    }

    fn delete_args(&self, force: bool) -> Vec<String> {
        args(&["branch", if force { "-D" } else { "-d" }, &self.name])
    }
}

pub(crate) fn checkout_branch(
    branch: &BranchRef,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    run_checkout("checkout", branch, branch.checkout_args(), repo, workspace, window, cx);
}

pub(crate) fn checkout_and_rebase(
    branch: &BranchRef,
    current: &str,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    run_checkout("rebase", branch, branch.checkout_and_rebase_args(current), repo, workspace, window, cx);
}

pub(crate) fn rebase_current_onto(
    branch: &BranchRef,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    run("rebase", branch.rebase_current_args(), repo, workspace, window, cx);
}

pub(crate) fn merge_into_current(
    branch: &BranchRef,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    run("merge", branch.merge_args(), repo, workspace, window, cx);
}

/// Pull runs without a terminal: a remote that needs a typed password fails instead of hanging.
pub(crate) fn pull_into_current(
    branch: &BranchRef,
    rebase: bool,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    if let Some(args) = branch.pull_args(rebase) {
        let env = vec![("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())];
        run_with_env("pull", args, env, repo, workspace, window, cx);
    }
}

/// Show Diff with Working Tree: the branch diff from the branch (or its merge base with HEAD).
pub(crate) fn diff_branch_with_working_tree(
    branch: &BranchRef,
    repo: Entity<Repository>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let project = workspace.project().clone();
    BranchDiff::deploy_branch_diff_with_base_ref(
        workspace,
        project,
        repo,
        SharedString::from(branch.name.clone()),
        window,
        cx,
    );
}

/// Rename…: asks for a new name for a local branch, prefilled with the current one.
pub(crate) fn rename_branch(
    branch: &BranchRef,
    repo: Entity<Repository>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let old_name = branch.name.clone();
    let workspace_handle = cx.weak_entity();
    text_prompt::prompt_for_text(
        workspace,
        format!("Rename Branch '{old_name}'"),
        old_name.clone(),
        false,
        move |new_name, window, cx| {
            if !new_name.is_empty() && new_name != old_name {
                run("rename branch", args(&["branch", "-m", &old_name, &new_name]), repo, workspace_handle, window, cx);
            }
        },
        window,
        cx,
    );
}

/// Deletes a local branch; one that isn't fully merged is force-deleted only after asking.
pub(crate) fn delete_branch(
    branch: &BranchRef,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    let branch = branch.clone();
    window
        .spawn(cx, async move |cx| {
            let mut result = run_git(&repo, "delete branch", branch.delete_args(false), Vec::new(), cx).await;
            if let Err(error) = &result
                && error.to_string().contains("not fully merged")
            {
                let message = format!("Branch '{}' is not fully merged.", branch.name);
                let answer = cx.update(|window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        &message,
                        Some("Its commits that aren't on another branch will be lost."),
                        &["Delete Anyway", "Cancel"],
                        cx,
                    )
                });
                if let Ok(answer) = answer {
                    if answer.await != Ok(0) {
                        return;
                    }
                    result = run_git(&repo, "delete branch", branch.delete_args(true), Vec::new(), cx).await;
                }
            }
            if let Err(error) = result
                && let Some(workspace) = workspace.upgrade()
            {
                cx.update(|_, cx| show_error_toast(workspace, "delete branch", error, cx)).ok();
            }
        })
        .detach();
}

/// Create Patch: saves the commit as a `git format-patch` file where the user picks.
pub(crate) fn create_patch(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let sha = target.sha.to_string();
    let directory = repo.read(cx).work_directory_abs_path.to_path_buf();
    let path = cx.prompt_for_new_path(&directory, Some(&format!("{}.patch", target.sha.display_short())));
    window
        .spawn(cx, async move |cx| {
            let result = async {
                let Some(path) = path.await?? else {
                    return Ok(());
                };
                let patch =
                    run_git(&repo, "create patch", args(&["format-patch", "-1", "--stdout", &sha]), Vec::new(), cx)
                        .await?;
                cx.background_spawn(async move { std::fs::write(&path, patch).with_context(|| format!("{path:?}")) })
                    .await
            }
            .await;
            if let Err(error) = result
                && let Some(workspace) = workspace.upgrade()
            {
                cx.update(|_, cx| show_error_toast(workspace, "create patch", error, cx)).ok();
            }
        })
        .detach();
}

/// Checks that rewriting the commit is safe: it is on the current branch with no
/// merge commit after it. Returns the remote branches that already contain it.
async fn check_rewrite(
    target: &CommitTarget,
    repo: &Entity<Repository>,
    cx: &mut AsyncWindowContext,
) -> Result<String> {
    let sha = target.sha.to_string();
    anyhow::ensure!(!target.is_merge(), "Merge commits can't be rewritten here.");
    run_git(repo, "check commit", args(&["merge-base", "--is-ancestor", &sha, "HEAD"]), Vec::new(), cx)
        .await
        .context("The commit is not on the current branch.")?;
    let merges =
        run_git(repo, "check commit", args(&["rev-list", "--merges", &format!("{sha}..HEAD")]), Vec::new(), cx).await?;
    anyhow::ensure!(merges.trim().is_empty(), "There are merge commits after this commit; rewrite them by hand.");
    let pushed = run_git(
        repo,
        "check commit",
        args(&["branch", "--remotes", "--contains", &sha, "--format=%(refname:short)"]),
        Vec::new(),
        cx,
    )
    .await?;
    Ok(pushed.split_whitespace().collect::<Vec<_>>().join(", "))
}

/// Asks before rewriting history that is already on a remote.
async fn confirm_rewrite_pushed(pushed_to: &str, cx: &mut AsyncWindowContext) -> bool {
    if pushed_to.is_empty() {
        return true;
    }
    let message = format!("The commit is already pushed to {pushed_to}.");
    let Ok(answer) = cx.update(|window, cx| {
        window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Rewriting it means force-pushing the branch."),
            &["Rewrite Anyway", "Cancel"],
            cx,
        )
    }) else {
        return false;
    };
    answer.await == Ok(0)
}

/// Drop Commit: removes the commit from the current branch, replaying the commits after it.
pub(crate) fn drop_commit(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let target = target.clone();
    let answer = window.prompt(
        PromptLevel::Warning,
        &format!("Drop commit {}?", target.sha.display_short()),
        Some("Its changes are removed from the current branch."),
        &["Drop", "Cancel"],
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            if answer.await != Ok(0) {
                return;
            }
            let result = async {
                let pushed_to = check_rewrite(&target, &repo, cx).await?;
                if !confirm_rewrite_pushed(&pushed_to, cx).await {
                    return Ok(());
                }
                let (args, env) = rewrite_args(&target, "drop");
                run_git(&repo, "drop commit", args, env, cx).await.map(|_| ())
            }
            .await;
            if let Err(error) = result
                && let Some(workspace) = workspace.upgrade()
            {
                cx.update(|_, cx| show_error_toast(workspace, "drop commit", error, cx)).ok();
            }
        })
        .detach();
}

/// Edit Commit Message: asks for the new message (prefilled), then amends the last
/// commit or rewords an older one.
pub(crate) fn edit_message(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let target = target.clone();
    let details = repo.read(cx).show_commit(target.sha.to_string(), cx);
    window
        .spawn(cx, async move |cx| {
            let result = async {
                let details = details.await?;
                let pushed_to = check_rewrite(&target, &repo, cx).await?;
                if !confirm_rewrite_pushed(&pushed_to, cx).await {
                    return Ok(());
                }
                let workspace_entity = workspace.upgrade().context("workspace closed")?;
                let (repo, target, workspace) = (repo.clone(), target.clone(), workspace.clone());
                cx.update(|window, cx| {
                    workspace_entity.update(cx, |workspace_ref, cx| {
                        text_prompt::prompt_for_text(
                            workspace_ref,
                            format!("Edit Commit Message: {}", target.sha.display_short()),
                            details.message.trim_end().to_string(),
                            true,
                            move |message, window, cx| reword(target, message, repo, workspace, window, cx),
                            window,
                            cx,
                        );
                    });
                })?;
                anyhow::Ok(())
            }
            .await;
            if let Err(error) = result
                && let Some(workspace) = workspace.upgrade()
            {
                cx.update(|_, cx| show_error_toast(workspace, "edit commit message", error, cx)).ok();
            }
        })
        .detach();
}

fn reword(
    target: CommitTarget,
    message: String,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    if message.is_empty() {
        return;
    }
    let file = message_file(repo.read(cx));
    window
        .spawn(cx, async move |cx| {
            let result = async {
                let path = file.clone();
                cx.background_spawn(async move {
                    if let Some(dir) = path.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(&path, message)
                })
                .await?;
                let file_arg = file.to_string_lossy().into_owned();
                let (args, env) = if target.is_head {
                    (args(&["commit", "--amend", "--only", "--allow-empty", "--file", &file_arg]), Vec::new())
                } else {
                    let (args, mut env) = rewrite_args(&target, "reword");
                    env.push(("GIT_EDITOR".to_string(), format!("cp '{file_arg}'")));
                    (args, env)
                };
                let result = run_git(&repo, "edit commit message", args, env, cx).await;
                std::fs::remove_file(&file).log_err();
                result.map(|_| ())
            }
            .await;
            if let Err(error) = result
                && let Some(workspace) = workspace.upgrade()
            {
                cx.update(|_, cx| show_error_toast(workspace, "edit commit message", error, cx)).ok();
            }
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use git::Oid;

    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    fn target(parent_count: usize) -> CommitTarget {
        CommitTarget { sha: Oid::from_str(SHA).unwrap(), parent_count, is_head: false }
    }

    #[test]
    fn test_cherry_pick_and_revert_pick_the_first_parent_of_merges() {
        assert_eq!(cherry_pick_args(&target(1)), ["cherry-pick", SHA]);
        assert_eq!(cherry_pick_args(&target(2)), ["cherry-pick", "-m", "1", SHA]);
        assert_eq!(revert_args(&target(1)), ["revert", "--no-edit", SHA]);
        assert_eq!(revert_args(&target(2)), ["revert", "--no-edit", "-m", "1", SHA]);
    }

    #[test]
    fn test_rewrite_args() {
        let (args, env) = rewrite_args(&target(1), "drop");
        assert_eq!(args.last().unwrap(), &format!("{SHA}^"));
        assert!(args.contains(&"--autostash".to_string()));
        assert_eq!(env[0].0, "GIT_SEQUENCE_EDITOR");
        assert_eq!(env[0].1, "sed -i.intellied -e '1s/^pick \\(0123456[0-9a-f]*\\) /drop \\1 /'");
        let (args, _) = rewrite_args(&target(0), "reword");
        assert_eq!(args.last().unwrap(), "--root");
    }

    /// Runs git in `dir`, as the repository's backend would, and returns stdout.
    #[allow(clippy::disallowed_methods)]
    fn git(dir: &std::path::Path, args: &[String], env: &[(String, String)]) -> String {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@e"])
            .args(args)
            .envs(env.iter().cloned())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    fn commit(dir: &std::path::Path, file: &str, message: &str) -> CommitTarget {
        std::fs::write(dir.join(file), message).unwrap();
        git(dir, &args(&["add", file]), &[]);
        git(dir, &args(&["commit", "-qm", message]), &[]);
        let sha = git(dir, &args(&["rev-parse", "HEAD"]), &[]);
        CommitTarget { sha: Oid::from_str(sha.trim()).unwrap(), parent_count: 1, is_head: false }
    }

    fn subjects(dir: &std::path::Path) -> String {
        git(dir, &args(&["log", "--format=%s"]), &[]).trim().replace('\n', ",")
    }

    #[test]
    fn test_rewrite_drops_and_rewords_an_older_commit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &args(&["init", "-q"]), &[]);
        std::fs::write(root.join("base"), "").unwrap();
        git(root, &args(&["add", "base"]), &[]);
        git(root, &args(&["commit", "-qm", "base"]), &[]);
        let second = commit(root, "b", "second");
        commit(root, "c", "third");
        // Uncommitted changes survive the rebase (autostash).
        std::fs::write(root.join("c"), "dirty").unwrap();

        let message = root.join(".git/msg");
        std::fs::write(&message, "second, reworded\n\nbody").unwrap();
        let (rebase, mut env) = rewrite_args(&second, "reword");
        env.push(("GIT_EDITOR".to_string(), format!("cp '{}'", message.display())));
        git(root, &rebase, &env);
        assert_eq!(subjects(root), "third,second, reworded,base");
        assert_eq!(std::fs::read_to_string(root.join("c")).unwrap(), "dirty");

        let reworded = git(root, &args(&["rev-parse", "HEAD~1"]), &[]);
        let target = CommitTarget { sha: Oid::from_str(reworded.trim()).unwrap(), parent_count: 1, is_head: false };
        let (rebase, env) = rewrite_args(&target, "drop");
        git(root, &rebase, &env);
        assert_eq!(subjects(root), "third,base");
        assert!(!root.join("b").exists());
    }

    fn branch_ref(name: &str, remote: Option<(&str, &str)>) -> BranchRef {
        BranchRef {
            name: name.to_string(),
            remote: remote.map(|(remote, branch)| (remote.to_string(), branch.to_string())),
            is_current: false,
        }
    }

    #[test]
    fn test_branch_refs_from_decorations() {
        let decorations: Vec<SharedString> =
            ["HEAD -> main", "origin/main", "origin/HEAD", "my/origin/x", "tag: v1", "feature/a", "HEAD"]
                .into_iter()
                .map(SharedString::from)
                .collect();
        let refs = BranchRef::from_decorations(&decorations, &["origin", "my/origin", "my"]);
        assert_eq!(
            refs,
            [
                BranchRef { is_current: true, ..branch_ref("main", None) },
                branch_ref("origin/main", Some(("origin", "main"))),
                branch_ref("my/origin/x", Some(("my/origin", "x"))),
                branch_ref("feature/a", None),
            ]
        );
    }

    #[test]
    fn test_split_remote() {
        let remotes = ["my", "my/origin"];
        assert_eq!(super::split_remote("my/origin/x/y", &remotes), Some(("my/origin", "x/y")));
        assert_eq!(super::split_remote("my/x", &remotes), Some(("my", "x")));
        assert_eq!(super::split_remote("mybranch", &remotes), None);
    }

    #[test]
    fn test_branch_ref_from_branch() {
        let branch = |ref_name: &str, is_head: bool| git::repository::Branch {
            is_head,
            ref_name: ref_name.to_string().into(),
            upstream: None,
            most_recent_commit: None,
        };
        assert_eq!(
            BranchRef::from_branch(&branch("refs/heads/feature/a", true)),
            BranchRef { is_current: true, ..branch_ref("feature/a", None) }
        );
        assert_eq!(
            BranchRef::from_branch(&branch("refs/remotes/origin/release/1.0", false)),
            branch_ref("origin/release/1.0", Some(("origin", "release/1.0")))
        );
    }

    #[test]
    fn test_branch_ref_args() {
        let local = branch_ref("feature/a", None);
        let remote = branch_ref("origin/main", Some(("origin", "main")));
        assert_eq!(local.checkout_args(), ["checkout", "feature/a"]);
        assert_eq!(remote.checkout_args(), ["switch", "main"]);
        assert_eq!((local.local_name(), remote.local_name()), ("feature/a", "main"));
        assert_eq!(local.checkout_and_rebase_args("main"), ["rebase", "--autostash", "main", "feature/a"]);
        assert_eq!(remote.rebase_current_args(), ["rebase", "--autostash", "origin/main"]);
        assert_eq!(remote.merge_args(), ["merge", "--no-edit", "--autostash", "origin/main"]);
        assert_eq!(remote.pull_args(true).unwrap(), ["pull", "--rebase", "--autostash", "origin", "main"]);
        assert_eq!(remote.pull_args(false).unwrap(), ["pull", "--no-rebase", "--autostash", "origin", "main"]);
        assert_eq!(local.pull_args(true), None);
        assert_eq!(local.delete_args(false), ["branch", "-d", "feature/a"]);
        assert_eq!(local.delete_args(true), ["branch", "-D", "feature/a"]);
    }

    #[test]
    fn test_reset_kinds() {
        assert_eq!(ResetKind::ALL.map(ResetKind::flag), ["--soft", "--mixed", "--hard", "--keep"]);
        assert_eq!(ResetKind::ALL.map(ResetKind::label), ["Soft", "Mixed", "Hard", "Keep"]);
    }
}
