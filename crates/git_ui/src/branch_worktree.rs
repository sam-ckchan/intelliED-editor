//! Git checks a branch out in one worktree at a time. Choosing one that another worktree has open
//! offers to go there instead of failing with git's error; a second checkout is never forced.

use std::path::Path;
use std::path::PathBuf;

use ed_actions::SwitchWorktree;
use git::repository::Worktree as GitWorktree;
use git_ui_core::worktree_service::handle_switch_worktree;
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
    let shows_worktree = |workspace: &Workspace, cx: &gpui::App| {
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
    fn test_worktree_detail() {
        assert!(worktree_detail(Path::new("/tmp/agent")).starts_with("It is checked out in /tmp/agent."));
    }
}
