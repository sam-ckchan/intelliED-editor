use gpui::App;
use gpui::ClipboardItem;
use gpui::SharedString;
use gpui::WeakEntity;
use ui::ContextMenu;
use util::ResultExt as _;
use workspace::Toast;
use workspace::Workspace;
use workspace::notifications::NotificationId;

pub const COPY_BRANCH_NAME: &str = "Copy Branch Name";

/// Copies the name of a branch or tag, and shows which.
pub fn copy_name(name: &SharedString, workspace: &WeakEntity<Workspace>, cx: &mut App) {
    struct CopiedName;
    cx.write_to_clipboard(ClipboardItem::new_string(name.to_string()));
    let toast = Toast::new(NotificationId::unique::<CopiedName>(), format!("Copied {name}")).autohide();
    let workspace = workspace.clone();
    cx.defer(move |cx| {
        workspace.update(cx, |workspace, cx| workspace.show_toast(toast, cx)).log_err();
    });
}

/// The entry that every right-click menu of a branch has.
pub fn copy_branch_name_entry(menu: ContextMenu, name: SharedString, workspace: WeakEntity<Workspace>) -> ContextMenu {
    menu.entry(COPY_BRANCH_NAME, None, move |_, cx| copy_name(&name, &workspace, cx))
}
