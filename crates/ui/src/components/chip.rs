use gpui::AnyView;
use gpui::Hsla;
use gpui::IntoElement;
use gpui::ParentElement;
use gpui::Styled;

use crate::prelude::ActiveTheme;
use crate::prelude::App;
use crate::prelude::Color;
use crate::prelude::FluentBuilder;
use crate::prelude::Icon;
use crate::prelude::IconName;
use crate::prelude::IconSize;
use crate::prelude::InteractiveElement;
use crate::prelude::Label;
use crate::prelude::LabelCommon;
use crate::prelude::LabelSize;
use crate::prelude::Pixels;
use crate::prelude::RenderOnce;
use crate::prelude::SharedString;
use crate::prelude::StatefulInteractiveElement;
use crate::prelude::Window;
use crate::prelude::h_flex;

/// Chips provide a container for an informative label.
#[derive(IntoElement)]
pub struct Chip {
    label: SharedString,
    label_color: Color,
    label_size: LabelSize,
    icons: Vec<(IconName, Color)>,
    bg_color: Option<Hsla>,
    border_color: Option<Hsla>,
    height: Option<Pixels>,
    truncate: bool,
    #[allow(clippy::type_complexity)]
    tooltip: Option<Box<dyn Fn(&mut Window, &mut App) -> AnyView + 'static>>,
}

impl Chip {
    /// Creates a new `Chip` component with the specified label.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            label_color: Color::Default,
            label_size: LabelSize::XSmall,
            icons: Vec::new(),
            bg_color: None,
            border_color: None,
            height: None,
            truncate: false,
            tooltip: None,
        }
    }

    /// Sets the color of the label.
    pub const fn label_color(mut self, color: Color) -> Self {
        self.label_color = color;
        self
    }

    /// Sets the size of the label.
    pub const fn label_size(mut self, size: LabelSize) -> Self {
        self.label_size = size;
        self
    }

    /// Adds an icon before the label, after those already added.
    pub fn icon(mut self, icon: IconName, color: Color) -> Self {
        self.icons.push((icon, color));
        self
    }

    /// Sets a custom background color for the callout content.
    pub const fn bg_color(mut self, color: Hsla) -> Self {
        self.bg_color = Some(color);
        self
    }

    /// Sets a custom border color for the chip.
    pub const fn border_color(mut self, color: Hsla) -> Self {
        self.border_color = Some(color);
        self
    }

    /// Sets a custom height for the chip.
    pub const fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// Allows the chip to shrink and truncate its label when space is limited.
    pub const fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(Box::new(tooltip));
        self
    }
}

impl RenderOnce for Chip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let bg_color = self.bg_color.unwrap_or(cx.theme().colors().element_background);

        let border_color = self.border_color.unwrap_or(cx.theme().colors().border);

        h_flex()
            .when_some(self.height, |this, h| this.h(h))
            .when(self.truncate, |this| this.min_w_0())
            .when(!self.truncate, |this| this.flex_none())
            .gap_0p5()
            .px_1()
            .border_1()
            .rounded_sm()
            .border_color(border_color)
            .bg(bg_color)
            .overflow_hidden()
            .children(self.icons.into_iter().map(|(icon, color)| Icon::new(icon).size(IconSize::XSmall).color(color)))
            .child(
                Label::new(self.label.clone()).size(self.label_size).color(self.label_color).buffer_font().truncate(),
            )
            .id(self.label.clone())
            .when_some(self.tooltip, |this, tooltip| this.tooltip(tooltip))
    }
}
