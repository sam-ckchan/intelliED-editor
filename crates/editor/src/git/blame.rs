use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use anyhow::Result;
use futures::future;
use git::Oid;
use git::blame::Blame;
use git::blame::BlameEntry;
use git::blame::CommittedBlame;
use git::commit::ParsedCommitMessage;
use git::repository::RepoPath;
use gpui::AnyElement;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Pixels;
use gpui::SharedString;
use gpui::Subscription;
use gpui::Task;
use gpui::TextStyle;
use gpui::WeakEntity;
use gpui::Window;
use itertools::Itertools;
use language::Bias;
use language::Buffer;
use language::BufferSnapshot;
use language::Edit;
use multi_buffer::MultiBuffer;
use multi_buffer::RowInfo;
use project::Project;
use project::ProjectItem as _;
use project::git_store::GitStoreEvent;
use project::git_store::Repository;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use sum_tree::SumTree;
use text::BufferId;
use time::Date;
use time::UtcOffset;
use workspace::Workspace;

use crate::Editor;

#[derive(Clone, Debug, Default)]
pub struct GitBlameEntry {
    pub rows: u32,
    pub blame: Option<BlameEntry>,
}

#[derive(Clone, Debug, Default)]
pub struct GitBlameEntrySummary {
    rows: u32,
}

impl sum_tree::Item for GitBlameEntry {
    type Summary = GitBlameEntrySummary;

    fn summary(&self, _cx: ()) -> Self::Summary {
        GitBlameEntrySummary { rows: self.rows }
    }
}

impl sum_tree::ContextLessSummary for GitBlameEntrySummary {
    fn zero() -> Self {
        GitBlameEntrySummary::default()
    }

    fn add_summary(&mut self, summary: &Self) {
        self.rows += summary.rows;
    }
}

impl<'a> sum_tree::Dimension<'a, GitBlameEntrySummary> for u32 {
    fn zero(_cx: ()) -> Self {
        Default::default()
    }

    fn add_summary(&mut self, summary: &'a GitBlameEntrySummary, _cx: ()) {
        *self += summary.rows;
    }
}

struct GitBlameBuffer {
    entries: SumTree<GitBlameEntry>,
    buffer_snapshot: BufferSnapshot,
    buffer_edits: text::Subscription<usize>,
    commit_details: FxHashMap<Oid, ParsedCommitMessage>,
    commit_tag_names: FxHashMap<Oid, Vec<SharedString>>,
    days: BlameDays,
}

/// The distinct days a file's lines were written, newest first.
#[derive(Debug)]
struct BlameDays {
    days: Vec<Date>,
    offset: UtcOffset,
}

impl BlameDays {
    fn new(entries: &[BlameEntry], offset: UtcOffset) -> Self {
        let mut days = entries.iter().filter_map(|entry| entry.author_day(offset)).collect::<Vec<_>>();
        days.sort_unstable_by(|a, b| b.cmp(a));
        days.dedup();
        Self { days, offset }
    }

    /// From 0 (the newest day) to 1 (the oldest), in even steps per day: by real time, one very old
    /// line would leave all the others the same.
    fn age(&self, entry: &BlameEntry) -> f32 {
        let day = entry.author_day(self.offset);
        let Some(index) = day.and_then(|day| self.days.iter().position(|other| *other == day)) else {
            return 1.;
        };
        index as f32 / (self.days.len() - 1).max(1) as f32
    }
}

pub struct RowBlame {
    /// How old the row is among its file's lines, from 0 (the newest day) to 1 (the oldest).
    pub age: f32,
    /// Whether the row was written by the commit being viewed.
    pub is_highlighted: bool,
    /// `None` on the continuation of a wrapped line.
    pub entry: Option<(BufferId, BlameEntry)>,
}

fn local_offset() -> UtcOffset {
    UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC)
}

/// Determines where the blame data comes from and whether it is kept up to date.
enum GitBlameKind {
    /// Blame of the working copy of every buffer in the multibuffer, computed
    /// through the project's git state and regenerated on edits, saves, and
    /// repository changes. The repository is resolved per buffer through the
    /// project.
    Live,
    /// Precomputed per-buffer blames at a fixed revision, created via
    /// [`GitBlame::new_static`]. They are never regenerated. The annotated
    /// buffers are synthetic read-only buffers that do not belong to the
    /// project, so the repository cannot be resolved through them and is
    /// stored explicitly; all buffers must belong to the same repository.
    Static {
        repository: Entity<Repository>,
        /// The revision being viewed; gutter entries introduced by this commit
        /// are highlighted.
        highlighted_sha: Option<Oid>,
    },
}

pub struct GitBlame {
    project: Entity<Project>,
    multi_buffer: WeakEntity<MultiBuffer>,
    buffers: FxHashMap<BufferId, GitBlameBuffer>,
    /// Each file's blame at HEAD, kept so an edit doesn't run git again.
    committed: FxHashMap<BufferId, Arc<CommittedBlame>>,
    task: Task<Result<()>>,
    focused: bool,
    changed_while_blurred: bool,
    user_triggered: bool,
    /// What the first run found, once it is done.
    found_commits: Option<bool>,
    regenerate_on_edit_task: Task<Result<()>>,
    _regenerate_subscriptions: Vec<Subscription>,
    kind: GitBlameKind,
}

pub trait BlameRenderer {
    fn max_author_length(&self) -> usize;

    fn blame_entry_non_text_width(&self, _: &Window, _: &App) -> Pixels {
        Pixels::ZERO
    }

    fn render_blame_entry(
        &self,
        _: &TextStyle,
        _: BlameEntry,
        _: Option<ParsedCommitMessage>,
        _: Vec<SharedString>,
        _: Entity<Repository>,
        _: WeakEntity<Workspace>,
        _: Entity<Editor>,
        _: usize,
        window: &mut Window,
        _: &mut App,
    ) -> Option<AnyElement>;

    fn open_blame_commit(
        &self,
        _: BlameEntry,
        _: Entity<Repository>,
        _: WeakEntity<Workspace>,
        _: &mut Window,
        _: &mut App,
    );

    fn open_blame_revision(
        &self,
        _: RepoPath,
        _: Oid,
        _: Entity<Repository>,
        _: WeakEntity<Workspace>,
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

impl BlameRenderer for () {
    fn max_author_length(&self) -> usize {
        0
    }

    fn render_blame_entry(
        &self,
        _: &TextStyle,
        _: BlameEntry,
        _: Option<ParsedCommitMessage>,
        _: Vec<SharedString>,
        _: Entity<Repository>,
        _: WeakEntity<Workspace>,
        _: Entity<Editor>,
        _: usize,
        _: &mut Window,
        _: &mut App,
    ) -> Option<AnyElement> {
        None
    }

    fn open_blame_commit(
        &self,
        _: BlameEntry,
        _: Entity<Repository>,
        _: WeakEntity<Workspace>,
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

pub(crate) struct GlobalBlameRenderer(pub Arc<dyn BlameRenderer>);

impl gpui::Global for GlobalBlameRenderer {}

impl GitBlame {
    pub fn new(
        multi_buffer: Entity<MultiBuffer>,
        project: Entity<Project>,
        user_triggered: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let multi_buffer_subscription = cx.subscribe(&multi_buffer, |git_blame, multi_buffer, event, cx| match event {
            multi_buffer::Event::DirtyChanged => {
                if !multi_buffer.read(cx).is_dirty(cx) {
                    git_blame.generate(cx);
                }
            }
            multi_buffer::Event::BufferRangesUpdated { .. } | multi_buffer::Event::BuffersEdited { .. } => {
                git_blame.regenerate_on_edit(cx)
            }
            _ => {}
        });

        let project_subscription = cx.subscribe(&project, {
            let multi_buffer = multi_buffer.downgrade();

            move |git_blame, _, event, cx| {
                if let project::Event::WorktreeUpdatedEntries(_, updated) = event {
                    let Some(multi_buffer) = multi_buffer.upgrade() else {
                        return;
                    };
                    let project_entry_id = multi_buffer.read(cx).as_singleton().and_then(|it| it.read(cx).entry_id(cx));
                    if updated.iter().any(|(_, entry_id, _)| project_entry_id == Some(*entry_id)) {
                        log::debug!("Updated buffers. Regenerating blame data...",);
                        git_blame.generate(cx);
                    }
                }
            }
        });

        let git_store = project.read(cx).git_store().clone();
        let git_store_subscription = cx.subscribe(&git_store, move |this, _, event, cx| match event {
            GitStoreEvent::RepositoryUpdated(_, _, _)
            | GitStoreEvent::RepositoryAdded
            | GitStoreEvent::RepositoryRemoved(_) => {
                log::debug!("Status of git repositories updated. Regenerating blame data...",);
                this.generate(cx);
            }
            _ => {}
        });

        let mut this = Self {
            project,
            multi_buffer: multi_buffer.downgrade(),
            buffers: FxHashMap::default(),
            committed: FxHashMap::default(),
            user_triggered,
            focused,
            changed_while_blurred: false,
            found_commits: None,
            task: Task::ready(Ok(())),
            regenerate_on_edit_task: Task::ready(Ok(())),
            _regenerate_subscriptions: vec![multi_buffer_subscription, project_subscription, git_store_subscription],
            kind: GitBlameKind::Live,
        };
        this.generate(cx);
        this
    }

    pub fn new_static(
        multi_buffer: Entity<MultiBuffer>,
        project: Entity<Project>,
        repository: Entity<Repository>,
        blames: impl IntoIterator<Item = (Entity<Buffer>, Blame)>,
        highlighted_sha: Option<Oid>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut buffers = FxHashMap::default();
        for (buffer, blame) in blames {
            let snapshot = buffer.read(cx).snapshot();
            let buffer_edits = buffer.update(cx, |buffer, _| buffer.subscribe());
            let (commit_details, commit_tag_names) = parse_commit_details(blame.messages, blame.tag_names);
            let days = BlameDays::new(&blame.entries, local_offset());
            let entries = build_blame_entry_sum_tree(blame.entries, snapshot.max_point().row);
            buffers.insert(
                snapshot.buffer_id(),
                GitBlameBuffer {
                    entries,
                    buffer_snapshot: snapshot,
                    buffer_edits,
                    commit_details,
                    commit_tag_names,
                    days,
                },
            );
        }

        Self {
            project,
            multi_buffer: multi_buffer.downgrade(),
            buffers,
            committed: FxHashMap::default(),
            task: Task::ready(Ok(())),
            focused: true,
            changed_while_blurred: false,
            found_commits: Some(true),
            user_triggered: true,
            regenerate_on_edit_task: Task::ready(Ok(())),
            _regenerate_subscriptions: Vec::new(),
            kind: GitBlameKind::Static { repository, highlighted_sha },
        }
    }

    pub const fn is_static(&self) -> bool {
        matches!(self.kind, GitBlameKind::Static { .. })
    }

    pub const fn highlighted_sha(&self) -> Option<Oid> {
        match &self.kind {
            GitBlameKind::Live => None,
            GitBlameKind::Static { highlighted_sha, .. } => *highlighted_sha,
        }
    }

    pub fn repository(&self, cx: &App, id: BufferId) -> Option<Entity<Repository>> {
        if let GitBlameKind::Static { repository, .. } = &self.kind {
            return Some(repository.clone());
        }
        self.project.read(cx).git_store().read(cx).repository_and_path_for_buffer_id(id, cx).map(|(repo, _)| repo)
    }

    pub fn has_generated_entries(&self) -> bool {
        !self.buffers.is_empty()
    }

    /// Whether the first run is done and found no commit for any line.
    pub fn found_nothing(&self) -> bool {
        self.found_commits == Some(false)
    }

    pub fn details_for_entry(&self, buffer: BufferId, entry: &BlameEntry) -> Option<ParsedCommitMessage> {
        self.buffers.get(&buffer)?.commit_details.get(&entry.sha).cloned()
    }

    pub fn tag_names_for_entry(&self, buffer: BufferId, entry: &BlameEntry) -> Vec<SharedString> {
        self.buffers
            .get(&buffer)
            .and_then(|buffer| buffer.commit_tag_names.get(&entry.sha))
            .cloned()
            .unwrap_or_default()
    }

    pub fn blame_for_rows<'a>(
        &'a mut self,
        rows: &'a [RowInfo],
        cx: &'a mut App,
    ) -> impl Iterator<Item = Option<RowBlame>> + use<'a> {
        let highlighted_sha = self.highlighted_sha();
        rows.iter().map(move |info| {
            let buffer_id = info.buffer_id?;
            self.sync(cx, buffer_id);

            let buffer = self.buffers.get(&buffer_id)?;
            let mut cursor = buffer.entries.cursor::<u32>(());
            cursor.seek_forward(&info.buffer_row.or(info.wrapped_buffer_row)?, Bias::Right);
            let entry = cursor.item()?.blame.as_ref()?;
            Some(RowBlame {
                age: buffer.days.age(entry),
                is_highlighted: highlighted_sha == Some(entry.sha),
                entry: info.buffer_row.map(|_| (buffer_id, entry.clone())),
            })
        })
    }

    pub fn max_author_length(&mut self, cx: &mut App) -> usize {
        let mut max_author_length = 0;
        self.sync_all(cx);

        for buffer in self.buffers.values() {
            for entry in buffer.entries.iter() {
                let author_len =
                    entry.blame.as_ref().and_then(|entry| entry.author.as_ref()).map(|author| author.len());
                if let Some(author_len) = author_len
                    && author_len > max_author_length
                {
                    max_author_length = author_len;
                }
            }
        }

        max_author_length
    }

    pub const fn blur(&mut self, _: &mut Context<Self>) {
        self.focused = false;
    }

    pub fn focus(&mut self, cx: &mut Context<Self>) {
        if self.focused {
            return;
        }
        self.focused = true;
        if self.changed_while_blurred {
            self.changed_while_blurred = false;
            self.generate(cx);
        }
    }

    fn sync_all(&mut self, cx: &App) {
        let Some(multi_buffer) = self.multi_buffer.upgrade() else {
            return;
        };
        let snapshot = multi_buffer.read(cx).snapshot(cx);
        for id in snapshot.all_buffer_ids() {
            self.sync(cx, id)
        }
    }

    fn sync(&mut self, cx: &App, buffer_id: BufferId) {
        let Some(blame_buffer) = self.buffers.get_mut(&buffer_id) else {
            return;
        };
        let Some(buffer) = self.multi_buffer.upgrade().and_then(|multi_buffer| multi_buffer.read(cx).buffer(buffer_id))
        else {
            return;
        };
        let edits = blame_buffer.buffer_edits.consume();
        let new_snapshot = buffer.read(cx).snapshot();

        let mut row_edits = edits
            .into_iter()
            .map(|edit| {
                let old_point_range = blame_buffer.buffer_snapshot.offset_to_point(edit.old.start)
                    ..blame_buffer.buffer_snapshot.offset_to_point(edit.old.end);
                let new_point_range =
                    new_snapshot.offset_to_point(edit.new.start)..new_snapshot.offset_to_point(edit.new.end);

                if old_point_range.start.column == blame_buffer.buffer_snapshot.line_len(old_point_range.start.row)
                    && (new_snapshot.chars_at(edit.new.start).next() == Some('\n')
                        || blame_buffer.buffer_snapshot.line_len(old_point_range.end.row) == 0)
                {
                    Edit {
                        old: old_point_range.start.row + 1..old_point_range.end.row + 1,
                        new: new_point_range.start.row + 1..new_point_range.end.row + 1,
                    }
                } else if old_point_range.start.column == 0
                    && old_point_range.end.column == 0
                    && new_point_range.end.column == 0
                {
                    Edit {
                        old: old_point_range.start.row..old_point_range.end.row,
                        new: new_point_range.start.row..new_point_range.end.row,
                    }
                } else {
                    Edit {
                        old: old_point_range.start.row..old_point_range.end.row + 1,
                        new: new_point_range.start.row..new_point_range.end.row + 1,
                    }
                }
            })
            .peekable();

        let mut new_entries = SumTree::default();
        let mut cursor = blame_buffer.entries.cursor::<u32>(());

        while let Some(mut edit) = row_edits.next() {
            while let Some(next_edit) = row_edits.peek() {
                if edit.old.end >= next_edit.old.start {
                    edit.old.end = next_edit.old.end;
                    edit.new.end = next_edit.new.end;
                    row_edits.next();
                } else {
                    break;
                }
            }

            new_entries.append(cursor.slice(&edit.old.start, Bias::Right), ());

            if edit.new.start > new_entries.summary().rows {
                new_entries.push(
                    GitBlameEntry {
                        rows: edit.new.start - new_entries.summary().rows,
                        blame: cursor.item().and_then(|entry| entry.blame.clone()),
                    },
                    (),
                );
            }

            cursor.seek(&edit.old.end, Bias::Right);
            if !edit.new.is_empty() {
                new_entries.push(GitBlameEntry { rows: edit.new.len() as u32, blame: None }, ());
            }

            let old_end = cursor.end();
            if row_edits.peek().is_none_or(|next_edit| next_edit.old.start >= old_end)
                && let Some(entry) = cursor.item()
            {
                if old_end > edit.old.end {
                    new_entries
                        .push(GitBlameEntry { rows: cursor.end() - edit.old.end, blame: entry.blame.clone() }, ());
                }

                cursor.next();
            }
        }
        new_entries.append(cursor.suffix(), ());
        drop(cursor);

        blame_buffer.buffer_snapshot = new_snapshot;
        blame_buffer.entries = new_entries;
    }

    fn generate(&mut self, cx: &mut Context<Self>) {
        if self.is_static() {
            return;
        }
        if !self.focused {
            self.changed_while_blurred = true;
            return;
        }
        let buffers_to_blame = self
            .multi_buffer
            .update(cx, |multi_buffer, cx| {
                let snapshot = multi_buffer.snapshot(cx);
                snapshot
                    .all_buffer_ids()
                    .filter_map(|id| Some(multi_buffer.buffer(id)?.downgrade()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let project = self.project.downgrade();
        let committed = self.committed.clone();

        self.task = cx.spawn(async move |this, cx| {
            let mut all_results = Vec::new();
            let mut all_errors = Vec::new();

            for buffers in buffers_to_blame.chunks(4) {
                let blame = cx.update(|cx| {
                    buffers
                        .iter()
                        .map(|buffer| {
                            let buffer = buffer.upgrade().context("buffer was dropped")?;
                            let project = project.upgrade().context("project was dropped")?;
                            let id = buffer.read(cx).buffer_id();
                            let snapshot = buffer.read(cx).snapshot();
                            let buffer_edits = buffer.update(cx, |buffer, _| buffer.subscribe());

                            let repository =
                                project.read(cx).git_store().read(cx).repository_and_path_for_buffer_id(id, cx);

                            let committed = committed.get(&id).cloned();
                            let blame_buffer = repository.is_some().then(|| {
                                project.update(cx, |project, cx| project.blame_buffer(&buffer, committed, cx))
                            });

                            Ok(async move {
                                let blame = match blame_buffer {
                                    Some(blame) => blame.await.map(Some),
                                    None => Ok(None),
                                };
                                (id, snapshot, buffer_edits, blame)
                            })
                        })
                        .collect::<Result<Vec<_>>>()
                })?;
                let (results, errors) = cx
                    .background_spawn({
                        async move {
                            let blame = future::join_all(blame).await;
                            let mut res = vec![];
                            let mut errors = vec![];
                            for (id, snapshot, buffer_edits, blame) in blame {
                                match blame {
                                    Ok(Some((Blame { entries, messages, tag_names }, committed))) => {
                                        let days = BlameDays::new(&entries, local_offset());
                                        let entries = build_blame_entry_sum_tree(entries, snapshot.max_point().row);
                                        let (commit_details, commit_tag_names) =
                                            parse_commit_details(messages, tag_names);
                                        res.push((
                                            id,
                                            snapshot,
                                            buffer_edits,
                                            Some((entries, days)),
                                            commit_details,
                                            commit_tag_names,
                                            committed,
                                        ));
                                    }
                                    Ok(None) => res.push((
                                        id,
                                        snapshot,
                                        buffer_edits,
                                        None,
                                        FxHashMap::default(),
                                        FxHashMap::default(),
                                        None,
                                    )),
                                    Err(e) => errors.push(e),
                                }
                            }
                            (res, errors)
                        }
                    })
                    .await;
                all_results.extend(results);
                all_errors.extend(errors)
            }

            this.update(cx, |this, cx| {
                this.buffers.clear();
                this.committed.clear();
                for (id, snapshot, buffer_edits, entries, commit_details, commit_tag_names, committed) in all_results {
                    let Some((entries, days)) = entries else {
                        continue;
                    };
                    if let Some(committed) = committed {
                        this.committed.insert(id, committed);
                    }
                    this.buffers.insert(
                        id,
                        GitBlameBuffer {
                            buffer_edits,
                            buffer_snapshot: snapshot,
                            entries,
                            commit_details,
                            commit_tag_names,
                            days,
                        },
                    );
                }
                if this.found_commits.is_none() {
                    let found = this.buffers.values().any(|buffer| has_commits(&buffer.entries));
                    this.found_commits = Some(found);
                    if !found && this.user_triggered && all_errors.is_empty() {
                        this.project.update(cx, |_, cx| {
                            cx.emit(project::Event::Toast {
                                notification_id: "git-blame".into(),
                                message: "Nothing to annotate: no line of this file is committed".into(),
                                link: None,
                            })
                        });
                    }
                }
                cx.notify();
                if !all_errors.is_empty() {
                    this.project.update(cx, |_, cx| {
                        let all_errors = all_errors.into_iter().map(|e| format!("{e:#}")).dedup().collect::<Vec<_>>();
                        let all_errors = all_errors.join(", ");
                        if this.user_triggered {
                            log::error!("failed to get git blame data: {all_errors}");
                            cx.emit(project::Event::Toast {
                                notification_id: "git-blame".into(),
                                message: all_errors,
                                link: None,
                            });
                        } else {
                            // If we weren't triggered by a user, we just log errors in the background, instead of sending
                            // notifications.
                            log::debug!("failed to get git blame data: {all_errors}");
                        }
                    })
                }
            })
        });
    }

    fn regenerate_on_edit(&mut self, cx: &Context<Self>) {
        // todo(lw): hot foreground spawn
        self.regenerate_on_edit_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REGENERATE_ON_EDIT_DEBOUNCE_INTERVAL).await;

            this.update(cx, |this, cx| {
                this.generate(cx);
            })
        });
    }
}

const REGENERATE_ON_EDIT_DEBOUNCE_INTERVAL: Duration = Duration::from_secs(2);

fn parse_commit_details(
    messages: FxHashMap<Oid, String>,
    tag_names: FxHashMap<Oid, Vec<String>>,
) -> (FxHashMap<Oid, ParsedCommitMessage>, FxHashMap<Oid, Vec<SharedString>>) {
    let commit_details =
        messages.into_iter().map(|(oid, message)| (oid, ParsedCommitMessage { message: message.into() })).collect();
    let commit_tag_names = tag_names
        .into_iter()
        .map(|(oid, tag_names)| (oid, tag_names.into_iter().map(SharedString::from).collect::<Vec<_>>()))
        .collect();
    (commit_details, commit_tag_names)
}

fn has_commits(entries: &SumTree<GitBlameEntry>) -> bool {
    entries.iter().any(|entry| entry.blame.is_some())
}

fn build_blame_entry_sum_tree(entries: Vec<BlameEntry>, max_row: u32) -> SumTree<GitBlameEntry> {
    let mut current_row = 0;
    let mut entries = SumTree::from_iter(
        entries.into_iter().flat_map(|entry| {
            let mut entries = SmallVec::<[GitBlameEntry; 2]>::new();

            if entry.range.start > current_row {
                let skipped_rows = entry.range.start - current_row;
                entries.push(GitBlameEntry { rows: skipped_rows, blame: None });
            }
            entries.push(GitBlameEntry { rows: entry.range.len() as u32, blame: Some(entry.clone()) });

            current_row = entry.range.end;
            entries
        }),
        (),
    );

    if max_row >= current_row {
        entries.push(GitBlameEntry { rows: (max_row + 1) - current_row, blame: None }, ());
    }

    entries
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use serde_json::json;

    use super::*;

    #[test]
    fn test_blame_entries_cover_every_row() {
        let entry = |range: Range<u32>| {
            let sha = "a".repeat(40);
            let entry = json!({ "sha": sha, "range": range, "original_line_number": 1, "filename": "a" });
            serde_json::from_value::<BlameEntry>(entry).unwrap()
        };
        let tree = build_blame_entry_sum_tree(vec![entry(1..3), entry(4..5)], 6);
        let rows: Vec<_> = tree.iter().map(|entry| (entry.rows, entry.blame.is_some())).collect();
        assert_eq!(rows, [(1, false), (2, true), (1, false), (1, true), (2, false)]);
        assert!(has_commits(&tree));

        // An untracked file: rows, but no commit.
        let tree = build_blame_entry_sum_tree(Vec::new(), 2);
        assert_eq!(tree.summary().rows, 3);
        assert!(!has_commits(&tree));
    }

    #[test]
    fn test_blame_ages_step_evenly_by_day() {
        let entry = |author_time: i64| {
            let entry = json!({
                "sha": "a".repeat(40), "range": 0..1, "original_line_number": 1, "filename": "a",
                "author_time": author_time, "author_tz": "+0000",
            });
            serde_json::from_value::<BlameEntry>(entry).unwrap()
        };
        let ages = |times: &[i64]| {
            let entries = times.iter().map(|time| entry(*time)).collect::<Vec<_>>();
            let days = BlameDays::new(&entries, UtcOffset::UTC);
            entries.iter().map(|entry| days.age(entry)).collect::<Vec<_>>()
        };
        const DAY: i64 = 24 * 60 * 60;
        // Two commits of one day, one of the day after, and one of years before.
        assert_eq!(ages(&[1000 * DAY, 1000 * DAY + 3600, 1001 * DAY, DAY]), [0.5, 0.5, 0., 1.]);
        // A file with one commit, or with commits of one day, is all new.
        assert_eq!(ages(&[DAY]), [0.]);
        assert_eq!(ages(&[DAY, DAY + 1]), [0., 0.]);
        // The day is the one shown: 23:30 UTC is the day after further east.
        let east = UtcOffset::from_hms(8, 0, 0).unwrap();
        assert_eq!(entry(2 * DAY - 1800).author_day(east), entry(2 * DAY).author_day(east));
    }
}
