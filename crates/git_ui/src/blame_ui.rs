use std::any::Any;
use std::sync::Arc;
use std::sync::LazyLock;

use anyhow::Context as _;
use editor::BlameRenderer;
use editor::Editor;
use editor::GitBlame;
use editor::MultiBuffer;
use git::Oid;
use git::blame::BlameEntry;
use git::commit::ParsedCommitMessage;
use git::repository::RepoPath;
use gpui::AppContext as _;
use gpui::ClipboardItem;
use gpui::Entity;
use gpui::Hsla;
use gpui::MouseButton;
use gpui::Pixels;
use gpui::Rems;
use gpui::Subscription;
use gpui::TextStyle;
use gpui::WeakEntity;
use gpui::prelude::Context;
use gpui::prelude::Element;
use gpui::prelude::FluentBuilder;
use gpui::prelude::InteractiveElement;
use gpui::prelude::ParentElement;
use gpui::prelude::StatefulInteractiveElement;
use gpui::prelude::Styled;
use project::git_store::Repository;
use time::UtcOffset;
use time::format_description;
use time::format_description::BorrowedFormatItem;
use ui::ContextMenu;
use ui::prelude::ActiveTheme;
use ui::prelude::AnyElement;
use ui::prelude::App;
use ui::prelude::SharedString;
use ui::prelude::Window;
use ui::prelude::div;
use ui::prelude::h_flex;
use ui::prelude::rems;
use workspace::Workspace;
use workspace::notifications::NotifyTaskExt as _;

use crate::commit_tooltip::CommitTooltip;
use crate::commit_tooltip::blamed_repo_path;
use crate::commit_view::CommitView;
use crate::commit_view::GitBlob;
use crate::commit_view::build_buffer;
use crate::commit_view::worktree_id_for_repo_path;

const GIT_BLAME_MAX_AUTHOR_CHARS_DISPLAYED: usize = 20;
const GIT_BLAME_GUTTER_MARGIN: Rems = rems(0.5);
const GIT_BLAME_GUTTER_GAP: Rems = rems(0.5);

pub struct GitBlameRenderer;

impl BlameRenderer for GitBlameRenderer {
    fn max_author_length(&self) -> usize {
        GIT_BLAME_MAX_AUTHOR_CHARS_DISPLAYED
    }

    fn blame_entry_non_text_width(&self, window: &Window, _cx: &App) -> Pixels {
        GIT_BLAME_GUTTER_MARGIN.to_pixels(window.rem_size()) + GIT_BLAME_GUTTER_GAP.to_pixels(window.rem_size())
    }

    fn render_blame_entry(
        &self,
        style: &TextStyle,
        blame_entry: BlameEntry,
        details: Option<ParsedCommitMessage>,
        tag_names: Vec<SharedString>,
        repository: Entity<Repository>,
        workspace: WeakEntity<Workspace>,
        editor: Entity<Editor>,
        ix: usize,
        sha_color: Hsla,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let date = blame_entry_date(&blame_entry, UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC));
        let author_name = blame_entry.author.as_deref().unwrap_or("<no name>");
        let name = util::truncate_and_trailoff(author_name, GIT_BLAME_MAX_AUTHOR_CHARS_DISPLAYED);
        let is_highlighted =
            editor.read(cx).blame().is_some_and(|blame| blame.read(cx).highlighted_sha() == Some(blame_entry.sha));

        Some(
            div()
                .mr_2()
                .child(
                    h_flex()
                        .id(("blame", ix))
                        .w_full()
                        .gap_2()
                        .font(style.font())
                        .line_height(style.line_height)
                        .text_color(cx.theme().status().hint)
                        .when(is_highlighted, |this| this.bg(cx.theme().colors().element_selected))
                        .child(div().text_color(sha_color).child(date))
                        .child(name)
                        .hover(|style| style.bg(cx.theme().colors().element_hover))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Right, {
                            let blame_entry = blame_entry.clone();
                            let editor = editor.clone();
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |event, window, cx| {
                                cx.stop_propagation();

                                deploy_blame_entry_context_menu(
                                    &blame_entry,
                                    editor.clone(),
                                    repository.clone(),
                                    workspace.clone(),
                                    event.position,
                                    window,
                                    cx,
                                );
                            }
                        })
                        .on_click({
                            let blame_entry = blame_entry.clone();
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |_, window, cx| {
                                CommitView::open_revealing(
                                    blame_entry.sha.to_string(),
                                    repository.downgrade(),
                                    workspace.clone(),
                                    blamed_repo_path(&blame_entry),
                                    window,
                                    cx,
                                )
                            }
                        })
                        .when(!editor.read(cx).has_mouse_context_menu(), |el| {
                            el.hoverable_tooltip(move |_window, cx| {
                                cx.new(|cx| {
                                    CommitTooltip::blame_entry(
                                        &blame_entry,
                                        details.clone(),
                                        tag_names.clone(),
                                        repository.clone(),
                                        workspace.clone(),
                                        cx,
                                    )
                                })
                                .into()
                            })
                        }),
                )
                .into_any(),
        )
    }

    fn open_blame_commit(
        &self,
        blame_entry: BlameEntry,
        repository: Entity<Repository>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let reveal_file = blamed_repo_path(&blame_entry);
        CommitView::open_revealing(
            blame_entry.sha.to_string(),
            repository.downgrade(),
            workspace,
            reveal_file,
            window,
            cx,
        )
    }

    fn open_blame_revision(
        &self,
        path: RepoPath,
        revision: Oid,
        repository: Entity<Repository>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut App,
    ) {
        open_buffer_blame_at_revision(repository, workspace, path, revision, window, cx);
    }
}

fn deploy_blame_entry_context_menu(
    blame_entry: &BlameEntry,
    editor: Entity<Editor>,
    repository: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    position: gpui::Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let highlighted_sha = editor.read(cx).blame().and_then(|blame| blame.read(cx).highlighted_sha());
    let context_menu = ContextMenu::build(window, cx, |menu, _, _| {
        let sha = format!("{}", blame_entry.sha);
        let blame_revision = blame_entry.revision_target(highlighted_sha);
        let blame_previous_revision = blame_entry.previous_revision_target();
        let has_blame_targets = blame_revision.is_some() || blame_previous_revision.is_some();
        menu.on_blur_subscription(Subscription::new(|| {}))
            .entry("Copy Commit SHA", None, move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(sha.clone()));
            })
            .when(has_blame_targets, |this| this.separator())
            .when_some(blame_revision, |this, (revision, path)| {
                let repository = repository.clone();
                let workspace = workspace.clone();
                this.entry("Blame Revision", None, move |window, cx| {
                    open_buffer_blame_at_revision(
                        repository.clone(),
                        workspace.clone(),
                        path.clone(),
                        revision,
                        window,
                        cx,
                    );
                })
            })
            .when_some(blame_previous_revision, |this, (revision, path)| {
                let repository = repository.clone();
                let workspace = workspace.clone();
                this.entry("Blame Previous Revision", None, move |window, cx| {
                    open_buffer_blame_at_revision(
                        repository.clone(),
                        workspace.clone(),
                        path.clone(),
                        revision,
                        window,
                        cx,
                    );
                })
            })
            .separator()
            .entry("Close Annotations", Some(Box::new(git::Blame)), {
                let editor = editor.clone();
                move |window, cx| editor.update(cx, |editor, cx| editor.toggle_git_blame(&git::Blame, window, cx))
            })
    });

    editor.update(cx, move |editor, cx| {
        editor.deploy_mouse_context_menu(position, context_menu, window, cx);
        cx.notify();
    });
}

fn open_buffer_blame_at_revision(
    repository: Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    path: RepoPath,
    revision: Oid,
    window: &mut Window,
    cx: &mut App,
) {
    window
        .spawn(cx, {
            let workspace = workspace.clone();
            async move |cx| {
                let (language_registry, worktree_id) = workspace.read_with(cx, |workspace, cx| {
                    let project = workspace.project().read(cx);
                    (project.languages().clone(), worktree_id_for_repo_path(repository.read(cx), project, &path, cx))
                })?;
                let worktree_id = worktree_id.context("project has no worktrees")?;

                let file_name =
                    path.file_name().map(|name| name.to_string()).unwrap_or_else(|| path.display().to_string());
                let display_name = format!("{file_name} @ {}", revision.display_short());

                let activated_existing = workspace.update_in(cx, |workspace, window, cx| {
                    activate_existing_blame_editor(workspace, &repository, &path, revision, window, cx)
                })?;
                if activated_existing {
                    return Ok(());
                }

                let (content, blame) = repository
                    .update(cx, |repository, cx| repository.blame_buffer_at_revision(path.clone(), revision, cx))
                    .await?;

                let file = Arc::new(GitBlob {
                    path: path.clone(),
                    worktree_id,
                    is_deleted: false,
                    is_binary: false,
                    display_name: display_name.clone(),
                }) as Arc<dyn language::File>;

                let buffer = build_buffer(content, file, &language_registry, cx).await?;

                workspace.update_in(cx, |workspace, window, cx| {
                    if activate_existing_blame_editor(workspace, &repository, &path, revision, window, cx) {
                        return;
                    }

                    let project = workspace.project().clone();
                    let multi_buffer = cx.new(|cx| MultiBuffer::singleton(buffer.clone(), cx));
                    let editor = cx.new(|cx| {
                        let mut editor =
                            Editor::for_multibuffer(multi_buffer.clone(), Some(project.clone()), window, cx);
                        editor.set_read_only(true);
                        editor
                    });
                    let git_blame = cx.new(|cx| {
                        GitBlame::new_static(multi_buffer, project, repository, [(buffer, blame)], Some(revision), cx)
                    });
                    editor.update(cx, |editor, cx| editor.set_blame(git_blame, window, cx));
                    workspace.add_item_to_active_pane(Box::new(editor), None, true, window, cx);
                })
            }
        })
        .detach_and_notify_err(workspace, window, cx);
}

fn activate_existing_blame_editor(
    workspace: &mut Workspace,
    repository: &Entity<Repository>,
    path: &RepoPath,
    revision: Oid,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> bool {
    match existing_blame_editor(workspace, repository, path, revision, cx) {
        Some(existing) => {
            workspace.activate_item(&existing, true, true, window, cx);
            true
        }
        None => false,
    }
}

fn existing_blame_editor(
    workspace: &Workspace,
    repository: &Entity<Repository>,
    path: &RepoPath,
    revision: Oid,
    cx: &App,
) -> Option<Entity<Editor>> {
    workspace.panes().iter().flat_map(|pane| pane.read(cx).items()).find_map(|item| {
        let editor = item.downcast::<Editor>()?;
        let blame = editor.read(cx).blame()?;
        if blame.read(cx).highlighted_sha() != Some(revision) {
            return None;
        }
        let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
        let buffer_id = buffer.read(cx).buffer_id();
        if blame.read(cx).repository(cx, buffer_id).as_ref() != Some(repository) {
            return None;
        }
        let file = buffer.read(cx).file()?;
        let blob = (file.as_ref() as &dyn Any).downcast_ref::<GitBlob>()?;
        (blob.path == *path).then_some(editor)
    })
}

/// The day the line was written, always as wide, so that the authors line up.
fn blame_entry_date(blame_entry: &BlameEntry, offset: UtcOffset) -> String {
    static FORMAT: LazyLock<Vec<BorrowedFormatItem<'static>>> =
        LazyLock::new(|| format_description::parse("[day] [month repr:short] [year]").unwrap_or_default());
    blame_entry
        .author_offset_date_time()
        .ok()
        .and_then(|time| time.to_offset(offset).format(&*FORMAT).ok())
        .unwrap_or_else(|| "no date".to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn test_blame_entry_date() {
        let entry = |timezone: &str| {
            let entry = json!({
                "sha": "a".repeat(40), "range": 0..1, "original_line_number": 1, "filename": "a",
                // 2024-03-01 23:30 UTC
                "author_time": 1_709_335_800, "author_tz": timezone,
            });
            serde_json::from_value::<BlameEntry>(entry).unwrap()
        };
        let late = entry("+0000");
        assert_eq!(blame_entry_date(&late, UtcOffset::UTC), "01 Mar 2024");
        assert_eq!(blame_entry_date(&late, UtcOffset::from_hms(8, 0, 0).unwrap()), "02 Mar 2024");
        assert_eq!(blame_entry_date(&entry("?"), UtcOffset::UTC), "no date");
    }
}
