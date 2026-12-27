use std::rc::Rc;

use crate::Tooltip;
use crate::prelude::*;

/// IntelliJ's Expand All and Collapse All of a tree or a list of files; `on_click` gets whether
/// to expand.
pub fn expand_collapse_buttons(on_click: impl Fn(bool, &mut Window, &mut App) + 'static) -> [IconButton; 2] {
    let on_click = Rc::new(on_click);
    [
        ("expand-all", IconName::ChevronUpDown, "Expand All", true),
        ("collapse-all", IconName::ChevronDownUp, "Collapse All", false),
    ]
    .map(|(id, icon, tooltip, expand)| {
        let on_click = on_click.clone();
        IconButton::new(id, icon)
            .icon_size(IconSize::Small)
            .tooltip(Tooltip::text(tooltip))
            .on_click(move |_, window, cx| on_click(expand, window, cx))
    })
}
