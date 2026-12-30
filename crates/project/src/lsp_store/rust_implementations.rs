//! What implements the traits of a Rust file and their methods, as rust-analyzer counts it, and
//! which methods implement one of a trait, as the file itself says.

use std::ops::Range;

use anyhow::Result;
use anyhow::bail;
use futures::StreamExt as _;
use gpui::App;
use gpui::AppContext as _;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use language::BufferSnapshot;
use lsp::LSP_REQUEST_TIMEOUT;
use lsp::LanguageServer;
use lsp::request::GotoImplementation;
use text::Anchor;
use text::ToPointUtf16 as _;
use tree_sitter::Node;

use super::usage_counts::REQUESTS_AT_ONCE;
use crate::Project;
use crate::References;
use crate::java_implementations::Direction;
use crate::java_implementations::Relation;
use crate::lsp_command::make_lsp_text_document_position;

#[derive(Debug, PartialEq, Eq)]
enum Declared {
    Trait,
    TraitMethod {
        has_body: bool,
    },
    /// In an `impl` of the trait with this name.
    ImplMethod(String),
}

/// The traits and the methods that belong to traits, with where their names are.
fn declared(root: Node, text: &dyn Fn(Range<usize>) -> String) -> Vec<(Range<usize>, Declared)> {
    let mut found = Vec::new();
    let mut open = vec![root];
    while let Some(parent) = open.pop() {
        for item in parent.named_children(&mut parent.walk()) {
            let (name, body) = (item.child_by_field_name("name"), item.child_by_field_name("body"));
            let functions = |of: &dyn Fn(Node) -> Declared| {
                let mut functions = Vec::new();
                for item in body.iter().flat_map(|body| body.named_children(&mut body.walk()).collect::<Vec<_>>()) {
                    if matches!(item.kind(), "function_item" | "function_signature_item")
                        && let Some(name) = item.child_by_field_name("name")
                    {
                        functions.push((name.byte_range(), of(item)));
                    }
                }
                functions
            };
            match item.kind() {
                "mod_item" => open.extend(body),
                "trait_item" => {
                    found.extend(name.map(|name| (name.byte_range(), Declared::Trait)));
                    found.extend(functions(&|item| Declared::TraitMethod { has_body: item.kind() == "function_item" }));
                }
                "impl_item" => {
                    if let Some(implemented) = item.child_by_field_name("trait") {
                        let name = trait_name(&text(implemented.byte_range()));
                        found.extend(functions(&|_| Declared::ImplMethod(name.clone())));
                    }
                }
                _ => {}
            }
        }
    }
    found.sort_by_key(|(name, _)| name.start);
    found
}

/// Without its path and type arguments.
fn trait_name(written: &str) -> String {
    let path = written.split('<').next().unwrap_or_default();
    path.rsplit("::").next().unwrap_or_default().trim().to_string()
}

fn implementations_text(count: usize, has_body: bool) -> Option<String> {
    match (count, has_body) {
        (0, _) => None,
        (1, false) => Some("1 implementation".to_string()),
        (_, false) => Some(format!("{count} implementations")),
        (1, true) => Some("Overridden in 1 implementation".to_string()),
        (_, true) => Some(format!("Overridden in {count} implementations")),
    }
}

fn places(response: Option<lsp::GotoDefinitionResponse>) -> usize {
    match response {
        None => 0,
        Some(lsp::GotoDefinitionResponse::Scalar(_)) => 1,
        Some(lsp::GotoDefinitionResponse::Array(places)) => places.len(),
        Some(lsp::GotoDefinitionResponse::Link(places)) => places.len(),
    }
}

/// The icons of the whole file, as finding them takes the server no time.
pub(super) async fn relations(
    snapshot: &BufferSnapshot,
    server: Option<&LanguageServer>,
    path: &std::path::Path,
) -> Vec<(Range<Anchor>, Relation)> {
    let Some(layer) = snapshot.syntax_layers().next() else {
        return Vec::new();
    };
    let text = |range: Range<usize>| snapshot.text_for_range(range).collect::<String>();
    let found = declared(layer.node(), &text);
    let text = &text;
    let relations = futures::stream::iter(found).map(|(name, declared)| async move {
        let anchors = snapshot.anchor_after(name.start)..snapshot.anchor_before(name.end);
        let has_body = match declared {
            Declared::ImplMethod(owner) => {
                let text = format!("Implements {} in {owner}", text(name));
                return Some((anchors, Relation { direction: Direction::Up, is_implementation: true, text }));
            }
            Declared::Trait => false,
            Declared::TraitMethod { has_body } => has_body,
        };
        let position = name.start.to_point_utf16(snapshot);
        let parameters = lsp::GotoImplementationParams {
            text_document_position_params: make_lsp_text_document_position(path, position).ok()?,
            work_done_progress_params: lsp::WorkDoneProgressParams::default(),
            partial_result_params: lsp::PartialResultParams::default(),
        };
        let response = server?.request::<GotoImplementation>(parameters, LSP_REQUEST_TIMEOUT).await;
        let text = implementations_text(places(response.into_response().ok()?), has_body)?;
        Some((anchors, Relation { direction: Direction::Down, is_implementation: !has_body, text }))
    });
    relations.buffered(REQUESTS_AT_ONCE).filter_map(async |it| it).collect().await
}

impl Project {
    /// What the icon of a Rust declaration leads to.
    pub fn rust_related(
        &mut self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> Task<Result<References>> {
        let links = match direction {
            Direction::Down => self.implementations(buffer, position, cx),
            Direction::Up => self.definitions(buffer, position, cx),
        };
        cx.background_spawn(async move {
            let links = links.await?.unwrap_or_default();
            if links.is_empty() {
                bail!("The language server finds nothing here");
            }
            Ok(References {
                usages: links.into_iter().map(|link| link.target.into()).collect(),
                ..References::default()
            })
        })
    }

    /// Whether the implementations of what the file declares are shown beside it.
    pub fn shows_relations(&self, buffer: &Entity<Buffer>, cx: &App) -> bool {
        let worktree = buffer.read(cx).file().and_then(|file| self.worktree_for_id(file.worktree_id(cx), cx));
        worktree.is_some_and(|worktree| {
            Self::is_java(buffer, cx) || worktree.read(cx).is_visible() && Self::is_rust(buffer, cx)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_declared() {
        let source = "trait Shape { fn area(&self) -> u32; fn label(&self) {} }
            struct Circle;
            impl Circle { fn new() {} }
            impl<T> fmt::Shape<T> for Circle { const A: u32 = 1; fn area(&self) -> u32 { 1 } }
            mod inner { trait Deep {} }
            fn free() {}";
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_rust::LANGUAGE.into()).unwrap();
        let tree = parser.parse(source, None).unwrap();
        let found = declared(tree.root_node(), &|range| source[range].to_string());
        let found: Vec<_> = found.into_iter().map(|(name, declared)| (&source[name], declared)).collect();
        assert_eq!(
            found,
            [
                ("Shape", Declared::Trait),
                ("area", Declared::TraitMethod { has_body: false }),
                ("label", Declared::TraitMethod { has_body: true }),
                ("area", Declared::ImplMethod("Shape".to_string())),
                ("Deep", Declared::Trait),
            ]
        );
    }

    #[test]
    fn test_trait_name() {
        assert_eq!(trait_name("Render"), "Render");
        assert_eq!(trait_name("std::convert::From<a::B>"), "From");
    }

    #[test]
    fn test_implementations_text() {
        assert_eq!(implementations_text(0, false), None);
        assert_eq!(implementations_text(1, false).as_deref(), Some("1 implementation"));
        assert_eq!(implementations_text(4, false).as_deref(), Some("4 implementations"));
        assert_eq!(implementations_text(2, true).as_deref(), Some("Overridden in 2 implementations"));
    }

    #[test]
    fn test_places() {
        assert_eq!(places(None), 0);
        assert_eq!(places(Some(lsp::GotoDefinitionResponse::Array(Vec::new()))), 0);
    }
}
