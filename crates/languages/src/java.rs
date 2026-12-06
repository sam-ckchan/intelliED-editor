use std::num::NonZeroU32;

use language::language_settings::DocumentSymbols;
use language::language_settings::FormatOnSave;
use language::language_settings::Formatter;
use language::language_settings::FormatterList;
use language::language_settings::LanguageSettings;
use language::language_settings::RewrapBehavior;
use language::language_settings::SoftWrap;
use language::language_settings::WordsCompletionMode;
use rustc_hash::FxHashMap;

use crate::LanguageDef;

/// Settings for Java. There is no Java language server (see `research/java-support.html`), so
/// nothing formats on save, and saving leaves whitespace alone rather than reformatting lines in
/// files shared with IntelliJ users.
pub(crate) fn settings() -> LanguageSettings {
    LanguageSettings {
        tab_size: NonZeroU32::new(4).unwrap(),
        hard_tabs: false,
        soft_wrap: SoftWrap::None,
        preferred_line_length: 120,
        wrap_guides: vec![120],
        format_on_save: FormatOnSave::Off,
        formatter: FormatterList::Single(Formatter::Auto),
        code_actions_on_format: FxHashMap::default(),
        remove_trailing_whitespace_on_save: false,
        ensure_final_newline_on_save: false,
        // No language server: the outline comes from tree-sitter (`outline.scm`).
        document_symbols: DocumentSymbols::Off,
        allow_rewrap: RewrapBehavior::InComments,
        use_on_type_format: true,
        auto_indent_on_paste: true,
        word_completions: WordsCompletionMode::Fallback,
    }
}

pub(crate) fn languages() -> Vec<LanguageDef> {
    vec![LanguageDef { grammar: Some(tree_sitter_java::LANGUAGE.into()), ..LanguageDef::new("java", settings()) }]
}
