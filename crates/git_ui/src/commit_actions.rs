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
async fn run_git(
    repo: &Entity<Repository>,
    status: &'static str,
    args: Vec<String>,
    extra_env: Vec<(String, String)>,
    cx: &mut AsyncWindowContext,
) -> Result<String> {
    repo.update(cx, |repo, _| {
        repo.send_job(Some(status.into()), move |state, _| async move {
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
    window
        .spawn(cx, async move |cx| {
            if let Err(error) = run_git(&repo, action, args, Vec::new(), cx).await
                && let Some(workspace) = workspace.upgrade()
            {
                cx.update(|_, cx| show_error_toast(workspace, action, error, cx)).ok();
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
    let sha = target.sha.to_string();
    let workspace_handle = cx.weak_entity();
    text_prompt::prompt_for_text(
        workspace,
        format!("New Branch from {}", target.sha.display_short()),
        String::new(),
        false,
        move |name, window, cx| {
            if !name.is_empty() {
                run("create branch", args(&["checkout", "-b", &name, &sha]), repo, workspace_handle, window, cx);
            }
        },
        window,
        cx,
    );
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

    #[test]
    fn test_reset_kinds() {
        assert_eq!(ResetKind::ALL.map(ResetKind::flag), ["--soft", "--mixed", "--hard", "--keep"]);
        assert_eq!(ResetKind::ALL.map(ResetKind::label), ["Soft", "Mixed", "Hard", "Keep"]);
    }
}
