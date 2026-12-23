use gpui::Action;
use gpui::AnyElement;
use gpui::App;
use gpui::Context;
use gpui::Entity;
use gpui::Global;
use gpui::Window;
use gpui::actions;
use ui::IconName;
use ui::Tooltip;
use ui::prelude::ButtonCommon;
use ui::prelude::Clickable;
use ui::prelude::IntoElement;
use ui::prelude::Toggleable;

use crate::ItemHandle;
use crate::Pane;
use crate::Workspace;
use crate::pane;

actions!(
    preview,
    [
        /// Opens a preview of the current file (SVG or tabular data), or switches a Markdown file's tab between
        /// source and preview.
        OpenPreview,
        /// Opens a preview of the current file in a split pane.
        OpenPreviewToTheSide,
        /// Shows the source of the current file in its tab.
        ShowSource,
        /// Shows the current file's source and preview side by side in its tab.
        ShowSourceAndPreview,
        /// Shows the preview of the current file in its tab, instead of the source.
        ShowPreview,
    ]
);

/// What the tab of a file with an in-tab preview shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewMode {
    Source,
    SideBySide,
    Preview,
}

impl PreviewMode {
    /// Every mode, in the order of the tab bar buttons.
    const ALL: [Self; 3] = [Self::Source, Self::SideBySide, Self::Preview];

    /// The mode [`OpenPreview`] switches to.
    const fn toggled(self) -> Self {
        match self {
            Self::Source | Self::SideBySide => Self::Preview,
            Self::Preview => Self::Source,
        }
    }

    const fn action(self) -> &'static dyn Action {
        match self {
            Self::Source => &ShowSource,
            Self::SideBySide => &ShowSourceAndPreview,
            Self::Preview => &ShowPreview,
        }
    }

    const fn button(self) -> (&'static str, IconName, &'static str) {
        match self {
            Self::Source => ("show-source", IconName::Code, "Source"),
            Self::SideBySide => ("show-source-and-preview", IconName::SplitRight, "Source and Preview"),
            Self::Preview => ("show-preview", IconName::Eye, "Preview"),
        }
    }
}

/// Shows a preview in the file's own tab.
pub struct InTabPreview {
    /// `None` when `item` has no in-tab preview.
    pub mode: fn(&dyn ItemHandle, &App) -> Option<PreviewMode>,
    pub set_mode: fn(&Workspace, &dyn ItemHandle, PreviewMode, &mut Window, &mut Context<Workspace>),
}

/// A kind of file preview, registered by the crate that renders it. The first
/// registered provider that can preview an item wins.
pub struct PreviewProvider {
    /// The tab bar button's tooltip for `item`, `None` when it can't be previewed.
    pub label: fn(&dyn ItemHandle, &App) -> Option<&'static str>,
    /// Opens the preview of `item` in `pane`, or beside `pane` when `to_the_side`.
    pub open: OpenPreviewFn,
    pub in_tab: Option<InTabPreview>,
}

pub type OpenPreviewFn = fn(&mut Workspace, &dyn ItemHandle, Entity<Pane>, bool, &mut Window, &mut Context<Workspace>);

#[derive(Default)]
struct PreviewProviders(Vec<PreviewProvider>);

impl Global for PreviewProviders {}

pub fn register_preview_provider(provider: PreviewProvider, cx: &mut App) {
    cx.default_global::<PreviewProviders>().0.push(provider);
}

fn find_provider<'a>(item: &dyn ItemHandle, cx: &'a App) -> Option<(&'a PreviewProvider, &'static str)> {
    let providers = cx.try_global::<PreviewProviders>()?;
    providers.0.iter().find_map(|provider| (provider.label)(item, cx).map(|label| (provider, label)))
}

/// Whether `item` has a preview. Panes only handle the preview actions then,
/// so menus can check `Window::is_action_available`.
pub(crate) fn has_preview(item: &dyn ItemHandle, cx: &App) -> bool {
    find_provider(item, cx).is_some()
}

/// What `item`'s tab shows, `None` when it can't show a preview in place.
pub(crate) fn preview_mode(item: &dyn ItemHandle, cx: &App) -> Option<PreviewMode> {
    let (provider, _) = find_provider(item, cx)?;
    (provider.in_tab.as_ref()?.mode)(item, cx)
}

/// Switches what `item`'s tab shows, and activates the tab.
pub fn set_preview_mode(
    workspace: &mut Workspace,
    item: &dyn ItemHandle,
    mode: PreviewMode,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(set_mode) =
        find_provider(item, cx).and_then(|(provider, _)| provider.in_tab.as_ref()).map(|in_tab| in_tab.set_mode)
    else {
        return;
    };
    set_mode(workspace, item, mode, window, cx);
    // Also points the toolbar's search at what is shown now.
    workspace.activate_item(item, true, true, window, cx);
}

/// Switches `item`'s tab between source and preview.
pub fn toggle_preview(
    workspace: &mut Workspace,
    item: &dyn ItemHandle,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if let Some(mode) = preview_mode(item, cx) {
        set_preview_mode(workspace, item, mode.toggled(), window, cx);
    }
}

pub(crate) fn open_preview(
    workspace: &mut Workspace,
    item: &dyn ItemHandle,
    pane: Entity<Pane>,
    to_the_side: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if !to_the_side && preview_mode(item, cx).is_some() {
        toggle_preview(workspace, item, window, cx);
    } else if let Some((provider, _)) = find_provider(item, cx) {
        let open = provider.open;
        open(workspace, item, pane, to_the_side, window, cx);
    }
}

/// The tab bar's buttons for an item that has a preview: one per [`PreviewMode`]
/// when it is shown in the item's own tab, or else an eye button that opens it.
/// Option-click on the eye opens a preview in a split.
pub(crate) fn render_tab_bar_preview_buttons(pane: &Pane, cx: &App) -> Vec<AnyElement> {
    let Some(item) = pane.active_item() else {
        return Vec::new();
    };
    match preview_mode(item.as_ref(), cx) {
        Some(current) => PreviewMode::ALL
            .into_iter()
            .map(|mode| render_mode_button(pane, item.boxed_clone(), mode, current))
            .collect(),
        None => render_open_preview_button(pane, item, cx).into_iter().collect(),
    }
}

fn render_mode_button(pane: &Pane, item: Box<dyn ItemHandle>, mode: PreviewMode, current: PreviewMode) -> AnyElement {
    let workspace = pane.workspace.clone();
    let (id, icon, label) = mode.button();
    pane::top_row_icon_button(id, icon)
        .toggle_state(mode == current)
        .tooltip(move |_window, cx| {
            let action: &dyn Action = if mode == current.toggled() { &OpenPreview } else { mode.action() };
            if mode == PreviewMode::Preview {
                let hint = split_hint(&ui::text_for_keystroke(&gpui::Modifiers::alt(), "click", cx));
                Tooltip::with_meta(label, Some(action), hint, cx)
            } else {
                Tooltip::for_action(label, action, cx)
            }
        })
        .on_click(move |_, window, cx| {
            let to_the_side = mode == PreviewMode::Preview && window.modifiers().alt;
            workspace
                .update(cx, |workspace, cx| {
                    if !to_the_side {
                        set_preview_mode(workspace, item.as_ref(), mode, window, cx);
                    } else if let Some(pane) = workspace.pane_for(item.as_ref()) {
                        open_preview(workspace, item.as_ref(), pane, true, window, cx);
                    }
                })
                .ok();
        })
        .into_any_element()
}

fn render_open_preview_button(pane: &Pane, item: Box<dyn ItemHandle>, cx: &App) -> Option<AnyElement> {
    let (_, label) = find_provider(item.as_ref(), cx)?;
    let workspace = pane.workspace.clone();
    Some(
        pane::top_row_icon_button("toggle-preview", IconName::Eye)
            .tooltip(move |_window, cx| {
                Tooltip::with_meta(
                    label,
                    Some(&OpenPreview),
                    split_hint(&ui::text_for_keystroke(&gpui::Modifiers::alt(), "click", cx)),
                    cx,
                )
            })
            .on_click(move |_, window, cx| {
                let to_the_side = window.modifiers().alt;
                workspace
                    .update(cx, |workspace, cx| {
                        if let Some(pane) = workspace.pane_for(item.as_ref()) {
                            open_preview(workspace, item.as_ref(), pane, to_the_side, window, cx);
                        }
                    })
                    .ok();
            })
            .into_any_element(),
    )
}

fn split_hint(alt_click: &str) -> String {
    format!("{alt_click} to open in a split")
}

#[cfg(test)]
mod tests {
    use super::PreviewMode;
    use super::split_hint;

    #[test]
    fn test_toggled_mode() {
        assert_eq!(PreviewMode::Source.toggled(), PreviewMode::Preview);
        assert_eq!(PreviewMode::SideBySide.toggled(), PreviewMode::Preview);
        assert_eq!(PreviewMode::Preview.toggled(), PreviewMode::Source);
    }

    #[test]
    fn test_split_hint() {
        assert_eq!(split_hint("⌥-click"), "⌥-click to open in a split");
    }
}
