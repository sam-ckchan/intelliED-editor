use std::borrow::Cow;
use std::str;
use std::sync::Arc;

use futures::FutureExt as _;
use gpui::App;
use language::language_settings::AllLanguageSettings;
use language::language_settings::LanguageSettings;
#[allow(clippy::wildcard_imports)]
pub use language::*;
use language_core::QueryFile;
use language_core::QueryFileContents;
use project::Fs;
use project::library::LibraryProviders;
use python::PyprojectTomlManifestProvider;
use rust::CargoLibraryProvider;
use rust::CargoManifestProvider;
use rust_embed::RustEmbed;
use settings::SemanticTokenRules;

mod bash;
mod biome;
mod css;
mod diff;
mod env;
mod git_commit;
mod go;
mod html;
mod java;
mod json;
mod markdown;
mod npx;
mod package_json;
mod plain_text;
mod python;
mod rust;
mod terraform;
mod tombi;
mod tsgo;
mod typescript;
mod yaml;

pub(crate) use package_json::PackageJson;
pub(crate) use package_json::PackageJsonData;

pub fn init(languages: Arc<LanguageRegistry>, fs: Arc<dyn Fs>, cx: &mut App) {
    let biome: Arc<dyn LspAdapter> = Arc::new(biome::BiomeLspAdapter::new(fs.clone()));
    let definitions = [
        bash::languages(),
        css::languages(biome.clone()),
        diff::languages(),
        env::languages(),
        git_commit::languages(),
        go::languages(),
        html::languages(),
        java::languages(),
        json::languages(languages.clone(), biome.clone()),
        markdown::languages(),
        python::languages(),
        rust::languages(),
        terraform::languages(),
        tombi::languages(),
        typescript::languages(fs, biome),
        yaml::languages(),
    ];
    for definition in definitions.into_iter().flatten() {
        register(&languages, definition, cx);
    }
    AllLanguageSettings::register(PLAIN_TEXT.name(), plain_text::settings(), &[], None, cx);

    let manifest_providers: [Arc<dyn ManifestProvider>; 2] =
        [Arc::from(CargoManifestProvider), Arc::from(PyprojectTomlManifestProvider)];
    for provider in manifest_providers {
        project::ManifestProvidersStore::global(cx).register(provider);
    }
    LibraryProviders::register(Arc::new(CargoLibraryProvider), cx);
    LibraryProviders::register(Arc::new(project::java_navigation::JavaSourcesLibraryProvider), cx);
}

/// Everything that defines a language; each language module builds its own.
pub(crate) struct LanguageDef {
    /// Directory under `src/` holding the language's `config.toml` and queries.
    dir: &'static str,
    grammar: Option<tree_sitter::Language>,
    /// Language servers in start order; the first is the primary server.
    adapters: Vec<Arc<dyn LspAdapter>>,
    context: Option<Arc<dyn ContextProvider>>,
    manifest_name: Option<ManifestName>,
    semantic_token_rules: Option<SemanticTokenRules>,
    settings: LanguageSettings,
    /// File globs that select the language before path suffixes do.
    file_types: &'static [&'static str],
}

impl LanguageDef {
    /// A language with no grammar, servers or tasks.
    pub(crate) const fn new(dir: &'static str, settings: LanguageSettings) -> Self {
        Self {
            dir,
            grammar: None,
            adapters: Vec::new(),
            context: None,
            manifest_name: None,
            semantic_token_rules: None,
            settings,
            file_types: &[],
        }
    }
}

fn register(languages: &LanguageRegistry, definition: LanguageDef, cx: &mut App) {
    let LanguageDef { dir, grammar, adapters, context, manifest_name, semantic_token_rules, settings, file_types } =
        definition;
    let config = load_config(dir);
    AllLanguageSettings::register(config.name.clone(), settings, file_types, semantic_token_rules, cx);
    for adapter in adapters {
        languages.register_lsp_adapter(config.name.clone(), adapter);
    }
    languages.register_language(
        config.name.clone(),
        config.matcher.clone(),
        config.hidden,
        manifest_name.clone(),
        Arc::new(move || {
            let loaded = LoadedLanguage {
                config: config.clone(),
                grammar: grammar.clone(),
                queries: load_queries(dir),
                context_provider: context.clone(),
                manifest_name: manifest_name.clone(),
            };
            async move { Ok(loaded) }.boxed()
        }),
    );
}

/// Each language's `config.toml` and tree-sitter queries, by directory.
#[derive(RustEmbed)]
#[folder = "src/"]
#[exclude = "*.rs"]
struct LanguageDir;

fn load_config(dir: &str) -> LanguageConfig {
    let file = LanguageDir::get(&format!("{dir}/config.toml")).unwrap_or_else(|| panic!("missing {dir}/config.toml"));
    LanguageConfig::from_toml(str::from_utf8(&file.data).unwrap())
        .unwrap_or_else(|error| panic!("invalid {dir}/config.toml: {error:#}"))
}

fn load_queries(dir: &str) -> LanguageQueries {
    LanguageQueries::from_files(LanguageDir::iter().filter_map(|path| {
        let query_file = path.strip_prefix(dir)?.strip_prefix('/')?.parse::<QueryFile>().ok()?;
        let contents = match LanguageDir::get(path.as_ref())?.data {
            Cow::Borrowed(bytes) => Cow::Borrowed(str::from_utf8(bytes).ok()?),
            Cow::Owned(bytes) => Cow::Owned(String::from_utf8(bytes).ok()?),
        };
        Some(QueryFileContents::new(query_file, contents))
    }))
}

/// Panics unless the queries in `dir` compile against `grammar`.
#[cfg(test)]
fn assert_queries_compile(dir: &str, grammar: tree_sitter::Language) {
    if let Err(error) = Language::new(load_config(dir), Some(grammar)).with_queries(load_queries(dir)) {
        panic!("{dir}: {error:#}");
    }
}

#[cfg(test)]
mod tests {
    use language::language_settings::Formatter;
    use language::language_settings::FormatterList;
    use language::language_settings::RewrapBehavior;
    use language::language_settings::SoftWrap;
    use language::language_settings::WordsCompletionMode;
    use rustc_hash::FxHashSet;

    use super::*;

    #[test]
    fn test_every_language_dir_has_a_loadable_config() {
        let dirs: FxHashSet<_> =
            LanguageDir::iter().filter_map(|path| Some(path.split_once('/')?.0.to_owned())).collect();
        assert!(dirs.len() > 20);
        for dir in dirs {
            let has_queries = load_queries(&dir).highlights.is_some();
            assert!(!load_config(&dir).name.as_ref().is_empty());
            // Only the grammar-less languages ship no queries.
            let grammarless =
                ["diff", "gitcommit", "gomod", "gowork", "terraform", "terraform-vars", "toml"].contains(&&*dir);
            assert_eq!(has_queries, !grammarless, "{dir}");
        }
    }

    /// The highlight captures applied to each source snippet, in query match order.
    fn typescript_captures(dir: &str, source: &str) -> Vec<(String, String)> {
        let (_, grammar) =
            typescript::grammars().into_iter().find(|(grammar_dir, _)| *grammar_dir == dir).expect("grammar exists");
        highlight_captures(dir, grammar, source)
    }

    fn highlight_captures(dir: &str, grammar: tree_sitter::Language, source: &str) -> Vec<(String, String)> {
        use tree_sitter::StreamingIterator as _;

        let highlights = load_queries(dir).highlights.expect("highlights query");
        let query = tree_sitter::Query::new(&grammar, &highlights).expect("highlights query compiles");
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&grammar).expect("grammar loads");
        let tree = parser.parse(source, None).expect("source parses");
        let mut cursor = tree_sitter::QueryCursor::new();
        let mut captures = cursor.captures(&query, tree.root_node(), source.as_bytes());
        let mut result = Vec::new();
        while let Some((query_match, capture_ix)) = captures.next() {
            let capture = query_match.captures()[*capture_ix];
            result.push((
                source[capture.node.byte_range()].to_owned(),
                query.capture_names()[capture.index as usize].to_owned(),
            ));
        }
        result
    }

    /// What is left of the imports of `source` once they are folded, a line per block.
    fn folded_imports(grammar: tree_sitter::Language, source: &str) -> Vec<String> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&grammar).expect("grammar loads");
        let tree = parser.parse(source, None).expect("source parses");
        language::import_blocks(tree.root_node())
            .into_iter()
            .map(|block| {
                let line_start = source[..block.start].rfind('\n').map_or(0, |newline| newline + 1);
                let line_end = source[block.end..].find('\n').map_or(source.len(), |newline| block.end + newline);
                format!("{}⋯{}", &source[line_start..block.start], &source[block.end..line_end])
            })
            .collect()
    }

    #[test]
    fn imports_fold_to_their_first_keyword() {
        let java = "package a;\n\nimport b.C;\n// kept inside\nimport static d.E.*;\n\n/** F */\nclass F {}\n";
        assert_eq!(folded_imports(tree_sitter_java::LANGUAGE.into(), java), ["import ⋯"]);
        assert_eq!(folded_imports(tree_sitter_java::LANGUAGE.into(), "import b.C;\nclass F {}\n"), [""; 0]);

        let go = "package a\n\nimport (\n\t\"fmt\"\n\t\"os\"\n)\n\nfunc f() {}\n";
        assert_eq!(folded_imports(tree_sitter_go::LANGUAGE.into(), go), ["import ⋯"]);

        let python = "\"\"\"Doc.\"\"\"\nfrom __future__ import x\nimport os\n\nfrom a import (\n  b,\n)\n\nf()\n";
        assert_eq!(folded_imports(tree_sitter_python::LANGUAGE.into(), python), ["from ⋯"]);

        let rust = "mod a;\npub use a::B;\n#[cfg(test)]\nuse c::D;\nmod e;\nuse f::{\n    G,\n};\nfn h() {}\n";
        assert_eq!(folded_imports(tree_sitter_rust::LANGUAGE.into(), rust), ["pub use ⋯", "use ⋯"]);

        let script =
            "'use client';\nimport a from 'a';\nimport { b } from 'b';\nimport './c.css';\nexport * from 'd';\n";
        for (dir, grammar) in typescript::grammars() {
            assert_eq!(folded_imports(grammar, script), ["import ⋯"], "{dir}");
        }

        let css = "@import 'a';\n@import 'b';\n";
        assert_eq!(folded_imports(tree_sitter_css::LANGUAGE.into(), css), [""; 0]);
    }

    #[test]
    fn typescript_types_are_highlighted_by_part_not_as_whole_annotations() {
        let source = "const f = (a: Foo<string>): void => { return; };\nfunction g(this: Bar): this {}\n";
        for dir in ["typescript", "tsx"] {
            let captures = typescript_captures(dir, source);
            let has = |text: &str, name: &str| captures.iter().any(|(t, n)| t == text && n == name);
            // No capture spans a whole annotation or arrow function.
            assert!(!captures.iter().any(|(text, _)| text.contains(' ')), "{dir}: {captures:?}");
            assert!(has("Foo", "type"), "{dir}: {captures:?}");
            assert!(has("string", "type.builtin"), "{dir}: {captures:?}");
            assert!(has("this", "type.builtin"), "{dir}: {captures:?}");
            // The last capture for `void` in a type position wins over the keyword rule.
            let void = captures.iter().rfind(|(text, _)| text == "void").expect("void captured");
            assert_eq!(void.1, "type.builtin", "{dir}: {captures:?}");
        }
    }

    /// The capture that wins for `text` (the last one, as in the editor), if any.
    fn winning_capture(captures: &[(String, String)], text: &str) -> Option<String> {
        captures.iter().rfind(|(t, _)| t == text).map(|(_, name)| name.clone())
    }

    #[test]
    fn test_java_highlights_follow_darcula_roles() {
        let source = "/** Doc. */\n@Deprecated\npublic class Mail {\n    private static final int LIMIT = 1;\n    \
                      private String topic;\n    enum Kind { SYNC }\n    // note\n    \
                      boolean handle(String id) { this.topic = id; return id.isEmpty() && LIMIT > 0; }\n}\n";
        let captures = highlight_captures("java", tree_sitter_java::LANGUAGE.into(), source);
        let wins = |text| winning_capture(&captures, text);
        assert_eq!(wins("/** Doc. */").as_deref(), Some("comment.doc"));
        assert_eq!(wins("// note").as_deref(), Some("comment"));
        assert_eq!(wins("Deprecated").as_deref(), Some("attribute"));
        assert_eq!(wins("public").as_deref(), Some("keyword"));
        assert_eq!(wins("boolean").as_deref(), Some("type.builtin"));
        assert_eq!(wins("LIMIT").as_deref(), Some("constant"));
        assert_eq!(wins("topic").as_deref(), Some("property"));
        assert_eq!(wins("SYNC").as_deref(), Some("variant"));
        assert_eq!(wins("handle").as_deref(), Some("function"));
        assert_eq!(wins("this").as_deref(), Some("keyword"));
        // Calls, locals and parameters stay plain, as in Darcula.
        assert_eq!(wins("isEmpty"), None);
        assert_eq!(wins("id"), None);
    }

    #[test]
    fn test_java_outline_lists_types_members_and_signatures() {
        use tree_sitter::StreamingIterator as _;

        let source = "class Mail {\n  static final int LIMIT = 1, MAX = 2;\n  Mail(String id) {}\n  \
                      List<String> handle(List<String> ids, int retries) { return ids; }\n  enum Kind { SYNC }\n}\n\
                      interface Limits { int LOW = 1; }\n";
        let grammar: tree_sitter::Language = tree_sitter_java::LANGUAGE.into();
        let outline = load_queries("java").outline.expect("outline query");
        let query = tree_sitter::Query::new(&grammar, &outline).expect("outline query compiles");
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&grammar).expect("grammar loads");
        let tree = parser.parse(source, None).expect("source parses");
        let mut cursor = tree_sitter::QueryCursor::new();
        let mut captures = cursor.captures(&query, tree.root_node(), source.as_bytes());
        let (mut names, mut contexts) = (Vec::new(), Vec::new());
        while let Some((query_match, capture_ix)) = captures.next() {
            let capture = query_match.captures()[*capture_ix];
            let text = source[capture.node.byte_range()].to_owned();
            match query.capture_names()[capture.index as usize] {
                "name" => names.push(text),
                "context" => contexts.push(text),
                _ => {}
            }
        }
        assert_eq!(names, ["Mail", "LIMIT", "MAX", "Mail", "handle", "Kind", "SYNC", "Limits", "LOW"]);
        // A method or constructor reads as its whole parameter list, e.g. `handle(List<String> ids, int retries)`.
        assert!(contexts.contains(&"(List<String> ids, int retries)".to_owned()), "{contexts:?}");
        assert!(contexts.contains(&"class".to_owned()) && contexts.contains(&"enum".to_owned()), "{contexts:?}");
    }

    #[test]
    fn test_queries_compile_against_each_language_grammar() {
        let definitions = [
            bash::languages(),
            env::languages(),
            go::languages(),
            html::languages(),
            java::languages(),
            markdown::languages(),
            python::languages(),
            rust::languages(),
            yaml::languages(),
        ];
        for definition in definitions.into_iter().flatten() {
            if let Some(grammar) = definition.grammar {
                assert_queries_compile(definition.dir, grammar);
            }
        }
        // These modules need adapters to build their definitions.
        assert_queries_compile("css", tree_sitter_css::LANGUAGE.into());
        assert_queries_compile("json", tree_sitter_json::LANGUAGE.into());
        assert_queries_compile("jsonc", tree_sitter_json::LANGUAGE.into());
        for (dir, grammar) in typescript::grammars() {
            assert_queries_compile(dir, grammar);
        }
    }

    #[test]
    fn test_language_settings_differ_where_languages_need_it() {
        let fallback = LanguageSettings::fallback();
        assert_eq!(rust::settings(), fallback);

        assert!(go::settings().hard_tabs && go::mod_settings().hard_tabs);
        assert!(go::settings().code_actions_on_format.contains_key("source.organizeImports"));
        assert!(go::mod_settings().code_actions_on_format.is_empty());

        for settings in
            [json::settings(), typescript::settings(), yaml::settings(), markdown::settings(), terraform::settings()]
        {
            assert_eq!(settings.tab_size.get(), 2);
        }
        assert!(!yaml::settings().auto_indent_on_paste);

        let diff = diff::settings();
        assert!(!diff.remove_trailing_whitespace_on_save && !diff.ensure_final_newline_on_save);

        let markdown = markdown::settings();
        assert_eq!(markdown.soft_wrap, SoftWrap::EditorWidth);
        assert_eq!(markdown.word_completions, WordsCompletionMode::Disabled);
        assert_eq!(markdown.allow_rewrap, RewrapBehavior::Anywhere);

        for settings in [plain_text::settings(), git_commit::settings()] {
            assert_eq!(settings.soft_wrap, SoftWrap::EditorWidth);
            assert_eq!(settings.allow_rewrap, RewrapBehavior::Anywhere);
        }

        assert!(matches!(python::settings().formatter, FormatterList::Single(Formatter::LanguageServer(_))));

        // Java has no language server: its outline comes from tree-sitter, and saving changes nothing.
        let java = java::settings();
        assert!(!java.document_symbols.lsp_enabled());
        assert!(!java.remove_trailing_whitespace_on_save && !java.ensure_final_newline_on_save);
    }
}
