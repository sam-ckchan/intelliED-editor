//! IntelliJ's "Push All up to Here": pushes a commit of the current branch and the ones before it that its remote
//! branch doesn't have, after a window has shown them.

use std::rc::Rc;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use git::Oid;
use gpui::App;
use gpui::AsyncWindowContext;
use gpui::Context;
use gpui::DismissEvent;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::PromptLevel;
use gpui::Render;
use gpui::WeakEntity;
use gpui::Window;
use gpui::uniform_list;
use project::git_store::Repository;
use ui::prelude::*;
use workspace::ModalView;
use workspace::Workspace;

use crate::commit_actions::CommitTarget;
use crate::commit_actions::run_git;
use crate::git_panel::GitPanel;
use crate::picker_prompt;

/// What a push does, as shown before it. Read again and compared when it is confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PushPlan {
    pub sha: String,
    pub branch: String,
    pub remote: String,
    pub remote_branch: String,
    /// The branch has no upstream yet, or it is gone.
    pub sets_upstream: bool,
    /// The newest commit of the remote branch, as of the last fetch; `None` if the push creates it.
    remote_tip: Option<String>,
    branch_tip: String,
    /// Newest first.
    commits: Rc<Vec<PushedCommit>>,
    /// Commits of the branch after `sha`, which stay local.
    newer: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PushedCommit {
    short: String,
    title: String,
}

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(ToString::to_string).collect()
}

/// Lists the commits that HEAD has and its upstream, or without one any remote branch, doesn't.
pub(crate) fn unpushed_args(upstream: Option<&str>) -> Vec<String> {
    args(&["rev-list", "HEAD", "--not", upstream.unwrap_or("--remotes")])
}

pub(crate) fn parse_unpushed(output: &str) -> impl Iterator<Item = Oid> + '_ {
    output.lines().filter_map(|line| line.parse().ok())
}

/// Where the current branch is pushed to. The remote is that of the normal push.
#[derive(Debug, PartialEq, Eq)]
struct Destination {
    branch: String,
    branch_tip: String,
    /// `None`: nothing says which one.
    remote: Option<String>,
    /// The upstream's name on the remote and here.
    upstream: Option<(String, String)>,
}

const BRANCH_FORMAT: &str = "--format=%(objectname)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(\
                             upstream:track)%00%(push:remotename)";

fn parse_destination(branch: &str, output: &str) -> Result<Destination> {
    let fields: Vec<&str> = output.trim_end_matches('\n').split('\0').collect();
    let [tip, upstream, remote, remote_ref, track, push_remote] = fields[..] else {
        bail!("The branch {branch} wasn't found");
    };
    if remote == "." {
        let local = remote_ref.strip_prefix("refs/heads/").unwrap_or(remote_ref);
        bail!("{branch} follows the local branch {local}, not one on a remote");
    }
    let named = |name: &str| (!name.is_empty()).then(|| name.to_string());
    let push_to = named(push_remote).or_else(|| named(remote));
    let remote_branch = remote_ref.strip_prefix("refs/heads/").filter(|_| !upstream.is_empty() && track != "[gone]");
    let upstream = remote_branch.map(|name| {
        let here = if push_remote.is_empty() || push_remote == remote {
            upstream.to_string()
        } else {
            format!("refs/remotes/{push_remote}/{name}")
        };
        (name.to_string(), here)
    });
    Ok(Destination { branch: branch.to_string(), branch_tip: tip.to_string(), remote: push_to, upstream })
}

async fn read_destination(git: &mut impl AsyncFnMut(Vec<String>) -> Result<String>) -> Result<Destination> {
    let branch = git(args(&["symbolic-ref", "--quiet", "--short", "HEAD"])).await;
    let branch = branch.map_err(|_| anyhow::anyhow!("No branch is checked out"))?;
    let branch = branch.trim();
    let output = git(args(&["for-each-ref", BRANCH_FORMAT, &format!("refs/heads/{branch}")])).await?;
    parse_destination(branch, &output)
}

/// What pushing `sha` to `remote` does, or why it can't be done.
async fn read_plan(
    sha: &str,
    destination: Destination,
    remote: String,
    git: &mut impl AsyncFnMut(Vec<String>) -> Result<String>,
) -> Result<PushPlan> {
    let Destination { branch, branch_tip, upstream, .. } = destination;
    let sets_upstream = upstream.is_none();
    let (remote_branch, here) = upstream.unwrap_or_else(|| (branch.clone(), format!("refs/remotes/{remote}/{branch}")));
    let name = format!("{remote}/{remote_branch}");
    git(args(&["merge-base", "--is-ancestor", sha, &branch_tip]))
        .await
        .map_err(|_| anyhow::anyhow!("The commit is not on {branch}"))?;
    let remote_tip = git(args(&["rev-parse", "--verify", "--quiet", &format!("{here}^{{commit}}")])).await.ok();
    let remote_tip = remote_tip.map(|tip| tip.trim().to_string());
    if let Some(tip) = &remote_tip {
        let theirs = git(args(&["rev-list", "--count", tip, "--not", &branch_tip])).await?;
        match theirs.trim() {
            "0" => {}
            "1" => bail!("{name} has a commit that {branch} doesn't have. Update {branch} first"),
            count => bail!("{name} has {count} commits that {branch} doesn't have. Update {branch} first"),
        }
    }
    let known = remote_tip.clone().unwrap_or_else(|| format!("--remotes={remote}"));
    let log = git(args(&["log", "--topo-order", "--format=%h%x00%s", sha, "--not", &known])).await?;
    let commits = log.lines().filter_map(|line| line.split_once('\0'));
    let commits: Vec<_> =
        commits.map(|(short, title)| PushedCommit { short: short.to_string(), title: title.to_string() }).collect();
    if let Some(tip) = &remote_tip {
        anyhow::ensure!(!commits.is_empty(), "The commit is already on {name}");
        // On another side of a merge than the remote branch: only the merge commit comes after both.
        git(args(&["merge-base", "--is-ancestor", tip, sha])).await.map_err(|_| {
            anyhow::anyhow!("The commit doesn't come after the newest one of {name}. Push from their merge commit on")
        })?;
    }
    let newer = git(args(&["rev-list", "--count", &branch_tip, "--not", sha])).await?;
    let newer = newer.trim().parse().context("The newer commits can't be counted")?;
    Ok(PushPlan {
        sha: sha.to_string(),
        branch,
        remote,
        remote_branch,
        sets_upstream,
        remote_tip,
        branch_tip,
        commits: Rc::new(commits),
        newer,
    })
}

impl PushPlan {
    fn title(&self) -> String {
        format!("Push \"{}\" to \"{}/{}\"", self.branch, self.remote, self.remote_branch)
    }

    /// What else the push does to the remote and the branch, if anything.
    fn note(&self) -> Option<String> {
        let name = format!("{}/{}", self.remote, self.remote_branch);
        match (self.sets_upstream, &self.remote_tip) {
            (true, None) => Some(format!("Creates \"{name}\" and sets it as the upstream")),
            (true, Some(_)) => Some(format!("Sets \"{name}\" as the upstream")),
            (false, None) => Some(format!("Creates \"{name}\"")),
            (false, Some(_)) => None,
        }
    }

    fn summary(&self) -> String {
        let commits = |count: usize| if count == 1 { "1 commit".to_string() } else { format!("{count} commits") };
        let stays = match self.newer {
            0 => "No newer commits stay on this Mac".to_string(),
            1 => "1 newer commit stays on this Mac".to_string(),
            count => format!("{count} newer commits stay on this Mac"),
        };
        format!("{} to push. {stays}", commits(self.commits.len()))
    }

    /// The branch on the remote, as `git push` takes it.
    pub fn remote_ref(&self) -> String {
        format!("refs/heads/{}", self.remote_branch)
    }

    /// Makes the pushed branch the upstream. `git push --set-upstream` only does so for a branch, not for a commit.
    pub fn set_upstream_args(&self) -> Vec<Vec<String>> {
        let key = |name: &str| format!("branch.{}.{name}", self.branch);
        vec![args(&["config", &key("remote"), &self.remote]), args(&["config", &key("merge"), &self.remote_ref()])]
    }

    /// Fails if the branch or its remote branch isn't as it was when the plan was made.
    pub async fn check_unchanged(&self, repo: &Entity<Repository>, cx: &mut AsyncWindowContext) -> Result<()> {
        let mut git = async |args| run_git(repo, None, args, Vec::new(), cx).await;
        self.check_with(&mut git).await
    }

    async fn check_with(&self, git: &mut impl AsyncFnMut(Vec<String>) -> Result<String>) -> Result<()> {
        let now = async {
            let destination = read_destination(git).await?;
            read_plan(&self.sha, destination, self.remote.clone(), git).await
        };
        let same = now.await.is_ok_and(|now| now == *self);
        anyhow::ensure!(
            same,
            "\"{}\" or \"{}/{}\" changed while the window was open. Try again to see what a push does now",
            self.branch,
            self.remote,
            self.remote_branch
        );
        Ok(())
    }
}

/// Says why nothing was pushed.
pub(crate) fn show_refusal(error: &anyhow::Error, window: &mut Window, cx: &mut App) {
    let detail = format!("{error:#}");
    let answer = window.prompt(PromptLevel::Warning, "Nothing was pushed", Some(&detail), &["OK"], cx);
    cx.spawn(async move |_| answer.await.ok()).detach();
}

/// Shows what pushing `target` does and pushes it once that is confirmed.
pub(crate) fn push_up_to_here(
    target: &CommitTarget,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let sha = target.sha.to_string();
    window
        .spawn(cx, async move |cx| {
            let result = async {
                let Some(plan) = plan_push(&sha, &repo, &workspace, cx).await? else {
                    return Ok(());
                };
                workspace.update_in(cx, |workspace, window, cx| {
                    let handle = cx.weak_entity();
                    workspace.toggle_modal(window, cx, |_, cx| PushModal::new(plan, repo, handle, cx));
                })
            }
            .await;
            if let Err(error) = result {
                cx.update(|window, cx| show_refusal(&error, window, cx)).ok();
            }
        })
        .detach();
}

/// `None` if the user picked no remote.
async fn plan_push(
    sha: &str,
    repo: &Entity<Repository>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<Option<PushPlan>> {
    let destination = read_destination(&mut async |args| run_git(repo, None, args, Vec::new(), cx).await).await?;
    let remote = match destination.remote.clone() {
        Some(remote) => remote,
        None => {
            let remotes = run_git(repo, None, args(&["remote"]), Vec::new(), cx).await?;
            let remotes: Vec<SharedString> = remotes.lines().map(|name| name.to_string().into()).collect();
            anyhow::ensure!(!remotes.is_empty(), "There is no remote to push to. Add one first");
            let workspace = workspace.clone();
            let picked = cx.update(|window, cx| {
                picker_prompt::prompt("Pick which remote to push to", remotes.clone(), workspace, window, cx)
            })?;
            let Some(picked) = picked.await else {
                return Ok(None);
            };
            remotes[picked].to_string()
        }
    };
    let mut git = async |args| run_git(repo, None, args, Vec::new(), cx).await;
    read_plan(sha, destination, remote, &mut git).await.map(Some)
}

struct PushModal {
    plan: PushPlan,
    repo: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
}

impl PushModal {
    fn new(plan: PushPlan, repo: Entity<Repository>, workspace: WeakEntity<Workspace>, cx: &Context<Self>) -> Self {
        Self { plan, repo, workspace, focus_handle: cx.focus_handle() }
    }

    fn push(&self, window: &Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
        let (plan, repo, workspace) = (self.plan.clone(), self.repo.clone(), self.workspace.clone());
        window.defer(cx, move |window, cx| {
            let Some(panel) = workspace.upgrade().and_then(|workspace| workspace.read(cx).panel::<GitPanel>(cx)) else {
                return;
            };
            panel.update(cx, |panel, cx| panel.push_up_to(plan, repo, window, cx));
        });
    }
}

impl EventEmitter<DismissEvent> for PushModal {}
impl ModalView for PushModal {}
impl Focusable for PushModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PushModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const ROW: f32 = 1.5;
        const MOST_ROWS: usize = 12;
        let commits = self.plan.commits.clone();
        let rows = commits.len().clamp(1, MOST_ROWS) as f32;
        let list = uniform_list("push-commits", commits.len(), move |range, _, _| {
            let row = |commit: &PushedCommit| {
                h_flex()
                    .h(rems(ROW))
                    .w_full()
                    .gap_2()
                    .child(Label::new(commit.short.clone()).size(LabelSize::Small).color(Color::Muted))
                    .child(div().min_w_0().flex_1().child(Label::new(commit.title.clone()).truncate()))
            };
            commits[range].iter().map(row).collect()
        });
        v_flex()
            .key_context("GitPush")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.push(window, cx)))
            .elevation_2(cx)
            .w(rems(40.))
            .p_3()
            .gap_2()
            .child(Headline::new(self.plan.title()).size(HeadlineSize::XSmall))
            .children(self.plan.note().map(|note| Label::new(note).color(Color::Muted)))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_1()
                    .border_color(cx.theme().colors().border)
                    .bg(cx.theme().colors().editor_background)
                    .child(list.h(rems(ROW * rows)).w_full()),
            )
            .child(Label::new(self.plan.summary()).color(Color::Muted))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("push-cancel", "Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("push-confirm", "Push")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| this.push(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::path::PathBuf;

    use futures::executor::block_on;

    use super::*;

    /// A repository with the commits `1` to `4` on `main` in `work`, and a bare one named `origin` next to it.
    struct Repo {
        dir: tempfile::TempDir,
    }

    impl Repo {
        fn new() -> Self {
            let repo = Self { dir: tempfile::tempdir().unwrap() };
            std::fs::create_dir(repo.work()).unwrap();
            repo.git(&["init", "-q", "--bare", "-b", "main", "../origin"]);
            repo.git(&["init", "-q", "-b", "main"]);
            repo.git(&["remote", "add", "origin", "../origin"]);
            for title in ["1", "2", "3", "4"] {
                repo.commit(title);
            }
            repo
        }

        fn work(&self) -> PathBuf {
            self.dir.path().join("work")
        }

        fn git(&self, args: &[&str]) -> String {
            run(&self.work(), args.iter().map(ToString::to_string).collect()).unwrap()
        }

        fn commit(&self, title: &str) {
            self.git(&["commit", "-q", "--allow-empty", "-m", title]);
        }

        fn sha(&self, revision: &str) -> String {
            self.git(&["rev-parse", revision]).trim().to_string()
        }

        fn plan(&self, revision: &str) -> Result<PushPlan> {
            let mut git = async |args| run(&self.work(), args);
            block_on(async {
                let destination = read_destination(&mut git).await?;
                let remote = destination.remote.clone().unwrap_or_else(|| "origin".to_string());
                read_plan(&self.sha(revision), destination, remote, &mut git).await
            })
        }

        /// Pushes as `GitPanel::push_up_to` does.
        fn push(&self, plan: &PushPlan) -> Result<()> {
            block_on(plan.check_with(&mut async |args| run(&self.work(), args)))?;
            run(&self.work(), args(&["push", &plan.remote, &format!("{}:{}", plan.sha, plan.remote_ref())]))?;
            if plan.sets_upstream {
                for args in plan.set_upstream_args() {
                    run(&self.work(), args)?;
                }
            }
            Ok(())
        }

        fn unpushed(&self, upstream: Option<&str>) -> Vec<String> {
            let output = run(&self.work(), unpushed_args(upstream)).unwrap();
            let titles = parse_unpushed(&output).map(|sha| self.git(&["log", "-1", "--format=%s", &sha.to_string()]));
            titles.map(|title| title.trim().to_string()).collect()
        }
    }

    #[allow(clippy::disallowed_methods, reason = "a test may block")]
    fn run(dir: &Path, args: Vec<String>) -> Result<String> {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@e", "-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()?;
        anyhow::ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        Ok(String::from_utf8(output.stdout)?)
    }

    fn titles(plan: &PushPlan) -> Vec<&str> {
        plan.commits.iter().map(|commit| commit.title.as_str()).collect()
    }

    #[test]
    fn test_pushes_some_of_the_commits() {
        let repo = Repo::new();
        repo.git(&["push", "-q", "-u", "origin", "main~3:refs/heads/main"]);
        repo.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
        assert_eq!(repo.unpushed(Some("refs/remotes/origin/main")), ["4", "3", "2"]);
        let plan = repo.plan("main~1").unwrap();
        assert_eq!(plan.title(), "Push \"main\" to \"origin/main\"");
        assert_eq!((titles(&plan), plan.note()), (vec!["3", "2"], None));
        assert_eq!(plan.summary(), "2 commits to push. 1 newer commit stays on this Mac");
        repo.push(&plan).unwrap();
        assert_eq!(repo.sha("origin/main"), repo.sha("main~1"));
        assert_eq!(repo.unpushed(Some("refs/remotes/origin/main")), ["4"]);

        assert_eq!(repo.plan("main~2").unwrap_err().to_string(), "The commit is already on origin/main");
        let plan = repo.plan("main").unwrap();
        assert_eq!(plan.summary(), "1 commit to push. No newer commits stay on this Mac");
        repo.push(&plan).unwrap();
        assert_eq!(repo.sha("origin/main"), repo.sha("main"));
    }

    #[test]
    fn test_creates_the_remote_branch_and_sets_the_upstream() {
        let repo = Repo::new();
        repo.git(&["push", "-q", "origin", "main~2:refs/heads/main"]);
        repo.git(&["checkout", "-q", "-b", "feature/a.b"]);
        repo.commit("5");
        assert_eq!(repo.unpushed(None), ["5", "4", "3"]);
        let plan = repo.plan("HEAD~1").unwrap();
        assert_eq!(plan.title(), "Push \"feature/a.b\" to \"origin/feature/a.b\"");
        assert_eq!(plan.note().unwrap(), "Creates \"origin/feature/a.b\" and sets it as the upstream");
        assert_eq!((titles(&plan), plan.newer), (vec!["4", "3"], 1));
        repo.push(&plan).unwrap();
        assert_eq!(repo.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]).trim(), "origin/feature/a.b");
        assert_eq!(repo.sha("@{upstream}"), repo.sha("HEAD~1"));

        // Deleted on the remote: it is created again.
        repo.git(&["push", "-q", "origin", ":refs/heads/feature/a.b"]);
        let plan = repo.plan("HEAD").unwrap();
        assert!(plan.sets_upstream && plan.remote_tip.is_none());
        // It is there already, but isn't the upstream.
        repo.push(&plan).unwrap();
        repo.git(&["branch", "--unset-upstream"]);
        repo.commit("6");
        let plan = repo.plan("HEAD").unwrap();
        assert_eq!((titles(&plan), plan.note().unwrap().starts_with("Sets \"origin/")), (vec!["6"], true));
    }

    #[test]
    fn test_upstream_with_another_name() {
        let repo = Repo::new();
        repo.git(&["push", "-q", "origin", "main~2:refs/heads/team/release"]);
        repo.git(&["branch", "-q", "--set-upstream-to=origin/team/release"]);
        let plan = repo.plan("main~1").unwrap();
        assert_eq!(plan.title(), "Push \"main\" to \"origin/team/release\"");
        repo.push(&plan).unwrap();
        assert_eq!(repo.sha("origin/team/release"), repo.sha("main~1"));
        run(&repo.work(), args(&["rev-parse", "--verify", "origin/main"])).unwrap_err();
    }

    #[test]
    fn test_merge_commit() {
        let repo = Repo::new();
        repo.git(&["push", "-q", "-u", "origin", "main"]);
        repo.git(&["checkout", "-q", "-b", "side", "main~1"]);
        repo.commit("side");
        repo.git(&["checkout", "-q", "main"]);
        repo.commit("5");
        repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);
        repo.commit("6");
        // It doesn't have what is already on the remote branch.
        let error = repo.plan("side").unwrap_err().to_string();
        assert!(error.contains("doesn't come after the newest one of origin/main"), "{error}");
        let plan = repo.plan("main~1").unwrap();
        let mut pushed = titles(&plan);
        pushed.sort();
        assert_eq!((pushed, plan.newer), (vec!["5", "merge", "side"], 1));
        repo.push(&plan).unwrap();
        assert_eq!(repo.sha("origin/main"), repo.sha("main~1"));
    }

    #[test]
    fn test_refuses_what_is_out_of_date() {
        let repo = Repo::new();
        repo.git(&["push", "-q", "-u", "origin", "main~3:refs/heads/main"]);
        repo.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
        let plan = repo.plan("main~1").unwrap();
        repo.commit("5");
        let error = repo.push(&plan).unwrap_err().to_string();
        assert!(error.contains("changed while the window was open"), "{error}");
        assert_eq!(repo.sha("origin/main"), repo.sha("main~4"));

        // Someone else pushed, which isn't known here yet: git refuses.
        let plan = repo.plan("main").unwrap();
        repo.git(&["clone", "-q", "../origin", "../other"]);
        let other = repo.dir.path().join("other");
        run(&other, args(&["commit", "-q", "--allow-empty", "-m", "theirs"])).unwrap();
        run(&other, args(&["push", "-q"])).unwrap();
        assert!(repo.push(&plan).unwrap_err().to_string().contains("rejected"));
        repo.git(&["fetch", "-q"]);
        assert_eq!(
            repo.plan("main").unwrap_err().to_string(),
            "origin/main has a commit that main doesn't have. Update main first"
        );
    }

    #[test]
    fn test_no_place_to_push_to() {
        let repo = Repo::new();
        repo.git(&["branch", "other", "main~1"]);
        repo.git(&["checkout", "-q", "other"]);
        assert_eq!(repo.plan("main").unwrap_err().to_string(), "The commit is not on other");
        repo.git(&["branch", "-q", "--set-upstream-to=main"]);
        assert_eq!(
            repo.plan("other").unwrap_err().to_string(),
            "other follows the local branch main, not one on a remote"
        );
        repo.git(&["checkout", "-q", "--detach"]);
        assert_eq!(repo.plan("other").unwrap_err().to_string(), "No branch is checked out");
    }

    #[test]
    fn test_parse_destination() {
        let parse = |fields: &[&str]| parse_destination("a", &(fields.join("\0") + "\n"));
        let to = parse(&["1", "refs/remotes/up/b", "up", "refs/heads/b", "[ahead 1]", "up"]).unwrap();
        assert_eq!((to.remote.as_deref(), to.upstream), (Some("up"), Some(("b".into(), "refs/remotes/up/b".into()))));
        // Pushed to another remote than it is pulled from.
        let to = parse(&["1", "refs/remotes/up/b", "up", "refs/heads/b", "", "mine"]).unwrap();
        assert_eq!(
            (to.remote.as_deref(), to.upstream),
            (Some("mine"), Some(("b".into(), "refs/remotes/mine/b".into())))
        );
        let to = parse(&["1", "refs/remotes/up/b", "up", "refs/heads/b", "[gone]", "up"]).unwrap();
        assert_eq!((to.remote.as_deref(), to.upstream), (Some("up"), None));
        let to = parse(&["1", "", "", "", "", ""]).unwrap();
        assert_eq!((to.remote, to.upstream), (None, None));
        parse_destination("a", "").unwrap_err();
    }
}
