use std::ops::Range;
use std::sync::Arc;

use anyhow::Result;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use gpui::TaskExt as _;
use gpui::WeakEntity;
use gpui::Window;
use language::Buffer;
use language::LanguageServerId;
use project::CodeAction;
use project::LspAction;
use project::Project;
use project::ProjectTransaction;
use project::java_extract::ExtractTo;
use project::java_extract::JavaExtract;
use project::java_imports::FoundClass;
use project::java_inline::JavaInline;
use serde::Deserialize;
use serde::Serialize;
use util::ResultExt as _;

use crate::Editor;
use crate::actions::ExtractConstant;
use crate::actions::ExtractVariable;
use crate::actions::ImportClass;
use crate::actions::InlineVariable;
use crate::actions::RemoveUnusedImports;
use crate::actions::ToggleCodeActions;
use crate::code_actions::CodeActionProvider;
use crate::references::show_message;

/// What Show Code Actions offers for Java, which needs no language server.
pub(crate) struct JavaActions {
    pub(crate) editor: WeakEntity<Editor>,
    pub(crate) project: Entity<Project>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum JavaAction {
    Import { path: String },
    Inline { only_here: bool },
    Extract(ExtractTo),
    RemoveUnusedImports,
}

/// More would push the other actions out of the list.
const MOST_CLASSES: usize = 12;

fn import_titles(classes: Vec<FoundClass>) -> Vec<(String, JavaAction)> {
    let classes = classes.into_iter().take(MOST_CLASSES);
    classes.map(|class| (format!("Import '{}'", class.path), JavaAction::Import { path: class.path })).collect()
}

fn inline_titles(inline: &JavaInline) -> Vec<(String, JavaAction)> {
    let JavaInline { name, kind, has_other_uses } = inline;
    if *has_other_uses {
        vec![
            (format!("Inline {kind} '{name}' and Remove the Declaration"), JavaAction::Inline { only_here: false }),
            (format!("Inline Only This '{name}'"), JavaAction::Inline { only_here: true }),
        ]
    } else {
        vec![(inline_label(inline), JavaAction::Inline { only_here: false })]
    }
}

fn inline_label(inline: &JavaInline) -> String {
    format!("Inline {} '{}'", inline.kind, inline.name)
}

fn extract_titles(found: JavaExtract) -> Vec<(String, JavaAction)> {
    let title = |title: &str, constant, all| (title.to_string(), JavaAction::Extract(ExtractTo { constant, all }));
    let mut titles = Vec::new();
    if found.is_in_method {
        titles.push(title("Extract Variable", false, false));
        if found.is_again_in_block {
            titles.push(title("Extract Variable for All Equal Expressions", false, true));
        }
    }
    if found.may_be_constant {
        titles.push(title("Extract Constant", true, false));
        if found.is_again_in_class {
            titles.push(title("Extract Constant for All Equal Expressions", true, true));
        }
    }
    titles
}

fn imports_label(count: usize) -> String {
    if count == 1 { "1 unused import".into() } else { format!("{count} unused imports") }
}

impl CodeActionProvider for JavaActions {
    fn id(&self) -> Arc<str> {
        "java".into()
    }

    fn code_actions(
        &self,
        buffer: &Entity<Buffer>,
        range: Range<text::Anchor>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        let project = self.project.read(cx);
        let classes = project.java_classes_to_import(buffer, range.start, cx);
        let inline = project.java_inline_at(buffer, range.start, cx);
        let extract = project.java_extract_at(buffer, &range, cx);
        let unused = project.unused_java_imports(buffer, cx);
        cx.background_spawn(async move {
            let mut titles = import_titles(classes.await.log_err().unwrap_or_default());
            titles.extend(inline.await.iter().flat_map(inline_titles));
            titles.extend(extract_titles(extract.await));
            let unused = unused.await;
            if unused > 0 {
                titles.push((format!("Remove {}", imports_label(unused)), JavaAction::RemoveUnusedImports));
            }
            let actions = titles.into_iter().map(|(title, action)| {
                Ok(CodeAction {
                    server_id: LanguageServerId(usize::MAX),
                    range: range.clone(),
                    lsp_action: LspAction::Action(Box::new(lsp::CodeAction {
                        title,
                        data: Some(serde_json::to_value(action)?),
                        ..lsp::CodeAction::default()
                    })),
                    resolved: true,
                })
            });
            actions.collect()
        })
    }

    fn apply_code_action(
        &self,
        buffer: Entity<Buffer>,
        action: CodeAction,
        _push_to_history: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<ProjectTransaction>> {
        // Called while the editor is being updated; touch it once that ends.
        let editor = self.editor.clone();
        window.spawn(cx, async move |cx| {
            let LspAction::Action(chosen) = action.lsp_action else { return Ok(ProjectTransaction::default()) };
            let chosen = serde_json::from_value(chosen.data.unwrap_or_default())?;
            let position = action.range.start;
            editor.update_in(cx, |editor, window, cx| match chosen {
                JavaAction::Extract(to) => editor.extract_java(buffer, action.range, to, window, cx),
                JavaAction::Import { path } => editor.import_java_class(buffer, path, cx),
                JavaAction::Inline { only_here } => editor.inline_java(buffer, position, only_here, cx),
                JavaAction::RemoveUnusedImports => editor.remove_unused_java_imports(buffer, cx),
            })?;
            Ok(ProjectTransaction::default())
        })
    }
}

/// The entries of the right-click menu, each only where it applies.
#[derive(Default)]
pub(crate) struct JavaMenu {
    pub(crate) import: Option<String>,
    pub(crate) inline: Option<String>,
    pub(crate) extract: JavaExtract,
    pub(crate) has_unused_imports: bool,
}

impl Editor {
    pub(crate) fn java_menu(&self, cx: &App) -> JavaMenu {
        let head = self.selections.newest_anchor().head();
        let (Some((buffer, position)), Some(project)) =
            (self.buffer.read(cx).text_anchor_for_position(head, cx), &self.project)
        else {
            return JavaMenu::default();
        };
        if self.read_only(cx) {
            return JavaMenu::default();
        }
        let project = project.read(cx);
        JavaMenu {
            import: project.unknown_java_class(&buffer, position, cx).map(|name| format!("Import Class '{name}'")),
            inline: project.java_inline_now(&buffer, position, cx).as_ref().map(inline_label),
            extract: self
                .java_selection(cx)
                .map(|(buffer, range)| project.java_extract_now(&buffer, &range, cx))
                .unwrap_or_default(),
            has_unused_imports: project.is_at_unused_java_imports(&buffer, position, cx),
        }
    }

    /// Imports the class if only one has the name. The list of several is that of Show Code Actions.
    pub fn import_class(&mut self, _: &ImportClass, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.selections.newest_anchor().head();
        let Some((buffer, position)) = self.buffer.read(cx).text_anchor_for_position(head, cx) else { return };
        let Some(project) = self.project.clone().filter(|_| !self.read_only(cx)) else { return };
        let classes = project.read(cx).java_classes_to_import(&buffer, position, cx);
        cx.spawn_in(window, async move |editor, cx| {
            let mut classes = classes.await?;
            editor.update_in(cx, |editor, window, cx| match classes.pop() {
                None => editor.say("No other class with this name was found".into(), cx),
                Some(class) if classes.is_empty() => editor.import_java_class(buffer, class.path, cx),
                Some(_) => {
                    let action = ToggleCodeActions { deployed_from: None, quick_launch: false };
                    editor.toggle_code_actions(&action, window, cx);
                }
            })
        })
        .detach_and_log_err(cx);
    }

    fn import_java_class(&self, buffer: Entity<Buffer>, path: String, cx: &mut Context<Self>) {
        let Some(project) = self.project.clone().filter(|_| !self.read_only(cx)) else { return };
        let imported = project.update(cx, |project, cx| project.import_java_class(buffer, path, cx));
        cx.spawn(async move |editor, cx| {
            if let Err(error) = imported.await {
                editor.update(cx, |editor, cx| editor.say(format!("Not imported: {error}"), cx)).ok();
            }
        })
        .detach();
    }

    pub fn remove_unused_imports(&mut self, _: &RemoveUnusedImports, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(buffer) = self.buffer.read(cx).as_singleton() {
            self.remove_unused_java_imports(buffer, cx);
        }
    }

    pub(crate) fn remove_unused_java_imports(&self, buffer: Entity<Buffer>, cx: &mut Context<Self>) {
        let Some(project) = self.project.clone().filter(|_| !self.read_only(cx)) else { return };
        let removed = project.update(cx, |project, cx| project.remove_unused_java_imports(buffer, cx));
        cx.spawn(async move |editor, cx| {
            let message = match removed.await {
                Ok(0) => "No unused imports".to_string(),
                Ok(count) => format!("Removed {}", imports_label(count)),
                Err(error) => format!("Imports not changed: {error}"),
            };
            editor.update(cx, |editor, cx| editor.say(message, cx)).ok();
        })
        .detach();
    }

    pub(crate) fn say(&self, message: String, cx: &mut App) {
        if let Some(workspace) = self.workspace() {
            show_message(message, &workspace.downgrade(), cx);
        }
    }

    fn java_selection(&self, cx: &App) -> Option<(Entity<Buffer>, Range<text::Anchor>)> {
        let selection = self.selections.newest_anchor();
        let buffer = self.buffer.read(cx);
        let (start_buffer, start) = buffer.text_anchor_for_position(selection.start, cx)?;
        let (end_buffer, end) = buffer.text_anchor_for_position(selection.end, cx)?;
        (start_buffer == end_buffer).then_some((start_buffer, start..end))
    }

    pub fn extract_variable(&mut self, _: &ExtractVariable, window: &mut Window, cx: &mut Context<Self>) {
        self.extract_selection(false, window, cx);
    }

    pub fn extract_constant(&mut self, _: &ExtractConstant, window: &mut Window, cx: &mut Context<Self>) {
        self.extract_selection(true, window, cx);
    }

    fn extract_selection(&self, constant: bool, window: &Window, cx: &mut Context<Self>) {
        if let Some((buffer, range)) = self.java_selection(cx) {
            self.extract_java(buffer, range, ExtractTo { constant, all: false }, window, cx);
        }
    }

    fn extract_java(
        &self,
        buffer: Entity<Buffer>,
        range: Range<text::Anchor>,
        to: ExtractTo,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.project.clone().filter(|_| !self.read_only(cx)) else { return };
        let before = self.selections.disjoint_anchors_arc();
        let extracted = project.update(cx, |project, cx| project.extract_java(buffer.clone(), range, to, cx));
        cx.spawn_in(window, async move |editor, cx| {
            let extracted = extracted.await;
            editor.update_in(cx, |editor, window, cx| match extracted {
                Ok((step, places)) => editor.start_naming(buffer, step, places, before, window, cx),
                Err(error) => editor.say(format!("Not extracted: {error}"), cx),
            })
        })
        .detach_and_log_err(cx);
    }

    pub fn inline_variable(&mut self, _: &InlineVariable, _window: &mut Window, cx: &mut Context<Self>) {
        let head = self.selections.newest_anchor().head();
        if let Some((buffer, position)) = self.buffer.read(cx).text_anchor_for_position(head, cx) {
            self.inline_java(buffer, position, false, cx);
        }
    }

    fn inline_java(&self, buffer: Entity<Buffer>, position: text::Anchor, only_here: bool, cx: &mut Context<Self>) {
        let Some(project) = self.project.clone().filter(|_| !self.read_only(cx)) else { return };
        if !Project::is_java(&buffer, cx) {
            return self.say("Inline is only there for Java".into(), cx);
        }
        let inlined = project.update(cx, |project, cx| project.inline_java(buffer, position, only_here, cx));
        cx.spawn(async move |editor, cx| {
            if let Err(error) = inlined.await {
                editor.update(cx, |editor, cx| editor.say(format!("Not inlined: {error}"), cx)).ok();
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_inline_titles() {
        let mut inline = JavaInline { name: "a".into(), kind: "Variable", has_other_uses: false };
        let [everywhere, here] = [false, true].map(|only_here| JavaAction::Inline { only_here });
        assert_eq!(inline_titles(&inline), [("Inline Variable 'a'".to_string(), everywhere.clone())]);
        inline.has_other_uses = true;
        let both = [("Inline Variable 'a' and Remove the Declaration", everywhere), ("Inline Only This 'a'", here)];
        assert_eq!(inline_titles(&inline), both.map(|(title, action)| (title.to_string(), action)));
    }

    #[test]
    fn test_extract_titles() {
        let titles = |found| extract_titles(found).into_iter().map(|(title, _)| title).collect::<Vec<_>>();
        let mut found = JavaExtract { is_in_method: true, may_be_constant: true, ..JavaExtract::default() };
        assert_eq!(titles(JavaExtract::default()), [""; 0]);
        assert_eq!(titles(found), ["Extract Variable", "Extract Constant"]);
        (found.is_again_in_block, found.is_again_in_class) = (true, true);
        assert_eq!(titles(found).len(), 4);
        assert_eq!(extract_titles(found)[3].1, JavaAction::Extract(ExtractTo { constant: true, all: true }));
    }

    #[test]
    fn test_import_titles() {
        let titles = import_titles(vec![FoundClass { path: "a.B".into() }; 20]);
        assert_eq!(titles.len(), MOST_CLASSES);
        assert_eq!(titles[0], ("Import 'a.B'".to_string(), JavaAction::Import { path: "a.B".into() }));
        assert_eq!([imports_label(1), imports_label(2)], ["1 unused import", "2 unused imports"]);
    }

    #[test]
    fn test_an_action_survives_the_way_through_the_list() -> Result<()> {
        for action in [
            JavaAction::Import { path: "a.B".into() },
            JavaAction::RemoveUnusedImports,
            JavaAction::Extract(ExtractTo { constant: true, all: false }),
        ] {
            assert_eq!(serde_json::from_value::<JavaAction>(serde_json::to_value(&action)?)?, action);
        }
        Ok(())
    }
}
