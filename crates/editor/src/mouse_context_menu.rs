use std::fmt;
use std::fmt::Debug;
use std::fmt::Formatter;
use std::ops::Range;

use gpui::Context;
use gpui::DismissEvent;
use gpui::Entity;
use gpui::Focusable as _;
use gpui::Pixels;
use gpui::Point;
use gpui::Subscription;
use gpui::Window;
use gpui::prelude::FluentBuilder;
use ui::utils;
use workspace::OpenInTerminal;
use workspace::preview::OpenPreview;

use crate::Copy;
use crate::Cut;
use crate::DisplayPoint;
use crate::DisplaySnapshot;
use crate::Editor;
use crate::FindAllReferences;
use crate::GoToDeclaration;
use crate::GoToDefinition;
use crate::GoToImplementation;
use crate::GoToTypeDefinition;
use crate::Paste;
use crate::Rename;
use crate::RevealInFileManager;
use crate::SelectMode;
use crate::SelectionEffects;
use crate::SelectionExt;
use crate::ToDisplayPoint;
use crate::ToggleCodeActions;
use crate::ToggleMinimap;
use crate::actions::CopyReference;
use crate::actions::ExtractConstant;
use crate::actions::ExtractVariable;
use crate::actions::Format;
use crate::actions::FormatSelections;
use crate::actions::ImportClass;
use crate::actions::InlineVariable;
use crate::actions::RemoveUnusedImports;
use crate::selections_collection::SelectionsCollection;

#[derive(Debug)]
pub enum MenuPosition {
    /// When the editor is scrolled, the context menu stays on the exact
    /// same position on the screen, never disappearing.
    PinnedToScreen(Point<Pixels>),
    /// When the editor is scrolled, the context menu follows the position it is associated with.
    /// Disappears when the position is no longer visible.
    PinnedToEditor { source: multi_buffer::Anchor, offset: Point<Pixels> },
}

pub struct MouseContextMenu {
    pub(crate) position: MenuPosition,
    pub(crate) context_menu: Entity<ui::ContextMenu>,
    _dismiss_subscription: Subscription,
    _cursor_move_subscription: Subscription,
}

impl Debug for MouseContextMenu {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("MouseContextMenu")
            .field("position", &self.position)
            .field("context_menu", &self.context_menu)
            .finish()
    }
}

impl MouseContextMenu {
    pub(crate) fn pinned_to_editor(
        editor: &mut Editor,
        source: multi_buffer::Anchor,
        position: Point<Pixels>,
        context_menu: Entity<ui::ContextMenu>,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Option<Self> {
        let editor_snapshot = editor.snapshot(window, cx);
        let content_origin = editor.last_bounds?.origin + Point { x: editor.gutter_dimensions.width, y: Pixels::ZERO };
        let source_position = editor.to_pixel_point(source, &editor_snapshot, window, cx)?;
        let menu_position =
            MenuPosition::PinnedToEditor { source, offset: position - (source_position + content_origin) };
        Some(MouseContextMenu::new(editor, menu_position, context_menu, window, cx))
    }

    pub(crate) fn new(
        editor: &Editor,
        position: MenuPosition,
        context_menu: Entity<ui::ContextMenu>,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Self {
        let context_menu_focus = context_menu.focus_handle(cx);

        // Since `ContextMenu` is rendered in a deferred fashion its focus
        // handle is not linked to the Editor's until after the deferred draw
        // callback runs.
        // We need to wait for that to happen before focusing it, so that
        // calling `contains_focused` on the editor's focus handle returns
        // `true` when the `ContextMenu` is focused.
        let focus_handle = context_menu_focus.clone();
        cx.on_next_frame(window, move |_, window, cx| {
            cx.on_next_frame(window, move |_, window, cx| {
                window.focus(&focus_handle, cx);
            });
        });

        let _dismiss_subscription = cx.subscribe_in(&context_menu, window, {
            let context_menu_focus = context_menu_focus.clone();
            move |editor, _, _event: &DismissEvent, window, cx| {
                editor.mouse_context_menu.take();
                if context_menu_focus.contains_focused(window, cx) {
                    window.focus(&editor.focus_handle(cx), cx);
                }
            }
        });

        let selection_init = *editor.selections.newest_anchor();

        let _cursor_move_subscription =
            cx.subscribe_in(&cx.entity(), window, move |editor, _, event: &crate::EditorEvent, window, cx| {
                let crate::EditorEvent::SelectionsChanged { local: true } = event else {
                    return;
                };
                let display_snapshot = &editor.display_map.update(cx, |display_map, cx| display_map.snapshot(cx));
                let selection_init_range = selection_init.display_range(display_snapshot);
                let selection_now_range = editor.selections.newest_anchor().display_range(display_snapshot);
                if selection_now_range == selection_init_range {
                    return;
                }
                editor.mouse_context_menu.take();
                if context_menu_focus.contains_focused(window, cx) {
                    window.focus(&editor.focus_handle(cx), cx);
                }
            });

        Self { position, context_menu, _dismiss_subscription, _cursor_move_subscription }
    }
}

fn display_ranges<'a>(
    display_map: &'a DisplaySnapshot,
    selections: &'a SelectionsCollection,
) -> impl Iterator<Item = Range<DisplayPoint>> + 'a {
    let pending = selections.pending_anchor();
    selections
        .disjoint_anchors()
        .iter()
        .chain(pending)
        .map(move |s| s.start.to_display_point(display_map)..s.end.to_display_point(display_map))
}

/// The menu of a right click on the minimap.
pub(crate) fn deploy_minimap_menu(
    editor: &mut Editor,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let focus = editor.focus_handle(cx);
    window.focus(&focus, cx);
    let menu = ui::ContextMenu::build(window, cx, |menu, _, _| {
        menu.context(focus).action("Hide Minimap", Box::new(ToggleMinimap))
    });
    editor.mouse_context_menu =
        Some(MouseContextMenu::new(editor, MenuPosition::PinnedToScreen(position), menu, window, cx));
    cx.notify();
}

pub fn deploy_context_menu(
    editor: &mut Editor,
    position: Option<Point<Pixels>>,
    point: DisplayPoint,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if !editor.is_focused(window) {
        window.focus(&editor.focus_handle(cx), cx);
    }

    let display_map = editor.display_snapshot(cx);
    let source_anchor = display_map.display_point_to_anchor(point, text::Bias::Right);
    let context_menu = if let Some(custom) = editor.custom_context_menu.take() {
        let menu = custom(editor, point, window, cx);
        editor.custom_context_menu = Some(custom);
        let Some(menu) = menu else {
            return;
        };
        menu
    } else {
        // Don't show context menu for inline editors (only applies to default menu)
        if !editor.mode().is_full() {
            return;
        }

        // Don't show the context menu if there isn't a project associated with this editor
        let Some(project) = editor.project.clone() else {
            return;
        };

        let snapshot = editor.snapshot(window, cx);
        let display_map = editor.display_snapshot(cx);
        let buffer = snapshot.buffer_snapshot();
        let anchor = buffer.anchor_before(point.to_point(&display_map));
        if !display_ranges(&display_map, &editor.selections).any(|r| r.contains(&point)) {
            // Move the cursor to the clicked location so that dispatched actions make sense
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
                s.clear_disjoint();
                s.set_pending_anchor_range(anchor..anchor, SelectMode::Character);
            });
        }

        let focus = window.focused(cx);
        let has_reveal_target = editor.target_file(cx).is_some();
        let buffer_id = buffer.anchor_to_buffer_anchor(anchor).map(|(buffer_anchor, _)| buffer_anchor.buffer_id);
        let has_git_repo = buffer_id.is_some_and(|buffer_id| {
            project.read(cx).git_store().read(cx).repository_and_path_for_buffer_id(buffer_id, cx).is_some()
        });
        let (annotations_label, can_annotate) = editor.annotations_menu_item(buffer_id, cx);

        let format_selections = window.is_action_available(&FormatSelections, cx);
        let can_edit = !editor.read_only(cx);
        let java = editor.java_menu(cx);

        let can_preview = window.is_action_available(&OpenPreview, cx);
        let minimap_label = editor
            .supports_minimap(cx)
            .then(|| if editor.minimap(cx).is_some() { "Hide Minimap" } else { "Show Minimap" });

        ui::ContextMenu::build(window, cx, |menu, _window, _cx| {
            let builder = menu
                .on_blur_subscription(Subscription::new(|| {}))
                .action("Go to Definition", Box::new(GoToDefinition::default()))
                .action("Go to Declaration", Box::new(GoToDeclaration::default()))
                .action("Go to Type Definition", Box::new(GoToTypeDefinition::default()))
                .action("Go to Implementation", Box::new(GoToImplementation::default()))
                .action("Find All References", Box::new(FindAllReferences::default()))
                .separator()
                .action_disabled_when(!can_edit, "Rename Symbol", Box::new(Rename))
                .when_some(java.import, |menu, label| menu.action(label, Box::new(ImportClass)))
                .when_some(java.inline, |menu, label| menu.action(label, Box::new(InlineVariable)))
                .when(java.extract.is_in_method, |menu| menu.action("Extract Variable", Box::new(ExtractVariable)))
                .when(java.extract.may_be_constant, |menu| menu.action("Extract Constant", Box::new(ExtractConstant)))
                .when(java.has_unused_imports, |menu| {
                    menu.action("Remove Unused Imports", Box::new(RemoveUnusedImports))
                })
                .action_disabled_when(!can_edit, "Format Buffer", Box::new(Format))
                .when(format_selections, |cx| {
                    cx.action_disabled_when(!can_edit, "Format Selections", Box::new(FormatSelections))
                })
                .action_disabled_when(
                    !can_edit,
                    "Show Code Actions",
                    Box::new(ToggleCodeActions { deployed_from: None, quick_launch: false }),
                )
                .separator()
                .action_disabled_when(!can_edit, "Cut", Box::new(Cut))
                .action("Copy", Box::new(Copy))
                .action("Copy Reference", Box::new(CopyReference))
                .action_disabled_when(!can_edit, "Paste", Box::new(Paste))
                .separator()
                .action_disabled_when(
                    !has_reveal_target,
                    utils::reveal_in_file_manager_label(),
                    Box::new(RevealInFileManager),
                )
                .when(can_preview, |builder| builder.action("Open Preview", Box::new(OpenPreview)))
                .action_disabled_when(!has_reveal_target, "Open in Terminal", Box::new(OpenInTerminal))
                .action_disabled_when(!has_git_repo, "View File History", Box::new(git::FileHistory))
                .action_disabled_when(!can_annotate, annotations_label, Box::new(git::Blame))
                .when_some(minimap_label, |menu, label| menu.separator().action(label, Box::new(ToggleMinimap)));
            match focus {
                Some(focus) => builder.context(focus),
                None => builder,
            }
        })
    };

    editor.mouse_context_menu = match position {
        Some(position) => MouseContextMenu::pinned_to_editor(editor, source_anchor, position, context_menu, window, cx),
        None => {
            let character_size = editor.character_dimensions(window, cx);
            let menu_position = MenuPosition::PinnedToEditor {
                source: source_anchor,
                offset: gpui::point(character_size.em_width, character_size.line_height),
            };
            Some(MouseContextMenu::new(editor, menu_position, context_menu, window, cx))
        }
    };
    cx.notify();
}
