# Git

## Decision

Git support is local-only. There is no notion of a hosting provider (GitHub,
GitLab, …): remote URLs are never parsed into web links, and the `git` crate
makes no HTTP requests.

No git binary is bundled. All git operations use the system `git` found on the
repository's `$PATH`; if none is found, the repository is not opened.

## Behaviour

- Every repository is trusted (there is no restricted mode): git runs with
  the user's own config, so hooks, credential helpers, `core.sshCommand` and
  external diff tools all apply. Only `core.fsmonitor` and
  `log.showSignature` are forced off.
- Editing git's global config (`~/.gitconfig` or
  `$XDG_CONFIG_HOME/git/config`, `~/.config/git/config` by default) refreshes
  local repositories, as git reads both.
- No permalinks: the editor's Copy/Open Permalink to Line, the file
  Copy/Open File Permalink actions and their menu entries are removed.
- No pull requests: the `git::CreatePullRequest` action is removed, and a
  successful push only shows a toast with "View Log"; PR/MR links in push
  output are not surfaced.
- Commits show no remote links: blame and commit tooltips show no PR number,
  the blame context menu has no "Open Commit Permalink", and the commit view
  and git graph have no "View on <provider>" button. Remote branches in the
  branch picker use a generic server icon.
- The `git_hosting_providers` setting is removed.
- Commit author avatars are removed everywhere (blame gutter, blame and commit
  tooltips, commit view, git graph). Authors are shown by
  name/email only.
- The `git.blame` settings group (`show_avatar`) is removed.
- No inline blame: the cursor-line blame (end of line or status bar), the
  `git.inline_blame` settings, `editor::ToggleGitBlameInline` and the "Inline
  Git Blame" menu toggle are removed. The `editor::BlameHover` cursor popover
  is removed too. The only blame UI is the gutter (`git::Blame`), see "Blame".
- The diff base is always HEAD: gutter hunks, file status colours and
  `git::Diff` show working changes. The `git.diff_base` setting, the
  `git::DiffHead`/`git::ToggleDiffBase` actions and the "Diff Against Default
  Branch" editor menu toggle are removed. Branch diffs remain available
  explicitly via `git::DiffBranch` / Compare With Branch.
- A file over 5 MB isn't compared with HEAD in the editor: no gutter hunks and no restoring of single lines there, and a
  toast says so when it is opened. The comparison took up to 13 times the file's size in memory. Its diff from the
  Commit window loads HEAD's version all the same.
- The HEAD text behind a file's diff is only syntax-parsed once that diff can
  show deleted lines (the file, or its staged index, differs from HEAD); after
  that it stays parsed. Every open buffer has a HEAD diff (gutter), so
  unchanged files would otherwise hold a second syntax tree each.
- Lists of many files (project search, the usages' "Show Code", problems) load
  HEAD's version only for files that come on the screen, unfolded, and keep it
  then. It took two thirds of the memory of a big search. So next / previous
  change there skip files that were not on the screen yet.
- There are no `git` settings; the former defaults are hardcoded: git status
  and diffs always on; gutter hunks in tracked files, recalculated without
  debounce; unstaged hunks filled, staged hollow; stage/restore hunk buttons
  shown; git panel paths show the file name first; the branch picker shows
  commit authors; file diffs open showing the full file; linked worktrees are
  created under `<repo parent>/worktrees/<repo name>/`.

## Worktrees

- The branch popup's Worktrees tab and `git::Worktree` list the repository's
  worktrees, whoever made them.
- Git checks a branch out in one worktree at a time. Choosing one that another
  worktree has open (branch popup, Checkout, Checkout and Rebase; for a remote
  branch, its local branch) asks to open that worktree in a new window (first,
  as it is often an agent's and only to be looked at) or to switch this window
  to it. A second checkout is never forced (`branch_worktree`). When that
  worktree's folder is gone, git's error shows, naming what to prune.
- Open in New Worktree (a branch's menu) checks the branch out in a new
  worktree in the usual place, in a folder named after it (`agent/task` is
  `agent-task`, numbered if taken), and opens that in a new window; this window
  stays as it is. A remote branch means its local branch, as for Checkout,
  created to track it if there is none. Nothing is fetched.
- Opening a worktree in a new window brings forward the window that already
  shows it, if any: two windows on one worktree would overwrite each other's
  changelists.

## Active folder and repository

- The project has one active folder (a visible worktree) and an optional
  active repository: the innermost repository containing the folder, or a
  repository nested inside it that was picked explicitly. Picking a repository
  also makes its folder active. Both are session-only.
- The window header's project menu is the only switcher (no repository picker
  in the git panel or Git History); `git::SelectRepo` and
  `title_bar::ToggleProjectMenu` open it. It lists every open folder, each
  followed by the repositories nested in it (submodules, vendored repositories)
  as indented rows, with branch, a dot when it has changes, and a check on the
  active row; then recent projects. Nested rows can't be removed. The menu's
  folder section shows whenever there is more than one row.
- A folder outside any repository can be picked: the header then shows only
  its name (no worktree / branch, no Git History button in the mode switch) and the
  git panel offers to initialize a repository.
- Two folders in one repository are separate rows; the check follows the one
  picked. With a nested repository active the header reads
  `folder/path/to/repo`.
- Focusing a file makes its folder and innermost repository active (none for
  a file outside any repository).
- A window opens on its first folder, whichever repository is found first. Folders keep the order in which they were
  opened, or were dragged to in the Project window, also when the window comes back from the recent projects.
- With more than one folder, one can be marked as the main project (Project window, right click, Mark as Main Project).
  It is listed first and is the active folder when the window opens, and stays first when others are dragged. The mark
  belongs to that set of folders and lives in `projects.json`, never in a project. It stays when another folder is added
  or removed. Opening a file of another folder still makes that one active, so the header, the branch picker and the Git
  window always show the same repository.
- When the active repository is removed, the active folder's own repository
  takes over (or none); when the active folder is removed, any remaining
  repository does.

## Git panel

- The panel never names the repository or branch: the window header right
  above does. The row above the commit card only holds the remote button
  (Fetch / Push / Pull / Publish), and is left out without one.
- There is one Pull: `git pull --rebase --autostash`. No merge pull, so local
  commits never produce merge commits, and uncommitted changes don't block
  the pull.
  - Dirty buffers that have a file are saved first (autostash rewrites files
    on disk); cancelling a save cancels the pull. Untitled buffers are left
    alone.
  - Git owns the stash, so a rebase that stops on conflicts keeps the
    uncommitted changes until `rebase --continue` / `--abort` reapplies them.
    The stop opens the Conflicts window (see Resolving conflicts).
  - While a rebase is stopped on conflicts (git's `rebase-merge` /
    `rebase-apply` state directory exists; `REBASE_HEAD` can go stale) the remote
    button row shows "Rebase in progress" with Abort and Continue
    (`git::RebaseAbort` / `git::RebaseContinue`) instead; while files are in
    conflict, Resolve… (`git::ResolveConflicts`) takes Continue's place. Abort
    and Continue save dirty buffers first.
  - Actions that don't apply mid-rebase are disabled rather than left to
    fail or confuse: commit / amend, uncommit, fetch / pull / push and the
    stash entries. Staging, restoring and resolving stay available. Branch
    switching is not gated.
  - When the reapplied changes conflict with what was pulled, the pull still
    succeeds: the Conflicts window opens, and the toast says the changes are
    still in the stash, to be dropped after resolving.
  - Trade-off: staged changes come back unstaged, and local merge commits are
    linearised.

- After a pull that brought in commits, the Git tool window shows them in a new
  tab, "Updated from origin/main since <time>": IntelliJ's Update Info, as a log
  of just those commits (`LogSource::Range`, from the branch before the pull to
  its upstream, so rebased local commits aren't in it). The time is when the
  branch last took in its upstream, from its reflog, or when it was created
  here. The tab opens without taking the focus from the editor, also when the
  pull stopped on conflicts. The repository's log tab is opened next to it if
  it wasn't.
- A pull that brought in nothing shows "Nothing new from origin/main" for 5
  seconds.
- Update works on any local branch. One that isn't checked out is fast-forwarded to its upstream without a
  checkout (`GitRepository::update_branch`), with the same tab and message. It fails, changing nothing, when
  the branch has commits of its own and the upstream has new ones, or is checked out in another worktree.
- The tab and the message name the upstream of the branch that was updated, not of the checked-out one, and
  by its name on the remote when the local one differs. Without an upstream, the branch of the same name on
  the remote is used; when there is none, the update fails with git's message.

### Resolving conflicts

- When a pull, a rebase (each time it stops), or a cherry-pick, revert, merge
  or rebase from a commit or branch menu leaves files in conflict, IntelliJ's
  Conflicts window opens instead of an error toast (`conflicts_modal`). It
  lists the unmerged files (`git ls-files -u`) with Accept Yours, Accept
  Theirs and Merge… (double-click); cmd and shift select several. A file one
  side deleted says so and can only be accepted. Once all are resolved,
  Continue Rebase (or enter) goes on; it is never automatic.
- "Yours" is always the user's own work: in a rebase, and for changes coming
  out of the stash, that is git's "theirs" (index stage 3), as in IntelliJ.
- Merge… opens the merge editor as a tab (`merge_view`): yours, result and
  theirs side by side. The result starts as the base and is a scratch buffer:
  the file is only written, and staged, by Apply. Each change waits to be
  accepted (») or ignored (×) from either side; accepting both sides of a
  conflict appends the second. Non-conflicting changes are applied from the
  toolbar, not on their own; "Resolve Simple Conflicts" merges conflicts whose
  sides changed different words. Undo and redo also bring back what was
  settled. The panes scroll together, matched change by change.
- `merge_model` is the three-way merge: changes of the two sides that overlap
  or touch are one conflict, as in git.
- Not done: IntelliJ's compare and whitespace options, and binary files (they
  can be accepted, not merged).

- The Commit tool window has IntelliJ's two tabs, "Commit" and "Shelf", in
  its header in place of the title (`Panel::render_title`). There is no
  History tab: commit history lives in Git History mode only.
- The commit message editor is a box in the editor colour
  (`editor_background`, slightly rounded), spanning the dock's full width
  (no extra inset). The branch row and commit
  text then share one left edge. No divider lines above or below: the branch
  row, last-commit row and title-length warning sit directly on the
  tool window island. The box stays when collapsed (just the commit
  button row) or filling the panel.
- There is no commit modal: the commit editor lives only in the panel, with a
  single top-right button that toggles filling the panel. While filled, the
  button stays visible in the accent colour (like the pane zoom toggle) so the
  expanded state is obvious. `git::Commit` /
  `git::Amend` from outside the editor open the panel and focus its commit
  editor (amend loads the last commit message) instead of opening a modal.
- Not configurable: docked left only (360px default width), always has a
  status bar button, shows status icons (labels keep the default colour),
  folder icons, per-file and total diff stats, and no commit
  title length warning. Clicking an entry opens the project diff;
  a double click opens the full file diff (see there). The commit editor starts
  expanded. `git init` falls back to `main` when git has no
  `init.defaultBranch`. Untracked files are not folded in the project diff.
- Everything under a changelist (or another group's header) is one step in from it, in the tree and in the
  flat list.
- The files of a changelist (or other section) are grouped by module, by folder or not at all: the same
  grouping, and the same choice, as a commit's changed files list (`file_grouping`), so picking one in either
  place changes both and is kept across restarts. It is in the view options menu, in place of a tree/list
  switch; sorting by path or name is only offered for the flat list.
  - A group's row stands for exactly the files shown under it, whatever is done with it: ticking, moving to a
    changelist, discarding. A module's folder can hold other modules, whose files are not among them, so the
    row's menu names the number of files. Ignoring a group ignores its folder only when every new file in it is
    under that row, else each file, and never the whole repository.
  - Each grouping keeps what is collapsed in it.
  - The project diff lists files folder by folder in both the module and the folder grouping.
- The other view options (sections: changelist/none/status/staging, sort by path/name) are session-wide state
  shared by every git panel and project diff, not persisted; each launch starts grouped by changelist.
- Removing untracked files uses "Delete" wording everywhere (menu items,
  prompts, errors, `git::DeleteUntrackedFiles`), matching the project panel,
  even though files are moved to the system trash. Never say "Trash".

## Changelists

IntelliJ's changelists: named groups of changed files, purely local
bookkeeping that git never sees.

- Stored per repository (per linked worktree) in
  `<git dir>/intellied/changelists.json`, inside the git dir, so they never
  show up as an untracked file. One panel owns them; a second
  window on the same repository would overwrite the other's edits.
- There is always at least one changelist ("Changes" at first) and exactly one
  active, shown in bold. A changed tracked file belongs to the changelist it
  was moved to, else to the one that was active when it first changed; files
  are forgotten once they have no changes (committed, reverted, shelved), so
  they go to the active list when they change again. Statuses that are still
  empty (before the first scan) never clear the assignments.
- Grouped by changelist, the list shows Conflicts, then every changelist in
  order (empty ones too, unless the only one is the default and nothing
  changed), then "Unversioned Files" (untracked only; a staged new file is in
  a changelist).
- Checkboxes stay git staging: a changelist's header checkbox stages or
  unstages its files, and committing commits what is staged. With nothing
  staged, "Commit Tracked" still commits every changelist's tracked files.
- A changelist header's context menu: New Changelist…, Delete Changelist (not
  the active one; its files move to the active list), Set Active Changelist,
  Edit Changelist… (rename, `f2`), Shelve Changes…. Names are trimmed,
  non-empty and unique.
- A file's context menu adds Move Files to Another Changelist… (`cmd-shift-m`:
  a picker of the other changelists plus "New Changelist…"), New Changelist…
  and Shelve Changes…. Moving untracked files stages them (IntelliJ's "add to
  VCS").

## Shelf

IntelliJ's shelf, separate from git's stash.

- A shelved changelist is one patch file,
  `<common git dir>/intellied/shelf/<unix ms>.patch`: a `Subject: <name>`
  line, then a binary-safe `git diff HEAD` of the tracked files (staged and
  unstaged together, no rename detection, prefixes and colour forced so the
  user's diff config can't break it) and a `/dev/null` diff for each
  untracked file. `git apply` skips the header. Its file list is read from
  the `diff --git` lines.
- Shelve Changes… (selection or a whole changelist; name defaults to the
  changelist's) saves dirty buffers, writes the patch, then reverts it from
  the working tree (`git apply --reverse`) and resets those paths in the
  index. If the revert fails nothing changed, so the patch is deleted again.
- The Shelf tab lists shelves newest first (name, file count, relative date),
  expandable to their files. Context menu: Unshelve (`git apply`, all or
  nothing; on success the patch is deleted, the files come back unstaged and
  into the active changelist), Open Patch (also double click), Delete (asks
  first).

## Git History mode

Commit history is kept apart from editing, in the Git tool window docked
under the editors (`ui-layout.md`): its own pane group holding the git graph.
A commit's diff opens in the editor instead, as IntelliJ opens it in an
editor tab, so it gets the full editor area rather than the tool window's
strip. The workspace is in Git History mode
while focus is inside the tool window and in Editor mode while it is in the
editors or docks; the tool window stays open either way until hidden (`cmd-9`
with focus inside, the Git stripe button, or closing its last tab). Where the
points below say Git History "is shown", read: has focus.

- An icon-only, segmented "Editor" / "Git History" switch at the end of the
  window header, after Go Back / Go Forward, switches modes (`ui-layout.md`).
  It is shown whenever the project is in a git repository. "Git
  History" (`mode::GitHistory`) follows the active repository (the folder picked
  in the window header): it returns to the active history tab if that tab belongs
  to the active repository, otherwise it opens (or reuses) that repository's
  graph. A tab belongs to its graph's repository, or to the repository of the
  commit in its sidebar. Mode-switching actions live in the `mode`
  namespace (`mode::Editor`, `mode::GitHistory`), one per mode.
- While Git History is shown, picking another folder (changing the active
  repository) applies the same rule, so the history switches to that
  repository's graph; tabs of other repositories stay open. Picking a folder
  or repository from the header menu while Git History is shown always brings
  its repository graph to the front (`git_graph::Open`), even when it is
  already the active one, so re-picking the current folder leaves a commit tab
  or another repository's graph. The active tab has no fill: it shows full-contrast text and an
  accent-coloured icon, while inactive tabs are muted. Both show the ghost
  hover background, so the filled pill no longer pulls focus from the content.
- There is no Git Graph button;
  picking a folder in the window header returns to its graph (below). The history area is
  its own pane group, apart from the editor panes: normal panes (folder tabs,
  card, the same toolbar items as editor panes) that split like editor panes:
  dragging a tab to a pane edge, `pane::Split*`, and "open to the side"
  (Option-click on a preview button) all split within the history group and
  stay in Git History mode. As in Editor mode, splitting for "open to the
  side" neither activates nor focuses the new pane: focus stays where it was,
  and the focused pane is always the active one. Preview actions from the keyboard target the
  history tab when Git History is shown.
  Its tab bars have, on the focused pane, Zoom
  (back/forward is the window header's, shared with Editor mode); there is no New… menu, since files and terminals belong
  to Editor mode. Zoom shows only that pane, without the commit sidebar
  (as zooming hides docks, other panes and the status bar in Editor mode). Every history tab is read-only, so the tab context menu
  leaves out "Close Multibuffers". History tabs and
  splits are not restored after a restart, but survive switching modes.
- The graph opens in the active history pane (the last focused one); a commit
  view opens in the active editor pane and switches to Editor mode. Reopening
  a graph or commit that is already open activates or replaces its tab in
  whichever pane holds it (a commit tab dragged into a history pane stays
  there). An emptied history pane closes
  unless it is the last one.
- The graph opens only in a history pane (`git_graph::Open` / File History),
  and switches to Git History mode. Commit views (from the graph, blame,
  commit tooltips, the stash picker and the git panel) open in the editor. A new repository-wide graph is always the first tab of its pane.
  The repository-wide graph tab is permanent (`Item::is_permanent`): it has no
  close button, no Pin/Unpin entries, and every close path (Close, Close All,
  middle click, max tabs) skips it, so Git History mode is left through the
  window header switch. File history graphs close as usual.
- "Open Revision" (the buffer header button, "Open File" elsewhere) on a
  commit diff excerpt opens that revision as a read-only tab beside the diff:
  in the editor for a diff in the editor, in the active history pane while
  Git History is shown. Buffers that are project files always open in the
  editor. The revision tab keeps its commit's
  sidebar, with the file revealed (folders expanded, row highlighted) whenever
  the tab is focused. It shows the minimap like any editor: "active editor"
  means the active item of the pane shown in the current mode (the active
  history pane in Git History mode), not the last active editor pane.
- Revisions get go to definition (cmd+hover underline, cmd+click, shift for
  the type) and find references from the project's language servers, answered
  for the file as it is now: language servers only know the current project,
  so revisions are never sent to them. When the line is unchanged between the
  revision and the current file, the request goes to the same spot in the
  current file. Otherwise the word is looked up by exact name in the project's
  symbols, preferring the revision's own file when it defines it; references
  then come from that definition, only when the name matches exactly one. A
  name that no longer exists gets no result. Results are current project
  files, so opening one switches to Editor mode. The commit diff does the
  same on its new side (added and unchanged lines); a commit's diff and its
  revision tabs share the current files they keep open. Deleted lines, and the
  old side of a split diff, get none: in any diff, a deleted line's text isn't
  in the buffer, so definitions and references are never asked for there.
- A revision's right-click menu disables, as in any read-only editor, Rename,
  Format, Code Actions, Cut and Paste.
- Focusing a dock panel or an editor pane (opening a file, Open File in Project
  from a commit, File Finder, …) switches back to Editor mode, leaving the
  Git tool window open. Closing the last tab of the last history pane hides it.
- A preview (Markdown, tabular data) of a revision keeps its commit's sidebar,
  since the sidebar follows the commit the active tab belongs to.
- Git History is laid out like IntelliJ's Git Log: the branches tree on the
  left (inside the repository graph, below), the log in the middle, and the
  commit details on the right.
- The commit details panel is a flat, resizable sidebar on the right of the
  history tabs. Top to bottom: the changed files, author,
  date, branches and tags, email and SHA, then the message: IntelliJ has the message first, but a long
  one would hide the rest in a short tool window. Another commit starts scrolled to the top.
  The branches are all those the commit is on, local and remote, not only those that point at it, as the
  same labels: first the refs at the commit, then the other branches, the checked-out one leading; four
  at most before "Show N more". They load in the background. The panel's width is shared by every history tab. It
  shows the active tab's commit: the graph's selected commit or the commit
  view's commit. It has no close button; the graph selects the newest commit
  whenever it has commits and nothing selected, whether they were already
  loaded (graph reopened) or arrive later (unless a specific commit is being
  selected, e.g. "Show in Git History"), so the sidebar is always shown except
  for an empty history. One rule (`select_newest_if_unselected`) serves both.
- The line between the changed files and the commit under them can be dragged. The height is one for every commit
  and kept across restarts (`<data dir>/commit-details-height`); a double click goes back to the default, what
  the commit's text needs, up to half. Both sides keep a minimum height, and in a tool window too short for the
  saved height the commit gives way first.
- Its changed files rows match the git panel's (row height, padding, tree
  indent and guides, icon gap, default-size labels), sharing the git panel's
  constants, so the list reads the same in Editor and Git History mode.
- The list is grouped by module and then folder (the default, as in IntelliJ), by folder, or not at all
  (`file_grouping`); every group shows its number of files. The button beside "N Changed Files" picks one,
  for every list and across restarts (`<data dir>/changed-files-grouping`). A module is a folder with a Gradle,
  Maven, Cargo or Go build file on disk, its `src/<source set>` a module of its own, named
  `project.backend.shop.main`; a removed module is still told by its `src/<source set>/java`. Without
  modules the list is grouped by folder. A long module name is cut at its start, as its end tells it apart.
- Expand All and Collapse All (IntelliJ's two buttons) are above the list and in the Commit window's header, for
  the folders and modules. In the Commit window Collapse All leaves the changelists open; Expand All opens them
  too. In its flat list they fold the changelists and Unversioned Files, and in its Shelf tab the shelved changes;
  without a row that folds the buttons are left out. The arrow keys and shift-click skip rows that are folded away.
  A commit's flat list has no such buttons. Every diff tab of several files has the same two for its files.
- In a file history graph (View History / File History), the sidebar reveals
  that file in each selected commit's changed files (folders expanded, row
  highlighted, scrolled into view once the files load).

## Commit view

- The diff card has no header of its own; commit details are in the history
  sidebar. The toolbar has the multibuffer diff controls (unified/split diff,
  Expand All and Collapse All, which folds every file to its header row) on the left and the commit's +/- line counts and
  "Show in Git History" on the right. Hunk navigation and
  staging buttons are left out: the diff is read-only.
- "Show in Git History" opens the graph of the commit's own repository, not
  the active one, so it works in multi-root projects.
- Clicking a changed file in the sidebar scrolls the diff to it, bringing the
  commit view's tab and pane to the front and focusing it. In the graph,
  it opens the whole commit view and scrolls to that file; there is no "View
  Commit" button, since clicking a file is the way in.
- Opening from the graph reuses the diff the sidebar already loaded instead of
  reading the commit from git again. The commit view builds files
  concurrently, the clicked file first, and inserts each one as soon as it is
  ready, so it scrolls to the clicked file without waiting for the rest of the
  commit. The scroll puts the file's header at the top and is anchored inside
  that file, so files inserted above it while loading don't move it out of view.
- Opening a commit from blame (gutter click, the blame tooltip's SHA button,
  "Open Git Blame Commit") scrolls to the blamed file the same way.
- The commit message keeps its line breaks (soft breaks render as hard
  breaks), since commit bodies are hard-wrapped.
- While one of the commit's revision tabs, or a preview of one, is active,
  clicking a changed file opens that file's revision instead (like "Open Revision" on its excerpt, so it
  follows the preview-tab settings and lands on the first hunk). The click
  always acts on the visible tab's mode: diff stays diff, revision stays
  revision.

## Full file diff

One changed file, complete, its two revisions side by side: every unchanged line shows, both sides scroll
together, and it opens at the first change.

- From a double click or Enter on a file, in the changed files of a commit or range and in the Commit window; from
  "Open Full File Diff" in their menus and in a file header's menu in a commit's, a range's or an uncommitted
  changes tab; and from the button "Full File Diff" that such a header shows on hover. A single click still goes to
  the file in the diff of all of them, so a double click leaves that tab open too. Not in the branch diff.
- A commit's or range's is a commit view limited to the file (`InitialFile::FullDiff`), a tab of its own per file,
  with Previous / Next Change in its toolbar. A local change's is `SoloDiffView`, the last commit against the file
  on disk, whichever of the staged and unstaged tabs it was opened from; it can also be reduced to the changes.
- An added or deleted file has one empty side, as has every file of a first commit. Git is asked for no renames, so
  a renamed file is listed as a deleted and an added one; the full file diff of either pairs the two when they share
  half their text, as git does. A renamed local file isn't paired. A binary file says that it isn't shown; a local
  one can't be opened, and a message says so.
- The changed files take the keyboard with Tab from the log or a click on a folder: arrows move and expand or
  collapse, Enter opens. In the Commit window Enter opens the full file diff and `ctrl-enter` the diff of all.

## What a diff compares

- Every git diff tab says in its toolbar what it compares, `old → new`, then the branch and the worktree's folder,
  with the same in words and in full in the tooltip (`diff_comparison`). It gives way to the search field.
- A commit is compared with its parent (`4f93ff2 → ce89bc3`), a first commit with `nothing`. A range starts before
  its older commit, so that is `ce89bc3^ → b1a8513`, with the number of commits; selected commits with others
  between them are `ce89bc3 … b1a8513`. Two commits that don't follow from
  each other are compared as they are. Local changes are `HEAD ce89bc3`, `Staged` or `Working tree`.
- The branch is one the commit is on, the checked-out one if it is among them, `+2` standing for two others that
  the tooltip lists; for two diverged commits, that of each. A linked worktree has the worktree icon, and its main
  one in the tooltip.
- Tab titles: `ce89bc3 — <start of the subject>`, `ce89bc3..b1a8513 — 3 commits`, `pin.rs — ce89bc3` or
  `pin.rs — ce89bc3..b1a8513` for a full file, `pin.rs — Working tree` for a local one. A tab keeps showing what it was
  opened for: selecting other commits in the log changes the changed files there, not the tab.

## Line numbers of a diff

A click on a line's number opens the version of the file that the line is in, at that line, and the number's tooltip
says which: "Open index.tsx at aef4775".

- The left side opens the older version (for a renamed file under its old name), the right side the newer one. In the
  unified diff a deleted line, which has its old number, opens the older version, any other line the newer.
- A commit's older version is its first parent's, a range's the one before its first commit; of selected commits with
  others between them, each file's part has its own two. For local changes the
  left is `HEAD` or what is staged and the right the file on disk, which can be edited; in Staged Changes the right
  is what is staged. In the branch diff the left is the version where the branches parted, under the branch's name.
- A version is a read-only tab named after it, `aef4775 - index.tsx` or `Staged - index.tsx`. One that is open is
  used again, and the preview tab of one version isn't replaced by the other's.
- An added or deleted file has nothing to open on its empty side, and the tooltip says so. "Open File" and
  "Open Revision" of a deleted file open the version before.

## Changed files context menu

Right-clicking a changed file in the commit details sidebar (graph or commit
view) offers:

- "Open Full File Diff": see above.
- "Open Revision": opens the file's revision tab at that commit. From the
  graph this opens the commit view, then its revision.
- "Open File in Project": opens the file from the project in Editor mode. If
  the path is no longer a file in the project (moved or deleted since the
  commit), a toast says so instead. The commit diff's buffer header menu has
  the same entry (same label, same behaviour), shown only while the file is in
  the project.
- The commit diff's buffer header menu leaves out "Reveal In Project Panel"
  and "Open in Terminal": the excerpt is a revision, not the project file.
- Changed file rows have no hover tooltip, so it doesn't compete with the
  menu.

## Copy Branch Name

- The right-click menu of a branch has Copy Branch Name wherever one is shown: the branches tree, the commit menu's
  "Branch 'name'" submenu, the labels in the log and the commit details, the rows of the branch popup, and the branch
  in the toolbar. It copies the full name as shown (`feature/login`, `origin/feature/login`), and a toast says which
  (`git_ui_core::copy_name`). A label that stands for several refs copies the one it shows. Tag labels have Copy Tag.
- A click on a branch label copies the name only in the commit details, where a click does nothing else; the tooltip
  says so.

## Commit context menu

Right-clicking a commit in the log selects it (the details sidebar follows)
and opens IntelliJ's commit menu. Every entry is a `git_graph::*` action on
the selected commit, so the shortcuts also work in the log:

- Copy Revision Number (`cmd-alt-shift-c`), Copy Tag (when tagged), Create
  Patch… (`git format-patch -1`, saved where the user picks), Cherry-Pick
  (`-m 1` for merges).
- Checkout Revision (detached HEAD), Compare with Local (the branch diff
  from the commit, or its merge base with HEAD, to the working tree).
- Reset Current Branch to Here… (asks Soft / Mixed / Hard / Keep), Revert
  Commit (`--no-edit`, `-m 1` for merges), Undo Commit (HEAD only:
  `reset --soft HEAD~1`, the changes come back staged).
- Drop Commit (asks first), through a non-interactive `rebase -i --autostash`
  whose todo's first line becomes `drop` (`GIT_SEQUENCE_EDITOR`). Refused for
  merge commits, commits not on the current branch, or with merges after them
  (a plain rebase would flatten those); asks first when the commit is already
  on a remote branch. IntelliJ's Edit Commit Message is left out: amending is
  in the Commit window.
- Push All up to Here…: pushes the commit and the older unpushed ones of the
  current branch (`push <remote> <sha>:refs/heads/<remote branch>`, never
  forced); newer commits stay local. Only for commits of the current branch
  that its remote branch doesn't have.
  - A window always asks first: Push "branch" to "remote/branch" with the
    upstream's real name, the commits, and how many newer ones stay on this
    Mac. Enter pushes, `escape` cancels.
  - Without an upstream it creates "remote/branch" and sets it as the upstream.
    The remote is the one the normal push uses: the push remote, else the only
    one, else a picker asks.
  - What the window showed is read again on Push. If the branch, its upstream or
    the remote branch changed since, nothing is pushed and a message says so.
  - Refused with the reason when the remote branch has commits the branch
    doesn't (as of the last fetch; git's own rejection otherwise, with the
    toast of the normal push), and on the other side of a merge than the remote
    branch.
- New Branch… (`cmd-alt-n`: created at the commit and checked out), New
  Tag….
- Every branch pointing at the commit (local or remote; not tags,
  `origin/HEAD` or a detached HEAD) adds a "Branch 'name'" submenu before
  New Branch…, as in IntelliJ:
  - Checkout (not for the current branch; a remote branch goes through
    `git switch <name>`, which uses or creates the local tracking branch),
    Open in New Worktree (not for the current branch; see Worktrees),
    New Branch from 'name'…, and for a local branch Checkout and Rebase onto
    'current' (`rebase <current> <branch>`).
  - Show Diff with Working Tree (the branch diff from it).
  - With a current branch other than this one: Rebase 'current' onto 'name'
    and Merge 'name' into 'current' (`--no-edit`); for a remote branch also
    Pull into 'current' Using Rebase / Using Merge (`pull <remote> <branch>`).
    Pull has no terminal (`GIT_TERMINAL_PROMPT=0`), so a remote that needs a
    typed password fails instead of hanging.
  - Delete for a local branch other than the current one: `branch -d`,
    and `-D` only after asking when it isn't fully merged. When another worktree uses the branch, a message names
    that worktree and offers to open it; git never deletes such a branch.
  - Rebase, merge and pull use `--autostash`, so uncommitted changes don't
    block them. Conflicts stop as usual: the Commit panel shows the rebase
    or merge in progress.
- Filter by This User: limits the log to the commit's author.
- Go to Child Commit (`left`) / Go to Parent Commit (`right`): the nearest
  loaded child, the first parent.
- While a rebase is stopped, the entries that move HEAD or rewrite history
  are disabled.
- Left out: Show Repository at Revision, Fixup / Squash Into, Interactive
  Rebase from Here, and Open on GitHub (no hosting providers); in the branch submenu, In All Repositories, Compare with
  'current' and deleting remote branches.

## Commit range

A combined diff of several commits selected in the log: of a range between two
ends, or of only the selected ones when others lie between them (next section).

- Shift-click a second commit, or `shift-up` / `shift-down`, picks the other
  end; cmd-click adds a single commit or takes it out. A plain click or arrow
  goes back to one commit. A reload collapses the range to the commit last
  picked.
- The diff is the tree before the older end against the newer end (the empty
  tree for a root commit), so every file has two real sides and the changed
  files operations work: "Open Revision" is the file at the newer end.
- When the older end is not an ancestor of the newer (two branches), the two
  trees are compared instead, shown as `older ↔ newer`.
- The log highlights the commits the diff sums up (`older^..newer`), not the
  rows between the ends: rows of another branch stay unhighlighted, and merged
  side branches are included. Until the range has loaded only the ends show.
- The sidebar shows, in place of the message and author, the commit count, both
  ends ("to" the newer, "from" the older) with their short SHA and ref chips,
  and the list of commits; clicking one goes to that commit (in the log:
  selects it; in a range diff: opens its diff). An end no ref points at shows a
  muted chip of its closest branch (`main~3`, from `git name-rev` over local
  and remote branches): a commit has no branch of its own, so exact refs stay
  the primary label.
- `enter`, a double click or a changed file opens the range diff in an editor
  tab titled `older..newer` and the number of commits, reused per pair of ends.
- Right-clicking a highlighted commit keeps the range and offers Show Diff and
  Copy Revision Range (`older^..newer`, what `git diff` / `git log` take).
  Commit actions (cherry-pick, reset…) act on one commit only, so
  neither the menu nor their shortcuts do anything on a range.

## Selected commits with others between them

- Only what the selected commits changed counts, in the changed files, the
  numbers and the diff: never what a commit between them did. It applies when
  the log hides commits (a user filter, a file's history, incoming commits) or
  a row between the ends isn't selected, and only if that leaves out a commit
  of git's range; otherwise the diff is the range's. A branch filter hides
  nothing that its commits follow from.
- Each commit's own change of a file is exact: its parent's version against its
  own. Changes are joined where one ends with the very text the next starts
  from. Where another commit changed the file in between, the file has a part
  for each side of that change, one after the other in the diff and in its full
  file diff. A combined text without the other's lines would have to be made up
  and can conflict; so both sides are always committed versions, line numbers
  open them, and there is no file that can't be separated. The cost: a line
  changed in two parts counts twice.
- A file's header names the commits of its part. The changed files list a file
  once, with the sum of its parts. One that a part leaves as it was, e.g. added
  and deleted again, isn't listed.
- A merge commit counts only with the files whose text it settled itself
  (`git diff-tree --cc`), not with the branch it brought in. Such a file is
  shown against the first parent, and its header says "with merged lines", as
  those can't be told apart from the merge's own.
- The tab and its toolbar say `older … newer` and the number of commits: there is
  no one version on either side. "Copy Revision Range" still copies
  `older^..newer`, which includes the commits between.

## Blame

- "Annotate with Git Blame" (IntelliJ's name) is in the menu of a right click in the gutter and in the text,
  next to "View File History". While the annotations show, both offer "Close Annotations", as does the menu of
  an annotation; Escape closes them too. Not a "Git" submenu as in IntelliJ: menus here are flat.
- The column shows the day and the author, as in IntelliJ, on a background that shows its age: one blue,
  strong for the newest day in the file and fading to a faint tint of the editor's background for the oldest
  (`Palette::blame_newest`, `blame_oldest`). The steps are even, one per distinct day in the file, not by real
  time, so one very old line doesn't leave the rest the same; lines of one day share a colour, whatever their
  commit. A file with a single day is all in the newest colour. Uncommitted lines keep the plain background, a
  wrapped line is coloured on all its rows, and the current line and hover lighten (light theme: darken) the
  colour. Hash, email and message are in the tooltip; a click opens the commit at the file.
- The item is disabled for files without a committed version: outside a repository, without any commit,
  untracked or newly added. Where the status doesn't tell (an ignored file), a message says that no line is
  committed and the annotations close.
- The tooltip warns of missing history only for the commits a shallow clone stops at, not for a repository's
  first commit, which git marks the same way.
- The gutter blames a file once at HEAD and keeps that (with HEAD's text) while
  it is open; edits, saves and status changes only map it through a line diff
  in memory, so git runs again only when HEAD moves. Changed lines show no
  commit. A blank line or closing brace next to a change may be attributed
  differently than by `git blame --contents`, as the diff algorithms differ.
- `git blame --contents` still runs each time for files HEAD doesn't have as
  text (new, renamed) and while merging, when git also blames the merged branch.
- A tag added meanwhile shows in blame tooltips only after HEAD moves or the
  gutter is reopened.

## Git graph

- The repository graph (not file history) starts with IntelliJ's branches
  tree, a 240px column left of the log: a "Branch" filter field, then "HEAD
  (Current Branch)", "Local" and "Remote", with `/` in a branch name as
  folders (remote branches under their remote; `origin/HEAD` is left out).
  Branches come before folders, the checked-out one first and marked
  "current". Clicking a branch limits the log to it (the same filter as the
  toolbar's); clicking it again shows all branches. Clicking a group collapses
  it; typing in the field keeps the matching branches and expands every group.
  Tags are not listed.
- Right-clicking a branch (or "HEAD (Current Branch)") in that tree opens the
  same branch menu as the commit menu's "Branch 'name'" submenu (see Commit
  context menu). The checked-out branch's menu starts with Update
  (`git::Pull`) and Push… (`git::Push`), the panel's own pull and push. Other
  local branches get Update too (a fast-forward), and all local ones Rename… (`branch -m`, prefilled), in this menu and in the
  commit menu's submenu.
- A toolbar row sits above the log (the commit sidebar only describes the
  selected commit, so controls that change what the log shows live here):
  Update (of the branch the log is limited to, for a remote branch the local one
  that tracks it, or else the checked-out one, as its tooltip says; spins
  while a remote operation runs, disabled mid-rebase and for a remote branch
  nothing tracks; not in a file history),
  the "Text or hash" search field, the branch filter, the user filter, and Refresh at the right end. In a
  narrow window the search field gives its room to the filters' names.
  It uses the pane toolbar metrics (`ui-layout.md`).
- The log has no header row. Columns are the graph, the subject, the author,
  the date and the short commit hash. The hash is in small text and shows whole
  in a narrow window, where the other columns give way, until columns are resized.
  Right-clicking the toolbar opens the column menu; columns still resize by
  their dividers. A commit's ref label sits at the end of its subject: one
  label plus a "+N" counter for the refs it doesn't stand for. Subjects are full contrast; author and date are muted.
- Branch colours come from one place (`ref_labels::RefKind`), as in IntelliJ: the checked-out branch (or a detached
  `HEAD`) yellow, local branches green, remote ones purple, tags grey. The labels, the lines and the branches tree
  all use them. In the tree the branch icon has the colour, on its own background in the selected row; folders stay
  neutral. The branch picker has no colours.
- In the log a branch's label takes in the branches that go with it at the same commit, with an icon per kind: a local
  branch its upstream and the remote branches of its name. The details list every ref on its own, in the order
  above. `origin/HEAD` is left out.
- The log is about one branch, its lead: the one chosen in the filter or the tree, else the checked-out one or a
  detached `HEAD`. Only the lead and its configured upstream colour the lead's line; other branches and tags on it
  keep their own label.
  - In sync, the whole line has the lead's colour. Ahead, it changes to the upstream's from the upstream down; behind,
    the commits above the lead have the upstream's.
  - Diverged, each side has its own colour, and below the point where they meet the line goes on in the lead's.
  - A remote branch as the lead has no upstream, so its line is purple all the way, past a local branch that is
    behind, and the label at a shared commit starts with the remote branch. A detached `HEAD` has none either.
  - A row's label is the lead's or the upstream's if they are there, so that label and line agree.
- Any other line takes the colour of the last branch label above it. Tags don't change it. Lines without a branch
  (merged and deleted) take turns in the accents no label uses.
- Branch filter (repository graph only, not file history): "Branch" by
  default; it opens the branch picker in select mode (local and remote
  branches, "Select a branch…") and limits the graph to that branch's history
  (`LogSource::Branch` with the full ref). While filtered the button shows the
  branch name in the accent colour with a clear button next to it. The tab
  stays the same permanent repository graph; search follows the filter. The
  filter is session-only, is dropped when its branch disappears, and is
  cleared when opening the graph at a specific commit (e.g. "Show in Git
  History"), since that commit may not be on the branch.
- User filter (file history too), as IntelliJ's: "User" opens a list of the commit authors, the most active first
  after "me" (`user.name` / `user.email`). Each choice applies at once and the list stays open for more; the button
  then shows the name, or the first and "+N", with a clear button. Session-only like the branch filter. A commit's
  menu has "Filter by This User".
  - It is about authors, not committers, after `.mailmap`. Spellings with the same address, or with names that differ
    only in case, are one person, shown by the most used name with an address and the number of others.
  - One `git log` over all refs gives the people and who wrote each commit. It is read when first needed and kept per
    repository until refs change. Filtering is done from that in the background, without running git again.
  - Branch, users and text must all match. The text search counts and steps through the commits shown.
  - The list has only the chosen people's commits, joined by the lines between them, as in IntelliJ. A line that
    leaves commits out is dashed. Lines and nodes keep the colour they have in the whole log.
- Reloads (refs, HEAD, tags or stash changed, filter changed, Refresh) keep
  the selected commit by sha, not by row, since new commits shift the rows;
  the details sidebar stays up meanwhile. When it is gone (e.g. not on the
  filtered branch) the newest commit is selected. This holds whether the
  commits are read from git or taken from the repository's cache (switching
  back to a source loaded before sends no load events), so a reload never
  leaves Git History without a selection or sidebar.
- When an automatic reload or Refresh brings in commits above the previous
  newest one, an "N new commits" pill floats over the top of the list; it
  selects the newest commit and goes away when clicked or when a new commit
  is selected.
- Refresh (`git_graph::Refresh`, `cmd-r` in the graph) is for changes the
  file watcher misses, e.g. a repository on a network or VM-shared mount
  changed from another machine. It rescans the worktrees (like
  `workspace::ReloadProjectFiles`), then drops the cached commits and
  reloads them. The button spins while commits load.
- The search field is always shown; `cmd-f` focuses it and `enter` searches.
  Match navigation (previous, next, count) appears beside it while a search
  is active. `escape` clears the matches and highlights and returns focus to
  the graph; the query is kept.
- Search matches the whole commit message (`git log --grep --fixed-strings`)
  or, for a 7+ character hex query, a commit hash prefix. Every place that
  shows the matched text highlights it: the subject column, the detail panel's
  commit message (all occurrences) and, for hash queries, the SHA column.
  Highlight ranges follow the case-sensitivity toggle.
