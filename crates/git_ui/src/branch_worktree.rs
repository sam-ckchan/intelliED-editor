//! Git checks a branch out in one worktree at a time. Choosing one that another worktree has open
//! offers to go there instead of failing with git's error; a second checkout is never forced.

use std::path::Path;
use std::path::PathBuf;

use anyhow::Result;
use ed_actions::SwitchWorktree;
use git::repository::CreateWorktreeTarget;
use git::repository::Worktree as GitWorktree;
use git_ui_core::notifications::show_error_toast;
use git_ui_core::worktree_service::handle_switch_worktree;
use gpui::App;
use gpui::AsyncWindowContext;
use gpui::Context;
use gpui::Entity;
use gpui::PromptLevel;
use gpui::TaskExt as _;
use gpui::WeakEntity;
use gpui::Window;
use project::git_store::Repository;
use util::ResultExt as _;
use workspace::OpenMode;
use workspace::Workspace;
use workspace::workspace_windows;

use crate::commit_actions::BranchRef;

/// The worktree that has the local branch `branch` checked out.
fn worktree_on_branch<'a>(worktrees: &'a [GitWorktree], branch: &str) -> Option<&'a GitWorktree> {
    worktrees.iter().find(|worktree| {
        worktree.ref_name.as_ref().and_then(|ref_name| ref_name.strip_prefix("refs/heads/")) == Some(branch)
    })
}

/// Opens a worktree in its own window, or brings forward the window that already shows it.
pub(crate) fn open_worktree_window(
    workspace: &mut Workspace,
    path: PathBuf,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let shows_worktree = |workspace: &Workspace, cx: &App| {
        workspace.project().read(cx).visible_worktrees(cx).any(|tree| *tree.read(cx).abs_path() == *path)
    };
    if shows_worktree(workspace, cx) {
        return;
    }
    let open = workspace_windows(cx)
        .into_iter()
        .find(|handle| handle.read(cx).is_ok_and(|workspace| shows_worktree(workspace, cx)));
    match open {
        Some(handle) => {
            handle.update(cx, |_, window, _| window.activate_window()).log_err();
        }
        None => {
            workspace.open_workspace_for_paths(OpenMode::NewWindow, vec![path], window, cx).detach_and_log_err(cx);
        }
    }
}

/// If another worktree has the local branch `branch` open, asks whether to go there and returns
/// `true`: the branch can't be checked out here.
pub(crate) async fn offer_worktree_on_branch(
    branch: &str,
    repo: &Entity<Repository>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> bool {
    let is_current = repo.read_with(cx, |repo, _| {
        repo.branch.as_ref().is_some_and(|current| !current.is_remote() && current.name() == branch)
    });
    if is_current {
        return false;
    }
    let Some(Ok(worktrees)) = repo.update(cx, |repo, _| repo.worktrees()).await.log_err() else {
        return false;
    };
    // Without its folder there is nothing to open: git's error names the worktree to prune.
    let Some(worktree) = worktree_on_branch(&worktrees, branch).filter(|worktree| worktree.path.is_dir()) else {
        return false;
    };
    let main_path = worktrees.iter().find(|worktree| worktree.is_main).map(|worktree| worktree.path.as_path());
    let name = worktree.directory_name(main_path);
    let path = worktree.path.clone();

    let message = format!("Branch '{branch}' is open in another worktree.");
    let detail = worktree_detail(&path);
    let answer = cx.update(|window, cx| {
        window.prompt(
            PromptLevel::Info,
            &message,
            Some(&detail),
            &["Open in New Window", "Switch to Worktree", "Cancel"],
            cx,
        )
    });
    let Ok(answer) = answer else {
        return true;
    };
    let answer = answer.await;
    workspace
        .update_in(cx, |workspace, window, cx| match answer {
            Ok(0) => open_worktree_window(workspace, path, window, cx),
            Ok(1) => handle_switch_worktree(workspace, &SwitchWorktree { path, display_name: name }, window, None, cx),
            _ => {}
        })
        .log_err();
    true
}

/// The worktree that git names as the reason why a branch can't be deleted.
fn worktree_using_branch(error: &str) -> Option<&Path> {
    let (_, path) = error.split_once("used by worktree at '").or_else(|| error.split_once("checked out at '"))?;
    path.lines().next()?.strip_suffix('\'').map(Path::new)
}

/// If `error` is about another worktree that uses the branch, says which one, offers to open it, and
/// returns `true`.
pub(crate) async fn explain_branch_in_use(
    branch: &str,
    error: &anyhow::Error,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> bool {
    let error = error.to_string();
    let Some(path) = worktree_using_branch(&error) else {
        return false;
    };
    let message = format!("Branch '{branch}' can't be deleted: another worktree uses it.");
    let is_there = path.is_dir();
    let detail = branch_in_use_detail(path, is_there);
    let answers: &[&str] = if is_there { &["Open in New Window", "Cancel"] } else { &["OK"] };
    let answer = cx.update(|window, cx| window.prompt(PromptLevel::Info, &message, Some(&detail), answers, cx));
    let Ok(answer) = answer else {
        return true;
    };
    if answer.await == Ok(0) && is_there {
        let path = path.to_path_buf();
        workspace.update_in(cx, |workspace, window, cx| open_worktree_window(workspace, path, window, cx)).log_err();
    }
    true
}

fn branch_in_use_detail(path: &Path, is_there: bool) -> String {
    let next = if is_there {
        "Check out another branch there or remove that worktree first."
    } else {
        "Its folder is gone: run `git worktree prune` first."
    };
    format!("It is used by the worktree at {}. {next}", path.display())
}

/// Open in New Worktree: checks `branch` out in a new worktree and opens that in its own window.
pub(crate) fn open_in_new_worktree(
    branch: &BranchRef,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &App,
) {
    let branch = branch.clone();
    window
        .spawn(cx, async move |cx| {
            if offer_worktree_on_branch(branch.local_name(), &repo, &workspace, cx).await {
                return;
            }
            // The toolbar shows it while git writes the files.
            let started = workspace.update(cx, |workspace, cx| {
                let idle = workspace.active_worktree_creation().label.is_none();
                if idle {
                    workspace.set_active_worktree_creation(Some(branch.local_name().to_string().into()), false, cx);
                }
                idle
            });
            if !started.unwrap_or(false) {
                return;
            }
            let created = create_worktree(&branch, &repo, cx).await;
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.set_active_worktree_creation(None, false, cx);
                    match created {
                        Ok(path) => open_worktree_window(workspace, path, window, cx),
                        Err(error) => show_error_toast(cx.entity(), "worktree create", error, cx),
                    }
                })
                .log_err();
        })
        .detach();
}

async fn create_worktree(
    branch: &BranchRef,
    repo: &Entity<Repository>,
    cx: &mut AsyncWindowContext,
) -> Result<PathBuf> {
    let worktrees = repo.update(cx, |repo, _| repo.worktrees()).await??;
    let (path, created) = repo.update(cx, |repo, _| {
        let local_ref = format!("refs/heads/{}", branch.local_name());
        let has_local = repo.branch_list.iter().any(|branch| branch.ref_name == local_ref);
        let name = free_worktree_name(branch.local_name(), |name| {
            repo.path_for_new_linked_worktree(name)
                .is_ok_and(|path| path.exists() || worktrees.iter().any(|worktree| worktree.path == path))
        });
        let path = repo.path_for_new_linked_worktree(&name)?;
        let created = repo.create_worktree(worktree_target(branch, has_local), path.clone());
        anyhow::Ok((path, created))
    })?;
    created.await??;
    Ok(path)
}

/// As for Checkout, a remote branch means its local branch, created to track it if there is none.
fn worktree_target(branch: &BranchRef, has_local: bool) -> CreateWorktreeTarget {
    let branch_name = branch.local_name().to_string();
    match &branch.remote {
        Some((remote, name)) if !has_local => {
            CreateWorktreeTarget::NewBranch { branch_name, base_sha: Some(format!("refs/remotes/{remote}/{name}")) }
        }
        _ => CreateWorktreeTarget::ExistingBranch { branch_name },
    }
}

/// The branch's name as one folder, numbered when `is_taken`.
fn free_worktree_name(branch: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let name = branch.replace('/', "-");
    let mut free = name.clone();
    let mut number = 2;
    while is_taken(&free) {
        free = format!("{name}-{number}");
        number += 1;
    }
    free
}

fn worktree_detail(path: &Path) -> String {
    format!("It is checked out in {}. Git allows a branch in only one worktree at a time.", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worktree(path: &str, ref_name: Option<&str>) -> GitWorktree {
        GitWorktree {
            path: path.into(),
            ref_name: ref_name.map(|name| name.to_string().into()),
            sha: "0123456".into(),
            is_main: false,
            is_bare: false,
        }
    }

    #[test]
    fn test_worktree_on_branch() {
        let worktrees = [
            worktree("/repo", Some("refs/heads/main")),
            worktree("/detached", None),
            worktree("/agent", Some("refs/heads/agent/task")),
        ];
        let path = |branch| worktree_on_branch(&worktrees, branch).map(|worktree| worktree.path.clone());
        assert_eq!(path("agent/task"), Some("/agent".into()));
        assert_eq!(path("main"), Some("/repo".into()));
        assert_eq!(path("task"), None);
        assert_eq!(path("other"), None);
    }

    #[test]
    fn test_worktree_using_branch() {
        let path = |error| worktree_using_branch(error).map(|path| path.to_string_lossy().into_owned());
        assert_eq!(
            path("Git command failed: error: cannot delete branch 'a/b' used by worktree at '/tmp/it's here'\n"),
            Some("/tmp/it's here".into())
        );
        assert_eq!(path("error: Cannot delete branch 'a' checked out at '/tmp/a'"), Some("/tmp/a".into()));
        assert_eq!(path("error: the branch 'a' is not fully merged."), None);
    }

    #[test]
    fn test_branch_in_use_detail() {
        let detail = |is_there| branch_in_use_detail(Path::new("/tmp/a"), is_there);
        assert!(detail(true).starts_with("It is used by the worktree at /tmp/a. Check out another branch"));
        assert!(detail(false).ends_with("run `git worktree prune` first."));
    }

    #[test]
    fn test_worktree_target() {
        let local = BranchRef { name: "a/b".into(), remote: None, is_current: false };
        let remote =
            BranchRef { name: "origin/a/b".into(), remote: Some(("origin".into(), "a/b".into())), is_current: false };
        let existing = CreateWorktreeTarget::ExistingBranch { branch_name: "a/b".into() };
        assert_eq!(worktree_target(&local, true), existing);
        assert_eq!(worktree_target(&remote, true), existing);
        assert_eq!(
            worktree_target(&remote, false),
            CreateWorktreeTarget::NewBranch {
                branch_name: "a/b".into(),
                base_sha: Some("refs/remotes/origin/a/b".into())
            }
        );
    }

    #[test]
    fn test_free_worktree_name() {
        assert_eq!(free_worktree_name("agent/task", |_| false), "agent-task");
        assert_eq!(
            free_worktree_name("agent/task", |name| ["agent-task", "agent-task-2"].contains(&name)),
            "agent-task-3"
        );
    }

    #[test]
    fn test_worktree_detail() {
        assert!(worktree_detail(Path::new("/tmp/agent")).starts_with("It is checked out in /tmp/agent."));
    }
}
