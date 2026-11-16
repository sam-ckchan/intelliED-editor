use gpui::App;
use gpui::actions;
use workspace::Workspace;
use workspace::preview;

mod markdown_preview_style;
pub mod markdown_preview_view;
mod mermaid_diagrams;
mod preview_provider;

actions!(
    markdown,
    [
        /// Scrolls up by one page in the markdown preview.
        ScrollPageUp,
        /// Scrolls down by one page in the markdown preview.
        ScrollPageDown,
        /// Scrolls up by approximately one visual line.
        ScrollUp,
        /// Scrolls down by approximately one visual line.
        ScrollDown,
        /// Scrolls up by one markdown element in the markdown preview
        ScrollUpByItem,
        /// Scrolls down by one markdown element in the markdown preview
        ScrollDownByItem,
        /// Scrolls to the top of the markdown preview.
        ScrollToTop,
        /// Scrolls to the bottom of the markdown preview.
        ScrollToBottom,
        /// Opens a following markdown preview that syncs with the editor.
        OpenFollowingPreview,
        /// Closes the markdown preview and returns focus to the source editor.
        CloseAndReturnToEditor
    ]
);

pub fn init(cx: &mut App) {
    preview::register_preview_provider(preview_provider::PROVIDER, cx);

    cx.observe_new(|workspace: &mut Workspace, _, _| markdown_preview_view::MarkdownPreviewView::register(workspace))
        .detach();
}
