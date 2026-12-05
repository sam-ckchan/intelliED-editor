use gpui::AnyView;
use gpui::App;
use gpui::Context;
use gpui::Entity;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::IntoElement;
use gpui::ParentElement;
use gpui::Render;
use gpui::Styled;
use gpui::Subscription;
use gpui::Window;
use ui::prelude::ActiveTheme;
use ui::prelude::Color;
use ui::prelude::DynamicSpacing;
use ui::prelude::InteractiveElement;
use ui::prelude::h_flex;
use ui::prelude::px;

use crate::ItemHandle;
use crate::Pane;

pub trait StatusItemView: Render {
    /// Event callback that is triggered when the active pane item changes.
    fn set_active_pane_item(
        &mut self,
        active_pane_item: Option<&dyn crate::ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
}

trait StatusItemViewHandle: Send {
    fn to_any(&self) -> AnyView;
    fn set_active_pane_item(&self, active_pane_item: Option<&dyn ItemHandle>, window: &mut Window, cx: &mut App);
}

/// The colour of a status bar button that opens a pane item: accent while
/// that item is the active one, so every such button reads the same way.
pub const fn status_item_color(active: bool) -> Color {
    if active { Color::Accent } else { Color::Default }
}

/// Height of the status bar (OpenIDEA's `--h-statusbar`); fixed, so the bar can be a cached view.
pub(crate) const STATUS_BAR_HEIGHT: gpui::Pixels = px(30.);

pub struct StatusBar {
    left_items: Vec<Box<dyn StatusItemViewHandle>>,
    right_items: Vec<Box<dyn StatusItemViewHandle>>,
    active_pane: Entity<Pane>,
    focus_handle: FocusHandle,
    _observe_active_pane: Subscription,
}

impl Focusable for StatusBar {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for StatusBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("status-bar")
            .track_focus(&self.focus_handle)
            .key_context("StatusBar")
            // The controls inside form a tab group so region navigation can
            // reach them: it lands on the first control, Tab steps through them,
            // and arrow keys move between them once focus is inside.
            .tab_group()
            .on_key_down(cx.listener(|status_bar, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "right" => {
                        status_bar.move_item_focus(true, window, cx);
                        cx.stop_propagation();
                    }
                    "left" => {
                        status_bar.move_item_focus(false, window, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .w_full()
            .justify_between()
            .gap(DynamicSpacing::Base08.rems())
            .h(STATUS_BAR_HEIGHT)
            .pl(px(12.))
            .pr(px(10.))
            .bg(cx.theme().colors().status_bar_background)
            .child(self.render_left_tools())
            .child(self.render_right_tools())
    }
}

impl StatusBar {
    fn render_left_tools(&self) -> impl IntoElement {
        h_flex().gap_1().min_w_0().overflow_x_hidden().children(self.left_items.iter().map(|item| item.to_any()))
    }

    fn render_right_tools(&self) -> impl IntoElement {
        h_flex()
            .flex_shrink_0()
            .gap_1()
            .overflow_x_hidden()
            .children(self.right_items.iter().rev().map(|item| item.to_any()))
    }
}

impl StatusBar {
    pub fn new(active_pane: &Entity<Pane>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = Self {
            left_items: Vec::default(),
            right_items: Vec::default(),
            active_pane: active_pane.clone(),
            focus_handle: cx.focus_handle(),
            _observe_active_pane: cx
                .observe_in(active_pane, window, |this, _, window, cx| this.update_active_pane_item(window, cx)),
        };
        this.update_active_pane_item(window, cx);
        this
    }

    pub fn add_left_item<T>(&mut self, item: Entity<T>, window: &mut Window, cx: &mut Context<Self>)
    where
        T: 'static + StatusItemView,
    {
        let item = self.new_item(item, window, cx);
        self.left_items.push(item);
        cx.notify();
    }

    /// Wraps `item`, giving it the active pane item.
    fn new_item<T>(&self, item: Entity<T>, window: &mut Window, cx: &mut App) -> Box<dyn StatusItemViewHandle>
    where
        T: 'static + StatusItemView,
    {
        let active_pane_item = self.active_pane.read(cx).active_item();
        item.set_active_pane_item(active_pane_item.as_deref(), window, cx);
        Box::new(item)
    }

    pub fn item_of_type<T: StatusItemView>(&self) -> Option<Entity<T>> {
        self.left_items.iter().chain(&self.right_items).find_map(|item| item.to_any().downcast().ok())
    }

    pub fn add_right_item<T>(&mut self, item: Entity<T>, window: &mut Window, cx: &mut Context<Self>)
    where
        T: 'static + StatusItemView,
    {
        let item = self.new_item(item, window, cx);
        self.right_items.push(item);
        cx.notify();
    }

    pub fn set_active_pane(&mut self, active_pane: &Entity<Pane>, window: &mut Window, cx: &mut Context<Self>) {
        self.active_pane = active_pane.clone();
        self._observe_active_pane =
            cx.observe_in(active_pane, window, |this, _, window, cx| this.update_active_pane_item(window, cx));
        self.update_active_pane_item(window, cx);
    }

    fn update_active_pane_item(&self, window: &mut Window, cx: &mut Context<Self>) {
        let active_pane_item = self.active_pane.read(cx).active_item();
        for item in self.left_items.iter().chain(&self.right_items) {
            item.set_active_pane_item(active_pane_item.as_deref(), window, cx);
        }
    }

    /// Moves focus between the interactive controls within the status bar in
    /// response to arrow keys. Navigation is clamped to the status bar so
    /// arrows move between items and stop at the ends;
    /// Tab is still used to leave the toolbar.
    fn move_item_focus(&self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let previous = window.focused(cx);
        if forward {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        let landed_in_status_bar = window.focused(cx).is_some_and(|handle| self.focus_handle.contains(&handle, window));
        if !landed_in_status_bar && let Some(previous) = previous {
            window.focus(&previous, cx);
        }
        cx.notify();
    }
}

impl<T: StatusItemView> StatusItemViewHandle for Entity<T> {
    fn to_any(&self) -> AnyView {
        self.clone().into()
    }

    fn set_active_pane_item(&self, active_pane_item: Option<&dyn ItemHandle>, window: &mut Window, cx: &mut App) {
        self.update(cx, |this, cx| this.set_active_pane_item(active_pane_item, window, cx));
    }
}

impl From<&dyn StatusItemViewHandle> for AnyView {
    fn from(val: &dyn StatusItemViewHandle) -> Self {
        val.to_any()
    }
}

#[cfg(test)]
mod tests {
    use ui::Color;

    use super::status_item_color;

    #[test]
    fn test_status_item_color() {
        assert_eq!(status_item_color(true), Color::Accent);
        assert_eq!(status_item_color(false), Color::Default);
    }
}
