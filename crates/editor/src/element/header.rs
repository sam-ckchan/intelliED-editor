use std::path::Path;

use ed_actions::workspace::CopyPath;
use ed_actions::workspace::CopyRelativePath;
use file_icons::FileIcons;
use git::status::FileStatus;
use gpui::Action;
use gpui::AnyElement;
use gpui::App;
use gpui::AvailableSpace;
use gpui::ClickEvent;
use gpui::ClipboardItem;
use gpui::DefiniteLength;
use gpui::Entity;
use gpui::Focusable as _;
use gpui::Hitbox;
use gpui::IntoElement;
use gpui::Length;
use gpui::Modifiers;
use gpui::MouseButton;
use gpui::ParentElement;
use gpui::Pixels;
use gpui::SharedString;
use gpui::Styled;
use gpui::Window;
use gpui::WindowBackgroundAppearance;
use gpui::div;
use gpui::linear_color_stop;
use gpui::linear_gradient;
use gpui::size;
use multi_buffer::Anchor;
use multi_buffer::ExcerptBoundaryInfo;
use multi_buffer::MultiBuffer;
use project::Entry;
use rustc_hash::FxHashMap;
use text::BufferId;
use theme::ActiveTheme;
use ui::ButtonLike;
use ui::ContextMenu;
use ui::DiffStat;
use ui::Indicator;
use ui::Tooltip;
use ui::font;
use ui::prelude::Button;
use ui::prelude::ButtonCommon;
use ui::prelude::ButtonStyle;
use ui::prelude::Clickable;
use ui::prelude::Color;
use ui::prelude::FixedWidth;
use ui::prelude::FluentBuilder;
use ui::prelude::Icon;
use ui::prelude::IconName;
use ui::prelude::InteractiveElement;
use ui::prelude::Label;
use ui::prelude::LabelCommon;
use ui::prelude::StatefulInteractiveElement;
use ui::prelude::h_flex;
use ui::prelude::rems_from_px;
use ui::prelude::v_flex;
use ui::right_click_menu;
use ui::text_for_keystroke;
use ui::utils::WithRemSize;
use workspace::OpenInTerminal;
use workspace::OpenTerminal;
use workspace::RevealInProjectPanel;

use super::BlockLayout;
use super::EditorElement;
use crate::BUFFER_HEADER_PADDING;
use crate::DisplayRow;
use crate::Editor;
use crate::EditorSnapshot;
use crate::FILE_HEADER_HEIGHT;
use crate::JumpData;
use crate::MULTI_BUFFER_EXCERPT_HEADER_HEIGHT;
use crate::StickyHeaderExcerpt;
use crate::ToggleFold;
use crate::ToggleFoldAll;
use crate::actions::FoldAll;
use crate::actions::UnfoldAll;
use crate::items::file_icon;
use crate::scroll::ScrollOffset;
use crate::scroll::ScrollPixelOffset;

impl EditorElement {
    pub(super) const fn should_show_buffer_headers(&self) -> bool {
        self.split_side.is_none()
    }

    pub(super) fn layout_sticky_buffer_header(
        &self,
        StickyHeaderExcerpt { excerpt }: StickyHeaderExcerpt<'_>,
        scroll_position: gpui::Point<ScrollOffset>,
        line_height: Pixels,
        right_margin: Pixels,
        snapshot: &EditorSnapshot,
        hitbox: &Hitbox,
        selected_buffer_ids: &[BufferId],
        blocks: &[BlockLayout],
        latest_selection_anchors: &FxHashMap<BufferId, Anchor>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let jump_data = header_jump_data(
            snapshot,
            DisplayRow(scroll_position.y as u32),
            FILE_HEADER_HEIGHT + MULTI_BUFFER_EXCERPT_HEADER_HEIGHT,
            excerpt,
            latest_selection_anchors,
        );

        let editor_bg_color = cx.theme().colors().editor_background;

        let selected = selected_buffer_ids.contains(&excerpt.buffer_id());

        let available_width = hitbox.bounds.size.width - right_margin;

        let mut header = v_flex()
            .w_full()
            .relative()
            .child(
                div()
                    .w(available_width)
                    .h(FILE_HEADER_HEIGHT as f32 * line_height)
                    .bg(linear_gradient(
                        0.,
                        linear_color_stop(editor_bg_color.opacity(0.), 0.),
                        linear_color_stop(editor_bg_color, 0.6),
                    ))
                    .absolute()
                    .top_0(),
            )
            .child(
                render_buffer_header(&self.editor, excerpt, false, selected, true, jump_data, window, cx)
                    .into_any_element(),
            )
            .into_any_element();

        let mut origin = hitbox.origin;
        // Move floating header up to avoid colliding with the next buffer header.
        for block in blocks {
            if !block.is_buffer_header {
                continue;
            }

            let Some(display_row) = block.row.filter(|row| row.0 > scroll_position.y as u32) else {
                continue;
            };

            let max_row = display_row.0.saturating_sub(FILE_HEADER_HEIGHT);
            let offset = scroll_position.y - max_row as f64;

            if offset > 0.0 {
                origin.y -= Pixels::from(offset * ScrollPixelOffset::from(line_height));
            }
            break;
        }

        let size = size(AvailableSpace::Definite(available_width), AvailableSpace::MinContent);

        header.prepaint_as_root(origin, size, window, cx);

        header
    }
}

pub(crate) fn header_jump_data(
    editor_snapshot: &EditorSnapshot,
    block_row_start: DisplayRow,
    height: u32,
    first_excerpt: &ExcerptBoundaryInfo,
    latest_selection_anchors: &FxHashMap<BufferId, Anchor>,
) -> JumpData {
    let multibuffer_snapshot = editor_snapshot.buffer_snapshot();
    let buffer = first_excerpt.buffer(multibuffer_snapshot);
    let (jump_anchor, jump_buffer, excerpt_start) = if let Some(anchor) =
        latest_selection_anchors.get(&first_excerpt.buffer_id())
        && let Some((jump_anchor, selection_buffer)) = multibuffer_snapshot.anchor_to_buffer_anchor(*anchor)
    {
        let jump_offset = text::ToOffset::to_offset(&jump_anchor, selection_buffer);
        let selection_excerpt_start = multibuffer_snapshot
            .excerpts_for_buffer(jump_anchor.buffer_id)
            .find(|excerpt| {
                let start = text::ToOffset::to_offset(&excerpt.context.start, selection_buffer);
                let end = text::ToOffset::to_offset(&excerpt.context.end, selection_buffer);
                start <= jump_offset && jump_offset <= end
            })
            .map(|excerpt| excerpt.context.start)
            .unwrap_or(first_excerpt.range.context.start);
        (jump_anchor, selection_buffer, selection_excerpt_start)
    } else {
        (first_excerpt.range.primary.start, buffer, first_excerpt.range.context.start)
    };
    let jump_position = language::ToPoint::to_point(&jump_anchor, jump_buffer);
    let rows_from_excerpt_start = if jump_anchor == excerpt_start {
        0
    } else {
        let excerpt_start_point = language::ToPoint::to_point(&excerpt_start, jump_buffer);
        jump_position.row.saturating_sub(excerpt_start_point.row)
    };

    let line_offset_from_top = (block_row_start.0 + height + rows_from_excerpt_start)
        .saturating_sub(editor_snapshot.scroll_anchor.scroll_position(&editor_snapshot.display_snapshot).y as u32);

    JumpData::MultiBufferPoint { anchor: jump_anchor, position: jump_position, line_offset_from_top }
}

pub(crate) fn render_buffer_header(
    editor: &Entity<Editor>,
    for_excerpt: &ExcerptBoundaryInfo,
    is_folded: bool,
    is_selected: bool,
    is_sticky: bool,
    jump_data: JumpData,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let buffer_id = for_excerpt.buffer_id();
    let header_hovered_state = window.use_keyed_state(("buffer-header-hovered", buffer_id.as_u64()), cx, |_, _| false);
    let header_hovered = *header_hovered_state.read(cx);
    let editor_read = editor.read(cx);
    let multi_buffer = editor_read.buffer.read(cx);
    let is_read_only = editor_read.is_view_only(cx);
    let multibuffer_snapshot = multi_buffer.snapshot(cx);
    let buffer = for_excerpt.buffer(&multibuffer_snapshot);

    let file_status =
        multi_buffer.all_diff_hunks_expanded().then(|| editor_read.status_for_buffer_id(buffer_id, cx)).flatten();
    let diff_stat = multi_buffer
        .all_diff_hunks_expanded()
        .then(|| multibuffer_snapshot.diff_for_buffer_id(buffer_id))
        .flatten()
        .map(|diff| diff.changed_row_counts())
        .filter(|(added, removed)| *added > 0 || *removed > 0);
    let indicator = multi_buffer.buffer(buffer_id).and_then(|buffer| {
        let buffer = buffer.read(cx);
        let indicator_color = match (buffer.has_conflict(), buffer.is_dirty()) {
            (true, _) => Some(Color::Warning),
            (_, true) => Some(Color::Accent),
            (false, false) => None,
        };
        indicator_color.map(|indicator_color| Indicator::dot().color(indicator_color))
    });

    let occurrences = editor_read.occurrences.as_ref().map(|occurrences| {
        let count = occurrences.count_in(buffer_id);
        let text = if count == 1 { "1 match".to_string() } else { format!("{count} matches") };
        Label::new(text).size(ui::LabelSize::Small).color(Color::Muted).single_line()
    });

    let note =
        editor_read.addons.values().find_map(|addon| addon.buffer_header_note(buffer_id)).map(|(note, tooltip)| {
            div()
                .id(("buffer-header-note", buffer_id.as_u64()))
                .flex_none()
                .child(Label::new(note).size(ui::LabelSize::Small).color(Color::Muted).single_line())
                .tooltip(Tooltip::text(tooltip))
        });

    let include_root = editor_read
        .project
        .as_ref()
        .map(|project| project.read(cx).visible_worktrees(cx).count() > 1)
        .unwrap_or_default();
    let file = buffer.file();
    let can_open_excerpts = file.is_none_or(|file| file.can_open());
    let relative_path = buffer.resolve_file_path(include_root, cx);
    let (parent_path, filename) = if let Some(path) = &relative_path {
        if file.is_some() {
            let (dir, file_name) = path::split(path);
            (dir.map(|dir| dir.to_owned()), Some(file_name.to_owned()))
        } else {
            (None, Some(path.clone()))
        }
    } else {
        (None, None)
    };
    let focus_handle = editor_read.focus_handle(cx);
    let colors = cx.theme().colors();
    // On transparent windows, only render an opaque `editor_subheader_background` so it masks
    // the editor content beneath it without creating a darker bar. Sticky shadows still require
    // an opaque window to avoid rendering as a halo.
    let opaque_window = cx.theme().window_background_appearance() == WindowBackgroundAppearance::Opaque;
    let show_header_background = opaque_window || colors.editor_subheader_background.is_opaque();

    // Only on hover, so the header holding the cursor doesn't look different from the rest.
    let show_open_file_button = can_open_excerpts && relative_path.is_some() && header_hovered;
    let open_file_label = editor_read.addons.values().find_map(|addon| addon.open_file_label()).unwrap_or("Open File");

    let full_file_diff_opener = editor_read.addons.values().find_map(|addon| addon.full_file_diff_opener(buffer, cx));
    let header_diff_opener = full_file_diff_opener.clone().filter(|_| header_hovered);

    let header = div()
        .id(("buffer-header", buffer_id.as_u64()))
        .on_hover(move |hovered, _window, cx| {
            header_hovered_state.update(cx, |state, cx| {
                if *state != *hovered {
                    *state = *hovered;
                    cx.notify();
                }
            });
        })
        .p(BUFFER_HEADER_PADDING)
        .w_full()
        .h(FILE_HEADER_HEIGHT as f32 * window.line_height())
        .child(
            h_flex()
                .group("buffer-header-group")
                .size_full()
                .flex_basis(Length::Definite(DefiniteLength::Fraction(0.667)))
                .pl_1()
                .pr_2()
                .rounded_sm()
                .gap_1p5()
                .border_1()
                .map(|border| {
                    let border_color = if is_selected && is_folded && focus_handle.contains_focused(window, cx) {
                        colors.border_focused
                    } else {
                        colors.border
                    };
                    border.border_color(border_color)
                })
                .when(is_sticky && opaque_window, |s| s.shadow_md())
                .when(show_header_background, |s| s.bg(colors.editor_subheader_background))
                // Flatten the hover tint onto the header so it stays opaque and the
                // split divider underneath doesn't show through.
                .hover(|s| {
                    s.bg(if show_header_background {
                        colors.editor_subheader_background.blend(colors.element_hover)
                    } else {
                        colors.element_hover
                    })
                })
                .map(|header| {
                    let editor = editor.clone();
                    let buffer_id = for_excerpt.buffer_id();
                    let toggle_chevron_icon = FileIcons::get_chevron_icon(!is_folded, cx).map(Icon::from_path);
                    let button_size = rems_from_px(28_f32);

                    header.child(
                        div().hover(|style| style.bg(colors.element_selected)).rounded_xs().child(
                            ButtonLike::new("toggle-buffer-fold")
                                .style(ButtonStyle::Transparent)
                                .height(button_size.into())
                                .width(button_size)
                                .children(toggle_chevron_icon)
                                .tooltip({
                                    let focus_handle = focus_handle.clone();
                                    let is_folded_for_tooltip = is_folded;
                                    move |_window, cx| {
                                        Tooltip::with_meta_in(
                                            if is_folded_for_tooltip { "Unfold Excerpt" } else { "Fold Excerpt" },
                                            Some(&ToggleFold),
                                            format!(
                                                "{} to toggle all",
                                                text_for_keystroke(&Modifiers::alt(), "click", cx)
                                            ),
                                            &focus_handle,
                                            cx,
                                        )
                                    }
                                })
                                .on_click(move |event, window, cx| {
                                    if event.modifiers().alt {
                                        editor.update(cx, |editor, cx| {
                                            editor.toggle_fold_all(&ToggleFoldAll, window, cx);
                                        });
                                    } else if is_folded {
                                        editor.update(cx, |editor, cx| {
                                            editor.unfold_buffer(buffer_id, cx);
                                        });
                                    } else {
                                        editor.update(cx, |editor, cx| {
                                            editor.fold_buffer(buffer_id, cx);
                                        });
                                    }
                                }),
                        ),
                    )
                })
                .children(
                    editor_read
                        .addons
                        .values()
                        .filter_map(|addon| addon.render_buffer_header_controls(for_excerpt, buffer, window, cx))
                        .take(1),
                )
                .when(!is_read_only, |this| {
                    this.child(h_flex().size_3().justify_center().flex_shrink_0().children(indicator))
                })
                .child(
                    h_flex()
                        .cursor_pointer()
                        .id("path_header_block")
                        .min_w_0()
                        .size_full()
                        .gap_1()
                        .justify_between()
                        .overflow_hidden()
                        .child(h_flex().min_w_0().flex_1().gap_0p5().overflow_hidden().map(|path_header| {
                            let filename =
                                filename.map(SharedString::from).unwrap_or_else(|| MultiBuffer::DEFAULT_TITLE.into());

                            let full_path = match parent_path.as_deref() {
                                Some(parent) if !parent.is_empty() => {
                                    format!("{}{}", parent, filename.as_str())
                                }
                                _ => filename.as_str().to_string(),
                            };

                            path_header
                                .child(
                                    ButtonLike::new("filename-button")
                                        .child(if buffer.capability.editable() {
                                            let path = Path::new(filename.as_str());
                                            let icon = match buffer.file() {
                                                Some(file) => file_icon(file, cx),
                                                None => FileIcons::get_icon(path, cx),
                                            };
                                            let icon = icon.unwrap_or_default();
                                            Icon::from_path(icon).color(Color::Muted)
                                        } else {
                                            Icon::new(IconName::FileLock).color(Color::Muted)
                                        })
                                        .child(
                                            Label::new(filename)
                                                .single_line()
                                                .color(file_status_label_color(file_status))
                                                .buffer_font()
                                                .when(file_status.is_some_and(|s| s.is_deleted()), |label| {
                                                    label.strikethrough()
                                                }),
                                        )
                                        .tooltip(move |_, cx| {
                                            Tooltip::with_meta(open_file_label, None, full_path.clone(), cx)
                                        })
                                        .on_click(window.listener_for(editor, {
                                            let jump_data = jump_data.clone();
                                            move |editor, e: &ClickEvent, window, cx| {
                                                editor.open_excerpts_common(
                                                    jump_data.clone(),
                                                    e.modifiers().secondary(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                                .when_some(parent_path, |then, path| {
                                    then.child(Label::new(path).buffer_font().truncate_start().color(
                                        if file_status.is_some_and(FileStatus::is_deleted) {
                                            Color::Custom(colors.text_disabled)
                                        } else {
                                            Color::Custom(colors.text_muted)
                                        },
                                    ))
                                })
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .children(occurrences)
                                .children(note)
                                .when_some(diff_stat, |this, (added, removed)| {
                                    let ui_font_size = font::ui_font_size(cx);
                                    this.child(WithRemSize::new(ui_font_size).child(DiffStat::new(
                                        ("buffer-header-diff-stat", buffer_id.as_u64()),
                                        added as usize,
                                        removed as usize,
                                    )))
                                })
                                .when_some(header_diff_opener, |this, open_diff| {
                                    this.child(
                                        Button::new("full-file-diff-button", "Full File Diff")
                                            .style(ButtonStyle::OutlinedCustom(cx.theme().colors().border.opacity(0.6)))
                                            .layer(ui::ElevationIndex::ElevatedSurface)
                                            .tooltip(Tooltip::text("Compare the complete file"))
                                            .on_click(move |_, window, cx| open_diff(window, cx)),
                                    )
                                })
                                .when(show_open_file_button, |this| {
                                    this.child(
                                        Button::new("open-file-button", open_file_label)
                                            .style(ButtonStyle::OutlinedCustom(cx.theme().colors().border.opacity(0.6)))
                                            .layer(ui::ElevationIndex::ElevatedSurface)
                                            .on_click(window.listener_for(editor, {
                                                let jump_data = jump_data.clone();
                                                move |editor, e: &ClickEvent, window, cx| {
                                                    editor.open_excerpts_common(
                                                        jump_data.clone(),
                                                        e.modifiers().secondary(),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            })),
                                    )
                                }),
                        )
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(window.listener_for(editor, {
                            let buffer_id = for_excerpt.buffer_id();
                            move |editor, e: &ClickEvent, window, cx| {
                                if e.modifiers().alt {
                                    editor.open_excerpts_common(
                                        jump_data.clone(),
                                        e.modifiers().secondary(),
                                        window,
                                        cx,
                                    );
                                    return;
                                }

                                if is_folded {
                                    editor.unfold_buffer(buffer_id, cx);
                                } else {
                                    editor.fold_buffer(buffer_id, cx);
                                }
                            }
                        })),
                ),
        );

    let file = buffer.file().cloned();
    let editor = editor.clone();
    let buffer_snapshot = buffer.clone();

    right_click_menu(("buffer-header-context-menu", buffer_id.as_u64())).trigger(move |_, _, _| header).menu(
        move |window, cx| {
            let menu_context = focus_handle.clone();
            let editor = editor.clone();
            let file = file.clone();
            let buffer_snapshot = buffer_snapshot.clone();
            let full_file_diff_opener = full_file_diff_opener.clone();
            ContextMenu::build(window, cx, move |mut menu, window, cx| {
                let shows_project_file_actions =
                    editor.read(cx).addons.values().all(|addon| addon.shows_project_file_actions());
                let mut has_file_entries = false;
                if let Some(file) = file
                    && let Some(project) = editor.read(cx).project()
                    && let Some(worktree) = project.read(cx).worktree_for_id(file.worktree_id(cx), cx)
                {
                    has_file_entries = true;
                    let worktree = worktree.read(cx);
                    let relative_path = file.path();
                    let entry_for_path = worktree.entry_for_path(relative_path);
                    let abs_path = entry_for_path.map(|e| {
                        e.canonical_path
                            .as_deref()
                            .map_or_else(|| worktree.absolutize(relative_path), Path::to_path_buf)
                    });
                    let has_relative_path = worktree.root_entry().is_some_and(Entry::is_dir);

                    let parent_abs_path = abs_path.as_ref().and_then(|abs_path| Some(abs_path.parent()?.to_path_buf()));
                    let relative_path = has_relative_path.then_some(relative_path).map(ToOwned::to_owned);

                    let visible_in_project_panel =
                        shows_project_file_actions && relative_path.is_some() && worktree.is_visible();
                    let reveal_in_project_panel =
                        entry_for_path.filter(|_| visible_in_project_panel).map(|entry| entry.id);
                    let parent_abs_path = parent_abs_path.filter(|_| shows_project_file_actions);
                    menu = menu
                        .when_some(abs_path, |menu, abs_path| {
                            menu.entry(
                                "Copy Path",
                                Some(Box::new(CopyPath)),
                                window.handler_for(&editor, move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        abs_path.to_string_lossy().into_owned(),
                                    ));
                                }),
                            )
                        })
                        .when_some(relative_path, |menu, relative_path| {
                            menu.entry(
                                "Copy Relative Path",
                                Some(Box::new(CopyRelativePath)),
                                window.handler_for(&editor, move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        relative_path.display().to_string(),
                                    ));
                                }),
                            )
                        })
                        .when(reveal_in_project_panel.is_some() || parent_abs_path.is_some(), |menu| menu.separator())
                        .when_some(reveal_in_project_panel, |menu, entry_id| {
                            menu.entry(
                                "Reveal In Project Panel",
                                Some(Box::new(RevealInProjectPanel::default())),
                                window.handler_for(&editor, move |editor, _, cx| {
                                    if let Some(project) = &mut editor.project {
                                        project.update(cx, |_, cx| {
                                            cx.emit(project::Event::RevealInProjectPanel(entry_id))
                                        });
                                    }
                                }),
                            )
                        })
                        .when_some(parent_abs_path, |menu, parent_abs_path| {
                            menu.entry(
                                "Open in Terminal",
                                Some(Box::new(OpenInTerminal)),
                                window.handler_for(&editor, move |_, window, cx| {
                                    window.dispatch_action(
                                        OpenTerminal { working_directory: parent_abs_path.clone() }.boxed_clone(),
                                        cx,
                                    );
                                }),
                            )
                        });
                }

                if let Some(open_diff) = full_file_diff_opener {
                    menu = menu
                        .entry("Open Full File Diff", None, move |window, cx| open_diff(window, cx))
                        .when(has_file_entries, |menu| menu.separator());
                }

                menu = editor.update(cx, |editor, cx| {
                    let mut menu = menu;
                    for addon in editor.addons.values() {
                        menu = addon.extend_buffer_header_context_menu(menu, &buffer_snapshot, window, cx);
                    }
                    menu
                });

                menu.when(has_file_entries, |menu| menu.separator())
                    .action("Fold All", Box::new(FoldAll))
                    .action("Unfold All", Box::new(UnfoldAll))
                    .context(menu_context)
            })
        },
    )
}

pub fn file_status_label_color(file_status: Option<FileStatus>) -> Color {
    file_status.map_or(Color::Default, |status| {
        if status.is_conflicted() {
            Color::Conflict
        } else if status.is_modified() {
            Color::Modified
        } else if status.is_deleted() {
            Color::Disabled
        } else if status.is_created() {
            Color::Created
        } else {
            Color::Default
        }
    })
}
