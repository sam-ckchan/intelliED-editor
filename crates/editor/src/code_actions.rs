use anyhow::Context as _;
use gpui::IntoElement;
use gpui::prelude::FluentBuilder;
use ui::prelude::ButtonCommon;
use ui::prelude::Clickable;
use ui::prelude::Toggleable;

use super::ActionFetchReady;
use super::AnyElement;
use super::App;
use super::AppContext;
use super::Arc;
use super::AvailableCodeAction;
use super::Buffer;
use super::BufferId;
use super::BufferRow;
use super::CODE_ACTIONS_DEBOUNCE_TIMEOUT;
use super::ClickEvent;
use super::CodeAction;
use super::CodeActionContents;
use super::CodeActionsForSelection;
use super::CodeActionsItem;
use super::CodeActionsMenu;
use super::CodeContextMenu;
use super::ConfirmCodeAction;
use super::Context;
use super::DisplayPoint;
use super::DisplayRow;
use super::Editor;
use super::Entity;
use super::Focusable;
use super::FutureExt;
use super::IconButton;
use super::Location;
use super::MultiBufferRow;
use super::NotifyResultExt;
use super::OffsetRangeExt;
use super::Point;
use super::Project;
use super::ProjectTransaction;
use super::Range;
use super::Rc;
use super::RefCell;
use super::ResolvedTasks;
use super::Result;
use super::ResultExt;
use super::RunnableTaskStatus;
use super::Task;
use super::Tooltip;
use super::UniformListScrollHandle;
use super::Window;
use super::future;
use crate::actions::CodeActionSource;
use crate::actions::ToggleCodeActions;
use crate::hover_popover;
use crate::references::show_message;

impl Editor {
    /// Toggles an action selection menu for the latest selection.
    /// May show LSP code actions, code lens' command, runnables and potentially more entities applicable as actions.
    /// Previous menu toggled with this method will be closed.
    pub fn toggle_code_actions(&mut self, action: &ToggleCodeActions, window: &mut Window, cx: &mut Context<Self>) {
        if self.ignores_key(cx) {
            return;
        }
        let quick_launch = action.quick_launch;
        let mut context_menu = self.context_menu.borrow_mut();
        if let Some(CodeContextMenu::CodeActions(code_actions)) = context_menu.as_ref() {
            let toggle_off = code_actions.deployed_from == action.deployed_from;
            *context_menu = None;
            cx.notify();
            if toggle_off {
                return;
            }
        }
        drop(context_menu);
        let snapshot = self.snapshot(window, cx);
        let deployed_from = action.deployed_from.clone();
        let action = action.clone();
        self.completion_tasks.clear();

        let multibuffer_point = match &action.deployed_from {
            Some(CodeActionSource::Indicator(row)) | Some(CodeActionSource::RunMenu(row)) => {
                DisplayPoint::new(*row, 0).to_point(&snapshot)
            }
            _ => self.selections.newest::<Point>(&snapshot.display_snapshot).head(),
        };
        let Some((buffer, buffer_row)) = snapshot
            .buffer_snapshot()
            .buffer_line_for_row(MultiBufferRow(multibuffer_point.row))
            .and_then(|(buffer_snapshot, range)| {
                self.buffer().read(cx).buffer(buffer_snapshot.buffer_id()).map(|buffer| (buffer, range.start.row))
            })
        else {
            return;
        };
        let buffer_id = buffer.read(cx).buffer_id();
        let tasks = self.runnables.runnables((buffer_id, buffer_row)).map(|t| Arc::new(t.to_owned()));

        let project = self.project.clone();
        let runnable_task = match deployed_from {
            Some(CodeActionSource::Indicator(_)) => Task::ready(Ok(Option::default())),
            _ => {
                let mut task_context_task = Task::ready(Ok(None));
                let workspace = self.workspace().map(|w| w.downgrade());
                if let Some(tasks) = &tasks
                    && let Some(project) = project
                {
                    task_context_task = Self::build_tasks_context(&project, &buffer, buffer_row, tasks, cx);
                }

                cx.spawn_in(window, async move |_, cx| {
                    let task_context = match workspace {
                        Some(ws) => task_context_task.await.notify_workspace_async_err(ws, cx).flatten(),
                        None => task_context_task.await.ok().flatten(),
                    };

                    let resolved_tasks = tasks.zip(task_context).map(|(tasks, task_context)| ResolvedTasks {
                        templates: tasks.resolve(&task_context).collect(),
                        position: snapshot
                            .buffer_snapshot()
                            .anchor_before(Point::new(multibuffer_point.row, tasks.column)),
                    });
                    anyhow::Ok(resolved_tasks)
                })
            }
        };

        let toggle_task = cx.spawn_in(window, async move |editor, cx| {
            let resolved_tasks = runnable_task.await?;

            let code_actions = if let Some(CodeActionSource::RunMenu(_)) = &deployed_from {
                None
            } else {
                editor.update(cx, |editor, _cx| match &editor.code_actions_for_selection {
                    CodeActionsForSelection::None => None,
                    CodeActionsForSelection::Fetching(task) => Some(task.clone()),
                    CodeActionsForSelection::Ready(action_fetch_ready) => {
                        Some(Task::ready(Some(action_fetch_ready.clone())).shared())
                    }
                })?
            };
            let code_actions = match code_actions {
                Some(code_actions) => code_actions
                    .await
                    .filter(|ActionFetchReady { location, .. }| {
                        let snapshot = location.buffer.read_with(cx, |buffer, _| buffer.snapshot());
                        let point_range = location.range.to_point(&snapshot);
                        (point_range.start.row..=point_range.end.row).contains(&buffer_row)
                    })
                    .map(|ActionFetchReady { actions, .. }| actions),
                None => None,
            };

            editor.update_in(cx, |editor, window, cx| {
                let spawn_straight_away = quick_launch
                    && resolved_tasks.as_ref().is_some_and(|tasks| tasks.templates.len() == 1)
                    && code_actions.as_ref().is_none_or(|actions| actions.is_empty());

                hover_popover::hide_hover(editor, cx);
                let actions = CodeActionContents::new(resolved_tasks, code_actions);

                // Don't show the menu if there are no actions available
                if actions.is_empty() {
                    if let Some(workspace) = editor.workspace().filter(|_| deployed_from.is_none()) {
                        show_message("No code actions here".into(), &workspace.downgrade(), cx);
                    }
                    cx.notify();
                    return Task::ready(Ok(()));
                }

                *editor.context_menu.borrow_mut() = Some(CodeContextMenu::CodeActions(CodeActionsMenu {
                    buffer,
                    actions,
                    selected_item: Default::default(),
                    scroll_handle: UniformListScrollHandle::default(),
                    deployed_from,
                }));
                cx.notify();
                if spawn_straight_away
                    && let Some(task) = editor.confirm_code_action(&ConfirmCodeAction { item_ix: Some(0) }, window, cx)
                {
                    return task;
                }

                Task::ready(Ok(()))
            })
        });
        self.runnables_for_selection_toggle = cx.background_spawn(async move {
            match toggle_task.await {
                Ok(code_action_spawn) => match code_action_spawn.await {
                    Ok(()) => {}
                    Err(e) => log::error!("failed to spawn a toggled code action: {e:#}"),
                },
                Err(e) => log::error!("failed to toggle code actions: {e:#}"),
            }
        })
    }

    pub fn confirm_code_action(
        &mut self,
        action: &ConfirmCodeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        if self.read_only(cx) {
            return None;
        }

        let actions_menu = if let CodeContextMenu::CodeActions(menu) = self.hide_context_menu(cx)? {
            menu
        } else {
            return None;
        };

        let action_ix = action.item_ix.unwrap_or(actions_menu.selected_item);
        let action = actions_menu.actions.get(action_ix)?;
        let title = action.label();
        let runnable_task_key = self.runnable_task_key_for_source(&actions_menu.deployed_from, window, cx);
        let buffer = actions_menu.buffer;
        // Editors outside a workspace (e.g. the commit message) can still apply
        // in-buffer actions such as spell check suggestions.
        let workspace = self.workspace();

        match action {
            CodeActionsItem::Task(_, resolved_task) => {
                let workspace = workspace?;
                if let Some((buffer_id, buffer_row)) = runnable_task_key {
                    self.set_runnable_task_status(buffer_id, buffer_row, RunnableTaskStatus::Running, cx);
                }
                let editor = cx.weak_entity();
                workspace.update(cx, |workspace, cx| {
                    if let Some((buffer_id, buffer_row)) = runnable_task_key {
                        workspace.schedule_resolved_task_with_completion(
                            resolved_task,
                            move |result, cx| {
                                editor
                                    .update(cx, |editor, cx| {
                                        editor.set_runnable_task_status(
                                            buffer_id,
                                            buffer_row,
                                            RunnableTaskStatus::from(result),
                                            cx,
                                        );
                                    })
                                    .ok();
                            },
                            window,
                            cx,
                        );
                    } else {
                        workspace.schedule_resolved_task(resolved_task, window, cx);
                    }

                    Some(Task::ready(Ok(())))
                })
            }
            CodeActionsItem::CodeAction { action, provider } => {
                let apply_code_action = provider.apply_code_action(buffer, action, true, window, cx);
                let workspace = workspace.map(|workspace| workspace.downgrade());
                Some(cx.spawn_in(window, async move |editor, cx| {
                    let project_transaction = apply_code_action.await?;
                    let Some(workspace) = workspace else {
                        return Ok(());
                    };
                    Self::open_project_transaction(&editor, workspace, project_transaction, title, cx).await
                }))
            }
        }
    }

    fn runnable_task_key_for_source(
        &self,
        source: &Option<CodeActionSource>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<(BufferId, BufferRow)> {
        let display_row = match source {
            Some(CodeActionSource::RunMenu(row)) => *row,
            _ => return None,
        };
        let snapshot = self.snapshot(window, cx);
        let multibuffer_row = MultiBufferRow(DisplayPoint::new(display_row, 0).to_point(&snapshot).row);
        let (buffer_snapshot, range) = snapshot.buffer_snapshot().buffer_line_for_row(multibuffer_row)?;
        Some((buffer_snapshot.buffer_id(), range.start.row))
    }

    pub fn has_available_code_actions_for_selection(&self) -> bool {
        if let CodeActionsForSelection::Ready(ready) = &self.code_actions_for_selection {
            !ready.actions.is_empty()
        } else {
            false
        }
    }

    pub const fn context_menu(&self) -> &RefCell<Option<CodeContextMenu>> {
        &self.context_menu
    }

    pub(super) fn render_inline_code_actions(
        &self,
        icon_size: ui::IconSize,
        display_row: DisplayRow,
        is_active: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let show_tooltip = !self.context_menu_visible();
        IconButton::new("inline_code_actions", ui::IconName::BoltFilled)
            .icon_size(icon_size)
            .shape(ui::IconButtonShape::Square)
            .icon_color(ui::Color::Hidden)
            .toggle_state(is_active)
            .when(show_tooltip, |this| {
                this.tooltip({
                    let focus_handle = self.focus_handle.clone();
                    move |_window, cx| {
                        Tooltip::for_action_in(
                            "Toggle Code Actions",
                            &ToggleCodeActions { deployed_from: None, quick_launch: false },
                            &focus_handle,
                            cx,
                        )
                    }
                })
            })
            .on_click(cx.listener(move |editor, _: &ClickEvent, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                editor.toggle_code_actions(
                    &ToggleCodeActions {
                        deployed_from: Some(CodeActionSource::Indicator(display_row)),
                        quick_launch: false,
                    },
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }

    pub(super) fn refresh_code_actions_for_selection(&mut self, window: &Window, cx: &Context<Self>) {
        self.code_actions_for_selection = CodeActionsForSelection::Fetching(
            cx.spawn_in(window, async move |editor, cx| {
                cx.background_executor().timer(CODE_ACTIONS_DEBOUNCE_TIMEOUT).await;

                let (start_buffer, start, _, end, _newest_selection) = editor
                    .update(cx, |editor, cx| {
                        let newest_selection = *editor.selections.newest_anchor();
                        if newest_selection.head().diff_base_anchor().is_some() {
                            return None;
                        }
                        let display_snapshot = editor.display_snapshot(cx);
                        let newest_selection_adjusted = editor.selections.newest_adjusted(&display_snapshot);
                        let buffer = editor.buffer.read(cx);

                        let (start_buffer, start) =
                            buffer.text_anchor_for_position(newest_selection_adjusted.start, cx)?;
                        let (end_buffer, end) = buffer.text_anchor_for_position(newest_selection_adjusted.end, cx)?;

                        Some((start_buffer, start, end_buffer, end, newest_selection))
                    })
                    .ok()
                    .flatten()
                    .filter(|(start_buffer, _, end_buffer, _, _)| start_buffer == end_buffer)?;

                let (providers, tasks) = editor
                    .update_in(cx, |editor, window, cx| {
                        let providers = editor.code_action_providers.clone();
                        let tasks = editor
                            .code_action_providers
                            .iter()
                            .map(|provider| provider.code_actions(&start_buffer, start..end, window, cx))
                            .collect::<Vec<_>>();
                        (providers, tasks)
                    })
                    .ok()?;

                let mut actions = Vec::new();
                for (provider, provider_actions) in providers.into_iter().zip(future::join_all(tasks).await) {
                    if let Some(provider_actions) = provider_actions.log_err() {
                        actions.extend(
                            provider_actions
                                .into_iter()
                                .map(|action| AvailableCodeAction { action, provider: provider.clone() }),
                        );
                    }
                }

                editor
                    .update(cx, |editor, cx| {
                        let new_actions = if actions.is_empty() {
                            editor.code_actions_for_selection = CodeActionsForSelection::None;
                            None
                        } else {
                            let new_actions = ActionFetchReady {
                                location: Location { buffer: start_buffer, range: start..end },
                                actions: Rc::from(actions),
                            };
                            editor.code_actions_for_selection = CodeActionsForSelection::Ready(new_actions.clone());
                            Some(new_actions)
                        };
                        cx.notify();
                        new_actions
                    })
                    .ok()
                    .flatten()
            })
            .shared(),
        );
    }
}

pub trait CodeActionProvider {
    fn id(&self) -> Arc<str>;

    fn code_actions(
        &self,
        buffer: &Entity<Buffer>,
        range: Range<text::Anchor>,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>>;

    fn apply_code_action(
        &self,
        buffer_handle: Entity<Buffer>,
        action: CodeAction,
        push_to_history: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<ProjectTransaction>>;
}

impl CodeActionProvider for Entity<Project> {
    fn id(&self) -> Arc<str> {
        "project".into()
    }

    fn code_actions(
        &self,
        buffer: &Entity<Buffer>,
        range: Range<text::Anchor>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        self.update(cx, |project, cx| {
            let code_actions = project.code_actions(buffer, range, None, cx);
            cx.background_spawn(async move {
                let code_actions = code_actions.await.context("code action fetch")?.unwrap_or_default();
                Ok(code_actions)
            })
        })
    }

    fn apply_code_action(
        &self,
        buffer_handle: Entity<Buffer>,
        action: CodeAction,
        push_to_history: bool,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<ProjectTransaction>> {
        self.update(cx, |project, cx| project.apply_code_action(buffer_handle, action, push_to_history, cx))
    }
}
