use std::any;
use std::fmt;
use std::fmt::Debug;
use std::fmt::Formatter;
use std::marker;
use std::result;
use std::slice::Iter;

use base64::engine::general_purpose::STANDARD;
use ed_actions::workspace::CopyPath;
use ed_actions::workspace::CopyRelativePath;
use project::search::SearchQuery;
use theme::built_in;
use ui::font;
use usage_counts::UsageCounts;
use util::paths::PathMatcher;

use crate::actions::AlignSelections;
use crate::mouse_context_menu::MenuPosition;
pub mod actions;
pub mod blink_manager;
pub mod code_context_menus;
mod code_lens;
pub mod display_map;
mod document_colors;
mod document_links;
mod document_symbols;
mod element;
mod fold;
mod folding_ranges;
mod git;
mod highlight_matching_bracket;
pub mod hover_links;
pub mod hover_popover;
mod indent_guides;
mod inlays;
mod inline_preview;
pub mod items;
mod jsx_tag_auto_close;
mod linked_editing_ranges;
mod lsp_ext;
mod mouse_context_menu;
pub mod movement;
mod runnables;
mod rust_analyzer_ext;
pub mod scroll;
mod selections_collection;
pub mod semantic_tokens;
mod split;
pub mod split_editor_view;

mod spell_check;

mod clipboard;
mod code_actions;
mod columnar_selection;
mod completions;
mod config;
mod cursor_motion;
mod diagnostics;
mod diff_sides;
mod input;
mod java_actions;
mod java_naming;
mod markdown_actions;
mod navigation;
mod occurrences;
mod references;
mod relations;
mod rename_review;
mod rewrap;
mod selection;
mod statements;
mod usage_counts;

use std::any::Any;
use std::any::TypeId;
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::cmp::Reverse;
use std::cmp::{self};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::collections::hash_map;
use std::iter::Peekable;
use std::iter::{self};
use std::mem;
use std::num::NonZeroU32;
use std::ops::Deref;
use std::ops::DerefMut;
use std::ops::Not;
use std::ops::Range;
use std::ops::RangeInclusive;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use ::git::Blame;
use ::git::status::FileStatus;
pub(crate) use actions::AcceptInlayHint;
pub(crate) use actions::AddSelectionAbove;
pub(crate) use actions::AddSelectionBelow;
pub(crate) use actions::AutoIndent;
pub(crate) use actions::Backspace;
pub(crate) use actions::Backtab;
pub(crate) use actions::BlamePreviousRevision;
pub(crate) use actions::BlameRevision;
pub(crate) use actions::Cancel;
pub(crate) use actions::CancelFlycheck;
pub(crate) use actions::ClearFlycheck;
pub(crate) use actions::CodeActionSource;
pub(crate) use actions::CollapseAllDiffHunks;
pub(crate) use actions::ComposeCompletion;
pub(crate) use actions::ConfirmCodeAction;
pub(crate) use actions::ConfirmCompletion;
pub(crate) use actions::ConfirmCompletionInsert;
pub(crate) use actions::ConfirmCompletionReplace;
pub(crate) use actions::ConfirmRename;
pub(crate) use actions::ContextMenuFirst;
pub(crate) use actions::ContextMenuLast;
pub(crate) use actions::ContextMenuNext;
pub(crate) use actions::ContextMenuPrevious;
pub(crate) use actions::ConvertFromBase64;
pub(crate) use actions::ConvertIndentationToSpaces;
pub(crate) use actions::ConvertIndentationToTabs;
pub(crate) use actions::ConvertToBase64;
pub(crate) use actions::ConvertToKebabCase;
pub(crate) use actions::ConvertToLowerCamelCase;
pub(crate) use actions::ConvertToLowerCase;
pub(crate) use actions::ConvertToOppositeCase;
pub(crate) use actions::ConvertToRot13;
pub(crate) use actions::ConvertToRot47;
pub(crate) use actions::ConvertToSentenceCase;
pub(crate) use actions::ConvertToSnakeCase;
pub(crate) use actions::ConvertToTitleCase;
pub(crate) use actions::ConvertToUpperCamelCase;
pub(crate) use actions::ConvertToUpperCase;
pub(crate) use actions::Copy;
pub(crate) use actions::CopyFileLocation;
pub(crate) use actions::CopyFileName;
pub(crate) use actions::CopyFileNameWithoutExtension;
pub(crate) use actions::CopyHighlightJson;
pub(crate) use actions::CopyReference;
pub(crate) use actions::Cut;
pub(crate) use actions::CutToEndOfLine;
pub(crate) use actions::Delete;
pub(crate) use actions::DeleteLine;
pub(crate) use actions::DeleteToBeginningOfLine;
pub(crate) use actions::DeleteToEndOfLine;
pub(crate) use actions::DeleteToNextSubwordEnd;
pub(crate) use actions::DeleteToNextWordEnd;
pub(crate) use actions::DeleteToPreviousSubwordStart;
pub(crate) use actions::DeleteToPreviousWordStart;
pub(crate) use actions::DiffClipboardWithSelection;
pub(crate) use actions::DiffClipboardWithSelectionData;
pub(crate) use actions::DuplicateLineDown;
pub(crate) use actions::DuplicateLineUp;
pub(crate) use actions::DuplicateSelection;
pub(crate) use actions::ExpandAllDiffHunks;
pub(crate) use actions::ExpandExcerpts;
pub(crate) use actions::ExpandExcerptsDown;
pub(crate) use actions::ExpandExcerptsUp;
pub(crate) use actions::ExpandMacroRecursively;
pub(crate) use actions::FindAllReferences;
pub(crate) use actions::FindNextMatch;
pub(crate) use actions::FindPreviousMatch;
pub(crate) use actions::FoldAtLevel;
pub(crate) use actions::FoldRecursive;
pub(crate) use actions::FoldSelectedRanges;
pub(crate) use actions::Format;
pub(crate) use actions::FormatSelections;
pub(crate) use actions::GoToDeclaration;
pub(crate) use actions::GoToDeclarationSplit;
pub(crate) use actions::GoToDefinition;
pub(crate) use actions::GoToDefinitionSplit;
pub(crate) use actions::GoToDiagnostic;
pub(crate) use actions::GoToHunk;
pub(crate) use actions::GoToImplementation;
pub(crate) use actions::GoToImplementationSplit;
pub(crate) use actions::GoToNextChange;
pub(crate) use actions::GoToNextDocumentHighlight;
pub(crate) use actions::GoToNextMethod;
pub(crate) use actions::GoToNextReference;
pub(crate) use actions::GoToNextSymbol;
pub(crate) use actions::GoToParentModule;
pub(crate) use actions::GoToPreviousChange;
pub(crate) use actions::GoToPreviousDiagnostic;
pub(crate) use actions::GoToPreviousDocumentHighlight;
pub(crate) use actions::GoToPreviousHunk;
pub(crate) use actions::GoToPreviousMethod;
pub(crate) use actions::GoToPreviousReference;
pub(crate) use actions::GoToPreviousSymbol;
pub(crate) use actions::GoToTypeDefinition;
pub(crate) use actions::GoToTypeDefinitionSplit;
pub(crate) use actions::HalfPageDown;
pub(crate) use actions::HalfPageUp;
pub(crate) use actions::HandleInput;
pub(crate) use actions::Hover;
pub(crate) use actions::Indent;
pub(crate) use actions::InsertSnippet;
pub(crate) use actions::InsertUuidV4;
pub(crate) use actions::InsertUuidV7;
pub(crate) use actions::JoinLines;
pub(crate) use actions::KillRingCut;
pub(crate) use actions::KillRingYank;
pub(crate) use actions::LineDown;
pub(crate) use actions::LineUp;
pub(crate) use actions::MoveDownByLines;
pub(crate) use actions::MoveLeft;
pub(crate) use actions::MoveLineDown;
pub(crate) use actions::MoveLineUp;
pub(crate) use actions::MovePageDown;
pub(crate) use actions::MovePageUp;
pub(crate) use actions::MoveRight;
pub(crate) use actions::MoveStatementDown;
pub(crate) use actions::MoveStatementUp;
pub(crate) use actions::MoveToBeginning;
pub(crate) use actions::MoveToBeginningOfLine;
pub(crate) use actions::MoveToEnclosingBracket;
pub(crate) use actions::MoveToEnd;
pub(crate) use actions::MoveToEndOfExcerpt;
pub(crate) use actions::MoveToEndOfLargerSyntaxNode;
pub(crate) use actions::MoveToEndOfLine;
pub(crate) use actions::MoveToEndOfParagraph;
pub(crate) use actions::MoveToEndOfPreviousExcerpt;
pub(crate) use actions::MoveToNextCommentParagraph;
pub(crate) use actions::MoveToNextSubwordEnd;
pub(crate) use actions::MoveToNextWordEnd;
pub(crate) use actions::MoveToPreviousCommentParagraph;
pub(crate) use actions::MoveToPreviousSubwordStart;
pub(crate) use actions::MoveToPreviousWordStart;
pub(crate) use actions::MoveToStartOfExcerpt;
pub(crate) use actions::MoveToStartOfLargerSyntaxNode;
pub(crate) use actions::MoveToStartOfNextExcerpt;
pub(crate) use actions::MoveToStartOfParagraph;
pub(crate) use actions::MoveUpByLines;
pub(crate) use actions::Newline;
pub(crate) use actions::NewlineAbove;
pub(crate) use actions::NewlineBelow;
pub(crate) use actions::NextScreen;
pub(crate) use actions::NextSnippetTabstop;
pub(crate) use actions::OpenContextMenu;
pub(crate) use actions::OpenDocs;
pub(crate) use actions::OpenGitBlameCommit;
pub(crate) use actions::OpenSelectedFilename;
pub(crate) use actions::OpenSelectionsInMultibuffer;
pub(crate) use actions::OpenUrl;
pub(crate) use actions::OrganizeImports;
pub(crate) use actions::Outdent;
pub(crate) use actions::PageDown;
pub(crate) use actions::PageUp;
pub(crate) use actions::Paste;
pub(crate) use actions::PreviousSnippetTabstop;
pub(crate) use actions::Redo;
pub(crate) use actions::RedoSelection;
pub(crate) use actions::ReloadFile;
pub(crate) use actions::Rename;
pub(crate) use actions::RestartLanguageServer;
pub(crate) use actions::ReverseLines;
pub(crate) use actions::Rewrap;
pub(crate) use actions::RotateSelectionsBackward;
pub(crate) use actions::RotateSelectionsForward;
pub(crate) use actions::RunFlycheck;
pub(crate) use actions::SaveLocation;
pub(crate) use actions::ScrollCursorBottom;
pub(crate) use actions::ScrollCursorCenter;
pub(crate) use actions::ScrollCursorCenterTopBottom;
pub(crate) use actions::ScrollCursorTop;
pub(crate) use actions::SelectAll;
pub(crate) use actions::SelectAllMatches;
pub(crate) use actions::SelectAroundDelimiters;
pub(crate) use actions::SelectDown;
pub(crate) use actions::SelectDownByLines;
pub(crate) use actions::SelectEnclosingSymbol;
pub(crate) use actions::SelectInsideDelimiters;
pub(crate) use actions::SelectLargerSyntaxNode;
pub(crate) use actions::SelectLeft;
pub(crate) use actions::SelectLine;
pub(crate) use actions::SelectNext;
pub(crate) use actions::SelectNextSyntaxNode;
pub(crate) use actions::SelectPageDown;
pub(crate) use actions::SelectPageUp;
pub(crate) use actions::SelectPrevious;
pub(crate) use actions::SelectPreviousSyntaxNode;
pub(crate) use actions::SelectRight;
pub(crate) use actions::SelectSmallerSyntaxNode;
pub(crate) use actions::SelectToBeginning;
pub(crate) use actions::SelectToBeginningOfLine;
pub(crate) use actions::SelectToEnd;
pub(crate) use actions::SelectToEndOfExcerpt;
pub(crate) use actions::SelectToEndOfLargerSyntaxNode;
pub(crate) use actions::SelectToEndOfLine;
pub(crate) use actions::SelectToEndOfParagraph;
pub(crate) use actions::SelectToEndOfPreviousExcerpt;
pub(crate) use actions::SelectToNextSubwordEnd;
pub(crate) use actions::SelectToNextWordEnd;
pub(crate) use actions::SelectToPreviousSubwordStart;
pub(crate) use actions::SelectToPreviousWordStart;
pub(crate) use actions::SelectToStartOfExcerpt;
pub(crate) use actions::SelectToStartOfLargerSyntaxNode;
pub(crate) use actions::SelectToStartOfNextExcerpt;
pub(crate) use actions::SelectToStartOfParagraph;
pub(crate) use actions::SelectUp;
pub(crate) use actions::SelectUpByLines;
pub(crate) use actions::ShowCharacterPalette;
pub(crate) use actions::ShowCompletions;
pub(crate) use actions::ShowWordCompletions;
pub(crate) use actions::ShuffleLines;
pub(crate) use actions::SortLinesByLength;
pub(crate) use actions::SortLinesCaseInsensitive;
pub(crate) use actions::SortLinesCaseSensitive;
pub(crate) use actions::SpawnNearestTask;
pub(crate) use actions::SplitSelectionIntoLines;
pub(crate) use actions::StopLanguageServer;
pub(crate) use actions::Tab;
pub(crate) use actions::ToggleAllDiffHunks;
pub(crate) use actions::ToggleBlockComments;
pub(crate) use actions::ToggleBlockQuote;
pub(crate) use actions::ToggleCase;
pub(crate) use actions::ToggleCodeActions;
pub(crate) use actions::ToggleComments;
pub(crate) use actions::ToggleDiagnostics;
pub(crate) use actions::ToggleFold;
pub(crate) use actions::ToggleFoldAll;
pub(crate) use actions::ToggleIndentGuides;
pub(crate) use actions::ToggleMinimap;
pub(crate) use actions::ToggleSelectedDiffHunks;
pub(crate) use actions::ToggleSoftWrap;
pub(crate) use actions::Transpose;
pub(crate) use actions::Undo;
pub(crate) use actions::UndoSelection;
pub(crate) use actions::UnfoldLines;
pub(crate) use actions::UnfoldRecursive;
pub(crate) use actions::UniqueLinesCaseInsensitive;
pub(crate) use actions::UniqueLinesCaseSensitive;
pub(crate) use actions::UnwrapSyntaxNode;
pub(crate) use actions::UuidVersion;
pub(crate) use actions::WrapSelectionsInTag;
use aho_corasick::AhoCorasick;
use aho_corasick::AhoCorasickBuilder;
use aho_corasick::BuildError;
use anyhow::Result;
use anyhow::anyhow;
use anyhow::bail;
use blink_manager::BlinkManager;
pub use code_actions::CodeActionProvider;
use code_context_menus::AvailableCodeAction;
use code_context_menus::CodeActionContents;
use code_context_menus::CodeActionsItem;
use code_context_menus::CodeActionsMenu;
use code_context_menus::CodeContextMenu;
use code_context_menus::CompletionsMenu;
use code_context_menus::ContextMenuOrigin;
pub use completions::CompletionProvider;
pub(crate) use completions::split_words;
use convert_case::Case;
use convert_case::Casing;
use cursor_motion::CursorMotionStates;
use diagnostics::ActiveDiagnostic;
pub use diagnostics::DiagnosticRenderer;
use diagnostics::GlobalDiagnosticRenderer;
use diagnostics::InlineDiagnostic;
pub use diagnostics::set_diagnostic_renderer;
pub use diff_sides::DiffSide;
pub use diff_sides::DiffSides;
use display_map::BlockContext;
use display_map::BlockId;
use display_map::BlockPlacement;
use display_map::BlockProperties;
use display_map::BlockStyle;
pub use display_map::ChunkRenderer;
pub use display_map::ChunkRendererContext;
use display_map::ChunkRendererId;
use display_map::ChunkReplacement;
use display_map::Crease;
use display_map::CustomBlockId;
use display_map::DisplayMap;
pub use display_map::DisplayPoint;
use display_map::DisplayRow;
use display_map::DisplaySnapshot;
pub use display_map::FoldPlaceholder;
pub use display_map::HighlightKey;
use display_map::HighlightStyles;
pub use display_map::NavigationOverlayKey;
use display_map::RenderBlock;
pub use display_map::SemanticTokenHighlight;
use display_map::StickyHeaderExcerpt;
use display_map::ToDisplayPoint;
use document_colors::LspColorData;
use document_links::LspDocumentLinks;
use ed_actions::editor::MoveDown;
use ed_actions::editor::MoveUp;
pub use ed_actions::editor::RevealInFileManager;
pub use element::CursorLayout;
pub use element::EditorElement;
pub use element::HighlightedRange;
pub use element::HighlightedRangeLine;
use element::LineWithInvisibles;
use element::MinimapRowCache;
pub use element::PointForPosition;
use element::PositionMap;
use futures::FutureExt;
use futures::future::Shared;
use futures::future::{self};
use fuzzy::StringMatch;
use fuzzy::StringMatchCandidate;
pub use git::DefaultDiffHunkRenderer;
pub use git::DiffHunkRenderer;
pub(crate) use git::DisplayDiffHunk;
pub use git::HiddenDiffHunkRenderer;
pub use git::HiddenUnstagedDiffHunkRenderer;
pub use git::blame::BlameRenderer;
pub use git::blame::GitBlame;
use git::blame::GlobalBlameRenderer;
pub use git::set_blame_renderer;
use gpui::Action;
use gpui::AnyElement;
use gpui::App;
use gpui::AppContext;
use gpui::AsyncWindowContext;
use gpui::Background;
use gpui::Bounds;
use gpui::ClickEvent;
use gpui::ClipboardEntry;
use gpui::ClipboardItem;
use gpui::Context;
use gpui::DispatchPhase;
use gpui::Entity;
use gpui::EntityId;
use gpui::EntityInputHandler;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::FocusOutEvent;
use gpui::Focusable;
use gpui::FontId;
use gpui::FontStyle;
use gpui::FontWeight;
use gpui::Global;
use gpui::HighlightStyle;
use gpui::Hsla;
use gpui::IsZero;
use gpui::KeyContext;
use gpui::Modifiers;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::MouseMoveEvent;
use gpui::PaintQuad;
use gpui::ParentElement;
use gpui::Pixels;
use gpui::PressureStage;
use gpui::Render;
use gpui::SharedString;
use gpui::Size;
use gpui::Styled;
use gpui::Subscription;
use gpui::Task;
use gpui::TaskExt as _;
use gpui::TextRun;
use gpui::TextStyle;
use gpui::TextStyleRefinement;
use gpui::UTF16Selection;
use gpui::UnderlineStyle;
use gpui::UniformListScrollHandle;
use gpui::WeakEntity;
use gpui::WeakFocusHandle;
use gpui::Window;
use gpui::div;
use gpui::point;
use gpui::prelude::BorrowAppContext;
use gpui::prelude::Element;
use gpui::prelude::FluentBuilder;
use gpui::prelude::InteractiveElement;
use gpui::prelude::IntoElement;
use gpui::prelude::Refineable;
use gpui::prelude::StatefulInteractiveElement;
use gpui::px;
use gpui::relative;
use gpui::size;
use gpui_util::TypeIdHashBuilder;
use hover_links::HoverLink;
use hover_links::HoveredLinkState;
use hover_links::find_file;
use hover_popover::HoverState;
use hover_popover::hide_hover;
pub use hover_popover::hover_markdown_style;
use indent_guides::ActiveIndentGuidesState;
use inlays::InlaySplice;
use inlays::inlay_hints::InlayHintRefreshReason;
pub use items::MAX_TAB_TITLE_LEN;
use itertools::Either;
use itertools::Itertools;
use language::AutoindentMode;
use language::BlockCommentConfig;
use language::BracketMatch;
use language::BracketPair;
use language::Buffer;
use language::BufferRow;
use language::BufferSnapshot;
use language::Capability;
use language::CharClassifier;
use language::CharKind;
use language::CharScopeContext;
use language::CodeLabel;
use language::CursorShape;
use language::DiagnosticEntryRef;
use language::DiffOptions;
use language::IndentKind;
use language::IndentSize;
use language::Language;
use language::LanguageAwareStyling;
use language::LanguageName;
use language::LanguageRegistry;
use language::LanguageScope;
use language::OffsetRangeExt;
use language::OutlineItem;
use language::Point;
use language::Selection;
use language::SelectionGoal;
use language::TextObject;
use language::TransactionId;
use language::TreeSitterOptions;
use language::WordsQuery;
use language::language_settings::COMPLETIONS;
use language::language_settings::INLAY_HINTS;
use language::language_settings::LanguageSettings;
use language::language_settings::LspInsertMode;
use language::language_settings::RewrapBehavior;
use language::language_settings::SoftWrapIndent;
use language::language_settings::WordsCompletionMode;
use language::language_settings::{self};
use language::point_to_lsp;
use language::text_diff_with_options;
pub use linked_editing_ranges::LinkedEdits;
use linked_editing_ranges::refresh_linked_ranges;
use lsp::CodeActionKind;
pub use lsp::CompletionContext;
use lsp::CompletionItemKind;
use lsp::CompletionTriggerKind;
use lsp::InsertTextFormat;
use lsp::InsertTextMode;
use lsp::LanguageServerId;
pub use lsp_ext::lsp_tasks;
use mouse_context_menu::MouseContextMenu;
use movement::TextLayoutDetails;
pub use multi_buffer::Anchor;
pub use multi_buffer::AnchorRangeExt;
pub use multi_buffer::BufferOffset;
pub use multi_buffer::EXCERPT_CONTEXT_LINES;
use multi_buffer::ExcerptBoundaryInfo;
pub use multi_buffer::ExcerptRange;
use multi_buffer::ExpandExcerptDirection;
pub use multi_buffer::MBTextSummary;
pub use multi_buffer::MultiBuffer;
use multi_buffer::MultiBufferDiffHunk;
pub use multi_buffer::MultiBufferOffset;
pub use multi_buffer::MultiBufferOffsetUtf16;
use multi_buffer::MultiBufferPoint;
use multi_buffer::MultiBufferRow;
pub use multi_buffer::MultiBufferSnapshot;
pub use multi_buffer::PathKey;
pub use multi_buffer::RowInfo;
pub use multi_buffer::ToOffset;
pub use multi_buffer::ToPoint;
pub use occurrences::OccurrencesToolbar;
use project::CodeAction;
use project::Completion;
use project::CompletionDisplayOptions;
use project::CompletionIntent;
use project::CompletionResponse;
use project::CompletionSource;
use project::DocumentHighlight;
use project::InvalidationStrategy;
use project::Location;
use project::LocationLink;
use project::LspAction;
use project::PrepareRenameResponse;
use project::Project;
use project::ProjectItem;
use project::ProjectPath;
use project::ProjectTransaction;
use project::References;
use project::Usage;
use project::WorktreeId;
use project::git_store::GitStoreEvent;
use project::java_counts::DeclarationMarks;
use project::java_implementations::Direction as RelationDirection;
use project::lsp_store::BufferSemanticTokens;
use project::lsp_store::CacheInlayHints;
use project::lsp_store::CompletionDocumentation;
use project::lsp_store::FormatTrigger;
use project::lsp_store::LspFormatTarget;
use project::lsp_store::OpenLspBufferHandle;
use project::project_settings::DiagnosticSeverity;
use project::project_settings::GoToDiagnosticSeverityFilter;
use project::rename::RenameId;
use project::rename::RenameReport;
use rand::seq::SliceRandom;
pub use references::ListKind;
pub use references::ReferencesPicker;
pub use references::UsagesOpener;
use regex::Regex;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
use scroll::Autoscroll;
use scroll::ScrollAnchor;
use scroll::ScrollManager;
use scroll::SharedScrollAnchor;
use selections_collection::MutableSelectionsCollection;
use selections_collection::SelectionsCollection;
use serde::Deserialize;
use serde::Serialize;
pub use settings::OpenResultsIn;
use smallvec::SmallVec;
use smallvec::smallvec;
use snippet::Snippet;
pub use split::DiffStyleControls;
pub use split::DiffViewStyle;
pub use split::GlobalDiffViewStyle;
pub use split::SplittableEditor;
pub use split::ToggleSplitDiff;
use task::TaskVariables;
pub use text::Bias;
use text::BufferId;
use text::FromAnchor;
use text::OffsetUtf16;
use text::Rope;
use text::ToOffset as _;
use theme::ActiveTheme;
use theme::CursorColors;
use theme::StatusColors;
use theme::SyntaxTheme;
use theme::Theme;
use theme::built_in::BUFFER_LINE_HEIGHT;
use theme::built_in::UNNECESSARY_CODE_FADE;
use ui::ContextMenu;
use ui::Disclosure;
use ui::IconButtonShape;
use ui::Tooltip;
use ui::font::observe_buffer_font_size_adjustment;
use ui::prelude::AbsoluteLength;
use ui::prelude::ButtonCommon;
use ui::prelude::ButtonStyle;
use ui::prelude::Clickable;
use ui::prelude::Color;
use ui::prelude::IconButton;
use ui::prelude::IconName;
use ui::prelude::IconSize;
use ui::prelude::Rems;
use ui::prelude::rems;
use ui::scrollbars::ScrollbarAutoHide;
use ui_input::ErasedEditor;
use util::RangeExt;
use util::ResultExt;
use util::TryFutureExt;
use util::post_inc;
use util::rel_path::RelPath;
use workspace::Item as WorkspaceItem;
use workspace::ItemNavHistory;
use workspace::NavigationEntry;
use workspace::OpenInTerminal;
use workspace::OpenTerminal;
use workspace::Pane;
use workspace::SplitDirection;
use workspace::Toast;
use workspace::Workspace;
use workspace::item::ItemBufferKind;
use workspace::item::ItemHandle;
use workspace::notifications::DetachAndPromptErr;
use workspace::notifications::NotificationId;
use workspace::notifications::NotifyResultExt;
use workspace::notifications::NotifyTaskExt;
pub use workspace::searchable::Direction;
use workspace::searchable::SearchEvent;
use workspace::searchable::SelectSearchOptions;

use crate::code_context_menus::CompletionsMenuSource;
use crate::hover_links::find_url;
use crate::hover_links::find_url_from_range;
use crate::inlays::inlay_hints::LspInlayHintData;
use crate::runnables::ResolvedTasks;
use crate::runnables::RunnableData;
use crate::runnables::RunnableTaskStatus;
use crate::runnables::RunnableTasks;
use crate::scroll::ScrollOffset;
use crate::selections_collection::resolve_selections_wrapping_blocks;
use crate::semantic_tokens::SemanticTokenState;

pub const FILE_HEADER_HEIGHT: u32 = 2;
pub const BUFFER_HEADER_PADDING: Rems = rems(0.25);
pub const MULTI_BUFFER_EXCERPT_HEADER_HEIGHT: u32 = 1;
const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(500);
const LSP_HIGHLIGHT_DEBOUNCE: Duration = Duration::from_millis(75);
const INLINE_DIAGNOSTICS_DEBOUNCE: Duration = Duration::from_millis(150);
const PULL_DIAGNOSTICS_DEBOUNCE: Duration = Duration::from_millis(50);
/// Gap between a line's end and its inline diagnostic, in columns.
pub(crate) const INLINE_DIAGNOSTICS_PADDING_COLUMNS: f32 = 4.0;
/// Lines added to an excerpt per expand step.
pub(crate) const EXPAND_EXCERPT_LINES: u32 = 5;
/// Minimum APCA contrast for text drawn over highlight backgrounds.
pub const MINIMUM_CONTRAST_FOR_HIGHLIGHTS: f32 = 45.0;
const MAX_LINE_LEN: usize = 1024;
/// Reserve gutter space for this many line number digits, to avoid resizes as files grow.
pub(crate) const MIN_LINE_NUMBER_DIGITS: usize = 4;
const MIN_NAVIGATION_HISTORY_ROW_DELTA: i64 = 10;
const MAX_SELECTION_HISTORY_LEN: usize = 1024;

pub const CODE_ACTIONS_DEBOUNCE_TIMEOUT: Duration = Duration::from_millis(250);
pub const SELECTION_HIGHLIGHT_DEBOUNCE_TIMEOUT: Duration = Duration::from_millis(100);

pub(crate) const CODE_ACTION_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const FORMAT_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const SCROLL_CENTER_TOP_BOTTOM_DEBOUNCE_TIMEOUT: Duration = Duration::from_secs(1);
pub const LSP_REQUEST_DEBOUNCE_TIMEOUT: Duration = Duration::from_millis(50);

pub(crate) const MINIMAP_FONT_SIZE: AbsoluteLength = AbsoluteLength::Pixels(px(2.));

pub enum ConflictsOuter {}
pub enum ConflictsOurs {}
pub enum ConflictsTheirs {}
pub enum ConflictsOursMarker {}
pub enum ConflictsTheirsMarker {}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Navigated {
    Yes,
    No,
}

impl Navigated {
    pub const fn from_bool(yes: bool) -> Navigated {
        if yes { Navigated::Yes } else { Navigated::No }
    }
}

/// Where a new file goes: beside `open_file` if it is in one of the project's `folders`, else in the first.
fn new_file_directory(open_file: Option<ProjectPath>, folders: &[WorktreeId]) -> Option<ProjectPath> {
    open_file
        .filter(|file| folders.contains(&file.worktree_id))
        .and_then(|file| Some(ProjectPath { worktree_id: file.worktree_id, path: file.path.parent()?.into_arc() }))
        .or_else(|| folders.first().map(|folder| ProjectPath::root_path(*folder)))
}

pub fn init(cx: &mut App) {
    cx.set_global(GlobalBlameRenderer(Arc::new(())));
    cx.set_global(GlobalMinimapShown(!minimap_off_file().exists()));

    workspace::register_project_item::<Editor>(cx);

    cx.observe_new(|workspace: &mut Workspace, window: Option<&mut Window>, cx: &mut Context<Workspace>| {
        workspace.register_action(Editor::new_file);
        workspace.register_action(|workspace, _: &workspace::NewUntitledFile, window, cx| {
            Editor::new_untitled_file(workspace, window, cx);
        });
        workspace.register_action(Editor::new_file_split);
        workspace.register_action(Editor::new_file_vertical);
        workspace.register_action(Editor::new_file_horizontal);
        workspace.register_action(Editor::cancel_language_server_work);
        workspace.register_action(Editor::toggle_focus);
        if let Some(window) = window {
            cx.subscribe_in(workspace.project(), window, |workspace, _, event, window, cx| {
                if let project::Event::LanguageServerShowDocument(request) = event {
                    items::handle_lsp_show_document(workspace, request, window, cx).detach();
                }
            })
            .detach();
        }
    })
    .detach();

    cx.on_action(move |_: &workspace::NewFile, cx| {
        let app_state = workspace::AppState::global(cx);
        workspace::open_new(workspace::OpenOptions::default(), app_state, cx, |workspace, window, cx| {
            Editor::new_file(workspace, &workspace::NewFile, window, cx)
        })
        .detach_and_log_err(cx);
    })
    .on_action(move |_: &workspace::NewWindow, cx| {
        let app_state = workspace::AppState::global(cx);
        workspace::open_new(workspace::OpenOptions::default(), app_state, cx, |workspace, window, cx| {
            cx.activate(true);
            Editor::new_file(workspace, &workspace::NewFile, window, cx)
        })
        .detach_and_log_err(cx);
    });
    _ = ui_input::ERASED_EDITOR_FACTORY
        .set(|window, cx| cx.new(|cx| Editor::single_line(window, cx)).update(cx, |editor, cx| editor.erased(cx)));
}

pub struct SearchWithinRange;

trait InvalidationRegion {
    fn ranges(&self) -> &[Range<Anchor>];
}

#[derive(Clone, Debug, PartialEq)]
pub enum SelectPhase {
    Begin { position: DisplayPoint, add: bool, click_count: usize },
    BeginColumnar { position: DisplayPoint, reset: bool, mode: ColumnarMode, goal_column: u32 },
    Extend { position: DisplayPoint, click_count: usize },
    Update { position: DisplayPoint, goal_column: u32, scroll_delta: gpui::Point<f32> },
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ColumnarMode {
    FromMouse,
    FromSelection,
}

#[derive(Clone, Debug)]
pub enum SelectMode {
    Character,
    Word(Range<Anchor>),
    Line(Range<Anchor>),
    All,
}

#[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
pub enum SizingBehavior {
    /// The editor will layout itself using `size_full` and will include the vertical
    /// scroll margin as requested by user settings.
    #[default]
    Default,
    /// The editor will layout itself using `size_full`, but will not have any
    /// vertical overscroll.
    ExcludeOverscrollMargin,
    /// The editor will request a vertical size according to its content and will be
    /// layouted without a vertical scroll margin.
    SizeByContent,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum EditorMode {
    SingleLine,
    AutoHeight {
        min_lines: usize,
        max_lines: Option<usize>,
    },
    Full {
        /// When set to `true`, the editor will scale its UI elements with the buffer font size.
        scale_ui_elements_with_buffer_font_size: bool,
        /// When set to `true`, the editor will render a background for the active line.
        show_active_line_background: bool,
        /// Determines the sizing behavior for this editor
        sizing_behavior: SizingBehavior,
    },
    Minimap {
        parent: WeakEntity<Editor>,
    },
}

impl EditorMode {
    pub const fn full() -> Self {
        Self::Full {
            scale_ui_elements_with_buffer_font_size: true,
            show_active_line_background: true,
            sizing_behavior: SizingBehavior::Default,
        }
    }

    #[inline]
    pub const fn is_full(&self) -> bool {
        matches!(self, Self::Full { .. })
    }

    #[inline]
    pub const fn is_single_line(&self) -> bool {
        matches!(self, Self::SingleLine { .. })
    }

    #[inline]
    const fn is_minimap(&self) -> bool {
        matches!(self, Self::Minimap { .. })
    }
}

#[derive(Copy, Clone, Debug)]
pub enum SoftWrap {
    /// Prefer not to wrap at all.
    ///
    /// Note: this is currently internal, as actually limited by [`crate::MAX_LINE_LEN`] until it wraps.
    /// The mode is used inside git diff hunks, where it's seems currently more useful to not wrap as much as possible.
    GitDiff,
    /// Prefer a single line generally, unless an overly long line is encountered.
    None,
    /// Soft wrap lines that exceed the editor width.
    EditorWidth,
    /// Soft wrap line at the preferred line length or the editor width (whichever is smaller).
    Bounded(u32),
}

#[derive(Clone)]
pub struct EditorStyle {
    pub background: Hsla,
    pub border: Hsla,
    pub cursor_colors: CursorColors,
    pub text: TextStyle,
    pub scrollbar_width: Pixels,
    pub syntax: &'static SyntaxTheme,
    pub status: StatusColors,
    pub inlay_hints_style: HighlightStyle,
    pub unnecessary_code_fade: f32,
    pub show_underlines: bool,
}

impl Default for EditorStyle {
    fn default() -> Self {
        Self {
            background: Hsla::default(),
            border: Hsla::default(),
            cursor_colors: built_in::theme().cursor_colors(),
            text: TextStyle::default(),
            scrollbar_width: Pixels::default(),
            syntax: SyntaxTheme::empty(),
            status: built_in::theme().status().clone(),
            inlay_hints_style: HighlightStyle::default(),
            unnecessary_code_fade: Default::default(),
            show_underlines: true,
        }
    }
}

pub fn make_inlay_hints_style(cx: &App) -> HighlightStyle {
    let show_background = INLAY_HINTS.show_background;

    let mut style = cx.theme().syntax().style_for_name("hint").unwrap_or_default();

    if style.color.is_none() {
        style.color = Some(cx.theme().status().hint);
    }

    if !show_background {
        style.background_color = None;
        return style;
    }

    if style.background_color.is_none() {
        style.background_color = Some(cx.theme().status().hint_background);
    }

    style
}

type CompletionId = usize;

pub struct ContextMenuOptions {
    pub min_entries_visible: usize,
    pub max_entries_visible: usize,
    pub placement: Option<ContextMenuPlacement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuPlacement {
    Above,
    Below,
}

#[derive(Copy, Clone, Eq, PartialEq, PartialOrd, Ord, Debug, Default)]
struct EditorActionId(usize);

impl EditorActionId {
    pub const fn post_inc(&mut self) -> Self {
        let answer = self.0;

        *self = Self(answer + 1);

        Self(answer)
    }
}

type BackgroundHighlight = (Arc<dyn Fn(&usize, &Theme) -> Hsla + Send + Sync>, Arc<[Range<Anchor>]>);
type GutterHighlight = (fn(&App) -> Hsla, Vec<Range<Anchor>>);

#[derive(Default)]
struct ScrollbarMarkerState {
    /// Minimap width and line height the markers were laid out for.
    track_size: Size<Pixels>,
    dirty: bool,
    markers: Arc<[PaintQuad]>,
    pending_refresh: Option<Task<Result<()>>>,
}

impl ScrollbarMarkerState {
    fn should_refresh(&self, track_size: Size<Pixels>) -> bool {
        self.pending_refresh.is_none() && (self.track_size != track_size || self.dirty)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MinimapVisibility {
    Disabled,
    Enabled { visible: bool },
}

impl MinimapVisibility {
    const fn for_mode(mode: &EditorMode) -> MinimapVisibility {
        if mode.is_full() { MinimapVisibility::Enabled { visible: true } } else { MinimapVisibility::Disabled }
    }

    const fn hidden(&self) -> MinimapVisibility {
        match *self {
            MinimapVisibility::Enabled { .. } => MinimapVisibility::Enabled { visible: false },
            MinimapVisibility::Disabled => MinimapVisibility::Disabled,
        }
    }

    const fn visible(&self) -> bool {
        matches!(*self, MinimapVisibility::Enabled { visible: true })
    }
}

/// Whether editors show the minimap, in every window; kept across restarts.
struct GlobalMinimapShown(bool);

impl gpui::Global for GlobalMinimapShown {}

/// Exists while the minimap is turned off.
fn minimap_off_file() -> PathBuf {
    paths::data_dir().join("minimap-off")
}

fn save_minimap_shown(shown: bool, off_file: &Path) -> std::io::Result<()> {
    if shown { std::fs::remove_file(off_file) } else { std::fs::write(off_file, "") }
}

fn minimap_shown(cx: &App) -> bool {
    cx.try_global::<GlobalMinimapShown>().is_none_or(|shown| shown.0)
}

pub type FullFileDiffOpener = Rc<dyn Fn(&mut Window, &mut App)>;

/// Addons allow storing per-editor state in other crates (e.g. Vim)
pub trait Addon: 'static {
    fn render_buffer_header_controls(
        &self,
        _: &ExcerptBoundaryInfo,
        _: &language::BufferSnapshot,
        _: &Window,
        _: &App,
    ) -> Option<AnyElement> {
        None
    }

    fn extend_buffer_header_context_menu(
        &self,
        menu: ui::ContextMenu,
        _: &language::BufferSnapshot,
        _: &mut Window,
        _: &mut App,
    ) -> ui::ContextMenu {
        menu
    }

    fn override_status_for_buffer_id(&self, _: BufferId, _: &App) -> Option<FileStatus> {
        None
    }

    /// Replaces "Open File" on buffer headers, e.g. when the excerpt opens
    /// something other than the project file.
    fn open_file_label(&self) -> Option<&'static str> {
        None
    }

    /// A remark on the excerpt's file for its buffer header, with a tooltip.
    fn buffer_header_note(&self, _: BufferId) -> Option<(SharedString, SharedString)> {
        None
    }

    /// Opens a diff of the whole file the excerpt is from, offered on its buffer header.
    fn full_file_diff_opener(&self, _: &language::BufferSnapshot, _: &App) -> Option<FullFileDiffOpener> {
        None
    }

    /// The two versions that a diff of `buffer` compares, for opening each from its line numbers.
    fn diff_sides(&self, _: &language::BufferSnapshot, _: &App) -> Option<DiffSides> {
        None
    }

    /// Whether buffer headers offer actions on the file's place in the
    /// project tree ("Reveal In Project Panel", "Open in Terminal"). Off for
    /// excerpts from another revision, such as a commit diff.
    fn shows_project_file_actions(&self) -> bool {
        true
    }

    fn to_any(&self) -> &dyn Any;

    fn to_any_mut(&mut self) -> Option<&mut dyn Any> {
        None
    }
}

struct ChangeLocation {
    current: Option<Vec<Anchor>>,
    original: Vec<Anchor>,
}
impl ChangeLocation {
    fn locations(&self) -> &[Anchor] {
        self.current.as_ref().unwrap_or(&self.original)
    }
}

/// A set of caret positions, registered when the editor was edited.
pub struct ChangeList {
    changes: Vec<ChangeLocation>,
    /// Currently "selected" change.
    position: Option<usize>,
}

impl ChangeList {
    pub const fn new() -> Self {
        Self { changes: Vec::new(), position: None }
    }

    /// Moves to the next change in the list (based on the direction given) and returns the caret positions for the next change.
    /// If reaches the end of the list in the direction, returns the corresponding change until called for a different direction.
    pub fn next_change(&mut self, count: usize, direction: Direction) -> Option<&[Anchor]> {
        if self.changes.is_empty() {
            return None;
        }

        let prev = self.position.unwrap_or(self.changes.len());
        let next = if direction == Direction::Prev {
            prev.saturating_sub(count)
        } else {
            (prev + count).min(self.changes.len() - 1)
        };
        self.position = Some(next);
        self.changes.get(next).map(|change| change.locations())
    }

    /// Adds a new change to the list, resetting the change list position.
    pub fn push_to_change_list(&mut self, group: bool, new_positions: Vec<Anchor>) {
        self.position.take();
        if let Some(last) = self.changes.last_mut()
            && group
        {
            last.current = Some(new_positions)
        } else {
            self.changes.push(ChangeLocation { original: new_positions, current: None });
        }
    }

    pub fn last(&self) -> Option<&[Anchor]> {
        self.changes.last().map(|change| change.locations())
    }
}

impl Default for ChangeList {
    fn default() -> Self {
        Self::new()
    }
}

enum ColumnarSelectionState {
    FromMouse { selection_tail: Anchor, display_point: Option<DisplayPoint> },
    FromSelection { selection_tail: Anchor },
}

/// Copy-file-location button shown when hovering a gutter row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GutterHoverButton {
    display_row: DisplayRow,
    /// There's a small debounce between hovering over the line and showing the button.
    /// We don't want to show it when moving the mouse from editor to e.g. project panel.
    is_active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LspDataKind {
    PullDiagnostics,
    DocumentColors,
    DocumentLinks,
    FoldingRanges,
}

enum CodeActionsForSelection {
    None,
    Fetching(Shared<Task<Option<ActionFetchReady>>>),
    Ready(ActionFetchReady),
}

#[derive(Clone)]
struct ActionFetchReady {
    location: Location,
    actions: Rc<[AvailableCodeAction]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchResultsStatus {
    pub pending: bool,
    pub results_stale: bool,
    pub query_confirmed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SearchResultsHold {
    pub status: SearchResultsStatus,
    pub min_line_number_digits: usize,
    settled_scroll_range: Option<SettledScrollRange>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SettledScrollRange {
    range: Size<Pixels>,
    editor_width: Pixels,
    editor_bounds_size: Size<Pixels>,
}

/// ed's primary implementation of text input, allowing users to edit a [`MultiBuffer`].
///
/// See the [module level documentation](self) for more information.
pub struct Editor {
    focus_handle: FocusHandle,
    last_focused_descendant: Option<WeakFocusHandle>,
    /// The text buffer being edited
    buffer: Entity<MultiBuffer>,
    /// Map of how text in the buffer should be displayed.
    /// Handles soft wraps, folds, fake inlay text insertions, etc.
    pub display_map: Entity<DisplayMap>,
    placeholder_display_map: Option<Entity<DisplayMap>>,
    pub selections: SelectionsCollection,
    /// Manages the scroll position for the given editor.
    ///
    /// Whenever you want to modify the scroll position of the editor, you should
    /// usually use the existing available APIs as opposed to directly interacting
    /// with the scroll manager.
    pub scroll_manager: ScrollManager,
    /// When inline assist editors are linked, they all render cursors because
    /// typing enters text into each of them, even the ones that aren't focused.
    columnar_selection_state: Option<ColumnarSelectionState>,
    add_selections_state: Option<AddSelectionsState>,
    select_next_state: Option<SelectNextState>,
    select_prev_state: Option<SelectNextState>,
    selection_history: SelectionHistory,
    defer_selection_effects: bool,
    deferred_selection_effects_state: Option<DeferredSelectionEffectsState>,
    autoclose_regions: Vec<AutocloseRegion>,
    snippet_stack: InvalidationStack<SnippetState>,
    select_syntax_node_history: SelectSyntaxNodeHistory,
    ime_transaction: Option<TransactionId>,
    pub diagnostics_max_severity: DiagnosticSeverity,
    active_diagnostics: ActiveDiagnostic,
    inline_diagnostics_update: Task<()>,
    inline_diagnostics_enabled: bool,
    diagnostics_enabled: bool,
    word_completions_enabled: bool,
    inline_diagnostics: Vec<(Anchor, InlineDiagnostic)>,
    soft_wrap_mode_override: Option<language_settings::SoftWrap>,
    hard_wrap: Option<usize>,
    project: Option<Entity<Project>>,
    semantics_provider: Option<Rc<dyn SemanticsProvider>>,
    completion_provider: Option<Rc<dyn CompletionProvider>>,

    blink_manager: Entity<BlinkManager>,
    cursor_motions: CursorMotionStates,

    pub show_local_selections: bool,
    mode: EditorMode,
    show_gutter: bool,
    show_horizontal_scrollbar: bool,
    minimap_visibility: MinimapVisibility,
    offset_content: bool,
    disable_expand_excerpt_buttons: bool,
    delegate_expand_excerpts: bool,
    delegate_open_excerpts: bool,
    side_card: Option<gpui::AnyView>,
    inline_preview: Option<inline_preview::InlinePreview>,
    enable_lsp_data: bool,
    needs_initial_data_update: bool,
    enable_runnables: bool,
    search_results_hold: Option<SearchResultsHold>,
    show_line_numbers: bool,
    show_git_diff_gutter: Option<bool>,
    show_code_actions: Option<bool>,
    show_runnables: Option<bool>,
    show_wrap_guides: Option<bool>,
    show_indent_guides: Option<bool>,
    buffers_with_disabled_indent_guides: FxHashSet<BufferId>,
    highlight_order: usize,
    highlighted_rows: HashMap<TypeId, Vec<RowHighlight>, TypeIdHashBuilder>,
    background_highlights: FxHashMap<HighlightKey, BackgroundHighlight>,
    navigation_overlays: FxHashMap<NavigationOverlayKey, Arc<[NavigationTargetOverlay]>>,
    gutter_highlights: HashMap<TypeId, GutterHighlight, TypeIdHashBuilder>,
    allow_git_diff_scrollbar_markers: bool,
    scrollbar_marker_state: ScrollbarMarkerState,
    active_indent_guides_state: ActiveIndentGuidesState,
    nav_history: Option<ItemNavHistory>,
    context_menu: RefCell<Option<CodeContextMenu>>,
    context_menu_options: Option<ContextMenuOptions>,
    mouse_context_menu: Option<MouseContextMenu>,
    completion_tasks: Vec<(CompletionId, Task<()>)>,
    find_all_references_task_sources: Vec<Anchor>,
    related_search: Option<Task<()>>,
    next_completion_id: CompletionId,
    code_actions_for_selection: CodeActionsForSelection,
    runnables_for_selection_toggle: Task<()>,
    quick_selection_highlight_task: Option<(Range<Anchor>, Task<()>)>,
    debounced_selection_highlight_task: Option<(Range<Anchor>, Task<()>)>,
    debounced_selection_highlight_complete: bool,
    document_highlights_task: Option<Task<()>>,
    linked_editing_range_task: Option<Task<Option<()>>>,
    linked_edit_ranges: linked_editing_ranges::LinkedEditingRanges,
    pending_rename: Option<RenameState>,
    java_naming: Option<java_naming::Naming>,
    searchable: bool,
    cursor_shape: CursorShape,
    /// Whether the cursor is offset one character to the left when something is
    /// selected (needed for vim visual mode)
    cursor_offset_on_selection: bool,
    /// Whether to collapse search match ranges to just their start position.
    /// When true, navigating to a match positions the cursor at the match
    /// without selecting the matched text.
    collapse_matches: bool,
    autoindent_mode: Option<AutoindentMode>,
    workspace: Option<WeakEntity<Workspace>>,
    input_enabled: bool,
    expects_character_input: bool,
    use_modal_editing: bool,
    read_only: bool,

    pub hover_state: HoverState,
    pending_mouse_down: Option<Rc<RefCell<Option<MouseDownEvent>>>>,
    prev_pressure_stage: Option<PressureStage>,
    gutter_hovered: bool,
    hovered_link_state: Option<HoveredLinkState>,

    code_action_providers: Vec<Rc<dyn CodeActionProvider>>,

    /// Used to prevent flickering as the user types while the menu is open
    show_completions_on_input_override: Option<bool>,

    in_leading_whitespace: bool,
    next_color_inlay_id: usize,
    _subscriptions: Vec<Subscription>,
    pixel_position_of_newest_cursor: Option<gpui::Point<Pixels>>,
    gutter_dimensions: GutterDimensions,
    style: Option<EditorStyle>,
    text_style_refinement: Option<TextStyleRefinement>,
    next_editor_action_id: EditorActionId,
    #[allow(clippy::type_complexity)]
    editor_actions: Rc<RefCell<BTreeMap<EditorActionId, Box<dyn Fn(&Editor, &mut Window, &mut Context<Self>)>>>>,
    use_autoclose: bool,
    use_auto_surround: bool,
    use_selection_highlight: bool,
    auto_replace_emoji_shortcode: bool,
    jsx_tag_auto_close_enabled_in_any_buffer: bool,
    show_git_blame_gutter: bool,
    blame: Option<Entity<GitBlame>>,
    blame_subscription: Option<Subscription>,
    #[allow(clippy::type_complexity)]
    custom_context_menu: Option<
        Box<
            dyn 'static
                + Fn(&mut Self, DisplayPoint, &mut Window, &mut Context<Self>) -> Option<Entity<ui::ContextMenu>>,
        >,
    >,
    last_bounds: Option<Bounds<Pixels>>,
    last_position_map: Option<Rc<PositionMap>>,
    /// The right margin (vertical scrollbar + minimap width) the editor was
    /// last laid out with, updated on every prepaint.
    /// Used later in the frame by `SplitBufferHeadersElement` to shrink the
    /// width available to buffer headers.
    last_right_margin: Pixels,
    /// Whether the horizontal scrollbar was laid out as visible during the last
    /// prepaint.
    /// Used by `SplitBufferHeadersElement` to clip buffer headers so they don't
    /// paint over the scrollbar.
    last_horizontal_scrollbar_visible: bool,
    expect_bounds_change: Option<Bounds<Pixels>>,
    runnables: RunnableData,
    gutter_hover_button: (Option<GutterHoverButton>, Option<Task<()>>),
    /// Row whose gutter copy button shows the "copied" check, and the task that resets it.
    gutter_copied_row: (Option<DisplayRow>, Option<Task<()>>),
    hovered_diff_hunk_row: Option<DisplayRow>,
    /// One task per buffer and data kind, so refreshing one buffer never cancels another's.
    lsp_data_tasks: FxHashMap<BufferId, FxHashMap<LspDataKind, Shared<Task<()>>>>,
    /// Latest refresh per data kind for a buffer that is not visible.
    offscreen_lsp_data_tasks: FxHashMap<LspDataKind, (BufferId, Task<()>)>,
    in_project_search: bool,
    previous_search_ranges: Option<Arc<[Range<Anchor>]>>,
    focused_block: Option<FocusedBlock>,
    next_scroll_position: NextScrollCursorCenterTopBottom,
    addons: HashMap<TypeId, Box<dyn Addon>, TypeIdHashBuilder>,
    registered_buffers: FxHashMap<BufferId, OpenLspBufferHandle>,
    load_diff_task: Option<Shared<Task<()>>>,
    diff_hunk_renderer: Option<Arc<dyn DiffHunkRenderer>>,
    diff_hunk_action_target: Option<WeakEntity<Editor>>,
    selection_mark_mode: bool,
    toggle_fold_multiple_buffers: Task<()>,
    _scroll_cursor_center_top_bottom_task: Task<()>,
    minimap: Option<Entity<Self>>,
    /// Rows this editor laid out as a minimap, reused across frames.
    minimap_rows: MinimapRowCache,
    pub change_list: ChangeList,
    number_deleted_lines: bool,

    colors: Option<LspColorData>,
    post_scroll_update: Task<()>,
    use_document_folding_ranges: bool,
    /// Makes the import blocks foldable; see `update_import_creases`.
    import_creases: Vec<display_map::CreaseId>,
    /// The file was just opened: fold its imports once it is parsed.
    fold_imports_when_parsed: bool,
    inlay_hints: Option<LspInlayHintData>,
    folding_newlines: Task<()>,
    select_next_options: Option<SelectSearchOptions>,
    pub lookup_key: Option<Box<dyn Any + Send + Sync>>,
    /// The matches of a tab that lists code locations.
    occurrences: Option<occurrences::Occurrences>,
    /// Set in the tab that shows a rename before it is made.
    rename_review: Option<rename_review::RenameReview>,
    usage_counts: UsageCounts,
    #[allow(clippy::type_complexity)]
    on_local_selections_changed: Option<Box<dyn Fn(Point, &mut Window, &mut Context<Self>) + 'static>>,
    suppress_selection_callback: bool,
    applicable_language_settings: FxHashMap<Option<LanguageName>, Arc<LanguageSettings>>,
    semantic_token_state: SemanticTokenState,
    pub(crate) refresh_matching_bracket_highlights_task: Task<()>,
    /// One fetch per buffer, so refreshing one buffer never cancels another's.
    refresh_document_symbols_tasks: FxHashMap<BufferId, Shared<Task<()>>>,
    lsp_document_links: LspDocumentLinks,
    lsp_document_symbols: FxHashMap<BufferId, Vec<OutlineItem<text::Anchor>>>,
    spell_check: Option<spell_check::SpellCheckState>,
}

const fn debounce_value(debounce_ms: u64) -> Option<Duration> {
    if debounce_ms > 0 { Some(Duration::from_millis(debounce_ms)) } else { None }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
enum NextScrollCursorCenterTopBottom {
    #[default]
    Center,
    Top,
    Bottom,
}

impl NextScrollCursorCenterTopBottom {
    const fn next(&self) -> Self {
        match self {
            Self::Center => Self::Top,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Center,
        }
    }
}

#[derive(Clone)]
pub struct EditorSnapshot {
    pub mode: EditorMode,
    show_gutter: bool,
    offset_content: bool,
    sticky_line_number_digits: usize,
    show_line_numbers: bool,
    number_deleted_lines: bool,
    show_git_diff_gutter: Option<bool>,
    show_code_actions: Option<bool>,
    show_runnables: Option<bool>,
    git_blame_gutter_max_author_length: Option<usize>,
    relation_slots: usize,
    pub display_snapshot: DisplaySnapshot,
    pub placeholder_display_snapshot: Option<DisplaySnapshot>,
    is_focused: bool,
    scroll_anchor: SharedScrollAnchor,
    gutter_hovered: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavigationTargetOverlay {
    pub target_range: Range<Anchor>,
    pub label: NavigationOverlayLabel,
    pub covered_text_range: Option<Range<Anchor>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavigationOverlayLabel {
    pub text: SharedString,
    pub text_color: Hsla,
    pub x_offset: Pixels,
    pub scale_factor: f32,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct GutterDimensions {
    pub left_padding: Pixels,
    pub right_padding: Pixels,
    /// Between the line numbers and the fold arrows, for the icons of implementations.
    pub relations_width: Pixels,
    pub width: Pixels,
    pub margin: Pixels,
    pub git_blame_entries_width: Option<Pixels>,
}

impl GutterDimensions {
    fn default_with_margin(font_id: FontId, font_size: Pixels, cx: &App) -> Self {
        Self { margin: Self::default_gutter_margin(font_id, font_size, cx), ..Default::default() }
    }

    fn default_gutter_margin(font_id: FontId, font_size: Pixels, cx: &App) -> Pixels {
        -cx.text_system().descent(font_id, font_size)
    }
    /// The full width of the space taken up by the gutter.
    pub fn full_width(&self) -> Pixels {
        self.margin + self.width
    }
}

struct CharacterDimensions {
    em_width: Pixels,
    em_advance: Pixels,
    line_height: Pixels,
}

#[derive(Clone, Debug)]
struct SelectionHistoryEntry {
    selections: Arc<[Selection<Anchor>]>,
    select_next_state: Option<SelectNextState>,
    select_prev_state: Option<SelectNextState>,
    add_selections_state: Option<AddSelectionsState>,
}

#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
enum SelectionHistoryMode {
    #[default]
    Normal,
    Undoing,
    Redoing,
    Skipping,
}

#[derive(Debug)]
/// SelectionEffects controls the side-effects of updating the selection.
///
/// The default behaviour does "what you mostly want":
/// - it pushes to the nav history if the cursor moved by >10 lines
/// - it re-triggers completion requests
/// - it scrolls to fit
///
/// You might want to modify these behaviours. For example when doing a "jump"
/// like go to definition, we always want to add to nav history; but when scrolling
/// in vim mode we never do.
///
/// Similarly, you might want to disable scrolling if you don't want the viewport to
/// move. Explicit jumps can opt into revealing folded destinations with [`Self::unfold`].
#[derive(Clone)]
pub struct SelectionEffects {
    nav_history: Option<bool>,
    completions: bool,
    scroll: Option<Autoscroll>,
    unfold: bool,
}

impl Default for SelectionEffects {
    fn default() -> Self {
        Self { nav_history: None, completions: true, scroll: Some(Autoscroll::fit()), unfold: false }
    }
}
impl SelectionEffects {
    /// Reveals the selected ranges and their folded buffers before scrolling.
    /// Also applies when selections are unchanged; deferred changes reveal the final selections.
    pub const fn unfold(self) -> Self {
        Self { unfold: true, ..self }
    }

    pub fn scroll(scroll: Autoscroll) -> Self {
        Self { scroll: Some(scroll), ..Default::default() }
    }

    pub fn no_scroll() -> Self {
        Self { scroll: None, ..Default::default() }
    }

    pub const fn completions(self, completions: bool) -> Self {
        Self { completions, ..self }
    }

    pub const fn nav_history(self, nav_history: bool) -> Self {
        Self { nav_history: Some(nav_history), ..self }
    }
}

struct DeferredSelectionEffectsState {
    changed: bool,
    effects: SelectionEffects,
    old_cursor_position: Anchor,
    history_entry: SelectionHistoryEntry,
}

#[derive(Clone, Debug)]
pub struct TransactionSelections {
    pub undo: Arc<[Selection<Anchor>]>,
    pub redo: Option<Arc<[Selection<Anchor>]>>,
    undo_add_selections_state: Option<AddSelectionsState>,
    redo_add_selections_state: Option<AddSelectionsState>,
}

#[derive(Default)]
struct SelectionHistory {
    selections_by_transaction: FxHashMap<TransactionId, TransactionSelections>,
    mode: SelectionHistoryMode,
    undo_stack: VecDeque<SelectionHistoryEntry>,
    redo_stack: VecDeque<SelectionHistoryEntry>,
}

impl SelectionHistory {
    #[track_caller]
    fn insert_transaction(
        &mut self,
        transaction_id: TransactionId,
        selections: Arc<[Selection<Anchor>]>,
        add_selections_state: Option<AddSelectionsState>,
    ) {
        if selections.is_empty() {
            log::error!(
                "SelectionHistory::insert_transaction called with empty selections. Caller: {}",
                std::panic::Location::caller()
            );
            return;
        }
        self.selections_by_transaction.insert(
            transaction_id,
            TransactionSelections {
                undo: selections,
                redo: None,
                undo_add_selections_state: add_selections_state,
                redo_add_selections_state: None,
            },
        );
    }

    fn transaction(&self, transaction_id: TransactionId) -> Option<&TransactionSelections> {
        self.selections_by_transaction.get(&transaction_id)
    }

    fn transaction_mut(&mut self, transaction_id: TransactionId) -> Option<&mut TransactionSelections> {
        self.selections_by_transaction.get_mut(&transaction_id)
    }

    fn push(&mut self, entry: SelectionHistoryEntry) {
        if !entry.selections.is_empty() {
            match self.mode {
                SelectionHistoryMode::Normal => {
                    self.push_undo(entry);
                    self.redo_stack.clear();
                }
                SelectionHistoryMode::Undoing => self.push_redo(entry),
                SelectionHistoryMode::Redoing => self.push_undo(entry),
                SelectionHistoryMode::Skipping => {}
            }
        }
    }

    fn push_undo(&mut self, entry: SelectionHistoryEntry) {
        if self.undo_stack.back().is_none_or(|e| e.selections != entry.selections) {
            self.undo_stack.push_back(entry);
            if self.undo_stack.len() > MAX_SELECTION_HISTORY_LEN {
                self.undo_stack.pop_front();
            }
        }
    }

    fn push_redo(&mut self, entry: SelectionHistoryEntry) {
        if self.redo_stack.back().is_none_or(|e| e.selections != entry.selections) {
            self.redo_stack.push_back(entry);
            if self.redo_stack.len() > MAX_SELECTION_HISTORY_LEN {
                self.redo_stack.pop_front();
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct RowHighlightOptions {
    pub autoscroll: bool,
    pub include_gutter: bool,
}

impl Default for RowHighlightOptions {
    fn default() -> Self {
        Self { autoscroll: Default::default(), include_gutter: true }
    }
}

struct RowHighlight {
    index: usize,
    range: Range<Anchor>,
    color: fn(&App) -> Hsla,
    options: RowHighlightOptions,
    type_id: TypeId,
}

#[derive(Clone, Debug)]
struct AddSelectionsState {
    groups: Vec<AddSelectionsGroup>,
    skip_soft_wrap: bool,
}

#[derive(Clone, Debug)]
struct AddSelectionsGroup {
    above: bool,
    stack: Vec<usize>,
    goal_source: Option<Range<Anchor>>,
}

#[derive(Clone)]
struct SelectNextState {
    query: AhoCorasick,
    wordwise: bool,
    done: bool,
}

impl Debug for SelectNextState {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct(any::type_name::<Self>()).field("wordwise", &self.wordwise).field("done", &self.done).finish()
    }
}

#[derive(Debug)]
struct AutocloseRegion {
    selection_id: usize,
    range: Range<Anchor>,
    pair: BracketPair,
}

#[derive(Debug)]
struct SnippetState {
    ranges: Vec<Vec<Range<Anchor>>>,
    active_index: usize,
    choices: Vec<Option<Vec<String>>>,
}

pub struct RenameTarget {
    range: Range<text::Anchor>,
    language_server_id: Option<LanguageServerId>,
}

pub struct RenameState {
    pub range: Range<Anchor>,
    pub old_name: Arc<str>,
    pub editor: Entity<Editor>,
    language_server_id: Option<LanguageServerId>,
    block_id: CustomBlockId,
}

struct InvalidationStack<T>(Vec<T>);

// selections, scroll behavior, was newest selection reversed
type SelectSyntaxNodeHistoryState = (Box<[Selection<Anchor>]>, SelectSyntaxNodeScrollBehavior, bool);

#[derive(Default)]
struct SelectSyntaxNodeHistory {
    stack: Vec<SelectSyntaxNodeHistoryState>,
    // disable temporarily to allow changing selections without losing the stack
    pub disable_clearing: bool,
}

impl SelectSyntaxNodeHistory {
    pub fn try_clear(&mut self) {
        if !self.disable_clearing {
            self.stack.clear();
        }
    }

    pub fn push(&mut self, selection: SelectSyntaxNodeHistoryState) {
        self.stack.push(selection);
    }

    pub fn pop(&mut self) -> Option<SelectSyntaxNodeHistoryState> {
        self.stack.pop()
    }
}

enum SelectSyntaxNodeScrollBehavior {
    CursorTop,
    FitSelection,
    CursorBottom,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct NavigationData {
    cursor_anchor: Anchor,
    cursor_position: Point,
    scroll_anchor: ScrollAnchor,
    scroll_top_row: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GotoDefinitionKind {
    Symbol,
    Declaration,
    Type,
    Implementation,
}

pub enum FormatTarget {
    Buffers(FxHashSet<Entity<Buffer>>),
    Ranges(Vec<Range<MultiBufferPoint>>),
}

pub(crate) struct FocusedBlock {
    id: BlockId,
    focus_handle: WeakFocusHandle,
}

#[derive(Clone, Debug)]
pub enum JumpData {
    MultiBufferRow { row: MultiBufferRow, line_offset_from_top: u32 },
    MultiBufferPoint { anchor: language::Anchor, position: Point, line_offset_from_top: u32 },
}

pub enum MultibufferSelectionMode {
    First,
    All,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RewrapOptions {
    pub override_language_settings: bool,
    pub preserve_existing_whitespace: bool,
    pub line_length: Option<usize>,
}

impl Editor {
    pub fn single_line(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let buffer = cx.new(|cx| Buffer::local("", cx));
        let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
        Self::new(EditorMode::SingleLine, buffer, None, window, cx)
    }

    pub fn erased(&self, cx: &Context<Self>) -> Arc<dyn ErasedEditor> {
        Arc::new(ErasedEditorImpl(cx.entity()))
    }

    pub fn multi_line(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let buffer = cx.new(|cx| Buffer::local("", cx));
        let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
        Self::new(EditorMode::full(), buffer, None, window, cx)
    }

    pub fn auto_height(min_lines: usize, max_lines: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let buffer = cx.new(|cx| Buffer::local("", cx));
        let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
        Self::new(EditorMode::AutoHeight { min_lines, max_lines: Some(max_lines) }, buffer, None, window, cx)
    }

    pub fn for_buffer(
        buffer: Entity<Buffer>,
        project: Option<Entity<Project>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
        Self::new(EditorMode::full(), buffer, project, window, cx)
    }

    pub fn for_multibuffer(
        buffer: Entity<MultiBuffer>,
        project: Option<Entity<Project>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(EditorMode::full(), buffer, project, window, cx)
    }

    pub fn clone(&self, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut clone = Self::new(self.mode.clone(), self.buffer.clone(), self.project.clone(), window, cx);
        let my_snapshot = self.display_map.update(cx, |display_map, cx| {
            let snapshot = display_map.snapshot(cx);
            clone.display_map.update(cx, |display_map, cx| {
                display_map.set_state(&snapshot, cx);
            });
            snapshot
        });
        let clone_snapshot = clone.display_map.update(cx, |map, cx| map.snapshot(cx));
        clone.folds_did_change(cx);
        clone.selections.clone_state(&self.selections);
        clone.scroll_manager.clone_state(&self.scroll_manager, &my_snapshot, &clone_snapshot, cx);
        clone.searchable = self.searchable;
        clone.read_only = self.read_only;
        clone.buffers_with_disabled_indent_guides.clone_from(&self.buffers_with_disabled_indent_guides);
        clone.enable_lsp_data = self.enable_lsp_data;
        clone.needs_initial_data_update = self.enable_lsp_data;
        clone.enable_runnables = self.enable_runnables;
        clone.copy_occurrences(self, cx);
        clone
    }

    pub fn new(
        mode: EditorMode,
        buffer: Entity<MultiBuffer>,
        project: Option<Entity<Project>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Editor::new_internal(mode, buffer, project, None, window, cx)
    }

    fn new_internal(
        mode: EditorMode,
        multi_buffer: Entity<MultiBuffer>,
        project: Option<Entity<Project>>,
        display_map: Option<Entity<DisplayMap>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let full_mode = mode.is_full();
        let is_minimap = mode.is_minimap();
        let diagnostics_max_severity = if full_mode { DiagnosticSeverity::Hint } else { DiagnosticSeverity::Off };
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let editor = cx.entity().downgrade();
        let fold_placeholder = FoldPlaceholder {
            constrain_width: false,
            render: Arc::new(move |fold_id, fold_range, cx| {
                let editor = editor.clone();
                FoldPlaceholder::fold_element(fold_id, cx)
                    .cursor_pointer()
                    .child("⋯")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _window, cx| {
                        editor
                            .update(cx, |editor, cx| {
                                editor.unfold_ranges(&[fold_range.start..fold_range.end], true, false, cx);
                                cx.stop_propagation();
                            })
                            .ok();
                    })
                    .into_any()
            }),
            merge_adjacent: true,
            ..FoldPlaceholder::default()
        };
        let display_map = display_map.unwrap_or_else(|| {
            cx.new(|cx| {
                DisplayMap::new(
                    multi_buffer.clone(),
                    style.font(),
                    font_size,
                    None,
                    FILE_HEADER_HEIGHT,
                    MULTI_BUFFER_EXCERPT_HEADER_HEIGHT,
                    fold_placeholder,
                    diagnostics_max_severity,
                    cx,
                )
            })
        });

        let selections = SelectionsCollection::new();

        let blink_manager = cx.new(|cx| {
            let mut blink_manager = BlinkManager::new(CURSOR_BLINK_INTERVAL, true);
            if is_minimap {
                blink_manager.disable(cx);
            }
            blink_manager
        });

        let soft_wrap_mode_override = matches!(mode, EditorMode::SingleLine).then(|| language_settings::SoftWrap::None);

        let mut project_subscriptions = Vec::new();
        if full_mode && let Some(project) = project.as_ref() {
            project_subscriptions.push(cx.subscribe_in(project, window, |editor, _, event, window, cx| match event {
                project::Event::WorktreeUpdatedEntries(worktree, changes) => {
                    editor.usage_counts_changed_on_disk(*worktree, changes, cx);
                }
                // rust-analyzer says so after every change in its project.
                project::Event::RefreshCodeLens { .. } => editor.rust_usage_counts_changed(cx),
                project::Event::RefreshDocumentColors { .. } => {
                    editor.refresh_document_colors(None, window, cx);
                }
                project::Event::RefreshDocumentLinks { .. } => {
                    editor.refresh_document_links(None, cx);
                }
                project::Event::RefreshDocumentHighlights { server_id } => {
                    editor.refresh_document_highlights_for_server(*server_id, cx);
                }
                project::Event::RefreshFoldingRanges { .. } => {
                    editor.refresh_folding_ranges(None, window, cx);
                }
                project::Event::RefreshDocumentSymbols { .. } => {
                    editor.refresh_document_symbols(None, cx);
                }
                project::Event::RefreshInlayHints { server_id } => {
                    editor.refresh_inlay_hints(InlayHintRefreshReason::RefreshRequested { server_id: *server_id }, cx);
                }
                project::Event::RefreshSemanticTokens { .. } => {
                    editor.refresh_semantic_tokens(None, true, cx);
                }
                project::Event::LanguageServerRemoved(_) => {
                    editor.registered_buffers.clear();
                    editor.register_visible_buffers(cx);
                    editor.invalidate_semantic_tokens(None);
                    editor.refresh_runnables(None, window, cx);
                    editor.update_lsp_data(None, window, cx);
                    editor.refresh_inlay_hints(InlayHintRefreshReason::ServerRemoved, cx);
                    editor.refresh_document_highlights(cx);
                }
                project::Event::SnippetEdit(id, snippet_edits) => {
                    // todo(lw): Non singletons
                    if let Some(buffer) = editor.buffer.read(cx).as_singleton() {
                        let snapshot = buffer.read(cx).snapshot();
                        let focus_handle = editor.focus_handle(cx);
                        if snapshot.buffer_id() == *id && focus_handle.is_focused(window) {
                            for (range, snippet) in snippet_edits {
                                let buffer_range = language::range_from_lsp(*range).to_offset(&snapshot);
                                editor
                                    .insert_snippet(
                                        &[MultiBufferOffset(buffer_range.start)..MultiBufferOffset(buffer_range.end)],
                                        snippet.clone(),
                                        window,
                                        cx,
                                    )
                                    .ok();
                            }
                        }
                    }
                }
                project::Event::LanguageServerBufferRegistered { buffer_id, .. } => {
                    let buffer_id = *buffer_id;
                    if editor.buffer().read(cx).buffer(buffer_id).is_some() {
                        editor.register_buffer(buffer_id, cx);
                        editor.refresh_runnables(Some(buffer_id), window, cx);
                        editor.invalidate_semantic_tokens(Some(buffer_id));
                        editor.update_lsp_data(Some(buffer_id), window, cx);
                        editor.refresh_inlay_hints(InlayHintRefreshReason::LanguageServerRegistered, cx);
                        refresh_linked_ranges(editor, window, cx);
                        editor.refresh_code_actions_for_selection(window, cx);
                        editor.refresh_document_highlights(cx);
                    }
                }

                project::Event::EntryRenamed { transaction, new_project_path, new_abs_path, .. } => {
                    let Some(workspace) = editor.workspace() else {
                        return;
                    };
                    let Some(active_editor) = workspace.read(cx).active_item_as::<Self>(cx) else {
                        return;
                    };

                    if active_editor.entity_id() == cx.entity_id() {
                        let entity_id = cx.entity_id();
                        workspace.update(cx, |this, cx| {
                            this.panes_mut().iter_mut().filter(|pane| pane.entity_id() != entity_id).for_each(|p| {
                                p.update(cx, |pane, _| {
                                    pane.nav_history_mut().rename_item(
                                        entity_id,
                                        new_project_path.clone(),
                                        new_abs_path.clone().into(),
                                    );
                                })
                            });
                        });

                        Self::open_transaction_for_hidden_buffers(
                            workspace,
                            transaction.clone(),
                            "Rename".to_string(),
                            window,
                            cx,
                        );
                    }
                }

                project::Event::WorkspaceEditApplied(transaction) => {
                    let Some(workspace) = editor.workspace() else {
                        return;
                    };
                    let Some(active_editor) = workspace.read(cx).active_item_as::<Self>(cx) else {
                        return;
                    };

                    if active_editor.entity_id() == cx.entity_id() {
                        Self::open_transaction_for_hidden_buffers(
                            workspace,
                            transaction.clone(),
                            "LSP Edit".to_string(),
                            window,
                            cx,
                        );
                    }
                }

                _ => {}
            }));

            let git_store = project.read(cx).git_store().clone();
            let project = project.clone();
            project_subscriptions.push(cx.subscribe(&git_store, move |this, _, event, cx| {
                if !matches!(event, GitStoreEvent::RepositoryAdded) {
                    return;
                }
                let buffers = this.buffer.read(cx).all_buffers();
                if buffers.is_empty() {
                    return;
                }
                let task = this.update_uncommitted_diff_for_buffer(&project, buffers, cx);
                this.load_diff_task = Some(task.shared());
            }));
        }

        let focus_handle = cx.focus_handle();
        if !is_minimap {
            cx.on_focus(&focus_handle, window, Self::handle_focus).detach();
            cx.on_focus_in(&focus_handle, window, Self::handle_focus_in).detach();
            cx.on_focus_out(&focus_handle, window, Self::handle_focus_out).detach();
            cx.on_blur(&focus_handle, window, Self::handle_blur).detach();
            cx.observe_pending_input(window, Self::observe_pending_input).detach();
        }

        let show_indent_guides =
            if matches!(mode, EditorMode::SingleLine | EditorMode::Minimap { .. }) { Some(false) } else { None };

        let mut code_action_providers = Vec::new();
        if let Some(project) = project.clone() {
            code_action_providers.push(Rc::new(project.clone()) as Rc<_>);
            if mode.is_full() {
                let editor = cx.entity().downgrade();
                code_action_providers.push(Rc::new(java_actions::JavaActions { editor, project }) as Rc<_>);
            }
        }
        let spell_check = spell_check::SpellCheckState::for_mode(&mode);
        if let Some(spell_check) = &spell_check {
            code_action_providers
                .push(Rc::new(spell_check.code_actions(cx.entity().downgrade(), project.is_some())) as Rc<_>);
        }

        let mut editor = Self {
            focus_handle,
            last_focused_descendant: None,
            buffer: multi_buffer.clone(),
            display_map: display_map.clone(),
            placeholder_display_map: None,
            selections,
            scroll_manager: ScrollManager::new(cx),
            columnar_selection_state: None,
            add_selections_state: None,
            select_next_state: None,
            select_prev_state: None,
            selection_history: SelectionHistory::default(),
            defer_selection_effects: false,
            deferred_selection_effects_state: None,
            autoclose_regions: Vec::new(),
            snippet_stack: InvalidationStack::default(),
            select_syntax_node_history: SelectSyntaxNodeHistory::default(),
            ime_transaction: None,
            active_diagnostics: ActiveDiagnostic::None,
            inline_diagnostics_update: Task::ready(()),
            inline_diagnostics: Vec::new(),
            soft_wrap_mode_override,
            diagnostics_max_severity,
            hard_wrap: None,
            completion_provider: project
                .clone()
                .map(|project| Rc::new(project) as Rc<dyn completions::CompletionProvider>),
            semantics_provider: project
                .as_ref()
                .map(|project| Rc::new(project.downgrade()) as Rc<dyn SemanticsProvider>),

            project,
            blink_manager: blink_manager.clone(),
            cursor_motions: CursorMotionStates::default(),
            show_local_selections: true,
            show_horizontal_scrollbar: full_mode,
            minimap_visibility: MinimapVisibility::for_mode(&mode),
            offset_content: !matches!(mode, EditorMode::SingleLine),
            show_gutter: full_mode,
            search_results_hold: None,
            show_line_numbers: full_mode,
            disable_expand_excerpt_buttons: !full_mode,
            delegate_expand_excerpts: false,
            delegate_open_excerpts: false,
            side_card: None,
            inline_preview: None,
            enable_lsp_data: full_mode,
            needs_initial_data_update: full_mode,
            enable_runnables: full_mode,
            show_git_diff_gutter: None,
            show_code_actions: None,
            show_runnables: None,
            show_wrap_guides: None,
            show_indent_guides,
            buffers_with_disabled_indent_guides: FxHashSet::default(),
            highlight_order: 0,
            highlighted_rows: HashMap::default(),
            background_highlights: FxHashMap::default(),
            navigation_overlays: FxHashMap::default(),
            gutter_highlights: HashMap::default(),
            allow_git_diff_scrollbar_markers: false,
            scrollbar_marker_state: ScrollbarMarkerState::default(),
            active_indent_guides_state: ActiveIndentGuidesState::default(),
            nav_history: None,
            context_menu: RefCell::new(None),
            context_menu_options: None,
            mouse_context_menu: None,
            completion_tasks: Vec::new(),
            find_all_references_task_sources: Vec::new(),
            related_search: None,
            next_completion_id: 0,
            code_action_providers,
            code_actions_for_selection: CodeActionsForSelection::None,
            runnables_for_selection_toggle: Task::ready(()),
            quick_selection_highlight_task: None,
            debounced_selection_highlight_task: None,
            debounced_selection_highlight_complete: false,
            document_highlights_task: None,
            linked_editing_range_task: None,
            pending_rename: None,
            java_naming: None,
            searchable: !is_minimap,
            cursor_shape: CursorShape::Bar,
            cursor_offset_on_selection: false,
            autoindent_mode: Some(AutoindentMode::EachLine),
            collapse_matches: false,
            workspace: None,
            input_enabled: !is_minimap,
            expects_character_input: !is_minimap,
            use_modal_editing: full_mode,
            read_only: is_minimap,
            use_autoclose: true,
            use_auto_surround: true,
            use_selection_highlight: true,
            auto_replace_emoji_shortcode: false,
            jsx_tag_auto_close_enabled_in_any_buffer: false,

            hover_state: HoverState::default(),
            pending_mouse_down: None,
            prev_pressure_stage: None,
            hovered_link_state: None,

            inline_diagnostics_enabled: full_mode,
            diagnostics_enabled: full_mode,
            word_completions_enabled: full_mode,
            gutter_hovered: false,
            pixel_position_of_newest_cursor: None,
            last_bounds: None,
            last_position_map: None,
            last_right_margin: Pixels::ZERO,
            last_horizontal_scrollbar_visible: false,
            expect_bounds_change: None,
            gutter_dimensions: GutterDimensions::default(),
            style: None,

            next_editor_action_id: EditorActionId::default(),
            editor_actions: Rc::default(),

            show_completions_on_input_override: None,

            in_leading_whitespace: false,
            custom_context_menu: None,
            show_git_blame_gutter: false,
            blame: None,
            blame_subscription: None,

            gutter_hover_button: (None, None),
            gutter_copied_row: (None, None),
            hovered_diff_hunk_row: None,
            _subscriptions: if !is_minimap {
                {
                    vec![
                        cx.observe(&multi_buffer, Self::on_buffer_changed),
                        cx.subscribe_in(&multi_buffer, window, Self::on_buffer_event),
                        cx.observe_in(&display_map, window, Self::on_display_map_changed),
                        cx.observe(&blink_manager, |_, _, cx| cx.notify()),
                        observe_buffer_font_size_adjustment(cx, |_, cx| cx.notify()),
                    ]
                }
            } else {
                Vec::default()
            },
            runnables: RunnableData::new(),
            lsp_data_tasks: FxHashMap::default(),
            offscreen_lsp_data_tasks: FxHashMap::default(),
            colors: None,
            use_document_folding_ranges: false,
            import_creases: Vec::new(),
            fold_imports_when_parsed: false,
            inlay_hints: None,
            next_color_inlay_id: 0,
            post_scroll_update: Task::ready(()),
            linked_edit_ranges: linked_editing_ranges::LinkedEditingRanges::default(),
            in_project_search: false,
            previous_search_ranges: None,
            focused_block: None,
            next_scroll_position: NextScrollCursorCenterTopBottom::default(),
            addons: HashMap::default(),
            registered_buffers: FxHashMap::default(),
            _scroll_cursor_center_top_bottom_task: Task::ready(()),
            selection_mark_mode: false,
            toggle_fold_multiple_buffers: Task::ready(()),
            text_style_refinement: None,
            load_diff_task: None,
            diff_hunk_renderer: None,
            diff_hunk_action_target: None,
            minimap: None,
            minimap_rows: MinimapRowCache::default(),
            change_list: ChangeList::new(),
            mode,
            folding_newlines: Task::ready(()),
            lookup_key: None,
            occurrences: None,
            rename_review: None,
            usage_counts: UsageCounts::default(),
            select_next_options: None,
            on_local_selections_changed: None,
            suppress_selection_callback: false,
            applicable_language_settings: FxHashMap::default(),
            semantic_token_state: SemanticTokenState::new(),
            number_deleted_lines: false,
            refresh_matching_bracket_highlights_task: Task::ready(()),
            refresh_document_symbols_tasks: FxHashMap::default(),
            lsp_document_links: LspDocumentLinks::default(),
            lsp_document_symbols: FxHashMap::default(),
            spell_check,
        };

        if let Some(project) = editor.project.clone() {
            editor.load_diff_task = Some(
                editor.update_uncommitted_diff_for_buffer(&project, multi_buffer.read(cx).all_buffers(), cx).shared(),
            );
        }

        if is_minimap {
            return editor;
        }

        editor.applicable_language_settings = editor.fetch_applicable_language_settings(cx);

        editor._subscriptions.extend(project_subscriptions);

        editor._subscriptions.push(cx.subscribe_in(&cx.entity(), window, |editor, _, e: &EditorEvent, window, cx| {
            match e {
                EditorEvent::ScrollPositionChanged { local, .. } => {
                    if *local {
                        let snapshot = editor.snapshot(window, cx);
                        let new_anchor = editor.scroll_manager.native_anchor(&snapshot.display_snapshot, cx);
                        editor.update_restoration_data(cx, move |data| {
                            data.scroll_position = (new_anchor.top_row(snapshot.buffer_snapshot()), new_anchor.offset);
                        });
                    }
                    editor.update_data_on_scroll(true, window, cx);
                }
                EditorEvent::Edited { .. } => {
                    let display_map = editor.display_snapshot(cx);
                    let selections = editor.selections.all_adjusted_display(&display_map);
                    let pop_state = editor
                        .change_list
                        .last()
                        .map(|previous| {
                            previous.len() == selections.len()
                                && previous.iter().enumerate().all(|(ix, p)| {
                                    p.to_display_point(&display_map).row() == selections[ix].head().row()
                                })
                        })
                        .unwrap_or(false);
                    let new_positions = selections
                        .into_iter()
                        .map(|s| display_map.display_point_to_anchor(s.head(), Bias::Left))
                        .collect();
                    editor.change_list.push_to_change_list(pop_state, new_positions);
                }
                _ => (),
            }
        }));

        // skip adding the initial selection to selection history
        editor.selection_history.mode = SelectionHistoryMode::Skipping;
        editor.end_selection(window, cx);
        editor.selection_history.mode = SelectionHistoryMode::Normal;

        editor.scroll_manager.show_scrollbars(window, cx);
        jsx_tag_auto_close::refresh_enabled_in_any_buffer(&mut editor, &multi_buffer, cx);

        if full_mode {
            let should_auto_hide_scrollbars = cx.should_auto_hide_scrollbars();
            cx.set_global(ScrollbarAutoHide(should_auto_hide_scrollbars));

            editor.minimap = editor.create_minimap(window, cx);
            editor.colors = Some(LspColorData::new());
            editor.use_document_folding_ranges = true;
            editor.inlay_hints = Some(LspInlayHintData::new(INLAY_HINTS));

            if let Some(buffer) = multi_buffer.read(cx).as_singleton() {
                editor.register_buffer(buffer.read(cx).buffer_id(), cx);
            }
        }

        editor
    }

    pub fn display_snapshot(&self, cx: &mut App) -> DisplaySnapshot {
        self.display_map.update(cx, |map, cx| map.snapshot(cx))
    }

    pub fn deploy_mouse_context_menu(
        &mut self,
        position: gpui::Point<Pixels>,
        context_menu: Entity<ContextMenu>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mouse_context_menu =
            Some(MouseContextMenu::new(self, MenuPosition::PinnedToScreen(position), context_menu, window, cx));
    }

    pub fn key_context(&self, window: &mut Window, cx: &mut App) -> KeyContext {
        self.key_context_internal(window, cx)
    }

    fn key_context_internal(&self, window: &Window, cx: &mut App) -> KeyContext {
        let mut key_context = KeyContext::new_with_defaults();
        key_context.add("Editor");
        let mode = match self.mode {
            EditorMode::SingleLine => "single_line",
            EditorMode::AutoHeight { .. } => "auto_height",
            EditorMode::Minimap { .. } => "minimap",
            EditorMode::Full { .. } => "full",
        };

        key_context.set("mode", mode);
        if self.pending_rename.is_some() {
            key_context.add("renaming");
        }
        if self.rename_review.is_some() {
            key_context.add("rename_review");
        }

        if let Some(snippet_stack) = self.snippet_stack.last() {
            key_context.add("in_snippet");

            if snippet_stack.active_index > 0 {
                key_context.add("has_previous_tabstop");
            }

            if snippet_stack.active_index < snippet_stack.ranges.len().saturating_sub(1) {
                key_context.add("has_next_tabstop");
            }
        }

        match self.context_menu.borrow().as_ref() {
            Some(CodeContextMenu::Completions(menu)) if menu.visible() => {
                key_context.add("menu");
                key_context.add("showing_completions");
            }
            Some(CodeContextMenu::CodeActions(menu)) if menu.visible() => {
                key_context.add("menu");
                key_context.add("showing_code_actions")
            }
            _ => {}
        }

        if let Some(singleton_buffer) = self.buffer.read(cx).as_singleton() {
            if let Some(extension) = singleton_buffer
                .read(cx)
                .file()
                .and_then(|file| Some(file.full_path(cx).extension()?.to_string_lossy().to_lowercase()))
            {
                key_context.set("extension", extension);
            }
        } else {
            key_context.add("multibuffer");
        }

        if self.in_leading_whitespace {
            key_context.add("in_leading_whitespace");
        }

        if self.selection_mark_mode {
            key_context.add("selection_mode");
        }

        let disjoint = self.selections.disjoint_anchors();
        if disjoint.len() > 1 {
            key_context.add("multiple_selections");
        }
        if matches!(&self.mode, EditorMode::SingleLine | EditorMode::AutoHeight { .. })
            && let [selection] = disjoint
            && selection.start == selection.end
        {
            let snapshot = self.snapshot(window, cx);
            let snapshot = snapshot.buffer_snapshot();
            let caret_offset = selection.end.to_offset(snapshot);

            if caret_offset == MultiBufferOffset(0) {
                key_context.add("start_of_input");
            }

            if caret_offset == snapshot.len() {
                key_context.add("end_of_input");
            }
        }

        if self.has_any_expanded_diff_hunks(cx) {
            key_context.add("diffs_expanded");
        }

        if self.nav_history.as_ref().is_some_and(ItemNavHistory::is_preview_item) {
            key_context.add("in_preview");
        }

        key_context
    }

    pub const fn last_bounds(&self) -> Option<&Bounds<Pixels>> {
        self.last_bounds.as_ref()
    }

    pub(crate) const fn last_right_margin(&self) -> Pixels {
        self.last_right_margin
    }

    pub(crate) const fn last_horizontal_scrollbar_visible(&self) -> bool {
        self.last_horizontal_scrollbar_visible
    }

    pub fn working_directory(&self, cx: &App) -> Option<PathBuf> {
        if let Some(buffer) = self.buffer().read(cx).as_singleton()
            && let Some(file) = buffer.read(cx).file().and_then(|f| f.as_local())
            && let Some(dir) = file.abs_path(cx).parent()
        {
            return Some(dir.to_owned());
        }

        None
    }

    pub fn target_file_abs_path(&self, cx: &mut Context<Self>) -> Option<PathBuf> {
        self.active_buffer(cx).and_then(|buffer| {
            let buffer = buffer.read(cx);
            if let Some(project_path) = buffer.project_path(cx) {
                let project = self.project()?.read(cx);
                project.absolute_path(&project_path, cx)
            } else {
                buffer.file().and_then(|file| file.as_local().map(|file| file.abs_path(cx)))
            }
        })
    }

    /// Names a new file next to the one open in the editor, or in the project's root when that
    /// one isn't part of the project. Without a project folder it opens an untitled file.
    pub fn new_file(
        workspace: &mut Workspace,
        _: &workspace::NewFile,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let project = workspace.project().clone();
        let folders: Vec<WorktreeId> = project
            .read(cx)
            .visible_worktrees(cx)
            .map(|worktree| worktree.read(cx))
            .filter(|worktree| worktree.library_name().is_none() && worktree.root_dir().is_some())
            .map(|worktree| worktree.id())
            .collect();
        let open_file = workspace.active_pane().read(cx).active_item().and_then(|item| item.project_path(cx));
        let directory = new_file_directory(open_file, &folders)
            .and_then(|directory| project.read(cx).entry_for_path(&directory, cx).map(|entry| entry.id));
        match directory {
            Some(directory) => project.update(cx, |_, cx| cx.emit(project::Event::NewFileInDirectory(directory))),
            None => Self::new_untitled_file(workspace, window, cx),
        }
    }

    fn new_untitled_file(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        Self::new_in_workspace(workspace, window, cx).detach_and_prompt_err(
            "Failed to create buffer",
            window,
            cx,
            |_| None,
        );
    }

    pub fn new_in_workspace(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Task<Result<Entity<Editor>>> {
        let project = workspace.project().clone();
        let create = project.update(cx, |project, cx| project.create_buffer(None, true, cx));

        cx.spawn_in(window, async move |workspace, cx| {
            let buffer = create.await?;
            workspace.update_in(cx, |workspace, window, cx| {
                let editor = cx.new(|cx| Editor::for_buffer(buffer, Some(project.clone()), window, cx));
                workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
                editor
            })
        })
    }

    fn new_file_vertical(
        workspace: &mut Workspace,
        _: &workspace::NewFileSplitVertical,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        Self::new_file_in_direction(workspace, SplitDirection::Right, window, cx)
    }

    fn new_file_horizontal(
        workspace: &mut Workspace,
        _: &workspace::NewFileSplitHorizontal,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        Self::new_file_in_direction(workspace, SplitDirection::Down, window, cx)
    }

    fn new_file_split(
        workspace: &mut Workspace,
        action: &workspace::NewFileSplit,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        Self::new_file_in_direction(workspace, action.0, window, cx)
    }

    fn new_file_in_direction(
        workspace: &Workspace,
        direction: SplitDirection,
        window: &Window,
        cx: &mut Context<Workspace>,
    ) {
        let project = workspace.project().clone();
        let create = project.update(cx, |project, cx| project.create_buffer(None, true, cx));

        cx.spawn_in(window, async move |workspace, cx| {
            let buffer = create.await?;
            workspace.update_in(cx, move |workspace, window, cx| {
                workspace.split_item(
                    direction,
                    Box::new(cx.new(|cx| Editor::for_buffer(buffer, Some(project.clone()), window, cx))),
                    window,
                    cx,
                )
            })?;
            anyhow::Ok(())
        })
        .detach_and_prompt_err("Failed to create buffer", window, cx, |_| None);
    }

    pub const fn buffer(&self) -> &Entity<MultiBuffer> {
        &self.buffer
    }

    pub const fn project(&self) -> Option<&Entity<Project>> {
        self.project.as_ref()
    }

    pub fn workspace(&self) -> Option<Entity<Workspace>> {
        self.workspace.as_ref()?.upgrade()
    }

    /// Detaches a task and shows an error notification in the workspace if available,
    /// otherwise just logs the error.
    pub fn detach_and_notify_err<R, E>(&self, task: Task<Result<R, E>>, window: &mut Window, cx: &mut App)
    where
        E: Debug + fmt::Display + 'static,
        R: 'static,
    {
        if let Some(workspace) = self.workspace() {
            task.detach_and_notify_err(workspace.downgrade(), window, cx);
        } else {
            task.detach_and_log_err(cx);
        }
    }

    pub fn title<'a>(&self, cx: &'a App) -> Cow<'a, str> {
        self.buffer().read(cx).title(cx)
    }

    pub fn snapshot(&self, window: &Window, cx: &mut App) -> EditorSnapshot {
        let git_blame_gutter_max_author_length = self
            .render_git_blame_gutter(cx)
            .then(|| {
                if let Some(blame) = self.blame.as_ref() {
                    let max_author_length = blame.update(cx, |blame, cx| blame.max_author_length(cx));
                    Some(max_author_length)
                } else {
                    None
                }
            })
            .flatten();

        let display_snapshot = self.display_map.update(cx, |map, cx| map.snapshot(cx));

        EditorSnapshot {
            mode: self.mode.clone(),
            show_gutter: self.show_gutter,
            offset_content: self.offset_content,
            sticky_line_number_digits: self.search_results_hold.map_or(0, |hold| hold.min_line_number_digits),
            show_line_numbers: self.show_line_numbers,
            number_deleted_lines: self.number_deleted_lines,
            show_git_diff_gutter: self.show_git_diff_gutter,
            show_code_actions: self.show_code_actions,
            show_runnables: self.show_runnables,
            git_blame_gutter_max_author_length,
            relation_slots: self.relation_slots(cx),
            scroll_anchor: self.scroll_manager.shared_scroll_anchor(cx),
            display_snapshot,
            placeholder_display_snapshot: self
                .placeholder_display_map
                .as_ref()
                .map(|display_map| display_map.update(cx, |map, cx| map.snapshot(cx))),
            is_focused: self.focus_handle.is_focused(window),
            gutter_hovered: self.gutter_hovered,
        }
    }

    pub fn language_at<T: ToOffset>(&self, point: T, cx: &App) -> Option<Arc<Language>> {
        self.buffer.read(cx).language_at(point, cx)
    }

    pub fn file_at<T: ToOffset>(&self, point: T, cx: &App) -> Option<Arc<dyn language::File>> {
        self.buffer.read(cx).read(cx).file_at(point).cloned()
    }

    pub fn active_buffer(&self, cx: &App) -> Option<Entity<Buffer>> {
        let multibuffer = self.buffer.read(cx);
        let snapshot = multibuffer.snapshot(cx);
        let (anchor, _) = snapshot.anchor_to_buffer_anchor(self.selections.newest_anchor().head())?;
        multibuffer.buffer(anchor.buffer_id)
    }

    pub const fn mode(&self) -> &EditorMode {
        &self.mode
    }

    pub fn set_mode(&mut self, mode: EditorMode) {
        self.mode = mode;
    }

    pub const fn set_in_project_search(&mut self, in_project_search: bool) {
        self.in_project_search = in_project_search;
    }

    pub fn set_search_results_status(&mut self, status: SearchResultsStatus, cx: &mut Context<Self>) {
        let hold = self.search_results_hold.get_or_insert_default();
        let previous = mem::replace(&mut hold.status, status);
        let results_became_current = previous.results_stale && !status.results_stale;
        let search_settled = previous.pending && !status.pending;
        let allow_shrink = !status.results_stale
            && (self.buffer.read(cx).read(cx).is_empty()
                || status.query_confirmed && (results_became_current || search_settled));
        self.fit_gutter_line_number_width(allow_shrink, cx);
        if previous != status {
            cx.notify();
        }
    }

    /// Shrinks the sticky gutter width down to fit the current content and keeps latching from
    /// there, so a settled search snaps to its real width instead of staying stuck at the widest
    /// line number seen mid-typing.
    fn fit_gutter_line_number_width(&mut self, allow_shrink: bool, cx: &mut Context<Self>) {
        let Some(hold) = &mut self.search_results_hold else {
            return;
        };
        let digits = {
            let snapshot = self.buffer.read(cx).read(cx);
            if snapshot.is_empty() { 0 } else { (snapshot.widest_line_number().max(1).ilog10() + 1) as usize }
        };
        if hold.min_line_number_digits < digits || allow_shrink && hold.min_line_number_digits != digits {
            hold.min_line_number_digits = digits;
            cx.notify();
        }
    }

    fn frozen_scroll_range(
        &mut self,
        is_rewrapping: bool,
        current_range: Size<Pixels>,
        current_editor_width: Pixels,
        current_editor_bounds_size: Size<Pixels>,
    ) -> Option<SettledScrollRange> {
        let hold = self.search_results_hold.as_mut()?;
        let current = SettledScrollRange {
            range: current_range,
            editor_width: current_editor_width,
            editor_bounds_size: current_editor_bounds_size,
        };
        if !hold.status.pending && !is_rewrapping {
            hold.settled_scroll_range = Some(current);
            return None;
        }
        let settled = hold.settled_scroll_range.get_or_insert(current);
        if settled.editor_bounds_size != current_editor_bounds_size {
            *settled = current;
        }
        Some(*settled)
    }

    pub fn set_custom_context_menu(
        &mut self,
        f: impl 'static + Fn(&mut Self, DisplayPoint, &mut Window, &mut Context<Self>) -> Option<Entity<ui::ContextMenu>>,
    ) {
        self.custom_context_menu = Some(Box::new(f))
    }

    pub fn semantics_provider(&self) -> Option<Rc<dyn SemanticsProvider>> {
        self.semantics_provider.clone()
    }

    pub fn set_semantics_provider(&mut self, provider: Option<Rc<dyn SemanticsProvider>>) {
        self.semantics_provider = provider;
    }

    pub fn placeholder_text(&self, cx: &mut App) -> Option<String> {
        self.placeholder_display_map
            .as_ref()
            .map(|display_map| display_map.update(cx, |map, cx| map.snapshot(cx)).text())
    }

    pub fn set_placeholder_text(&mut self, placeholder_text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let multibuffer = cx.new(|cx| MultiBuffer::singleton(cx.new(|cx| Buffer::local(placeholder_text, cx)), cx));

        let style = window.text_style();

        self.placeholder_display_map = Some(cx.new(|cx| {
            DisplayMap::new(
                multibuffer,
                style.font(),
                style.font_size.to_pixels(window.rem_size()),
                None,
                FILE_HEADER_HEIGHT,
                MULTI_BUFFER_EXCERPT_HEADER_HEIGHT,
                FoldPlaceholder::default(),
                DiagnosticSeverity::Off,
                cx,
            )
        }));
        cx.notify();
    }

    pub fn set_cursor_shape(&mut self, cursor_shape: CursorShape, cx: &mut Context<Self>) {
        self.cursor_shape = cursor_shape;

        // Disrupt blink for immediate user feedback that the cursor shape has changed
        self.blink_manager.update(cx, BlinkManager::show_cursor);

        cx.notify();
    }

    pub fn show_cursor(&mut self, cx: &mut Context<Self>) {
        self.blink_manager.update(cx, BlinkManager::show_cursor);
    }

    pub const fn cursor_shape(&self) -> CursorShape {
        self.cursor_shape
    }

    pub const fn set_cursor_offset_on_selection(&mut self, set_cursor_offset_on_selection: bool) {
        self.cursor_offset_on_selection = set_cursor_offset_on_selection;
    }

    /// Returns the anchor to use as the rename target for a selection.
    ///
    /// In selection-based modes, like vim's visual mode and helix, the rendered
    /// block cursor sits one position to the left of the selection's head,
    /// since the head is the exclusive end of a forward selection. Using the
    /// head
    /// directly would place the rename one character past the symbol, for
    /// example, trailing whitespace, so for a non-empty forward selection we
    /// shift one point left to land back on the symbol under the cursor.
    fn rename_target_anchor(&self, selection: &Selection<Anchor>, cx: &mut App) -> Anchor {
        let head = selection.head();

        if self.cursor_offset_on_selection && !selection.reversed && selection.start != selection.end {
            let display_map = self.display_snapshot(cx);
            let display_head = head.to_display_point(&display_map);

            if display_head.column() > 0 {
                return display_map.display_point_to_anchor(movement::left(&display_map, display_head), Bias::Left);
            }
        }
        head
    }

    pub fn range_for_match<T: marker::Copy>(&self, range: &Range<T>) -> Range<T> {
        if self.collapse_matches {
            return range.start..range.start;
        }
        range.clone()
    }

    pub fn clip_at_line_ends(&mut self, cx: &mut Context<Self>) -> bool {
        self.display_map.read(cx).clip_at_line_ends
    }

    pub fn capability(&self, cx: &App) -> Capability {
        if self.read_only { Capability::ReadOnly } else { self.buffer.read(cx).capability() }
    }

    pub fn read_only(&self, cx: &App) -> bool {
        self.read_only || self.buffer.read(cx).read_only()
    }

    pub const fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    pub const fn set_use_selection_highlight(&mut self, highlight: bool) {
        self.use_selection_highlight = highlight;
    }

    pub const fn set_use_modal_editing(&mut self, to: bool) {
        self.use_modal_editing = to;
    }

    pub const fn use_modal_editing(&self) -> bool {
        self.use_modal_editing
    }

    /// Inserted text is normalized to LF line endings before being applied.
    /// Normalize before measuring inserted text for post-edit offsets.
    pub fn edit<I, S, T>(&mut self, edits: I, cx: &mut Context<Self>)
    where
        I: IntoIterator<Item = (Range<S>, T)>,
        S: ToOffset,
        T: Into<Arc<str>>,
    {
        if self.read_only(cx) {
            return;
        }

        self.buffer.update(cx, |buffer, cx| buffer.edit(edits, None, cx));
    }

    pub fn edit_with_autoindent<I, S, T>(&mut self, edits: I, cx: &mut Context<Self>)
    where
        I: IntoIterator<Item = (Range<S>, T)>,
        S: ToOffset,
        T: Into<Arc<str>>,
    {
        if self.read_only(cx) {
            return;
        }

        self.buffer.update(cx, |buffer, cx| buffer.edit(edits, self.autoindent_mode.clone(), cx));
    }

    pub fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        self.selection_mark_mode = false;

        if self.related_search.take().is_some() || self.end_naming(false, window, cx) {
            return;
        }
        if self.dismiss_menus_and_popups(true, window, cx) {
            cx.notify();
            return;
        }
        if self.clear_expanded_diff_hunks(cx) {
            cx.notify();
            return;
        }
        if self.show_git_blame_gutter && !self.blame.as_ref().is_some_and(|blame| blame.read(cx).is_static()) {
            self.show_git_blame_gutter = false;
            cx.notify();
            return;
        }

        let cancelling_group =
            self.selections.pending_anchor().is_none() && self.selections.disjoint_anchors().len() > 1;
        if self.mode.is_full() && self.change_selections(SelectionEffects::default(), window, cx, |s| s.try_cancel()) {
            if cancelling_group {
                self.add_selections_state = None;
            }
            cx.notify();
            return;
        }

        cx.propagate();
    }

    pub fn dismiss_menus_and_popups(
        &mut self,
        _is_user_requested: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut dismissed = false;

        dismissed |= self.take_rename(false, window, cx).is_some();
        dismissed |= hide_hover(self, cx);
        dismissed |= self.hide_context_menu(cx).is_some();
        dismissed |= self.mouse_context_menu.take().is_some();
        dismissed |= self.snippet_stack.pop().is_some();

        if self.mode.is_full() && self.has_active_diagnostic_group() {
            self.dismiss_diagnostics(cx);
            dismissed = true;
        }

        dismissed
    }

    fn open_transaction_for_hidden_buffers(
        workspace: Entity<Workspace>,
        transaction: ProjectTransaction,
        title: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if transaction.0.is_empty() {
            return;
        }

        let edited_buffers_already_open = {
            let other_editors: Vec<Entity<Editor>> = workspace
                .read(cx)
                .panes()
                .iter()
                .flat_map(|pane| pane.read(cx).items_of_type::<Editor>())
                .filter(|editor| editor.entity_id() != cx.entity_id())
                .collect();

            transaction.0.keys().all(|buffer| {
                other_editors.iter().any(|editor| {
                    let multi_buffer = editor.read(cx).buffer();
                    multi_buffer.read(cx).is_singleton()
                        && multi_buffer
                            .read(cx)
                            .as_singleton()
                            .is_some_and(|singleton| singleton.entity_id() == buffer.entity_id())
                })
            })
        };
        if !edited_buffers_already_open {
            let workspace = workspace.downgrade();
            cx.defer_in(window, move |_, window, cx| {
                cx.spawn_in(window, async move |editor, cx| {
                    Self::open_project_transaction(&editor, workspace, transaction, title, cx).await.ok()
                })
                .detach();
            });
        }
    }

    pub async fn open_project_transaction(
        editor: &WeakEntity<Editor>,
        workspace: WeakEntity<Workspace>,
        transaction: ProjectTransaction,
        title: String,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let mut entries = transaction.0.into_iter().collect::<Vec<_>>();
        cx.update(|_, cx| {
            entries.sort_unstable_by_key(|(buffer, _)| buffer.read(cx).file().map(|f| f.path().clone()));
        })?;
        if entries.is_empty() {
            return Ok(());
        }

        // If the project transaction's edits are all contained within this editor, then
        // avoid opening a new editor to display them.

        if let [(buffer, transaction)] = &*entries {
            let cursor_excerpt = editor.update(cx, |editor, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let head = editor.selections.newest_anchor().head();
                let (buffer_snapshot, excerpt_range) = snapshot.excerpt_containing(head..head)?;
                if buffer_snapshot.buffer_id() != buffer.read(cx).buffer_id() {
                    return None;
                }
                Some(excerpt_range)
            })?;

            if let Some(excerpt_range) = cursor_excerpt {
                let all_edits_within_excerpt = buffer.read_with(cx, |buffer, _| {
                    let excerpt_range = excerpt_range.context.to_offset(buffer);
                    buffer
                        .edited_ranges_for_transaction::<usize>(transaction)
                        .all(|range| excerpt_range.start <= range.start && excerpt_range.end >= range.end)
                });

                if all_edits_within_excerpt {
                    return Ok(());
                }
            }
        }

        let mut ranges_to_highlight = Vec::new();
        let excerpt_buffer = cx.new(|cx| {
            let mut multibuffer = MultiBuffer::new(Capability::ReadWrite).with_title(title);
            for (buffer_handle, transaction) in &entries {
                let edited_ranges =
                    buffer_handle.read(cx).edited_ranges_for_transaction::<Point>(transaction).collect::<Vec<_>>();
                multibuffer.set_excerpts_for_path(
                    PathKey::for_buffer(buffer_handle, cx),
                    buffer_handle.clone(),
                    edited_ranges.clone(),
                    EXCERPT_CONTEXT_LINES,
                    cx,
                );
                let snapshot = multibuffer.snapshot(cx);
                let buffer_snapshot = buffer_handle.read(cx).snapshot();
                ranges_to_highlight.extend(edited_ranges.into_iter().filter_map(|range| {
                    let text_range = buffer_snapshot.anchor_range_inside(range);
                    let start = snapshot.anchor_in_buffer(text_range.start)?;
                    let end = snapshot.anchor_in_buffer(text_range.end)?;
                    Some(start..end)
                }));
            }
            multibuffer.push_transaction(entries.iter().map(|(b, t)| (b, t)), cx);
            multibuffer
        });

        workspace.update_in(cx, |workspace, window, cx| {
            let project = workspace.project().clone();
            let editor = cx.new(|cx| Editor::for_multibuffer(excerpt_buffer, Some(project), window, cx));
            workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
            editor.update(cx, |editor, cx| {
                editor.highlight_background(
                    HighlightKey::Editor,
                    &ranges_to_highlight,
                    |_, theme| theme.colors().editor_highlighted_line_background,
                    cx,
                );
            });
        })?;

        Ok(())
    }

    pub const fn has_mouse_context_menu(&self) -> bool {
        self.mouse_context_menu.is_some()
    }

    pub(crate) fn refresh_document_highlights(&mut self, cx: &mut Context<Self>) -> Option<()> {
        if self.pending_rename.is_some() {
            return None;
        }
        // While buffer search shows results, only the matches are highlighted.
        if self.has_background_highlights(HighlightKey::BufferSearchHighlights) || self.occurrences.is_some() {
            self.document_highlights_task.take();
            self.clear_background_highlights(HighlightKey::DocumentHighlightRead, cx);
            self.clear_background_highlights(HighlightKey::DocumentHighlightWrite, cx);
            return None;
        }
        // Multibuffers (search / references results) already highlight their matches;
        // symbol occurrence highlights on top of those are just noise.
        if !self.buffer.read(cx).is_singleton() {
            return None;
        }

        let provider = self.semantics_provider.clone()?;
        let buffer = self.buffer.read(cx);
        let newest_selection = *self.selections.newest_anchor();
        let cursor_position = newest_selection.head();
        let (cursor_buffer, cursor_buffer_position) = buffer.text_anchor_for_position(cursor_position, cx)?;
        let (tail_buffer, tail_buffer_position) = buffer.text_anchor_for_position(newest_selection.tail(), cx)?;
        if cursor_buffer != tail_buffer {
            return None;
        }

        let snapshot = cursor_buffer.read(cx).snapshot();
        let word_ranges = cx.background_spawn(async move {
            // this might look odd to put on the background thread, but
            // `surrounding_word` can be quite expensive as it calls into
            // tree-sitter language scopes
            let (start_word_range, _) = snapshot.surrounding_word(cursor_buffer_position, None);
            let (end_word_range, _) = snapshot.surrounding_word(tail_buffer_position, None);
            (start_word_range, end_word_range)
        });

        self.document_highlights_task = Some(cx.spawn(async move |this, cx| {
            let (start_word_range, end_word_range) = word_ranges.await;
            if start_word_range != end_word_range {
                this.update(cx, |this, cx| {
                    this.document_highlights_task.take();
                    this.clear_background_highlights(HighlightKey::DocumentHighlightRead, cx);
                    this.clear_background_highlights(HighlightKey::DocumentHighlightWrite, cx);
                })
                .ok();
                return;
            }
            cx.background_executor().timer(LSP_HIGHLIGHT_DEBOUNCE).await;

            let highlights = if let Some(highlights) =
                cx.update(|cx| provider.document_highlights(&cursor_buffer, cursor_buffer_position, cx))
            {
                highlights.await.log_err()
            } else {
                None
            };

            if let Some(highlights) = highlights {
                this.update(cx, |this, cx| {
                    if this.pending_rename.is_some()
                        || this.has_background_highlights(HighlightKey::BufferSearchHighlights)
                    {
                        return;
                    }

                    let buffer = this.buffer.read(cx);
                    if buffer
                        .text_anchor_for_position(cursor_position, cx)
                        .is_none_or(|(buffer, _)| buffer != cursor_buffer)
                    {
                        return;
                    }

                    let mut write_ranges = Vec::new();
                    let mut read_ranges = Vec::new();
                    let multibuffer_snapshot = buffer.snapshot(cx);
                    for highlight in highlights {
                        for range in multibuffer_snapshot.buffer_range_to_excerpt_ranges(highlight.range) {
                            if highlight.kind == lsp::DocumentHighlightKind::WRITE {
                                write_ranges.push(range);
                            } else {
                                read_ranges.push(range);
                            }
                        }
                    }

                    this.highlight_background(
                        HighlightKey::DocumentHighlightRead,
                        &read_ranges,
                        |_, theme| theme.colors().editor_document_highlight_read_background,
                        cx,
                    );
                    this.highlight_background(
                        HighlightKey::DocumentHighlightWrite,
                        &write_ranges,
                        |_, theme| theme.colors().editor_document_highlight_write_background,
                        cx,
                    );
                    cx.notify();
                })
                .log_err();
            }
        }));
        None
    }

    fn refresh_document_highlights_for_server(&mut self, server_id: Option<LanguageServerId>, cx: &mut Context<Self>) {
        let server_relevant = server_id.is_none_or(|server_id| {
            let Some(project) = self.project.as_ref() else {
                return false;
            };
            let cursor_position = self.selections.newest_anchor().head();
            self.buffer.read(cx).text_anchor_for_position(cursor_position, cx).is_some_and(|(cursor_buffer, _)| {
                project
                    .read(cx)
                    .lsp_store()
                    .read(cx)
                    .relevant_server_ids_for_capability_check(&cursor_buffer, cx)
                    .contains(&server_id)
            })
        });
        if server_relevant {
            self.refresh_document_highlights(cx);
        }
    }

    fn prepare_highlight_query_from_selection(
        &self,
        snapshot: &DisplaySnapshot,
        cx: &mut Context<Editor>,
    ) -> Option<(String, Range<Anchor>)> {
        if matches!(self.mode, EditorMode::SingleLine) {
            return None;
        }
        if !self.use_selection_highlight {
            return None;
        }
        // Same as document highlights: no occurrence highlights in multibuffers.
        if !self.buffer.read(cx).is_singleton() {
            return None;
        }
        // LSP document highlights take precedence; selected-text highlights are only a
        // fallback for files without a server that provides them (both at once is noise).
        if let Some(provider) = self.semantics_provider.clone()
            && let Some(buffer) = self.buffer.read(cx).as_singleton()
            && provider.supports_document_highlights(&buffer, cx)
        {
            return None;
        }
        // Same as document highlights: while buffer search shows results, only the matches
        // are highlighted (a literal selection highlight would also mark non-matches, e.g.
        // mid-line occurrences for `^something`).
        if self.has_background_highlights(HighlightKey::BufferSearchHighlights) || self.occurrences.is_some() {
            return None;
        }
        if self.selections.count() != 1 || self.selections.line_mode() {
            return None;
        }
        let selection = self.selections.newest::<Point>(snapshot);
        // If the selection spans multiple rows OR it is empty
        if selection.start.row != selection.end.row || selection.start.column == selection.end.column {
            return None;
        }
        let selection_anchor_range = selection.range().to_anchors(snapshot.buffer_snapshot());
        let query = snapshot.buffer_snapshot().text_for_range(selection_anchor_range.clone()).collect::<String>();
        if query.trim().is_empty() {
            return None;
        }
        Some((query, selection_anchor_range))
    }

    fn update_selection_occurrence_highlights(
        &self,
        multi_buffer_snapshot: MultiBufferSnapshot,
        query_text: String,
        query_range: Range<Anchor>,
        multi_buffer_range_to_query: Range<Point>,
        use_debounce: bool,
        window: &Window,
        cx: &Context<Editor>,
    ) -> Task<()> {
        cx.spawn_in(window, async move |editor, cx| {
            if use_debounce {
                cx.background_executor().timer(SELECTION_HIGHLIGHT_DEBOUNCE_TIMEOUT).await;
            }
            let match_task = cx.background_spawn(async move {
                let buffer_ranges = multi_buffer_snapshot
                    .range_to_buffer_ranges(multi_buffer_range_to_query.start..multi_buffer_range_to_query.end)
                    .into_iter()
                    .filter(|(_, excerpt_visible_range, _)| !excerpt_visible_range.is_empty());
                let mut match_ranges = Vec::new();
                let Ok(regex) = SearchQuery::text(
                    query_text,
                    false,
                    false,
                    false,
                    PathMatcher::default(),
                    PathMatcher::default(),
                    false,
                    None,
                ) else {
                    return Vec::default();
                };
                let query_range = query_range.to_anchors(&multi_buffer_snapshot);
                for (buffer_snapshot, search_range, _) in buffer_ranges {
                    match_ranges.extend(
                        regex
                            .search(buffer_snapshot, Some(search_range.start.0..search_range.end.0))
                            .await
                            .into_iter()
                            .filter_map(|match_range| {
                                let match_start = buffer_snapshot.anchor_after(search_range.start + match_range.start);
                                let match_end = buffer_snapshot.anchor_before(search_range.start + match_range.end);
                                {
                                    let range = multi_buffer_snapshot.anchor_in_buffer(match_start)?
                                        ..multi_buffer_snapshot.anchor_in_buffer(match_end)?;
                                    Some(range).filter(|match_anchor_range| match_anchor_range != &query_range)
                                }
                            }),
                    );
                }
                match_ranges
            });
            let match_ranges = match_task.await;
            editor
                .update_in(cx, |editor, _, cx| {
                    if use_debounce {
                        editor.clear_background_highlights(HighlightKey::SelectedTextHighlight, cx);
                        editor.debounced_selection_highlight_complete = true;
                    } else if editor.debounced_selection_highlight_complete {
                        return;
                    }
                    if !match_ranges.is_empty() {
                        editor.highlight_background(
                            HighlightKey::SelectedTextHighlight,
                            &match_ranges,
                            |_, theme| theme.colors().editor_document_highlight_bracket_background,
                            cx,
                        )
                    }
                })
                .log_err();
        })
    }

    pub(crate) fn refresh_selected_text_highlights(
        &mut self,
        snapshot: &DisplaySnapshot,
        on_buffer_edit: bool,
        window: &Window,
        cx: &mut Context<Editor>,
    ) {
        let Some((query_text, query_range)) = self.prepare_highlight_query_from_selection(snapshot, cx) else {
            self.clear_background_highlights(HighlightKey::SelectedTextHighlight, cx);
            self.quick_selection_highlight_task.take();
            self.debounced_selection_highlight_task.take();
            self.debounced_selection_highlight_complete = false;
            return;
        };
        let display_snapshot = self.display_map.update(cx, |map, cx| map.snapshot(cx));
        let multi_buffer_snapshot = self.buffer().read(cx).snapshot(cx);
        let query_changed = self
            .quick_selection_highlight_task
            .as_ref()
            .is_none_or(|(prev_anchor_range, _)| prev_anchor_range != &query_range);
        if query_changed {
            self.debounced_selection_highlight_complete = false;
        }
        if on_buffer_edit || query_changed {
            self.quick_selection_highlight_task = Some((
                query_range.clone(),
                self.update_selection_occurrence_highlights(
                    snapshot.buffer.clone(),
                    query_text.clone(),
                    query_range.clone(),
                    self.multi_buffer_visible_range(&display_snapshot, cx),
                    false,
                    window,
                    cx,
                ),
            ));
        }
        if on_buffer_edit
            || self
                .debounced_selection_highlight_task
                .as_ref()
                .is_none_or(|(prev_anchor_range, _)| prev_anchor_range != &query_range)
        {
            let multi_buffer_start =
                multi_buffer_snapshot.anchor_before(MultiBufferOffset(0)).to_point(&multi_buffer_snapshot);
            let multi_buffer_end =
                multi_buffer_snapshot.anchor_after(multi_buffer_snapshot.len()).to_point(&multi_buffer_snapshot);
            let multi_buffer_full_range = multi_buffer_start..multi_buffer_end;
            self.debounced_selection_highlight_task = Some((
                query_range.clone(),
                self.update_selection_occurrence_highlights(
                    snapshot.buffer.clone(),
                    query_text,
                    query_range,
                    multi_buffer_full_range,
                    true,
                    window,
                    cx,
                ),
            ));
        }
    }

    pub fn multi_buffer_visible_range(&self, display_snapshot: &DisplaySnapshot, cx: &App) -> Range<Point> {
        let visible_start = self
            .scroll_manager
            .native_anchor(display_snapshot, cx)
            .anchor
            .to_point(display_snapshot.buffer_snapshot())
            .to_display_point(display_snapshot);

        let mut target_end = visible_start;
        *target_end.row_mut() += self.visible_line_count().unwrap_or(0.).ceil() as u32;

        visible_start.to_point(display_snapshot)
            ..display_snapshot.clip_point(target_end, Bias::Right).to_point(display_snapshot)
    }

    fn handle_modifiers_changed(
        &mut self,
        modifiers: Modifiers,
        position_map: &PositionMap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_selection_mode(&modifiers, position_map, window, cx);

        let mouse_position = window.mouse_position();
        if !position_map.text_hitbox.is_hovered(window) {
            if self.gutter_hover_button.0.is_some() {
                cx.notify();
            }
            return;
        }

        self.update_hovered_link(
            position_map.point_for_position(mouse_position),
            position_map.inlay_hint_glyph_for_position(mouse_position),
            Some(mouse_position),
            &position_map.snapshot,
            modifiers,
            window,
            cx,
        )
    }

    /// Columnar selection mode for a mouse gesture: shift+cmd/ctrl selects from the mouse,
    /// shift+alt extends from the current selection.
    const fn columnar_selection_mode(modifiers: &Modifiers) -> Option<ColumnarMode> {
        if modifiers.shift && modifiers.number_of_modifiers() == 2 {
            if modifiers.secondary() {
                Some(ColumnarMode::FromMouse)
            } else if modifiers.alt {
                Some(ColumnarMode::FromSelection)
            } else {
                None
            }
        } else {
            None
        }
    }

    fn update_selection_mode(
        &mut self,
        modifiers: &Modifiers,
        position_map: &PositionMap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mode) = Self::columnar_selection_mode(modifiers) else {
            return;
        };
        if self.selections.pending_anchor().is_none() {
            return;
        }

        let mouse_position = window.mouse_position();
        let point_for_position = position_map.point_for_position(mouse_position);
        let position = point_for_position.previous_valid;

        self.select(
            SelectPhase::BeginColumnar {
                position,
                reset: false,
                mode,
                goal_column: point_for_position.exact_unclipped.column(),
            },
            window,
            cx,
        );
    }

    fn active_run_indicators(
        &self,
        range: Range<DisplayRow>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> FxHashSet<DisplayRow> {
        let snapshot = self.snapshot(window, cx);

        let offset_range_start = snapshot.display_point_to_point(DisplayPoint::new(range.start, 0), Bias::Left);

        let offset_range_end = snapshot.display_point_to_point(DisplayPoint::new(range.end, 0), Bias::Right);

        self.runnables
            .all_runnables()
            .filter_map(|tasks| {
                let multibuffer_point = tasks.offset.to_point(snapshot.buffer_snapshot());
                if multibuffer_point < offset_range_start || multibuffer_point > offset_range_end {
                    return None;
                }
                let multibuffer_row = MultiBufferRow(multibuffer_point.row);
                let buffer_folded = snapshot
                    .buffer_snapshot()
                    .buffer_line_for_row(multibuffer_row)
                    .map(|(buffer_snapshot, _)| buffer_snapshot.buffer_id())
                    .map(|buffer_id| self.is_buffer_folded(buffer_id, cx))
                    .unwrap_or(false);
                if buffer_folded {
                    return None;
                }

                if snapshot.is_line_folded(multibuffer_row) {
                    // Skip folded indicators, unless it's the starting line of a fold.
                    if multibuffer_row
                        .0
                        .checked_sub(1)
                        .is_some_and(|previous_row| snapshot.is_line_folded(MultiBufferRow(previous_row)))
                    {
                        return None;
                    }
                }

                let display_row = multibuffer_point.to_display_point(&snapshot).row();
                Some(display_row)
            })
            .collect()
    }

    fn render_gutter_hover_button(&self, row: DisplayRow, cx: &Context<Self>) -> IconButton {
        let (icon, color, tooltip) = if self.gutter_copied_row.0 == Some(row) {
            (IconName::Check, Color::Success, "Copied!")
        } else {
            (IconName::Bookmark, Color::Info, "Copy File Location")
        };
        IconButton::new(("copy_file_location_button", row.0 as usize), icon)
            .icon_size(IconSize::XSmall)
            .size(ui::ButtonSize::None)
            .icon_color(color)
            .style(ButtonStyle::Transparent)
            .on_click(cx.listener(move |editor, _: &ClickEvent, _window, cx| {
                editor.copy_file_location_at_row(row, cx);
            }))
            .tooltip(Tooltip::text(tooltip))
    }

    fn gutter_context_menu(
        &self,
        display_row: DisplayRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ContextMenu> {
        let weak_editor = cx.weak_entity();
        let focus_handle = self.focus_handle(cx);

        let snapshot = self.display_snapshot(cx);
        let row_start = display_row.as_display_point().to_point(&snapshot);
        let buffer_id =
            snapshot.buffer_snapshot().point_to_buffer_point(row_start).map(|(buffer, _)| buffer.buffer_id());
        let (annotations_label, can_annotate) = self.annotations_menu_item(buffer_id, cx);

        let clear_runnable_task_status =
            self.runnable_task_key_for_display_row(display_row, window, cx).filter(|(buffer_id, buffer_row)| {
                matches!(
                    self.runnable_task_status(*buffer_id, *buffer_row),
                    Some(RunnableTaskStatus::Passed | RunnableTaskStatus::Failed)
                )
            });

        ContextMenu::build(window, cx, |menu, _, _cx| {
            menu.on_blur_subscription(Subscription::new(|| {}))
                .context(focus_handle)
                .when_some(clear_runnable_task_status, |this, (buffer_id, buffer_row)| {
                    this.entry("Clear Run Status", None, {
                        let weak_editor = weak_editor.clone();
                        move |_window, cx| {
                            weak_editor
                                .update(cx, |this, cx| {
                                    this.clear_runnable_task_status(buffer_id, buffer_row, cx);
                                })
                                .log_err();
                        }
                    })
                    .separator()
                })
                .action_disabled_when(!can_annotate, annotations_label, Blame.boxed_clone())
                .entry("Copy File Location", Some(CopyFileLocation.boxed_clone()), {
                    move |_window, cx| {
                        weak_editor
                            .update(cx, |this, cx| {
                                this.copy_file_location_at_row(display_row, cx);
                            })
                            .log_err();
                    }
                })
        })
    }

    fn build_tasks_context(
        project: &Entity<Project>,
        buffer: &Entity<Buffer>,
        buffer_row: u32,
        tasks: &Arc<RunnableTasks>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<task::TaskContext>>> {
        let position = Point::new(buffer_row, tasks.column);
        let range_start = buffer.read(cx).anchor_at(position, Bias::Right);
        let location = Location { buffer: buffer.clone(), range: range_start..range_start };
        // Fill in the environmental variables from the tree-sitter captures
        let mut captured_task_variables = TaskVariables::default();
        for (capture_name, value) in tasks.extra_variables.clone() {
            captured_task_variables.insert(task::VariableName::Custom(capture_name.into()), value);
        }
        project.update(cx, |project, cx| {
            project.task_store().update(cx, |task_store, cx| {
                task_store.task_context_for_location(captured_task_variables, location, cx)
            })
        })
    }

    pub fn context_menu_visible(&self) -> bool {
        self.context_menu.borrow().as_ref().is_some_and(|menu| menu.visible())
    }

    pub fn context_menu_origin(&self) -> Option<ContextMenuOrigin> {
        self.context_menu.borrow().as_ref().map(|menu| menu.origin())
    }

    fn current_cursor_colors(&self, cx: &App) -> CursorColors {
        if self.read_only(cx) {
            cx.theme().cursor_colors().read_only()
        } else {
            self.style.as_ref().unwrap().cursor_colors
        }
    }

    pub fn render_context_menu(
        &mut self,
        max_height_in_lines: u32,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Option<AnyElement> {
        let menu = self.context_menu.borrow();
        let menu = menu.as_ref()?;
        if !menu.visible() {
            return None;
        };
        self.style.as_ref().map(|style| menu.render(style, max_height_in_lines, window, cx))
    }

    fn render_context_menu_aside(
        &self,
        max_size: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Option<AnyElement> {
        self.context_menu
            .borrow_mut()
            .as_mut()
            .and_then(|menu| if menu.visible() { menu.render_aside(max_size, window, cx) } else { None })
    }

    fn hide_context_menu(&mut self, cx: &mut Context<Self>) -> Option<CodeContextMenu> {
        cx.notify();
        self.completion_tasks.clear();
        self.context_menu.borrow_mut().take()
    }

    fn show_snippet_choices(&mut self, choices: &[String], selection: Range<Anchor>, cx: &Context<Self>) {
        let buffer_snapshot = self.buffer.read(cx).snapshot(cx);
        let Some((buffer_snapshot, range)) = buffer_snapshot.anchor_range_to_buffer_anchor_range(selection.clone())
        else {
            return;
        };
        let Some(buffer) = self.buffer.read(cx).buffer(buffer_snapshot.buffer_id()) else {
            return;
        };

        let id = post_inc(&mut self.next_completion_id);
        let mut context_menu = self.context_menu.borrow_mut();
        let old_menu = context_menu.take();
        *context_menu = Some(CodeContextMenu::Completions(CompletionsMenu::new_snippet_choices(
            id,
            true,
            choices,
            selection.start,
            range,
            buffer,
            old_menu.map(|menu| menu.primary_scroll_handle()),
        )));
    }

    pub fn insert_snippet(
        &mut self,
        insertion_ranges: &[Range<MultiBufferOffset>],
        snippet: Snippet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.insert_snippet_with_autoindent(
            insertion_ranges,
            snippet,
            Some(AutoindentMode::Block { original_indent_columns: Vec::new() }),
            window,
            cx,
        )
    }

    pub(crate) fn insert_snippet_with_autoindent(
        &mut self,
        insertion_ranges: &[Range<MultiBufferOffset>],
        snippet: Snippet,
        autoindent_mode: Option<AutoindentMode>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        struct Tabstop<T> {
            is_end_tabstop: bool,
            ranges: Vec<Range<T>>,
            choices: Option<Vec<String>>,
        }

        let tabstops = self.buffer.update(cx, |buffer, cx| {
            let snippet_text: Arc<str> = snippet.text.clone().into();
            let edits = insertion_ranges.iter().cloned().map(|range| (range, snippet_text.clone()));
            buffer.edit(edits, autoindent_mode, cx);

            let snapshot = &*buffer.read(cx);
            let snippet = &snippet;
            snippet
                .tabstops
                .iter()
                .map(|tabstop| {
                    let is_end_tabstop = tabstop
                        .ranges
                        .first()
                        .is_some_and(|tabstop| tabstop.is_empty() && tabstop.start == snippet.text.len().cast_signed());
                    let mut tabstop_ranges = tabstop
                        .ranges
                        .iter()
                        .flat_map(|tabstop_range| {
                            let mut delta = 0_isize;
                            insertion_ranges.iter().map(move |insertion_range| {
                                let insertion_start = insertion_range.start + delta;
                                delta += snippet.text.len().cast_signed()
                                    - (insertion_range.end - insertion_range.start).cast_signed();

                                let start = (insertion_start + tabstop_range.start).min(snapshot.len());
                                let end = (insertion_start + tabstop_range.end).min(snapshot.len());
                                snapshot.anchor_before(start)..snapshot.anchor_after(end)
                            })
                        })
                        .collect::<Vec<_>>();
                    tabstop_ranges.sort_unstable_by(|a, b| a.start.cmp(&b.start, snapshot));

                    Tabstop { is_end_tabstop, ranges: tabstop_ranges, choices: tabstop.choices.clone() }
                })
                .collect::<Vec<_>>()
        });
        if let Some(tabstop) = tabstops.first() {
            self.change_selections(SelectionEffects::default(), window, cx, |s| {
                // Reverse order so that the first range is the newest created selection.
                // Completions will use it and autoscroll will prioritize it.
                s.select_ranges(tabstop.ranges.iter().rev().cloned());
            });

            if let Some(choices) = &tabstop.choices
                && let Some(selection) = tabstop.ranges.first()
            {
                self.show_snippet_choices(choices, selection.clone(), cx)
            }

            // If we're already at the last tabstop and it's at the end of the snippet,
            // we're done, we don't need to keep the state around.
            if !tabstop.is_end_tabstop {
                let choices = tabstops.iter().map(|tabstop| tabstop.choices.clone()).collect();

                let ranges = tabstops.into_iter().map(|tabstop| tabstop.ranges).collect::<Vec<_>>();

                self.snippet_stack.push(SnippetState { active_index: 0, ranges, choices });
            }

            // Check whether the just-entered snippet ends with an auto-closable bracket.
            if self.autoclose_regions.is_empty() {
                let snapshot = self.buffer.read(cx).snapshot(cx);
                for selection in &mut self.selections.all::<Point>(&self.display_snapshot(cx)) {
                    let selection_head = selection.head();
                    let Some(scope) = snapshot.language_scope_at(selection_head) else {
                        continue;
                    };

                    let mut bracket_pair = None;
                    let max_lookup_length = scope
                        .brackets()
                        .map(|(pair, _)| pair.start.as_str().chars().count().max(pair.end.as_str().chars().count()))
                        .max();
                    if let Some(max_lookup_length) = max_lookup_length {
                        let next_text = snapshot.chars_at(selection_head).take(max_lookup_length).collect::<String>();
                        let prev_text =
                            snapshot.reversed_chars_at(selection_head).take(max_lookup_length).collect::<String>();

                        for (pair, enabled) in scope.brackets() {
                            if enabled
                                && pair.close
                                && prev_text.starts_with(pair.start.as_str())
                                && next_text.starts_with(pair.end.as_str())
                            {
                                bracket_pair = Some(pair.clone());
                                break;
                            }
                        }
                    }

                    if let Some(pair) = bracket_pair
                        && self.use_autoclose
                    {
                        let start = snapshot.anchor_after(selection_head);
                        let end = snapshot.anchor_after(selection_head);
                        self.autoclose_regions.push(AutocloseRegion {
                            selection_id: selection.id,
                            range: start..end,
                            pair,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    pub fn move_to_next_snippet_tabstop(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.move_to_snippet_tabstop(Bias::Right, window, cx)
    }

    pub fn move_to_prev_snippet_tabstop(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.move_to_snippet_tabstop(Bias::Left, window, cx)
    }

    pub fn move_to_snippet_tabstop(&mut self, bias: Bias, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(mut snippet) = self.snippet_stack.pop() {
            match bias {
                Bias::Left => {
                    if snippet.active_index > 0 {
                        snippet.active_index -= 1;
                    } else {
                        self.snippet_stack.push(snippet);
                        return false;
                    }
                }
                Bias::Right => {
                    if snippet.active_index + 1 < snippet.ranges.len() {
                        snippet.active_index += 1;
                    } else {
                        self.snippet_stack.push(snippet);
                        return false;
                    }
                }
            }
            if let Some(current_ranges) = snippet.ranges.get(snippet.active_index) {
                self.change_selections(SelectionEffects::default(), window, cx, |s| {
                    // Reverse order so that the first range is the newest created selection.
                    // Completions will use it and autoscroll will prioritize it.
                    s.select_ranges(current_ranges.iter().rev().cloned())
                });

                if let Some(choices) = &snippet.choices[snippet.active_index]
                    && let Some(selection) = current_ranges.first()
                {
                    self.show_snippet_choices(choices, selection.clone(), cx);
                }

                // If snippet state is not at the last tabstop, push it back on the stack
                if snippet.active_index + 1 < snippet.ranges.len() {
                    self.snippet_stack.push(snippet);
                }
                return true;
            }
        }

        false
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transact(window, cx, |this, window, cx| {
            this.select_all(&SelectAll, window, cx);
            this.insert("", window, cx);
        });
    }

    pub fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        self.transact(window, cx, |this, window, cx| {
            this.select_autoclose_pair(window, cx);

            let linked_edits = this.linked_edits_for_selections(Arc::from(""), cx);

            let display_map = this.display_map.update(cx, |map, cx| map.snapshot(cx));
            let mut selections = this.selections.all::<MultiBufferPoint>(&display_map);
            for selection in &mut selections {
                if selection.is_empty() {
                    let old_head = selection.head();
                    let mut new_head =
                        movement::left(&display_map, old_head.to_display_point(&display_map)).to_point(&display_map);
                    if let Some((buffer, line_buffer_range)) =
                        display_map.buffer_snapshot().buffer_line_for_row(MultiBufferRow(old_head.row))
                    {
                        let indent_size = buffer.indent_size_for_line(line_buffer_range.start.row);
                        let indent_len = match indent_size.kind {
                            IndentKind::Space => buffer.settings_at(line_buffer_range.start, cx).tab_size,
                            IndentKind::Tab => NonZeroU32::new(1).unwrap(),
                        };
                        if old_head.column <= indent_size.len && old_head.column > 0 {
                            let indent_len = indent_len.get();
                            new_head = cmp::min(
                                new_head,
                                MultiBufferPoint::new(old_head.row, ((old_head.column - 1) / indent_len) * indent_len),
                            );
                        }
                    }

                    selection.set_head(new_head, SelectionGoal::None);
                }
            }

            this.change_selections(SelectionEffects::default(), window, cx, |s| s.select(selections));
            this.insert("", window, cx);
            linked_edits.apply_with_left_expansion(cx);

            refresh_linked_ranges(this, window, cx);
        });
    }

    pub fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        self.transact(window, cx, |this, window, cx| {
            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.move_with(&mut |map, selection| {
                    if selection.is_empty() {
                        let cursor = movement::right(map, selection.head());
                        selection.end = cursor;
                        selection.reversed = true;
                        selection.goal = SelectionGoal::None;
                    }
                })
            });
            let linked_edits = this.linked_edits_for_selections(Arc::from(""), cx);
            this.insert("", window, cx);
            linked_edits.apply(cx);

            refresh_linked_ranges(this, window, cx);
        });
    }

    pub fn backtab(&mut self, _: &Backtab, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode.is_single_line() {
            cx.propagate();
            return;
        }

        if self.move_to_prev_snippet_tabstop(window, cx) {
            return;
        }
        self.outdent(&Outdent, window, cx);
    }

    pub fn next_snippet_tabstop(&mut self, _: &NextSnippetTabstop, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode.is_single_line() || self.snippet_stack.is_empty() {
            cx.propagate();
            return;
        }

        if self.move_to_next_snippet_tabstop(window, cx) {
            return;
        }
        cx.propagate();
    }

    pub fn previous_snippet_tabstop(
        &mut self,
        _: &PreviousSnippetTabstop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode.is_single_line() || self.snippet_stack.is_empty() {
            cx.propagate();
            return;
        }

        if self.move_to_prev_snippet_tabstop(window, cx) {
            return;
        }
        cx.propagate();
    }

    pub fn tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode.is_single_line() {
            cx.propagate();
            return;
        }

        if self.move_to_next_snippet_tabstop(window, cx) {
            return;
        }
        if self.read_only(cx) {
            return;
        }
        let mut selections = self.selections.all_adjusted(&self.display_snapshot(cx));
        let buffer = self.buffer.read(cx);
        let snapshot = buffer.snapshot(cx);
        let rows_iter = selections.iter().map(|s| s.head().row);
        let suggested_indents = snapshot.suggested_indents(rows_iter, cx);

        let has_some_cursor_in_whitespace =
            selections.iter().filter(|selection| selection.is_empty()).any(|selection| {
                let cursor = selection.head();
                let current_indent = snapshot.indent_size_for_line(MultiBufferRow(cursor.row));
                cursor.column < current_indent.len
            });

        let mut edits = Vec::new();
        let mut prev_edited_row = 0;
        let mut row_delta = 0;
        for selection in &mut selections {
            if selection.start.row != prev_edited_row {
                row_delta = 0;
            }
            prev_edited_row = selection.end.row;

            // If cursor is after a list prefix, make selection non-empty to trigger line indent
            if selection.is_empty() {
                let cursor = selection.head();
                if let Some(language) = snapshot.language_scope_at(Point::new(cursor.row, 0))
                    && input::is_list_prefix_row(MultiBufferRow(cursor.row), &snapshot, &language)
                {
                    row_delta = Self::indent_selection(buffer, &snapshot, selection, &mut edits, row_delta, cx);
                    continue;
                }
            }

            // If the selection is non-empty, then increase the indentation of the selected lines.
            if !selection.is_empty() {
                row_delta = Self::indent_selection(buffer, &snapshot, selection, &mut edits, row_delta, cx);
                continue;
            }

            let cursor = selection.head();
            let current_indent = snapshot.indent_size_for_line(MultiBufferRow(cursor.row));
            if let Some(suggested_indent) = suggested_indents.get(&MultiBufferRow(cursor.row)).copied() {
                // Don't do anything if already at suggested indent
                // and there is any other cursor which is not
                if has_some_cursor_in_whitespace
                    && cursor.column == current_indent.len
                    && current_indent.len == suggested_indent.len
                {
                    continue;
                }

                // Adjust line and move cursor to suggested indent
                // if cursor is not at suggested indent
                if cursor.column < suggested_indent.len
                    && cursor.column <= current_indent.len
                    && current_indent.len <= suggested_indent.len
                {
                    selection.start = Point::new(cursor.row, suggested_indent.len);
                    selection.end = selection.start;
                    if row_delta == 0 {
                        edits.extend(Buffer::edit_for_indent_size_adjustment(
                            cursor.row,
                            current_indent,
                            suggested_indent,
                        ));
                        row_delta = suggested_indent.len - current_indent.len;
                    }
                    continue;
                }

                // If current indent is more than suggested indent
                // only move cursor to current indent and skip indent
                if cursor.column < current_indent.len && current_indent.len > suggested_indent.len {
                    selection.start = Point::new(cursor.row, current_indent.len);
                    selection.end = selection.start;
                    continue;
                }
            }

            // Otherwise, insert a hard or soft tab.
            let settings = buffer.language_settings_at(cursor, cx);
            let tab_size = if settings.hard_tabs {
                IndentSize::tab()
            } else {
                let tab_size = settings.tab_size.get();
                let indent_remainder = snapshot
                    .text_for_range(Point::new(cursor.row, 0)..cursor)
                    .flat_map(str::chars)
                    .fold(row_delta % tab_size, |counter: u32, c| if c == '\t' { 0 } else { (counter + 1) % tab_size });

                let chars_to_next_tab_stop = tab_size - indent_remainder;
                IndentSize::spaces(chars_to_next_tab_stop)
            };
            selection.start = Point::new(cursor.row, cursor.column + row_delta + tab_size.len);
            selection.end = selection.start;
            edits.push((cursor..cursor, tab_size.chars().collect::<String>()));
            row_delta += tab_size.len;
        }

        self.transact(window, cx, |this, window, cx| {
            this.buffer.update(cx, |b, cx| b.edit(edits, None, cx));
            this.change_selections(SelectionEffects::default(), window, cx, |s| s.select(selections));
        });
    }

    pub fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        if self.mode.is_single_line() {
            cx.propagate();
            return;
        }

        let mut selections = self.selections.all::<Point>(&self.display_snapshot(cx));
        let mut prev_edited_row = 0;
        let mut row_delta = 0;
        let mut edits = Vec::new();
        let buffer = self.buffer.read(cx);
        let snapshot = buffer.snapshot(cx);
        for selection in &mut selections {
            if selection.start.row != prev_edited_row {
                row_delta = 0;
            }
            prev_edited_row = selection.end.row;

            row_delta = Self::indent_selection(buffer, &snapshot, selection, &mut edits, row_delta, cx);
        }

        self.transact(window, cx, |this, window, cx| {
            this.buffer.update(cx, |b, cx| b.edit(edits, None, cx));
            this.change_selections(SelectionEffects::default(), window, cx, |s| s.select(selections));
        });
    }

    fn indent_selection(
        buffer: &MultiBuffer,
        snapshot: &MultiBufferSnapshot,
        selection: &mut Selection<Point>,
        edits: &mut Vec<(Range<Point>, String)>,
        delta_for_start_row: u32,
        cx: &App,
    ) -> u32 {
        let settings = buffer.language_settings_at(selection.start, cx);
        let tab_size = settings.tab_size.get();
        let indent_kind = if settings.hard_tabs { IndentKind::Tab } else { IndentKind::Space };
        let mut start_row = selection.start.row;
        let mut end_row = selection.end.row + 1;

        // If a selection ends at the beginning of a line, don't indent
        // that last line.
        if selection.end.column == 0 && selection.end.row > selection.start.row {
            end_row -= 1;
        }

        // Avoid re-indenting a row that has already been indented by a
        // previous selection, but still update this selection's column
        // to reflect that indentation.
        if delta_for_start_row > 0 {
            start_row += 1;
            selection.start.column += delta_for_start_row;
            if selection.end.row == selection.start.row {
                selection.end.column += delta_for_start_row;
            }
        }

        let mut delta_for_end_row = 0;
        let has_multiple_rows = start_row + 1 != end_row;
        for row in start_row..end_row {
            let current_indent = snapshot.indent_size_for_line(MultiBufferRow(row));
            let indent_delta = match (current_indent.kind, indent_kind) {
                (IndentKind::Space, IndentKind::Space) => {
                    let columns_to_next_tab_stop = if delta_for_start_row > 0 {
                        delta_for_start_row
                    } else if has_multiple_rows {
                        tab_size
                    } else {
                        tab_size - (current_indent.len % tab_size)
                    };
                    IndentSize::spaces(columns_to_next_tab_stop)
                }
                (IndentKind::Tab, IndentKind::Space) => IndentSize::spaces(tab_size),
                (_, IndentKind::Tab) => IndentSize::tab(),
            };

            let start = if has_multiple_rows || current_indent.len < selection.start.column {
                0
            } else {
                selection.start.column
            };
            let row_start = Point::new(row, start);
            edits.push((row_start..row_start, indent_delta.chars().collect::<String>()));

            // Update this selection's endpoints to reflect the indentation.
            if row == selection.start.row {
                selection.start.column += indent_delta.len;
            }
            if row == selection.end.row {
                selection.end.column += indent_delta.len;
                delta_for_end_row = indent_delta.len;
            }
        }

        if selection.start.row == selection.end.row {
            delta_for_start_row + delta_for_end_row
        } else {
            delta_for_end_row
        }
    }

    pub fn outdent(&mut self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        if self.mode.is_single_line() {
            cx.propagate();
            return;
        }

        let display_map = self.display_map.update(cx, |map, cx| map.snapshot(cx));
        let selections = self.selections.all::<Point>(&display_map);
        let mut deletion_ranges = Vec::new();
        let mut last_outdent = None;
        {
            let buffer = self.buffer.read(cx);
            let snapshot = buffer.snapshot(cx);
            for selection in &selections {
                let settings = buffer.language_settings_at(selection.start, cx);
                let tab_size = settings.tab_size;
                let mut rows = selection.spanned_rows(false, &display_map);

                // Avoid re-outdenting a row that has already been outdented by a
                // previous selection.
                if let Some(last_row) = last_outdent
                    && last_row == rows.start
                {
                    rows.start = rows.start.next_row();
                }
                let has_multiple_rows = rows.len() > 1;
                for row in rows.iter_rows() {
                    let indent_size = snapshot.indent_size_for_line(row);
                    if indent_size.len > 0 {
                        let deletion_len = indent_size.outdent_len(tab_size);
                        let start = if has_multiple_rows
                            || deletion_len > selection.start.column
                            || indent_size.len < selection.start.column
                        {
                            0
                        } else {
                            selection.start.column - deletion_len
                        };
                        deletion_ranges.push(Point::new(row.0, start)..Point::new(row.0, start + deletion_len));
                        last_outdent = Some(row);
                    }
                }
            }
        }

        self.transact(window, cx, |this, window, cx| {
            this.buffer.update(cx, |buffer, cx| {
                let empty_str: Arc<str> = Arc::default();
                buffer.edit(deletion_ranges.into_iter().map(|range| (range, empty_str.clone())), None, cx);
            });
            let selections = this.selections.all::<MultiBufferOffset>(&this.display_snapshot(cx));
            this.change_selections(SelectionEffects::default(), window, cx, |s| s.select(selections));
        });
    }

    pub fn autoindent(&mut self, _: &AutoIndent, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        if self.mode.is_single_line() {
            cx.propagate();
            return;
        }

        let selections =
            self.selections.all::<MultiBufferOffset>(&self.display_snapshot(cx)).into_iter().map(|s| s.range());

        self.transact(window, cx, |this, window, cx| {
            this.buffer.update(cx, |buffer, cx| {
                buffer.autoindent_ranges(selections, cx);
            });
            let selections = this.selections.all::<MultiBufferOffset>(&this.display_snapshot(cx));
            this.change_selections(SelectionEffects::default(), window, cx, |s| s.select(selections));
        });
    }

    pub fn delete_line(&mut self, _: &DeleteLine, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        let display_map = self.display_map.update(cx, |map, cx| map.snapshot(cx));
        let selections = self.selections.all::<Point>(&display_map);

        let mut new_cursors = Vec::new();
        let mut edit_ranges = Vec::new();
        let mut selections = selections.iter().peekable();
        while let Some(selection) = selections.next() {
            let mut rows = selection.spanned_rows(false, &display_map);

            // Accumulate contiguous regions of rows that we want to delete.
            while let Some(next_selection) = selections.peek() {
                let next_rows = next_selection.spanned_rows(false, &display_map);
                if next_rows.start <= rows.end {
                    rows.end = next_rows.end;
                    selections.next().unwrap();
                } else {
                    break;
                }
            }

            let buffer = display_map.buffer_snapshot();
            let mut edit_start = ToOffset::to_offset(&Point::new(rows.start.0, 0), buffer);
            let (edit_end, target_row) = if buffer.max_point().row >= rows.end.0 {
                // If there's a line after the range, delete the \n from the end of the row range
                (ToOffset::to_offset(&Point::new(rows.end.0, 0), buffer), rows.end)
            } else {
                // If there isn't a line after the range, delete the \n from the line before the
                // start of the row range
                edit_start = edit_start.saturating_sub_usize(1);
                (buffer.len(), rows.start.previous_row())
            };

            let text_layout_details = self.text_layout_details(window, cx);
            let x =
                display_map.x_for_display_point(selection.head().to_display_point(&display_map), &text_layout_details);
            let row = Point::new(target_row.0, 0).to_display_point(&display_map).row();
            let column = display_map.display_column_for_x(row, x, &text_layout_details);

            new_cursors.push((
                selection.id,
                buffer.anchor_after(DisplayPoint::new(row, column).to_point(&display_map)),
                SelectionGoal::None,
            ));
            edit_ranges.push(edit_start..edit_end);
        }

        self.transact(window, cx, |this, window, cx| {
            let buffer = this.buffer.update(cx, |buffer, cx| {
                let empty_str: Arc<str> = Arc::default();
                buffer.edit(edit_ranges.into_iter().map(|range| (range, empty_str.clone())), None, cx);
                buffer.snapshot(cx)
            });
            let new_selections = new_cursors
                .into_iter()
                .map(|(id, cursor, goal)| {
                    let cursor = cursor.to_point(&buffer);
                    Selection { id, start: cursor, end: cursor, reversed: false, goal }
                })
                .collect();

            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select(new_selections);
            });
        });
    }

    pub fn join_lines_impl(&mut self, insert_whitespace: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        let mut row_ranges = Vec::<Range<MultiBufferRow>>::new();
        for selection in self.selections.all::<Point>(&self.display_snapshot(cx)) {
            let start = MultiBufferRow(selection.start.row);
            // Treat single line selections as if they include the next line. Otherwise this action
            // would do nothing for single line selections individual cursors.
            let end = if selection.start.row == selection.end.row {
                MultiBufferRow(selection.start.row + 1)
            } else if selection.end.column == 0 {
                // If the selection ends at the start of a line, it's logically at the end of the
                // previous line (plus its newline).
                // Don't include the end line unless there's only one line selected.
                if selection.start.row + 1 == selection.end.row {
                    MultiBufferRow(selection.end.row)
                } else {
                    MultiBufferRow(selection.end.row - 1)
                }
            } else {
                MultiBufferRow(selection.end.row)
            };

            if let Some(last_row_range) = row_ranges.last_mut()
                && start <= last_row_range.end
            {
                last_row_range.end = end;
                continue;
            }
            row_ranges.push(start..end);
        }

        let snapshot = self.buffer.read(cx).snapshot(cx);
        let mut cursor_positions = Vec::new();
        for row_range in &row_ranges {
            let anchor = snapshot.anchor_before(Point::new(
                row_range.end.previous_row().0,
                snapshot.line_len(row_range.end.previous_row()),
            ));
            cursor_positions.push(anchor..anchor);
        }

        self.transact(window, cx, |this, window, cx| {
            for row_range in row_ranges.into_iter().rev() {
                for row in row_range.iter_rows().rev() {
                    let end_of_line = Point::new(row.0, snapshot.line_len(row));
                    let next_line_row = row.next_row();
                    let indent = snapshot.indent_size_for_line(next_line_row);
                    let mut join_start_column = indent.len;

                    if let Some(language_scope) = snapshot.language_scope_at(Point::new(next_line_row.0, indent.len)) {
                        let line_end = Point::new(next_line_row.0, snapshot.line_len(next_line_row));
                        let line_text_after_indent = snapshot
                            .text_for_range(Point::new(next_line_row.0, indent.len)..line_end)
                            .collect::<String>();

                        if !line_text_after_indent.is_empty() {
                            let block_prefixes = language_scope
                                .block_comment()
                                .into_iter()
                                .chain(language_scope.documentation_comment())
                                .filter(|comment| {
                                    language_scope.override_name() == Some("comment")
                                        && !comment.prefix.is_empty()
                                        && !line_text_after_indent.starts_with(comment.end.as_ref())
                                })
                                .map(|comment| comment.prefix.as_ref());
                            let comment_prefixes = language_scope
                                .line_comment_prefixes()
                                .iter()
                                .map(|p| p.as_ref())
                                .chain(block_prefixes)
                                .map(|prefix| (prefix, false));
                            let all_prefixes = comment_prefixes
                                .chain(language_scope.unordered_list().iter().map(|prefix| (prefix.as_ref(), true)));

                            let mut longest_prefix_len = None;
                            for (prefix, is_unordered_list) in all_prefixes {
                                let trimmed = prefix.trim_end();
                                let matches_full_prefix = line_text_after_indent.starts_with(prefix);
                                let nextline_is_bare_prefix = line_text_after_indent == trimmed;
                                if matches_full_prefix
                                    || (!is_unordered_list && line_text_after_indent.starts_with(trimmed))
                                    || nextline_is_bare_prefix
                                {
                                    let candidate_len = if matches_full_prefix { prefix.len() } else { trimmed.len() };
                                    if longest_prefix_len.is_none_or(|len| candidate_len > len) {
                                        longest_prefix_len = Some(candidate_len);
                                    }
                                }
                            }

                            if let Some(prefix_len) = longest_prefix_len {
                                join_start_column = join_start_column.saturating_add(prefix_len as u32);
                            }
                        }
                    }

                    let start_of_next_line = Point::new(next_line_row.0, join_start_column);

                    let replace = if snapshot.line_len(next_line_row) > join_start_column && insert_whitespace {
                        " "
                    } else {
                        ""
                    };

                    this.buffer
                        .update(cx, |buffer, cx| buffer.edit([(end_of_line..start_of_next_line, replace)], None, cx));
                }
            }

            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select_anchor_ranges(cursor_positions)
            });
        });
    }

    pub fn join_lines(&mut self, _: &JoinLines, window: &mut Window, cx: &mut Context<Self>) {
        self.join_lines_impl(true, window, cx);
    }

    pub fn sort_lines_case_sensitive(
        &mut self,
        _: &SortLinesCaseSensitive,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manipulate_immutable_lines(window, cx, |lines| lines.sort())
    }

    pub fn sort_lines_by_length(&mut self, _: &SortLinesByLength, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_immutable_lines(window, cx, |lines| lines.sort_by_key(|&line| line.chars().count()))
    }

    pub fn sort_lines_case_insensitive(
        &mut self,
        _: &SortLinesCaseInsensitive,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manipulate_immutable_lines(window, cx, |lines| lines.sort_by_key(|line| line.to_lowercase()))
    }

    pub fn unique_lines_case_insensitive(
        &mut self,
        _: &UniqueLinesCaseInsensitive,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manipulate_immutable_lines(window, cx, |lines| {
            let mut seen = FxHashSet::default();
            lines.retain(|line| seen.insert(line.to_lowercase()));
        })
    }

    pub fn unique_lines_case_sensitive(
        &mut self,
        _: &UniqueLinesCaseSensitive,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manipulate_immutable_lines(window, cx, |lines| {
            let mut seen = FxHashSet::default();
            lines.retain(|line| seen.insert(*line));
        })
    }

    fn enable_wrap_selections_in_tag(&self, cx: &App) -> bool {
        let snapshot = self.buffer.read(cx).snapshot(cx);
        for selection in self.selections.disjoint_anchors_arc().iter() {
            if snapshot.language_at(selection.start).and_then(|lang| lang.config().wrap_characters.as_ref()).is_some() {
                return true;
            }
        }
        false
    }

    fn wrap_selections_in_tag(&mut self, _: &WrapSelectionsInTag, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }

        let snapshot = self.buffer.read(cx).snapshot(cx);

        let mut edits = Vec::new();
        let mut boundaries = Vec::new();

        for selection in &self.selections.all_adjusted(&self.display_snapshot(cx)) {
            let Some(wrap_config) =
                snapshot.language_at(selection.start).and_then(|lang| lang.config().wrap_characters.clone())
            else {
                continue;
            };

            let open_tag = format!("{}{}", wrap_config.start_prefix, wrap_config.start_suffix);
            let close_tag = format!("{}{}", wrap_config.end_prefix, wrap_config.end_suffix);

            let start_before = snapshot.anchor_before(selection.start);
            let end_after = snapshot.anchor_after(selection.end);

            edits.push((start_before..start_before, open_tag));
            edits.push((end_after..end_after, close_tag));

            boundaries.push((start_before, end_after, wrap_config.start_prefix.len(), wrap_config.end_suffix.len()));
        }

        if edits.is_empty() {
            return;
        }

        self.transact(window, cx, |this, window, cx| {
            let buffer = this.buffer.update(cx, |buffer, cx| {
                buffer.edit(edits, None, cx);
                buffer.snapshot(cx)
            });

            let mut new_selections = Vec::with_capacity(boundaries.len() * 2);
            for (start_before, end_after, start_prefix_len, end_suffix_len) in boundaries {
                let open_offset = start_before.to_offset(&buffer) + start_prefix_len;
                let close_offset = end_after.to_offset(&buffer).saturating_sub_usize(end_suffix_len);
                new_selections.push(open_offset..open_offset);
                new_selections.push(close_offset..close_offset);
            }

            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select_ranges(new_selections);
            });

            this.request_autoscroll(Autoscroll::fit(), cx);
        });
    }

    pub fn reload_file(&mut self, _: &ReloadFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let task = self.reload(project, window, cx);
        self.detach_and_notify_err(task, window, cx);
    }

    pub fn open_active_item_in_terminal(&mut self, _: &OpenInTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(working_directory) = self.active_buffer(cx).and_then(|buffer| {
            let project_path = buffer.read(cx).project_path(cx)?;
            let project = self.project()?.read(cx);
            let entry = project.entry_for_path(&project_path, cx)?;
            let parent = match &entry.canonical_path {
                Some(canonical_path) => canonical_path.to_path_buf(),
                None => project.absolute_path(&project_path, cx)?,
            }
            .parent()?
            .to_path_buf();
            Some(parent)
        }) {
            window.dispatch_action(OpenTerminal { working_directory }.boxed_clone(), cx);
        }
    }

    fn set_gutter_context_menu(
        &mut self,
        display_row: DisplayRow,
        position: Option<Anchor>,
        clicked_point: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let display_snapshot = self.display_snapshot(cx);
        let display_point = display_row.as_display_point();
        let source = display_snapshot.display_point_to_anchor(display_point, Bias::Left);
        let anchor = position.unwrap_or(source);

        // Git blame requires a worktree-file-backed buffer; skip untitled buffers.
        if !display_snapshot
            .buffer_snapshot()
            .anchor_to_buffer_anchor(anchor)
            .is_some_and(|(_, buffer_snapshot)| project::File::from_dyn(buffer_snapshot.file()).is_some())
        {
            return;
        }

        let context_menu = self.gutter_context_menu(display_row, window, cx);

        self.mouse_context_menu =
            MouseContextMenu::pinned_to_editor(self, source, clicked_point, context_menu, window, cx);
    }

    pub fn align_selections(&mut self, _: &AlignSelections, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }

        let display_snapshot = self.display_snapshot(cx);
        let text_layout_details = self.text_layout_details(window, cx);

        let font_id = text_layout_details.text_system.resolve_font(&text_layout_details.editor_style.text.font());
        let font_size = text_layout_details.editor_style.text.font_size.to_pixels(text_layout_details.rem_size);
        let Ok(space_width) =
            text_layout_details.text_system.advance(font_id, font_size, ' ').map(|advance| advance.width)
        else {
            return;
        };
        if space_width <= px(0.) {
            return;
        }
        let buffer_snapshot = display_snapshot.buffer_snapshot();
        let tab_size = display_snapshot.tab_snapshot().tab_size.get();

        struct CursorData {
            anchor: Anchor,
            row: u32,
            x: Pixels,
        }
        let cursor_data: Vec<CursorData> = self
            .selections
            .disjoint_anchors()
            .iter()
            .map(|selection| {
                let anchor = if selection.reversed { selection.head() } else { selection.tail() };
                let point = anchor.to_point(buffer_snapshot);
                let mut prefix = String::new();
                let mut column = 0;
                for chunk in buffer_snapshot.text_for_range(Point::new(point.row, 0)..point) {
                    for ch in chunk.chars() {
                        if ch == '\t' {
                            let tab_len = tab_size - column % tab_size;
                            prefix.extend(iter::repeat_n(' ', tab_len as usize));
                            column += tab_len;
                        } else {
                            prefix.push(ch);
                            column += 1;
                        }
                    }
                }
                let run = text_layout_details.editor_style.text.to_run(prefix.len());
                let x = text_layout_details.text_system.layout_line(&prefix, font_size, &[run], None).width;
                CursorData { anchor, row: point.row, x }
            })
            .collect();

        let rows_anchors_count: Vec<usize> = cursor_data
            .iter()
            .map(|cursor| cursor.row)
            .chunk_by(|&row| row)
            .into_iter()
            .map(|(_, group)| group.count())
            .collect();
        let max_columns = rows_anchors_count.iter().max().copied().unwrap_or(0);
        let mut rows_x_offset = vec![px(0.); rows_anchors_count.len()];
        let mut edits = Vec::new();

        for column_idx in 0..max_columns {
            let mut cursor_index = 0;

            // Calculate target_x => position that the selections will go
            let mut target_x = px(0.);
            for (row_idx, cursor_count) in rows_anchors_count.iter().enumerate() {
                // Skip rows that don't have this column
                if column_idx >= *cursor_count {
                    cursor_index += cursor_count;
                    continue;
                }

                let adjusted_x = cursor_data[cursor_index + column_idx].x + rows_x_offset[row_idx];
                if adjusted_x > target_x {
                    target_x = adjusted_x;
                }
                cursor_index += cursor_count;
            }

            // Collect edits for this column
            cursor_index = 0;
            for (row_idx, cursor_count) in rows_anchors_count.iter().enumerate() {
                // Skip rows that don't have this column
                if column_idx >= *cursor_count {
                    cursor_index += *cursor_count;
                    continue;
                }

                let cursor = &cursor_data[cursor_index + column_idx];
                let spaces_needed =
                    ((target_x - cursor.x - rows_x_offset[row_idx]) / space_width).round().max(0.) as u32;
                if spaces_needed > 0 {
                    let anchor = cursor.anchor.bias_left(&display_snapshot);
                    edits.push((anchor..anchor, " ".repeat(spaces_needed as usize)));
                }
                rows_x_offset[row_idx] += space_width * spaces_needed as f32;

                cursor_index += *cursor_count;
            }
        }

        if !edits.is_empty() {
            self.transact(window, cx, |editor, _window, cx| {
                editor.edit(edits, cx);
            });
        }
    }

    pub fn reverse_lines(&mut self, _: &ReverseLines, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_immutable_lines(window, cx, |lines| lines.reverse())
    }

    pub fn shuffle_lines(&mut self, _: &ShuffleLines, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_immutable_lines(window, cx, |lines| lines.shuffle(&mut rand::rng()))
    }

    pub fn rotate_selections_forward(
        &mut self,
        _: &RotateSelectionsForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rotate_selections(window, cx, false)
    }

    pub fn rotate_selections_backward(
        &mut self,
        _: &RotateSelectionsBackward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rotate_selections(window, cx, true)
    }

    fn rotate_selections(&mut self, window: &mut Window, cx: &mut Context<Self>, reverse: bool) {
        if self.read_only(cx) {
            return;
        }
        let display_snapshot = self.display_snapshot(cx);
        let selections = self.selections.all::<MultiBufferOffset>(&display_snapshot);

        if selections.len() < 2 {
            return;
        }

        let (edits, new_selections) = {
            let buffer = self.buffer.read(cx).read(cx);
            let has_selections = selections.iter().any(|s| !s.is_empty());
            if has_selections {
                let mut selected_texts: Vec<String> = selections
                    .iter()
                    .map(|selection| buffer.text_for_range(selection.start..selection.end).collect())
                    .collect();

                if reverse {
                    selected_texts.rotate_left(1);
                } else {
                    selected_texts.rotate_right(1);
                }

                let mut offset_delta: i64 = 0;
                let mut new_selections = Vec::new();
                let edits: Vec<_> = selections
                    .iter()
                    .zip(selected_texts.iter())
                    .map(|(selection, new_text)| {
                        let old_len = ((selection.end.0 - selection.start.0) as u64).cast_signed();
                        let new_len = (new_text.len() as u64).cast_signed();
                        let adjusted_start =
                            MultiBufferOffset(((selection.start.0 as u64).cast_signed() + offset_delta) as usize);
                        let adjusted_end =
                            MultiBufferOffset(((adjusted_start.0 as u64).cast_signed() + new_len) as usize);

                        new_selections.push(Selection {
                            id: selection.id,
                            start: adjusted_start,
                            end: adjusted_end,
                            reversed: selection.reversed,
                            goal: selection.goal,
                        });

                        offset_delta += new_len - old_len;
                        (selection.start..selection.end, new_text.clone())
                    })
                    .collect();
                (edits, new_selections)
            } else {
                let mut all_rows: Vec<u32> =
                    selections.iter().map(|selection| buffer.offset_to_point(selection.start).row).collect();
                all_rows.sort_unstable();
                all_rows.dedup();

                if all_rows.len() < 2 {
                    return;
                }

                let line_ranges: Vec<Range<MultiBufferOffset>> = all_rows
                    .iter()
                    .map(|&row| {
                        let start = Point::new(row, 0);
                        let end = Point::new(row, buffer.line_len(MultiBufferRow(row)));
                        buffer.point_to_offset(start)..buffer.point_to_offset(end)
                    })
                    .collect();

                let mut line_texts: Vec<String> =
                    line_ranges.iter().map(|range| buffer.text_for_range(range.clone()).collect()).collect();

                if reverse {
                    line_texts.rotate_left(1);
                } else {
                    line_texts.rotate_right(1);
                }

                let edits = line_ranges
                    .iter()
                    .zip(line_texts.iter())
                    .map(|(range, new_text)| (range.clone(), new_text.clone()))
                    .collect();

                let num_rows = all_rows.len();
                let row_to_index: FxHashMap<u32, usize> =
                    all_rows.iter().enumerate().map(|(i, &row)| (row, i)).collect();

                let mut old_line_end = 0;
                let mut new_line_end = 0;
                let mut new_line_starts = Vec::new();
                for (range, text) in line_ranges.iter().zip(&line_texts) {
                    let line_start = new_line_end + (range.start.0 - old_line_end);
                    new_line_starts.push(line_start);
                    old_line_end = range.end.0;
                    new_line_end = line_start + text.len();
                }

                let new_selections = selections
                    .iter()
                    .map(|selection| {
                        let point = buffer.offset_to_point(selection.start);
                        let old_index = row_to_index[&point.row];
                        let new_index =
                            if reverse { (old_index + num_rows - 1) % num_rows } else { (old_index + 1) % num_rows };
                        let new_offset = MultiBufferOffset(new_line_starts[new_index] + point.column as usize);
                        Selection {
                            id: selection.id,
                            start: new_offset,
                            end: new_offset,
                            reversed: selection.reversed,
                            goal: selection.goal,
                        }
                    })
                    .collect();

                (edits, new_selections)
            }
        };

        self.transact(window, cx, |this, window, cx| {
            this.buffer.update(cx, |buffer, cx| {
                buffer.edit(edits, None, cx);
            });
            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select(new_selections);
            });
        });
    }

    fn manipulate_lines<M>(&mut self, window: &mut Window, cx: &mut Context<Self>, mut manipulate: M)
    where
        M: FnMut(&str) -> LineManipulationResult,
    {
        if self.read_only(cx) {
            return;
        }

        let display_map = self.display_map.update(cx, |map, cx| map.snapshot(cx));
        let buffer = self.buffer.read(cx).snapshot(cx);

        let mut edits = Vec::new();

        let selections = self.selections.all::<Point>(&display_map);
        let mut selections = selections.iter().peekable();
        let mut contiguous_row_selections = Vec::new();
        let mut new_selections = Vec::new();
        let mut added_lines = 0;
        let mut removed_lines = 0;

        while let Some(selection) = selections.next() {
            let (start_row, end_row) =
                consume_contiguous_rows(&mut contiguous_row_selections, selection, &display_map, &mut selections);

            let start_point = Point::new(start_row.0, 0);
            let end_point = Point::new(end_row.previous_row().0, buffer.line_len(end_row.previous_row()));
            let text = buffer.text_for_range(start_point..end_point).collect::<String>();

            let LineManipulationResult { new_text, line_count_before, line_count_after } = manipulate(&text);

            edits.push((start_point..end_point, new_text));

            // Selections must change based on added and removed line count
            let start_row = MultiBufferRow(start_point.row + added_lines as u32 - removed_lines as u32);
            let end_row = MultiBufferRow(start_row.0 + line_count_after.saturating_sub(1) as u32);
            new_selections.push(Selection {
                id: selection.id,
                start: start_row,
                end: end_row,
                goal: SelectionGoal::None,
                reversed: selection.reversed,
            });

            if line_count_after > line_count_before {
                added_lines += line_count_after - line_count_before;
            } else if line_count_before > line_count_after {
                removed_lines += line_count_before - line_count_after;
            }
        }

        self.transact(window, cx, |this, window, cx| {
            let buffer = this.buffer.update(cx, |buffer, cx| {
                buffer.edit(edits, None, cx);
                buffer.snapshot(cx)
            });

            // Recalculate offsets on newly edited buffer
            let new_selections = new_selections
                .iter()
                .map(|s| {
                    let start_point = Point::new(s.start.0, 0);
                    let end_point = Point::new(s.end.0, buffer.line_len(s.end));
                    Selection {
                        id: s.id,
                        start: buffer.point_to_offset(start_point),
                        end: buffer.point_to_offset(end_point),
                        goal: s.goal,
                        reversed: s.reversed,
                    }
                })
                .collect();

            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select(new_selections);
            });

            this.request_autoscroll(Autoscroll::fit(), cx);
        });
    }

    fn manipulate_immutable_lines<Fn>(&mut self, window: &mut Window, cx: &mut Context<Self>, mut callback: Fn)
    where
        Fn: FnMut(&mut Vec<&str>),
    {
        self.manipulate_lines(window, cx, |text| {
            let mut lines: Vec<&str> = text.split('\n').collect();
            let line_count_before = lines.len();

            callback(&mut lines);

            LineManipulationResult { new_text: lines.join("\n"), line_count_before, line_count_after: lines.len() }
        });
    }

    fn manipulate_mutable_lines<Fn>(&mut self, window: &mut Window, cx: &mut Context<Self>, mut callback: Fn)
    where
        Fn: FnMut(&mut Vec<Cow<'_, str>>),
    {
        self.manipulate_lines(window, cx, |text| {
            let mut lines: Vec<Cow<str>> = text.split('\n').map(Cow::from).collect();
            let line_count_before = lines.len();

            callback(&mut lines);

            LineManipulationResult { new_text: lines.join("\n"), line_count_before, line_count_after: lines.len() }
        });
    }

    pub fn convert_indentation_to_spaces(
        &mut self,
        _: &ConvertIndentationToSpaces,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.buffer.read(cx).language_settings(cx);
        let tab_size = settings.tab_size.get() as usize;

        self.manipulate_mutable_lines(window, cx, |lines| {
            // Allocates a reasonably sized scratch buffer once for the whole loop
            let mut reindented_line = String::with_capacity(MAX_LINE_LEN);
            // Avoids recomputing spaces that could be inserted many times
            let space_cache: Vec<Vec<char>> =
                (1..=tab_size).map(|n| IndentSize::spaces(n as u32).chars().collect()).collect();

            for line in lines.iter_mut().filter(|line| !line.is_empty()) {
                let mut chars = line.as_ref().chars();
                let mut col = 0;
                let mut changed = false;

                for ch in chars.by_ref() {
                    match ch {
                        ' ' => {
                            reindented_line.push(' ');
                            col += 1;
                        }
                        '\t' => {
                            // \t are converted to spaces depending on the current column
                            let spaces_len = tab_size - (col % tab_size);
                            reindented_line.extend(&space_cache[spaces_len - 1]);
                            col += spaces_len;
                            changed = true;
                        }
                        _ => {
                            // If we dont append before break, the character is consumed
                            reindented_line.push(ch);
                            break;
                        }
                    }
                }

                if !changed {
                    reindented_line.clear();
                    continue;
                }
                // Append the rest of the line and replace old reference with new one
                reindented_line.extend(chars);
                *line = Cow::Owned(reindented_line.clone());
                reindented_line.clear();
            }
        });
    }

    pub fn convert_indentation_to_tabs(
        &mut self,
        _: &ConvertIndentationToTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.buffer.read(cx).language_settings(cx);
        let tab_size = settings.tab_size.get() as usize;

        self.manipulate_mutable_lines(window, cx, |lines| {
            // Allocates a reasonably sized buffer once for the whole loop
            let mut reindented_line = String::with_capacity(MAX_LINE_LEN);
            // Avoids recomputing spaces that could be inserted many times
            let space_cache: Vec<Vec<char>> =
                (1..=tab_size).map(|n| IndentSize::spaces(n as u32).chars().collect()).collect();

            for line in lines.iter_mut().filter(|line| !line.is_empty()) {
                let mut chars = line.chars();
                let mut spaces_count = 0;
                let mut first_non_indent_char = None;
                let mut changed = false;

                for ch in chars.by_ref() {
                    match ch {
                        ' ' => {
                            // Keep track of spaces. Append \t when we reach tab_size
                            spaces_count += 1;
                            changed = true;
                            if spaces_count == tab_size {
                                reindented_line.push('\t');
                                spaces_count = 0;
                            }
                        }
                        '\t' => {
                            reindented_line.push('\t');
                            spaces_count = 0;
                        }
                        _ => {
                            // Dont append it yet, we might have remaining spaces
                            first_non_indent_char = Some(ch);
                            break;
                        }
                    }
                }

                if !changed {
                    reindented_line.clear();
                    continue;
                }
                // Remaining spaces that didn't make a full tab stop
                if spaces_count > 0 {
                    reindented_line.extend(&space_cache[spaces_count - 1]);
                }
                // If we consume an extra character that was not indentation, add it back
                if let Some(extra_char) = first_non_indent_char {
                    reindented_line.push(extra_char);
                }
                // Append the rest of the line and replace old reference with new one
                reindented_line.extend(chars);
                *line = Cow::Owned(reindented_line.clone());
                reindented_line.clear();
            }
        });
    }

    pub fn convert_to_upper_case(&mut self, _: &ConvertToUpperCase, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| text.to_uppercase())
    }

    pub fn convert_to_lower_case(&mut self, _: &ConvertToLowerCase, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| text.to_lowercase())
    }

    pub fn convert_to_title_case(&mut self, _: &ConvertToTitleCase, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| Self::convert_text_case(text, Case::Title))
    }

    pub fn convert_to_snake_case(&mut self, _: &ConvertToSnakeCase, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| Self::convert_text_case(text, Case::Snake))
    }

    pub fn convert_to_kebab_case(&mut self, _: &ConvertToKebabCase, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| Self::convert_text_case(text, Case::Kebab))
    }

    pub fn convert_to_upper_camel_case(
        &mut self,
        _: &ConvertToUpperCamelCase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manipulate_text(window, cx, |text| Self::convert_text_case(text, Case::UpperCamel))
    }

    pub fn convert_to_lower_camel_case(
        &mut self,
        _: &ConvertToLowerCamelCase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manipulate_text(window, cx, |text| Self::convert_text_case(text, Case::Camel))
    }

    pub fn convert_to_opposite_case(&mut self, _: &ConvertToOppositeCase, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| {
            text.chars().fold(String::with_capacity(text.len()), |mut t, c| {
                if c.is_uppercase() {
                    t.extend(c.to_lowercase());
                } else {
                    t.extend(c.to_uppercase());
                }
                t
            })
        })
    }

    pub fn convert_to_sentence_case(&mut self, _: &ConvertToSentenceCase, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| Self::convert_text_case(text, Case::Sentence))
    }

    pub fn toggle_case(&mut self, _: &ToggleCase, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| {
            let has_upper_case_characters = text.chars().any(|c| c.is_uppercase());
            if has_upper_case_characters { text.to_lowercase() } else { text.to_uppercase() }
        })
    }

    pub fn convert_to_rot13(&mut self, _: &ConvertToRot13, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| {
            text.chars()
                .map(|c| match c {
                    'A'..='M' | 'a'..='m' => ((c as u8) + 13) as char,
                    'N'..='Z' | 'n'..='z' => ((c as u8) - 13) as char,
                    _ => c,
                })
                .collect()
        })
    }

    fn convert_text_case(text: &str, case: Case) -> String {
        text.split('\n')
            .map(|line| {
                let trimmed_start = line.trim_start();
                let leading = &line[..line.len() - trimmed_start.len()];
                let trimmed = trimmed_start.trim_end();
                let trailing = &trimmed_start[trimmed.len()..];
                format!("{}{}{}", leading, trimmed.to_case(case), trailing)
            })
            .join("\n")
    }

    pub fn convert_to_rot47(&mut self, _: &ConvertToRot47, window: &mut Window, cx: &mut Context<Self>) {
        self.manipulate_text(window, cx, |text| {
            text.chars()
                .map(|c| {
                    let code_point = c as u32;
                    if (33..=126).contains(&code_point) {
                        return char::from_u32(33 + ((code_point + 14) % 94)).unwrap();
                    }
                    c
                })
                .collect()
        })
    }

    pub fn convert_to_base64(&mut self, _: &ConvertToBase64, window: &mut Window, cx: &mut Context<Self>) {
        use base64::Engine as _;
        self.manipulate_text(window, cx, |text| STANDARD.encode(text))
    }

    pub fn convert_from_base64(&mut self, _: &ConvertFromBase64, window: &mut Window, cx: &mut Context<Self>) {
        use base64::Engine as _;
        self.manipulate_text(window, cx, |text| match STANDARD.decode(text) {
            Ok(bytes) => String::from_utf8(bytes).unwrap_or_else(|_| text.to_string()),
            Err(_) => text.to_string(),
        })
    }

    fn manipulate_text<Fn>(&mut self, window: &mut Window, cx: &mut Context<Self>, mut callback: Fn)
    where
        Fn: FnMut(&str) -> String,
    {
        if self.read_only(cx) {
            return;
        }
        let buffer = self.buffer.read(cx).snapshot(cx);

        let mut selections = Vec::new();
        for selection in self.selections.all_adjusted(&self.display_snapshot(cx)) {
            let (start, end) = if selection.is_empty() {
                let (word_range, _) = buffer.surrounding_word(selection.start, None);
                (word_range.start, word_range.end)
            } else {
                (buffer.point_to_offset(selection.start), buffer.point_to_offset(selection.end))
            };
            selections.push(Selection {
                id: selection.id,
                start,
                end,
                reversed: selection.reversed,
                goal: SelectionGoal::None,
            });
        }

        // Expanding cursors to words can make selections overlap, e.g. several
        // cursors in one word. Overlapping edits would be applied once per
        // selection and duplicate the text, so transform each merged range once.
        selections.sort_by_key(|selection| selection.start);
        let mut merged_selections: Vec<Selection<MultiBufferOffset>> = Vec::new();
        for selection in selections {
            if let Some(previous) = merged_selections.last_mut()
                && selection.start < previous.end
            {
                previous.end = cmp::max(previous.end, selection.end);
            } else {
                merged_selections.push(selection);
            }
        }

        let mut new_selections = Vec::new();
        let mut edits = Vec::new();
        for selection in merged_selections {
            let old_text = buffer.text_for_range(selection.start..selection.end).collect::<String>();
            let new_text = callback(&old_text);

            new_selections.push(Selection {
                start: buffer.anchor_before(selection.start),
                end: buffer.anchor_after(selection.end),
                goal: SelectionGoal::None,
                id: selection.id,
                reversed: selection.reversed,
            });

            if new_text != old_text {
                edits.push((selection.start..selection.end, new_text));
            }
        }

        if edits.is_empty() {
            return;
        }

        self.transact(window, cx, |this, window, cx| {
            this.buffer.update(cx, |buffer, cx| {
                buffer.edit(edits, None, cx);
            });

            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select(new_selections);
            });

            this.request_autoscroll(Autoscroll::fit(), cx);
        });
    }

    pub fn duplicate(&mut self, upwards: bool, whole_lines: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }

        let display_map = self.display_map.update(cx, |map, cx| map.snapshot(cx));
        let buffer = display_map.buffer_snapshot();
        let selections = self.selections.all::<Point>(&display_map);

        let mut edits = Vec::new();
        let mut selections_iter = selections.iter().peekable();
        while let Some(selection) = selections_iter.next() {
            let mut rows = selection.spanned_rows(false, &display_map);
            // duplicate line-wise
            if whole_lines || selection.start == selection.end {
                // Avoid duplicating the same lines twice.
                while let Some(next_selection) = selections_iter.peek() {
                    let next_rows = next_selection.spanned_rows(false, &display_map);
                    if next_rows.start < rows.end {
                        rows.end = next_rows.end;
                        selections_iter.next().unwrap();
                    } else {
                        break;
                    }
                }

                // Copy the text from the selected row region and splice it either at the start
                // or end of the region.
                let start = Point::new(rows.start.0, 0);
                let end = Point::new(rows.end.previous_row().0, buffer.line_len(rows.end.previous_row()));

                let mut text = buffer.text_for_range(start..end).collect::<String>();

                let insert_location = if upwards {
                    // When duplicating upward, we need to insert before the current line.
                    // If we're on the last line and it doesn't end with a newline,
                    // we need to add a newline before the duplicated content.
                    let needs_leading_newline =
                        rows.end.0 >= buffer.max_point().row && buffer.max_point().column > 0 && !text.ends_with('\n');

                    if needs_leading_newline {
                        text.insert(0, '\n');
                        end
                    } else {
                        text.push('\n');
                        Point::new(rows.start.0, 0)
                    }
                } else {
                    text.push('\n');
                    start
                };
                edits.push((insert_location..insert_location, text));
            } else {
                // duplicate character-wise
                let start = selection.start;
                let end = selection.end;
                let text = buffer.text_for_range(start..end).collect::<String>();
                edits.push((selection.end..selection.end, text));
            }
        }

        self.transact(window, cx, |this, window, cx| {
            this.buffer.update(cx, |buffer, cx| {
                buffer.edit(edits, None, cx);
            });

            // When duplicating upward with whole lines, move the cursor to the duplicated line
            if upwards && whole_lines {
                let display_map = this.display_map.update(cx, |map, cx| map.snapshot(cx));

                this.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
                    let mut new_ranges = Vec::new();
                    let selections = s.all::<Point>(&display_map);
                    let mut selections_iter = selections.iter().peekable();

                    while let Some(first_selection) = selections_iter.next() {
                        // Group contiguous selections together to find the total row span
                        let mut group_selections = vec![first_selection];
                        let mut rows = first_selection.spanned_rows(false, &display_map);

                        while let Some(next_selection) = selections_iter.peek() {
                            let next_rows = next_selection.spanned_rows(false, &display_map);
                            if next_rows.start < rows.end {
                                rows.end = next_rows.end;
                                group_selections.push(selections_iter.next().unwrap());
                            } else {
                                break;
                            }
                        }

                        let row_count = rows.end.0 - rows.start.0;

                        // Move all selections in this group up by the total number of duplicated rows
                        for selection in group_selections {
                            let new_start =
                                Point::new(selection.start.row.saturating_sub(row_count), selection.start.column);

                            let new_end = Point::new(selection.end.row.saturating_sub(row_count), selection.end.column);

                            new_ranges.push(new_start..new_end);
                        }
                    }

                    s.select_ranges(new_ranges);
                });
            }

            this.request_autoscroll(Autoscroll::fit(), cx);
        });
    }

    pub fn duplicate_line_up(&mut self, _: &DuplicateLineUp, window: &mut Window, cx: &mut Context<Self>) {
        self.duplicate(true, true, window, cx);
    }

    pub fn duplicate_line_down(&mut self, _: &DuplicateLineDown, window: &mut Window, cx: &mut Context<Self>) {
        self.duplicate(false, true, window, cx);
    }

    pub fn duplicate_selection(&mut self, _: &DuplicateSelection, window: &mut Window, cx: &mut Context<Self>) {
        self.duplicate(false, false, window, cx);
    }

    pub fn move_line_up(&mut self, _: &MoveLineUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        if self.mode.is_single_line() {
            cx.propagate();
            return;
        }

        let display_map = self.display_map.update(cx, |map, cx| map.snapshot(cx));
        let buffer = self.buffer.read(cx).snapshot(cx);

        let mut edits = Vec::new();
        let mut unfold_ranges = Vec::new();
        let mut refold_creases = Vec::new();

        let selections = self.selections.all::<Point>(&display_map);
        let mut selections = selections.iter().peekable();
        let mut contiguous_row_selections = Vec::new();
        let mut new_selections = Vec::new();

        while let Some(selection) = selections.next() {
            // Find all the selections that span a contiguous row range
            let (start_row, end_row) =
                consume_contiguous_rows(&mut contiguous_row_selections, selection, &display_map, &mut selections);

            // Move the text spanned by the row range to be before the line preceding the row range
            if start_row.0 > 0 {
                let range_to_move = Point::new(start_row.previous_row().0, buffer.line_len(start_row.previous_row()))
                    ..Point::new(end_row.previous_row().0, buffer.line_len(end_row.previous_row()));
                let insertion_point = display_map.prev_line_boundary(Point::new(start_row.previous_row().0, 0)).0;

                // Don't move lines across excerpts
                if buffer.excerpt_containing(insertion_point..range_to_move.end).is_some() {
                    let text = buffer
                        .text_for_range(range_to_move.clone())
                        .flat_map(|s| s.chars())
                        .skip(1)
                        .chain(['\n'])
                        .collect::<String>();

                    edits.push((
                        buffer.anchor_after(range_to_move.start)..buffer.anchor_before(range_to_move.end),
                        String::new(),
                    ));
                    let insertion_anchor = buffer.anchor_after(insertion_point);
                    edits.push((insertion_anchor..insertion_anchor, text));

                    let row_delta = range_to_move.start.row - insertion_point.row + 1;

                    // Move selections up
                    new_selections.extend(contiguous_row_selections.drain(..).map(|mut selection| {
                        selection.start.row -= row_delta;
                        selection.end.row -= row_delta;
                        selection
                    }));

                    // Move folds up
                    unfold_ranges.push(range_to_move.clone());
                    for fold in display_map.folds_in_range(
                        buffer.anchor_before(range_to_move.start)..buffer.anchor_after(range_to_move.end),
                    ) {
                        let mut start = fold.range.start.to_point(&buffer);
                        let mut end = fold.range.end.to_point(&buffer);
                        start.row -= row_delta;
                        end.row -= row_delta;
                        refold_creases.push(Crease::simple(start..end, fold.placeholder.clone()));
                    }
                }
            }

            // If we didn't move line(s), preserve the existing selections
            new_selections.append(&mut contiguous_row_selections);
        }

        self.transact(window, cx, |this, window, cx| {
            this.unfold_ranges(&unfold_ranges, true, true, cx);
            this.buffer.update(cx, |buffer, cx| {
                for (range, text) in edits {
                    buffer.edit([(range, text)], None, cx);
                }
            });
            this.fold_creases(refold_creases, true, window, cx);
            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select(new_selections);
            })
        });
    }

    pub fn move_line_down(&mut self, _: &MoveLineDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        if self.mode.is_single_line() {
            cx.propagate();
            return;
        }

        let display_map = self.display_map.update(cx, |map, cx| map.snapshot(cx));
        let buffer = self.buffer.read(cx).snapshot(cx);

        let mut edits = Vec::new();
        let mut unfold_ranges = Vec::new();
        let mut refold_creases = Vec::new();

        let selections = self.selections.all::<Point>(&display_map);
        let mut selections = selections.iter().peekable();
        let mut contiguous_row_selections = Vec::new();
        let mut new_selections = Vec::new();

        while let Some(selection) = selections.next() {
            // Find all the selections that span a contiguous row range
            let (start_row, end_row) =
                consume_contiguous_rows(&mut contiguous_row_selections, selection, &display_map, &mut selections);

            // Move the text spanned by the row range to be after the last line of the row range
            if end_row.0 <= buffer.max_point().row {
                let range_to_move = MultiBufferPoint::new(start_row.0, 0)..MultiBufferPoint::new(end_row.0, 0);
                let insertion_point = display_map.next_line_boundary(MultiBufferPoint::new(end_row.0, 0)).0;

                // Don't move lines across excerpt boundaries
                if buffer.excerpt_containing(range_to_move.start..insertion_point).is_some() {
                    let mut text = String::from("\n");
                    text.extend(buffer.text_for_range(range_to_move.clone()));
                    text.pop(); // Drop trailing newline
                    edits.push((
                        buffer.anchor_after(range_to_move.start)..buffer.anchor_before(range_to_move.end),
                        String::new(),
                    ));
                    let insertion_anchor = buffer.anchor_after(insertion_point);
                    edits.push((insertion_anchor..insertion_anchor, text));

                    let row_delta = insertion_point.row - range_to_move.end.row + 1;

                    // Move selections down
                    new_selections.extend(contiguous_row_selections.drain(..).map(|mut selection| {
                        selection.start.row += row_delta;
                        selection.end.row += row_delta;
                        selection
                    }));

                    // Move folds down
                    unfold_ranges.push(range_to_move.clone());
                    for fold in display_map.folds_in_range(
                        buffer.anchor_before(range_to_move.start)..buffer.anchor_after(range_to_move.end),
                    ) {
                        let mut start = fold.range.start.to_point(&buffer);
                        let mut end = fold.range.end.to_point(&buffer);
                        start.row += row_delta;
                        end.row += row_delta;
                        refold_creases.push(Crease::simple(start..end, fold.placeholder.clone()));
                    }
                }
            }

            // If we didn't move line(s), preserve the existing selections
            new_selections.append(&mut contiguous_row_selections);
        }

        self.transact(window, cx, |this, window, cx| {
            this.unfold_ranges(&unfold_ranges, true, true, cx);
            this.buffer.update(cx, |buffer, cx| {
                for (range, text) in edits {
                    buffer.edit([(range, text)], None, cx);
                }
            });
            this.fold_creases(refold_creases, true, window, cx);
            this.change_selections(SelectionEffects::default(), window, cx, |s| s.select(new_selections));
        });
    }

    pub fn transpose(&mut self, _: &Transpose, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        let text_layout_details = &self.text_layout_details(window, cx);
        self.transact(window, cx, |this, window, cx| {
            let edits = this.change_selections(SelectionEffects::default(), window, cx, |s| {
                let mut edits: Vec<(Range<MultiBufferOffset>, String)> = Vec::default();
                s.move_with(&mut |display_map, selection| {
                    if !selection.is_empty() {
                        return;
                    }

                    let mut head = selection.head();
                    let mut transpose_offset = head.to_offset(display_map, Bias::Right);
                    if head.column() == display_map.line_len(head.row()) {
                        transpose_offset = display_map
                            .buffer_snapshot()
                            .clip_offset(transpose_offset.saturating_sub_usize(1), Bias::Left);
                    }

                    if transpose_offset == MultiBufferOffset(0) {
                        return;
                    }

                    *head.column_mut() += 1;
                    head = display_map.clip_point(head, Bias::Right);
                    let goal = SelectionGoal::HorizontalPosition(
                        display_map.x_for_display_point(head, text_layout_details).into(),
                    );
                    selection.collapse_to(head, goal);

                    let transpose_start =
                        display_map.buffer_snapshot().clip_offset(transpose_offset.saturating_sub_usize(1), Bias::Left);
                    if edits.last().is_none_or(|e| e.0.end <= transpose_start) {
                        let transpose_end =
                            display_map.buffer_snapshot().clip_offset(transpose_offset + 1usize, Bias::Right);
                        if let Some(ch) = display_map.buffer_snapshot().chars_at(transpose_start).next() {
                            edits.push((transpose_start..transpose_offset, String::new()));
                            edits.push((transpose_end..transpose_end, ch.to_string()));
                        }
                    }
                });
                edits
            });
            this.buffer.update(cx, |buffer, cx| buffer.edit(edits, None, cx));
            let selections = this.selections.all::<MultiBufferOffset>(&this.display_snapshot(cx));
            this.change_selections(SelectionEffects::default(), window, cx, |s| {
                s.select(selections);
            });
        });
    }

    #[allow(clippy::type_complexity)]
    fn restore_selections(
        &mut self,
        selections: Option<(Arc<[Selection<Anchor>]>, Option<AddSelectionsState>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((selections, add_selections_state)) = selections.filter(|(selections, _)| !selections.is_empty()) {
            self.with_selection_effects_deferred(window, cx, |editor, window, cx| {
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selection_collection| {
                    selection_collection.select_anchors_unexpanded(selections.to_vec());
                });
                editor.add_selections_state = add_selections_state;
            });
        }
    }

    pub fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) || self.toggle_saved_rename(false, window, cx) {
            return;
        }
        self.java_naming = None;

        if let Some(transaction_id) = self.buffer.update(cx, |buffer, cx| buffer.undo(cx)) {
            let transaction = self.selection_history.transaction(transaction_id);
            if transaction.is_none() {
                log::error!("No selection history for undone transaction; selection unchanged");
            }
            let selections = transaction
                .map(|transaction| (transaction.undo.clone(), transaction.undo_add_selections_state.clone()));
            self.restore_selections(selections, window, cx);
            self.request_autoscroll(Autoscroll::fit(), cx);
            self.unmark_text(window, cx);

            cx.emit(EditorEvent::Edited { transaction_id });
            cx.emit(EditorEvent::TransactionUndone { transaction_id });
        }
    }

    pub fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) || self.toggle_saved_rename(true, window, cx) {
            return;
        }

        if let Some(transaction_id) = self.buffer.update(cx, |buffer, cx| buffer.redo(cx)) {
            let selections = self.selection_history.transaction(transaction_id).and_then(|transaction| {
                transaction.redo.clone().map(|selections| (selections, transaction.redo_add_selections_state.clone()))
            });
            self.restore_selections(selections, window, cx);
            self.request_autoscroll(Autoscroll::fit(), cx);
            self.unmark_text(window, cx);

            cx.emit(EditorEvent::Edited { transaction_id });
        }
    }

    pub fn finalize_last_transaction(&mut self, cx: &mut Context<Self>) {
        self.buffer.update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
    }

    pub fn group_until_transaction(&mut self, tx_id: TransactionId, cx: &mut Context<Self>) {
        self.buffer.update(cx, |buffer, cx| buffer.group_until_transaction(tx_id, cx));
    }

    pub fn context_menu_first(&mut self, _: &ContextMenuFirst, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(context_menu) = self.context_menu.borrow_mut().as_mut() {
            context_menu.select_first(self.completion_provider.as_deref(), cx);
        }
    }

    pub fn context_menu_prev(&mut self, _: &ContextMenuPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(context_menu) = self.context_menu.borrow_mut().as_mut() {
            context_menu.select_prev(self.completion_provider.as_deref(), cx);
        }
    }

    pub fn context_menu_next(&mut self, _: &ContextMenuNext, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(context_menu) = self.context_menu.borrow_mut().as_mut() {
            context_menu.select_next(self.completion_provider.as_deref(), cx);
        }
    }

    pub fn context_menu_last(&mut self, _: &ContextMenuLast, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(context_menu) = self.context_menu.borrow_mut().as_mut() {
            context_menu.select_last(self.completion_provider.as_deref(), cx);
        }
    }

    pub fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) -> Option<Task<Result<()>>> {
        use language::ToOffset as _;

        let provider = self.semantics_provider.clone()?;
        if self.read_only(cx) {
            return Some(Task::ready(Err(anyhow!("This file is read-only, so nothing can be renamed"))));
        }
        let selection = *self.selections.newest_anchor();
        let cursor = self.rename_target_anchor(&selection, cx);
        let (cursor_buffer, cursor_buffer_position) = self.buffer.read(cx).text_anchor_for_position(cursor, cx)?;
        let (head_buffer, head_buffer_position) =
            self.buffer.read(cx).text_anchor_for_position(selection.head(), cx)?;
        let (tail_buffer, cursor_buffer_position_end) =
            self.buffer.read(cx).text_anchor_for_position(selection.tail(), cx)?;
        if tail_buffer != cursor_buffer || head_buffer != cursor_buffer {
            return None;
        }

        let snapshot = cursor_buffer.read(cx).snapshot();
        let cursor_buffer_offset = cursor_buffer_position.to_offset(&snapshot);
        let head_buffer_offset = head_buffer_position.to_offset(&snapshot);
        let cursor_buffer_offset_end = cursor_buffer_position_end.to_offset(&snapshot);
        let prepare_rename = provider.range_for_rename(&cursor_buffer, cursor_buffer_position, cx);
        drop(snapshot);

        Some(cx.spawn_in(window, async move |this, cx| {
            let rename_target = prepare_rename.await?;
            if let Some(RenameTarget { range: rename_range, language_server_id }) = rename_target {
                this.update_in(cx, |this, window, cx| {
                    let snapshot = cursor_buffer.read(cx).snapshot();
                    let rename_buffer_range = rename_range.to_offset(&snapshot);
                    let cursor_offset_in_rename_range = cursor_buffer_offset.saturating_sub(rename_buffer_range.start);
                    let head_offset_in_rename_range = head_buffer_offset.saturating_sub(rename_buffer_range.start);
                    let tail_offset_in_rename_range =
                        cursor_buffer_offset_end.saturating_sub(rename_buffer_range.start);

                    this.take_rename(false, window, cx);
                    let buffer = this.buffer.read(cx).read(cx);
                    let cursor_offset = cursor.to_offset(&buffer);
                    let rename_start = cursor_offset.saturating_sub_usize(cursor_offset_in_rename_range);
                    let rename_end = rename_start + rename_buffer_range.len();
                    let range = buffer.anchor_before(rename_start)..buffer.anchor_after(rename_end);
                    let mut old_highlight_id = None;
                    let old_name: Arc<str> = buffer
                        .chunks(rename_start..rename_end, LanguageAwareStyling { tree_sitter: true, diagnostics: true })
                        .map(|chunk| {
                            if old_highlight_id.is_none() {
                                old_highlight_id = chunk.syntax_highlight_id;
                            }
                            chunk.text
                        })
                        .collect::<String>()
                        .into();

                    drop(buffer);

                    // Position the selection in the rename editor so that it matches the current selection.
                    this.show_local_selections = false;
                    let rename_editor = cx.new(|cx| {
                        let mut editor = Editor::single_line(window, cx);
                        editor.buffer.update(cx, |buffer, cx| {
                            buffer.edit([(MultiBufferOffset(0)..MultiBufferOffset(0), old_name.clone())], None, cx)
                        });
                        let head_offset_in_rename_range = MultiBufferOffset(head_offset_in_rename_range);
                        let tail_offset_in_rename_range = MultiBufferOffset(tail_offset_in_rename_range);
                        let rename_selection_range = match head_offset_in_rename_range.cmp(&tail_offset_in_rename_range)
                        {
                            Ordering::Equal => {
                                editor.select_all(&SelectAll, window, cx);
                                return editor;
                            }
                            Ordering::Less => head_offset_in_rename_range..tail_offset_in_rename_range,
                            Ordering::Greater => tail_offset_in_rename_range..head_offset_in_rename_range,
                        };
                        if rename_selection_range.end.0 > old_name.len() {
                            editor.select_all(&SelectAll, window, cx);
                        } else {
                            editor.change_selections(SelectionEffects::default(), window, cx, |s| {
                                s.select_ranges([rename_selection_range]);
                            });
                        }
                        editor
                    });
                    cx.subscribe(&rename_editor, |_, _, e: &EditorEvent, cx| {
                        if e == &EditorEvent::Focused {
                            cx.emit(EditorEvent::FocusedIn)
                        }
                    })
                    .detach();

                    let write_highlights = this.clear_background_highlights(HighlightKey::DocumentHighlightWrite, cx);
                    let read_highlights = this.clear_background_highlights(HighlightKey::DocumentHighlightRead, cx);
                    let ranges = write_highlights
                        .iter()
                        .flat_map(|(_, ranges)| ranges.iter())
                        .chain(read_highlights.iter().flat_map(|(_, ranges)| ranges.iter()))
                        .cloned()
                        .collect();

                    this.highlight_text(
                        HighlightKey::Rename,
                        ranges,
                        HighlightStyle { fade_out: Some(0.6), ..Default::default() },
                        cx,
                    );
                    let rename_focus_handle = rename_editor.focus_handle(cx);
                    window.focus(&rename_focus_handle, cx);
                    let block_id = this.insert_blocks(
                        [BlockProperties {
                            style: BlockStyle::Flex,
                            placement: BlockPlacement::Below(range.start),
                            height: Some(1),
                            render: Arc::new({
                                let rename_editor = rename_editor.clone();
                                move |cx: &mut BlockContext| {
                                    let mut text_style = cx.editor_style.text.clone();
                                    if let Some(highlight_style) =
                                        old_highlight_id.and_then(|h| cx.editor_style.syntax.get(h).copied())
                                    {
                                        text_style = text_style.highlight(highlight_style);
                                    }
                                    div()
                                        .block_mouse_except_scroll()
                                        .pl(cx.anchor_x)
                                        .child(EditorElement::new(
                                            &rename_editor,
                                            EditorStyle {
                                                background: cx.theme().system().transparent,
                                                cursor_colors: cx.editor_style.cursor_colors,
                                                text: text_style,
                                                scrollbar_width: cx.editor_style.scrollbar_width,
                                                syntax: cx.editor_style.syntax,
                                                status: cx.editor_style.status.clone(),
                                                inlay_hints_style: HighlightStyle {
                                                    font_weight: Some(FontWeight::BOLD),
                                                    ..make_inlay_hints_style(cx.app)
                                                },
                                                ..EditorStyle::default()
                                            },
                                        ))
                                        .into_any_element()
                                }
                            }),
                            priority: 0,
                        }],
                        Some(Autoscroll::fit()),
                        cx,
                    )[0];
                    this.pending_rename =
                        Some(RenameState { range, old_name, editor: rename_editor, language_server_id, block_id });
                })?;
            }

            Ok(())
        }))
    }

    pub fn confirm_rename(
        &mut self,
        _: &ConfirmRename,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        if self.read_only(cx) {
            return None;
        }
        let rename = self.take_rename(false, window, cx)?;
        let new_name = rename.editor.read(cx).text(cx);
        if new_name.trim().is_empty() {
            return Some(Task::ready(Ok(())));
        }

        let workspace = self.workspace()?.downgrade();
        let (buffer, start) = self.buffer.read(cx).text_anchor_for_position(rename.range.start, cx)?;
        let (end_buffer, _) = self.buffer.read(cx).text_anchor_for_position(rename.range.end, cx)?;
        if buffer != end_buffer {
            return None;
        }

        let names = (rename.old_name.to_string(), new_name.clone());
        let project = self.project.clone()?;
        if Project::is_java(&buffer, cx) {
            let planned = project.update(cx, |project, cx| project.plan_java_rename(&buffer, start, new_name, cx));
            return Some(cx.spawn_in(window, async move |_, cx| {
                let review = planned.await?;
                workspace.update_in(cx, |workspace, window, cx| Self::open_rename_review(review, workspace, window, cx))
            }));
        }
        let unsaved_before = project.read(cx).unsaved_buffers(cx);
        let rename = self.semantics_provider.as_ref()?.perform_rename(
            &buffer,
            start,
            new_name,
            rename.language_server_id,
            cx,
        )?;

        Some(cx.spawn_in(window, async move |editor, cx| {
            let transaction = rename.await?;
            if !transaction.0.is_empty() {
                Self::save_rename(&editor, names, transaction, &unsaved_before, 0, &project, workspace, cx).await?;
            }

            editor.update(cx, |editor, cx| {
                editor.refresh_document_highlights(cx);
            })?;
            Ok(())
        }))
    }

    /// Saves a rename that was just made in the buffers and tells what was done. `unsure`: how many
    /// more places may have needed it.
    #[allow(clippy::too_many_arguments)]
    async fn save_rename(
        editor: &WeakEntity<Self>,
        names: (String, String),
        transaction: ProjectTransaction,
        unsaved_before: &FxHashSet<Entity<Buffer>>,
        unsure: usize,
        project: &Entity<Project>,
        workspace: WeakEntity<Workspace>,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let edits = transaction.clone();
        let title = format!("Rename: {} → {}", names.0, names.1);
        let (id, saved) = project.update(cx, |project, cx| project.save_rename(names, transaction, unsaved_before, cx));
        let mut report = saved.await;
        if unsure > 0 {
            let places =
                if unsure == 1 { "1 uncertain place was".into() } else { format!("{unsure} uncertain places were") };
            report.message = format!("{}. {places} left as before", report.message);
        }
        let unsaved: Vec<_> = edits.0.into_iter().filter(|(buffer, _)| report.unsaved.contains(buffer)).collect();
        show_rename_report(report, Some(id), project, &workspace, cx)?;
        // What couldn't be saved stays in sight, even of files that weren't open.
        let unsaved = ProjectTransaction(unsaved.into_iter().collect(), Vec::new());
        Self::open_project_transaction(editor, workspace, unsaved, title, cx).await
    }

    /// Undoes (or redoes) in every file when the last change at the cursor is a saved rename.
    fn toggle_saved_rename(&mut self, redo: bool, window: &Window, cx: &mut Context<Self>) -> bool {
        let head = self.selections.newest_anchor().head();
        let (Some(project), Some(workspace)) = (self.project.clone(), self.workspace()) else {
            return false;
        };
        let Some((buffer, _)) = self.buffer.read(cx).text_anchor_for_position(head, cx) else {
            return false;
        };
        let Some(id) = project.read(cx).saved_rename_at(&buffer, redo, cx) else {
            return false;
        };
        toggle_saved_rename(id, project, workspace.downgrade(), window, cx);
        self.request_autoscroll(Autoscroll::fit(), cx);
        true
    }

    fn take_rename(&mut self, moving_cursor: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<RenameState> {
        let rename = self.pending_rename.take()?;
        if rename.editor.focus_handle(cx).is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }

        self.remove_blocks([rename.block_id].into_iter().collect(), Some(Autoscroll::fit()), cx);
        self.clear_highlights(HighlightKey::Rename, cx);
        self.show_local_selections = true;

        if moving_cursor {
            let cursor_in_rename_editor = rename.editor.update(cx, |editor, cx| {
                editor.selections.newest::<MultiBufferOffset>(&editor.display_snapshot(cx)).head()
            });

            // Update the selection to match the position of the selection inside
            // the rename editor.
            let snapshot = self.buffer.read(cx).read(cx);
            let rename_range = rename.range.to_offset(&snapshot);
            let cursor_in_editor =
                snapshot.clip_offset(rename_range.start + cursor_in_rename_editor, Bias::Left).min(rename_range.end);
            drop(snapshot);

            self.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
                s.select_ranges(vec![cursor_in_editor..cursor_in_editor])
            });
        } else {
            self.refresh_document_highlights(cx);
        }

        Some(rename)
    }

    pub const fn pending_rename(&self) -> Option<&RenameState> {
        self.pending_rename.as_ref()
    }

    fn can_format_selections(&self, cx: &App) -> bool {
        if !self.mode.is_full() {
            return false;
        }

        let Some(project) = &self.project else {
            return false;
        };

        let project = project.read(cx);
        let multi_buffer = self.buffer.read(cx);
        let snapshot = multi_buffer.snapshot(cx);

        self.selections
            .disjoint_anchor_ranges()
            .flat_map(|range| [range.start, range.end])
            .filter_map(|anchor| snapshot.anchor_to_buffer_anchor(anchor))
            .filter_map(|(_, buffer_snapshot)| multi_buffer.buffer(buffer_snapshot.buffer_id()))
            .any(|buffer| project.supports_range_formatting(&buffer, cx))
    }

    fn format(&self, _: &Format, window: &Window, cx: &mut Context<Self>) -> Option<Task<Result<()>>> {
        if self.read_only(cx) {
            return None;
        }

        let project = self.project.clone()?;

        Some(self.perform_format(
            project,
            FormatTrigger::Manual,
            FormatTarget::Buffers(self.buffer.read(cx).all_buffers()),
            window,
            cx,
        ))
    }

    fn format_selections(
        &self,
        _: &FormatSelections,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        if self.read_only(cx) {
            return None;
        }

        let project = self.project.clone()?;

        let ranges = self
            .selections
            .all_adjusted(&self.display_snapshot(cx))
            .into_iter()
            .map(|selection| selection.range())
            .collect_vec();

        Some(self.perform_format(project, FormatTrigger::Manual, FormatTarget::Ranges(ranges), window, cx))
    }

    fn perform_format(
        &self,
        project: Entity<Project>,
        trigger: FormatTrigger,
        target: FormatTarget,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        if self.read_only(cx) {
            return Task::ready(Ok(()));
        }
        let buffer = self.buffer.clone();
        let (mut buffers, target) = match target {
            FormatTarget::Buffers(buffers) => (buffers, LspFormatTarget::Buffers),
            FormatTarget::Ranges(selection_ranges) => {
                let multi_buffer = buffer.read(cx);
                let snapshot = multi_buffer.read(cx);
                let mut buffers = FxHashSet::default();
                let mut buffer_id_to_ranges: BTreeMap<BufferId, Vec<Range<text::Anchor>>> = BTreeMap::new();
                for selection_range in selection_ranges {
                    for (buffer_snapshot, buffer_range, _) in
                        snapshot.range_to_buffer_ranges(selection_range.start..selection_range.end)
                    {
                        let buffer_id = buffer_snapshot.buffer_id();
                        let start = buffer_snapshot.anchor_before(buffer_range.start);
                        let end = buffer_snapshot.anchor_after(buffer_range.end);
                        buffers.insert(multi_buffer.buffer(buffer_id).unwrap());
                        buffer_id_to_ranges
                            .entry(buffer_id)
                            .and_modify(|buffer_ranges| buffer_ranges.push(start..end))
                            .or_insert_with(|| vec![start..end]);
                    }
                }
                (buffers, LspFormatTarget::Ranges(buffer_id_to_ranges))
            }
        };

        buffers.retain(|buffer| !buffer.read(cx).read_only());

        let transaction_id_prev = buffer.read(cx).last_transaction_id(cx);
        let (selections_prev, add_selections_state_prev) = transaction_id_prev
            .and_then(|transaction_id_prev| {
                // default to selections as they were after the last edit, if we have them,
                // instead of how they are now.
                // This will make it so that editing, moving somewhere else, formatting, then undoing the format
                // will take you back to where you made the last edit, instead of staying where you scrolled
                self.selection_history
                    .transaction(transaction_id_prev)
                    .map(|transaction| (transaction.undo.clone(), transaction.undo_add_selections_state.clone()))
            })
            .unwrap_or_else(|| (self.selections.disjoint_anchors_arc(), self.add_selections_state.clone()));

        let mut timeout = cx.background_executor().timer(FORMAT_TIMEOUT).fuse();
        let format = project.update(cx, |project, cx| project.format(buffers, target, true, trigger, cx));

        cx.spawn_in(window, async move |editor, cx| {
            let transaction = futures::select_biased! {
                transaction = format.log_err().fuse() => transaction,
                () = timeout => {
                    log::warn!("timed out waiting for formatting");
                    None
                }
            };

            buffer.update(cx, |buffer, cx| {
                if let Some(transaction) = transaction
                    && !buffer.is_singleton()
                {
                    buffer.push_transaction(&transaction.0, cx);
                }
                cx.notify();
            });

            if let Some(transaction_id_now) = buffer.read_with(cx, |b, cx| b.last_transaction_id(cx)) {
                let has_new_transaction = transaction_id_prev != Some(transaction_id_now);
                if has_new_transaction {
                    editor
                        .update(cx, |editor, _| {
                            editor.selection_history.insert_transaction(
                                transaction_id_now,
                                selections_prev,
                                add_selections_state_prev,
                            );
                        })
                        .ok();
                }
            }

            Ok(())
        })
    }

    fn organize_imports(
        &self,
        _: &OrganizeImports,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        if self.read_only(cx) {
            return None;
        }
        if let Some(buffer) = self.buffer.read(cx).as_singleton()
            && Project::is_java(&buffer, cx)
        {
            self.remove_unused_java_imports(buffer, cx);
            return Some(Task::ready(Ok(())));
        }
        let project = self.project.clone()?;
        Some(self.perform_code_action_kind(project, CodeActionKind::SOURCE_ORGANIZE_IMPORTS, window, cx))
    }

    fn perform_code_action_kind(
        &self,
        project: Entity<Project>,
        kind: CodeActionKind,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        let buffer = self.buffer.clone();
        let buffers = buffer.read(cx).all_buffers();
        let mut timeout = cx.background_executor().timer(CODE_ACTION_TIMEOUT).fuse();
        let apply_action = project.update(cx, |project, cx| project.apply_code_action_kind(buffers, kind, true, cx));
        cx.spawn_in(window, async move |_, cx| {
            let transaction = futures::select_biased! {
                () = timeout => {
                    log::warn!("timed out waiting for executing code action");
                    None
                }
                transaction = apply_action.log_err().fuse() => transaction,
            };
            buffer.update(cx, |buffer, cx| {
                // check if we need this
                if let Some(transaction) = transaction
                    && !buffer.is_singleton()
                {
                    buffer.push_transaction(&transaction.0, cx);
                }
                cx.notify();
            });
            Ok(())
        })
    }

    fn restart_language_server(&mut self, _: &RestartLanguageServer, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.project.clone() {
            self.buffer.update(cx, |multi_buffer, cx| {
                project.update(cx, |project, cx| {
                    project.restart_language_servers_for_buffers(
                        multi_buffer.all_buffers().into_iter().collect(),
                        FxHashSet::default(),
                        cx,
                    );
                });
            })
        }
    }

    fn stop_language_server(&mut self, _: &StopLanguageServer, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.project.clone() {
            self.buffer.update(cx, |multi_buffer, cx| {
                project.update(cx, |project, cx| {
                    project.stop_language_servers_for_buffers(
                        multi_buffer.all_buffers().into_iter().collect(),
                        FxHashSet::default(),
                        cx,
                    );
                });
            });
        }
    }

    fn cancel_language_server_work(
        workspace: &mut Workspace,
        _: &actions::CancelLanguageServerWork,
        _: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let project = workspace.project();
        let buffers = workspace
            .active_item(cx)
            .and_then(|item| item.act_as::<Editor>(cx))
            .map_or(FxHashSet::default(), |editor| editor.read(cx).buffer.read(cx).all_buffers());
        project.update(cx, |project, cx| {
            project.cancel_language_server_work_for_buffers(buffers, cx);
        });
    }

    fn show_character_palette(&mut self, _: &ShowCharacterPalette, window: &mut Window, _: &mut Context<Self>) {
        window.show_character_palette();
    }

    /// Whether this editor shows the minimap when it is turned on.
    pub fn supports_minimap(&self, cx: &App) -> bool {
        self.minimap_visibility.visible() && self.buffer_kind(cx) == ItemBufferKind::Singleton
    }

    pub fn toggle_minimap(&mut self, _: &ToggleMinimap, _: &mut Window, cx: &mut Context<Editor>) {
        let shown = !minimap_shown(cx);
        cx.set_global(GlobalMinimapShown(shown));
        cx.background_spawn(async move { save_minimap_shown(shown, &minimap_off_file()).log_err() }).detach();
        cx.refresh_windows();
    }

    pub fn transact(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) -> Option<TransactionId> {
        self.with_selection_effects_deferred(window, cx, |this, window, cx| {
            this.start_transaction_at(Instant::now(), window, cx);
            update(this, window, cx);
            this.end_transaction_at(Instant::now(), cx)
        })
    }

    pub fn start_transaction_at(
        &mut self,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TransactionId> {
        self.end_selection(window, cx);
        if let Some(tx_id) = self.buffer.update(cx, |buffer, cx| buffer.start_transaction_at(now, cx)) {
            self.selection_history.insert_transaction(
                tx_id,
                self.selections.disjoint_anchors_arc(),
                self.add_selections_state.clone(),
            );
            cx.emit(EditorEvent::TransactionBegun { transaction_id: tx_id });
            Some(tx_id)
        } else {
            None
        }
    }

    pub fn end_transaction_at(&mut self, now: Instant, cx: &mut Context<Self>) -> Option<TransactionId> {
        if let Some(transaction_id) = self.buffer.update(cx, |buffer, cx| buffer.end_transaction_at(now, cx)) {
            if let Some(transaction) = self.selection_history.transaction_mut(transaction_id) {
                transaction.redo = Some(self.selections.disjoint_anchors_arc());
                transaction.redo_add_selections_state.clone_from(&self.add_selections_state);
            } else {
                log::error!("unexpectedly ended a transaction that wasn't started by this editor");
            }

            self.group_naming(cx);
            cx.emit(EditorEvent::Edited { transaction_id });
            Some(transaction_id)
        } else {
            None
        }
    }

    pub fn toggle_focus(
        workspace: &mut Workspace,
        _: &actions::ToggleFocus,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let Some(item) = workspace.recent_active_item_by_type::<Self>(cx) else {
            return;
        };
        workspace.activate_item(&item, true, true, window, cx);
    }

    pub fn set_gutter_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if hovered != self.gutter_hovered {
            self.gutter_hovered = hovered;
            cx.notify();
        }
    }

    pub fn insert_blocks(
        &mut self,
        blocks: impl IntoIterator<Item = BlockProperties<Anchor>>,
        autoscroll: Option<Autoscroll>,
        cx: &mut Context<Self>,
    ) -> Vec<CustomBlockId> {
        let blocks = self.display_map.update(cx, |display_map, cx| display_map.insert_blocks(blocks, cx));
        self.inlay_hint_visibility_changed(cx);
        if let Some(autoscroll) = autoscroll {
            self.request_autoscroll(autoscroll, cx);
        }
        cx.notify();
        blocks
    }

    pub fn resize_blocks(
        &mut self,
        heights: FxHashMap<CustomBlockId, u32>,
        autoscroll: Option<Autoscroll>,
        cx: &mut Context<Self>,
    ) {
        self.display_map.update(cx, |display_map, cx| display_map.resize_blocks(heights, cx));
        if let Some(autoscroll) = autoscroll {
            self.request_autoscroll(autoscroll, cx);
        }
        cx.notify();
    }

    pub fn replace_blocks(
        &mut self,
        renderers: FxHashMap<CustomBlockId, RenderBlock>,
        autoscroll: Option<Autoscroll>,
        cx: &mut Context<Self>,
    ) {
        self.display_map.update(cx, |display_map, _cx| display_map.replace_blocks(renderers));
        if let Some(autoscroll) = autoscroll {
            self.request_autoscroll(autoscroll, cx);
        }
        cx.notify();
    }

    pub fn remove_blocks(
        &mut self,
        block_ids: FxHashSet<CustomBlockId>,
        autoscroll: Option<Autoscroll>,
        cx: &mut Context<Self>,
    ) {
        self.display_map.update(cx, |display_map, cx| display_map.remove_blocks(block_ids, cx));
        self.inlay_hint_visibility_changed(cx);
        if let Some(autoscroll) = autoscroll {
            self.request_autoscroll(autoscroll, cx);
        }
        cx.notify();
    }

    pub fn row_for_block(&self, block_id: CustomBlockId, cx: &mut Context<Self>) -> Option<DisplayRow> {
        self.display_map.update(cx, |map, cx| map.row_for_block(block_id, cx))
    }

    pub(crate) fn set_focused_block(&mut self, focused_block: FocusedBlock) {
        self.focused_block = Some(focused_block);
    }

    pub(crate) const fn take_focused_block(&mut self) -> Option<FocusedBlock> {
        self.focused_block.take()
    }

    pub fn longest_row(&self, cx: &mut App) -> DisplayRow {
        self.display_map.update(cx, |map, cx| map.snapshot(cx)).longest_row()
    }

    pub fn max_point(&self, cx: &mut App) -> DisplayPoint {
        self.display_map.update(cx, |map, cx| map.snapshot(cx)).max_point()
    }

    pub fn text(&self, cx: &App) -> String {
        self.buffer.read(cx).read(cx).text()
    }

    pub fn is_empty(&self, cx: &App) -> bool {
        self.buffer.read(cx).read(cx).is_empty()
    }

    pub fn text_option(&self, cx: &App) -> Option<String> {
        let text = self.text(cx);
        let text = text.trim();

        if text.is_empty() {
            return None;
        }

        Some(text.to_string())
    }

    pub fn set_text(&mut self, text: impl Into<Arc<str>>, window: &mut Window, cx: &mut Context<Self>) {
        self.transact(window, cx, |this, _, cx| {
            this.buffer
                .read(cx)
                .as_singleton()
                .expect("you can only call set_text on editors for singleton buffers")
                .update(cx, |buffer, cx| buffer.set_text(text, cx));
        });
    }

    pub fn display_text(&self, cx: &mut App) -> String {
        self.display_map.update(cx, |map, cx| map.snapshot(cx)).text()
    }

    fn create_minimap(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Self>> {
        (self.buffer_kind(cx) == ItemBufferKind::Singleton).then(|| self.initialize_new_minimap(window, cx))
    }

    fn initialize_new_minimap(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Self> {
        const MINIMAP_FONT_WEIGHT: gpui::FontWeight = gpui::FontWeight::BLACK;

        let mut minimap = Editor::new_internal(
            EditorMode::Minimap { parent: cx.weak_entity() },
            self.buffer.clone(),
            None,
            Some(self.display_map.clone()),
            window,
            cx,
        );
        let my_snapshot = self.display_map.update(cx, |map, cx| map.snapshot(cx));
        let minimap_snapshot = minimap.display_map.update(cx, |map, cx| map.snapshot(cx));
        minimap.scroll_manager.clone_state(&self.scroll_manager, &my_snapshot, &minimap_snapshot, cx);
        minimap.set_text_style_refinement(TextStyleRefinement {
            font_size: Some(MINIMAP_FONT_SIZE),
            font_weight: Some(MINIMAP_FONT_WEIGHT),
            ..Default::default()
        });
        cx.new(|_| minimap)
    }

    pub fn minimap(&self, cx: &App) -> Option<&Entity<Self>> {
        self.minimap.as_ref().filter(|_| self.minimap_visibility.visible() && minimap_shown(cx))
    }

    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.display_map.read(cx).masked != masked {
            self.display_map.update(cx, |map, _| map.masked = masked);
        }
        cx.notify()
    }

    fn target_file<'a>(&self, cx: &'a App) -> Option<&'a dyn language::LocalFile> {
        self.active_buffer(cx)?.read(cx).file().and_then(|f| f.as_local())
    }

    fn reveal_in_finder(&mut self, _: &RevealInFileManager, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.target_file_abs_path(cx) {
            if let Some(project) = self.project() {
                project.update(cx, |project, cx| project.reveal_path(&path, cx));
            } else {
                cx.reveal_path(&path);
            }
        }
    }

    fn copy_path(&mut self, _: &CopyPath, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.target_file_abs_path(cx)
            && let Some(path) = path.to_str()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(path.to_string()));
        } else {
            cx.propagate();
        }
    }

    fn copy_relative_path(&mut self, _: &CopyRelativePath, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.active_buffer(cx).and_then(|buffer| Some(buffer.read(cx).file()?.path().clone())) {
            cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
        } else {
            cx.propagate();
        }
    }

    pub fn copy_file_name_without_extension(
        &mut self,
        _: &CopyFileNameWithoutExtension,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(file_stem) = self.active_buffer(cx).and_then(|buffer| {
            let file = buffer.read(cx).file()?;
            Path::new(file.file_name(cx)).file_stem()?.to_str()
        }) {
            cx.write_to_clipboard(ClipboardItem::new_string(file_stem.to_string()));
        }
    }

    pub fn copy_file_name(&mut self, _: &CopyFileName, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(file_name) = self.active_buffer(cx).and_then(|buffer| {
            let file = buffer.read(cx).file()?;
            Some(file.file_name(cx))
        }) {
            cx.write_to_clipboard(ClipboardItem::new_string(file_name.to_string()));
        }
    }

    pub fn copy_file_location(&mut self, _: &CopyFileLocation, _: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selections.newest::<Point>(&self.display_snapshot(cx));
        if let Some(file_location) = self.file_location(selection.range(), selection.head(), cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(file_location));
        }
    }

    pub fn copy_reference(&mut self, _: &CopyReference, _: &mut Window, cx: &mut Context<Self>) {
        let head = self.selections.newest::<Point>(&self.display_snapshot(cx)).head();
        let line = self.file_location(head..head, head, cx);
        let position = self.buffer.read(cx).text_anchor_for_position(head, cx);
        let name = match (position, &self.project) {
            (Some((buffer, position)), Some(project)) => {
                project.update(cx, |project, cx| project.java_reference(&buffer, position, cx))
            }
            _ => Task::ready(Ok(None)),
        };
        cx.spawn(async move |editor, cx| {
            let name = name.await;
            editor
                .update(cx, |editor, cx| {
                    let copied = references::reference_to_copy(name, line);
                    if let Ok(reference) = &copied {
                        cx.write_to_clipboard(ClipboardItem::new_string(reference.clone()));
                    }
                    editor.say(copied.map_or_else(|why| why, |reference| format!("Copied {reference}")), cx);
                })
                .ok();
        })
        .detach();
    }

    /// Copies `path:line` for the clicked gutter row, or `path:start-end` when the
    /// newest selection spans multiple lines and covers that row.
    fn copy_file_location_at_row(&mut self, row: DisplayRow, cx: &mut Context<Self>) {
        let display_snapshot = self.display_snapshot(cx);
        let point = display_snapshot.display_point_to_point(row.as_display_point(), Bias::Left);
        let selection = self.selections.newest::<Point>(&display_snapshot);
        let range = selection.range();
        let range = if range.start.row != range.end.row && (range.start.row..=range.end.row).contains(&point.row) {
            range
        } else {
            point..point
        };
        if let Some(file_location) = self.file_location(range, point, cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(file_location));
            self.gutter_copied_row = (
                Some(row),
                Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(GUTTER_COPIED_STATE_DURATION).await;
                    this.update(cx, |this, cx| {
                        this.gutter_copied_row = (None, None);
                        cx.notify();
                    })
                    .ok();
                })),
            );
            cx.notify();
        }
    }

    fn file_location(&self, range: Range<Point>, cursor: Point, cx: &App) -> Option<String> {
        let multi_buffer_snapshot = self.buffer.read(cx).snapshot(cx);
        let (buffer, range) = multi_buffer_snapshot.range_to_buffer_range(range).or_else(|| {
            // A range that spans multiple buffers has no single location,
            // so fall back to the buffer the cursor is in.
            let (buffer, point) = multi_buffer_snapshot.point_to_buffer_point(cursor)?;
            Some((buffer, point..point))
        })?;

        let start_line = range.start.row + 1;
        let end_line = range.end.row + 1;

        let end_line = if range.end.column == 0 && end_line > start_line { end_line - 1 } else { end_line };

        let path = buffer.file()?.path().display();

        Some(if start_line == end_line {
            format!("{path}:{start_line}")
        } else {
            format!("{path}:{start_line}-{end_line}")
        })
    }

    pub fn insert_uuid_v4(&mut self, _: &InsertUuidV4, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_uuid(UuidVersion::V4, window, cx);
    }

    pub fn insert_uuid_v7(&mut self, _: &InsertUuidV7, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_uuid(UuidVersion::V7, window, cx);
    }

    fn insert_uuid(&mut self, version: UuidVersion, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        self.transact(window, cx, |this, _window, cx| {
            let edits = this.selections.all::<Point>(&this.display_snapshot(cx)).into_iter().map(|selection| {
                let uuid = match version {
                    UuidVersion::V4 => uuid::Uuid::new_v4(),
                    UuidVersion::V7 => uuid::Uuid::now_v7(),
                };

                (selection.range(), uuid.to_string())
            });
            this.edit(edits, cx);
        });
    }

    pub fn open_selections_in_multibuffer(
        &mut self,
        _: &OpenSelectionsInMultibuffer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let multibuffer = self.buffer.read(cx);

        let Some(buffer) = multibuffer.as_singleton() else {
            return;
        };
        let buffer_snapshot = buffer.read(cx).snapshot();

        let Some(workspace) = self.workspace() else {
            return;
        };

        let title = multibuffer.title(cx).to_string();

        let locations = self
            .selections
            .all_anchors(&self.display_snapshot(cx))
            .iter()
            .map(|selection| {
                (
                    buffer.clone(),
                    (selection.start.text_anchor_in(&buffer_snapshot)..selection.end.text_anchor_in(&buffer_snapshot))
                        .to_point(buffer.read(cx)),
                )
            })
            .into_group_map();

        cx.spawn_in(window, async move |_, cx| {
            workspace.update_in(cx, |workspace, window, cx| {
                Self::open_locations_in_multibuffer(
                    workspace,
                    locations,
                    format!("Selections for '{title}'"),
                    false,
                    MultibufferSelectionMode::All,
                    window,
                    cx,
                );
            })
        })
        .detach();
    }

    /// Adds a row highlight for the given range. If a row has multiple highlights, the
    /// last highlight added will be used.
    ///
    /// If the range ends at the beginning of a line, then that line will not be highlighted.
    pub fn highlight_rows<T: 'static>(
        &mut self,
        range: Range<Anchor>,
        color: fn(&App) -> Hsla,
        options: RowHighlightOptions,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.buffer().read(cx).snapshot(cx);
        let row_highlights = self.highlighted_rows.entry(TypeId::of::<T>()).or_default();
        let ix = row_highlights.binary_search_by(|highlight| {
            Ordering::Equal
                .then_with(|| highlight.range.start.cmp(&range.start, &snapshot))
                .then_with(|| highlight.range.end.cmp(&range.end, &snapshot))
        });

        if let Err(mut ix) = ix {
            let index = post_inc(&mut self.highlight_order);

            // If this range intersects with the preceding highlight, then merge it with
            // the preceding highlight. Otherwise insert a new highlight.
            let mut merged = false;
            if ix > 0 {
                let prev_highlight = &mut row_highlights[ix - 1];
                if prev_highlight.range.end.cmp(&range.start, &snapshot).is_ge() {
                    ix -= 1;
                    if prev_highlight.range.end.cmp(&range.end, &snapshot).is_lt() {
                        prev_highlight.range.end = range.end;
                    }
                    merged = true;
                    prev_highlight.index = index;
                    prev_highlight.color = color;
                    prev_highlight.options = options;
                }
            }

            if !merged {
                row_highlights.insert(ix, RowHighlight { range, index, color, options, type_id: TypeId::of::<T>() });
            }

            // If any of the following highlights intersect with this one, merge them.
            while let Some(next_highlight) = row_highlights.get(ix + 1) {
                let highlight = &row_highlights[ix];
                if next_highlight.range.start.cmp(&highlight.range.end, &snapshot).is_le() {
                    if next_highlight.range.end.cmp(&highlight.range.end, &snapshot).is_gt() {
                        row_highlights[ix].range.end = next_highlight.range.end;
                    }
                    row_highlights.remove(ix + 1);
                } else {
                    break;
                }
            }
        }
    }

    /// Remove any highlighted row ranges of the given type that intersect the
    /// given ranges.
    pub fn remove_highlighted_rows<T: 'static>(
        &mut self,
        ranges_to_remove: Vec<Range<Anchor>>,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.buffer().read(cx).snapshot(cx);
        let row_highlights = self.highlighted_rows.entry(TypeId::of::<T>()).or_default();
        let mut ranges_to_remove = ranges_to_remove.iter().peekable();
        row_highlights.retain(|highlight| {
            while let Some(range_to_remove) = ranges_to_remove.peek() {
                match range_to_remove.end.cmp(&highlight.range.start, &snapshot) {
                    Ordering::Less | Ordering::Equal => {
                        ranges_to_remove.next();
                    }
                    Ordering::Greater => match range_to_remove.start.cmp(&highlight.range.end, &snapshot) {
                        Ordering::Less | Ordering::Equal => {
                            return false;
                        }
                        Ordering::Greater => break,
                    },
                }
            }

            true
        })
    }

    /// Clear all anchor ranges for a certain highlight context type, so no corresponding rows will be highlighted.
    pub fn clear_row_highlights<T: 'static>(&mut self) {
        self.highlighted_rows.remove(&TypeId::of::<T>());
    }

    /// For a highlight given context type, gets all anchor ranges that will be used for row highlighting.
    pub fn highlighted_rows<'a, T: 'static>(&'a self, cx: &'a App) -> impl 'a + Iterator<Item = (Range<Anchor>, Hsla)> {
        self.highlighted_rows
            .get(&TypeId::of::<T>())
            .map_or(&[] as &[_], |highlights| highlights.as_slice())
            .iter()
            .map(|highlight| (highlight.range.clone(), (highlight.color)(cx)))
    }

    pub fn highlighted_display_rows_in_range(
        &self,
        anchor_range: Range<Anchor>,
        display_row_range: Range<DisplayRow>,
        snapshot: &DisplaySnapshot,
        cx: &App,
    ) -> BTreeMap<DisplayRow, LineHighlight> {
        if display_row_range.is_empty() {
            return BTreeMap::default();
        }

        let buffer_snapshot = snapshot.buffer_snapshot();
        let mut used_highlight_orders = FxHashMap::default();
        self.highlighted_rows
            .values()
            .flat_map(|highlighted_rows| {
                let end_index = highlighted_rows
                    .partition_point(|highlight| highlight.range.start.cmp(&anchor_range.end, buffer_snapshot).is_le());
                // Search within `..end_index` so a highlight whose anchors
                // have drifted to `start > end` can't produce an inverted
                // slice; the filter below drops it either way.
                let start_index = highlighted_rows[..end_index]
                    .partition_point(|highlight| highlight.range.end.cmp(&anchor_range.start, buffer_snapshot).is_lt());
                highlighted_rows[start_index..end_index].iter().filter(|highlight| {
                    highlight.range.end.cmp(&anchor_range.start, buffer_snapshot).is_ge()
                        && highlight.range.start.cmp(&anchor_range.end, buffer_snapshot).is_le()
                })
            })
            .fold(BTreeMap::<DisplayRow, LineHighlight>::new(), |mut unique_rows, highlight| {
                let start = highlight.range.start.to_display_point(snapshot);
                let end = highlight.range.end.to_display_point(snapshot);
                let start_row = start.row().0.max(display_row_range.start.0);
                let mut end_row = if !highlight.range.end.is_max() && end.column() == 0 {
                    end.row().0.saturating_sub(1)
                } else {
                    end.row().0
                };
                end_row = end_row.min(display_row_range.end.0.saturating_sub(1));
                if start_row > end_row {
                    return unique_rows;
                }
                let mut header_rows = snapshot
                    .blocks_in_range(DisplayRow(start_row)..DisplayRow(end_row.saturating_add(1)))
                    .filter(|(_, block)| block.is_header())
                    .map(|(block_row, block)| block_row.0..block_row.0.saturating_add(block.height()))
                    .peekable();
                for row in start_row..=end_row {
                    while header_rows.next_if(|header_range| header_range.end <= row).is_some() {}
                    if header_rows.peek().is_some_and(|header_range| header_range.contains(&row)) {
                        continue;
                    }
                    let used_index = used_highlight_orders.entry(row).or_insert(highlight.index);
                    if highlight.index >= *used_index {
                        *used_index = highlight.index;
                        unique_rows.insert(
                            DisplayRow(row),
                            LineHighlight {
                                include_gutter: highlight.options.include_gutter,
                                border: None,
                                background: (highlight.color)(cx).into(),
                                type_id: Some(highlight.type_id),
                            },
                        );
                    }
                }
                unique_rows
            })
    }

    pub fn highlighted_display_row_for_autoscroll(&self, snapshot: &DisplaySnapshot) -> Option<DisplayRow> {
        self.highlighted_rows
            .values()
            .flat_map(|highlighted_rows| highlighted_rows.iter())
            .filter_map(|highlight| {
                if highlight.options.autoscroll {
                    Some(highlight.range.start.to_display_point(snapshot).row())
                } else {
                    None
                }
            })
            .min()
    }

    pub fn set_search_within_ranges(&mut self, ranges: &[Range<Anchor>], cx: &mut Context<Self>) {
        self.highlight_background(
            HighlightKey::SearchWithinRange,
            ranges,
            |_, colors| colors.colors().editor_document_highlight_read_background,
            cx,
        )
    }

    pub fn clear_search_within_ranges(&mut self, cx: &mut Context<Self>) {
        self.clear_background_highlights(HighlightKey::SearchWithinRange, cx);
    }

    pub fn highlight_background(
        &mut self,
        key: HighlightKey,
        ranges: &[Range<Anchor>],
        color_fetcher: impl Fn(&usize, &Theme) -> Hsla + Send + Sync + 'static,
        cx: &mut Context<Self>,
    ) {
        self.background_highlights.insert(key, (Arc::new(color_fetcher), Arc::from(ranges)));
        self.scrollbar_marker_state.dirty = true;
        cx.notify();
    }

    pub fn clear_background_highlights(
        &mut self,
        key: HighlightKey,
        cx: &mut Context<Self>,
    ) -> Option<BackgroundHighlight> {
        let text_highlights = self.background_highlights.remove(&key)?;
        if !text_highlights.1.is_empty() {
            self.scrollbar_marker_state.dirty = true;
            cx.notify();
        }
        Some(text_highlights)
    }

    pub fn insert_gutter_highlight<T: 'static>(
        &mut self,
        range: Range<Anchor>,
        color_fetcher: fn(&App) -> Hsla,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.buffer().read(cx).snapshot(cx);
        let mut highlights =
            self.gutter_highlights.remove(&TypeId::of::<T>()).map(|(_, highlights)| highlights).unwrap_or_default();
        let ix = highlights.binary_search_by(|highlight| {
            Ordering::Equal
                .then_with(|| highlight.start.cmp(&range.start, &snapshot))
                .then_with(|| highlight.end.cmp(&range.end, &snapshot))
        });
        if let Err(ix) = ix {
            highlights.insert(ix, range);
        }
        self.gutter_highlights.insert(TypeId::of::<T>(), (color_fetcher, highlights));
    }

    pub fn remove_gutter_highlights<T: 'static>(
        &mut self,
        ranges_to_remove: Vec<Range<Anchor>>,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.buffer().read(cx).snapshot(cx);
        let Some((color_fetcher, mut gutter_highlights)) = self.gutter_highlights.remove(&TypeId::of::<T>()) else {
            return;
        };
        let mut ranges_to_remove = ranges_to_remove.iter().peekable();
        gutter_highlights.retain(|highlight| {
            while let Some(range_to_remove) = ranges_to_remove.peek() {
                match range_to_remove.end.cmp(&highlight.start, &snapshot) {
                    Ordering::Less | Ordering::Equal => {
                        ranges_to_remove.next();
                    }
                    Ordering::Greater => match range_to_remove.start.cmp(&highlight.end, &snapshot) {
                        Ordering::Less | Ordering::Equal => {
                            return false;
                        }
                        Ordering::Greater => break,
                    },
                }
            }

            true
        });
        self.gutter_highlights.insert(TypeId::of::<T>(), (color_fetcher, gutter_highlights));
    }

    pub fn has_background_highlights(&self, key: HighlightKey) -> bool {
        self.background_highlights.get(&key).is_some_and(|(_, highlights)| !highlights.is_empty())
    }

    /// Returns all background highlights for a given range.
    ///
    /// The order of highlights is not deterministic, do sort the ranges if needed for the logic.
    pub fn background_highlights_in_range(
        &self,
        search_range: Range<Anchor>,
        display_snapshot: &DisplaySnapshot,
        theme: &Theme,
    ) -> Vec<(Range<DisplayPoint>, Hsla)> {
        let mut results = Vec::new();
        for (color_fetcher, ranges) in self.background_highlights.values() {
            let start_ix = match ranges.binary_search_by(|probe| {
                let cmp = probe.end.cmp(&search_range.start, display_snapshot.buffer_snapshot());
                if cmp.is_gt() { Ordering::Greater } else { Ordering::Less }
            }) {
                Ok(i) | Err(i) => i,
            };
            for (index, range) in ranges[start_ix..].iter().enumerate() {
                if range.start.cmp(&search_range.end, display_snapshot.buffer_snapshot()).is_ge() {
                    break;
                }

                let color = color_fetcher(&(start_ix + index), theme);
                let start = range.start.to_display_point(display_snapshot);
                let end = range.end.to_display_point(display_snapshot);
                results.push((start..end, color))
            }
        }
        results
    }

    pub fn gutter_highlights_in_range(
        &self,
        search_range: Range<Anchor>,
        display_snapshot: &DisplaySnapshot,
        cx: &App,
    ) -> Vec<(Range<DisplayPoint>, Hsla)> {
        let mut results = Vec::new();
        for (color_fetcher, ranges) in self.gutter_highlights.values() {
            let color = color_fetcher(cx);
            let start_ix = match ranges.binary_search_by(|probe| {
                let cmp = probe.end.cmp(&search_range.start, display_snapshot.buffer_snapshot());
                if cmp.is_gt() { Ordering::Greater } else { Ordering::Less }
            }) {
                Ok(i) | Err(i) => i,
            };
            for range in &ranges[start_ix..] {
                if range.start.cmp(&search_range.end, display_snapshot.buffer_snapshot()).is_ge() {
                    break;
                }

                let start = range.start.to_display_point(display_snapshot);
                let end = range.end.to_display_point(display_snapshot);
                results.push((start..end, color))
            }
        }
        results
    }

    pub fn highlight_text_key(
        &mut self,
        key: HighlightKey,
        ranges: Vec<Range<Anchor>>,
        style: HighlightStyle,
        merge: bool,
        cx: &mut Context<Self>,
    ) {
        self.display_map.update(cx, |map, cx| {
            map.highlight_text(key, ranges, style, merge, cx);
        });
        cx.notify();
    }

    pub fn highlight_text(
        &mut self,
        key: HighlightKey,
        ranges: Vec<Range<Anchor>>,
        style: HighlightStyle,
        cx: &mut Context<Self>,
    ) {
        self.display_map.update(cx, |map, cx| map.highlight_text(key, ranges, style, false, cx));
        cx.notify();
    }

    pub fn text_highlights<'a>(
        &'a self,
        key: HighlightKey,
        cx: &'a App,
    ) -> Option<(HighlightStyle, &'a [Range<Anchor>])> {
        self.display_map.read(cx).text_highlights(key)
    }

    pub(crate) const fn navigation_overlay_sets(
        &self,
    ) -> &FxHashMap<NavigationOverlayKey, Arc<[NavigationTargetOverlay]>> {
        &self.navigation_overlays
    }

    pub fn clear_highlights(&mut self, key: HighlightKey, cx: &mut Context<Self>) {
        let cleared = self.display_map.update(cx, |map, _| map.clear_highlights(key));
        if cleared {
            cx.notify();
        }
    }

    pub fn clear_highlights_with(&mut self, f: &mut dyn FnMut(&HighlightKey) -> bool, cx: &mut Context<Self>) {
        let cleared = self.display_map.update(cx, |map, _| map.clear_highlights_with(f));
        if cleared {
            cx.notify();
        }
    }

    pub fn show_cursors(&self, window: &mut Window, cx: &mut App) -> bool {
        (self.read_only(cx) || self.blink_manager.read(cx).visible()) && self.focus_handle.is_focused(window)
    }

    fn on_buffer_changed(&mut self, _: Entity<MultiBuffer>, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn on_buffer_event(
        &mut self,
        multibuffer: &Entity<MultiBuffer>,
        event: &multi_buffer::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            multi_buffer::Event::Edited { edited_buffer } => {
                self.scrollbar_marker_state.dirty = true;
                self.active_indent_guides_state.dirty = true;
                self.fit_gutter_line_number_width(false, cx);
                self.refresh_active_diagnostics(cx);
                self.refresh_code_actions_for_selection(window, cx);
                self.refresh_single_line_folds(window, cx);
                let snapshot = self.snapshot(window, cx);
                self.refresh_matching_bracket_highlights(&snapshot, cx);
                self.refresh_spell_check(cx);

                if let Some(buffer) = edited_buffer {
                    if buffer.read(cx).file().is_none() {
                        cx.emit(EditorEvent::TitleChanged);
                    }

                    let buffer_id = buffer.read(cx).buffer_id();

                    if self.project.is_some() {
                        self.register_buffer(buffer_id, cx);
                        self.update_lsp_data(Some(buffer_id), window, cx);
                        self.refresh_inlay_hints(InlayHintRefreshReason::BufferEdited(buffer_id), cx);
                    }
                    self.usage_counts_edited(cx);
                }

                self.inlay_hint_visibility_changed(cx);
                cx.emit(EditorEvent::BufferEdited);
                cx.emit(SearchEvent::MatchesInvalidated);
            }
            multi_buffer::Event::BufferRangesUpdated { buffer, ranges, path_key } => {
                if let Some(hovered_link_state) = self.hovered_link_state.as_mut() {
                    hovered_link_state.symbol_range = None;
                }
                self.refresh_document_highlights(cx);
                let buffer_id = buffer.read(cx).buffer_id();
                self.remove_invalid_lsp_data(&[buffer_id], false, cx);
                if self.buffer.read(cx).diff_for(buffer_id).is_none()
                    && let Some(project) = self.project.clone()
                {
                    self.update_uncommitted_diff_for_buffer(&project, [buffer.clone()], cx).detach();
                }
                self.register_visible_buffers(cx);
                self.update_lsp_data(Some(buffer_id), window, cx);
                self.refresh_inlay_hints(InlayHintRefreshReason::NewLinesShown, cx);
                self.inlay_hint_visibility_changed(cx);
                self.refresh_runnables(None, window, cx);
                self.refresh_spell_check(cx);
                self.refresh_selected_text_highlights(&self.display_snapshot(cx), true, window, cx);
                self.semantic_token_state.invalidate_buffer(&buffer_id);
                cx.emit(EditorEvent::BufferRangesUpdated {
                    buffer: buffer.clone(),
                    ranges: ranges.clone(),
                    path_key: path_key.clone(),
                });
            }
            multi_buffer::Event::BuffersRemoved { removed_buffer_ids } => {
                self.remove_invalid_lsp_data(removed_buffer_ids, true, cx);
                if let Some(inlay_hints) = &mut self.inlay_hints {
                    inlay_hints.remove_inlay_chunk_data(removed_buffer_ids);
                }
                self.refresh_inlay_hints(InlayHintRefreshReason::BuffersRemoved(removed_buffer_ids.clone()), cx);
                for buffer_id in removed_buffer_ids {
                    self.registered_buffers.remove(buffer_id);
                    self.clear_runnables(Some(*buffer_id));
                    self.semantic_token_state.invalidate_buffer(buffer_id);
                    self.lsp_document_symbols.remove(buffer_id);
                    self.lsp_document_links.per_buffer.remove(buffer_id);
                    self.display_map.update(cx, |display_map, cx| {
                        display_map.invalidate_semantic_highlights(*buffer_id);
                        display_map.clear_lsp_folding_ranges(*buffer_id, cx);
                    });
                }

                self.display_map.update(cx, |display_map, cx| {
                    display_map.unfold_buffers(removed_buffer_ids.iter().copied(), cx);
                });
                self.inlay_hint_visibility_changed(cx);

                jsx_tag_auto_close::refresh_enabled_in_any_buffer(self, multibuffer, cx);
                cx.emit(EditorEvent::BuffersRemoved { removed_buffer_ids: removed_buffer_ids.clone() });
            }
            multi_buffer::Event::BuffersEdited { buffer_ids } => {
                self.display_map.update(cx, |map, cx| map.unfold_buffers(buffer_ids.iter().copied(), cx));
                self.inlay_hint_visibility_changed(cx);
                cx.emit(EditorEvent::BuffersEdited { buffer_ids: buffer_ids.clone() });
            }
            multi_buffer::Event::Reparsed(buffer_id) => {
                self.update_import_creases(window, cx);
                self.refresh_runnables(Some(*buffer_id), window, cx);
                self.refresh_selected_text_highlights(&self.display_snapshot(cx), true, window, cx);
                self.refresh_spell_check(cx);
                jsx_tag_auto_close::refresh_enabled_in_any_buffer(self, multibuffer, cx);

                cx.emit(EditorEvent::Reparsed(*buffer_id));
            }
            multi_buffer::Event::DiffHunksToggled => {
                self.refresh_runnables(None, window, cx);
            }
            multi_buffer::Event::LanguageChanged(buffer_id, is_fresh_language) => {
                if !is_fresh_language {
                    self.registered_buffers.remove(buffer_id);
                }
                // No event exists for a buffer detaching from a language server: a switch
                // to a language with no server emits neither LanguageServerRemoved nor
                // LanguageServerBufferRegistered, so the language change itself is the only
                // signal that this buffer's server set changed. Run the same LSP data sweep
                // as those events do, or hints and colors from the old server stay visible.
                if self.project.is_some() {
                    self.register_buffer(*buffer_id, cx);
                    self.invalidate_semantic_tokens(Some(*buffer_id));
                    self.update_lsp_data(Some(*buffer_id), window, cx);
                    self.refresh_inlay_hints(InlayHintRefreshReason::ServerRemoved, cx);
                    self.refresh_document_highlights(cx);
                }
                jsx_tag_auto_close::refresh_enabled_in_any_buffer(self, multibuffer, cx);
                self.refresh_spell_check(cx);
                cx.emit(EditorEvent::Reparsed(*buffer_id));
                self.reset_usage_counts(cx);
                cx.emit(EditorEvent::LanguageChanged);

                cx.notify();
            }
            multi_buffer::Event::SettingsChanged => {
                let new_language_settings = self.fetch_applicable_language_settings(cx);
                if new_language_settings != self.applicable_language_settings {
                    self.applicable_language_settings = new_language_settings;
                    cx.notify();
                }
            }
            multi_buffer::Event::DirtyChanged => cx.emit(EditorEvent::DirtyChanged),
            multi_buffer::Event::Saved => cx.emit(EditorEvent::Saved),
            multi_buffer::Event::FileHandleChanged => {
                cx.emit(EditorEvent::TitleChanged);
                cx.emit(EditorEvent::FileHandleChanged);
            }
            multi_buffer::Event::CapabilityChanged => {
                cx.emit(EditorEvent::CapabilityChanged);
                cx.notify();
            }
            multi_buffer::Event::Reloaded | multi_buffer::Event::BufferDiffChanged => {
                cx.emit(EditorEvent::TitleChanged)
            }
            multi_buffer::Event::DiagnosticsUpdated => {
                self.update_diagnostics_state(window, cx);
            }
            _ => {}
        };
    }

    fn on_display_map_changed(&mut self, _: Entity<DisplayMap>, _: &mut Window, cx: &mut Context<Self>) {
        self.inlay_hint_visibility_changed(cx);
        cx.notify();
    }

    fn fetch_applicable_language_settings(&self, cx: &App) -> FxHashMap<Option<LanguageName>, Arc<LanguageSettings>> {
        if !self.mode.is_full() {
            return FxHashMap::default();
        }

        self.buffer().read(cx).all_buffers().into_iter().fold(FxHashMap::default(), |mut acc, buffer| {
            let buffer = buffer.read(cx);
            let language = buffer.language().map(|language| language.name());
            if let hash_map::Entry::Vacant(v) = acc.entry(language) {
                v.insert(LanguageSettings::for_buffer(buffer, cx));
            }
            acc
        })
    }

    pub const fn set_searchable(&mut self, searchable: bool) {
        self.searchable = searchable;
    }

    pub const fn searchable(&self) -> bool {
        self.searchable
    }

    /// Opens the buffer under the newest cursor at that cursor, e.g. when a
    /// commit view opens a file's revision right after moving its cursor there.
    pub fn open_excerpt_at_newest_cursor(&self, window: &Window, cx: &mut Context<Self>) {
        let head = self.selections.newest_anchor().head();
        let Some((buffer, anchor)) = self.buffer.read(cx).text_anchor_for_position(head, cx) else {
            return;
        };
        let point = language::ToPoint::to_point(&anchor, &buffer.read(cx).snapshot());
        self.open_file_side(&buffer, point, None, false, window, cx);
    }

    /// Opens the single buffer `jump_data` points at, with one cursor there.
    pub(crate) fn open_excerpts_common(
        &self,
        jump_data: JumpData,
        split: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match jump_data {
            JumpData::MultiBufferPoint { anchor, position, line_offset_from_top } => {
                if let Some(buffer) = self.buffer.read(cx).buffer(anchor.buffer_id) {
                    let buffer_snapshot = buffer.read(cx).snapshot();
                    let jump_to_point = if buffer_snapshot.can_resolve(&anchor) {
                        language::ToPoint::to_point(&anchor, &buffer_snapshot)
                    } else {
                        buffer_snapshot.clip_point(position, Bias::Left)
                    };
                    self.open_file_side(&buffer, jump_to_point, Some(line_offset_from_top), split, window, cx);
                }
            }
            JumpData::MultiBufferRow { row, line_offset_from_top } => {
                self.open_line(row, line_offset_from_top, split, window, cx);
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn open_selections_by_buffer(
        &self,
        mut new_selections_by_buffer: FxHashMap<Entity<language::Buffer>, (Vec<Range<BufferOffset>>, Option<u32>)>,
        other_side: Option<Arc<RelPath>>,
        split: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.read(cx).is_singleton() {
            cx.propagate();
            return;
        }

        if self.delegate_open_excerpts {
            let selections_by_buffer: FxHashMap<_, _> = new_selections_by_buffer
                .into_iter()
                .map(|(buffer, value)| (buffer.read(cx).buffer_id(), value))
                .collect();
            if !selections_by_buffer.is_empty() {
                cx.emit(EditorEvent::OpenExcerptsRequested { selections_by_buffer, split });
            }
            return;
        }

        let Some(workspace) = self.workspace() else {
            cx.propagate();
            return;
        };

        new_selections_by_buffer.retain(|buffer, _| buffer.read(cx).file().is_none_or(|file| file.can_open()));

        if new_selections_by_buffer.is_empty() {
            return;
        }

        Self::open_buffers_in_workspace(workspace.downgrade(), new_selections_by_buffer, other_side, split, window, cx);
    }

    /// `other_side` is the path of the version that a diff compares the buffer with. Its tab stays.
    #[allow(clippy::type_complexity)]
    pub(crate) fn open_buffers_in_workspace(
        workspace: WeakEntity<Workspace>,
        new_selections_by_buffer: FxHashMap<Entity<language::Buffer>, (Vec<Range<BufferOffset>>, Option<u32>)>,
        other_side: Option<Arc<RelPath>>,
        split: bool,
        window: &Window,
        cx: &mut App,
    ) {
        // We defer the pane interaction because we ourselves are a workspace item
        // and activating a new item causes the pane to call a method on us reentrantly,
        // which panics if we're on the stack.
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    let workspace_pane =
                        if split { workspace.adjacent_pane(window, cx) } else { workspace.active_pane().clone() };

                    for (buffer, (ranges, scroll_offset)) in new_selections_by_buffer {
                        let buffer_read = buffer.read(cx);
                        let (has_file, is_project_file) = if let Some(file) = buffer_read.file() {
                            (true, project::File::from_dyn(Some(file)).is_some())
                        } else {
                            (false, false)
                        };
                        let in_history = workspace.mode().opens_in_history_pane(is_project_file);
                        let pane =
                            if in_history { workspace.git_history_pane().clone() } else { workspace_pane.clone() };
                        let target_pane = (split || in_history).then(|| pane.clone());

                        if let Some(other_side) = &other_side {
                            let own_path = buffer_read.file().map_or(other_side, |file| file.path());
                            let paths = [own_path, other_side];
                            let preview = pane.read(cx).preview_item().filter(|item| {
                                item.downcast::<Editor>()
                                    .is_some_and(|editor| diff_sides::shows_one_of(editor.read(cx), &paths, cx))
                            });
                            if let Some(preview) = preview {
                                pane.update(cx, |pane, _| pane.unpreview_item_if_preview(preview.item_id()));
                            }
                        }

                        // If project file is none workspace.open_project_item will fail to open the excerpt
                        // in a pre existing workspace item if one exists, because Buffer entity_id will be None
                        // so we check if there's a tab match in that case first
                        let editor = (!has_file || !is_project_file)
                            .then(|| {
                                // Handle file-less buffers separately: those are not really the project items, so won't have a project path or entity id,
                                // so `workspace.open_project_item` will never find them, always opening a new editor.
                                // Instead, we try to activate the existing editor in the pane first.
                                let (editor, pane_item_index) =
                                    pane.read(cx).items().enumerate().find_map(|(i, item)| {
                                        let editor = item.downcast::<Editor>()?;
                                        let singleton_buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                                        let is_open = singleton_buffer == buffer
                                            || diff_sides::is_same_version(
                                                singleton_buffer.read(cx),
                                                buffer.read(cx),
                                                cx,
                                            );
                                        is_open.then_some((editor, i))
                                    })?;
                                pane.update(cx, |pane, cx| pane.activate_item(pane_item_index, true, true, window, cx));
                                Some(editor)
                            })
                            .flatten()
                            .unwrap_or_else(|| {
                                workspace.open_project_item::<Self>(
                                    target_pane,
                                    buffer,
                                    true,
                                    true,
                                    false,
                                    true,
                                    window,
                                    cx,
                                )
                            });

                        editor.update(cx, |editor, cx| {
                            if has_file && !is_project_file {
                                editor.set_read_only(true);
                            }
                            let autoscroll = match scroll_offset {
                                Some(scroll_offset) => Autoscroll::top_relative(scroll_offset as ScrollOffset),
                                None => Autoscroll::newest(),
                            };
                            let nav_history = editor.nav_history.take();
                            let multibuffer_snapshot = editor.buffer().read(cx).snapshot(cx);
                            let Some(buffer_snapshot) = multibuffer_snapshot.as_singleton() else {
                                return;
                            };
                            editor.change_selections(SelectionEffects::scroll(autoscroll), window, cx, |s| {
                                s.select_ranges(ranges.into_iter().map(|range| {
                                    let range = buffer_snapshot.anchor_before(range.start)
                                        ..buffer_snapshot.anchor_after(range.end);
                                    multibuffer_snapshot.buffer_anchor_range_to_anchor_range(range).unwrap()
                                }));
                            });
                            editor.nav_history = nav_history;
                        });
                    }
                })
                .ok();
        });
    }

    fn selection_replacement_ranges(
        &self,
        range: Range<MultiBufferOffsetUtf16>,
        cx: &mut App,
    ) -> Vec<Range<MultiBufferOffsetUtf16>> {
        let selections = self.selections.all::<MultiBufferOffsetUtf16>(&self.display_snapshot(cx));
        let newest_selection = selections.iter().max_by_key(|selection| selection.id).unwrap();
        let start_delta = range.start.0.0.cast_signed() - newest_selection.start.0.0.cast_signed();
        let end_delta = range.end.0.0.cast_signed() - newest_selection.end.0.0.cast_signed();
        let snapshot = self.buffer.read(cx).read(cx);
        selections
            .into_iter()
            .map(|mut selection| {
                selection.start.0.0 = selection.start.0.0.cast_signed().saturating_add(start_delta) as usize;
                selection.end.0.0 = selection.end.0.0.cast_signed().saturating_add(end_delta) as usize;
                snapshot.clip_offset_utf16(selection.start, Bias::Left)
                    ..snapshot.clip_offset_utf16(selection.end, Bias::Right)
            })
            .collect()
    }

    /// Copy the highlighted chunks to the clipboard as JSON. The format is an array of lines,
    /// with each line being an array of {text, highlight} objects.
    fn copy_highlight_json(&mut self, _: &CopyHighlightJson, _: &mut Window, cx: &mut Context<Self>) {
        #[derive(Serialize)]
        struct Chunk<'a> {
            text: String,
            highlight: Option<&'a str>,
        }

        let snapshot = self.buffer.read(cx).snapshot(cx);
        let mut selection = self.selections.newest::<Point>(&self.display_snapshot(cx));
        let max_point = snapshot.max_point();

        let range = if self.selections.line_mode() {
            selection.start = Point::new(selection.start.row, 0);
            selection.end = cmp::min(max_point, Point::new(selection.end.row + 1, 0));
            selection.goal = SelectionGoal::None;
            selection.range()
        } else if selection.is_empty() {
            Point::new(0, 0)..max_point
        } else {
            selection.range()
        };

        let chunks = snapshot.chunks(range, LanguageAwareStyling { tree_sitter: true, diagnostics: true });
        let mut lines = Vec::new();
        let mut line: VecDeque<Chunk> = VecDeque::new();

        let Some(style) = self.style.as_ref() else {
            return;
        };

        for chunk in chunks {
            let highlight = chunk.syntax_highlight_id.and_then(|id| style.syntax.get_capture_name(id));

            let mut chunk_lines = chunk.text.split('\n').peekable();
            while let Some(text) = chunk_lines.next() {
                let mut merged_with_last_token = false;
                if let Some(last_token) = line.back_mut()
                    && last_token.highlight == highlight
                {
                    last_token.text.push_str(text);
                    merged_with_last_token = true;
                }

                if !merged_with_last_token {
                    line.push_back(Chunk { text: text.into(), highlight });
                }

                if chunk_lines.peek().is_some() {
                    if line.len() > 1 && line.front().unwrap().text.is_empty() {
                        line.pop_front();
                    }
                    if line.len() > 1 && line.back().unwrap().text.is_empty() {
                        line.pop_back();
                    }

                    lines.push(mem::take(&mut line));
                }
            }
        }

        if line.iter().any(|chunk| !chunk.text.is_empty()) {
            lines.push(line);
        }

        let Some(lines) = serde_json::to_string_pretty(&lines).log_err() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(lines));
    }

    pub fn open_context_menu(&mut self, _: &OpenContextMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.request_autoscroll(Autoscroll::newest(), cx);
        let position = self.selections.newest_display(&self.display_snapshot(cx)).start;
        mouse_context_menu::deploy_context_menu(self, None, position, window, cx);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    fn handle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor_motions.clear();
        cx.emit(EditorEvent::Focused);

        if let Some(descendant) = self.last_focused_descendant.take().and_then(|descendant| descendant.upgrade()) {
            window.focus(&descendant, cx);
        } else {
            if let Some(blame) = self.blame.as_ref() {
                blame.update(cx, GitBlame::focus)
            }

            self.blink_manager.update(cx, BlinkManager::enable);

            self.buffer.update(cx, |buffer, cx| {
                buffer.finalize_last_transaction(cx);
            });

            if cx.is_cursor_visible()
                && let Some(position_map) = self.last_position_map.clone()
            {
                EditorElement::mouse_moved(
                    self,
                    &MouseMoveEvent {
                        position: window.mouse_position(),
                        pressed_button: None,
                        modifiers: window.modifiers(),
                    },
                    &position_map,
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    fn handle_focus_in(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::FocusedIn)
    }

    fn handle_focus_out(&mut self, event: FocusOutEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        if event.blurred != self.focus_handle {
            self.last_focused_descendant = Some(event.blurred);
        }
    }

    pub fn handle_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor_motions.clear();
        self.blink_manager.update(cx, BlinkManager::disable);

        if let Some(blame) = self.blame.as_ref() {
            blame.update(cx, GitBlame::blur)
        }
        if !self.hover_state.focused(window, cx) {
            hide_hover(self, cx);
        }
        if !self.context_menu.borrow().as_ref().is_some_and(|context_menu| context_menu.focused(window, cx)) {
            self.hide_context_menu(cx);
        }

        cx.emit(EditorEvent::Blurred);
        cx.notify();
    }

    pub fn register_action_renderer(
        &mut self,
        listener: impl Fn(&Editor, &mut Window, &mut Context<Editor>) + 'static,
    ) -> Subscription {
        let id = self.next_editor_action_id.post_inc();
        self.editor_actions.borrow_mut().insert(id, Box::new(listener));

        let editor_actions = self.editor_actions.clone();
        Subscription::new(move || {
            editor_actions.borrow_mut().remove(&id);
        })
    }

    pub fn register_action<A: Action>(
        &mut self,
        listener: impl Fn(&A, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.register_action_erased(
            TypeId::of::<A>(),
            Arc::new(move |action, window, cx| listener(action.downcast_ref().unwrap(), window, cx)),
        )
    }

    #[allow(clippy::type_complexity)]
    fn register_action_erased(
        &mut self,
        action_type: TypeId,
        listener: Arc<dyn Fn(&dyn Any, &mut Window, &mut App)>,
    ) -> Subscription {
        let id = self.next_editor_action_id.post_inc();
        self.editor_actions.borrow_mut().insert(
            id,
            Box::new(move |_, window, _| {
                let listener = listener.clone();
                window.on_action(action_type, move |action, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        listener(action, window, cx)
                    }
                })
            }),
        );

        let editor_actions = self.editor_actions.clone();
        Subscription::new(move || {
            editor_actions.borrow_mut().remove(&id);
        })
    }

    pub const fn file_header_size(&self) -> u32 {
        FILE_HEADER_HEIGHT
    }

    pub fn restore(
        &mut self,
        revert_changes: FxHashMap<BufferId, Vec<(Range<text::Anchor>, Rope)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer().update(cx, |multi_buffer, cx| {
            for (buffer_id, changes) in revert_changes {
                if let Some(buffer) = multi_buffer.buffer(buffer_id) {
                    buffer.update(cx, |buffer, cx| {
                        buffer.edit(changes.into_iter().map(|(range, text)| (range, text.to_string())), None, cx);
                    });
                }
            }
        });
        let selections = self.selections.all::<MultiBufferOffset>(&self.display_snapshot(cx));
        self.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select(selections);
        });
    }

    pub fn to_pixel_point(
        &mut self,
        source: Anchor,
        editor_snapshot: &EditorSnapshot,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::Point<Pixels>> {
        let source_point = source.to_display_point(editor_snapshot);
        self.display_to_pixel_point(source_point, editor_snapshot, window, cx)
    }

    pub fn display_to_pixel_point(
        &mut self,
        source: DisplayPoint,
        editor_snapshot: &EditorSnapshot,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::Point<Pixels>> {
        let line_height = self.style(cx).text.line_height_in_pixels(window.rem_size());
        let text_layout_details = self.text_layout_details(window, cx);
        let mut scroll_top = text_layout_details.scroll_anchor.scroll_position(editor_snapshot).y;
        if !line_height.is_zero() {
            scroll_top = window.pixel_snap_f64(scroll_top * f64::from(line_height)) / f64::from(line_height);
        }

        if source.row().as_f64() < scroll_top.floor() {
            return None;
        }
        let source_x = editor_snapshot.x_for_display_point(source, &text_layout_details);
        let source_y = line_height * (source.row().as_f64() - scroll_top) as f32;
        Some(gpui::Point::new(source_x, source_y))
    }

    pub fn register_addon<T: Addon>(&mut self, instance: T) {
        if self.mode.is_minimap() {
            return;
        }
        self.addons.insert(TypeId::of::<T>(), Box::new(instance));
    }

    pub fn addon<T: Addon>(&self) -> Option<&T> {
        let type_id = TypeId::of::<T>();
        self.addons.get(&type_id).and_then(|item| item.to_any().downcast_ref::<T>())
    }

    pub fn addon_mut<T: Addon>(&mut self) -> Option<&mut T> {
        let type_id = TypeId::of::<T>();
        self.addons.get_mut(&type_id).and_then(|item| item.to_any_mut()?.downcast_mut::<T>())
    }

    fn character_dimensions(&self, window: &mut Window, cx: &mut App) -> CharacterDimensions {
        let text_layout_details = self.text_layout_details(window, cx);
        let style = &text_layout_details.editor_style;
        let font_id = window.text_system().resolve_font(&style.text.font());
        let font_size = style.text.font_size.to_pixels(window.rem_size());
        let line_height = style.text.line_height_in_pixels(window.rem_size());
        let em_width = window.text_system().em_width(font_id, font_size).unwrap();
        let em_advance = window.text_system().em_advance(font_id, font_size).unwrap();

        CharacterDimensions { em_width, em_advance, line_height }
    }

    pub const fn lsp_data_enabled(&self) -> bool {
        self.enable_lsp_data && self.mode().is_full()
    }

    fn update_lsp_data(&mut self, for_buffer: Option<BufferId>, window: &Window, cx: &mut Context<'_, Self>) {
        if !self.lsp_data_enabled() {
            return;
        }

        if let Some(buffer_id) = for_buffer {
            self.pull_diagnostics(buffer_id, window, cx);
        }
        self.refresh_semantic_tokens(for_buffer, false, cx);
        self.refresh_document_colors(for_buffer, window, cx);
        self.refresh_document_links(for_buffer, cx);
        self.refresh_folding_ranges(for_buffer, window, cx);
        self.refresh_document_symbols(for_buffer, cx);
    }

    fn lsp_data_buffers(&self, for_buffer: Option<BufferId>, cx: &mut Context<Self>) -> Vec<Entity<Buffer>> {
        self.visible_buffers(cx)
            .into_iter()
            .filter(|buffer| self.is_lsp_relevant(buffer.read(cx).file(), cx))
            .chain(for_buffer.and_then(|buffer_id| self.buffer.read(cx).buffer(buffer_id)))
            .filter(|buffer| {
                let buffer_id = buffer.read(cx).buffer_id();
                for_buffer.is_none_or(|for_buffer| for_buffer == buffer_id)
                    && self.registered_buffers.contains_key(&buffer_id)
            })
            .unique_by(|buffer| buffer.read(cx).buffer_id())
            .collect()
    }

    fn is_buffer_visible(&self, buffer_id: BufferId, cx: &mut Context<Self>) -> bool {
        self.buffer.read(cx).is_singleton()
            || self.visible_buffers(cx).iter().any(|buffer| buffer.read(cx).buffer_id() == buffer_id)
    }

    /// Spawns one task per buffer. A full refresh (`for_buffer == None`) replaces every task of `kind`;
    /// a single-buffer refresh replaces only that buffer's task, keeping the others running.
    fn spawn_lsp_data_tasks(
        &mut self,
        kind: LspDataKind,
        for_buffer: Option<BufferId>,
        buffers: Vec<Entity<Buffer>>,
        cx: &mut Context<Self>,
        spawn: impl Fn(Entity<Buffer>, &mut Context<Self>) -> Task<()>,
    ) {
        let Some(buffer_id) = for_buffer else {
            self.clear_lsp_data_tasks(kind);
            for buffer in buffers {
                let buffer_id = buffer.read(cx).buffer_id();
                let task = spawn(buffer, cx).shared();
                self.insert_lsp_data_task(kind, buffer_id, task);
            }
            return;
        };

        if let Some(tasks) = self.lsp_data_tasks.get_mut(&buffer_id) {
            tasks.remove(&kind);
        }
        if self.offscreen_lsp_data_tasks.get(&kind).is_some_and(|(task_buffer_id, _)| *task_buffer_id == buffer_id) {
            self.offscreen_lsp_data_tasks.remove(&kind);
        }
        let is_visible = self.is_buffer_visible(buffer_id, cx);
        for buffer in buffers {
            let task = spawn(buffer, cx);
            if is_visible {
                self.insert_lsp_data_task(kind, buffer_id, task.shared());
            } else {
                self.offscreen_lsp_data_tasks.insert(kind, (buffer_id, task));
            }
        }
    }

    fn insert_lsp_data_task(&mut self, kind: LspDataKind, buffer_id: BufferId, task: Shared<Task<()>>) {
        self.lsp_data_tasks.entry(buffer_id).or_default().insert(kind, task);
    }

    fn clear_lsp_data_tasks(&mut self, kind: LspDataKind) {
        for tasks in self.lsp_data_tasks.values_mut() {
            tasks.remove(&kind);
        }
        self.offscreen_lsp_data_tasks.remove(&kind);
    }

    /// Drops LSP data and pending requests that no longer match the multibuffer's excerpts:
    /// all of it for `buffers_removed`, otherwise only what fell outside the remaining excerpts.
    fn remove_invalid_lsp_data(&mut self, buffer_ids: &[BufferId], buffers_removed: bool, cx: &mut Context<Self>) {
        let snapshot = self.buffer.read(cx).snapshot(cx);
        for buffer_id in buffer_ids {
            if snapshot.buffer_for_id(*buffer_id).is_none() {
                self.lsp_data_tasks.remove(buffer_id);
                self.offscreen_lsp_data_tasks.retain(|_, (task_buffer_id, _)| task_buffer_id != buffer_id);
                self.refresh_document_symbols_tasks.remove(buffer_id);
            }
        }
        self.remove_invalid_inline_diagnostics(buffer_ids, buffers_removed, &snapshot, cx);
        self.remove_invalid_document_colors(buffer_ids, buffers_removed, &snapshot, cx);
    }

    fn register_visible_buffers(&mut self, cx: &mut Context<Self>) {
        if !self.lsp_data_enabled() {
            return;
        }
        let visible_buffers: Vec<_> = self
            .visible_buffers(cx)
            .into_iter()
            .filter(|buffer| self.is_lsp_relevant(buffer.read(cx).file(), cx))
            .collect();
        for visible_buffer in visible_buffers {
            self.register_buffer(visible_buffer.read(cx).buffer_id(), cx);
        }
    }

    fn register_buffer(&mut self, buffer_id: BufferId, cx: &mut Context<Self>) {
        if !self.lsp_data_enabled() {
            return;
        }

        if !self.registered_buffers.contains_key(&buffer_id)
            && let Some(project) = self.project.as_ref()
        {
            if let Some(buffer) = self.buffer.read(cx).buffer(buffer_id) {
                project.update(cx, |project, cx| {
                    self.registered_buffers
                        .insert(buffer_id, project.register_buffer_with_language_servers(&buffer, cx));
                });
            } else {
                self.registered_buffers.remove(&buffer_id);
            }
        }
    }

    fn create_style(&self, cx: &App) -> EditorStyle {
        let mut text_style = match self.mode {
            EditorMode::SingleLine | EditorMode::AutoHeight { .. } => TextStyle {
                color: cx.theme().colors().editor_foreground,
                font_family: font::ui_font().family.clone(),
                font_features: font::ui_font().features.clone(),
                font_fallbacks: font::ui_font().fallbacks.clone(),
                font_size: rems(0.875).into(),
                font_weight: font::ui_font().weight,
                line_height: relative(BUFFER_LINE_HEIGHT),
                ..Default::default()
            },
            EditorMode::Full { .. } | EditorMode::Minimap { .. } => TextStyle {
                color: cx.theme().colors().editor_foreground,
                font_family: font::buffer_font().family.clone(),
                font_features: font::buffer_font().features.clone(),
                font_fallbacks: font::buffer_font().fallbacks.clone(),
                font_size: font::buffer_font_size(cx).into(),
                font_weight: font::buffer_font().weight,
                line_height: relative(BUFFER_LINE_HEIGHT),
                ..Default::default()
            },
        };
        if let Some(text_style_refinement) = &self.text_style_refinement {
            text_style.refine(text_style_refinement)
        }

        let background = match self.mode {
            EditorMode::SingleLine => cx.theme().system().transparent,
            EditorMode::AutoHeight { .. } => cx.theme().system().transparent,
            EditorMode::Full { .. } => cx.theme().colors().editor_background,
            EditorMode::Minimap { .. } => cx.theme().colors().editor_background.opacity(0.7),
        };

        EditorStyle {
            background,
            border: cx.theme().colors().border,
            cursor_colors: cx.theme().cursor_colors(),
            text: text_style,
            scrollbar_width: EditorElement::SCROLLBAR_WIDTH,
            syntax: cx.theme().syntax(),
            status: cx.theme().status().clone(),
            inlay_hints_style: make_inlay_hints_style(cx),
            unnecessary_code_fade: UNNECESSARY_CODE_FADE,
            show_underlines: !self.mode.is_minimap(),
        }
    }

    const fn disable_lsp_data(&mut self) {
        self.enable_lsp_data = false;
    }

    const fn disable_runnables(&mut self) {
        self.enable_runnables = false;
    }

    fn update_data_on_scroll(&mut self, debounce: bool, window: &mut Window, cx: &mut Context<'_, Self>) {
        if debounce {
            self.post_scroll_update = cx.spawn_in(window, async move |editor, cx| {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                editor
                    .update_in(cx, |editor, window, cx| {
                        editor.do_update_data_on_scroll(window, cx);
                    })
                    .ok();
            });
        } else {
            self.post_scroll_update = Task::ready(());
            self.do_update_data_on_scroll(window, cx);
        }
    }

    fn do_update_data_on_scroll(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.register_visible_buffers(cx);
        self.refresh_spell_check(cx);
        self.refresh_inlay_hints(InlayHintRefreshReason::NewLinesShown, cx);

        if !self.buffer().read(cx).is_singleton() || self.needs_initial_data_update {
            self.needs_initial_data_update = false;
            self.update_lsp_data(None, window, cx);
            self.refresh_runnables(None, window, cx);
        }
    }
}

fn process_completion_for_edit(
    completion: &Completion,
    intent: CompletionIntent,
    buffer: &Entity<Buffer>,
    cursor_position: &text::Anchor,
    cx: &Context<Editor>,
) -> CompletionEdit {
    let buffer = buffer.read(cx);
    let buffer_snapshot = buffer.snapshot();
    let (snippet, new_text) = if completion.is_snippet() {
        let mut snippet_source = completion.new_text.clone();
        // Workaround for typescript language server issues so that methods don't expand within
        // strings and functions with type expressions. The previous point is used because the query
        // for function identifier doesn't match when the cursor is immediately after. See PR #30312
        let previous_point = text::ToPoint::to_point(cursor_position, &buffer_snapshot);
        let previous_point = if previous_point.column > 0 {
            cursor_position.to_previous_offset(&buffer_snapshot)
        } else {
            cursor_position.to_offset(&buffer_snapshot)
        };
        if let Some(scope) = buffer_snapshot.language_scope_at(previous_point)
            && scope.prefers_label_for_snippet_in_completion()
            && let Some(label) = completion.label()
            && matches!(completion.kind(), Some(CompletionItemKind::FUNCTION) | Some(CompletionItemKind::METHOD))
        {
            snippet_source = label;
        }
        match Snippet::parse(&snippet_source).log_err() {
            Some(parsed_snippet) => (Some(parsed_snippet.clone()), parsed_snippet.text),
            None => (None, completion.new_text.clone()),
        }
    } else {
        (None, completion.new_text.clone())
    };

    let mut range_to_replace = {
        let replace_range = &completion.replace_range;
        if let CompletionSource::Lsp { insert_range: Some(insert_range), lsp_completion, .. } = &completion.source {
            let should_replace = match intent {
                CompletionIntent::CompleteWithInsert => false,
                CompletionIntent::CompleteWithReplace => true,
                CompletionIntent::Complete | CompletionIntent::Compose => {
                    let insert_mode = COMPLETIONS.lsp_insert_mode;
                    match insert_mode {
                        LspInsertMode::Insert => false,
                        LspInsertMode::Replace => true,
                        LspInsertMode::ReplaceSubsequence => {
                            let mut text_to_replace = buffer.chars_for_range(
                                buffer.anchor_before(replace_range.start)..buffer.anchor_after(replace_range.end),
                            );
                            let mut current_needle = text_to_replace.next();
                            for haystack_ch in lsp_completion.label.chars() {
                                if let Some(needle_ch) = current_needle
                                    && haystack_ch.eq_ignore_ascii_case(&needle_ch)
                                {
                                    current_needle = text_to_replace.next();
                                }
                            }
                            current_needle.is_none()
                        }
                        LspInsertMode::ReplaceSuffix => {
                            if replace_range.end.cmp(cursor_position, &buffer_snapshot).is_gt() {
                                let range_after_cursor = *cursor_position..replace_range.end;
                                let text_after_cursor = buffer
                                    .text_for_range(
                                        buffer.anchor_before(range_after_cursor.start)
                                            ..buffer.anchor_after(range_after_cursor.end),
                                    )
                                    .collect::<String>()
                                    .to_ascii_lowercase();
                                lsp_completion.label.to_ascii_lowercase().ends_with(&text_after_cursor)
                            } else {
                                true
                            }
                        }
                    }
                }
            };

            if should_replace { replace_range.clone() } else { insert_range.clone() }
        } else {
            replace_range.clone()
        }
    };

    if range_to_replace.end.cmp(cursor_position, &buffer_snapshot).is_lt() {
        range_to_replace.end = *cursor_position;
    }

    CompletionEdit { new_text, replace_range: range_to_replace, snippet }
}

struct CompletionEdit {
    new_text: String,
    replace_range: Range<text::Anchor>,
    snippet: Option<Snippet>,
}

fn toggle_saved_rename(
    id: RenameId,
    project: Entity<Project>,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &mut App,
) {
    let toggled = project.update(cx, |project, cx| project.toggle_saved_rename(id, cx));
    window
        .spawn(cx, async move |cx| show_rename_report(toggled.await, None, &project, &workspace, cx))
        .detach_and_log_err(cx);
}

/// `undo`: the rename that the notification offers to take back.
fn show_rename_report(
    report: RenameReport,
    undo: Option<RenameId>,
    project: &Entity<Project>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    struct RenameDone;
    struct RenameProblems;
    workspace.update(cx, |workspace, cx| {
        let mut toast = Toast::new(NotificationId::unique::<RenameDone>(), report.message).autohide();
        if let Some(id) = undo {
            let (project, workspace) = (project.clone(), cx.weak_entity());
            toast = toast.on_click("Undo", move |window, cx| {
                toggle_saved_rename(id, project.clone(), workspace.clone(), window, cx)
            });
        }
        workspace.show_toast(toast, cx);
        if let Some(problems) = report.problems {
            workspace.show_toast(Toast::new(NotificationId::unique::<RenameProblems>(), problems), cx);
        }
    })
}

pub trait SemanticsProvider {
    fn hover(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        cx: &mut App,
    ) -> Option<Task<Option<Vec<project::Hover>>>>;

    fn applicable_inlay_chunks(
        &self,
        buffer: &Entity<Buffer>,
        ranges: &[Range<text::Anchor>],
        cx: &mut App,
    ) -> Vec<Range<BufferRow>>;

    fn invalidate_inlay_hints(&self, for_buffers: &FxHashSet<BufferId>, cx: &mut App);

    fn inlay_hints(
        &self,
        invalidate: InvalidationStrategy,
        buffer: Entity<Buffer>,
        ranges: Vec<Range<text::Anchor>>,
        known_chunks: Option<(clock::Global, FxHashSet<Range<BufferRow>>)>,
        cx: &mut App,
    ) -> Option<FxHashMap<Range<BufferRow>, Task<Result<CacheInlayHints>>>>;

    #[allow(clippy::type_complexity)]
    fn semantic_tokens(
        &self,
        buffer: Entity<Buffer>,
        cx: &mut App,
    ) -> Option<Shared<Task<result::Result<BufferSemanticTokens, Arc<anyhow::Error>>>>>;

    fn supports_inlay_hints(&self, buffer: &Entity<Buffer>, cx: &mut App) -> bool;

    fn supports_semantic_tokens(&self, buffer: &Entity<Buffer>, cx: &mut App) -> bool;

    fn supports_document_highlights(&self, buffer: &Entity<Buffer>, cx: &mut App) -> bool;

    fn document_highlights(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        cx: &mut App,
    ) -> Option<Task<Result<Vec<DocumentHighlight>>>>;

    fn definitions(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        kind: GotoDefinitionKind,
        cx: &mut App,
    ) -> Option<Task<Result<Option<Vec<LocationLink>>>>>;

    fn references(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        cx: &mut App,
    ) -> Option<Task<Result<Option<References>>>>;

    /// How often the declarations of a file are used, where that is counted, and how they relate.
    /// `within`: where the declarations are that matter now. Java gives all, as they take the same time.
    fn declaration_marks(
        &self,
        _: &Entity<Buffer>,
        _within: Range<text::Anchor>,
        _: &mut App,
    ) -> Option<Task<Result<DeclarationMarks>>> {
        None
    }

    /// What implements or overrides the name at `position`, or what it implements or overrides, with the
    /// places that aren't certain. `None` where that isn't shown.
    fn related(
        &self,
        _: &Entity<Buffer>,
        _position: text::Anchor,
        _: RelationDirection,
        _: &mut App,
    ) -> Option<Task<Result<References>>> {
        None
    }

    fn range_for_rename(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        cx: &mut App,
    ) -> Task<Result<Option<RenameTarget>>>;

    fn perform_rename(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        new_name: String,
        language_server_id: Option<LanguageServerId>,
        cx: &mut App,
    ) -> Option<Task<Result<ProjectTransaction>>>;
}

impl SemanticsProvider for WeakEntity<Project> {
    fn hover(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        cx: &mut App,
    ) -> Option<Task<Option<Vec<project::Hover>>>> {
        self.update(cx, |project, cx| project.hover(buffer, position, cx)).ok()
    }

    fn document_highlights(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        cx: &mut App,
    ) -> Option<Task<Result<Vec<DocumentHighlight>>>> {
        self.update(cx, |project, cx| project.document_highlights(buffer, position, cx)).ok()
    }

    fn definitions(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        kind: GotoDefinitionKind,
        cx: &mut App,
    ) -> Option<Task<Result<Option<Vec<LocationLink>>>>> {
        self.update(cx, |project, cx| match kind {
            GotoDefinitionKind::Symbol => project.definitions(buffer, position, cx),
            GotoDefinitionKind::Declaration => project.declarations(buffer, position, cx),
            GotoDefinitionKind::Type => project.type_definitions(buffer, position, cx),
            GotoDefinitionKind::Implementation => project.implementations(buffer, position, cx),
        })
        .ok()
    }

    fn references(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        cx: &mut App,
    ) -> Option<Task<Result<Option<References>>>> {
        self.update(cx, |project, cx| project.references(buffer, position, cx)).ok()
    }

    fn declaration_marks(
        &self,
        buffer: &Entity<Buffer>,
        within: Range<text::Anchor>,
        cx: &mut App,
    ) -> Option<Task<Result<DeclarationMarks>>> {
        self.update(cx, |project, cx| {
            project.java_declaration_marks(buffer, cx).or_else(|| project.rust_declaration_marks(buffer, within, cx))
        })
        .ok()
        .flatten()
    }

    fn related(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        direction: RelationDirection,
        cx: &mut App,
    ) -> Option<Task<Result<References>>> {
        let is_java = Project::is_java(buffer, cx);
        if !is_java && !Project::is_rust(buffer, cx) {
            return None;
        }
        self.update(cx, |project, cx| {
            if is_java {
                project.java_related(buffer, position, direction, cx)
            } else {
                project.rust_related(buffer, position, direction, cx)
            }
        })
        .ok()
    }

    fn supports_inlay_hints(&self, buffer: &Entity<Buffer>, cx: &mut App) -> bool {
        self.update(cx, |project, cx| {
            buffer.update(cx, |buffer, cx| project.any_language_server_supports_inlay_hints(buffer, cx))
        })
        .unwrap_or(false)
    }

    fn supports_semantic_tokens(&self, buffer: &Entity<Buffer>, cx: &mut App) -> bool {
        self.update(cx, |project, cx| {
            buffer.update(cx, |buffer, cx| project.any_language_server_supports_semantic_tokens(buffer, cx))
        })
        .unwrap_or(false)
    }

    fn supports_document_highlights(&self, buffer: &Entity<Buffer>, cx: &mut App) -> bool {
        self.update(cx, |project, cx| {
            buffer.update(cx, |buffer, cx| project.any_language_server_supports_document_highlights(buffer, cx))
        })
        .unwrap_or(false)
    }

    fn applicable_inlay_chunks(
        &self,
        buffer: &Entity<Buffer>,
        ranges: &[Range<text::Anchor>],
        cx: &mut App,
    ) -> Vec<Range<BufferRow>> {
        self.update(cx, |project, cx| {
            project.lsp_store().update(cx, |lsp_store, cx| lsp_store.applicable_inlay_chunks(buffer, ranges, cx))
        })
        .unwrap_or_default()
    }

    fn invalidate_inlay_hints(&self, for_buffers: &FxHashSet<BufferId>, cx: &mut App) {
        self.update(cx, |project, cx| {
            project.lsp_store().update(cx, |lsp_store, _| lsp_store.invalidate_inlay_hints(for_buffers))
        })
        .ok();
    }

    fn inlay_hints(
        &self,
        invalidate: InvalidationStrategy,
        buffer: Entity<Buffer>,
        ranges: Vec<Range<text::Anchor>>,
        known_chunks: Option<(clock::Global, FxHashSet<Range<BufferRow>>)>,
        cx: &mut App,
    ) -> Option<FxHashMap<Range<BufferRow>, Task<Result<CacheInlayHints>>>> {
        self.update(cx, |project, cx| {
            project
                .lsp_store()
                .update(cx, |lsp_store, cx| lsp_store.inlay_hints(invalidate, buffer, ranges, known_chunks, cx))
        })
        .ok()
    }

    fn semantic_tokens(
        &self,
        buffer: Entity<Buffer>,
        cx: &mut App,
    ) -> Option<Shared<Task<result::Result<BufferSemanticTokens, Arc<anyhow::Error>>>>> {
        self.update(cx, |this, cx| this.lsp_store().update(cx, |lsp_store, cx| lsp_store.semantic_tokens(buffer, cx)))
            .ok()
    }

    fn range_for_rename(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        cx: &mut App,
    ) -> Task<Result<Option<RenameTarget>>> {
        let Some(this) = self.upgrade() else {
            return Task::ready(Ok(None));
        };

        this.update(cx, |project, cx| {
            if Project::is_java(buffer, cx) {
                let range = project.prepare_java_rename(buffer, position, cx);
                return cx
                    .spawn(async move |_, _| Ok(Some(RenameTarget { range: range.await?, language_server_id: None })));
            }
            let buffer = buffer.clone();
            let task = project.prepare_rename(buffer.clone(), position, cx);
            cx.spawn(async move |project, cx| {
                let target = match task.await? {
                    PrepareRenameResponse::Success { range, language_server_id } => {
                        Some(RenameTarget { range, language_server_id })
                    }
                    PrepareRenameResponse::InvalidPosition => None,
                    PrepareRenameResponse::OnlyUnpreparedRenameSupported => {
                        // Fallback on using TreeSitter info to determine identifier range
                        buffer.read_with(cx, |buffer, _| {
                            let snapshot = buffer.snapshot();
                            let (range, kind) = snapshot.surrounding_word(position, None);
                            if kind != Some(CharKind::Word) {
                                return None;
                            }
                            Some(RenameTarget {
                                range: snapshot.anchor_before(range.start)..snapshot.anchor_after(range.end),
                                language_server_id: None,
                            })
                        })
                    }
                };
                if target.is_none() {
                    bail!(project.update(cx, |project, cx| project.rename_unavailable_message(&buffer, cx))?);
                }
                Ok(target)
            })
        })
    }

    fn perform_rename(
        &self,
        buffer: &Entity<Buffer>,
        position: text::Anchor,
        new_name: String,
        language_server_id: Option<LanguageServerId>,
        cx: &mut App,
    ) -> Option<Task<Result<ProjectTransaction>>> {
        self.update(cx, |project, cx| {
            project.perform_rename(buffer.clone(), position, new_name, language_server_id, cx)
        })
        .ok()
    }
}

fn consume_contiguous_rows(
    contiguous_row_selections: &mut Vec<Selection<Point>>,
    selection: &Selection<Point>,
    display_map: &DisplaySnapshot,
    selections: &mut Peekable<Iter<Selection<Point>>>,
) -> (MultiBufferRow, MultiBufferRow) {
    contiguous_row_selections.push(*selection);
    let start_row = starting_row(selection, display_map);
    let mut end_row = ending_row(selection, display_map);

    while let Some(next_selection) = selections.peek() {
        if next_selection.start.row <= end_row.0 {
            end_row = ending_row(next_selection, display_map);
            contiguous_row_selections.push(*selections.next().unwrap());
        } else {
            break;
        }
    }
    (start_row, end_row)
}

fn starting_row(selection: &Selection<Point>, display_map: &DisplaySnapshot) -> MultiBufferRow {
    if selection.start.column > 0 {
        MultiBufferRow(display_map.prev_line_boundary(selection.start).0.row)
    } else {
        MultiBufferRow(selection.start.row)
    }
}

fn ending_row(next_selection: &Selection<Point>, display_map: &DisplaySnapshot) -> MultiBufferRow {
    if next_selection.end.column > 0 || next_selection.is_empty() {
        MultiBufferRow(display_map.next_line_boundary(next_selection.end).0.row + 1)
    } else {
        MultiBufferRow(next_selection.end.row)
    }
}

impl EditorSnapshot {
    pub fn language_at<T: ToOffset>(&self, position: T) -> Option<&Arc<Language>> {
        self.display_snapshot.buffer_snapshot().language_at(position)
    }

    pub fn display_row_for_inline_code_action(&self, buffer_point: Point) -> Option<DisplayRow> {
        if self.is_line_folded(MultiBufferRow(buffer_point.row)) {
            return None;
        }

        let line_indent = self.display_snapshot.buffer_snapshot().line_indent_for_row(MultiBufferRow(buffer_point.row));
        if line_indent.is_line_blank() {
            return None;
        }

        const INLINE_SLOT_CHAR_LIMIT: u32 = 4;
        const MAX_ALTERNATE_DISTANCE: u32 = 8;

        let is_valid_row = |row_candidate: u32| -> bool {
            if self.is_line_folded(MultiBufferRow(row_candidate)) {
                return false;
            }
            if buffer_point.row == row_candidate {
                if buffer_point.column < INLINE_SLOT_CHAR_LIMIT {
                    return false;
                }
            } else {
                let candidate_point = MultiBufferPoint { row: row_candidate, column: 0 };
                let range = if candidate_point < buffer_point {
                    candidate_point..buffer_point
                } else {
                    buffer_point..candidate_point
                };
                if self.display_snapshot.buffer_snapshot().excerpt_containing(range).is_none() {
                    return false;
                }
            }
            let line_indent =
                self.display_snapshot.buffer_snapshot().line_indent_for_row(MultiBufferRow(row_candidate));
            if line_indent.is_line_blank() {
                true
            } else {
                let indent_size =
                    self.display_snapshot.buffer_snapshot().indent_size_for_line(MultiBufferRow(row_candidate));
                if indent_size.len >= INLINE_SLOT_CHAR_LIMIT {
                    true
                } else if row_candidate == buffer_point.row {
                    let display_row =
                        self.display_snapshot.point_to_display_point(buffer_point, text::Bias::Left).row();
                    let line_start_display_row = self
                        .display_snapshot
                        .point_to_display_point(Point::new(buffer_point.row, 0), text::Bias::Left)
                        .row();
                    if display_row > line_start_display_row {
                        self.display_snapshot
                            .soft_wrap_indent(DisplayRow(display_row.0 - 1))
                            .is_some_and(|indent| indent >= INLINE_SLOT_CHAR_LIMIT)
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
        };

        let new_buffer_row = if is_valid_row(buffer_point.row) {
            Some(buffer_point.row)
        } else {
            let max_row = self.display_snapshot.buffer_snapshot().max_point().row;
            (1..=MAX_ALTERNATE_DISTANCE).find_map(|offset| {
                let row_above = buffer_point.row.saturating_sub(offset);
                let row_below = buffer_point.row + offset;
                if row_above != buffer_point.row && is_valid_row(row_above) {
                    Some(row_above)
                } else if row_below <= max_row && is_valid_row(row_below) {
                    Some(row_below)
                } else {
                    None
                }
            })
        }?;

        let mut new_display_row = self
            .display_snapshot
            .point_to_display_point(Point { row: new_buffer_row, column: buffer_point.column }, text::Bias::Left)
            .row();

        let line_start_display_row = self
            .display_snapshot
            .point_to_display_point(Point { row: new_buffer_row, column: 0 }, text::Bias::Left)
            .row();

        if new_display_row > line_start_display_row
            && self
                .display_snapshot
                .soft_wrap_indent(DisplayRow(new_display_row.0 - 1))
                .is_some_and(|indent| indent < INLINE_SLOT_CHAR_LIMIT)
        {
            new_display_row = line_start_display_row;
        }

        Some(new_display_row)
    }

    pub const fn is_focused(&self) -> bool {
        self.is_focused
    }

    pub fn placeholder_text(&self) -> Option<String> {
        self.placeholder_display_snapshot.as_ref().map(|display_map| display_map.text())
    }

    pub fn scroll_position(&self) -> gpui::Point<ScrollOffset> {
        self.scroll_anchor.scroll_position(&self.display_snapshot)
    }

    pub fn max_line_number_width(&self, style: &EditorStyle, window: &mut Window) -> Pixels {
        let digit_count = self.widest_line_number().ilog10() + 1;
        column_pixels(style, digit_count as usize, window)
    }

    pub fn gutter_dimensions(
        &self,
        font_id: FontId,
        font_size: Pixels,
        style: &EditorStyle,
        window: &mut Window,
        cx: &App,
    ) -> GutterDimensions {
        if self.show_gutter
            && let Some(ch_width) = cx.text_system().ch_width(font_id, font_size).log_err()
            && let Some(ch_advance) = cx.text_system().ch_advance(font_id, font_size).log_err()
        {
            let show_git_gutter = self.show_git_diff_gutter.unwrap_or(true);
            let show_line_numbers = self.show_line_numbers;
            let line_gutter_width = if show_line_numbers {
                // Avoid flicker-like gutter resizes when the line number gains another digit by
                // only resizing the gutter on files with > 10**MIN_LINE_NUMBER_DIGITS lines.
                let min_digits = MIN_LINE_NUMBER_DIGITS.max(self.sticky_line_number_digits);
                let min_width_for_number_on_gutter = ch_advance * min_digits as f32;
                self.max_line_number_width(style, window).max(min_width_for_number_on_gutter)
            } else {
                0.0.into()
            };

            let git_blame_entries_width = self.git_blame_gutter_max_author_length.map(|max_author_length| {
                let renderer = cx.global::<GlobalBlameRenderer>().0.clone();
                const DATE: &str = "31 Dec 2026";

                let max_char_count = max_author_length.min(renderer.max_author_length()) + DATE.len();

                ch_advance * max_char_count + renderer.blame_entry_non_text_width(window, cx)
            });

            let is_singleton = self.buffer_snapshot().is_singleton();

            let left_padding = git_blame_entries_width.unwrap_or(Pixels::ZERO)
                + if !is_singleton {
                    ch_width * 4.0
                // runnables and the copy-file-location hover button share this space;
                // the hover button is always available, so only an explicit opt-out
                // (e.g. previews) drops it
                } else if self.show_runnables != Some(false) {
                    ch_width * 3.0
                } else if show_git_gutter && show_line_numbers {
                    ch_width * 2.0
                } else if show_git_gutter || show_line_numbers {
                    ch_width
                } else {
                    px(0.)
                };

            let shows_folds = is_singleton;

            let right_padding = if shows_folds && show_line_numbers {
                ch_width * 4.0
            } else if shows_folds || (!is_singleton && show_line_numbers) {
                ch_width * 3.0
            } else if show_line_numbers {
                ch_width
            } else {
                px(0.)
            };

            let relations_width = ch_width * (relations::SLOT_COLUMNS * self.relation_slots as f32);

            GutterDimensions {
                left_padding,
                right_padding,
                relations_width,
                width: line_gutter_width + left_padding + relations_width + right_padding,
                margin: GutterDimensions::default_gutter_margin(font_id, font_size, cx),
                git_blame_entries_width,
            }
        } else if self.offset_content {
            GutterDimensions::default_with_margin(font_id, font_size, cx)
        } else {
            GutterDimensions::default()
        }
    }
}

pub fn column_pixels(style: &EditorStyle, column: usize, window: &Window) -> Pixels {
    let font_size = style.text.font_size.to_pixels(window.rem_size());
    let layout = window.text_system().shape_line(
        SharedString::from(" ".repeat(column)),
        font_size,
        &[TextRun { len: column, font: style.text.font(), color: Hsla::default(), ..Default::default() }],
        None,
    );

    layout.width
}

impl Deref for EditorSnapshot {
    type Target = DisplaySnapshot;

    fn deref(&self) -> &Self::Target {
        &self.display_snapshot
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    InputIgnored {
        text: Arc<str>,
    },
    InputHandled {
        utf16_range_to_replace: Option<Range<isize>>,
        text: Arc<str>,
    },
    BufferRangesUpdated {
        buffer: Entity<Buffer>,
        path_key: PathKey,
        ranges: Vec<ExcerptRange<text::Anchor>>,
    },
    BuffersRemoved {
        removed_buffer_ids: Vec<BufferId>,
    },
    BuffersEdited {
        buffer_ids: Vec<BufferId>,
    },
    BufferFoldToggled {
        ids: Vec<BufferId>,
        folded: bool,
    },
    ExpandExcerptsRequested {
        excerpt_anchors: Vec<Anchor>,
        lines: u32,
        direction: ExpandExcerptDirection,
    },
    OpenExcerptsRequested {
        selections_by_buffer: FxHashMap<BufferId, (Vec<Range<BufferOffset>>, Option<u32>)>,
        split: bool,
    },
    /// Emitted when an underlying buffer changes, including edits made through another editor.
    BufferEdited,
    /// Emitted when this editor creates, undoes, or redoes an edit transaction.
    Edited {
        /// The transaction that changed the editor's buffer.
        transaction_id: clock::Lamport,
    },
    Reparsed(BufferId),
    /// A buffer's language changed, e.g. once a newly opened file is detected.
    LanguageChanged,
    Focused,
    FocusedIn,
    Blurred,
    DirtyChanged,
    Saved,
    CapabilityChanged,
    TitleChanged,
    FileHandleChanged,
    SelectionsChanged {
        local: bool,
    },
    ScrollPositionChanged {
        local: bool,
        autoscroll: bool,
    },
    TransactionUndone {
        transaction_id: clock::Lamport,
    },
    TransactionBegun {
        transaction_id: clock::Lamport,
    },
    /// LSP document symbols for some buffer were fetched or dropped.
    DocumentSymbolsChanged,
    PushedToNavHistory {
        anchor: Anchor,
        is_deactivate: bool,
    },
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        match self.preview_in_place() {
            Some(preview) => preview.focus_handle.clone(),
            None => self.focus_handle.clone(),
        }
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_usage_counts(cx);
        let source = EditorElement::new(&cx.entity(), self.create_style(cx));
        self.render_with_inline_preview(source, cx)
    }
}

trait SelectionExt {
    fn display_range(&self, map: &DisplaySnapshot) -> Range<DisplayPoint>;
    fn spanned_rows(&self, include_end_if_at_line_start: bool, map: &DisplaySnapshot) -> Range<MultiBufferRow>;
}

impl<T: ToPoint + ToOffset> SelectionExt for Selection<T> {
    fn display_range(&self, map: &DisplaySnapshot) -> Range<DisplayPoint> {
        let start = self.start.to_point(map.buffer_snapshot()).to_display_point(map);
        let end = self.end.to_point(map.buffer_snapshot()).to_display_point(map);
        if self.reversed { end..start } else { start..end }
    }

    fn spanned_rows(&self, include_end_if_at_line_start: bool, map: &DisplaySnapshot) -> Range<MultiBufferRow> {
        let start = self.start.to_point(map.buffer_snapshot());
        let mut end = self.end.to_point(map.buffer_snapshot());
        if !include_end_if_at_line_start && start.row != end.row && end.column == 0 {
            end.row -= 1;
        }

        let buffer_start = map.prev_line_boundary(start).0;
        let buffer_end = map.next_line_boundary(end).0;
        MultiBufferRow(buffer_start.row)..MultiBufferRow(buffer_end.row + 1)
    }
}

impl<T: InvalidationRegion> InvalidationStack<T> {
    fn invalidate<S>(&mut self, selections: &[Selection<S>], buffer: &MultiBufferSnapshot)
    where
        S: Clone + ToOffset,
    {
        while let Some(region) = self.last() {
            let all_selections_inside_invalidation_ranges = if selections.len() == region.ranges().len() {
                selections.iter().zip(region.ranges().iter().map(|r| r.to_offset(buffer))).all(
                    |(selection, invalidation_range)| {
                        let head = selection.head().to_offset(buffer);
                        invalidation_range.start <= head && invalidation_range.end >= head
                    },
                )
            } else {
                false
            };

            if all_selections_inside_invalidation_ranges {
                break;
            } else {
                self.pop();
            }
        }
    }
}

#[derive(Clone)]
struct ErasedEditorImpl(Entity<Editor>);

impl ui_input::ErasedEditor for ErasedEditorImpl {
    fn text(&self, cx: &App) -> String {
        self.0.read(cx).text(cx)
    }

    fn set_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |this, cx| {
            this.set_text(text, window, cx);
        })
    }

    fn clear(&self, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |this, cx| this.clear(window, cx));
    }

    fn set_placeholder_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |this, cx| {
            this.set_placeholder_text(text, window, cx);
        });
    }

    fn set_multiline(&self, max_lines: Option<usize>, _window: &mut Window, cx: &mut App) {
        self.0.update(cx, |this, cx| {
            if let Some(max_lines) = max_lines {
                this.set_mode(EditorMode::AutoHeight { min_lines: 1, max_lines: Some(max_lines) });
                this.set_soft_wrap_mode(language_settings::SoftWrap::EditorWidth, cx);
            } else {
                this.set_mode(EditorMode::SingleLine);
            }
            cx.notify();
        });
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus_handle(cx)
    }

    fn render(&self, _: &mut Window, cx: &App) -> AnyElement {
        let theme_color = cx.theme().colors();

        let text_style = TextStyle {
            font_family: font::ui_font().family.clone(),
            font_features: font::ui_font().features.clone(),
            font_size: rems(0.875).into(),
            font_weight: font::ui_font().weight,
            font_style: FontStyle::Normal,
            line_height: relative(1.2),
            color: theme_color.text,
            ..Default::default()
        };
        let editor_style = EditorStyle {
            background: theme_color.ghost_element_background,
            cursor_colors: cx.theme().cursor_colors(),
            syntax: cx.theme().syntax(),
            text: text_style,
            ..Default::default()
        };
        EditorElement::new(&self.0, editor_style).into_any()
    }

    fn as_any(&self) -> &dyn Any {
        &self.0
    }

    fn move_selection_to_end(&self, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |editor, cx| {
            let editor_offset = editor.buffer().read(cx).len(cx);
            editor.change_selections(SelectionEffects::scroll(Autoscroll::Next), window, cx, |s| {
                s.select_ranges(Some(editor_offset..editor_offset))
            });
        });
    }

    fn select_all(&self, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |editor, cx| {
            editor.select_all(&SelectAll, window, cx);
        });
    }

    fn subscribe(
        &self,
        mut callback: Box<dyn FnMut(ui_input::ErasedEditorEvent, &mut Window, &mut App) + 'static>,
        window: &mut Window,
        cx: &mut App,
    ) -> Subscription {
        window.subscribe(&self.0, cx, move |_, event: &EditorEvent, window, cx| {
            let event = match event {
                EditorEvent::BufferEdited => ui_input::ErasedEditorEvent::BufferEdited,
                EditorEvent::Blurred => ui_input::ErasedEditorEvent::Blurred,
                _ => return,
            };
            (callback)(event, window, cx);
        })
    }

    fn set_masked(&self, masked: bool, _window: &mut Window, cx: &mut App) {
        self.0.update(cx, |editor, cx| {
            editor.set_masked(masked, cx);
        });
    }

    fn set_read_only(&self, read_only: bool, cx: &mut App) {
        self.0.update(cx, |editor, cx| {
            editor.set_read_only(read_only);
            cx.notify();
        });
    }
}
impl<T> Default for InvalidationStack<T> {
    fn default() -> Self {
        Self(Vec::default())
    }
}

impl<T> Deref for InvalidationStack<T> {
    type Target = Vec<T>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for InvalidationStack<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl InvalidationRegion for SnippetState {
    fn ranges(&self) -> &[Range<Anchor>] {
        &self.ranges[self.active_index]
    }
}

pub fn styled_runs_for_code_label<'a>(
    label: &'a CodeLabel,
    syntax_theme: &'a theme::SyntaxTheme,
    cursor_colors: &'a theme::CursorColors,
) -> impl 'a + Iterator<Item = (Range<usize>, HighlightStyle)> {
    let fade_out = HighlightStyle { fade_out: Some(0.35), ..Default::default() };

    if label.runs.is_empty() {
        let desc_start = label.filter_range.end;
        let fade_run = (desc_start < label.text.len()).then_some((desc_start..label.text.len(), fade_out));
        return Either::Left(fade_run.into_iter());
    }

    let mut prev_end = label.filter_range.end;
    Either::Right(label.runs.iter().enumerate().flat_map(move |(ix, (range, highlight_id))| {
        let style = if *highlight_id == language::HighlightId::TABSTOP_INSERT_ID {
            HighlightStyle { color: Some(cursor_colors.cursor), ..Default::default() }
        } else if *highlight_id == language::HighlightId::TABSTOP_REPLACE_ID {
            HighlightStyle { background_color: Some(cursor_colors.selection), ..Default::default() }
        } else if let Some(style) = syntax_theme.get(*highlight_id).copied() {
            style
        } else {
            return SmallVec::default();
        };

        let mut runs = SmallVec::<[(Range<usize>, HighlightStyle); 3]>::new();
        let muted_style = style.highlight(fade_out);
        if range.start >= label.filter_range.end {
            if range.start > prev_end {
                runs.push((prev_end..range.start, fade_out));
            }
            runs.push((range.clone(), muted_style));
        } else if range.end <= label.filter_range.end {
            runs.push((range.clone(), style));
        } else {
            runs.push((range.start..label.filter_range.end, style));
            runs.push((label.filter_range.end..range.end, muted_style));
        }
        prev_end = cmp::max(prev_end, range.end);

        if ix + 1 == label.runs.len() && label.text.len() > prev_end {
            runs.push((prev_end..label.text.len(), fade_out));
        }

        runs
    }))
}

pub trait RangeToAnchorExt: Sized {
    fn to_anchors(self, snapshot: &MultiBufferSnapshot) -> Range<Anchor>;

    fn to_display_points(self, snapshot: &EditorSnapshot) -> Range<DisplayPoint> {
        let anchor_range = self.to_anchors(snapshot.buffer_snapshot());
        anchor_range.start.to_display_point(snapshot)..anchor_range.end.to_display_point(snapshot)
    }
}

impl<T: ToOffset> RangeToAnchorExt for Range<T> {
    fn to_anchors(self, snapshot: &MultiBufferSnapshot) -> Range<Anchor> {
        let start_offset = self.start.to_offset(snapshot);
        let end_offset = self.end.to_offset(snapshot);
        if start_offset == end_offset {
            snapshot.anchor_before(start_offset)..snapshot.anchor_before(end_offset)
        } else {
            snapshot.anchor_after(self.start)..snapshot.anchor_before(self.end)
        }
    }
}

pub trait RowExt {
    fn as_f64(&self) -> f64;

    fn next_row(&self) -> Self;

    fn previous_row(&self) -> Self;

    fn minus(&self, other: Self) -> u32;
}

impl RowExt for DisplayRow {
    fn as_f64(&self) -> f64 {
        self.0 as f64
    }

    fn next_row(&self) -> Self {
        Self(self.0 + 1)
    }

    fn previous_row(&self) -> Self {
        Self(self.0.saturating_sub(1))
    }

    fn minus(&self, other: Self) -> u32 {
        self.0 - other.0
    }
}

impl RowExt for MultiBufferRow {
    fn as_f64(&self) -> f64 {
        self.0 as f64
    }

    fn next_row(&self) -> Self {
        Self(self.0 + 1)
    }

    fn previous_row(&self) -> Self {
        Self(self.0.saturating_sub(1))
    }

    fn minus(&self, other: Self) -> u32 {
        self.0 - other.0
    }
}

trait RowRangeExt {
    type Row;

    fn len(&self) -> usize;

    fn iter_rows(&self) -> impl DoubleEndedIterator<Item = Self::Row>;
}

impl RowRangeExt for Range<MultiBufferRow> {
    type Row = MultiBufferRow;

    fn len(&self) -> usize {
        (self.end.0 - self.start.0) as usize
    }

    fn iter_rows(&self) -> impl DoubleEndedIterator<Item = MultiBufferRow> {
        (self.start.0..self.end.0).map(MultiBufferRow)
    }
}

impl RowRangeExt for Range<DisplayRow> {
    type Row = DisplayRow;

    fn len(&self) -> usize {
        (self.end.0 - self.start.0) as usize
    }

    fn iter_rows(&self) -> impl DoubleEndedIterator<Item = DisplayRow> {
        (self.start.0..self.end.0).map(DisplayRow)
    }
}

/// If select range has more than one line, we
/// just point the cursor to range.start.
const fn collapse_multiline_range(range: Range<Point>) -> Range<Point> {
    if range.start.row == range.end.row { range } else { range.start..range.start }
}

const GUTTER_COPIED_STATE_DURATION: Duration = Duration::from_secs(2);

const UPDATE_DEBOUNCE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineHighlight {
    pub background: Background,
    pub border: Option<gpui::Hsla>,
    pub include_gutter: bool,
    pub type_id: Option<TypeId>,
}

struct LineManipulationResult {
    pub new_text: String,
    pub line_count_before: usize,
    pub line_count_after: usize,
}

#[cfg(test)]
mod tests {
    use std::any::Any;

    use gpui::Modifiers;

    use super::Addon;
    use super::ColumnarMode;
    use super::DiffViewStyle;
    use super::Editor;
    use super::EditorMode;
    use super::MinimapVisibility;

    struct DefaultAddon;

    impl Addon for DefaultAddon {
        fn to_any(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn test_addon_shows_project_file_actions_by_default() {
        assert!(DefaultAddon.shows_project_file_actions());
    }

    #[test]
    fn new_file_goes_beside_the_open_one() {
        let path = |worktree: usize, path: &str| super::ProjectPath {
            worktree_id: super::WorktreeId::from_usize(worktree),
            path: util::rel_path::RelPath::new(super::Path::new(path)).unwrap().into_arc(),
        };
        let folders = [path(1, "").worktree_id, path(2, "").worktree_id];
        let directory = |file| super::new_file_directory(file, &folders);
        assert_eq!(directory(Some(path(2, "src/main/App.java"))), Some(path(2, "src/main")));
        assert_eq!(directory(Some(path(2, "pom.xml"))), Some(path(2, "")));
        // A library's file, or none.
        assert_eq!(directory(Some(path(7, "java/util/List.java"))), Some(path(1, "")));
        assert_eq!(directory(None), Some(path(1, "")));
        assert_eq!(super::new_file_directory(Some(path(7, "a.txt")), &[]), None);
    }

    #[test]
    fn minimap_visible_by_default_only_in_full_editors() {
        assert!(MinimapVisibility::for_mode(&EditorMode::full()).visible());
        assert!(!MinimapVisibility::for_mode(&EditorMode::SingleLine).visible());
    }

    #[test]
    fn minimap_hidden_by_default() {
        let shown = MinimapVisibility::for_mode(&EditorMode::full());
        let hidden = shown.hidden();
        assert!(!hidden.visible());
        assert!(hidden != MinimapVisibility::Disabled);
    }

    #[test]
    fn minimap_off_is_remembered_as_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let off_file = dir.path().join("minimap-off");
        super::save_minimap_shown(false, &off_file).unwrap();
        assert!(off_file.exists());
        super::save_minimap_shown(true, &off_file).unwrap();
        assert!(!off_file.exists());
    }

    #[test]
    fn columnar_selection_from_mouse_with_shift_and_secondary() {
        let modifiers = Modifiers { shift: true, ..Modifiers::secondary_key() };
        assert!(matches!(Editor::columnar_selection_mode(&modifiers), Some(ColumnarMode::FromMouse)));
    }

    #[test]
    fn columnar_selection_from_selection_with_shift_and_alt() {
        let modifiers = Modifiers { shift: true, alt: true, ..Modifiers::default() };
        assert!(matches!(Editor::columnar_selection_mode(&modifiers), Some(ColumnarMode::FromSelection)));
    }

    #[test]
    fn no_columnar_selection_without_shift_combo() {
        assert!(Editor::columnar_selection_mode(&Modifiers { alt: true, ..Modifiers::default() }).is_none());
        assert!(Editor::columnar_selection_mode(&Modifiers { shift: true, ..Modifiers::default() }).is_none());
        let three = Modifiers { shift: true, alt: true, control: true, ..Modifiers::default() };
        assert!(Editor::columnar_selection_mode(&three).is_none());
    }

    #[test]
    fn diff_view_style_defaults_to_split() {
        assert_eq!(DiffViewStyle::default(), DiffViewStyle::Split);
    }

    #[test]
    fn disabled_minimap_stays_disabled() {
        let disabled = MinimapVisibility::Disabled;
        assert!(!disabled.visible());
        assert!(disabled.hidden() == MinimapVisibility::Disabled);
    }
}
