use std::ops::Range;
use std::sync::Arc;

use anyhow::Result;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use gpui::WeakEntity;
use gpui::Window;
use language::Buffer;
use language::LanguageServerId;
use project::CodeAction;
use project::LspAction;
use project::Project;
use project::ProjectTransaction;
use project::java_inline::JavaInline;

use crate::Editor;
use crate::actions::InlineVariable;
use crate::code_actions::CodeActionProvider;
use crate::references::show_message;

/// Offers to replace the Java variable or constant under the cursor with its value.
pub(crate) struct JavaInlineActions {
    pub(crate) editor: WeakEntity<Editor>,
    pub(crate) project: Entity<Project>,
}

/// The titles, with whether only the use at the cursor is replaced.
fn titles(inline: &JavaInline) -> Vec<(String, bool)> {
    let JavaInline { name, kind, has_other_uses } = inline;
    if *has_other_uses {
        vec![
            (format!("Inline {kind} '{name}' and Remove the Declaration"), false),
            (format!("Inline Only This '{name}'"), true),
        ]
    } else {
        vec![(menu_label(inline), false)]
    }
}

fn menu_label(inline: &JavaInline) -> String {
    format!("Inline {} '{}'", inline.kind, inline.name)
}

impl CodeActionProvider for JavaInlineActions {
    fn id(&self) -> Arc<str> {
        "java_inline".into()
    }

    fn code_actions(
        &self,
        buffer: &Entity<Buffer>,
        range: Range<text::Anchor>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        let inline = self.project.read(cx).java_inline_at(buffer, range.start, cx);
        cx.background_spawn(async move {
            let titles = inline.await.iter().flat_map(titles).collect::<Vec<_>>();
            let actions = titles.into_iter().map(|(title, only_here)| CodeAction {
                server_id: LanguageServerId(usize::MAX),
                range: range.clone(),
                lsp_action: LspAction::Action(Box::new(lsp::CodeAction {
                    title,
                    kind: Some(lsp::CodeActionKind::REFACTOR_INLINE),
                    data: Some(only_here.into()),
                    ..lsp::CodeAction::default()
                })),
                resolved: true,
            });
            Ok(actions.collect())
        })
    }

    fn apply_code_action(
        &self,
        buffer: Entity<Buffer>,
        action: CodeAction,
        _push_to_history: bool,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<ProjectTransaction>> {
        let only_here = matches!(&action.lsp_action, LspAction::Action(action) if action.data == Some(true.into()));
        // Called while the editor is being updated; touch it once that ends.
        let editor = self.editor.clone();
        cx.spawn(async move |cx| {
            editor.update(cx, |editor, cx| editor.inline_java(buffer, action.range.start, only_here, cx))?;
            Ok(ProjectTransaction::default())
        })
    }
}

impl Editor {
    /// The entry of the right-click menu for the variable or constant at the cursor.
    pub(crate) fn inline_menu_label(&self, cx: &App) -> Option<String> {
        let (buffer, position) =
            self.buffer.read(cx).text_anchor_for_position(self.selections.newest_anchor().head(), cx)?;
        self.project.as_ref()?.read(cx).java_inline_now(&buffer, position, cx).as_ref().map(menu_label)
    }

    pub fn inline_variable(&mut self, _: &InlineVariable, _window: &mut Window, cx: &mut Context<Self>) {
        let head = self.selections.newest_anchor().head();
        if let Some((buffer, position)) = self.buffer.read(cx).text_anchor_for_position(head, cx) {
            self.inline_java(buffer, position, false, cx);
        }
    }

    fn inline_java(&self, buffer: Entity<Buffer>, position: text::Anchor, only_here: bool, cx: &mut Context<Self>) {
        let (Some(project), Some(workspace)) = (self.project.as_ref(), self.workspace()) else {
            return;
        };
        if self.read_only(cx) {
            return;
        }
        let workspace = workspace.downgrade();
        if !Project::is_java(&buffer, cx) {
            return show_message("Inline is only there for Java".into(), &workspace, cx);
        }
        let inlined = project.update(cx, |project, cx| project.inline_java(buffer, position, only_here, cx));
        cx.spawn(async move |_, cx| {
            if let Err(error) = inlined.await {
                cx.update(|cx| show_message(format!("Not inlined: {error}"), &workspace, cx));
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_titles() {
        let mut inline = JavaInline { name: "a".into(), kind: "Variable", has_other_uses: false };
        assert_eq!(titles(&inline), [("Inline Variable 'a'".to_string(), false)]);
        inline.has_other_uses = true;
        let both = [("Inline Variable 'a' and Remove the Declaration", false), ("Inline Only This 'a'", true)];
        assert_eq!(titles(&inline), both.map(|(title, only_here)| (title.to_string(), only_here)));
    }
}
