//! How often what a Rust file declares is used, as rust-analyzer counts it. Its answers hold every
//! place too, so only the numbers are kept.

use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use futures::StreamExt as _;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use lsp::LSP_REQUEST_TIMEOUT;
use lsp::request::CodeLensResolve;
use text::Anchor;
use text::ToOffset as _;

use crate::LspAction;
use crate::LspStore;
use crate::Project;
use crate::java_counts::DeclarationMarks;
use crate::java_counts::UsageCount;
use crate::lsp_command::GetCodeLens;
use crate::lsp_store::rust_analyzer_ext::RUST_ANALYZER_NAME;
use crate::lsp_store::rust_implementations::relations;

/// More would keep other requests to the server waiting.
pub(super) const REQUESTS_AT_ONCE: usize = 4;
const LOADING_CHECK: Duration = Duration::from_millis(500);

/// Whether the lens gives the number of references, which rust-analyzer says before it counts them.
pub fn is_reference_lens(lens: &lsp::CodeLens) -> bool {
    lens.data.as_ref().is_some_and(|data| !data["kind"]["references"].is_null())
}

/// `None` for no references: the server doesn't tell what is unused from what is called through a
/// trait, by a macro or by a test runner.
fn count_text(lens: &lsp::CodeLens) -> Option<String> {
    let places = lens.command.as_ref()?.arguments.as_ref()?.get(2)?.as_array()?;
    match places.len() {
        0 => None,
        1 => Some("1 usage".to_string()),
        usages => Some(format!("{usages} usages")),
    }
}

impl Project {
    pub fn is_rust(buffer: &Entity<Buffer>, cx: &App) -> bool {
        buffer.read(cx).language().is_some_and(|language| language.name().as_ref() == "Rust")
    }

    /// The usages of the types and functions declared in `within` and all relations, `None` for a file that isn't Rust
    /// or not in the project. Dropping the task cancels the requests.
    pub fn rust_declaration_marks(
        &self,
        buffer: &Entity<Buffer>,
        within: Range<Anchor>,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<DeclarationMarks>>> {
        let worktree = buffer.read(cx).file()?.worktree_id(cx);
        let in_project = self.worktree_for_id(worktree, cx)?.read(cx).is_visible();
        if !in_project || !Self::is_rust(buffer, cx) {
            return None;
        }
        let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
        Some(self.lsp_store.update(cx, |store, cx| store.rust_declaration_marks(buffer.clone(), path, within, cx)))
    }
}

impl LspStore {
    fn rust_declaration_marks(
        &self,
        buffer: Entity<Buffer>,
        path: PathBuf,
        within: Range<Anchor>,
        cx: &Context<Self>,
    ) -> Task<Result<DeclarationMarks>> {
        cx.spawn(async move |this, cx| {
            // The numbers would be too low while the server loads the project.
            while this.read_with(cx, |this, _| this.is_loading())? {
                cx.background_executor().timer(LOADING_CHECK).await;
            }
            let lenses =
                this.update(cx, |this, cx| this.request_filtered_lsp_locally(&buffer, GetCodeLens, None, cx))?.await;
            let snapshot = buffer.read_with(cx, |buffer, _| buffer.snapshot());
            let within = within.start.to_offset(&snapshot)..=within.end.to_offset(&snapshot);
            let (requests, asked) = this.read_with(cx, |this, _| {
                let (mut requests, mut asked) = (Vec::new(), None);
                for (server, actions) in lenses {
                    let Some(server) = this.language_server_for_id(server) else {
                        continue;
                    };
                    asked = asked.or_else(|| Some(server.clone()));
                    for action in actions {
                        if let LspAction::CodeLens(lens) = action.lsp_action
                            && is_reference_lens(&lens)
                            && within.contains(&action.range.start.to_offset(&snapshot))
                        {
                            requests.push((action.range, lens, server.clone()));
                        }
                    }
                }
                (requests, asked)
            })?;
            let counts = futures::stream::iter(requests).map(|(name, lens, server)| async move {
                let lens = server.request::<CodeLensResolve>(lens, LSP_REQUEST_TIMEOUT).await.into_response();
                UsageCount { name, text: lens.ok().as_ref().and_then(count_text) }
            });
            Ok(cx
                .background_spawn(async move {
                    let counts = counts.buffer_unordered(REQUESTS_AT_ONCE).collect().await;
                    let relations = relations(&snapshot, asked.as_deref(), &path).await;
                    DeclarationMarks { counts, relations }
                })
                .await)
        })
    }

    fn is_loading(&self) -> bool {
        self.language_server_statuses
            .values()
            .filter(|status| status.name == RUST_ANALYZER_NAME)
            .any(|status| status.pending_work.values().any(|work| !work.is_disk_based_diagnostics_progress))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn lens(value: serde_json::Value) -> lsp::CodeLens {
        let range = json!({ "start": { "line": 0, "character": 3 }, "end": { "line": 0, "character": 7 } });
        let mut lens = json!({ "range": range });
        lens.as_object_mut().unwrap().extend(value.as_object().unwrap().clone());
        serde_json::from_value(lens).unwrap()
    }

    #[test]
    fn test_is_reference_lens() {
        let kind = |kind: &str| lens(json!({ "data": { "version": 1, "kind": { kind: { "position": 1 } } } }));
        assert!(is_reference_lens(&kind("references")));
        assert!(!is_reference_lens(&kind("impls")));
        assert!(!is_reference_lens(&lens(json!({}))));
    }

    #[test]
    fn test_count_text() {
        let text = |places: &[u32]| {
            let arguments = json!(["file:///a.rs", { "line": 0, "character": 3 }, places]);
            count_text(&lens(json!({ "command": { "title": "", "command": "show", "arguments": arguments } })))
        };
        assert_eq!(text(&[7]).as_deref(), Some("1 usage"));
        assert_eq!(text(&[7, 8, 9]).as_deref(), Some("3 usages"));
        assert_eq!(text(&[]), None);
        assert_eq!(count_text(&lens(json!({}))), None);
    }
}
