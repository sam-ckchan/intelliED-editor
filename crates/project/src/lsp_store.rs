//! LSP store provides unified access to the language server protocol.
//! The consumers of LSP store can interact with language servers without knowing exactly which language server they're interacting with.
//!
//! [`LocalLspStore`] manages the lifecycle of language servers; [`LspStore`] is the interface consumers use.
//! The actual implementation of the LSP protocol is handled by [`lsp`] crate.
use std::cell::LazyCell;
use std::collections::btree_map as std_collections_btree_map;
use std::fmt;
use std::fmt::Display;
use std::slice;

use async_macos::command;
use lsp::notification::DidChangeConfiguration;
use lsp::notification::DidChangeTextDocument;
use lsp::notification::DidChangeWatchedFiles;
use lsp::notification::DidSaveTextDocument;
use lsp::notification::LogMessage;
use lsp::notification::LogTrace;
use lsp::notification::Progress;
use lsp::notification::PublishDiagnostics;
use lsp::notification::ShowMessage;
use lsp::notification::WorkDoneProgressCancel;
use lsp::request::ApplyWorkspaceEdit;
use lsp::request::CodeActionResolveRequest;
use lsp::request::CodeLensRefresh;
use lsp::request::CodeLensResolve;
use lsp::request::ExecuteCommand;
use lsp::request::Formatting;
use lsp::request::InlayHintRefreshRequest;
use lsp::request::RangeFormatting;
use lsp::request::RegisterCapability;
use lsp::request::Request;
use lsp::request::ResolveCompletionItem;
use lsp::request::SemanticTokensRefresh;
use lsp::request::ShowDocument;
use lsp::request::ShowMessageRequest;
use lsp::request::UnregisterCapability;
use lsp::request::WorkDoneProgressCreate;
use lsp::request::WorkspaceConfiguration;
use lsp::request::WorkspaceDiagnosticRefresh;
use lsp::request::WorkspaceFoldersRequest;
use lsp::request::WorkspaceSymbolRequest;
pub mod code_lens;
mod document_colors;
mod document_links;
mod document_symbols;
mod dynamic_registration;
mod folding_ranges;
mod inlay_hints;
pub mod log_store;
pub mod lsp_ext_command;
pub mod rust_analyzer_ext;
mod rust_implementations;
mod semantic_tokens;
pub mod usage_counts;

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::collections::btree_map;
use std::convert::TryInto;
use std::ffi::OsStr;
use std::iter;
use std::mem;
use std::ops::ControlFlow;
use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;
use std::path::{self};
use std::pin::pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{self};
use std::time::Duration;
use std::time::Instant;
use std::vec;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::anyhow;
use async_trait::async_trait;
use clock::Global;
pub use document_colors::DocumentColors;
pub use document_links::BufferDocumentLinks;
pub use document_links::DocumentLinkId;
pub use document_links::LspDocumentLink;
pub use document_links::ResolvedDocumentLink;
pub use folding_ranges::LspFoldingRange;
#[allow(clippy::wildcard_imports)]
pub use fs::*;
use futures::AsyncWriteExt;
use futures::Future;
use futures::FutureExt;
use futures::StreamExt;
use futures::channel::mpsc;
use futures::channel::oneshot;
use futures::future::Shared;
use futures::future::join_all;
use futures::select;
use futures::select_biased;
use futures::stream::FuturesUnordered;
use globset::Glob;
use globset::GlobBuilder;
use globset::GlobMatcher;
use globset::GlobSet;
use globset::GlobSetBuilder;
use gpui::App;
use gpui::AppContext;
use gpui::AsyncApp;
use gpui::Context;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::PromptLevel;
use gpui::SharedString;
use gpui::Task;
use gpui::WeakEntity;
use itertools::Itertools as _;
use language::Bias;
use language::BinaryStatus;
use language::Buffer;
use language::BufferRow;
use language::BufferSnapshot;
use language::CachedLspAdapter;
use language::CodeLabel;
use language::CodeLabelExt;
use language::Diagnostic;
use language::DiagnosticEntry;
use language::DiagnosticMessage;
use language::DiagnosticSet;
use language::DiagnosticSourceKind;
use language::Diff;
use language::File as _;
use language::Language;
use language::LanguageAwareStyling;
use language::LanguageName;
use language::LanguageRegistry;
use language::LanguageServerStatusUpdate;
use language::LocalFile;
pub use language::Location;
use language::LspAdapter;
use language::LspAdapterDelegate;
use language::ManifestDelegate;
use language::ManifestName;
use language::Patch;
use language::PointUtf16;
use language::RelatedInformation;
use language::RelatedLocation;
use language::ServerNotInstalled;
use language::TextBufferSnapshot;
use language::ToOffset;
use language::ToPointUtf16;
use language::Transaction;
use language::Unclipped;
use language::language_settings::COMPLETIONS;
use language::language_settings::FormatOnSave;
use language::language_settings::Formatter;
use language::language_settings::LINE_ENDING;
use language::language_settings::LanguageSettings;
use language::language_settings::LineEndingSetting;
use language::lsp_to_symbol_kind;
use language::point_to_lsp;
use language::range_from_lsp;
use language::range_to_lsp;
use lsp::AdapterServerCapabilities;
use lsp::CodeActionKind;
use lsp::CompletionContext;
use lsp::DiagnosticServerCapabilities;
use lsp::DiagnosticSeverity;
use lsp::DiagnosticTag;
use lsp::DidChangeWatchedFilesRegistrationOptions;
use lsp::Edit;
use lsp::FileOperationFilter;
use lsp::FileOperationPatternKind;
use lsp::FileOperationRegistrationOptions;
use lsp::FileRename;
use lsp::FileSystemWatcher;
use lsp::LSP_REQUEST_TIMEOUT;
use lsp::LanguageServer;
use lsp::LanguageServerBinary;
use lsp::LanguageServerId;
use lsp::LanguageServerName;
use lsp::LanguageServerSelector;
use lsp::LspRequestFuture;
use lsp::MessageActionItem;
use lsp::MessageType;
use lsp::OneOf;
use lsp::RenameFilesParams;
use lsp::TextEdit;
use lsp::Uri;
use lsp::WillRenameFiles;
use lsp::WorkDoneProgressCancelParams;
use lsp::notification::DidRenameFiles;
pub use lsp_store::inlay_hints::CacheInlayHints;
pub use lsp_store::inlay_hints::CacheInlayHintsTask;
pub use lsp_store::inlay_hints::InvalidationStrategy;
use parking_lot::Mutex;
use rand::prelude::RngExt;
use rand::prelude::StdRng;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
pub use semantic_tokens::BufferSemanticToken;
pub use semantic_tokens::BufferSemanticTokens;
pub use semantic_tokens::SemanticTokenStylizer;
pub use semantic_tokens::TokenType;
use serde::Serialize;
use serde_json::Value;
use sha2::Digest;
use sha2::Sha256;
use snippet::Snippet;
use sum_tree::Dimensions;
use text::Anchor;
use text::BufferId;
use text::LineEnding;
use text::OffsetRangeExt;
use text::ToPoint as _;
use util::ConnectionResult;
use util::ResultExt as _;
use util::defer;
use util::paths::SanitizedPath;
use util::post_inc;
use util::rel_path::RelPath;
use util::rel_path::RelPathBuf;
use util::union_json_value_into;
pub use worktree::Entry;
pub use worktree::EntryKind;
pub use worktree::FS_WATCH_LATENCY;
pub use worktree::File;
pub use worktree::PathChange;
pub use worktree::ProjectEntryId;
pub use worktree::UpdatedEntriesSet;
pub use worktree::UpdatedGitRepositoriesSet;
pub use worktree::Worktree;
pub use worktree::WorktreeId;
pub use worktree::WorktreeSettings;

use self::code_lens::CodeLensData;
use self::document_colors::DocumentColorData;
use self::document_links::DocumentLinksData;
use self::document_symbols::DocumentSymbolsData;
use self::dynamic_registration::DynamicRegistrations;
use self::inlay_hints::BufferInlayHints;
use crate::CodeAction;
use crate::Completion;
use crate::CompletionDisplayOptions;
use crate::CompletionResponse;
use crate::CompletionSource;
use crate::CoreCompletion;
use crate::Hover;
use crate::InlayHint;
use crate::InlayId;
use crate::LocationLink;
use crate::LspAction;
use crate::LspPullDiagnostics;
use crate::ManifestProvidersStore;
use crate::ProjectItem;
use crate::ProjectPath;
use crate::ProjectTransaction;
use crate::PulledDiagnostics;
use crate::ResolveState;
use crate::Symbol;
use crate::biome;
use crate::buffer_store::BufferStore;
use crate::buffer_store::BufferStoreEvent;
use crate::environment::ProjectEnvironment;
use crate::lsp_command::GetCodeActions;
use crate::lsp_command::GetCodeLens;
use crate::lsp_command::GetCompletions;
use crate::lsp_command::GetDeclarations;
use crate::lsp_command::GetDefinitions;
use crate::lsp_command::GetDocumentDiagnostics;
use crate::lsp_command::GetHover;
use crate::lsp_command::GetImplementations;
use crate::lsp_command::GetReferences;
use crate::lsp_command::GetTypeDefinitions;
use crate::lsp_command::InlayHints;
use crate::lsp_command::LinkedEditingRange;
use crate::lsp_command::LspCommand;
use crate::lsp_command::OnTypeFormatting;
use crate::lsp_command::file_path_to_lsp_url;
use crate::lsp_command::{self};
use crate::lsp_store::folding_ranges::FoldingRangeData;
use crate::lsp_store::semantic_tokens::SemanticTokenConfig;
use crate::lsp_store::semantic_tokens::SemanticTokensData;
use crate::lsp_store::{self};
use crate::manifest_tree::LanguageServerTree;
use crate::manifest_tree::LanguageServerTreeNode;
use crate::manifest_tree::LaunchDisposition;
use crate::manifest_tree::ManifestQueryDelegate;
use crate::manifest_tree::ManifestTree;
use crate::worktree_store::WorktreeStore;
use crate::worktree_store::WorktreeStoreEvent;

const SERVER_LAUNCHING_BEFORE_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
pub const SERVER_PROGRESS_THROTTLE_TIMEOUT: Duration = Duration::from_millis(100);
const WORKSPACE_DIAGNOSTICS_TOKEN_START: &str = "id:";
const WORKSPACE_DIAGNOSTICS_REPULL_DELAY: Duration = Duration::from_secs(2);
const CROSS_BUFFER_DIAGNOSTICS_PULL_DELAY: Duration = Duration::from_millis(100);
const DOCUMENT_DIAGNOSTICS_RETRIGGER_LIMIT: usize = 3;
const DOCUMENT_DIAGNOSTICS_RETRIGGER_DELAY: Duration = Duration::from_millis(100);
/// Buffers with a longer line skip language server features entirely.
const MAX_LSP_BUFFER_LINE_LENGTH: u32 = 20_000;
static NEXT_PROMPT_REQUEST_ID: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum ProgressToken {
    Number(i32),
    String(SharedString),
}

impl Display for ProgressToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(number) => write!(f, "{number}"),
            Self::String(string) => write!(f, "{string}"),
        }
    }
}

impl ProgressToken {
    fn from_lsp(value: lsp::NumberOrString) -> Self {
        match value {
            lsp::NumberOrString::Number(number) => Self::Number(number),
            lsp::NumberOrString::String(string) => Self::String(SharedString::new(string)),
        }
    }

    fn to_lsp(&self) -> lsp::NumberOrString {
        match self {
            Self::Number(number) => lsp::NumberOrString::Number(*number),
            Self::String(string) => lsp::NumberOrString::String(string.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatTrigger {
    Save,
    Manual,
}

pub enum LspFormatTarget {
    Buffers,
    Ranges(BTreeMap<BufferId, Vec<Range<Anchor>>>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OpenLspBufferHandle(Entity<OpenLspBuffer>);

struct OpenLspBuffer(Entity<Buffer>);

#[derive(Clone)]
struct UnifiedLanguageServer {
    id: LanguageServerId,
    project_roots: FxHashSet<Arc<RelPath>>,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct LanguageServerSeed {
    worktree_id: WorktreeId,
    name: LanguageServerName,
}

#[derive(Debug)]
pub struct DocumentDiagnosticsUpdate<'a, D> {
    pub diagnostics: D,
    pub result_id: Option<SharedString>,
    pub registration_id: Option<SharedString>,
    pub server_id: LanguageServerId,
    pub disk_based_sources: Cow<'a, [String]>,
}

pub struct DocumentDiagnostics {
    diagnostics: Vec<DiagnosticEntry<Unclipped<PointUtf16>>>,
    document_abs_path: PathBuf,
    version: Option<i32>,
}

#[derive(Clone, Debug)]
struct DocumentSelectorContext {
    language_id: String,
    scheme: &'static str,
}

pub struct LocalLspStore {
    weak: WeakEntity<LspStore>,
    pub worktree_store: Entity<WorktreeStore>,
    environment: Entity<ProjectEnvironment>,
    fs: Arc<dyn Fs>,
    languages: Arc<LanguageRegistry>,
    language_server_ids: FxHashMap<LanguageServerSeed, UnifiedLanguageServer>,
    pub language_servers: FxHashMap<LanguageServerId, LanguageServerState>,
    buffers_being_formatted: FxHashSet<BufferId>,
    last_workspace_edits_by_language_server: FxHashMap<LanguageServerId, ProjectTransaction>,
    language_server_watched_paths: FxHashMap<LanguageServerId, LanguageServerWatchedPaths>,
    watched_manifest_filenames: FxHashSet<ManifestName>,
    language_server_paths_watched_for_rename: FxHashMap<LanguageServerId, RenamePathsWatchedForServer>,
    language_server_dynamic_registrations: FxHashMap<LanguageServerId, DynamicRegistrations>,
    initial_server_capabilities: FxHashMap<LanguageServerId, lsp::ServerCapabilities>,
    next_diagnostic_group_id: usize,
    #[allow(clippy::type_complexity)]
    diagnostics: FxHashMap<
        WorktreeId,
        FxHashMap<Arc<RelPath>, Vec<(LanguageServerId, Vec<DiagnosticEntry<Unclipped<PointUtf16>>>)>>,
    >,
    buffer_snapshots: FxHashMap<BufferId, FxHashMap<LanguageServerId, Vec<LspBufferSnapshot>>>, // buffer_id -> server_id -> vec of snapshots
    _subscription: gpui::Subscription,
    _binary_status_task: Task<()>,
    lsp_tree: LanguageServerTree,
    registered_buffers: FxHashMap<BufferId, usize>,
    buffers_opened_in_servers: FxHashMap<BufferId, FxHashSet<LanguageServerId>>,
    #[allow(clippy::type_complexity)]
    buffer_pull_diagnostics_result_ids:
        FxHashMap<LanguageServerId, FxHashMap<Option<SharedString>, FxHashMap<PathBuf, Option<SharedString>>>>,
    #[allow(clippy::type_complexity)]
    workspace_pull_diagnostics_result_ids:
        FxHashMap<LanguageServerId, FxHashMap<Option<SharedString>, FxHashMap<PathBuf, Option<SharedString>>>>,
    auto_start_language_servers: bool,
    language_server_start_overrides: FxHashMap<LanguageServerName, bool>,
    language_server_restart_tasks: Vec<Task<()>>,

    buffers_to_refresh_hash_set: FxHashSet<BufferId>,
    buffers_to_refresh_queue: VecDeque<BufferId>,
    _background_diagnostics_worker: Shared<Task<()>>,
}

fn workspace_folder_uri(worktree: &Worktree, path: &RelPath) -> Option<Uri> {
    if !worktree.entry_for_path(path)?.is_dir() {
        return None;
    }

    let absolute_path = worktree.absolutize(path);
    match Uri::from_file_path(&absolute_path) {
        Ok(uri) => Some(uri),
        Err(()) => {
            log::error!("{absolute_path:?} is not a valid URI");
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LanguageServerStartMode {
    Automatic,
    Explicit,
}

impl LocalLspStore {
    fn can_start_language_server(&self, name: &LanguageServerName) -> bool {
        self.language_server_start_overrides.get(name).copied().unwrap_or(self.auto_start_language_servers)
    }

    fn get_or_insert_language_server(
        &mut self,
        worktree_handle: &Entity<Worktree>,
        delegate: Arc<LocalLspAdapterDelegate>,
        disposition: &Arc<LaunchDisposition>,
        language_name: &LanguageName,
        start_mode: LanguageServerStartMode,
        cx: &App,
    ) -> Option<LanguageServerId> {
        let key =
            LanguageServerSeed { worktree_id: worktree_handle.read(cx).id(), name: disposition.server_name.clone() };
        if start_mode == LanguageServerStartMode::Explicit {
            self.language_server_start_overrides.insert(key.name.clone(), true);
        }
        if let Some(state) = self.language_server_ids.get_mut(&key) {
            state.project_roots.insert(disposition.path.path.clone());
            Some(state.id)
        } else {
            if start_mode == LanguageServerStartMode::Automatic && !self.can_start_language_server(&key.name) {
                return None;
            }
            let adapter = self
                .languages
                .lsp_adapters(language_name)
                .into_iter()
                .find(|adapter| adapter.name() == disposition.server_name)
                .expect("To find LSP adapter");
            let new_language_server_id =
                self.start_language_server(worktree_handle, delegate, adapter, key.clone(), language_name.clone(), cx);
            if let Some(state) = self.language_server_ids.get_mut(&key) {
                state.project_roots.insert(disposition.path.path.clone());
            }
            Some(new_language_server_id)
        }
    }

    fn update_binary_status(&self, server_name: LanguageServerName, status: BinaryStatus) {
        self.languages.update_lsp_binary_status_for_entity(self.weak.entity_id(), server_name, status);
    }

    fn start_language_server(
        &mut self,
        worktree_handle: &Entity<Worktree>,
        delegate: Arc<LocalLspAdapterDelegate>,
        adapter: Arc<CachedLspAdapter>,
        key: LanguageServerSeed,
        language_name: LanguageName,
        cx: &App,
    ) -> LanguageServerId {
        let worktree = worktree_handle.read(cx);

        let worktree_abs_path = worktree.abs_path();

        let stderr_capture = Arc::new(Mutex::new(Some(String::new())));

        let server_id = self.languages.next_language_server_id();
        log::trace!(
            "attempting to start language server {:?}, path: {worktree_abs_path:?}, id: {server_id}",
            adapter.name.0
        );

        let binary = self.get_language_server_binary(adapter.clone(), delegate.clone(), cx);
        let pending_workspace_folders = Arc::<Mutex<BTreeSet<Uri>>>::default();

        let pending_server = cx.spawn({
            let adapter = adapter.clone();
            let server_name = adapter.name.clone();
            let stderr_capture = stderr_capture.clone();
            let pending_workspace_folders = pending_workspace_folders.clone();
            async move |cx| {
                let binary = binary.await?;

                let code_action_kinds = adapter.code_action_kinds();
                lsp::LanguageServer::new(
                    stderr_capture,
                    server_id,
                    server_name,
                    binary,
                    &worktree_abs_path,
                    code_action_kinds,
                    Some(pending_workspace_folders),
                    cx,
                )
            }
        });

        let startup = {
            let server_name = adapter.name.0.clone();
            let delegate = delegate as Arc<dyn LspAdapterDelegate>;
            let key = key.clone();
            let adapter = adapter.clone();
            let lsp_store = self.weak.clone();
            let pending_workspace_folders = pending_workspace_folders.clone();
            cx.spawn(async move |cx| {
                let result = async {
                    let language_server = pending_server.await?;

                    let workspace_config =
                        Self::workspace_configuration_for_adapter(adapter.adapter.clone(), &delegate, None, cx).await?;

                    let initialization_options =
                        Self::initialization_options_for_adapter(adapter.adapter.clone(), &delegate, cx).await?;

                    let initialization_params = cx.update(|cx| {
                        let mut params = language_server.default_initialize_params();
                        params.initialization_options = initialization_options;
                        adapter.adapter.prepare_initialize_params(params, cx)
                    })?;

                    Self::setup_lsp_messages(lsp_store.clone(), &language_server, delegate.clone(), adapter.clone());

                    let did_change_configuration_params =
                        lsp::DidChangeConfigurationParams { settings: workspace_config };
                    let language_server = cx
                        .update(|cx| {
                            let request_timeout = LSP_REQUEST_TIMEOUT;

                            language_server.initialize(
                                initialization_params,
                                Arc::new(did_change_configuration_params.clone()),
                                request_timeout,
                                cx,
                            )
                        })
                        .await
                        .inspect_err(|_| {
                            if let Some(lsp_store) = lsp_store.upgrade() {
                                lsp_store.update(cx, |lsp_store, cx| {
                                    lsp_store.cleanup_lsp_data(server_id);
                                    cx.emit(LspStoreEvent::LanguageServerRemoved(server_id))
                                });
                            }
                        })?;

                    language_server.notify::<DidChangeConfiguration>(did_change_configuration_params)?;

                    anyhow::Ok(language_server)
                }
                .await;

                match result {
                    Ok(server) => {
                        lsp_store
                            .update(cx, |lsp_store, cx| {
                                lsp_store.insert_newly_running_language_server(
                                    adapter,
                                    server.clone(),
                                    server_id,
                                    key,
                                    language_name,
                                    pending_workspace_folders,
                                    cx,
                                );
                            })
                            .ok();
                        stderr_capture.lock().take();
                        Some(server)
                    }

                    Err(err) if err.is::<ServerNotInstalled>() => {
                        delegate.update_status(adapter.name(), BinaryStatus::NotInstalled { message: err.to_string() });
                        log::info!("{err}");
                        None
                    }

                    Err(err) => {
                        let log = stderr_capture.lock().take().unwrap_or_default();
                        delegate.update_status(
                            adapter.name(),
                            BinaryStatus::Failed {
                                error: if log.is_empty() {
                                    format!("{err:#}")
                                } else {
                                    format!("{err:#}\n-- stderr --\n{log}")
                                },
                            },
                        );
                        log::error!("Failed to start language server {server_name:?}: {err:?}");
                        if !log.is_empty() {
                            log::error!("server stderr: {log}");
                        }
                        None
                    }
                }
            })
        };
        let state = LanguageServerState::Starting { startup, pending_workspace_folders };

        self.update_binary_status(adapter.name(), BinaryStatus::Starting);

        self.language_servers.insert(server_id, state);
        self.language_server_ids
            .entry(key)
            .or_insert(UnifiedLanguageServer { id: server_id, project_roots: FxHashSet::default() });
        server_id
    }

    fn get_language_server_binary(
        &self,
        adapter: Arc<CachedLspAdapter>,
        delegate: Arc<dyn LspAdapterDelegate>,
        cx: &App,
    ) -> Task<Result<LanguageServerBinary>> {
        cx.spawn(async move |cx| {
            let mut binary = adapter.find_binary(&delegate, cx).await?;
            log::info!(
                "found user-installed language server for {}. path: {:?}, arguments: {:?}",
                adapter.name(),
                binary.path,
                binary.arguments
            );

            let mut shell_env = delegate.shell_env().await;
            shell_env.extend(binary.env.take().unwrap_or_default());
            binary.env = Some(shell_env);
            Ok(binary)
        })
    }

    fn setup_lsp_messages(
        lsp_store: WeakEntity<LspStore>,
        language_server: &LanguageServer,
        delegate: Arc<dyn LspAdapterDelegate>,
        adapter: Arc<CachedLspAdapter>,
    ) {
        let name = language_server.name();
        let server_id = language_server.server_id();
        language_server
            .on_notification::<PublishDiagnostics, _>({
                let adapter = adapter.clone();
                let this = lsp_store.clone();
                move |mut params, cx| {
                    let adapter = adapter.clone();
                    if let Some(this) = this.upgrade() {
                        this.update(cx, |this, cx| {
                            adapter.process_diagnostics(&mut params, server_id);

                            this.merge_lsp_diagnostics(
                                DiagnosticSourceKind::Pushed,
                                vec![DocumentDiagnosticsUpdate {
                                    server_id,
                                    diagnostics: params,
                                    result_id: None,
                                    disk_based_sources: Cow::Borrowed(&adapter.disk_based_diagnostic_sources),
                                    registration_id: None,
                                }],
                                |_, diagnostic, _cx| diagnostic.source_kind == DiagnosticSourceKind::Pulled,
                                cx,
                            )
                            .log_err();
                        });
                    }
                }
            })
            .detach();
        language_server
            .on_request::<WorkspaceConfiguration, _, _>({
                let adapter = adapter.adapter.clone();
                let delegate = delegate.clone();
                move |params, cx| {
                    let adapter = adapter.clone();
                    let delegate = delegate.clone();
                    let mut cx = cx.clone();
                    async move {
                        let mut scope_uri_to_workspace_config = BTreeMap::new();
                        for item in &params.items {
                            let scope_uri = item.scope_uri.clone();
                            let std_collections_btree_map::Entry::Vacant(new_scope_uri) =
                                scope_uri_to_workspace_config.entry(scope_uri.clone())
                            else {
                                // We've already queried workspace configuration of this URI.
                                continue;
                            };
                            let workspace_config = Self::workspace_configuration_for_adapter(
                                adapter.clone(),
                                &delegate,
                                scope_uri,
                                &mut cx,
                            )
                            .await?;
                            new_scope_uri.insert(workspace_config);
                        }

                        Ok(params
                            .items
                            .into_iter()
                            .filter_map(|item| {
                                let workspace_config = scope_uri_to_workspace_config.get(&item.scope_uri)?;
                                if let Some(section) = &item.section {
                                    Some(workspace_config.get(section).cloned().unwrap_or(serde_json::Value::Null))
                                } else {
                                    Some(workspace_config.clone())
                                }
                            })
                            .collect())
                    }
                }
            })
            .detach();

        language_server
            .on_request::<WorkspaceFoldersRequest, _, _>({
                let this = lsp_store.clone();
                move |_, cx| {
                    let this = this.clone();
                    let cx = cx.clone();
                    async move {
                        let Some(server) = this.read_with(&cx, |this, _| this.language_server_for_id(server_id))?
                        else {
                            return Ok(None);
                        };
                        let root = server.workspace_folders();
                        Ok(Some(root.into_iter().map(lsp::workspace_folder_for_uri).collect()))
                    }
                }
            })
            .detach();
        // Even though we don't have handling for these requests, respond to them to
        // avoid stalling any language server like `gopls` which waits for a response
        // to these requests when initializing.
        language_server
            .on_request::<WorkDoneProgressCreate, _, _>({
                let this = lsp_store.clone();
                move |params, cx| {
                    let this = this.clone();
                    let mut cx = cx.clone();
                    async move {
                        this.update(&mut cx, |this, _| {
                            if let Some(status) = this.language_server_statuses.get_mut(&server_id) {
                                status.progress_tokens.insert(ProgressToken::from_lsp(params.token));
                            }
                        })?;

                        Ok(())
                    }
                }
            })
            .detach();

        language_server
            .on_request::<RegisterCapability, _, _>({
                let lsp_store = lsp_store.clone();
                move |params, cx| {
                    let lsp_store = lsp_store.clone();
                    let mut cx = cx.clone();
                    async move {
                        lsp_store
                            .update(&mut cx, |lsp_store, cx| {
                                match lsp_store.register_server_capabilities(server_id, params, cx) {
                                    Ok(()) => {}
                                    Err(e) => {
                                        log::error!("Failed to register server capabilities: {e:#}");
                                    }
                                };
                            })
                            .ok();
                        Ok(())
                    }
                }
            })
            .detach();

        language_server
            .on_request::<UnregisterCapability, _, _>({
                let lsp_store = lsp_store.clone();
                move |params, cx| {
                    let lsp_store = lsp_store.clone();
                    let mut cx = cx.clone();
                    async move {
                        lsp_store
                            .update(&mut cx, |lsp_store, cx| {
                                match lsp_store.unregister_server_capabilities(server_id, params, cx) {
                                    Ok(()) => {}
                                    Err(e) => {
                                        log::error!("Failed to unregister server capabilities: {e:#}");
                                    }
                                }
                            })
                            .ok();
                        Ok(())
                    }
                }
            })
            .detach();

        language_server
            .on_request::<ApplyWorkspaceEdit, _, _>({
                let this = lsp_store.clone();
                move |params, cx| {
                    let mut cx = cx.clone();
                    let this = this.clone();
                    async move { LocalLspStore::on_lsp_workspace_edit(this.clone(), params, server_id, &mut cx).await }
                }
            })
            .detach();

        language_server
            .on_request::<InlayHintRefreshRequest, _, _>({
                let lsp_store = lsp_store.clone();
                move |(), cx| {
                    let lsp_store = lsp_store.clone();
                    let mut cx = cx.clone();
                    async move {
                        lsp_store.update(&mut cx, |lsp_store, cx| {
                            lsp_store.refresh_inlay_hints(server_id, cx);
                            lsp_store.refresh_missing_document_symbols(server_id, cx);
                        })?;
                        Ok(())
                    }
                }
            })
            .detach();

        language_server
            .on_request::<CodeLensRefresh, _, _>({
                let lsp_store = lsp_store.clone();
                move |(), cx| {
                    let result = lsp_store.update(cx, |lsp_store, cx| {
                        lsp_store.refresh_code_lens(Some(server_id), cx);
                    });
                    async move { result }
                }
            })
            .detach();

        language_server
            .on_request::<SemanticTokensRefresh, _, _>({
                let lsp_store = lsp_store.clone();
                move |(), cx| {
                    let lsp_store = lsp_store.clone();
                    let mut cx = cx.clone();
                    async move {
                        lsp_store.update(&mut cx, |lsp_store, cx| {
                            lsp_store.refresh_semantic_tokens(server_id, cx);
                            lsp_store.refresh_missing_document_symbols(server_id, cx);
                        })?;
                        Ok(())
                    }
                }
            })
            .detach();

        language_server
            .on_request::<WorkspaceDiagnosticRefresh, _, _>({
                let this = lsp_store.clone();
                move |(), cx| {
                    let lsp_store = this.clone();
                    let mut cx = cx.clone();
                    async move {
                        lsp_store.update(&mut cx, |lsp_store, cx| {
                            lsp_store.pull_workspace_diagnostics(server_id);
                            // Respond before pulling: awaiting a round-trip to the same server
                            // here can deadlock servers that bound their request concurrency
                            // and await this response.
                            drop(lsp_store.pull_document_diagnostics_for_server(server_id, None, cx));
                            anyhow::Ok(())
                        })??;
                        Ok(())
                    }
                }
            })
            .detach();

        language_server
            .on_request::<ShowMessageRequest, _, _>({
                let lsp_store = lsp_store.clone();
                let name = name.to_string();
                let adapter = adapter.clone();
                move |params, cx| {
                    let lsp_store = lsp_store.clone();
                    let name = name.to_string();
                    let adapter = adapter.clone();
                    let mut cx = cx.clone();
                    async move {
                        let actions = params.actions.unwrap_or_default();
                        let message = params.message.clone();
                        let (tx, rx) = async_channel::bounded::<MessageActionItem>(1);
                        let level = match params.typ {
                            lsp::MessageType::ERROR => PromptLevel::Critical,
                            lsp::MessageType::WARNING => PromptLevel::Warning,
                            _ => PromptLevel::Info,
                        };
                        let request =
                            LanguageServerPromptRequest::new(level, params.message, actions, name.clone(), tx);

                        lsp_store.update(&mut cx, |_, cx| {
                            cx.emit(LspStoreEvent::LanguageServerPrompt(request));
                        })?;
                        let response = rx.recv().await.ok();
                        if let Some(ref selected_action) = response {
                            let context =
                                language::PromptResponseContext { message, selected_action: selected_action.clone() };
                            adapter.process_prompt_response(&context, &mut cx)
                        }

                        Ok(response)
                    }
                }
            })
            .detach();

        language_server
            .on_request::<ShowDocument, _, _>({
                let lsp_store = lsp_store.clone();
                move |params, cx| {
                    let lsp_store = lsp_store.clone();
                    let mut cx = cx.clone();
                    async move {
                        let (tx, rx) = async_channel::bounded(1);
                        let request = LanguageServerShowDocumentRequest {
                            uri: params.uri,
                            external: params.external.unwrap_or(false),
                            take_focus: params.take_focus.unwrap_or(false),
                            selection: params.selection,
                            response_channel: tx,
                        };
                        lsp_store.update(&mut cx, |_, cx| {
                            cx.emit(LspStoreEvent::LanguageServerShowDocument(request));
                        })?;
                        let success = rx.recv().await.unwrap_or(false);
                        Ok(lsp::ShowDocumentResult { success })
                    }
                }
            })
            .detach();

        language_server
            .on_notification::<ShowMessage, _>({
                let this = lsp_store.clone();
                let name = name.to_string();
                move |params, cx| {
                    let this = this.clone();
                    let name = name.to_string();
                    let mut cx = cx.clone();

                    let (tx, _) = async_channel::bounded(1);
                    let level = match params.typ {
                        lsp::MessageType::ERROR => PromptLevel::Critical,
                        lsp::MessageType::WARNING => PromptLevel::Warning,
                        _ => PromptLevel::Info,
                    };
                    let request = LanguageServerPromptRequest::new(level, params.message, vec![], name, tx);

                    let _ = this.update(&mut cx, |_, cx| {
                        cx.emit(LspStoreEvent::LanguageServerPrompt(request));
                    });
                }
            })
            .detach();

        let disk_based_diagnostics_progress_token = adapter.disk_based_diagnostics_progress_token.clone();

        language_server
            .on_notification::<Progress, _>({
                let this = lsp_store.clone();
                move |params, cx| {
                    if let Some(this) = this.upgrade() {
                        this.update(cx, |this, cx| {
                            this.on_lsp_progress(params, server_id, disk_based_diagnostics_progress_token.clone(), cx);
                        });
                    }
                }
            })
            .detach();

        language_server
            .on_notification::<LogMessage, _>({
                let this = lsp_store.clone();
                move |params, cx| {
                    if let Some(this) = this.upgrade() {
                        this.update(cx, |_, cx| {
                            cx.emit(LspStoreEvent::LanguageServerLog(
                                server_id,
                                LanguageServerLogType::Log(params.typ),
                                params.message,
                            ));
                        });
                    }
                }
            })
            .detach();

        language_server
            .on_notification::<LogTrace, _>({
                let this = lsp_store.clone();
                move |params, cx| {
                    let mut cx = cx.clone();
                    if let Some(this) = this.upgrade() {
                        this.update(&mut cx, |_, cx| {
                            cx.emit(LspStoreEvent::LanguageServerLog(
                                server_id,
                                LanguageServerLogType::Trace { verbose_info: params.verbose },
                                params.message,
                            ));
                        });
                    }
                }
            })
            .detach();

        rust_analyzer_ext::register_notifications(lsp_store, language_server);
    }

    fn shutdown_language_servers_on_quit(&mut self) -> impl Future<Output = ()> + use<> {
        let shutdown_futures = self
            .language_servers
            .drain()
            .map(|(_, server_state)| Self::shutdown_server(server_state))
            .collect::<Vec<_>>();

        async move {
            join_all(shutdown_futures).await;
        }
    }

    async fn shutdown_server(server_state: LanguageServerState) -> anyhow::Result<()> {
        match server_state {
            LanguageServerState::Running { server, .. } => {
                if let Some(shutdown) = server.shutdown() {
                    shutdown.await;
                }
            }
            LanguageServerState::Starting { startup, .. } => {
                if let Some(server) = startup.await
                    && let Some(shutdown) = server.shutdown()
                {
                    shutdown.await;
                }
            }
        }
        Ok(())
    }

    fn language_servers_for_worktree(&self, worktree_id: WorktreeId) -> impl Iterator<Item = &Arc<LanguageServer>> {
        self.language_server_ids.iter().filter_map(move |(seed, state)| {
            if seed.worktree_id != worktree_id {
                return None;
            }

            if let Some(LanguageServerState::Running { server, .. }) = self.language_servers.get(&state.id) {
                Some(server)
            } else {
                None
            }
        })
    }

    fn language_server_ids_for_project_path(
        &self,
        project_path: ProjectPath,
        language: &Language,
        cx: &mut App,
    ) -> Vec<LanguageServerId> {
        let Some(worktree) = self.worktree_store.read(cx).worktree_for_id(project_path.worktree_id, cx) else {
            return Vec::new();
        };
        let delegate: Arc<dyn ManifestDelegate> = Arc::new(ManifestQueryDelegate::new(worktree.read(cx).snapshot()));

        self.lsp_tree.get(project_path, language.name(), language.manifest(), &delegate, cx).collect::<Vec<_>>()
    }

    fn language_server_ids_for_buffer(&self, buffer: &Buffer, cx: &mut App) -> Vec<LanguageServerId> {
        if let Some((file, language)) = File::from_dyn(buffer.file()).zip(buffer.language()) {
            let worktree_id = file.worktree_id(cx);

            let path: Arc<RelPath> = file.path().parent().map(Arc::from).unwrap_or_else(|| file.path().clone());
            let worktree_path = ProjectPath { worktree_id, path };
            self.language_server_ids_for_project_path(worktree_path, language, cx)
        } else {
            Vec::new()
        }
    }

    fn server_pulls_workspace_diagnostics(&self, server_id: LanguageServerId) -> bool {
        match self.language_servers.get(&server_id) {
            Some(LanguageServerState::Running { workspace_diagnostics_refresh_tasks, .. }) => {
                !workspace_diagnostics_refresh_tasks.is_empty()
            }
            _ => false,
        }
    }

    fn language_servers_for_buffer<'a>(
        &'a self,
        buffer: &'a Buffer,
        cx: &'a mut App,
    ) -> impl Iterator<Item = (&'a Arc<CachedLspAdapter>, &'a Arc<LanguageServer>)> {
        self.language_server_ids_for_buffer(buffer, cx).into_iter().filter_map(|server_id| {
            match self.language_servers.get(&server_id)? {
                LanguageServerState::Running { adapter, server, .. } => Some((adapter, server)),
                _ => None,
            }
        })
    }

    async fn execute_code_action_kind_locally(
        lsp_store: WeakEntity<LspStore>,
        mut buffers: Vec<Entity<Buffer>>,
        kind: CodeActionKind,
        push_to_history: bool,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<ProjectTransaction> {
        // Do not allow multiple concurrent code actions requests for the
        // same buffer.
        lsp_store.update(cx, |this, cx| {
            let this = &mut this.local;
            buffers.retain(|buffer| this.buffers_being_formatted.insert(buffer.read(cx).buffer_id()));
        })?;
        let _cleanup = defer({
            let this = lsp_store.clone();
            let mut cx = cx.clone();
            let buffers = &buffers;
            move || {
                this.update(&mut cx, |this, cx| {
                    let this = &mut this.local;
                    for buffer in buffers {
                        this.buffers_being_formatted.remove(&buffer.read(cx).buffer_id());
                    }
                })
                .ok();
            }
        });
        let mut project_transaction = ProjectTransaction::default();

        for buffer in &buffers {
            let adapters_and_servers = lsp_store.update(cx, |lsp_store, cx| {
                buffer.update(cx, |buffer, cx| {
                    lsp_store
                        .local
                        .language_servers_for_buffer(buffer, cx)
                        .map(|(adapter, lsp)| (adapter.clone(), lsp.clone()))
                        .collect::<Vec<_>>()
                })
            })?;
            for (_, language_server) in &adapters_and_servers {
                let actions = Self::get_server_code_actions_from_action_kinds(
                    &lsp_store,
                    language_server.server_id(),
                    vec![kind.clone()],
                    buffer,
                    cx,
                )
                .await?;
                Self::execute_code_actions_on_server(
                    &lsp_store,
                    language_server,
                    buffer,
                    actions,
                    push_to_history,
                    &mut project_transaction,
                    cx,
                )
                .await?;
            }
        }
        Ok(project_transaction)
    }

    async fn format_locally(
        lsp_store: WeakEntity<LspStore>,
        mut buffers: Vec<FormattableBuffer>,
        push_to_history: bool,
        trigger: FormatTrigger,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<ProjectTransaction> {
        // Do not allow multiple concurrent formatting requests for the
        // same buffer.
        lsp_store.update(cx, |this, cx| {
            let this = &mut this.local;
            buffers.retain(|buffer| this.buffers_being_formatted.insert(buffer.handle.read(cx).buffer_id()));
        })?;

        let _cleanup = defer({
            let this = lsp_store.clone();
            let mut cx = cx.clone();
            let buffers = &buffers;
            move || {
                this.update(&mut cx, |this, cx| {
                    let this = &mut this.local;
                    for buffer in buffers {
                        this.buffers_being_formatted.remove(&buffer.handle.read(cx).buffer_id());
                    }
                })
                .ok();
            }
        });

        let mut project_transaction = ProjectTransaction::default();
        let mut format_error = None;

        for buffer in &buffers {
            // Create an empty transaction to hold all of the formatting edits.
            let formatting_transaction_id = buffer.handle.update(cx, |buffer, cx| {
                // ensure no transactions created while formatting are
                // grouped with the previous transaction in the history
                // based on the transaction group interval
                buffer.finalize_last_transaction();
                buffer.start_transaction().context("transaction already open")?;
                buffer.end_transaction(cx);
                let transaction_id = buffer.push_empty_transaction(cx.background_executor().now());
                buffer.finalize_last_transaction();
                anyhow::Ok(transaction_id)
            })?;

            let result =
                Self::format_buffer_locally(lsp_store.clone(), buffer, formatting_transaction_id, trigger, cx).await;

            buffer.handle.update(cx, |buffer, cx| {
                let Some(formatting_transaction) = buffer.get_transaction(formatting_transaction_id).cloned() else {
                    log::warn!("no formatting transaction");
                    return;
                };
                if formatting_transaction.edit_ids.is_empty() {
                    buffer.forget_transaction(formatting_transaction_id);
                    return;
                }
                if !push_to_history {
                    buffer.forget_transaction(formatting_transaction.id);
                }
                project_transaction.0.insert(cx.entity(), formatting_transaction);
            });

            // Keep formatting the remaining buffers on failure, surfacing the first error.
            if let Err(error) = result {
                format_error.get_or_insert(error);
            }
        }

        match format_error {
            Some(error) => Err(error),
            None => Ok(project_transaction),
        }
    }

    async fn format_buffer_locally(
        lsp_store: WeakEntity<LspStore>,
        buffer: &FormattableBuffer,
        formatting_transaction_id: clock::Lamport,
        trigger: FormatTrigger,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        let (adapters_and_servers, settings, request_timeout) = lsp_store.update(cx, |lsp_store, cx| {
            buffer.handle.update(cx, |buffer, cx| {
                let adapters_and_servers =
                    if LocalLspStore::language_server_line_length_limit_exceeded(buffer).is_some() {
                        Vec::new()
                    } else {
                        lsp_store
                            .local
                            .language_servers_for_buffer(buffer, cx)
                            .map(|(adapter, lsp)| (adapter.clone(), lsp.clone()))
                            .collect::<Vec<_>>()
                    };
                let settings = LanguageSettings::for_buffer(buffer, cx);
                let request_timeout = LSP_REQUEST_TIMEOUT;
                (adapters_and_servers, settings, request_timeout)
            })
        })?;
        let had_existing_line_endings = buffer.handle.read_with(cx, |buffer, _| buffer.max_point().row > 0);

        // When formatting a selection, only the rows it spans may be touched.
        let selection_row_ranges = buffer.ranges.as_ref().map(|ranges| {
            buffer.handle.read_with(cx, |buffer, _cx| {
                let snapshot = buffer.snapshot();
                ranges
                    .iter()
                    .map(|range| {
                        let start = range.start.to_point(&snapshot);
                        let end = range.end.to_point(&snapshot);
                        // A selection ending at column 0 of a row only includes that row's
                        // preceding line break, not its content, so it shouldn't be trimmed.
                        let end_row = if end.column == 0 && end.row > start.row { end.row } else { end.row + 1 };
                        start.row..end_row
                    })
                    .collect::<Vec<_>>()
            })
        });

        // handle whitespace formatting
        if settings.remove_trailing_whitespace_on_save {
            let diff = buffer
                .handle
                .read_with(cx, |buffer, cx| buffer.remove_trailing_whitespace(selection_row_ranges.as_deref(), cx))
                .await;
            extend_formatting_transaction(buffer, formatting_transaction_id, cx, |buffer, cx| {
                buffer.apply_diff(diff, cx);
            })?;
        }

        if settings.ensure_final_newline_on_save {
            let diff =
                buffer.handle.read_with(cx, |buffer, _cx| buffer.ensure_final_newline(selection_row_ranges.as_deref()));
            extend_formatting_transaction(buffer, formatting_transaction_id, cx, |buffer, cx| {
                buffer.apply_diff(diff, cx);
            })?;
        }

        let line_ending_policy = match LINE_ENDING {
            LineEndingSetting::Detect => None,
            LineEndingSetting::PreferLf => Some((LineEnding::Unix, true)),
            LineEndingSetting::PreferCrlf => Some((LineEnding::Windows, true)),
            LineEndingSetting::EnforceLf => Some((LineEnding::Unix, false)),
            LineEndingSetting::EnforceCrlf => Some((LineEnding::Windows, false)),
        };
        if let Some((desired_line_ending, preserve_existing)) = line_ending_policy {
            buffer.handle.update(cx, |buffer, cx| {
                if buffer.line_ending() == desired_line_ending {
                    return;
                }
                if preserve_existing && had_existing_line_endings {
                    return;
                }
                buffer.set_line_ending(desired_line_ending, cx);
            });
        }

        // Formatter for `code_actions_on_format` that runs before
        // the rest of the formatters
        let mut code_actions_on_format_formatters = None;
        let should_run_code_actions_on_format =
            !matches!((trigger, &settings.format_on_save), (FormatTrigger::Save, &FormatOnSave::Off));
        if should_run_code_actions_on_format {
            let have_code_actions_to_run_on_format = settings.code_actions_on_format.values().any(|enabled| *enabled);
            if have_code_actions_to_run_on_format {
                code_actions_on_format_formatters = Some(
                    settings
                        .code_actions_on_format
                        .iter()
                        .filter_map(|(action, enabled)| enabled.then_some(action))
                        .cloned()
                        .map(Formatter::CodeAction)
                        .collect::<Vec<_>>(),
                );
            }
        }

        let formatters = match (trigger, &settings.format_on_save) {
            (FormatTrigger::Save, FormatOnSave::Off) => &[],
            (FormatTrigger::Manual, _)
            | (
                FormatTrigger::Save,
                FormatOnSave::On | FormatOnSave::Modifications | FormatOnSave::ModificationsIfAvailable,
            ) => settings.formatter.as_ref(),
        };

        let formatters = code_actions_on_format_formatters.iter().flatten().chain(formatters);

        // Only explicitly configured formatters surface their failures;
        // auto-resolved ones stay silent so a missing optional tool
        // (e.g. biome) does not warn on every save.
        let mut format_error = None;
        let auto_uses_biome =
            buffer.handle.read_with(cx, |buffer, _| biome::supports(buffer.language().map(AsRef::as_ref)));
        for formatter in formatters {
            let is_auto = formatter == &Formatter::Auto;
            let result = if is_auto && auto_uses_biome {
                Self::apply_biome_formatter(buffer, formatting_transaction_id, cx).await
            } else {
                let formatter = if is_auto {
                    &Formatter::LanguageServer(settings::LanguageServerFormatterSpecifier::Current)
                } else {
                    formatter
                };
                Self::apply_formatter(
                    formatter,
                    &lsp_store,
                    buffer,
                    formatting_transaction_id,
                    &adapters_and_servers,
                    &settings,
                    request_timeout,
                    trigger,
                    cx,
                )
                .await
            };
            if let Err(err) = result {
                log::error!("Formatter failed, skipping: {err:#}");
                if !is_auto {
                    format_error.get_or_insert(err);
                }
            }
        }

        match format_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    async fn apply_biome_formatter(
        buffer: &FormattableBuffer,
        formatting_transaction_id: clock::Lamport,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<()> {
        // Biome formats whole files only. For selection formatting
        // (FormatSelections) we format the whole buffer and keep only the
        // edits that overlap the selected byte ranges.
        let byte_ranges = buffer.ranges.as_ref().map(|ranges| {
            buffer.handle.read_with(cx, |buffer, _| {
                let snapshot = buffer.snapshot();
                ranges
                    .iter()
                    .map(|range| range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot))
                    .collect::<Vec<_>>()
            })
        });

        let diff = Self::format_via_biome(buffer, cx).await?;
        let Some(mut diff) = diff else {
            return Ok(());
        };

        if let Some(byte_ranges) = byte_ranges {
            diff.edits.retain(|(edit_range, _)| {
                byte_ranges.iter().any(|selection_range| {
                    edit_range.start < selection_range.end && edit_range.end > selection_range.start
                })
            });
            if diff.edits.is_empty() {
                return Ok(());
            }
        }

        extend_formatting_transaction(buffer, formatting_transaction_id, cx, |buffer, cx| {
            buffer.apply_diff(diff, cx);
        })?;
        Ok(())
    }

    async fn apply_formatter(
        formatter: &Formatter,
        lsp_store: &WeakEntity<LspStore>,
        buffer: &FormattableBuffer,
        formatting_transaction_id: clock::Lamport,
        adapters_and_servers: &[(Arc<CachedLspAdapter>, Arc<LanguageServer>)],
        settings: &LanguageSettings,
        request_timeout: Duration,
        trigger: FormatTrigger,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<()> {
        match formatter {
            Formatter::None => {
                return Ok(());
            }
            Formatter::Auto => {
                log::error!("Auto resolved above");
                return Ok(());
            }
            Formatter::External { command, arguments } => {
                if buffer.ranges.is_some() {
                    return Ok(());
                }

                let diff = Self::format_via_external_command(buffer, command, arguments.as_deref(), cx)
                    .await
                    .with_context(|| format!("Failed to format buffer via external command: {}", command))?;
                let Some(diff) = diff else {
                    return Ok(());
                };

                extend_formatting_transaction(buffer, formatting_transaction_id, cx, |buffer, cx| {
                    buffer.apply_diff(diff, cx);
                })?;
            }
            Formatter::LanguageServer(specifier) => {
                let Some(buffer_path_abs) = buffer.abs_path.as_ref() else {
                    log::warn!(
                        "Cannot format buffer that is not backed by a file on disk using language servers. Skipping"
                    );
                    return Ok(());
                };

                let adapter_and_server = match specifier {
                    settings::LanguageServerFormatterSpecifier::Specific { name } => {
                        adapters_and_servers.iter().find(|(adapter, _)| adapter.name.0.as_ref() == name).cloned()
                    }
                    settings::LanguageServerFormatterSpecifier::Current => {
                        lsp_store.read_with(cx, |lsp_store, cx| {
                            let local = &lsp_store.local;
                            let buffer_snapshot = buffer.handle.read(cx);
                            let adapter_and_server = if buffer.ranges.is_some() {
                                let range_formatter = adapters_and_servers.iter().find(|(adapter, server)| {
                                    buffer_supports_lsp_range_formatting(local, buffer_snapshot, adapter, server)
                                });
                                if range_formatter.is_some() {
                                    range_formatter
                                } else if trigger == FormatTrigger::Save
                                    && settings.format_on_save == FormatOnSave::ModificationsIfAvailable
                                {
                                    adapters_and_servers.iter().find(|(adapter, server)| {
                                        buffer_supports_lsp_formatting(local, buffer_snapshot, adapter, server)
                                    })
                                } else {
                                    None
                                }
                            } else {
                                adapters_and_servers.iter().find(|(adapter, server)| {
                                    buffer_supports_lsp_formatting(local, buffer_snapshot, adapter, server)
                                        || buffer_supports_lsp_range_formatting(local, buffer_snapshot, adapter, server)
                                })
                            };
                            adapter_and_server.cloned()
                        })?
                    }
                };

                let Some((adapter, language_server)) = adapter_and_server else {
                    return Ok(());
                };

                let edits = if let Some(ranges) = buffer.ranges.as_ref() {
                    let range_edits = Self::format_ranges_via_lsp(
                        lsp_store,
                        &buffer.handle,
                        ranges,
                        buffer_path_abs,
                        &adapter,
                        &language_server,
                        settings,
                        cx,
                    )
                    .await
                    .context("Failed to format ranges via language server")?;

                    match range_edits {
                        Some(edits) => edits,
                        None => {
                            if trigger == FormatTrigger::Save
                                && settings.format_on_save == FormatOnSave::ModificationsIfAvailable
                            {
                                Self::format_via_lsp(
                                    lsp_store,
                                    &buffer.handle,
                                    buffer_path_abs,
                                    &adapter,
                                    &language_server,
                                    settings,
                                    cx,
                                )
                                .await
                                .context("failed to format via language server")?
                            } else {
                                Vec::new()
                            }
                        }
                    }
                } else {
                    Self::format_via_lsp(
                        lsp_store,
                        &buffer.handle,
                        buffer_path_abs,
                        &adapter,
                        &language_server,
                        settings,
                        cx,
                    )
                    .await
                    .context("failed to format via language server")?
                };

                if edits.is_empty() {
                    return Ok(());
                }
                extend_formatting_transaction(buffer, formatting_transaction_id, cx, |buffer, cx| {
                    buffer.edit(edits, None, cx);
                })?;
            }
            Formatter::CodeAction(code_action_name) => {
                let Some(buffer_path_abs) = buffer.abs_path.as_ref() else {
                    log::warn!(
                        "Cannot format buffer that is not backed by a file on disk using code actions. Skipping"
                    );
                    return Ok(());
                };

                let code_action_kind: CodeActionKind = code_action_name.clone().into();

                let mut actions_and_servers = Vec::new();

                for (index, (_, language_server)) in adapters_and_servers.iter().enumerate() {
                    let actions_result = Self::get_server_code_actions_from_action_kinds(
                        lsp_store,
                        language_server.server_id(),
                        vec![code_action_kind.clone()],
                        &buffer.handle,
                        cx,
                    )
                    .await
                    .with_context(|| {
                        format!(
                            "Failed to resolve code action {:?} with language server {}",
                            code_action_kind,
                            language_server.name()
                        )
                    });
                    let Ok(actions) = actions_result else {
                        // note: it may be better to set result to the error and break formatters here
                        // but for now we try to execute the actions that we can resolve and skip the rest
                        log::error!(
                            "Failed to resolve code action {:?} with language server {}",
                            code_action_kind,
                            language_server.name()
                        );
                        continue;
                    };
                    for action in actions {
                        actions_and_servers.push((action, index));
                    }
                }

                if actions_and_servers.is_empty() {
                    log::warn!("No code actions were resolved, continuing");
                    return Ok(());
                }

                'actions: for (mut action, server_index) in actions_and_servers {
                    let server = &adapters_and_servers[server_index].1;

                    let describe_code_action = |action: &CodeAction| {
                        format!(
                            "code action '{}' with title \"{}\" on server {}",
                            action.lsp_action.action_kind().unwrap_or("unknown".into()).as_str(),
                            action.lsp_action.title(),
                            server.name(),
                        )
                    };

                    let can_resolve_actions = lsp_store.update(cx, |lsp_store, cx| {
                        lsp_store.text_document_capability_matches_for_server(
                            &buffer.handle,
                            server.server_id(),
                            "textDocument/codeAction",
                            |capabilities| GetCodeActions::can_resolve_actions(capabilities.server_capabilities),
                            cx,
                        )
                    })?;
                    if let Err(err) =
                        Self::try_resolve_code_action(server, &mut action, can_resolve_actions, request_timeout).await
                    {
                        log::error!("Failed to resolve {}. Error: {}", describe_code_action(&action), err);
                        continue;
                    }

                    if let Some(edit) = action.lsp_action.edit().cloned() {
                        // NOTE: code below duplicated from `Self::deserialize_workspace_edit`
                        // but filters out and logs warnings for code actions that require unreasonably
                        // difficult handling on our part, such as:
                        // - applying edits that call commands
                        //   which can result in arbitrary workspace edits being sent from the server that
                        //   have no way of being tied back to the command that initiated them (i.e. we
                        //   can't know which edits are part of the format request, or if the server is done sending
                        //   actions in response to the command)
                        // - actions that create/delete/modify/rename files other than the one we are formatting
                        //   as we then would need to handle such changes correctly in the local history as well
                        //   as the remote history through the ProjectTransaction
                        // - actions with snippet edits, as these simply don't make sense in the context of a format request
                        // Supporting these actions is not impossible, but not supported as of yet.
                        if edit.changes.is_none() && edit.document_changes.is_none() {
                            continue;
                        }

                        let mut operations = Vec::new();
                        if let Some(document_changes) = edit.document_changes {
                            match document_changes {
                                lsp::DocumentChanges::Edits(edits) => {
                                    operations.extend(edits.into_iter().map(lsp::DocumentChangeOperation::Edit))
                                }
                                lsp::DocumentChanges::Operations(ops) => operations = ops,
                            }
                        } else if let Some(changes) = edit.changes {
                            operations.extend(changes.into_iter().map(|(uri, edits)| {
                                lsp::DocumentChangeOperation::Edit(lsp::TextDocumentEdit {
                                    text_document: lsp::OptionalVersionedTextDocumentIdentifier { uri, version: None },
                                    edits: edits.into_iter().map(Edit::Plain).collect(),
                                })
                            }));
                        }

                        let mut edits = Vec::with_capacity(operations.len());

                        if operations.is_empty() {
                            continue;
                        }
                        for operation in operations {
                            let op = match operation {
                                lsp::DocumentChangeOperation::Edit(op) => op,
                                lsp::DocumentChangeOperation::Op(_) => {
                                    log::warn!(
                                        "Code actions which create, delete, or rename files are not supported on format. Skipping {}",
                                        describe_code_action(&action),
                                    );
                                    continue 'actions;
                                }
                            };
                            let Ok(file_path) = op.text_document.uri.to_file_path() else {
                                log::warn!(
                                    "Failed to convert URI '{:?}' to file path. Skipping {}",
                                    op.text_document.uri,
                                    describe_code_action(&action),
                                );
                                continue 'actions;
                            };
                            if &file_path != buffer_path_abs {
                                log::warn!(
                                    "File path '{:?}' does not match buffer path '{:?}'. Skipping {}",
                                    file_path,
                                    buffer_path_abs,
                                    describe_code_action(&action),
                                );
                                continue 'actions;
                            }

                            let mut lsp_edits = Vec::new();
                            for edit in op.edits {
                                match edit {
                                    Edit::Plain(edit) => {
                                        if !lsp_edits.contains(&edit) {
                                            lsp_edits.push(edit);
                                        }
                                    }
                                    Edit::Annotated(edit) => {
                                        if !lsp_edits.contains(&edit.text_edit) {
                                            lsp_edits.push(edit.text_edit);
                                        }
                                    }
                                    Edit::Snippet(_) => {
                                        log::warn!(
                                            "Code actions which produce snippet edits are not supported during formatting. Skipping {}",
                                            describe_code_action(&action),
                                        );
                                        continue 'actions;
                                    }
                                }
                            }
                            let edits_result = lsp_store
                                .update(cx, |lsp_store, cx| {
                                    lsp_store.local.edits_from_lsp(
                                        &buffer.handle,
                                        lsp_edits,
                                        server.server_id(),
                                        op.text_document.version,
                                        cx,
                                    )
                                })?
                                .await;
                            let Ok(resolved_edits) = edits_result else {
                                log::warn!(
                                    "Failed to resolve edits from LSP for buffer {:?} while handling {}",
                                    buffer_path_abs.as_path(),
                                    describe_code_action(&action),
                                );
                                continue 'actions;
                            };
                            edits.extend(resolved_edits);
                        }

                        if edits.is_empty() {
                            log::warn!("No edits resolved from LSP");
                            continue;
                        }

                        extend_formatting_transaction(buffer, formatting_transaction_id, cx, |buffer, cx| {
                            buffer.edit(edits, None, cx);
                        })?;
                    }

                    let Some(command) = action.lsp_action.command() else {
                        continue;
                    };

                    log::warn!(
                        "Executing code action command '{}'. This may cause formatting to abort unnecessarily as well as splitting formatting into two entries in the undo history",
                        command.command,
                    );

                    let server_capabilities = server.capabilities();
                    let available_commands = server_capabilities
                        .execute_command_provider
                        .as_ref()
                        .map(|options| options.commands.as_slice())
                        .unwrap_or_default();
                    if !available_commands.contains(&command.command) {
                        log::warn!(
                            "Cannot execute a command {} not listed in the language server capabilities of server {}",
                            command.command,
                            server.name(),
                        );
                        continue;
                    }

                    extend_formatting_transaction(buffer, formatting_transaction_id, cx, |_, _| {})?;
                    log::info!("Executing command {}", command.command);

                    lsp_store.update(cx, |this, _| {
                        this.local.last_workspace_edits_by_language_server.remove(&server.server_id());
                    })?;

                    let execute_command_result = server
                        .request::<ExecuteCommand>(
                            lsp::ExecuteCommandParams {
                                command: command.command.clone(),
                                arguments: command.arguments.clone().unwrap_or_default(),
                                ..Default::default()
                            },
                            request_timeout,
                        )
                        .await
                        .into_response();

                    if execute_command_result.is_err() {
                        log::error!(
                            "Failed to execute command '{}' as part of {}",
                            command.command,
                            describe_code_action(&action),
                        );
                        continue 'actions;
                    }

                    let mut project_transaction_command = lsp_store.update(cx, |this, _| {
                        this.local
                            .last_workspace_edits_by_language_server
                            .remove(&server.server_id())
                            .unwrap_or_default()
                    })?;

                    if let Some(transaction) = project_transaction_command.0.remove(&buffer.handle) {
                        let transaction_id_project_transaction = transaction.id;
                        buffer.handle.update(cx, |buffer, _| {
                            // it may have been removed from history if push_to_history was
                            // false in deserialize_workspace_edit. If so push it so we
                            // can merge it with the format transaction
                            // and pop the combined transaction off the history stack
                            // later if push_to_history is false
                            if buffer.get_transaction(transaction.id).is_none() {
                                buffer.push_transaction(transaction, Instant::now());
                            }
                            buffer.merge_transactions(transaction_id_project_transaction, formatting_transaction_id);
                        });
                    }

                    if project_transaction_command.0.is_empty() {
                        continue;
                    }

                    let mut extra_buffers = String::new();
                    for buffer in project_transaction_command.0.keys() {
                        buffer.read_with(cx, |b, cx| {
                            let Some(path) = b.project_path(cx) else {
                                return;
                            };

                            if !extra_buffers.is_empty() {
                                extra_buffers.push_str(", ");
                            }
                            extra_buffers.push_str(path.path.as_unix_str());
                        });
                    }
                    log::warn!(
                        "Unexpected edits to buffers other than the buffer actively being formatted due to command {}. Impacted buffers: [{}].",
                        command.command,
                        extra_buffers,
                    );
                    // NOTE: if this case is hit, the proper thing to do is to for each buffer, merge the extra transaction
                    // into the existing transaction in project_transaction if there is one, and if there isn't one in project_transaction,
                    // add it so it's included, and merge it into the format transaction when its created later
                }
            }
        }

        Ok(())
    }

    pub async fn format_ranges_via_lsp(
        this: &WeakEntity<LspStore>,
        buffer_handle: &Entity<Buffer>,
        ranges: &[Range<Anchor>],
        abs_path: &Path,
        adapter: &Arc<CachedLspAdapter>,
        language_server: &Arc<LanguageServer>,
        settings: &LanguageSettings,
        cx: &mut AsyncApp,
    ) -> Result<Option<Vec<(Range<Anchor>, Arc<str>)>>> {
        let range_formatting_supported = this.read_with(cx, |this, cx| {
            let local = &this.local;
            buffer_supports_lsp_range_formatting(local, buffer_handle.read(cx), adapter, language_server)
        })?;
        if !range_formatting_supported {
            log::debug!(
                "Skipping range formatting: language server {} does not support range formatting",
                language_server.name()
            );
            return Ok(None);
        }

        let uri = file_path_to_lsp_url(abs_path)?;
        let text_document = lsp::TextDocumentIdentifier::new(uri);

        let request_timeout = LSP_REQUEST_TIMEOUT;
        let lsp_edits = {
            let mut lsp_ranges = Vec::new();
            this.update(cx, |_this, cx| {
                // TODO(#22930): In the case of formatting multibuffer selections, this buffer may
                // not have been sent to the language server. This seems like a fairly systemic
                // issue, though, the resolution probably is not specific to formatting.
                //
                // TODO: Instead of using current snapshot, should use the latest snapshot sent to
                // LSP.
                let snapshot = buffer_handle.read(cx).snapshot();
                for range in ranges {
                    lsp_ranges.push(range_to_lsp(range.to_point_utf16(&snapshot))?);
                }
                anyhow::Ok(())
            })??;

            let mut edits = None::<Vec<lsp::TextEdit>>;
            for range in lsp_ranges {
                if edits.as_ref().is_some_and(|edits| {
                    edits.iter().any(|kept| kept.range.start <= range.start && range.end <= kept.range.end)
                }) {
                    log::debug!(
                        "language server {}: skipping range formatting request for {range:?}: an earlier response already covers it",
                        language_server.name()
                    );
                    continue;
                }
                if let Some(range_edits) = language_server
                    .request::<RangeFormatting>(
                        lsp::DocumentRangeFormattingParams {
                            text_document: text_document.clone(),
                            range,
                            options: lsp_command::lsp_formatting_options(settings),
                            work_done_progress_params: lsp::WorkDoneProgressParams::default(),
                        },
                        request_timeout,
                    )
                    .await
                    .into_response()?
                {
                    let kept_edits = edits.get_or_insert_with(Vec::new);
                    let mut new_edits = Vec::new();
                    let mut overlaps_earlier_response = false;
                    for edit in range_edits {
                        let is_duplicate =
                            kept_edits.iter().any(|kept| kept.range == edit.range && kept.new_text == edit.new_text);
                        if is_duplicate {
                            continue;
                        }
                        if kept_edits.iter().any(|kept| lsp_ranges_conflict(&edit.range, &kept.range)) {
                            overlaps_earlier_response = true;
                            break;
                        }
                        new_edits.push(edit);
                    }
                    if overlaps_earlier_response {
                        log::debug!(
                            "language server {} returned range formatting edits for {range:?} that overlap an earlier response and differ; dropping the whole response",
                            language_server.name()
                        );
                        continue;
                    }
                    let response_start = kept_edits.len();
                    let mut dropped_within_response = 0_usize;
                    for edit in new_edits {
                        if kept_edits[response_start..].iter().any(|kept| lsp_ranges_overlap(&edit.range, &kept.range))
                        {
                            dropped_within_response += 1;
                            continue;
                        }
                        kept_edits.push(edit);
                    }
                    if dropped_within_response > 0 {
                        log::debug!(
                            "language server {} returned overlapping edits within one range formatting response for {range:?}; dropped {dropped_within_response} later edit(s)",
                            language_server.name()
                        );
                    }
                }
            }
            edits
        };

        if let Some(lsp_edits) = lsp_edits {
            this.update(cx, |this, cx| {
                this.local.edits_from_lsp(buffer_handle, lsp_edits, language_server.server_id(), None, cx)
            })?
            .await
            .map(Some)
        } else {
            Ok(Some(Vec::with_capacity(0)))
        }
    }

    async fn format_via_lsp(
        this: &WeakEntity<LspStore>,
        buffer: &Entity<Buffer>,
        abs_path: &Path,
        adapter: &Arc<CachedLspAdapter>,
        language_server: &Arc<LanguageServer>,
        settings: &LanguageSettings,
        cx: &mut AsyncApp,
    ) -> Result<Vec<(Range<Anchor>, Arc<str>)>> {
        let uri = file_path_to_lsp_url(abs_path)?;
        let text_document = lsp::TextDocumentIdentifier::new(uri);

        let (formatting_supported, range_formatting_supported) = this.read_with(cx, |this, cx| {
            let buffer = buffer.read(cx);
            (
                buffer_supports_lsp_formatting(&this.local, buffer, adapter, language_server),
                buffer_supports_lsp_range_formatting(&this.local, buffer, adapter, language_server),
            )
        })?;

        let request_timeout = LSP_REQUEST_TIMEOUT;

        let lsp_edits = if formatting_supported {
            let response = language_server
                .request::<Formatting>(
                    lsp::DocumentFormattingParams {
                        text_document,
                        options: lsp_command::lsp_formatting_options(settings),
                        work_done_progress_params: lsp::WorkDoneProgressParams::default(),
                    },
                    request_timeout,
                )
                .await
                .into_response()?;

            let Some(edits) = response else {
                return Ok(vec![]);
            };

            let buffer_end = buffer.read_with(cx, |buffer, _| point_to_lsp(buffer.max_point_utf16()));
            let should_apply_diff_based_edits = edits.len() == 1
                && edits
                    .first()
                    .is_some_and(|edit| edit.range == lsp::Range::new(lsp::Position::new(0, 0), buffer_end));

            if should_apply_diff_based_edits {
                let Some(text_edit) = edits.into_iter().next() else {
                    return Ok(vec![]);
                };
                let diff = buffer.update(cx, |buffer, cx| buffer.diff(text_edit.new_text, cx)).await;
                Some(buffer.read_with(cx, |buffer, _| {
                    let rope = buffer.as_rope();
                    diff.edits
                        .into_iter()
                        .map(|(range, text)| TextEdit {
                            range: lsp::Range::new(
                                point_to_lsp(rope.offset_to_point_utf16(range.start)),
                                point_to_lsp(rope.offset_to_point_utf16(range.end)),
                            ),
                            new_text: text.to_string(),
                        })
                        .collect()
                }))
            } else {
                Some(edits).filter(|edits| !edits.is_empty())
            }
        } else if range_formatting_supported {
            let buffer_start = lsp::Position::new(0, 0);
            let buffer_end = buffer.read_with(cx, |b, _| point_to_lsp(b.max_point_utf16()));
            language_server
                .request::<RangeFormatting>(
                    lsp::DocumentRangeFormattingParams {
                        text_document: text_document.clone(),
                        range: lsp::Range::new(buffer_start, buffer_end),
                        options: lsp_command::lsp_formatting_options(settings),
                        work_done_progress_params: lsp::WorkDoneProgressParams::default(),
                    },
                    request_timeout,
                )
                .await
                .into_response()?
        } else {
            None
        };

        if let Some(lsp_edits) = lsp_edits {
            this.update(cx, |this, cx| {
                this.local.edits_from_lsp(buffer, lsp_edits, language_server.server_id(), None, cx)
            })?
            .await
        } else {
            Ok(Vec::with_capacity(0))
        }
    }

    async fn format_via_external_command(
        buffer: &FormattableBuffer,
        command: &str,
        arguments: Option<&[String]>,
        cx: &mut AsyncApp,
    ) -> Result<Option<Diff>> {
        let working_dir_path = buffer.handle.update(cx, |buffer, cx| {
            let file = File::from_dyn(buffer.file())?;
            let worktree = file.worktree.read(cx);
            let mut worktree_path = worktree.abs_path().to_path_buf();
            if worktree.root_entry()?.is_file() {
                worktree_path.pop();
            }
            Some(worktree_path)
        });

        let mut child = command::new_command(command);

        if let Some(buffer_env) = buffer.env.as_ref() {
            child.envs(buffer_env);
        }

        if let Some(working_dir_path) = working_dir_path {
            child.current_dir(working_dir_path);
        }

        if let Some(arguments) = arguments {
            child.args(arguments.iter().map(|arg| {
                if let Some(buffer_abs_path) = buffer.abs_path.as_ref() {
                    arg.replace("{buffer_path}", &buffer_abs_path.to_string_lossy())
                } else {
                    arg.replace("{buffer_path}", "Untitled")
                }
            }));
        }

        Self::run_formatter_command(buffer, child, command, cx).await
    }

    /// Formats the buffer with Biome, resolved per `biome::resolve_command`.
    async fn format_via_biome(buffer: &FormattableBuffer, cx: &mut AsyncApp) -> Result<Option<Diff>> {
        let language = buffer.handle.read_with(cx, |buffer, _| buffer.language().cloned());
        let stdin_file_path = biome::stdin_file_path(buffer.abs_path.as_deref(), language.as_deref());
        let start_dir = buffer.abs_path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        let path_env = buffer.env.as_ref().and_then(|env| env.get("PATH").cloned());
        let biome = cx
            .background_spawn({
                let start_dir = start_dir.clone();
                async move { biome::resolve_command(start_dir.as_deref(), path_env.as_deref()) }
            })
            .await;

        let mut child = command::new_command(&biome.program);
        if let Some(buffer_env) = buffer.env.as_ref() {
            child.envs(buffer_env);
        }
        // Biome discovers `biome.json` by walking up from its working directory.
        if let Some(start_dir) = start_dir {
            child.current_dir(start_dir);
        }
        child.args(biome.args).arg("format").arg("--stdin-file-path").arg(stdin_file_path);
        Self::run_formatter_command(buffer, child, "biome", cx).await
    }

    /// Pipes the buffer text into `child` and diffs the buffer against its stdout.
    async fn run_formatter_command(
        buffer: &FormattableBuffer,
        mut child: command::Command,
        name: &str,
        cx: &mut AsyncApp,
    ) -> Result<Option<Diff>> {
        use async_macos::command::Stdio;
        let mut child = child.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;

        let stdin = child.stdin.as_mut().context("failed to acquire stdin")?;
        let text = buffer.handle.read_with(cx, |buffer, _| buffer.as_rope().clone());
        for chunk in text.chunks() {
            stdin.write_all(chunk.as_bytes()).await?;
        }
        stdin.flush().await?;

        let output = child.output().await?;
        anyhow::ensure!(
            output.status.success(),
            "command failed with exit code {:?}:\nstdout: {}\nstderr: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );

        let stdout = String::from_utf8(output.stdout)?;
        if stdout.is_empty() && !text.is_empty() {
            // Some formatters (e.g. `cargo fmt`) rewrite files on disk instead of
            // printing the formatted contents to stdout. Treating empty stdout as the
            // new buffer contents would erase the buffer, so leave it untouched.
            log::warn!("External formatter `{name}` produced no output on stdout; leaving the buffer unchanged");
            return Ok(None);
        }

        Ok(Some(buffer.handle.update(cx, |buffer, cx| buffer.diff(stdout, cx)).await))
    }

    async fn try_resolve_code_action(
        lang_server: &LanguageServer,
        action: &mut CodeAction,
        can_resolve: bool,
        request_timeout: Duration,
    ) -> anyhow::Result<()> {
        match &mut action.lsp_action {
            LspAction::Action(lsp_action) => {
                if !action.resolved
                    && can_resolve
                    && lsp_action.data.is_some()
                    && (lsp_action.command.is_none() || lsp_action.edit.is_none())
                {
                    **lsp_action = lang_server
                        .request::<CodeActionResolveRequest>(*lsp_action.clone(), request_timeout)
                        .await
                        .into_response()?;
                }
            }
            LspAction::CodeLens(lens) => {
                if !action.resolved && can_resolve {
                    *lens =
                        lang_server.request::<CodeLensResolve>(lens.clone(), request_timeout).await.into_response()?;
                }
            }
            LspAction::Command(_) => {}
        }

        action.resolved = true;
        anyhow::Ok(())
    }

    fn initialize_buffer(&mut self, buffer_handle: &Entity<Buffer>, cx: &mut Context<LspStore>) {
        let buffer = buffer_handle.read(cx);

        let file = buffer.file().cloned();

        let Some(file) = File::from_dyn(file.as_ref()) else {
            return;
        };
        let path = ProjectPath::from_file(file, cx);
        let worktree_id = file.worktree_id(cx);
        let language = buffer.language().cloned();

        if let Some(diagnostics) = self.diagnostics.get(&worktree_id) {
            for (server_id, diagnostics) in diagnostics.get(file.path()).cloned().unwrap_or_default() {
                self.update_buffer_diagnostics(buffer_handle, server_id, None, None, None, Vec::new(), diagnostics, cx)
                    .log_err();
            }
        }
        let Some(language) = language else {
            return;
        };
        let Some(snapshot) =
            self.worktree_store.read(cx).worktree_for_id(worktree_id, cx).map(|worktree| worktree.read(cx).snapshot())
        else {
            return;
        };
        let delegate: Arc<dyn ManifestDelegate> = Arc::new(ManifestQueryDelegate::new(snapshot));

        for server_id in self.lsp_tree.get(path, language.name(), language.manifest(), &delegate, cx) {
            let Some((server, adapter)) = self.language_servers.get(&server_id).and_then(|server_state| {
                if let LanguageServerState::Running { server, adapter, .. } = server_state {
                    Some((server.clone(), adapter.clone()))
                } else {
                    None
                }
            }) else {
                continue;
            };

            buffer_handle.update(cx, |buffer, cx| {
                buffer.set_completion_triggers(
                    server.server_id(),
                    completion_trigger_characters_for_buffer(self, server.server_id(), &adapter, buffer),
                    cx,
                );
            });
        }
    }

    pub(crate) fn reset_buffer(&self, buffer: &Entity<Buffer>, old_file: &File, cx: &mut App) {
        buffer.update(cx, |buffer, cx| {
            let Some(language) = buffer.language() else {
                return;
            };
            let path = ProjectPath { worktree_id: old_file.worktree_id(cx), path: old_file.path.clone() };
            for server_id in self.language_server_ids_for_project_path(path, language, cx) {
                buffer.update_diagnostics(server_id, DiagnosticSet::new([], buffer), cx);
                buffer.set_completion_triggers(server_id, BTreeSet::default(), cx);
            }
        });
    }

    fn update_buffer_diagnostics(
        &mut self,
        buffer: &Entity<Buffer>,
        server_id: LanguageServerId,
        registration_id: Option<Option<SharedString>>,
        result_id: Option<SharedString>,
        version: Option<i32>,
        new_diagnostics: Vec<DiagnosticEntry<Unclipped<PointUtf16>>>,
        reused_diagnostics: Vec<DiagnosticEntry<Unclipped<PointUtf16>>>,
        cx: &mut Context<LspStore>,
    ) -> Result<()> {
        fn compare_diagnostics(a: &Diagnostic, b: &Diagnostic) -> Ordering {
            Ordering::Equal
                .then_with(|| b.is_primary.cmp(&a.is_primary))
                .then_with(|| a.is_disk_based.cmp(&b.is_disk_based))
                .then_with(|| a.severity.cmp(&b.severity))
                .then_with(|| a.message.as_str().cmp(b.message.as_str()))
        }

        let mut diagnostics = Vec::with_capacity(new_diagnostics.len() + reused_diagnostics.len());
        diagnostics.extend(new_diagnostics.into_iter().map(|d| (true, d)));
        diagnostics.extend(reused_diagnostics.into_iter().map(|d| (false, d)));

        diagnostics.sort_unstable_by(|(_, a), (_, b)| {
            Ordering::Equal
                .then_with(|| a.range.start.cmp(&b.range.start))
                .then_with(|| b.range.end.cmp(&a.range.end))
                .then_with(|| compare_diagnostics(&a.diagnostic, &b.diagnostic))
        });

        let snapshot = self.buffer_snapshot_for_lsp_version(buffer, server_id, version, cx)?;

        let edits_since_save = LazyCell::new(|| {
            let saved_version = buffer.read(cx).saved_version();
            Patch::new(snapshot.edits_since::<PointUtf16>(saved_version).collect())
        });

        let mut sanitized_diagnostics = Vec::with_capacity(diagnostics.len());

        for (new_diagnostic, entry) in diagnostics {
            // Some diagnostics are based on files on disk instead of buffers'
            // current contents. Adjust these diagnostics' ranges to reflect
            // any unsaved edits.
            // Do not alter the reused ones though, as their coordinates were stored as anchors
            // and were properly adjusted on reuse.
            let is_disk_based = new_diagnostic && entry.diagnostic.is_disk_based;
            let mut entry = entry.map_coordinates(|range| {
                let range = if is_disk_based {
                    Unclipped((*edits_since_save).old_to_new(range.start.0))
                        ..Unclipped((*edits_since_save).old_to_new(range.end.0))
                } else {
                    range.clone()
                };
                snapshot.clip_point_utf16(range.start, Bias::Left)..snapshot.clip_point_utf16(range.end, Bias::Right)
            });

            // Expand empty ranges by one codepoint. Only the diagnostic's own range is
            // widened: the related locations are reported back as the server framed them.
            if entry.range.start == entry.range.end {
                // This will be go to the next boundary when being clipped
                entry.range.end.column += 1;
                entry.range.end = snapshot.clip_point_utf16(Unclipped(entry.range.end), Bias::Right);
                if entry.range.start == entry.range.end && entry.range.end.column > 0 {
                    entry.range.start.column -= 1;
                    entry.range.start = snapshot.clip_point_utf16(Unclipped(entry.range.start), Bias::Left);
                }
            } else if entry.range.end == PointUtf16::new(entry.range.start.row + 1, 0) {
                // Some language servers (e.g. Python parsers reporting a missing `:`)
                // report a diagnostic whose range starts at the end of a line and ends
                // at the start of the next one. That range contains nothing but the
                // line terminator itself, so there is no glyph left to underline and
                // the diagnostic renders invisibly even though it's real. Only collapse
                // ranges that are exactly the terminator (checked via the precise end
                // position above) so genuinely multi-line diagnostics that merely start
                // at an end-of-line are left untouched.
                let line_end =
                    snapshot.clip_point_utf16(Unclipped(PointUtf16::new(entry.range.start.row, u32::MAX)), Bias::Left);
                if entry.range.start == line_end {
                    entry.range.end = entry.range.start;
                    if entry.range.start.column > 0 {
                        entry.range.start.column -= 1;
                        entry.range.start = snapshot.clip_point_utf16(Unclipped(entry.range.start), Bias::Left);
                    }
                }
            }

            sanitized_diagnostics.push(entry);
        }
        drop(edits_since_save);

        let set = DiagnosticSet::new(sanitized_diagnostics, &snapshot);
        buffer.update(cx, |buffer, cx| {
            if let Some(registration_id) = registration_id
                && let Some(abs_path) = File::from_dyn(buffer.file()).map(|f| f.abs_path(cx))
            {
                self.buffer_pull_diagnostics_result_ids
                    .entry(server_id)
                    .or_default()
                    .entry(registration_id)
                    .or_default()
                    .insert(abs_path, result_id);
            }

            buffer.update_diagnostics(server_id, set, cx)
        });

        Ok(())
    }

    fn register_language_server_for_invisible_worktree(
        &mut self,
        worktree: &Entity<Worktree>,
        language_server_id: LanguageServerId,
        cx: &App,
    ) {
        let worktree = worktree.read(cx);
        let worktree_id = worktree.id();
        let Some(mut origin_seed) = self
            .language_server_ids
            .iter()
            .find_map(|(seed, state)| (state.id == language_server_id).then(|| seed.clone()))
        else {
            return;
        };
        origin_seed.worktree_id = worktree_id;
        self.language_server_ids
            .entry(origin_seed)
            .or_insert_with(|| UnifiedLanguageServer { id: language_server_id, project_roots: FxHashSet::default() });
    }

    fn language_server_line_length_limit_exceeded(buffer: &Buffer) -> Option<(u32, u32)> {
        let longest_line_length = buffer.text_snapshot().text_summary().longest_row_chars;
        (longest_line_length > MAX_LSP_BUFFER_LINE_LENGTH).then_some((longest_line_length, MAX_LSP_BUFFER_LINE_LENGTH))
    }

    fn register_buffer_with_language_servers(
        &mut self,
        buffer_handle: &Entity<Buffer>,
        only_register_servers: FxHashSet<LanguageServerSelector>,
        start_mode: LanguageServerStartMode,
        cx: &mut Context<LspStore>,
    ) {
        let buffer = buffer_handle.read(cx);
        let buffer_id = buffer.buffer_id();

        let Some(file) = File::from_dyn(buffer.file()) else {
            return;
        };

        let abs_path = file.abs_path(cx);
        if let Some((longest_line_length, maximum_line_length)) =
            Self::language_server_line_length_limit_exceeded(buffer)
        {
            log::debug!(
                "not registering {} with language servers because its longest line has {} characters, exceeding the configured limit of {}",
                abs_path.display(),
                longest_line_length,
                maximum_line_length,
            );
            return;
        }
        let Some(uri) = file_path_to_lsp_url(&abs_path).log_err() else {
            return;
        };
        let initial_snapshot = buffer.text_snapshot();
        let worktree_id = file.worktree_id(cx);

        let Some(language) = buffer.language().cloned() else {
            return;
        };
        let path: Arc<RelPath> = file.path().parent().map(Arc::from).unwrap_or_else(|| file.path().clone());
        let Some(worktree) = self.worktree_store.read(cx).worktree_for_id(worktree_id, cx) else {
            return;
        };
        let language_name = language.name();
        let (delegate, servers) = self
            .reuse_existing_language_server(&self.lsp_tree, &worktree, &language_name, cx)
            .map(|(delegate, apply)| (delegate, apply(&mut self.lsp_tree)))
            .unwrap_or_else(|| {
                let lsp_delegate = LocalLspAdapterDelegate::from_local_lsp(self, &worktree, cx);
                let delegate: Arc<dyn ManifestDelegate> =
                    Arc::new(ManifestQueryDelegate::new(worktree.read(cx).snapshot()));

                let servers = self
                    .lsp_tree
                    .walk(ProjectPath { worktree_id, path }, language.name(), language.manifest(), &delegate, cx)
                    .collect::<Vec<_>>();
                (lsp_delegate, servers)
            });
        let servers_and_adapters = servers
            .into_iter()
            .filter_map(|server_node| {
                if !only_register_servers.is_empty() {
                    if let Some(server_id) = server_node.server_id()
                        && !only_register_servers.contains(&LanguageServerSelector::Id(server_id))
                    {
                        return None;
                    }
                    if let Some(name) = server_node.name()
                        && !only_register_servers.contains(&LanguageServerSelector::Name(name))
                    {
                        return None;
                    }
                }

                let server_id = server_node.server_id_or_init(|disposition| {
                    let path = &disposition.path;

                    {
                        let workspace_folder = workspace_folder_uri(worktree.read(cx), &path.path);

                        let server_id = self.get_or_insert_language_server(
                            &worktree,
                            delegate.clone(),
                            disposition,
                            &language_name,
                            start_mode,
                            cx,
                        )?;

                        if let Some(state) = self.language_servers.get(&server_id)
                            && let Some(workspace_folder) = workspace_folder
                        {
                            state.add_workspace_folder(workspace_folder);
                        };
                        Some(server_id)
                    }
                })?;
                let server_state = self.language_servers.get(&server_id)?;
                if let LanguageServerState::Running { server, adapter, .. } = server_state {
                    Some((server.clone(), adapter.clone()))
                } else {
                    // A server that never starts (not installed, failed) is still listed for the buffer.
                    cx.emit(LspStoreEvent::LanguageServerRegisteredForBuffer {
                        language_server_id: server_id,
                        name: server_node.name(),
                        buffer_id,
                        buffer_abs_path: abs_path.to_path_buf(),
                    });
                    None
                }
            })
            .collect::<Vec<_>>();
        for (server, adapter) in servers_and_adapters {
            buffer_handle.update(cx, |buffer, cx| {
                buffer.set_completion_triggers(
                    server.server_id(),
                    completion_trigger_characters_for_buffer(self, server.server_id(), &adapter, buffer),
                    cx,
                );
            });

            let snapshot = LspBufferSnapshot { version: 0, snapshot: initial_snapshot.clone() };

            let mut registered = false;
            self.buffer_snapshots.entry(buffer_id).or_default().entry(server.server_id()).or_insert_with(|| {
                registered = true;
                server.register_buffer(
                    uri.clone(),
                    adapter.language_id(&language.name()),
                    0,
                    initial_snapshot.text_with_line_endings(),
                );

                vec![snapshot]
            });

            self.buffers_opened_in_servers.entry(buffer_id).or_default().insert(server.server_id());
            if registered {
                cx.emit(LspStoreEvent::LanguageServerRegisteredForBuffer {
                    language_server_id: server.server_id(),
                    name: None,
                    buffer_id,
                    buffer_abs_path: abs_path.to_path_buf(),
                });
            }
        }
    }

    fn reuse_existing_language_server<'lang_name>(
        &self,
        server_tree: &LanguageServerTree,
        worktree: &Entity<Worktree>,
        language_name: &'lang_name LanguageName,
        cx: &mut App,
    ) -> Option<(
        Arc<LocalLspAdapterDelegate>,
        impl FnOnce(&mut LanguageServerTree) -> Vec<LanguageServerTreeNode> + use<'lang_name>,
    )> {
        if worktree.read(cx).is_visible() {
            return None;
        }

        let worktree_store = self.worktree_store.read(cx);
        let servers = server_tree
            .instances
            .iter()
            .filter(|(worktree_id, _)| {
                worktree_store.worktree_for_id(**worktree_id, cx).is_some_and(|worktree| worktree.read(cx).is_visible())
            })
            .flat_map(|(worktree_id, servers)| {
                servers
                    .roots
                    .values()
                    .flatten()
                    .map(move |(_, (server_node, server_languages))| (worktree_id, server_node, server_languages))
                    .filter(|(_, node, server_languages)| {
                        server_languages.contains(language_name)
                            && node.id().is_some_and(|id| self.language_servers.contains_key(&id))
                    })
                    .map(|(worktree_id, server_node, _)| {
                        (*worktree_id, LanguageServerTreeNode::from(Arc::downgrade(server_node)))
                    })
            })
            .fold(FxHashMap::default(), |mut acc, (worktree_id, server_node)| {
                acc.entry(worktree_id).or_insert_with(Vec::new).push(server_node);
                acc
            })
            .into_values()
            .max_by_key(|servers| servers.len())?;

        let worktree_id = worktree.read(cx).id();
        let apply = move |tree: &mut LanguageServerTree| {
            for server_node in &servers {
                tree.register_reused(worktree_id, language_name.clone(), server_node.clone());
            }
            servers
        };

        let delegate = LocalLspAdapterDelegate::from_local_lsp(self, worktree, cx);
        Some((delegate, apply))
    }

    pub(crate) fn unregister_old_buffer_from_language_servers(
        &mut self,
        buffer: &Entity<Buffer>,
        old_file: &File,
        cx: &mut App,
    ) -> Vec<LanguageServerId> {
        let old_path = old_file.abs_path(cx);

        let Ok(file_url) = lsp::Uri::from_file_path(old_path.as_path()) else {
            return Vec::new();
        };
        self.unregister_buffer_from_language_servers(buffer, &file_url, cx)
    }

    pub(crate) fn unregister_buffer_from_language_servers(
        &mut self,
        buffer: &Entity<Buffer>,
        file_url: &lsp::Uri,
        cx: &mut App,
    ) -> Vec<LanguageServerId> {
        let abs_path = file_url.to_file_path().ok();
        buffer.update(cx, |buffer, cx| {
            let buffer_id = buffer.buffer_id();
            let mut snapshots = self.buffer_snapshots.remove(&buffer_id);

            let mut detached_servers = Vec::new();
            for (_, language_server) in self.language_servers_for_buffer(buffer, cx) {
                let server_id = language_server.server_id();
                if snapshots.as_mut().is_some_and(|map| map.remove(&server_id).is_some()) {
                    language_server.unregister_buffer(file_url.clone());
                    detached_servers.push(server_id);
                }
            }

            for &server_id in &detached_servers {
                buffer.set_completion_triggers(server_id, BTreeSet::default(), cx);
                if let Some(opened_in_servers) = self.buffers_opened_in_servers.get_mut(&buffer_id) {
                    opened_in_servers.remove(&server_id);
                }
                if let Some(abs_path) = &abs_path
                    && let Some(result_ids) = self.buffer_pull_diagnostics_result_ids.get_mut(&server_id)
                {
                    for result_ids in result_ids.values_mut() {
                        result_ids.remove(abs_path);
                    }
                }
            }

            detached_servers
        })
    }

    fn buffer_snapshot_for_lsp_version(
        &mut self,
        buffer: &Entity<Buffer>,
        server_id: LanguageServerId,
        version: Option<i32>,
        cx: &App,
    ) -> Result<TextBufferSnapshot> {
        const OLD_VERSIONS_TO_RETAIN: i32 = 10;

        if let Some(version) = version {
            let buffer_id = buffer.read(cx).buffer_id();
            let snapshots = if let Some(snapshots) =
                self.buffer_snapshots.get_mut(&buffer_id).and_then(|m| m.get_mut(&server_id))
            {
                snapshots
            } else if version == 0 {
                // Some language servers report version 0 even if the buffer hasn't been opened yet.
                // We detect this case and treat it as if the version was `None`.
                return Ok(buffer.read(cx).text_snapshot());
            } else {
                anyhow::bail!("no snapshots found for buffer {buffer_id} and server {server_id}");
            };

            let found_snapshot = snapshots
                .binary_search_by_key(&version, |e| e.version)
                .map(|ix| snapshots[ix].snapshot.clone())
                .map_err(|_| {
                    anyhow!("snapshot not found for buffer {buffer_id} server {server_id} at version {version}")
                })?;

            snapshots.retain(|snapshot| snapshot.version + OLD_VERSIONS_TO_RETAIN >= version);
            Ok(found_snapshot)
        } else {
            Ok((buffer.read(cx)).text_snapshot())
        }
    }

    async fn get_server_code_actions_from_action_kinds(
        lsp_store: &WeakEntity<LspStore>,
        language_server_id: LanguageServerId,
        code_action_kinds: Vec<lsp::CodeActionKind>,
        buffer: &Entity<Buffer>,
        cx: &mut AsyncApp,
    ) -> Result<Vec<CodeAction>> {
        let actions = lsp_store
            .update(cx, move |this, cx| {
                let request = GetCodeActions {
                    range: text::Anchor::min_max_range_for_buffer(buffer.read(cx).buffer_id()),
                    kinds: Some(code_action_kinds),
                };
                let server = LanguageServerToQuery::Other(language_server_id);
                this.request_lsp(buffer.clone(), server, request, cx)
            })?
            .await?;
        Ok(actions)
    }

    pub async fn execute_code_actions_on_server(
        lsp_store: &WeakEntity<LspStore>,
        language_server: &Arc<LanguageServer>,
        buffer: &Entity<Buffer>,
        actions: Vec<CodeAction>,
        push_to_history: bool,
        project_transaction: &mut ProjectTransaction,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<()> {
        let request_timeout = LSP_REQUEST_TIMEOUT;
        let server_id = language_server.server_id();
        let can_resolve_actions = lsp_store.update(cx, |lsp_store, cx| {
            lsp_store.text_document_capability_matches_for_server(
                buffer,
                server_id,
                "textDocument/codeAction",
                |capabilities| GetCodeActions::can_resolve_actions(capabilities.server_capabilities),
                cx,
            )
        })?;

        for mut action in actions {
            Self::try_resolve_code_action(language_server, &mut action, can_resolve_actions, request_timeout)
                .await
                .context("resolving a formatting code action")?;

            if let Some(edit) = action.lsp_action.edit() {
                if edit.changes.is_none() && edit.document_changes.is_none() {
                    continue;
                }

                let new = Self::deserialize_workspace_edit(
                    lsp_store.upgrade().context("project dropped")?,
                    edit.clone(),
                    push_to_history,
                    language_server.clone(),
                    cx,
                )
                .await?;
                project_transaction.0.extend(new.0);
            }

            let Some(command) = action.lsp_action.command() else {
                continue;
            };

            let server_capabilities = language_server.capabilities();
            let available_commands = server_capabilities
                .execute_command_provider
                .as_ref()
                .map(|options| options.commands.as_slice())
                .unwrap_or_default();
            if !available_commands.contains(&command.command) {
                log::warn!(
                    "Cannot execute a command {} not listed in the language server capabilities",
                    command.command
                );
                continue;
            }

            lsp_store.update(cx, |lsp_store, _| {
                lsp_store.local.last_workspace_edits_by_language_server.remove(&language_server.server_id());
            })?;

            language_server
                .request::<ExecuteCommand>(
                    lsp::ExecuteCommandParams {
                        command: command.command.clone(),
                        arguments: command.arguments.clone().unwrap_or_default(),
                        ..Default::default()
                    },
                    request_timeout,
                )
                .await
                .into_response()
                .context("execute command")?;

            lsp_store.update(cx, |this, _| {
                project_transaction.0.extend(
                    this.local
                        .last_workspace_edits_by_language_server
                        .remove(&language_server.server_id())
                        .unwrap_or_default()
                        .0,
                )
            })?;
        }
        Ok(())
    }

    pub async fn deserialize_text_edits(
        this: Entity<LspStore>,
        buffer_to_edit: Entity<Buffer>,
        edits: Vec<lsp::TextEdit>,
        push_to_history: bool,
        _: Arc<CachedLspAdapter>,
        language_server: Arc<LanguageServer>,
        cx: &mut AsyncApp,
    ) -> Result<Option<Transaction>> {
        let edits = this
            .update(cx, |this, cx| {
                this.local.edits_from_lsp(&buffer_to_edit, edits, language_server.server_id(), None, cx)
            })
            .await?;

        let transaction = buffer_to_edit.update(cx, |buffer, cx| {
            buffer.finalize_last_transaction();
            buffer.start_transaction();
            for (range, text) in edits {
                buffer.edit([(range, text)], None, cx);
            }

            if buffer.end_transaction(cx).is_some() {
                let transaction = buffer.finalize_last_transaction().unwrap().clone();
                if !push_to_history {
                    buffer.forget_transaction(transaction.id);
                }
                Some(transaction)
            } else {
                None
            }
        });

        Ok(transaction)
    }

    #[allow(clippy::type_complexity)]
    pub fn edits_from_lsp(
        &mut self,
        buffer: &Entity<Buffer>,
        lsp_edits: impl 'static + Send + IntoIterator<Item = lsp::TextEdit>,
        server_id: LanguageServerId,
        version: Option<i32>,
        cx: &mut Context<LspStore>,
    ) -> Task<Result<Vec<(Range<Anchor>, Arc<str>)>>> {
        let snapshot = self.buffer_snapshot_for_lsp_version(buffer, server_id, version, cx);
        cx.background_spawn(async move {
            let snapshot = snapshot?;
            let mut lsp_edits = lsp_edits
                .into_iter()
                .map(|mut edit| {
                    LineEnding::normalize(&mut edit.new_text);
                    (range_from_lsp(edit.range), edit.new_text)
                })
                .collect::<Vec<_>>();

            lsp_edits.sort_by_key(|(range, _)| (range.start, range.end));

            let mut lsp_edits = lsp_edits.into_iter().peekable();
            let mut edits = Vec::new();
            while let Some((range, mut new_text)) = lsp_edits.next() {
                // Clip invalid ranges provided by the language server.
                let mut range = snapshot.clip_point_utf16(range.start, Bias::Left)
                    ..snapshot.clip_point_utf16(range.end, Bias::Left);

                // Combine any LSP edits that are adjacent.
                //
                // Also, combine LSP edits that are separated from each other by only
                // a newline. This is important because for some code actions,
                // Rust-analyzer rewrites the entire buffer via a series of edits that
                // are separated by unchanged newline characters.
                //
                // In order for the diffing logic below to work properly, any edits that
                // cancel each other out must be combined into one.
                while let Some((next_range, next_text)) = lsp_edits.peek() {
                    if next_range.start.0 > range.end {
                        if next_range.start.0.row > range.end.row + 1
                            || next_range.start.0.column > 0
                            || snapshot
                                .clip_point_utf16(Unclipped(PointUtf16::new(range.end.row, u32::MAX)), Bias::Left)
                                > range.end
                        {
                            break;
                        }
                        new_text.push('\n');
                    }
                    range.end = snapshot.clip_point_utf16(next_range.end, Bias::Left);
                    new_text.push_str(next_text);
                    lsp_edits.next();
                }

                // For multiline edits, perform a diff of the old and new text so that
                // we can identify the changes more precisely, preserving the locations
                // of any anchors positioned in the unchanged regions.
                if range.end.row > range.start.row {
                    let offset = range.start.to_offset(&snapshot);
                    let old_text = snapshot.text_for_range(range).collect::<String>();
                    let range_edits = language::text_diff(old_text.as_str(), &new_text);
                    edits.extend(range_edits.into_iter().map(|(range, replacement)| {
                        (
                            snapshot.anchor_after(offset + range.start)..snapshot.anchor_before(offset + range.end),
                            replacement,
                        )
                    }));
                } else if range.end == range.start {
                    let anchor = snapshot.anchor_after(range.start);
                    edits.push((anchor..anchor, new_text.into()));
                } else {
                    let edit_start = snapshot.anchor_after(range.start);
                    let edit_end = snapshot.anchor_before(range.end);
                    edits.push((edit_start..edit_end, new_text.into()));
                }
            }

            Ok(edits)
        })
    }

    pub(crate) async fn deserialize_workspace_edit(
        this: Entity<LspStore>,
        edit: lsp::WorkspaceEdit,
        push_to_history: bool,
        language_server: Arc<LanguageServer>,
        cx: &mut AsyncApp,
    ) -> Result<ProjectTransaction> {
        let fs = this.read_with(cx, |this, _| this.local.fs.clone());

        let mut operations = Vec::new();
        if let Some(document_changes) = edit.document_changes {
            match document_changes {
                lsp::DocumentChanges::Edits(edits) => {
                    operations.extend(edits.into_iter().map(lsp::DocumentChangeOperation::Edit))
                }
                lsp::DocumentChanges::Operations(ops) => operations = ops,
            }
        } else if let Some(changes) = edit.changes {
            operations.extend(changes.into_iter().map(|(uri, edits)| {
                lsp::DocumentChangeOperation::Edit(lsp::TextDocumentEdit {
                    text_document: lsp::OptionalVersionedTextDocumentIdentifier { uri, version: None },
                    edits: edits.into_iter().map(Edit::Plain).collect(),
                })
            }));
        }

        let mut project_transaction = ProjectTransaction::default();
        for operation in operations {
            match operation {
                lsp::DocumentChangeOperation::Op(lsp::ResourceOp::Create(op)) => {
                    let abs_path = op.uri.to_file_path().map_err(|()| anyhow!("can't convert URI to path"))?;

                    if let Some(parent_path) = abs_path.parent() {
                        fs.create_dir(parent_path).await?;
                    }
                    if abs_path.ends_with("/") {
                        fs.create_dir(&abs_path).await?;
                    } else {
                        fs.create_file(
                            &abs_path,
                            op.options
                                .map(|options| fs::CreateOptions {
                                    overwrite: options.overwrite.unwrap_or(false),
                                    ignore_if_exists: options.ignore_if_exists.unwrap_or(false),
                                })
                                .unwrap_or_default(),
                        )
                        .await?;
                    }
                }

                lsp::DocumentChangeOperation::Op(lsp::ResourceOp::Rename(op)) => {
                    let source_abs_path =
                        op.old_uri.to_file_path().map_err(|()| anyhow!("can't convert URI to path"))?;
                    let target_abs_path =
                        op.new_uri.to_file_path().map_err(|()| anyhow!("can't convert URI to path"))?;

                    let options = fs::RenameOptions {
                        overwrite: op.options.as_ref().and_then(|options| options.overwrite).unwrap_or(false),
                        ignore_if_exists: op
                            .options
                            .as_ref()
                            .and_then(|options| options.ignore_if_exists)
                            .unwrap_or(false),
                        create_parents: true,
                    };
                    LspStore::move_file(&this, &source_abs_path, &target_abs_path, options, cx).await?;
                    project_transaction.1.push((source_abs_path, target_abs_path));
                }

                lsp::DocumentChangeOperation::Op(lsp::ResourceOp::Delete(op)) => {
                    let abs_path = op.uri.to_file_path().map_err(|()| anyhow!("can't convert URI to path"))?;
                    let options = op
                        .options
                        .map(|options| fs::RemoveOptions {
                            recursive: options.recursive.unwrap_or(false),
                            ignore_if_not_exists: options.ignore_if_not_exists.unwrap_or(false),
                        })
                        .unwrap_or_default();
                    if abs_path.ends_with("/") {
                        fs.remove_dir(&abs_path, options).await?;
                    } else {
                        fs.remove_file(&abs_path, options).await?;
                    }
                }

                lsp::DocumentChangeOperation::Edit(op) => {
                    let buffer_to_edit = this
                        .update(cx, |this, cx| {
                            this.open_local_buffer_via_lsp(
                                op.text_document.uri.clone(),
                                language_server.server_id(),
                                cx,
                            )
                        })
                        .await?;

                    let edits = this
                        .update(cx, |this, cx| {
                            let path = buffer_to_edit.read(cx).project_path(cx);
                            let active_entry = this.active_entry;
                            let is_active_entry = path.is_some_and(|project_path| {
                                this.worktree_store
                                    .read(cx)
                                    .entry_for_path(&project_path, cx)
                                    .is_some_and(|entry| Some(entry.id) == active_entry)
                            });
                            let local = &mut this.local;

                            let (mut edits, mut snippet_edits) = (vec![], vec![]);
                            for edit in op.edits {
                                match edit {
                                    Edit::Plain(edit) => {
                                        if !edits.contains(&edit) {
                                            edits.push(edit)
                                        }
                                    }
                                    Edit::Annotated(edit) => {
                                        if !edits.contains(&edit.text_edit) {
                                            edits.push(edit.text_edit)
                                        }
                                    }
                                    Edit::Snippet(edit) => {
                                        let Ok(snippet) = Snippet::parse(&edit.snippet.value) else {
                                            continue;
                                        };

                                        if is_active_entry {
                                            snippet_edits.push((edit.range, snippet));
                                        } else {
                                            // Since this buffer is not focused, apply a normal edit.
                                            let new_edit = TextEdit { range: edit.range, new_text: snippet.text };
                                            if !edits.contains(&new_edit) {
                                                edits.push(new_edit);
                                            }
                                        }
                                    }
                                }
                            }
                            if !snippet_edits.is_empty() {
                                let buffer_id = buffer_to_edit.read(cx).buffer_id();
                                cx.emit(LspStoreEvent::SnippetEdit { buffer_id, edits: snippet_edits });
                            }

                            local.edits_from_lsp(
                                &buffer_to_edit,
                                edits,
                                language_server.server_id(),
                                op.text_document.version,
                                cx,
                            )
                        })
                        .await?;

                    let transaction = buffer_to_edit.update(cx, |buffer, cx| {
                        buffer.finalize_last_transaction();
                        buffer.start_transaction();
                        for (range, text) in edits {
                            buffer.edit([(range, text)], None, cx);
                        }

                        buffer.end_transaction(cx).and_then(|transaction_id| {
                            if push_to_history {
                                buffer.finalize_last_transaction();
                                buffer.get_transaction(transaction_id).cloned()
                            } else {
                                buffer.forget_transaction(transaction_id)
                            }
                        })
                    });
                    if let Some(transaction) = transaction {
                        project_transaction.0.insert(buffer_to_edit, transaction);
                    }
                }
            }
        }

        Ok(project_transaction)
    }

    async fn on_lsp_workspace_edit(
        this: WeakEntity<LspStore>,
        params: lsp::ApplyWorkspaceEditParams,
        server_id: LanguageServerId,
        cx: &mut AsyncApp,
    ) -> Result<lsp::ApplyWorkspaceEditResponse> {
        let this = this.upgrade().context("project project closed")?;
        let language_server = this
            .read_with(cx, |this, _| this.language_server_for_id(server_id))
            .context("language server not found")?;
        let transaction =
            Self::deserialize_workspace_edit(this.clone(), params.edit, true, language_server.clone(), cx)
                .await
                .log_err();
        this.update(cx, |this, cx| {
            if let Some(transaction) = transaction {
                cx.emit(LspStoreEvent::WorkspaceEditApplied(transaction.clone()));

                this.local.last_workspace_edits_by_language_server.insert(server_id, transaction);
            }
        });
        Ok(lsp::ApplyWorkspaceEditResponse { applied: true, failed_change: None, failure_reason: None })
    }

    fn remove_worktree(&mut self, id_to_remove: WorktreeId, cx: &mut Context<LspStore>) -> Vec<LanguageServerId> {
        self.diagnostics.remove(&id_to_remove);

        let mut servers_to_remove = BTreeSet::default();
        let mut servers_to_preserve = FxHashSet::default();
        for (seed, state) in &self.language_server_ids {
            if seed.worktree_id == id_to_remove {
                servers_to_remove.insert(state.id);
            } else {
                servers_to_preserve.insert(state.id);
            }
        }
        servers_to_remove.retain(|server_id| !servers_to_preserve.contains(server_id));
        self.language_server_ids
            .retain(|seed, state| seed.worktree_id != id_to_remove && !servers_to_remove.contains(&state.id));
        self.lsp_tree.instances.remove(&id_to_remove);
        for server_id_to_remove in &servers_to_remove {
            self.language_server_watched_paths.remove(server_id_to_remove);
            self.language_server_paths_watched_for_rename.remove(server_id_to_remove);
            self.last_workspace_edits_by_language_server.remove(server_id_to_remove);
            self.language_servers.remove(server_id_to_remove);
            self.language_server_dynamic_registrations.remove(server_id_to_remove);
            self.initial_server_capabilities.remove(server_id_to_remove);
            self.buffer_pull_diagnostics_result_ids.remove(server_id_to_remove);
            self.workspace_pull_diagnostics_result_ids.remove(server_id_to_remove);
            for buffer_servers in self.buffers_opened_in_servers.values_mut() {
                buffer_servers.remove(server_id_to_remove);
            }
            cx.emit(LspStoreEvent::LanguageServerRemoved(*server_id_to_remove));
        }
        servers_to_remove.into_iter().collect()
    }

    fn register_watcher(
        &mut self,
        worktrees: &[Entity<Worktree>],
        watcher: &FileSystemWatcher,
        registration_id: &str,
        language_server_id: LanguageServerId,
        cx: &mut Context<LspStore>,
    ) {
        let watched = self.language_server_watched_paths.entry(language_server_id).or_default();

        if let Some((worktree, literal_prefix, pattern)) =
            Self::worktree_and_path_for_file_watcher(worktrees, watcher, cx)
        {
            if let Some(glob) = Glob::new(&pattern).log_err() {
                let worktree_id = worktree.read(cx).id();
                watched.worktree_paths.entry(worktree_id).or_default().add(registration_id, glob);
                worktree.update(cx, |worktree, _| {
                    drop(worktree.add_path_prefix_to_scan(literal_prefix));
                });
            }

            return;
        }

        let (path, pattern) = match &watcher.glob_pattern {
            lsp::GlobPattern::String(s) => {
                let watcher_path = SanitizedPath::new(s);
                let path = glob_literal_prefix(watcher_path.as_path());
                let pattern = watcher_path
                    .as_path()
                    .strip_prefix(&path)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|e| {
                        log::error!(
                            "Failed to strip prefix for string pattern: {}, with prefix: {}, with error: {}",
                            s,
                            path.display(),
                            e
                        );
                        watcher_path.as_path().to_string_lossy().into_owned()
                    });
                (path, pattern)
            }
            lsp::GlobPattern::Relative(rp) => {
                let Ok(mut base_uri) = match &rp.base_uri {
                    lsp::OneOf::Left(workspace_folder) => &workspace_folder.uri,
                    lsp::OneOf::Right(base_uri) => base_uri,
                }
                .to_file_path() else {
                    return;
                };

                let path = glob_literal_prefix(Path::new(&rp.pattern));
                let pattern = Path::new(&rp.pattern)
                    .strip_prefix(&path)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|e| {
                        log::error!(
                            "Failed to strip prefix for relative pattern: {}, with prefix: {}, with error: {}",
                            rp.pattern,
                            path.display(),
                            e
                        );
                        rp.pattern.clone()
                    });
                base_uri.push(path);
                (base_uri, pattern)
            }
        };

        if let Some(glob) = Glob::new(&pattern).log_err() {
            if !path.components().any(|c| matches!(c, path::Component::Normal(_))) {
                // For an unrooted glob like `**/Cargo.toml`, watch it within each worktree,
                // rather than adding a new watcher for `/`.
                for worktree in worktrees {
                    watched
                        .worktree_paths
                        .entry(worktree.read(cx).id())
                        .or_default()
                        .add(registration_id, glob.clone());
                }
            } else {
                let abs_path: Arc<Path> = path.into();
                let fs = self.fs.clone();
                let entry = watched.abs_paths.entry(abs_path.clone()).or_insert_with(|| {
                    let task = LanguageServerWatchedPaths::spawn_abs_path_watcher(abs_path, fs, language_server_id, cx);
                    (LazyGlobSet::default(), task)
                });
                entry.0.add(registration_id, glob);
            }
        }
    }

    fn worktree_and_path_for_file_watcher(
        worktrees: &[Entity<Worktree>],
        watcher: &FileSystemWatcher,
        cx: &App,
    ) -> Option<(Entity<Worktree>, Arc<RelPath>, String)> {
        worktrees.iter().find_map(|worktree| {
            let tree = worktree.read(cx);
            let worktree_root_path = tree.abs_path();
            match &watcher.glob_pattern {
                lsp::GlobPattern::String(s) => {
                    let watcher_path = SanitizedPath::new(s);
                    let relative = watcher_path.as_path().strip_prefix(&worktree_root_path).ok()?;
                    let literal_prefix = glob_literal_prefix(relative);
                    Some((
                        worktree.clone(),
                        RelPath::new(&literal_prefix).ok()?.into_arc(),
                        relative.to_string_lossy().into_owned(),
                    ))
                }
                lsp::GlobPattern::Relative(rp) => {
                    let base_uri = match &rp.base_uri {
                        lsp::OneOf::Left(workspace_folder) => &workspace_folder.uri,
                        lsp::OneOf::Right(base_uri) => base_uri,
                    }
                    .to_file_path()
                    .ok()?;
                    let relative = base_uri.strip_prefix(&worktree_root_path).ok()?;
                    let mut literal_prefix = relative.to_owned();
                    literal_prefix.push(glob_literal_prefix(Path::new(&rp.pattern)));
                    Some((worktree.clone(), RelPath::new(&literal_prefix).ok()?.into_arc(), rp.pattern.clone()))
                }
            }
        })
    }

    fn on_lsp_did_change_watched_files(
        &mut self,
        language_server_id: LanguageServerId,
        registration_id: &str,
        params: DidChangeWatchedFilesRegistrationOptions,
        cx: &mut Context<LspStore>,
    ) {
        log::trace!("Processing new watcher paths for language server with id {}", language_server_id);

        let worktrees: Vec<Entity<Worktree>> = self
            .worktree_store
            .read(cx)
            .worktrees()
            .filter_map(|worktree| {
                self.language_servers_for_worktree(worktree.read(cx).id())
                    .find(|server| server.server_id() == language_server_id)
                    .map(|_| worktree)
            })
            .collect();

        for watcher in &params.watchers {
            self.register_watcher(&worktrees, watcher, registration_id, language_server_id, cx);
        }

        let registrations = self.language_server_dynamic_registrations.entry(language_server_id).or_default();
        registrations.did_change_watched_files.insert(registration_id.to_string());

        cx.notify();
    }

    fn on_lsp_unregister_did_change_watched_files(
        &mut self,
        language_server_id: LanguageServerId,
        registration_id: &str,
        cx: &mut Context<LspStore>,
    ) {
        let Some(registrations) = self.language_server_dynamic_registrations.get_mut(&language_server_id) else {
            return;
        };

        if registrations.did_change_watched_files.remove(registration_id) {
            log::info!(
                "language server {}: unregistered workspace/DidChangeWatchedFiles capability with id {}",
                language_server_id,
                registration_id
            );
        } else {
            log::warn!(
                "language server {}: failed to unregister workspace/DidChangeWatchedFiles capability with id {}. not registered.",
                language_server_id,
                registration_id
            );
            return;
        }

        if let Some(watched) = self.language_server_watched_paths.get_mut(&language_server_id) {
            watched.worktree_paths.retain(|_, glob_set| {
                glob_set.remove(registration_id);
                !glob_set.is_empty()
            });
            watched.abs_paths.retain(|_, (glob_set, _)| {
                glob_set.remove(registration_id);
                !glob_set.is_empty()
            });
        }

        cx.notify();
    }

    async fn initialization_options_for_adapter(
        adapter: Arc<dyn LspAdapter>,
        delegate: &Arc<dyn LspAdapterDelegate>,
        cx: &mut AsyncApp,
    ) -> Result<Option<serde_json::Value>> {
        let mut initialization_config = adapter.clone().initialization_options(delegate, cx).await?;

        for other_adapter in delegate.registered_lsp_adapters() {
            if other_adapter.name() == adapter.name() {
                continue;
            }
            if let Some(target_config) = other_adapter
                .clone()
                .additional_initialization_options(adapter.name(), delegate)
                .await
                .with_context(|| {
                    format!(
                        "getting additional initialization options for {} from {}",
                        adapter.name(),
                        other_adapter.name()
                    )
                })
                .log_err()
                .flatten()
            {
                union_json_value_into(
                    target_config,
                    initialization_config.get_or_insert_with(|| serde_json::json!({})),
                );
            }
        }

        Ok(initialization_config)
    }

    async fn workspace_configuration_for_adapter(
        adapter: Arc<dyn LspAdapter>,
        delegate: &Arc<dyn LspAdapterDelegate>,
        requested_uri: Option<Uri>,
        cx: &mut AsyncApp,
    ) -> Result<serde_json::Value> {
        let mut workspace_config = adapter.clone().workspace_configuration(delegate, requested_uri, cx).await?;

        for other_adapter in delegate.registered_lsp_adapters() {
            if other_adapter.name() == adapter.name() {
                continue;
            }
            if let Some(target_config) = other_adapter
                .clone()
                .additional_workspace_configuration(adapter.name(), delegate, cx)
                .await
                .with_context(|| {
                    format!(
                        "getting additional workspace configuration for {} from {}",
                        adapter.name(),
                        other_adapter.name()
                    )
                })
                .log_err()
                .flatten()
            {
                union_json_value_into(target_config, &mut workspace_config);
            }
        }

        Ok(workspace_config)
    }

    fn language_server_for_id(&self, id: LanguageServerId) -> Option<Arc<LanguageServer>> {
        if let Some(LanguageServerState::Running { server, .. }) = self.language_servers.get(&id) {
            Some(server.clone())
        } else {
            None
        }
    }
}

/// Prunes per-server cached LSP data of servers no longer relevant for the buffer, and
/// returns the relevant servers that were not fetched for yet.
/// `None` means the cache covers all relevant servers and can be returned as is.
///
/// `fetched_servers` tracks the servers a completed fetch has queried, not the ones that
/// answered: a server that returned no data (not capable or errored) would otherwise be
/// considered perpetually missing and every call would re-fetch.
///
/// An empty `current_servers` set does not prune: data of removed servers is cleaned up
/// via the `remove_server_data` methods.
fn missing_servers_to_query<T>(
    cached: &mut FxHashMap<LanguageServerId, T>,
    fetched_servers: &mut FxHashSet<LanguageServerId>,
    current_servers: &FxHashSet<LanguageServerId>,
) -> Option<FxHashSet<LanguageServerId>> {
    if current_servers.is_empty() {
        return None;
    }
    cached.retain(|server_id, _| current_servers.contains(server_id));
    fetched_servers.retain(|server_id| current_servers.contains(server_id));
    let missing_servers = current_servers.difference(fetched_servers).copied().collect::<FxHashSet<_>>();
    if missing_servers.is_empty() { None } else { Some(missing_servers) }
}

fn next_lsp_fetch_id() -> u64 {
    static NEXT_LSP_FETCH_ID: AtomicUsize = AtomicUsize::new(1);
    NEXT_LSP_FETCH_ID.fetch_add(1, atomic::Ordering::Relaxed) as u64
}

#[derive(Debug)]
struct RunningFetch<T> {
    id: u64,
    version: Global,
    servers: FxHashSet<LanguageServerId>,
    task: T,
}

impl<T> RunningFetch<T> {
    /// Unregisters the completed fetch and reports whether its results are still
    /// relevant: an eviction, a buffer version reset, or a superseding fetch (whose
    /// server set covers this one's) all clear or replace the registration, in which
    /// case the results must be discarded.
    fn take_finished(update: &mut Option<Self>, fetch_id: u64) -> bool {
        if update.as_ref().is_some_and(|running| running.id == fetch_id) {
            *update = None;
            true
        } else {
            false
        }
    }

    /// Unregisters a fetch that has queried the given server, so that, when the server
    /// is removed, a still-running fetch cannot re-insert the removed server's data
    /// after its cache entries were cleaned up.
    fn discard_if_queried(update: &mut Option<Self>, server_id: LanguageServerId) {
        if update.as_ref().is_some_and(|running| running.servers.contains(&server_id)) {
            *update = None;
        }
    }
}

enum ChunkFetch {
    Cached(CacheInlayHints),
    Running(CacheInlayHintsTask),
}

#[derive(Debug)]
pub struct FormattableBuffer {
    handle: Entity<Buffer>,
    abs_path: Option<PathBuf>,
    env: Option<FxHashMap<String, String>>,
    ranges: Option<Vec<Range<Anchor>>>,
}

pub struct LspStore {
    local: LocalLspStore,
    last_formatting_failure: Option<String>,
    nonce: u128,
    buffer_store: Entity<BufferStore>,
    worktree_store: Entity<WorktreeStore>,
    pub languages: Arc<LanguageRegistry>,
    pub language_server_statuses: BTreeMap<LanguageServerId, LanguageServerStatus>,
    active_entry: Option<ProjectEntryId>,
    _maintain_workspace_config: (Task<Result<()>>, watch::Sender<()>),
    _maintain_buffer_languages: Task<()>,
    diagnostic_summaries:
        FxHashMap<WorktreeId, FxHashMap<Arc<RelPath>, FxHashMap<LanguageServerId, DiagnosticSummary>>>,
    pub lsp_server_capabilities: FxHashMap<LanguageServerId, lsp::ServerCapabilities>,
    semantic_token_config: SemanticTokenConfig,
    lsp_data: FxHashMap<BufferId, BufferLspData>,
    buffer_reload_tasks: FxHashMap<BufferId, Task<anyhow::Result<()>>>,
    next_hint_id: Arc<AtomicUsize>,
}

#[derive(Debug)]
pub struct BufferLspData {
    buffer_version: Global,
    document_colors: Option<DocumentColorData>,
    code_lens: Option<CodeLensData>,
    semantic_tokens: Option<SemanticTokensData>,
    folding_ranges: Option<FoldingRangeData>,
    document_links: Option<DocumentLinksData>,
    document_symbols: Option<DocumentSymbolsData>,
    inlay_hints: BufferInlayHints,
}

impl BufferLspData {
    fn new(buffer: &Entity<Buffer>, cx: &App) -> Self {
        Self {
            buffer_version: buffer.read(cx).version(),
            document_colors: None,
            code_lens: None,
            semantic_tokens: None,
            folding_ranges: None,
            document_links: None,
            document_symbols: None,
            inlay_hints: BufferInlayHints::new(buffer, cx),
        }
    }

    fn remove_server_data(&mut self, for_server: LanguageServerId) {
        if let Some(document_colors) = &mut self.document_colors {
            document_colors.remove_server_data(for_server);
        }

        if let Some(code_lens) = &mut self.code_lens {
            code_lens.remove_server_data(for_server);
        }

        self.inlay_hints.remove_server_data(for_server);

        if let Some(semantic_tokens) = &mut self.semantic_tokens {
            semantic_tokens.remove_server_data(for_server);
        }

        if let Some(folding_ranges) = &mut self.folding_ranges {
            folding_ranges.remove_server_data(for_server);
        }

        if let Some(document_links) = &mut self.document_links {
            document_links.remove_server_data(for_server);
        }

        if let Some(document_symbols) = &mut self.document_symbols {
            document_symbols.remove_server_data(for_server);
        }
    }

    fn reset_for_newer_buffer_version(&mut self, buffer: &Entity<Buffer>, cx: &App) {
        // To send delta requests for semantic tokens, the previous tokens
        // need to be kept between buffer changes.
        let semantic_tokens = self.semantic_tokens.take();
        *self = Self::new(buffer, cx);
        self.semantic_tokens = semantic_tokens;
    }
}

#[derive(Debug)]
pub enum LspStoreEvent {
    LanguageServerAdded(LanguageServerId, LanguageServerName, Option<WorktreeId>),
    LanguageServerRemoved(LanguageServerId),
    LanguageServerStatus {
        language_server_id: LanguageServerId,
        name: Option<LanguageServerName>,
        status: LanguageServerStatusUpdate,
    },
    /// The pending work of some language server changed.
    PendingWorkUpdated,
    LanguageServerRegisteredForBuffer {
        language_server_id: LanguageServerId,
        name: Option<LanguageServerName>,
        buffer_id: BufferId,
        buffer_abs_path: PathBuf,
    },
    LanguageServerLog(LanguageServerId, LanguageServerLogType, String),
    LanguageServerPrompt(LanguageServerPromptRequest),
    LanguageDetected {
        buffer: Entity<Buffer>,
        new_language: Option<Arc<Language>>,
    },
    Notification(String),
    LanguageServerShowDocument(LanguageServerShowDocumentRequest),
    RefreshInlayHints {
        server_id: LanguageServerId,
    },
    RefreshSemanticTokens {
        server_id: LanguageServerId,
    },
    RefreshCodeLens {
        server_id: Option<LanguageServerId>,
    },
    RefreshDocumentColors {
        server_id: Option<LanguageServerId>,
    },
    RefreshDocumentLinks {
        server_id: Option<LanguageServerId>,
    },
    RefreshDocumentHighlights {
        server_id: Option<LanguageServerId>,
    },
    RefreshFoldingRanges {
        server_id: Option<LanguageServerId>,
    },
    RefreshDocumentSymbols {
        server_id: Option<LanguageServerId>,
    },
    DiagnosticsUpdated {
        server_id: LanguageServerId,
        paths: Vec<ProjectPath>,
    },
    DiskBasedDiagnosticsStarted {
        language_server_id: LanguageServerId,
    },
    DiskBasedDiagnosticsFinished {
        language_server_id: LanguageServerId,
    },
    SnippetEdit {
        buffer_id: BufferId,
        edits: Vec<(lsp::Range, Snippet)>,
    },
    WorkspaceEditApplied(ProjectTransaction),
}

#[derive(Clone, Debug, Serialize)]
pub struct LanguageServerStatus {
    pub name: LanguageServerName,
    pub language_name: Option<LanguageName>,
    pub server_version: Option<SharedString>,
    pub server_readable_version: Option<SharedString>,
    pub pending_work: BTreeMap<ProgressToken, LanguageServerProgress>,
    pub has_pending_diagnostic_updates: bool,
    pub progress_tokens: FxHashSet<ProgressToken>,
    pub worktree: Option<WorktreeId>,
    pub binary: Option<LanguageServerBinary>,
    pub configuration: Option<Value>,
    pub workspace_folders: BTreeSet<Uri>,
    pub process_id: Option<u32>,
}

#[derive(Clone, Debug)]
struct CoreSymbol {
    pub language_server_name: LanguageServerName,
    pub source_worktree_id: WorktreeId,
    pub source_language_server_id: LanguageServerId,
    pub path: SymbolLocation,
    pub name: String,
    pub kind: language::SymbolKind,
    pub range: Range<Unclipped<PointUtf16>>,
    pub container_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SymbolLocation {
    InProject(ProjectPath),
    OutsideProject { abs_path: Arc<Path>, signature: [u8; 32] },
}

impl SymbolLocation {
    fn file_name(&self) -> Option<&str> {
        match self {
            Self::InProject(path) => path.path.file_name(),
            Self::OutsideProject { abs_path, .. } => abs_path.file_name()?.to_str(),
        }
    }
}

/// The files, or folders, that `edit` moves: from and to.
fn file_moves(edit: &lsp::WorkspaceEdit) -> Vec<(PathBuf, PathBuf)> {
    let Some(lsp::DocumentChanges::Operations(operations)) = &edit.document_changes else {
        return Vec::new();
    };
    operations
        .iter()
        .filter_map(|operation| match operation {
            lsp::DocumentChangeOperation::Op(lsp::ResourceOp::Rename(op)) => {
                Some((op.old_uri.to_file_path().ok()?, op.new_uri.to_file_path().ok()?))
            }
            _ => None,
        })
        .collect()
}

fn should_log_lsp_request_failure(message: &str) -> bool {
    // "content modified" and "server cancelled the request" are noisy failure
    // modes of rust-analyzer where requests are denied before it has loaded a
    // project.
    !(message.ends_with("content modified") || message.ends_with("server cancelled the request"))
}

fn should_log_lsp_response_error(error: &anyhow::Error) -> bool {
    error.downcast_ref::<lsp::ResponseError>().is_none_or(|response_error| !response_error.is_request_denied())
}

fn lsp_pull_cancelled_with_retrigger(error: &anyhow::Error) -> bool {
    error.downcast_ref::<lsp::ResponseError>().is_some_and(|response_error| response_error.should_retrigger())
}

impl LspStore {
    // todo: always `Some`; inline `self.local` at call sites
    pub fn new_local(
        buffer_store: Entity<BufferStore>,
        worktree_store: Entity<WorktreeStore>,
        environment: Entity<ProjectEnvironment>,
        manifest_tree: Entity<ManifestTree>,
        languages: Arc<LanguageRegistry>,
        fs: Arc<dyn Fs>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.subscribe(&buffer_store, Self::on_buffer_store_event).detach();
        cx.subscribe(&worktree_store, Self::on_worktree_store_event).detach();
        let binary_status_task = subscribe_to_binary_statuses(&languages, cx);

        let _maintain_workspace_config = {
            let (sender, receiver) = watch::channel(());
            (Self::maintain_workspace_config(receiver, cx), sender)
        };

        Self {
            local: LocalLspStore {
                weak: cx.weak_entity(),
                worktree_store: worktree_store.clone(),

                languages: languages.clone(),
                language_server_ids: FxHashMap::default(),
                language_servers: FxHashMap::default(),
                last_workspace_edits_by_language_server: FxHashMap::default(),
                language_server_watched_paths: FxHashMap::default(),
                language_server_paths_watched_for_rename: FxHashMap::default(),
                language_server_dynamic_registrations: FxHashMap::default(),
                initial_server_capabilities: FxHashMap::default(),
                buffers_being_formatted: FxHashSet::default(),
                buffers_to_refresh_hash_set: FxHashSet::default(),
                buffers_to_refresh_queue: VecDeque::new(),
                _background_diagnostics_worker: Task::ready(()).shared(),
                buffer_snapshots: FxHashMap::default(),
                environment,
                fs,
                next_diagnostic_group_id: Default::default(),
                diagnostics: FxHashMap::default(),
                _subscription: cx.on_app_quit(|this, _| this.local.shutdown_language_servers_on_quit()),
                _binary_status_task: binary_status_task,
                lsp_tree: LanguageServerTree::new(manifest_tree, languages.clone()),
                registered_buffers: FxHashMap::default(),
                buffers_opened_in_servers: FxHashMap::default(),
                buffer_pull_diagnostics_result_ids: FxHashMap::default(),
                workspace_pull_diagnostics_result_ids: FxHashMap::default(),
                auto_start_language_servers: true,
                language_server_start_overrides: FxHashMap::default(),
                language_server_restart_tasks: Vec::new(),
                watched_manifest_filenames: ManifestProvidersStore::global(cx).manifest_file_names(),
            },
            last_formatting_failure: None,
            buffer_store,
            worktree_store,
            languages: languages.clone(),
            language_server_statuses: BTreeMap::default(),
            nonce: rand::make_rng::<StdRng>().random(),
            diagnostic_summaries: FxHashMap::default(),
            lsp_server_capabilities: FxHashMap::default(),
            semantic_token_config: SemanticTokenConfig::new(),
            lsp_data: FxHashMap::default(),
            buffer_reload_tasks: FxHashMap::default(),
            next_hint_id: Arc::default(),
            active_entry: None,
            _maintain_workspace_config,
            _maintain_buffer_languages: Self::maintain_buffer_languages(languages, cx),
        }
    }

    pub fn cached_inlay_hint(&self, buffer_id: BufferId, id: InlayId) -> Option<&InlayHint> {
        self.lsp_data.get(&buffer_id)?.inlay_hints.cached_hint(id)
    }

    fn on_buffer_store_event(&mut self, _: Entity<BufferStore>, event: &BufferStoreEvent, cx: &mut Context<Self>) {
        match event {
            BufferStoreEvent::BufferAdded(buffer) => {
                self.on_buffer_added(buffer, cx).log_err();
            }
            BufferStoreEvent::BufferChangedFilePath { buffer, old_file } => {
                let buffer_id = buffer.read(cx).buffer_id();
                let local = &mut self.local;
                if let Some(old_file) = File::from_dyn(old_file.as_ref()) {
                    local.reset_buffer(buffer, old_file, cx);

                    if local.registered_buffers.contains_key(&buffer_id) {
                        local.unregister_old_buffer_from_language_servers(buffer, old_file, cx);
                    }
                }

                self.detect_language_for_buffer(buffer, cx);
                {
                    let local = &mut self.local;
                    local.initialize_buffer(buffer, cx);
                    if local.registered_buffers.contains_key(&buffer_id) {
                        local.register_buffer_with_language_servers(
                            buffer,
                            FxHashSet::default(),
                            LanguageServerStartMode::Automatic,
                            cx,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn on_worktree_store_event(
        &mut self,
        _: Entity<WorktreeStore>,
        event: &WorktreeStoreEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            WorktreeStoreEvent::WorktreeAdded(worktree) => cx
                .subscribe(worktree, |this, worktree, event, cx| match event {
                    worktree::Event::UpdatedEntries(changes) => {
                        this.update_local_worktree_language_servers(&worktree, changes, cx);
                    }
                    worktree::Event::UpdatedGitRepositories(_)
                    | worktree::Event::DeletedEntry(_)
                    | worktree::Event::Deleted => {}
                })
                .detach(),
            WorktreeStoreEvent::WorktreeRemoved(_, id) => self.remove_worktree(*id, cx),
            WorktreeStoreEvent::WorktreeUpdatedEntries(worktree_id, changes) => {
                self.invalidate_diagnostic_summaries_for_removed_entries(*worktree_id, changes, cx);
            }
            _ => {}
        }
    }

    fn request_workspace_config_refresh(&mut self) {
        self._maintain_workspace_config.1.send(()).ok();
    }

    fn on_buffer_event(&mut self, buffer: Entity<Buffer>, event: &language::BufferEvent, cx: &mut Context<Self>) {
        match event {
            language::BufferEvent::Edited => {
                self.on_buffer_edited(buffer, cx);
            }

            language::BufferEvent::LineEndingChanged => {
                self.on_buffer_edited(buffer, cx);
            }

            language::BufferEvent::Saved => {
                self.on_buffer_saved(buffer, cx);
            }

            language::BufferEvent::Reloaded => {
                self.on_buffer_reloaded(buffer, cx);
            }

            _ => {}
        }
    }

    fn on_buffer_added(&mut self, buffer: &Entity<Buffer>, cx: &mut Context<Self>) -> Result<()> {
        buffer.read(cx).set_language_registry(self.languages.clone());

        cx.subscribe(buffer, |this, buffer, event, cx| {
            this.on_buffer_event(buffer, event, cx);
        })
        .detach();

        self.detect_language_for_buffer(buffer, cx);
        {
            let local = &mut self.local;
            local.initialize_buffer(buffer, cx);
        }

        Ok(())
    }

    pub fn refresh_background_diagnostics_for_buffers(
        &mut self,
        buffers: FxHashSet<BufferId>,
        cx: &mut Context<Self>,
    ) -> Shared<Task<()>> {
        let local = &mut self.local;
        for buffer in buffers {
            if local.buffers_to_refresh_hash_set.insert(buffer) {
                local.buffers_to_refresh_queue.push_back(buffer);
                if local.buffers_to_refresh_queue.len() == 1 {
                    local._background_diagnostics_worker = Self::background_diagnostics_worker(cx).shared();
                }
            }
        }

        local._background_diagnostics_worker.clone()
    }

    fn refresh_next_buffer(&mut self, cx: &mut Context<Self>) -> Option<Task<Result<()>>> {
        let buffer_store = self.buffer_store.clone();
        let local = &mut self.local;
        while let Some(buffer_id) = local.buffers_to_refresh_queue.pop_front() {
            local.buffers_to_refresh_hash_set.remove(&buffer_id);
            if let Some(buffer) = buffer_store.read(cx).get(buffer_id) {
                return Some(self.pull_diagnostics_for_buffer(buffer, cx));
            }
        }
        None
    }

    fn background_diagnostics_worker(cx: &Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CROSS_BUFFER_DIAGNOSTICS_PULL_DELAY).await;
                let Ok(Some(task)) = this.update(cx, |this, cx| this.refresh_next_buffer(cx)) else {
                    return;
                };
                task.await.log_err();
            }
        })
    }

    fn on_buffer_reloaded(&mut self, buffer: Entity<Buffer>, cx: &mut Context<Self>) {
        let buffer_id = buffer.read(cx).buffer_id();
        let task = self.pull_diagnostics_for_buffer(buffer, cx);
        self.buffer_reload_tasks.insert(buffer_id, task);
    }

    pub(crate) fn register_buffer_with_language_servers(
        &mut self,
        buffer: &Entity<Buffer>,
        only_register_servers: FxHashSet<LanguageServerSelector>,
        cx: &mut Context<Self>,
    ) -> OpenLspBufferHandle {
        let buffer_id = buffer.read(cx).buffer_id();
        let handle = OpenLspBufferHandle(cx.new(|_| OpenLspBuffer(buffer.clone())));
        {
            let local = &mut self.local;
            let refcount = local.registered_buffers.entry(buffer_id).or_insert(0);
            *refcount += 1;

            // We run early exits on non-existing buffers AFTER we mark the buffer as registered in order to handle buffer saving.
            // When a new unnamed buffer is created and saved, we will start loading it's language. Once the language is loaded, we go over all "language-less" buffers and try to fit that new language
            // with them. However, we do that only for the buffers that we think are open in at least one editor; thus, we need to keep tab of unnamed buffers as well, even though they're not actually registered with any language
            // servers in practice (we don't support non-file URI schemes in our LSP impl).
            if File::from_dyn(buffer.read(cx).file()).is_none() {
                return handle;
            }

            if *refcount == 1 {
                local.register_buffer_with_language_servers(
                    buffer,
                    only_register_servers,
                    LanguageServerStartMode::Automatic,
                    cx,
                );
            }
            cx.observe_release(&handle.0, move |lsp_store, buffer, cx| {
                let refcount = {
                    let local = &mut lsp_store.local;
                    let Some(refcount) = local.registered_buffers.get_mut(&buffer_id) else {
                        log::error!("bad refcounting");
                        return;
                    };

                    *refcount -= 1;
                    *refcount
                };
                if refcount == 0 {
                    lsp_store.lsp_data.remove(&buffer_id);
                    lsp_store.buffer_reload_tasks.remove(&buffer_id);
                    let local = &mut lsp_store.local;
                    local.registered_buffers.remove(&buffer_id);

                    local.buffers_opened_in_servers.remove(&buffer_id);
                    if let Some(file) = File::from_dyn(buffer.0.read(cx).file()).cloned() {
                        local.unregister_old_buffer_from_language_servers(&buffer.0, &file, cx);

                        let buffer_abs_path = file.abs_path(cx);
                        for buffer_pull_diagnostics_result_ids in local.buffer_pull_diagnostics_result_ids.values_mut()
                        {
                            buffer_pull_diagnostics_result_ids.retain(|_, buffer_result_ids| {
                                buffer_result_ids.remove(&buffer_abs_path);
                                !buffer_result_ids.is_empty()
                            });
                        }

                        // Closing the buffer does not change which servers are relevant
                        // to its path, so pushed diagnostics stay: a running server may
                        // still describe the file. Pulled document diagnostics need an
                        // open document to be refreshed, so they are dropped, except for
                        // servers whose workspace pull still owns the path's verdict.
                        let servers_to_clear = local
                            .language_servers
                            .keys()
                            .copied()
                            .filter(|server_id| !local.server_pulls_workspace_diagnostics(*server_id))
                            .collect::<Vec<_>>();
                        lsp_store.clear_path_diagnostics_for_servers(
                            buffer_abs_path,
                            servers_to_clear,
                            |_, diagnostic, _| diagnostic.source_kind != DiagnosticSourceKind::Pulled,
                            cx,
                        );
                    }
                }
            })
            .detach();
        }
        handle
    }

    fn maintain_buffer_languages(languages: Arc<LanguageRegistry>, cx: &Context<Self>) -> Task<()> {
        let mut subscription = languages.subscribe();
        let mut prev_reload_count = languages.reload_count();
        cx.spawn(async move |this, cx| {
            // Run once up front, then on every registry change.
            let mut initial = true;
            while mem::take(&mut initial) || subscription.changed().await.is_ok() {
                if let Some(this) = this.upgrade() {
                    // If the language registry has been reloaded, then remove and
                    // re-assign the languages on all open buffers.
                    let reload_count = languages.reload_count();
                    if reload_count > prev_reload_count {
                        prev_reload_count = reload_count;
                        this.update(cx, |this, cx| {
                            this.buffer_store.clone().update(cx, |buffer_store, cx| {
                                for buffer in buffer_store.buffers() {
                                    if let Some(f) = File::from_dyn(buffer.read(cx).file()).cloned() {
                                        // Detach before the language is unassigned: the
                                        // detachment resolves the buffer's servers through
                                        // its current language, and with the language gone
                                        // it skips didClose and leaks the per-server state
                                        // while still dropping the snapshots.
                                        let local = &mut this.local;
                                        if local.registered_buffers.contains_key(&buffer.read(cx).buffer_id())
                                            && let Some(file_url) = file_path_to_lsp_url(&f.abs_path(cx)).log_err()
                                        {
                                            local.unregister_buffer_from_language_servers(&buffer, &file_url, cx);
                                        }
                                        buffer.update(cx, |buffer, cx| buffer.set_language_async(None, cx));
                                    }
                                }
                            });
                        });
                    }

                    this.update(cx, |this, cx| {
                        let mut buffers_to_detect = Vec::new();
                        let mut buffers_with_language = Vec::new();
                        let mut buffers_with_unknown_injections = Vec::new();
                        for handle in this.buffer_store.read(cx).buffers() {
                            let buffer = handle.read(cx);
                            if buffer.language().is_none() || buffer.language() == Some(&*language::PLAIN_TEXT) {
                                buffers_to_detect.push(handle);
                            } else {
                                if buffer.contains_unknown_injections() {
                                    buffers_with_unknown_injections.push(handle.clone());
                                }
                                buffers_with_language.push(handle);
                            }
                        }

                        // Deprioritize the invisible worktrees so main worktrees' language servers can be started first,
                        // and reused later in the invisible worktrees.
                        buffers_to_detect.sort_by_key(|buffer| {
                            Reverse(
                                File::from_dyn(buffer.read(cx).file()).map(|file| file.worktree.read(cx).is_visible()),
                            )
                        });

                        for buffer in buffers_to_detect {
                            this.detect_language_for_buffer(&buffer, cx);
                            {
                                let local = &mut this.local;
                                local.initialize_buffer(&buffer, cx);
                                if local.registered_buffers.contains_key(&buffer.read(cx).buffer_id()) {
                                    local.register_buffer_with_language_servers(
                                        &buffer,
                                        FxHashSet::default(),
                                        LanguageServerStartMode::Automatic,
                                        cx,
                                    );
                                }
                            }
                        }

                        // Also register buffers that already have a language with
                        // any newly-available language servers (e.g., from extensions
                        // that finished loading after buffers were restored).
                        {
                            let local = &mut this.local;
                            for buffer in buffers_with_language {
                                if local.registered_buffers.contains_key(&buffer.read(cx).buffer_id()) {
                                    local.register_buffer_with_language_servers(
                                        &buffer,
                                        FxHashSet::default(),
                                        LanguageServerStartMode::Automatic,
                                        cx,
                                    );
                                }
                            }
                        }

                        for buffer in buffers_with_unknown_injections {
                            buffer.update(cx, |buffer, cx| buffer.reparse(cx, false));
                        }
                    });
                }
            }
        })
    }

    fn detect_language_for_buffer(&mut self, buffer_handle: &Entity<Buffer>, cx: &mut Context<Self>) {
        // If the buffer has a language, set it and start the language server if we haven't already.
        let buffer = buffer_handle.read(cx);
        let Some(file) = buffer.file() else {
            return;
        };
        let content = buffer.as_rope();
        if let Some(language_id) = self.languages.language_for_file(file, Some(content), cx) {
            if let Some(Ok(Ok(new_language))) = self.languages.load_language(language_id).now_or_never() {
                self.set_language_for_buffer(buffer_handle, new_language, cx);
            }
        } else {
            cx.emit(LspStoreEvent::LanguageDetected { buffer: buffer_handle.clone(), new_language: None });
        }
    }

    pub(crate) fn set_language_for_buffer(
        &mut self,
        buffer_entity: &Entity<Buffer>,
        new_language: Arc<Language>,
        cx: &mut Context<Self>,
    ) {
        let buffer = buffer_entity.read(cx);
        let buffer_file = buffer.file().cloned();
        let buffer_id = buffer.buffer_id();
        let mut detached_servers = Vec::new();
        let mut detached_abs_path = None;
        let local_store = &mut self.local;
        if local_store.registered_buffers.contains_key(&buffer_id)
            && let Some(abs_path) = File::from_dyn(buffer_file.as_ref()).map(|file| file.abs_path(cx))
            && let Some(file_url) = file_path_to_lsp_url(&abs_path).log_err()
        {
            detached_servers = local_store.unregister_buffer_from_language_servers(buffer_entity, &file_url, cx);
            detached_abs_path = Some(abs_path);
        }
        buffer_entity.update(cx, |buffer, cx| {
            if buffer.language().is_none_or(|old_language| !Arc::ptr_eq(old_language, &new_language)) {
                buffer.set_language_async(Some(new_language.clone()), cx);
            }
        });

        let buffer_file = File::from_dyn(buffer_file.as_ref());

        let local = &mut self.local;
        if buffer_file.is_some() && local.registered_buffers.contains_key(&buffer_id) {
            local.register_buffer_with_language_servers(
                buffer_entity,
                FxHashSet::default(),
                LanguageServerStartMode::Automatic,
                cx,
            );
        }

        // A detached server keeps running and may legitimately re-publish for this path,
        // since publishes are applied by path with no regard for registration. So only
        // drop what it already said: clear the (path, server) diagnostics everywhere,
        // exempting servers whose workspace-diagnostics pull owns the verdict, mirroring
        // the buffer-close path. Anything a live server still asserts comes back on its
        // next publish; a verdict from a server that stopped tracking the file has no
        // other way to ever go away.
        if let Some(abs_path) = detached_abs_path
            && !detached_servers.is_empty()
        {
            let servers_to_clear = {
                let local = &self.local;
                let reattached_servers =
                    buffer_entity.update(cx, |buffer, cx| local.language_server_ids_for_buffer(buffer, cx));
                detached_servers
                    .into_iter()
                    .filter(|server_id| !reattached_servers.contains(server_id))
                    .filter(|server_id| !local.server_pulls_workspace_diagnostics(*server_id))
                    .collect::<Vec<_>>()
            };
            if let Some(lsp_data) = self.lsp_data.get_mut(&buffer_id) {
                for server_id in &servers_to_clear {
                    lsp_data.remove_server_data(*server_id);
                }
            }
            self.clear_path_diagnostics_for_servers(abs_path, servers_to_clear, |_, _, _| false, cx);
        }

        cx.emit(LspStoreEvent::LanguageDetected { buffer: buffer_entity.clone(), new_language: Some(new_language) })
    }

    pub fn buffer_store(&self) -> Entity<BufferStore> {
        self.buffer_store.clone()
    }

    pub const fn set_active_entry(&mut self, active_entry: Option<ProjectEntryId>) {
        self.active_entry = active_entry;
    }

    pub fn relevant_server_ids_for_capability_check(
        &self,
        buffer: &Entity<Buffer>,
        cx: &App,
    ) -> FxHashSet<LanguageServerId> {
        let buffer_id = buffer.read(cx).buffer_id();
        self.local.buffers_opened_in_servers.get(&buffer_id).into_iter().flatten().copied().collect()
    }

    fn notify_server_capabilities_updated(&mut self, server: &LanguageServer) {
        let server_id = server.server_id();
        self.lsp_server_capabilities.insert(server_id, server.capabilities());
        if let Some(status) = self.language_server_statuses.get_mut(&server_id) {
            status.configuration = Some(server.configuration().clone());
            status.workspace_folders = server.workspace_folders();
        }
    }

    fn refresh_document_highlights(&self, for_server: Option<LanguageServerId>, cx: &mut Context<Self>) {
        cx.emit(LspStoreEvent::RefreshDocumentHighlights { server_id: for_server });
    }

    pub(crate) fn text_document_capability_matches_for_server(
        &self,
        buffer: &Entity<Buffer>,
        server_id: LanguageServerId,
        method: &str,
        mut check: impl FnMut(AdapterServerCapabilities<'_>) -> bool,
        cx: &mut App,
    ) -> bool {
        let local = &self.local;
        buffer.update(cx, |buffer, cx| {
            let Some((adapter, server)) =
                local.language_servers_for_buffer(buffer, cx).find(|(_, server)| server.server_id() == server_id)
            else {
                return false;
            };
            text_document_capabilities_for_buffer(local, method, buffer, adapter, server).any(&mut check)
        })
    }

    fn check_if_any_relevant_text_document_server_matches<F>(
        &self,
        buffer: &Entity<Buffer>,
        method: &str,
        mut check: F,
        cx: &App,
    ) -> bool
    where
        F: FnMut(&lsp::LanguageServerName, AdapterServerCapabilities<'_>) -> bool,
    {
        let local = &self.local;
        let buffer = buffer.read(cx);
        local
            .buffers_opened_in_servers
            .get(&buffer.buffer_id())
            .into_iter()
            .flatten()
            .filter_map(|server_id| match local.language_servers.get(server_id)? {
                LanguageServerState::Running { adapter, server, .. } => Some((adapter, server)),
                _ => None,
            })
            .any(|(adapter, server)| {
                let server_name = server.name();
                text_document_capabilities_for_buffer(local, method, buffer, adapter, server)
                    .any(|capabilities| check(&server_name, capabilities))
            })
    }

    pub fn supports_range_formatting(&self, buffer: &Entity<Buffer>, cx: &App) -> bool {
        let settings = LanguageSettings::for_buffer(buffer.read(cx), cx);
        settings.formatter.as_ref().iter().any(|formatter| {
            match formatter {
                Formatter::None => false,
                Formatter::Auto => {
                    biome::supports(buffer.read(cx).language().map(AsRef::as_ref))
                        || self.check_if_any_relevant_text_document_server_matches(
                            buffer,
                            "textDocument/rangeFormatting",
                            |_, capabilities| {
                                server_capabilities_support_range_formatting(capabilities.server_capabilities)
                            },
                            cx,
                        )
                }
                Formatter::External { .. } => false,
                Formatter::LanguageServer(settings::LanguageServerFormatterSpecifier::Current) => self
                    .check_if_any_relevant_text_document_server_matches(
                        buffer,
                        "textDocument/rangeFormatting",
                        |_, capabilities| {
                            server_capabilities_support_range_formatting(capabilities.server_capabilities)
                        },
                        cx,
                    ),
                Formatter::LanguageServer(settings::LanguageServerFormatterSpecifier::Specific { name }) => self
                    .check_if_any_relevant_text_document_server_matches(
                        buffer,
                        "textDocument/rangeFormatting",
                        |server_name, capabilities| {
                            server_name.0.as_ref() == name
                                && server_capabilities_support_range_formatting(capabilities.server_capabilities)
                        },
                        cx,
                    ),
                // `FormatSelections` should only surface when a formatter can honor the
                // selected ranges. Code actions can still run as part of formatting, but
                // they operate on the whole buffer rather than the selected text.
                Formatter::CodeAction(_) => false,
            }
        })
    }

    pub fn request_lsp<R>(
        &mut self,
        buffer: Entity<Buffer>,
        server: LanguageServerToQuery,
        request: R,
        cx: &mut Context<Self>,
    ) -> Task<Result<R::Response>>
    where
        R: LspCommand,
        <R::LspRequest as Request>::Result: Send,
        <R::LspRequest as Request>::Params: Send,
    {
        let query_outcome = buffer.update(cx, |buffer, cx| {
            let mut early_response = None;
            {
                let local = &self.local;
                for (adapter, language_server) in local.language_servers_for_buffer(buffer, cx) {
                    if let LanguageServerToQuery::Other(id) = server
                        && language_server.server_id() != id
                    {
                        continue;
                    }
                    let mut applicable_capabilities = applicable_lsp_command_capabilities_for_buffer(
                        local,
                        &request,
                        buffer,
                        adapter,
                        language_server,
                    )
                    .peekable();
                    if applicable_capabilities.peek().is_some() {
                        match request.response_without_request(&mut applicable_capabilities) {
                            None => {
                                return LanguageServerQueryOutcome::Query(Arc::clone(language_server));
                            }
                            Some(response) => {
                                if early_response.is_none() {
                                    early_response = Some(response);
                                }
                            }
                        }
                    }
                    if let LanguageServerToQuery::Other(_) = server {
                        break;
                    }
                }
            }
            LanguageServerQueryOutcome::Respond(early_response.unwrap_or_default())
        });
        let language_server = match query_outcome {
            LanguageServerQueryOutcome::Query(language_server) => language_server,
            LanguageServerQueryOutcome::Respond(response) => return Task::ready(Ok(response)),
        };

        let Some(file) = File::from_dyn(buffer.read(cx).file()) else {
            return Task::ready(Ok(Default::default()));
        };

        let lsp_params = match request.to_lsp(&file.abs_path(cx), buffer.read(cx), &language_server, cx) {
            Ok(lsp_params) => lsp_params,
            Err(err) => {
                let err = err.context(format!("{} via {} failed", request.display_name(), language_server.name(),));
                let message = format!("{err:#}");
                if should_log_lsp_request_failure(&message) {
                    log::warn!("{message}");
                }
                return Task::ready(Err(err));
            }
        };

        let status = request.status();
        let request_timeout = LSP_REQUEST_TIMEOUT;

        cx.spawn(async move |this, cx| {
            let lsp_request = language_server.request::<R::LspRequest>(lsp_params, request_timeout);

            let id = lsp_request.id();
            let _cleanup = if status.is_some() {
                cx.update(|cx| {
                    this.update(cx, |this, cx| {
                        this.on_lsp_work_start(
                            language_server.server_id(),
                            ProgressToken::Number(id),
                            LanguageServerProgress {
                                is_disk_based_diagnostics_progress: false,
                                is_cancellable: false,
                                title: None,
                                message: status.clone(),
                                percentage: None,
                                last_update_at: cx.background_executor().now(),
                            },
                            cx,
                        );
                    })
                })
                .log_err();

                Some(defer(|| {
                    cx.update(|cx| {
                        this.update(cx, |this, cx| {
                            this.on_lsp_work_end(language_server.server_id(), ProgressToken::Number(id), cx);
                        })
                    })
                    .log_err();
                }))
            } else {
                None
            };

            let result = lsp_request.await.into_response();

            let response = result.map_err(|err| {
                let context = format!("{} via {} failed", request.display_name(), language_server.name());
                if should_log_lsp_response_error(&err) {
                    let message = format!("{context}: {err}");
                    if should_log_lsp_request_failure(&message) {
                        log::warn!("{message}");
                    }
                }
                err.context(context)
            })?;

            request
                .response_from_lsp(
                    response,
                    this.upgrade().context("no app context")?,
                    buffer,
                    language_server.server_id(),
                    cx.clone(),
                )
                .await
        })
    }

    fn refresh_server_tree(&mut self, cx: &mut Context<Self>) {
        let buffer_store = self.buffer_store.clone();
        let local = &mut self.local;
        let mut adapters = BTreeMap::default();
        let get_adapter = {
            let languages = local.languages.clone();
            let environment = local.environment.clone();
            let weak = local.weak.clone();
            let worktree_store = local.worktree_store.clone();
            let fs = local.fs.clone();
            move |worktree_id, cx: &mut App| {
                let worktree = worktree_store.read(cx).worktree_for_id(worktree_id, cx)?;
                Some(LocalLspAdapterDelegate::new(
                    languages.clone(),
                    &environment,
                    weak.clone(),
                    &worktree,
                    fs.clone(),
                    cx,
                ))
            }
        };

        let mut messages_to_report = Vec::new();
        let (new_tree, to_stop) = {
            let mut rebase = local.lsp_tree.rebase();
            let buffers = buffer_store
                .read(cx)
                .buffers()
                .filter_map(|buffer| {
                    let raw_buffer = buffer.read(cx);
                    if !local.registered_buffers.contains_key(&raw_buffer.buffer_id()) {
                        return None;
                    }
                    let file = File::from_dyn(raw_buffer.file()).cloned()?;
                    let language = raw_buffer.language().cloned()?;
                    Some((file, language, raw_buffer.buffer_id()))
                })
                .sorted_by_key(|(file, _, _)| Reverse(file.worktree.read(cx).is_visible()));
            for (file, language, buffer_id) in buffers {
                let worktree_id = file.worktree_id(cx);
                let Some(worktree) = local.worktree_store.read(cx).worktree_for_id(worktree_id, cx) else {
                    continue;
                };

                if let Some((_, apply)) =
                    local.reuse_existing_language_server(rebase.server_tree(), &worktree, &language.name(), cx)
                {
                    (apply)(rebase.server_tree());
                } else if let Some(lsp_delegate) =
                    adapters.entry(worktree_id).or_insert_with(|| get_adapter(worktree_id, cx)).clone()
                {
                    let delegate = Arc::new(ManifestQueryDelegate::new(worktree.read(cx).snapshot()));
                    let path = file.path().parent().map(Arc::from).unwrap_or_else(|| file.path().clone());
                    let worktree_path = ProjectPath { worktree_id, path };
                    let abs_path = file.abs_path(cx);
                    let nodes = rebase
                        .walk(worktree_path, language.name(), language.manifest(), delegate, cx)
                        .collect::<Vec<_>>();
                    for node in nodes {
                        let server_id = node.server_id_or_init(|disposition| {
                            let path = &disposition.path;
                            let workspace_folder = workspace_folder_uri(worktree.read(cx), &path.path);
                            let key = LanguageServerSeed { worktree_id, name: disposition.server_name.clone() };
                            if local.can_start_language_server(&key.name) {
                                local.language_server_ids.remove(&key);
                            }

                            let server_id = local.get_or_insert_language_server(
                                &worktree,
                                lsp_delegate.clone(),
                                disposition,
                                &language.name(),
                                LanguageServerStartMode::Automatic,
                                cx,
                            )?;
                            if let Some(state) = local.language_servers.get(&server_id)
                                && let Some(workspace_folder) = workspace_folder
                            {
                                state.add_workspace_folder(workspace_folder);
                            };
                            Some(server_id)
                        });

                        if let Some(language_server_id) = server_id {
                            messages_to_report.push(LspStoreEvent::LanguageServerRegisteredForBuffer {
                                language_server_id,
                                name: node.name(),
                                buffer_id,
                                buffer_abs_path: abs_path.to_path_buf(),
                            });
                        }
                    }
                } else {
                    continue;
                }
            }
            rebase.finish()
        };
        for message in messages_to_report {
            cx.emit(message);
        }
        local.lsp_tree = new_tree;
        for (id, _) in to_stop {
            self.stop_local_language_server(id, cx).detach();
        }
    }

    fn can_resolve_lsp_action_for_buffer(&self, buffer: &Entity<Buffer>, action: &CodeAction, cx: &mut App) -> bool {
        match &action.lsp_action {
            LspAction::Action(_) => self.text_document_capability_matches_for_server(
                buffer,
                action.server_id,
                "textDocument/codeAction",
                |capabilities| GetCodeActions::can_resolve_actions(capabilities.server_capabilities),
                cx,
            ),
            LspAction::CodeLens(_) => self.text_document_capability_matches_for_server(
                buffer,
                action.server_id,
                "textDocument/codeLens",
                |capabilities| GetCodeLens::can_resolve_lens(capabilities.server_capabilities),
                cx,
            ),
            LspAction::Command(_) => false,
        }
    }

    pub fn apply_code_action(
        &self,
        buffer_handle: Entity<Buffer>,
        mut action: CodeAction,
        push_to_history: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<ProjectTransaction>> {
        let can_resolve = self.can_resolve_lsp_action_for_buffer(&buffer_handle, &action, cx);
        let Some((_, lang_server, request_timeout)) = buffer_handle.update(cx, |buffer, cx| {
            let request_timeout = LSP_REQUEST_TIMEOUT;
            self.language_server_for_local_buffer(buffer, action.server_id, cx)
                .map(|(adapter, server)| (adapter.clone(), server.clone(), request_timeout))
        }) else {
            return Task::ready(Ok(ProjectTransaction::default()));
        };

        cx.spawn(async move |this, cx| {
            LocalLspStore::try_resolve_code_action(&lang_server, &mut action, can_resolve, request_timeout)
                .await
                .context("resolving a code action")?;
            if let Some(edit) = action.lsp_action.edit()
                && (edit.changes.is_some() || edit.document_changes.is_some())
            {
                return LocalLspStore::deserialize_workspace_edit(
                    this.upgrade().context("no app present")?,
                    edit.clone(),
                    push_to_history,
                    lang_server.clone(),
                    cx,
                )
                .await;
            }

            let Some(command) = action.lsp_action.command() else {
                return Ok(ProjectTransaction::default());
            };

            let server_capabilities = lang_server.capabilities();
            let available_commands = server_capabilities
                .execute_command_provider
                .as_ref()
                .map(|options| options.commands.as_slice())
                .unwrap_or_default();

            if !available_commands.contains(&command.command) {
                log::debug!(
                    "Skipping executeCommand for {}, not listed in language server capabilities",
                    command.command
                );
                return Ok(ProjectTransaction::default());
            }

            let request_timeout = LSP_REQUEST_TIMEOUT;

            this.update(cx, |this, _| {
                this.local.last_workspace_edits_by_language_server.remove(&lang_server.server_id());
            })?;

            let _result = lang_server
                .request::<ExecuteCommand>(
                    lsp::ExecuteCommandParams {
                        command: command.command.clone(),
                        arguments: command.arguments.clone().unwrap_or_default(),
                        ..lsp::ExecuteCommandParams::default()
                    },
                    request_timeout,
                )
                .await
                .into_response()
                .context("execute command")?;

            this.update(cx, |this, _| {
                this.local.last_workspace_edits_by_language_server.remove(&lang_server.server_id()).unwrap_or_default()
            })
        })
    }

    pub fn execute_lsp_command(
        &self,
        server_id: LanguageServerId,
        command: String,
        arguments: Vec<serde_json::Value>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<serde_json::Value>>> {
        let Some(server) = self.language_server_for_id(server_id) else {
            return Task::ready(Err(anyhow!("language server {server_id} not found")));
        };
        let available_commands = server
            .capabilities()
            .execute_command_provider
            .as_ref()
            .map(|options| options.commands.clone())
            .unwrap_or_default();
        if !available_commands.contains(&command) {
            return Task::ready(Err(anyhow!("command {command} is not advertised by the language server")));
        }
        let request_timeout = LSP_REQUEST_TIMEOUT;
        cx.background_spawn(async move {
            server
                .request::<ExecuteCommand>(
                    lsp::ExecuteCommandParams { command, arguments, ..lsp::ExecuteCommandParams::default() },
                    request_timeout,
                )
                .await
                .into_response()
        })
    }

    pub fn resolve_code_action(
        &self,
        buffer: &Entity<Buffer>,
        mut action: CodeAction,
        cx: &mut Context<Self>,
    ) -> Task<Result<CodeAction>> {
        if action.resolved {
            return Task::ready(Ok(action));
        }
        if !self.can_resolve_lsp_action_for_buffer(buffer, &action, cx) {
            action.resolved = true;
            return Task::ready(Ok(action));
        }
        let server_id = action.server_id;
        let Some(lang_server) = buffer.update(cx, |buffer, cx| {
            self.language_server_for_local_buffer(buffer, server_id, cx).map(|(_, server)| server.clone())
        }) else {
            return Task::ready(Ok(action));
        };
        let request_timeout = LSP_REQUEST_TIMEOUT;
        cx.background_spawn(async move {
            LocalLspStore::try_resolve_code_action(&lang_server, &mut action, true, request_timeout)
                .await
                .context("resolving a code action")?;
            Ok(action)
        })
    }

    pub fn apply_code_action_kind(
        &mut self,
        buffers: FxHashSet<Entity<Buffer>>,
        kind: CodeActionKind,
        push_to_history: bool,
        cx: &mut Context<Self>,
    ) -> Task<anyhow::Result<ProjectTransaction>> {
        {
            cx.spawn(async move |lsp_store, cx| {
                let buffers = buffers.into_iter().collect::<Vec<_>>();
                let result = LocalLspStore::execute_code_action_kind_locally(
                    lsp_store.clone(),
                    buffers,
                    kind,
                    push_to_history,
                    cx,
                )
                .await;
                lsp_store.update(cx, |lsp_store, _| {
                    lsp_store.update_last_formatting_failure(&result);
                })?;
                result
            })
        }
    }

    pub fn resolved_hint(&mut self, buffer_id: BufferId, id: InlayId, cx: &mut Context<Self>) -> Option<ResolvedHint> {
        let buffer = self.buffer_store.read(cx).get(buffer_id)?;

        let lsp_data = self.lsp_data.get_mut(&buffer_id)?;
        let buffer_lsp_hints = &mut lsp_data.inlay_hints;
        let hint = buffer_lsp_hints.hint_for_id(id)?.clone();
        let (server_id, resolve_data) = match &hint.resolve_state {
            ResolveState::Resolved => return Some(ResolvedHint::Resolved(hint)),
            ResolveState::Resolving => {
                return Some(ResolvedHint::Resolving(buffer_lsp_hints.hint_resolves.get(&id)?.clone()));
            }
            ResolveState::CanResolve(server_id, resolve_data)
                if !buffer.read(cx).has_edits_since(&lsp_data.buffer_version) =>
            {
                (*server_id, resolve_data.clone())
            }
            ResolveState::CanResolve(_, _) => return None,
        };

        let resolve_task = self.resolve_inlay_hint(hint, buffer, server_id, cx);
        let resolve_task = cx
            .spawn(async move |lsp_store, cx| {
                let resolved_hint = resolve_task.await;
                lsp_store
                    .update(cx, |lsp_store, _| {
                        let buffer_lsp_hints = &mut lsp_store.lsp_data.get_mut(&buffer_id)?.inlay_hints;
                        buffer_lsp_hints.hint_resolves.remove(&id);
                        let old_inlay_hint = buffer_lsp_hints.hint_for_id(id)?;
                        match resolved_hint {
                            Ok(resolved_hint) => {
                                *old_inlay_hint = resolved_hint.clone();
                                Some(resolved_hint)
                            }
                            Err(error) => {
                                old_inlay_hint.resolve_state = ResolveState::CanResolve(server_id, resolve_data);
                                log::error!("Inlay hint resolve failed: {error:#}");
                                None
                            }
                        }
                    })
                    .ok()
                    .flatten()
            })
            .shared();
        let buffer_lsp_hints = &mut self.lsp_data.get_mut(&buffer_id)?.inlay_hints;
        buffer_lsp_hints.hint_resolves.insert(id, resolve_task.clone());
        buffer_lsp_hints.hint_for_id(id)?.resolve_state = ResolveState::Resolving;
        Some(ResolvedHint::Resolving(resolve_task))
    }

    pub(crate) fn linked_edits(
        &mut self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<Range<Anchor>>>> {
        let local = &self.local;
        let Some(server_id) = buffer
            .update(cx, |buffer, cx| {
                local
                    .language_servers_for_buffer(buffer, cx)
                    .filter(|(_, server)| LinkedEditingRange::check_server_capabilities(&server.capabilities()))
                    .map(|(_, server)| LanguageServerToQuery::Other(server.server_id()))
                    .next()
            })
            .filter(|_| buffer.read(cx).language_at(position).is_some())
        else {
            return Task::ready(Ok(Vec::new()));
        };

        self.request_lsp(buffer.clone(), server_id, LinkedEditingRange { position }, cx)
    }

    pub fn on_type_format<T: ToPointUtf16>(
        &mut self,
        buffer: Entity<Buffer>,
        position: T,
        trigger: String,
        push_to_history: bool,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<Option<Transaction>>>> {
        if !self.check_if_any_relevant_text_document_server_matches(
            &buffer,
            "textDocument/onTypeFormatting",
            |_, capabilities| OnTypeFormatting::supports_on_type_formatting(&trigger, capabilities.server_capabilities),
            cx,
        ) {
            return None;
        }

        let position = {
            let buffer = buffer.read(cx);
            let position = position.to_point_utf16(buffer);
            buffer.anchor_before(position)
        };
        Some(self.on_type_format_impl(buffer, position, trigger, push_to_history, cx))
    }

    fn on_type_format_impl(
        &self,
        buffer: Entity<Buffer>,
        position: Anchor,
        trigger: String,
        push_to_history: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Transaction>>> {
        let autoindent_applied = buffer.update(cx, |buffer, _| buffer.wait_for_autoindent_applied());
        let options = buffer.update(cx, |buffer, cx| {
            lsp_command::lsp_formatting_options(LanguageSettings::for_buffer_at(buffer, position, cx).as_ref())
        });

        cx.spawn(async move |this, cx| {
            // The trigger position predates autoindent; if autoindent inserted whitespace exactly
            // there, the cursor ends up after it.
            let autoindent_edit_id = match autoindent_applied {
                Some(waiter) => waiter.await?,
                None => None,
            };
            let position = buffer.read_with(cx, |buffer, _| {
                let offset = position.to_offset(buffer);
                let offset = autoindent_edit_id
                    .and_then(|edit_id| {
                        buffer.edited_ranges_for_edit_ids::<usize>([&edit_id]).find(|range| range.start == offset)
                    })
                    .map_or(offset, |range| range.end);
                offset.to_point_utf16(buffer)
            });
            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    this.request_lsp(
                        buffer.clone(),
                        LanguageServerToQuery::FirstCapable,
                        OnTypeFormatting { position, trigger, options, push_to_history },
                        cx,
                    )
                })
            })?
            .await
        })
    }

    pub fn definitions(
        &mut self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Vec<LocationLink>>>> {
        let definitions_task = self.request_multiple_lsp_locally(buffer, GetDefinitions { position }, cx);
        cx.background_spawn(async move {
            Ok(Some(definitions_task.await.into_iter().flat_map(|(_, definitions)| definitions).dedup().collect()))
        })
    }

    pub fn declarations(
        &mut self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Vec<LocationLink>>>> {
        let declarations_task = self.request_multiple_lsp_locally(buffer, GetDeclarations { position }, cx);
        cx.background_spawn(async move {
            Ok(Some(declarations_task.await.into_iter().flat_map(|(_, declarations)| declarations).dedup().collect()))
        })
    }

    pub fn type_definitions(
        &mut self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Vec<LocationLink>>>> {
        let type_definitions_task = self.request_multiple_lsp_locally(buffer, GetTypeDefinitions { position }, cx);
        cx.background_spawn(async move {
            Ok(Some(
                type_definitions_task
                    .await
                    .into_iter()
                    .flat_map(|(_, type_definitions)| type_definitions)
                    .dedup()
                    .collect(),
            ))
        })
    }

    pub fn implementations(
        &mut self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Vec<LocationLink>>>> {
        let implementations_task = self.request_multiple_lsp_locally(buffer, GetImplementations { position }, cx);
        cx.background_spawn(async move {
            Ok(Some(
                implementations_task
                    .await
                    .into_iter()
                    .flat_map(|(_, implementations)| implementations)
                    .dedup()
                    .collect(),
            ))
        })
    }

    pub fn references(
        &mut self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Vec<Location>>>> {
        let references_task = self.request_multiple_lsp_locally(buffer, GetReferences { position }, cx);
        cx.background_spawn(async move {
            Ok(Some(references_task.await.into_iter().flat_map(|(_, references)| references).dedup().collect()))
        })
    }

    pub fn code_actions(
        &mut self,
        buffer: &Entity<Buffer>,
        range: Range<Anchor>,
        kinds: Option<Vec<CodeActionKind>>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Vec<CodeAction>>>> {
        let all_actions_task = self.request_multiple_lsp_locally(buffer, GetCodeActions { range, kinds }, cx);
        cx.background_spawn(async move {
            Ok(Some(all_actions_task.await.into_iter().flat_map(|(_, actions)| actions).collect()))
        })
    }

    #[inline(never)]
    pub fn completions(
        &self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        context: CompletionContext,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<CompletionResponse>>> {
        {
            let local = &self.local;
            let snapshot = buffer.read(cx).snapshot();
            let language = snapshot.language().cloned();

            let request = GetCompletions { position, context: context.clone() };
            let server_ids: Vec<_> = buffer.update(cx, |buffer, cx| {
                local
                    .language_servers_for_buffer(buffer, cx)
                    .filter(|(adapter, server)| {
                        lsp_command_allowed_for_buffer(local, &request, buffer, adapter, server)
                    })
                    .map(|(_, server)| server.server_id())
                    .collect()
            });

            let buffer = buffer.clone();
            let lsp_timeout = COMPLETIONS.lsp_fetch_timeout_ms;
            let lsp_timeout = if lsp_timeout > 0 { Some(Duration::from_millis(lsp_timeout)) } else { None };
            cx.spawn(async move |this,  cx| {
                let mut tasks = Vec::with_capacity(server_ids.len());
                this.update(cx, |lsp_store, cx| {
                    for server_id in server_ids {
                        let lsp_adapter = lsp_store.language_server_adapter_for_id(server_id);
                        let lsp_timeout = lsp_timeout
                            .map(|lsp_timeout| cx.background_executor().timer(lsp_timeout));
                        let mut timeout = cx.background_spawn(async move {
                            match lsp_timeout {
                                Some(lsp_timeout) => {
                                    lsp_timeout.await;
                                    true
                                },
                                None => false,
                            }
                        }).fuse();
                        let mut lsp_request = lsp_store.request_lsp(
                            buffer.clone(),
                            LanguageServerToQuery::Other(server_id),
                            GetCompletions {
                                position,
                                context: context.clone(),
                            },
                            cx,
                        ).fuse();
                        let new_task = cx.background_spawn(async move {
                            select_biased! {
                                response = lsp_request => anyhow::Ok(Some(response?)),
                                timeout_happened = timeout => {
                                    if timeout_happened {
                                        log::warn!("Fetching completions from server {server_id} timed out, timeout ms: {}", COMPLETIONS.lsp_fetch_timeout_ms);
                                        Ok(None)
                                    } else {
                                        let completions = lsp_request.await?;
                                        Ok(Some(completions))
                                    }
                                },
                            }
                        });
                        tasks.push((lsp_adapter, new_task));
                    }
                })?;

                let futures = tasks.into_iter().map(async |(lsp_adapter, task)| {
                    let completion_response = task.await.ok()??;
                    let completions = populate_labels_for_completions(
                            completion_response.completions,
                            language.clone(),
                            lsp_adapter,
                        )
                        .await;
                    Some(CompletionResponse {
                        completions,
                        display_options: CompletionDisplayOptions::default(),
                        is_incomplete: completion_response.is_incomplete,
                    })
                });

                let responses: Vec<Option<CompletionResponse>> = join_all(futures).await;

                Ok(responses.into_iter().flatten().collect())
            })
        }
    }

    pub fn resolve_completions(
        &self,
        buffer: Entity<Buffer>,
        completion_indices: Vec<usize>,
        completions: Rc<RefCell<Box<[Completion]>>>,
        cx: &mut Context<Self>,
    ) -> Task<Result<bool>> {
        let buffer_snapshot = buffer.read(cx).snapshot();
        let resolvable_servers = completion_indices
            .iter()
            .filter_map(|&completion_index| completions.borrow()[completion_index].source.server_id())
            .filter(|&server_id| {
                self.text_document_capability_matches_for_server(
                    &buffer,
                    server_id,
                    "textDocument/completion",
                    |capabilities| GetCompletions::can_resolve_completions(capabilities.server_capabilities),
                    cx,
                )
            })
            .collect::<FxHashSet<_>>();

        cx.spawn(async move |lsp_store, cx| {
            let request_timeout = LSP_REQUEST_TIMEOUT;

            let mut did_resolve = false;
            for completion_index in completion_indices {
                let server_id = {
                    let completion = &completions.borrow()[completion_index];
                    completion.source.server_id()
                };
                if let Some(server_id) = server_id {
                    if !resolvable_servers.contains(&server_id) {
                        continue;
                    }
                    let server_and_adapter = lsp_store
                        .read_with(cx, |lsp_store, _| {
                            let server = lsp_store.language_server_for_id(server_id)?;
                            let adapter = lsp_store.language_server_adapter_for_id(server.server_id())?;
                            Some((server, adapter))
                        })
                        .ok()
                        .flatten();
                    let Some((server, adapter)) = server_and_adapter else {
                        continue;
                    };

                    let resolved = Self::resolve_completion_local(
                        server,
                        completions.clone(),
                        completion_index,
                        request_timeout,
                        true,
                    )
                    .await
                    .log_err()
                    .is_some();
                    if resolved {
                        Self::regenerate_completion_labels(
                            adapter,
                            &buffer_snapshot,
                            completions.clone(),
                            completion_index,
                        )
                        .await
                        .log_err();
                        did_resolve = true;
                    }
                } else {
                    resolve_word_completion(&buffer_snapshot, &mut completions.borrow_mut()[completion_index]);
                }
            }

            Ok(did_resolve)
        })
    }

    async fn resolve_completion_local(
        server: Arc<lsp::LanguageServer>,
        completions: Rc<RefCell<Box<[Completion]>>>,
        completion_index: usize,
        request_timeout: Duration,
        can_resolve: bool,
    ) -> Result<()> {
        let server_id = server.server_id();
        if !can_resolve {
            return Ok(());
        }

        let request = {
            let completion = &completions.borrow()[completion_index];
            match &completion.source {
                CompletionSource::Lsp { lsp_completion, resolved, server_id: completion_server_id, .. } => {
                    if *resolved {
                        return Ok(());
                    }
                    anyhow::ensure!(
                        server_id == *completion_server_id,
                        "server_id mismatch, querying completion resolve for {server_id} but completion server id is {completion_server_id}"
                    );
                    server.request::<ResolveCompletionItem>(*lsp_completion.clone(), request_timeout)
                }
                CompletionSource::BufferWord { .. } | CompletionSource::Custom => {
                    return Ok(());
                }
            }
        };
        let resolved_completion = request.await.into_response().context("resolve completion")?;

        let mut completions = completions.borrow_mut();
        let completion = &mut completions[completion_index];
        if let CompletionSource::Lsp { lsp_completion, resolved, server_id: completion_server_id, .. } =
            &mut completion.source
        {
            if *resolved {
                return Ok(());
            }
            anyhow::ensure!(
                server_id == *completion_server_id,
                "server_id mismatch, applying completion resolve for {server_id} but completion server id is {completion_server_id}"
            );
            **lsp_completion = resolved_completion;
            *resolved = true;

            // We must not use any data such as sortText, filterText, insertText and textEdit to edit `Completion` since they are not supposed to change during resolve.
            // Refer: https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocument_completion
            //
            // We still re-derive new_text here as a workaround for the specific
            // VS Code TypeScript completion resolve flow that vtsls wraps:
            // https://github.com/microsoft/vscode/blob/838b48504cd9a2338e2ca9e854da9cec990c4d57/extensions/typescript-language-features/src/languageFeatures/completions.ts#L218
            //
            // Some servers (e.g. vtsls with completeFunctionCalls) update
            // insertText/textEdit during resolve to add snippet content like
            // function call parentheses.
            //
            // vtsls resolve flow:
            //   https://github.com/yioneko/vtsls/blob/fecf52324a30e72dfab1537047556076720c1a5f/packages/service/src/service/completion.ts#L228-L244
            // vtsls converter (isSnippet / insertTextFormat):
            //   https://github.com/yioneko/vtsls/blob/28e075105d7711d635ebf8aefc971bb8e1d2fe65/packages/service/src/utils/converter.ts#L149-L200
            //
            // NB: We only update the text content here, NOT the replace/insert
            // ranges on `Completion`. Those ranges were converted to anchors from
            // the original response and stay valid across buffer edits. The LSP
            // ranges in the resolved text_edit are stale when completions are
            // cached across keystrokes (see #34094).
            let resolved_new_text = lsp_completion
                .text_edit
                .as_ref()
                .map(|edit| match edit {
                    lsp::CompletionTextEdit::Edit(e) => e.new_text.clone(),
                    lsp::CompletionTextEdit::InsertAndReplace(e) => e.new_text.clone(),
                })
                .or_else(|| lsp_completion.insert_text.clone());
            if let Some(mut resolved_new_text) = resolved_new_text {
                LineEnding::normalize(&mut resolved_new_text);
                completion.new_text = resolved_new_text;
            }
        }
        Ok(())
    }

    async fn regenerate_completion_labels(
        adapter: Arc<CachedLspAdapter>,
        snapshot: &BufferSnapshot,
        completions: Rc<RefCell<Box<[Completion]>>>,
        completion_index: usize,
    ) -> Result<()> {
        let completion_item = completions.borrow()[completion_index].source.lsp_completion(true).map(Cow::into_owned);
        if let Some(lsp_documentation) =
            completion_item.as_ref().and_then(|completion_item| completion_item.documentation.clone())
        {
            let mut completions = completions.borrow_mut();
            let completion = &mut completions[completion_index];
            completion.documentation = Some(lsp_documentation.into());
        } else {
            let mut completions = completions.borrow_mut();
            let completion = &mut completions[completion_index];
            completion.documentation = Some(CompletionDocumentation::Undocumented);
        }

        let mut new_label = match completion_item {
            Some(completion_item) => {
                // Some language servers always return `detail` lazily via resolve, regardless of
                // the resolvable properties ed advertises. Regenerate labels here to handle this.
                // See: https://github.com/yioneko/vtsls/issues/213
                let language = snapshot.language();
                match language {
                    Some(language) => {
                        adapter.labels_for_completions(slice::from_ref(&completion_item), language).await?
                    }
                    None => Vec::new(),
                }
                .pop()
                .flatten()
                .unwrap_or_else(|| {
                    CodeLabel::fallback_for_completion(&completion_item, language.map(|language| language.as_ref()))
                })
            }
            None => CodeLabel::plain(completions.borrow()[completion_index].new_text.clone(), None),
        };
        ensure_uniform_list_compatible_label(&mut new_label);

        let mut completions = completions.borrow_mut();
        let completion = &mut completions[completion_index];
        completion.label = new_label;

        Ok(())
    }

    pub fn apply_additional_edits_for_completion(
        &self,
        buffer_handle: Entity<Buffer>,
        completions: Rc<RefCell<Box<[Completion]>>>,
        completion_index: usize,
        push_to_history: bool,
        all_commit_ranges: Vec<Range<language::Anchor>>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Transaction>>> {
        let request_timeout = LSP_REQUEST_TIMEOUT;

        let Some(server_id) = completions.borrow()[completion_index].source.server_id() else {
            return Task::ready(Ok(None));
        };
        let can_resolve = self.text_document_capability_matches_for_server(
            &buffer_handle,
            server_id,
            "textDocument/completion",
            |capabilities| GetCompletions::can_resolve_completions(capabilities.server_capabilities),
            cx,
        );
        let Some(server) = buffer_handle.update(cx, |buffer, cx| {
            self.language_server_for_local_buffer(buffer, server_id, cx).map(|(_, server)| server.clone())
        }) else {
            return Task::ready(Ok(None));
        };

        cx.spawn(async move |this, cx| {
            Self::resolve_completion_local(
                server.clone(),
                completions.clone(),
                completion_index,
                request_timeout,
                can_resolve,
            )
            .await
            .context("resolving completion")?;
            let completion = completions.borrow()[completion_index].clone();
            let additional_text_edits = completion
                .source
                .lsp_completion(true)
                .as_ref()
                .and_then(|lsp_completion| lsp_completion.additional_text_edits.clone());
            if let Some(edits) = additional_text_edits {
                let edits = this
                    .update(cx, |this, cx| {
                        this.local.edits_from_lsp(&buffer_handle, edits, server.server_id(), None, cx)
                    })?
                    .await?;

                buffer_handle.update(cx, |buffer, cx| {
                    buffer.finalize_last_transaction();
                    buffer.start_transaction();

                    for (range, text) in edits {
                        // Zero-width additional edits (e.g. auto-imports at file start, or
                        // rust-analyzer's ref-match `&` insertions) only overlap the primary
                        // edit when they fall strictly inside it. Touching its boundary is fine.
                        //
                        // Ref: https://github.com/zed-industries/zed/issues/26136
                        // Ref: https://github.com/zed-industries/zed/issues/56973
                        let is_insertion = range.start.cmp(&range.end, buffer).is_eq();
                        let has_overlap = if is_insertion {
                            let insert_offset = range.start.to_offset(buffer);
                            all_commit_ranges.iter().any(|commit_range| {
                                commit_range.start.to_offset(buffer) < insert_offset
                                    && insert_offset < commit_range.end.to_offset(buffer)
                            })
                        } else {
                            all_commit_ranges.iter().any(|commit_range| {
                                let start_within = commit_range.start.cmp(&range.start, buffer).is_le()
                                    && commit_range.end.cmp(&range.start, buffer).is_ge();
                                let end_within = range.start.cmp(&commit_range.end, buffer).is_le()
                                    && range.end.cmp(&commit_range.end, buffer).is_ge();
                                start_within || end_within
                            })
                        };

                        // Skip additional edits which overlap with the primary completion edit
                        // https://github.com/zed-industries/zed/pull/1871
                        if !has_overlap {
                            buffer.edit([(range, text)], None, cx);
                        }
                    }

                    let transaction = if buffer.end_transaction(cx).is_some() {
                        let transaction = buffer.finalize_last_transaction().unwrap().clone();
                        if !push_to_history {
                            buffer.forget_transaction(transaction.id);
                        }
                        Some(transaction)
                    } else {
                        None
                    };
                    Ok(transaction)
                })
            } else {
                Ok(None)
            }
        })
    }

    pub fn pull_diagnostics(
        &mut self,
        buffer: Entity<Buffer>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Vec<LspPullDiagnostics>>>> {
        let buffer_id = buffer.read(cx).buffer_id();

        let servers = buffer.update(cx, |buffer, cx| {
            self.running_language_servers_for_local_buffer(buffer, cx)
                .map(|(adapter, server)| (adapter.clone(), server.clone()))
                .collect::<Vec<_>>()
        });

        let pull_diagnostics = servers
            .into_iter()
            .flat_map(|(adapter, server)| {
                let local = &self.local;
                let server_id = server.server_id();
                let mut providers_with_identifiers = Vec::new();
                if let Some(provider) = local
                    .initial_server_capabilities
                    .get(&server_id)
                    .and_then(|capabilities| capabilities.diagnostic_provider.clone())
                {
                    providers_with_identifiers.push((None, provider));
                }
                if let Some(diagnostic_registrations) = local
                    .language_server_dynamic_registrations
                    .get(&server_id)
                    .and_then(|registrations| registrations.text_documents.get("textDocument/diagnostic"))
                {
                    for (registration_id, registration) in diagnostic_registrations {
                        if !dynamic_text_document_registration_allows_buffer(registration, buffer.read(cx), &adapter) {
                            continue;
                        }
                        let Some(provider) = registration.server_capabilities.diagnostic_provider.clone() else {
                            continue;
                        };
                        providers_with_identifiers.push((Some(registration_id.clone()), provider));
                    }
                }
                providers_with_identifiers
                    .into_iter()
                    .map(|(registration_id, dynamic_caps)| {
                        let identifier = buffer_diagnostic_identifier(&dynamic_caps);
                        let registration_id = registration_id.map(SharedString::from);
                        let result_id = self.result_id_for_buffer_pull(server_id, buffer_id, &registration_id, cx);
                        self.request_lsp(
                            buffer.clone(),
                            LanguageServerToQuery::Other(server_id),
                            GetDocumentDiagnostics { previous_result_id: result_id, registration_id, identifier },
                            cx,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();

        cx.background_spawn(async move {
            let mut responses = Vec::new();
            for diagnostics in join_all(pull_diagnostics).await {
                responses.extend(diagnostics?);
            }
            Ok(Some(responses))
        })
    }

    pub fn applicable_inlay_chunks(
        &mut self,
        buffer: &Entity<Buffer>,
        ranges: &[Range<text::Anchor>],
        cx: &mut Context<Self>,
    ) -> Vec<Range<BufferRow>> {
        let buffer_snapshot = buffer.read(cx).snapshot();
        let ranges = ranges.iter().map(|range| range.to_point(&buffer_snapshot)).collect::<Vec<_>>();

        self.latest_lsp_data(buffer, cx)
            .inlay_hints
            .applicable_chunks(ranges.as_slice())
            .map(|chunk| chunk.row_range())
            .collect()
    }

    pub fn invalidate_inlay_hints<'a>(&'a mut self, for_buffers: impl IntoIterator<Item = &'a BufferId> + 'a) {
        for buffer_id in for_buffers {
            if let Some(lsp_data) = self.lsp_data.get_mut(buffer_id) {
                lsp_data.inlay_hints.clear();
            }
        }
    }

    pub fn inlay_hints(
        &mut self,
        invalidate: InvalidationStrategy,
        buffer: Entity<Buffer>,
        ranges: Vec<Range<text::Anchor>>,
        known_chunks: Option<(clock::Global, FxHashSet<Range<BufferRow>>)>,
        cx: &mut Context<Self>,
    ) -> FxHashMap<Range<BufferRow>, Task<Result<CacheInlayHints>>> {
        let next_hint_id = self.next_hint_id.clone();
        let capability_probe =
            InlayHints { range: text::Anchor::min_max_range_for_buffer(buffer.read(cx).buffer_id()) };
        let current_servers = self.language_server_ids_for_request(&buffer, &capability_probe, cx);
        let lsp_data = self.latest_lsp_data(&buffer, cx);
        let query_version = lsp_data.buffer_version.clone();
        if let InvalidationStrategy::RefreshRequested { server_id } = invalidate {
            lsp_data.inlay_hints.invalidate_for_server_refresh(server_id);
        }
        let existing_inlay_hints = &mut lsp_data.inlay_hints;
        existing_inlay_hints.fetched_servers.retain(|server_id| current_servers.contains(server_id));
        let missing_servers =
            current_servers.difference(&existing_inlay_hints.fetched_servers).copied().collect::<FxHashSet<_>>();
        let known_chunks = known_chunks
            .filter(|(known_version, _)| !query_version.changed_since(known_version))
            .map(|(_, known_chunks)| known_chunks)
            .unwrap_or_default();

        let buffer_snapshot = buffer.read(cx).snapshot();
        let ranges = ranges.iter().map(|range| range.to_point(&buffer_snapshot)).collect::<Vec<_>>();

        let applicable_chunks = existing_inlay_hints
            .applicable_chunks(ranges.as_slice())
            .filter(|chunk| !known_chunks.contains(&chunk.row_range()))
            .collect::<Vec<_>>();
        if applicable_chunks.is_empty() {
            return FxHashMap::default();
        }

        let mut chunk_hint_tasks = FxHashMap::default();
        for chunk in applicable_chunks {
            let cached_hints = existing_inlay_hints.cached_hints(&chunk).cloned();
            let running_fetch = existing_inlay_hints.fetched_hints(&chunk).clone();
            let servers_to_query = if cached_hints.is_none() && running_fetch.is_none() {
                Some(None)
            } else if missing_servers.is_empty() {
                None
            } else {
                Some(Some(missing_servers.clone()))
            };

            let Some(servers_to_query) = servers_to_query else {
                match running_fetch {
                    Some(running_fetch) => {
                        chunk_hint_tasks.insert(chunk.row_range(), ChunkFetch::Running(running_fetch))
                    }
                    None => {
                        chunk_hint_tasks.insert(chunk.row_range(), ChunkFetch::Cached(cached_hints.unwrap_or_default()))
                    }
                };
                continue;
            };

            existing_inlay_hints.fetched_servers.extend(servers_to_query.iter().flatten().copied());
            if servers_to_query.is_none() {
                existing_inlay_hints.fetched_servers.extend(current_servers.iter().copied());
            }
            let queried_servers = match &servers_to_query {
                Some(servers) => servers.clone(),
                None => current_servers.clone(),
            };

            let next_hint_id = next_hint_id.clone();
            let buffer = buffer.clone();
            let query_version = query_version.clone();
            let range_to_query = chunk.anchor_range();
            let new_inlay_hints = cx
                .spawn(async move |lsp_store, cx| {
                    // Let the previous fetch merge its hints into the cache first, so
                    // that the chunk state read below contains its servers' hints too.
                    if let Some(running_fetch) = running_fetch {
                        running_fetch.await.ok();
                    }
                    let new_fetch_task = lsp_store.update(cx, |lsp_store, cx| {
                        lsp_store.fetch_inlay_hints(servers_to_query, &buffer, range_to_query, cx)
                    })?;
                    match new_fetch_task.await {
                        Ok(new_hints_by_server) => lsp_store
                            .update(cx, |lsp_store, cx| {
                                let lsp_data = lsp_store.latest_lsp_data(&buffer, cx);
                                // `chunk` indexes the chunks of the buffer version this fetch
                                // was started for. If the buffer changed meanwhile, the hint
                                // cache has been rebuilt for the new version and may hold fewer
                                // chunks, so the stale id must not be used to index it.
                                if lsp_data.buffer_version != query_version {
                                    return CacheInlayHints::default();
                                }
                                if new_hints_by_server.is_empty() {
                                    lsp_data.inlay_hints.invalidate_for_chunk(chunk);
                                } else {
                                    for (server_id, new_hints) in new_hints_by_server {
                                        let new_hints = new_hints
                                            .into_iter()
                                            .map(|new_hint| {
                                                (
                                                    InlayId::Hint(next_hint_id.fetch_add(1, atomic::Ordering::AcqRel)),
                                                    new_hint,
                                                )
                                            })
                                            .collect::<Vec<_>>();
                                        lsp_data.inlay_hints.insert_new_hints(chunk, server_id, new_hints);
                                    }
                                }
                                lsp_data.inlay_hints.cached_hints(&chunk).cloned().unwrap_or_default()
                            })
                            .map_err(Arc::new),
                        Err(e) => {
                            lsp_store
                                .update(cx, |lsp_store, cx| {
                                    let lsp_data = lsp_store.latest_lsp_data(&buffer, cx);
                                    if lsp_data.buffer_version == query_version {
                                        for server_id in &queried_servers {
                                            lsp_data.inlay_hints.fetched_servers.remove(server_id);
                                        }
                                    }
                                })
                                .ok();
                            Err(Arc::new(e))
                        }
                    }
                })
                .shared();

            *existing_inlay_hints.fetched_hints(&chunk) = Some(new_inlay_hints.clone());
            chunk_hint_tasks.insert(chunk.row_range(), ChunkFetch::Running(new_inlay_hints));
        }

        chunk_hint_tasks
            .into_iter()
            .map(|(row_range, chunk_fetch)| {
                let task = match chunk_fetch {
                    ChunkFetch::Cached(hints) => Task::ready(Ok(hints)),
                    ChunkFetch::Running(hints_fetch) => {
                        cx.spawn(async move |_, _| hints_fetch.await.map_err(|e| anyhow!("{e:#}")))
                    }
                };
                (row_range, task)
            })
            .collect()
    }

    fn fetch_inlay_hints(
        &mut self,
        for_servers: Option<FxHashSet<LanguageServerId>>,
        buffer: &Entity<Buffer>,
        range: Range<Anchor>,
        cx: &mut Context<Self>,
    ) -> Task<Result<FxHashMap<LanguageServerId, Vec<InlayHint>>>> {
        let request = InlayHints { range: range.clone() };
        let inlay_hints_task = self.request_filtered_lsp_locally(buffer, request, for_servers.as_ref(), cx);
        let buffer = buffer.clone();
        cx.spawn(async move |_, cx| {
            let inlay_hints = inlay_hints_task.await;
            // Response conversion can anchor hints to edits made while the request was pending.
            let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.snapshot());
            cx.background_spawn(async move {
                Ok(inlay_hints
                    .into_iter()
                    .map(|(server_id, new_hints)| {
                        (server_id, inlay_hints::hints_in_range(new_hints, &range, &buffer_snapshot))
                    })
                    .collect())
            })
            .await
        })
    }

    fn diagnostic_registration_exists(
        &self,
        server_id: LanguageServerId,
        registration_id: &Option<SharedString>,
    ) -> bool {
        let local = &self.local;
        match registration_id {
            Some(registration_id) => local
                .language_server_dynamic_registrations
                .get(&server_id)
                .and_then(|registrations| registrations.text_documents.get("textDocument/diagnostic"))
                .is_some_and(|registrations| registrations.contains_key(registration_id.as_ref())),
            None => local
                .initial_server_capabilities
                .get(&server_id)
                .is_some_and(|capabilities| capabilities.diagnostic_provider.is_some()),
        }
    }

    pub fn pull_diagnostics_for_buffer(
        &mut self,
        buffer: Entity<Buffer>,
        cx: &mut Context<Self>,
    ) -> Task<anyhow::Result<()>> {
        let mut diagnostics_task = self.pull_diagnostics(buffer.clone(), cx);
        cx.spawn(async move |lsp_store, cx| {
            let mut retriggers_left = DOCUMENT_DIAGNOSTICS_RETRIGGER_LIMIT;
            let diagnostics = loop {
                match diagnostics_task.await {
                    Ok(Some(diagnostics)) => break diagnostics,
                    Ok(None) => return Ok(()),
                    Err(error) if retriggers_left > 0 && lsp_pull_cancelled_with_retrigger(&error) => {
                        retriggers_left -= 1;
                        cx.background_executor().timer(DOCUMENT_DIAGNOSTICS_RETRIGGER_DELAY).await;
                        diagnostics_task =
                            lsp_store.update(cx, |lsp_store, cx| lsp_store.pull_diagnostics(buffer.clone(), cx))?;
                    }
                    Err(error)
                        if should_log_lsp_response_error(&error)
                            && should_log_lsp_request_failure(&format!("{error:#}")) =>
                    {
                        return Err(error).context("pulling diagnostics");
                    }
                    Err(_) => return Ok(()),
                }
            };
            lsp_store.update(cx, |lsp_store, cx| {
                let mut unchanged_buffers = FxHashMap::default();
                let server_diagnostics_updates = diagnostics
                    .into_iter()
                    .filter_map(|diagnostics_set| match diagnostics_set {
                        LspPullDiagnostics::Response { server_id, uri, diagnostics, registration_id } => {
                            Some((server_id, uri, diagnostics, registration_id))
                        }
                        LspPullDiagnostics::Default => None,
                    })
                    .filter(|(server_id, _, _, registration_id)| {
                        lsp_store.diagnostic_registration_exists(*server_id, registration_id)
                    })
                    .fold(FxHashMap::default(), |mut acc, (server_id, uri, diagnostics, new_registration_id)| {
                        let (result_id, diagnostics) = match diagnostics {
                            PulledDiagnostics::Unchanged { result_id } => {
                                unchanged_buffers
                                    .entry(new_registration_id.clone())
                                    .or_insert_with(FxHashSet::default)
                                    .insert(uri.clone());
                                (Some(result_id), Vec::new())
                            }
                            PulledDiagnostics::Changed { result_id, diagnostics } => (result_id, diagnostics),
                        };
                        let disk_based_sources = Cow::Owned(
                            lsp_store
                                .language_server_adapter_for_id(server_id)
                                .as_ref()
                                .map(|adapter| adapter.disk_based_diagnostic_sources.as_slice())
                                .unwrap_or(&[])
                                .to_vec(),
                        );
                        acc.entry(server_id)
                            .or_insert_with(FxHashMap::default)
                            .entry(new_registration_id.clone())
                            .or_insert_with(Vec::new)
                            .push(DocumentDiagnosticsUpdate {
                                server_id,
                                diagnostics: lsp::PublishDiagnosticsParams { uri, diagnostics, version: None },
                                result_id: result_id.map(SharedString::new),
                                disk_based_sources,
                                registration_id: new_registration_id,
                            });
                        acc
                    });

                for diagnostic_updates in server_diagnostics_updates.into_values() {
                    for (registration_id, diagnostic_updates) in diagnostic_updates {
                        lsp_store
                            .merge_lsp_diagnostics(
                                DiagnosticSourceKind::Pulled,
                                diagnostic_updates,
                                |document_uri, old_diagnostic, _| match old_diagnostic.source_kind {
                                    DiagnosticSourceKind::Pulled => {
                                        old_diagnostic.registration_id != registration_id
                                            || unchanged_buffers.get(&old_diagnostic.registration_id).is_some_and(
                                                |unchanged_buffers| unchanged_buffers.contains(document_uri),
                                            )
                                    }
                                    DiagnosticSourceKind::Other | DiagnosticSourceKind::Pushed => true,
                                },
                                cx,
                            )
                            .log_err();
                    }
                }
            })
        })
    }

    pub fn hover(
        &mut self,
        buffer: &Entity<Buffer>,
        position: PointUtf16,
        cx: &mut Context<Self>,
    ) -> Task<Option<Vec<Hover>>> {
        let all_actions_task = self.request_multiple_lsp_locally(buffer, GetHover { position }, cx);
        cx.background_spawn(async move {
            Some(deduplicate_hovers(
                all_actions_task
                    .await
                    .into_iter()
                    .filter_map(|(_, hover)| remove_empty_hover_blocks(hover?))
                    .collect::<Vec<Hover>>(),
            ))
        })
    }

    pub fn symbols(&self, query: &str, cx: &mut Context<Self>) -> Task<Result<Vec<Symbol>>> {
        let language_registry = self.languages.clone();

        {
            let local = &self.local;
            struct WorkspaceSymbolsResult {
                server_id: LanguageServerId,
                lsp_adapter: Arc<CachedLspAdapter>,
                worktree: WeakEntity<Worktree>,
                lsp_symbols: Vec<(String, language::SymbolKind, lsp::Location, Option<String>)>,
            }

            let mut requests = Vec::new();
            let mut requested_servers = BTreeSet::new();
            let request_timeout = LSP_REQUEST_TIMEOUT;

            for (seed, state) in &local.language_server_ids {
                let Some(worktree_handle) = self.worktree_store.read(cx).worktree_for_id(seed.worktree_id, cx) else {
                    continue;
                };

                let worktree = worktree_handle.read(cx);
                if !worktree.is_visible() {
                    continue;
                }

                if !requested_servers.insert(state.id) {
                    continue;
                }

                let (lsp_adapter, server) = match local.language_servers.get(&state.id) {
                    Some(LanguageServerState::Running { adapter, server, .. }) => (adapter.clone(), server),

                    _ => continue,
                };

                let supports_workspace_symbol_request = match server.capabilities().workspace_symbol_provider {
                    Some(OneOf::Left(supported)) => supported,
                    Some(OneOf::Right(_)) => true,
                    None => false,
                };

                if !supports_workspace_symbol_request {
                    continue;
                }

                let worktree_handle = worktree_handle.clone();
                let server_id = server.server_id();
                requests.push(
                    server
                        .request::<WorkspaceSymbolRequest>(
                            lsp::WorkspaceSymbolParams { query: query.to_string(), ..Default::default() },
                            request_timeout,
                        )
                        .map(move |response| {
                            let lsp_symbols = response
                                .into_response()
                                .context("workspace symbols request")
                                .log_err()
                                .flatten()
                                .map(|symbol_response| match symbol_response {
                                    lsp::WorkspaceSymbolResponse::Flat(flat_responses) => flat_responses
                                        .into_iter()
                                        .map(|lsp_symbol| {
                                            (
                                                lsp_symbol.name,
                                                lsp_to_symbol_kind(lsp_symbol.kind),
                                                lsp_symbol.location,
                                                lsp_symbol.container_name,
                                            )
                                        })
                                        .collect::<Vec<_>>(),
                                    lsp::WorkspaceSymbolResponse::Nested(nested_responses) => nested_responses
                                        .into_iter()
                                        .filter_map(|lsp_symbol| {
                                            let location = match lsp_symbol.location {
                                                OneOf::Left(location) => location,
                                                OneOf::Right(_) => {
                                                    log::error!(
                                                        "Unexpected: client capabilities \
                                                            forbid symbol resolutions in \
                                                            workspace.symbol.resolveSupport"
                                                    );
                                                    return None;
                                                }
                                            };
                                            Some((
                                                lsp_symbol.name,
                                                lsp_to_symbol_kind(lsp_symbol.kind),
                                                location,
                                                lsp_symbol.container_name,
                                            ))
                                        })
                                        .collect::<Vec<_>>(),
                                })
                                .unwrap_or_default();

                            WorkspaceSymbolsResult {
                                server_id,
                                lsp_adapter,
                                worktree: worktree_handle.downgrade(),
                                lsp_symbols,
                            }
                        }),
                );
            }

            cx.spawn(async move |this, cx| {
                let responses = join_all(requests).await;
                let this = match this.upgrade() {
                    Some(this) => this,
                    None => return Ok(Vec::new()),
                };

                let mut symbols = Vec::new();
                for result in responses {
                    let core_symbols = this.update(cx, |this, cx| {
                        result
                            .lsp_symbols
                            .into_iter()
                            .filter_map(|(symbol_name, symbol_kind, symbol_location, container_name)| {
                                let abs_path = symbol_location.uri.to_file_path().ok()?;
                                let source_worktree = result.worktree.upgrade()?;
                                let source_worktree_id = source_worktree.read(cx).id();

                                let path = if let Some((tree, rel_path)) =
                                    this.worktree_store.read(cx).find_worktree(&abs_path, cx)
                                {
                                    let worktree_id = tree.read(cx).id();
                                    SymbolLocation::InProject(ProjectPath { worktree_id, path: rel_path })
                                } else {
                                    SymbolLocation::OutsideProject {
                                        signature: this.symbol_signature(&abs_path),
                                        abs_path: abs_path.into(),
                                    }
                                };

                                Some(CoreSymbol {
                                    source_language_server_id: result.server_id,
                                    language_server_name: result.lsp_adapter.name.clone(),
                                    source_worktree_id,
                                    path,
                                    kind: symbol_kind,
                                    name: collapse_newlines(&symbol_name, "↵ "),
                                    range: range_from_lsp(symbol_location.range),
                                    container_name: container_name.map(|c| collapse_newlines(&c, "↵ ")),
                                })
                            })
                            .collect::<Vec<_>>()
                    });

                    populate_labels_for_symbols(
                        core_symbols,
                        &language_registry,
                        Some(result.lsp_adapter),
                        &mut symbols,
                    )
                    .await;
                }

                Ok(symbols)
            })
        }
    }

    pub fn diagnostic_summary(&self, include_ignored: bool, cx: &App) -> DiagnosticSummary {
        let mut summary = DiagnosticSummary::default();
        for (_, _, path_summary) in self.diagnostic_summaries(include_ignored, cx) {
            summary.error_count += path_summary.error_count;
            summary.warning_count += path_summary.warning_count;
        }
        summary
    }

    /// Returns the diagnostic summary for a specific project path.
    pub fn diagnostic_summary_for_path(&self, project_path: &ProjectPath, _: &App) -> DiagnosticSummary {
        if let Some(summaries) =
            self.diagnostic_summaries.get(&project_path.worktree_id).and_then(|map| map.get(&project_path.path))
        {
            let (error_count, warning_count) =
                summaries.iter().fold((0, 0), |(error_count, warning_count), (_language_server_id, summary)| {
                    (error_count + summary.error_count, warning_count + summary.warning_count)
                });

            DiagnosticSummary { error_count, warning_count }
        } else {
            DiagnosticSummary::default()
        }
    }

    pub fn diagnostic_summaries<'a>(
        &'a self,
        include_ignored: bool,
        cx: &'a App,
    ) -> impl Iterator<Item = (ProjectPath, LanguageServerId, DiagnosticSummary)> + 'a {
        self.worktree_store
            .read(cx)
            .visible_worktrees(cx)
            .filter_map(|worktree| {
                let worktree = worktree.read(cx);
                Some((worktree, self.diagnostic_summaries.get(&worktree.id())?))
            })
            .flat_map(move |(worktree, summaries)| {
                let worktree_id = worktree.id();
                summaries
                    .iter()
                    .filter(move |(path, _)| {
                        include_ignored || worktree.entry_for_path(path.as_ref()).is_some_and(|entry| !entry.is_ignored)
                    })
                    .flat_map(move |(path, summaries)| {
                        summaries.iter().map(move |(server_id, summary)| {
                            (ProjectPath { worktree_id, path: path.clone() }, *server_id, *summary)
                        })
                    })
            })
    }

    pub fn on_buffer_edited(&mut self, buffer: Entity<Buffer>, cx: &mut Context<Self>) -> Option<()> {
        let language_servers: Vec<_> = buffer.update(cx, |buffer, cx| {
            Some(self.local.language_servers_for_buffer(buffer, cx).map(|i| i.1.clone()).collect())
        })?;

        let buffer = buffer.read(cx);
        let file = File::from_dyn(buffer.file())?;
        let abs_path = file.abs_path(cx);
        let uri = lsp::Uri::from_file_path(&abs_path)
            .ok()
            .with_context(|| format!("Failed to convert path to URI: {}", abs_path.display()))
            .log_err()?;
        let next_snapshot = buffer.text_snapshot();
        let line_ending = next_snapshot.line_ending();

        for language_server in language_servers {
            let language_server = language_server;

            let buffer_snapshots = self
                .local
                .buffer_snapshots
                .get_mut(&buffer.buffer_id())
                .and_then(|m| m.get_mut(&language_server.server_id()))?;
            let previous_snapshot = buffer_snapshots.last()?;

            // If the line ending differs from what this server was last sent, the LF-normalized
            // rope is byte-identical so `edits_since` yields no diffs. We must resync the whole
            // document, otherwise the server keeps the stale line endings indefinitely.
            let line_ending_changed = line_ending != previous_snapshot.snapshot.line_ending();

            let build_full_change = || {
                vec![lsp::TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: next_snapshot.text_with_line_endings(),
                }]
            };

            let build_incremental_change = || {
                buffer
                    .edits_since::<Dimensions<PointUtf16, usize>>(previous_snapshot.snapshot.version())
                    .map(|edit| {
                        let edit_start = edit.new.start.0;
                        let edit_end = edit_start + (edit.old.end.0 - edit.old.start.0);
                        let new_text = next_snapshot.text_for_range(edit.new.start.1..edit.new.end.1).collect();
                        lsp::TextDocumentContentChangeEvent {
                            range: Some(lsp::Range::new(point_to_lsp(edit_start), point_to_lsp(edit_end))),
                            range_length: None,
                            text: line_ending.apply(new_text),
                        }
                    })
                    .collect()
            };

            let document_sync_kind =
                language_server.capabilities().text_document_sync.as_ref().and_then(|sync| match sync {
                    lsp::TextDocumentSyncCapability::Kind(kind) => Some(*kind),
                    lsp::TextDocumentSyncCapability::Options(options) => options.change,
                });

            let build_change = || {
                if line_ending_changed { build_full_change() } else { build_incremental_change() }
            };

            let content_changes: Vec<_> = match document_sync_kind {
                Some(lsp::TextDocumentSyncKind::FULL) => build_full_change(),
                Some(lsp::TextDocumentSyncKind::INCREMENTAL) => build_change(),
                _ => {
                    continue;
                }
            };

            let next_version = previous_snapshot.version + 1;
            buffer_snapshots.push(LspBufferSnapshot { version: next_version, snapshot: next_snapshot.clone() });

            language_server
                .notify::<DidChangeTextDocument>(lsp::DidChangeTextDocumentParams {
                    text_document: lsp::VersionedTextDocumentIdentifier::new(uri.clone(), next_version),
                    content_changes,
                })
                .ok();
            self.pull_workspace_diagnostics(language_server.server_id());
        }

        None
    }

    pub fn on_buffer_saved(&mut self, buffer: Entity<Buffer>, cx: &mut Context<Self>) -> Option<()> {
        let file = File::from_dyn(buffer.read(cx).file())?;
        let worktree_id = file.worktree_id(cx);
        let abs_path = file.abs_path(cx);
        let text_document = lsp::TextDocumentIdentifier { uri: file_path_to_lsp_url(&abs_path).log_err()? };
        let local = &self.local;

        for server in local.language_servers_for_worktree(worktree_id) {
            if let Some(include_text) = include_text(server.as_ref()) {
                let text = if include_text { Some(buffer.read(cx).text()) } else { None };
                server
                    .notify::<DidSaveTextDocument>(lsp::DidSaveTextDocumentParams {
                        text_document: text_document.clone(),
                        text,
                    })
                    .ok();
            }
        }

        let language_servers = buffer.update(cx, |buffer, cx| local.language_server_ids_for_buffer(buffer, cx));
        for language_server_id in language_servers {
            self.simulate_disk_based_diagnostics_events_if_needed(language_server_id, cx);
        }

        None
    }

    async fn refresh_workspace_configurations(lsp_store: &WeakEntity<Self>, cx: &mut AsyncApp) {
        async move {
            let mut refreshed_servers = FxHashSet::default();
            let servers = lsp_store
                .update(cx, |lsp_store, cx| {
                    let local = &lsp_store.local;

                    let servers = local
                        .language_server_ids
                        .iter()
                        .filter_map(|(seed, state)| {
                            let worktree = lsp_store.worktree_store.read(cx).worktree_for_id(seed.worktree_id, cx);
                            let delegate: Arc<dyn LspAdapterDelegate> = worktree.map(|worktree| {
                                LocalLspAdapterDelegate::new(
                                    local.languages.clone(),
                                    &local.environment,
                                    cx.weak_entity(),
                                    &worktree,
                                    local.fs.clone(),
                                    cx,
                                )
                            })?;
                            let server_id = state.id;

                            let states = local.language_servers.get(&server_id)?;

                            match states {
                                LanguageServerState::Starting { .. } => None,
                                LanguageServerState::Running { adapter, server, .. } => {
                                    let adapter = adapter.clone();
                                    let server = server.clone();
                                    refreshed_servers.insert(server.name());
                                    Some(cx.spawn(async move |_, cx| {
                                        let settings = LocalLspStore::workspace_configuration_for_adapter(
                                            adapter.adapter.clone(),
                                            &delegate,
                                            None,
                                            cx,
                                        )
                                        .await
                                        .ok()?;
                                        server
                                            .notify::<DidChangeConfiguration>(lsp::DidChangeConfigurationParams {
                                                settings,
                                            })
                                            .ok()?;
                                        Some(())
                                    }))
                                }
                            }
                        })
                        .collect::<Vec<_>>();

                    Some(servers)
                })
                .ok()
                .flatten()?;

            log::debug!("Refreshing workspace configurations for servers {refreshed_servers:?}");
            // A server may stop while its workspace configuration is being refreshed.
            let _: Vec<Option<()>> = join_all(servers).await;

            Some(())
        }
        .await;
    }

    fn maintain_workspace_config(
        mut external_refresh_requests: watch::Receiver<()>,
        cx: &Context<Self>,
    ) -> Task<Result<()>> {
        // Multiple things can happen when workspace settings change:
        // - We might shut down a language server if it's no longer enabled for a given language (and there are no buffers using it otherwise).
        // - We might also shut it down when the workspace configuration of all of the users of a given language server converges onto that of the other.
        // - In the same vein, we might also decide to start a new language server if the workspace configuration *diverges* from the other.
        // - In the easiest case (where we're not wrangling the lifetime of a language server anyhow), if none of the roots of a single language server diverge in their configuration,
        // but it is still different to what we had before, we're gonna send out a workspace configuration update.
        //
        // Settings-store changes reach this loop via `on_settings_changed` -> `request_workspace_config_refresh`,
        // which writes to `external_refresh_requests`. Observing `SettingsStore` here as well would cause every
        // settings change to drive the loop twice and emit duplicate `workspace/didChangeConfiguration` notifications.
        cx.spawn(async move |this, cx| {
            // Refresh once up front, then on every request.
            let mut initial = true;
            while mem::take(&mut initial) || external_refresh_requests.changed().await.is_ok() {
                this.update(cx, |this, cx| {
                    this.refresh_server_tree(cx);
                })
                .ok();

                Self::refresh_workspace_configurations(&this, cx).await;
            }

            anyhow::Ok(())
        })
    }

    pub fn running_language_servers_for_local_buffer<'a>(
        &'a self,
        buffer: &Buffer,
        cx: &mut App,
    ) -> impl Iterator<Item = (&'a Arc<CachedLspAdapter>, &'a Arc<LanguageServer>)> {
        let local = &self.local;
        let language_server_ids = local.language_server_ids_for_buffer(buffer, cx);

        language_server_ids.into_iter().filter_map(move |server_id| match local.language_servers.get(&server_id)? {
            LanguageServerState::Running { adapter, server, .. } => Some((adapter, server)),
            _ => None,
        })
    }

    pub fn language_server_ids_for_opened_buffer(&self, buffer_id: BufferId) -> Option<&FxHashSet<LanguageServerId>> {
        self.local.buffers_opened_in_servers.get(&buffer_id)
    }

    pub fn language_server_for_local_buffer<'a>(
        &'a self,
        buffer: &'a Buffer,
        server_id: LanguageServerId,
        cx: &'a mut App,
    ) -> Option<(&'a Arc<CachedLspAdapter>, &'a Arc<LanguageServer>)> {
        self.local.language_servers_for_buffer(buffer, cx).find(|(_, s)| s.server_id() == server_id)
    }

    /// Makes the edits that the language servers want for the file moves in `edit`.
    pub(crate) async fn will_move_files(
        this: &Entity<Self>,
        edit: &lsp::WorkspaceEdit,
        push_to_history: bool,
        cx: &AsyncApp,
    ) -> ProjectTransaction {
        let mut transaction = ProjectTransaction::default();
        for (from, to) in file_moves(edit) {
            let (worktree, fs) = this.read_with(cx, |this, cx| {
                (this.worktree_store.read(cx).find_worktree(&from, cx), this.local.fs.clone())
            });
            let Some(worktree_id) = worktree.map(|(worktree, _)| worktree.read_with(cx, |worktree, _| worktree.id()))
            else {
                continue;
            };
            let is_dir = fs.is_dir(&from).await;
            let edits =
                Self::will_rename_entry(this.downgrade(), worktree_id, &from, &to, is_dir, push_to_history, cx.clone());
            transaction.0.extend(edits.await.0);
        }
        transaction
    }

    /// Moves a file, or a folder, with the buffers open on it.
    pub(crate) async fn move_file(
        this: &Entity<Self>,
        source_abs_path: &Path,
        target_abs_path: &Path,
        options: fs::RenameOptions,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        let fs = this.read_with(cx, |this, _| this.local.fs.clone());
        // An LSP "rename symbol" can also rename the file, with the text edit
        // applied only to the in-memory buffer. Persist it before renaming, or
        // fs.rename moves the stale on-disk content and the files' contents swap.
        let dirty_buffer = this.update(cx, |this, cx| {
            let project_path = this.worktree_store().read(cx).project_path_for_absolute_path(source_abs_path, cx)?;
            let buffer = this.buffer_store().read(cx).get_by_path(&project_path)?;
            buffer.read(cx).is_dirty().then_some(buffer)
        });
        if let Some(buffer) = dirty_buffer {
            this.update(cx, |this, cx| {
                this.buffer_store().update(cx, |buffer_store, cx| buffer_store.save_buffer(buffer, cx))
            })
            .await?;
        }

        fs.rename(source_abs_path, target_abs_path, options).await?;

        // Preserve the entry id across the rename so an open buffer follows it
        // to the new path, instead of being stranded at the old path when the
        // filesystem watcher reports the deletion before the creation. Only a
        // rename within one worktree can do this; anything else falls back to
        // the watcher.
        let refresh = this.update(cx, |this, cx| {
            let (source_worktree, source_rel_path) =
                this.worktree_store().read(cx).find_worktree(source_abs_path, cx)?;
            let (target_worktree, target_rel_path) =
                this.worktree_store().read(cx).find_worktree(target_abs_path, cx)?;
            if source_worktree != target_worktree {
                return None;
            }
            target_worktree
                .update(cx, |worktree, cx| Some(worktree.refresh_entry(target_rel_path, Some(source_rel_path), cx)))
        });
        if let Some(refresh) = refresh {
            refresh.await?;
        }
        Ok(())
    }

    pub(crate) fn language_server_capable_of_lsp_request<R: LspCommand>(
        &self,
        buffer: &Entity<Buffer>,
        server_id: LanguageServerId,
        request: &R,
        cx: &mut App,
    ) -> bool {
        self.text_document_capability_matches_for_server(
            buffer,
            server_id,
            <R::LspRequest as Request>::METHOD,
            |capabilities| request.check_capabilities(capabilities),
            cx,
        )
    }

    fn remove_worktree(&mut self, id_to_remove: WorktreeId, cx: &mut Context<Self>) {
        self.diagnostic_summaries.remove(&id_to_remove);
        {
            let local = &mut self.local;
            let to_remove = local.remove_worktree(id_to_remove, cx);
            for server in to_remove {
                self.language_server_statuses.remove(&server);
                self.cleanup_lsp_data(server);
            }
        }
    }

    fn invalidate_diagnostic_summaries_for_removed_entries(
        &mut self,
        worktree_id: WorktreeId,
        changes: &UpdatedEntriesSet,
        cx: &mut Context<Self>,
    ) {
        // A removed path takes its stored diagnostics with it, or reopening a file
        // recreated at the same path replays them from the worktree store via
        // initialize_buffer, showing verdicts about content that no longer exists.
        if let Some(diagnostics_for_tree) = self.local.diagnostics.get_mut(&worktree_id) {
            for (path, _, _) in changes.iter().filter(|(_, _, change)| *change == PathChange::Removed) {
                diagnostics_for_tree.remove(path);
            }
        }

        let Some(summaries_for_tree) = self.diagnostic_summaries.get_mut(&worktree_id) else {
            return;
        };

        let mut cleared_paths: Vec<ProjectPath> = Vec::new();
        let mut cleared_server_ids: FxHashSet<LanguageServerId> = FxHashSet::default();

        for (path, _, _) in changes.iter().filter(|(_, _, change)| *change == PathChange::Removed) {
            if let Some(summaries_by_server_id) = summaries_for_tree.remove(path) {
                for server_id in summaries_by_server_id.keys() {
                    cleared_server_ids.insert(*server_id);
                }
                cleared_paths.push(ProjectPath { worktree_id, path: path.clone() });
            }
        }

        if !cleared_paths.is_empty() {
            for server_id in cleared_server_ids {
                cx.emit(LspStoreEvent::DiagnosticsUpdated { server_id, paths: cleared_paths.clone() });
            }
        }
    }

    // A path's diagnostics are dropped per server, through the same merge machinery that
    // applies them: buffer sets, worktree diagnostics, summaries and the DiagnosticsUpdated
    // event all follow from one call.
    fn clear_path_diagnostics_for_servers(
        &mut self,
        abs_path: PathBuf,
        server_ids: Vec<LanguageServerId>,
        retain_diagnostic: impl Fn(&lsp::Uri, &Diagnostic, &App) -> bool + Clone,
        cx: &mut Context<Self>,
    ) {
        if server_ids.is_empty() {
            return;
        }
        let diagnostic_updates = server_ids
            .into_iter()
            .map(|server_id| DocumentDiagnosticsUpdate {
                diagnostics: DocumentDiagnostics {
                    document_abs_path: abs_path.clone(),
                    version: None,
                    diagnostics: Vec::new(),
                },
                result_id: None,
                registration_id: None,
                server_id,
                disk_based_sources: Cow::Borrowed(&[]),
            })
            .collect::<Vec<_>>();
        self.merge_diagnostic_entries(diagnostic_updates, retain_diagnostic, cx)
            .context("clearing path diagnostics")
            .log_err();
    }

    pub fn merge_diagnostic_entries(
        &mut self,
        diagnostic_updates: Vec<DocumentDiagnosticsUpdate<'_, DocumentDiagnostics>>,
        merge: impl Fn(&lsp::Uri, &Diagnostic, &App) -> bool + Clone,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let mut updated_diagnostics_paths = FxHashMap::default();
        for mut update in diagnostic_updates {
            let abs_path = &update.diagnostics.document_abs_path;
            let server_id = update.server_id;
            let Some((worktree, relative_path)) = self.worktree_store.read(cx).find_worktree(abs_path, cx) else {
                log::warn!("skipping diagnostics update, no worktree found for path {abs_path:?}");
                continue;
            };

            let worktree_id = worktree.read(cx).id();
            let project_path = ProjectPath { worktree_id, path: relative_path };

            let document_uri = lsp::Uri::from_file_path(abs_path)
                .map_err(|()| anyhow!("Failed to convert buffer path {abs_path:?} to lsp Uri"))?;
            if let Some(buffer_handle) = self.buffer_store.read(cx).get_by_path(&project_path) {
                let snapshot = buffer_handle.read(cx).snapshot();
                let buffer = buffer_handle.read(cx);
                let reused_diagnostics = buffer
                    .buffer_diagnostics(Some(server_id))
                    .iter()
                    .filter(|v| merge(&document_uri, &v.diagnostic, cx))
                    .map(|v| {
                        (*v).clone().map_coordinates(|range| {
                            Unclipped(range.start.to_point_utf16(&snapshot))
                                ..Unclipped(range.end.to_point_utf16(&snapshot))
                        })
                    })
                    .collect::<Vec<_>>();

                self.local.update_buffer_diagnostics(
                    &buffer_handle,
                    server_id,
                    Some(update.registration_id),
                    update.result_id,
                    update.diagnostics.version,
                    update.diagnostics.diagnostics.clone(),
                    reused_diagnostics.clone(),
                    cx,
                )?;

                update.diagnostics.diagnostics.extend(reused_diagnostics);
            } else {
                let local = &self.local;
                let reused_diagnostics = local
                    .diagnostics
                    .get(&worktree_id)
                    .and_then(|diagnostics_for_tree| diagnostics_for_tree.get(&project_path.path))
                    .and_then(|diagnostics_by_server_id| {
                        diagnostics_by_server_id
                            .binary_search_by_key(&server_id, |e| e.0)
                            .ok()
                            .map(|ix| &diagnostics_by_server_id[ix].1)
                    })
                    .into_iter()
                    .flatten()
                    .filter(|v| merge(&document_uri, &v.diagnostic, cx));

                update.diagnostics.diagnostics.extend(reused_diagnostics.cloned());
            }

            let updated = worktree.update(cx, |worktree, cx| {
                self.update_worktree_diagnostics(
                    worktree.id(),
                    server_id,
                    project_path.path.clone(),
                    update.diagnostics.diagnostics,
                    cx,
                )
            });
            if updated {
                updated_diagnostics_paths.entry(server_id).or_insert_with(Vec::new).push(project_path);
            }
        }

        for (server_id, paths) in updated_diagnostics_paths {
            cx.emit(LspStoreEvent::DiagnosticsUpdated { server_id, paths });
        }
        Ok(())
    }

    fn update_worktree_diagnostics(
        &mut self,
        worktree_id: WorktreeId,
        server_id: LanguageServerId,
        path_in_worktree: Arc<RelPath>,
        diagnostics: Vec<DiagnosticEntry<Unclipped<PointUtf16>>>,
        _: &mut Context<Worktree>,
    ) -> bool {
        let local = &mut self.local;

        let summaries_for_tree = self.diagnostic_summaries.entry(worktree_id).or_default();
        let diagnostics_for_tree = local.diagnostics.entry(worktree_id).or_default();
        let summaries_by_server_id = summaries_for_tree.entry(path_in_worktree.clone()).or_default();

        let old_summary = summaries_by_server_id.remove(&server_id).unwrap_or_default();

        let new_summary = DiagnosticSummary::new(&diagnostics);
        if diagnostics.is_empty() {
            if let Some(diagnostics_by_server_id) = diagnostics_for_tree.get_mut(&path_in_worktree) {
                if let Ok(ix) = diagnostics_by_server_id.binary_search_by_key(&server_id, |e| e.0) {
                    diagnostics_by_server_id.remove(ix);
                }
                if diagnostics_by_server_id.is_empty() {
                    diagnostics_for_tree.remove(&path_in_worktree);
                }
            }
        } else {
            summaries_by_server_id.insert(server_id, new_summary);
            let diagnostics_by_server_id = diagnostics_for_tree.entry(path_in_worktree.clone()).or_default();
            match diagnostics_by_server_id.binary_search_by_key(&server_id, |e| e.0) {
                Ok(ix) => {
                    diagnostics_by_server_id[ix] = (server_id, diagnostics);
                }
                Err(ix) => {
                    diagnostics_by_server_id.insert(ix, (server_id, diagnostics));
                }
            }
        }

        !old_summary.is_empty() || !new_summary.is_empty()
    }

    pub fn open_buffer_for_symbol(&mut self, symbol: &Symbol, cx: &mut Context<Self>) -> Task<Result<Entity<Buffer>>> {
        {
            let local = &self.local;
            let is_valid = local.language_server_ids.iter().any(|(seed, state)| {
                seed.worktree_id == symbol.source_worktree_id
                    && state.id == symbol.source_language_server_id
                    && symbol.language_server_name == seed.name
            });
            if !is_valid {
                return Task::ready(Err(anyhow!("language server for worktree and language not found")));
            };

            let symbol_abs_path = match &symbol.path {
                SymbolLocation::InProject(project_path) => {
                    self.worktree_store.read(cx).absolutize(project_path, cx).context("no such worktree")
                }
                SymbolLocation::OutsideProject { abs_path, signature: _ } => Ok(abs_path.to_path_buf()),
            };
            let symbol_abs_path = match symbol_abs_path {
                Ok(abs_path) => abs_path,
                Err(err) => return Task::ready(Err(err)),
            };
            let symbol_uri = if let Ok(uri) = lsp::Uri::from_file_path(symbol_abs_path) {
                uri
            } else {
                return Task::ready(Err(anyhow!("invalid symbol path")));
            };

            self.open_local_buffer_via_lsp(symbol_uri, symbol.source_language_server_id, cx)
        }
    }

    pub(crate) fn open_local_buffer_via_lsp(
        &self,
        abs_path: lsp::Uri,
        language_server_id: LanguageServerId,
        cx: &Context<Self>,
    ) -> Task<Result<Entity<Buffer>>> {
        cx.spawn(async move |lsp_store, cx| {
            let abs_path = abs_path.to_file_path().map_err(|()| anyhow!("can't convert URI to path"))?;
            let worktree = find_worktree_for_lsp_path(&lsp_store, &abs_path, cx).await?;
            let (worktree, relative_path) = if let Some((worktree, relative_path)) = worktree {
                (worktree, relative_path)
            } else {
                let worktree = lsp_store
                    .update(cx, |lsp_store, cx| {
                        lsp_store
                            .worktree_store
                            .update(cx, |worktree_store, cx| worktree_store.create_worktree(&abs_path, false, cx))
                    })?
                    .await?;
                let worktree_root = worktree.read_with(cx, |worktree, _| worktree.abs_path());
                {
                    lsp_store
                        .update(cx, |lsp_store, cx| {
                            let local = &mut lsp_store.local;
                            local.register_language_server_for_invisible_worktree(&worktree, language_server_id, cx)
                        })
                        .ok();
                }
                let relative_path = RelPath::new(abs_path.strip_prefix(worktree_root)?)?.into_arc();
                (worktree, relative_path)
            };
            let project_path =
                ProjectPath { worktree_id: worktree.read_with(cx, |worktree, _| worktree.id()), path: relative_path };
            lsp_store
                .update(cx, |lsp_store, cx| {
                    lsp_store.buffer_store().update(cx, |buffer_store, cx| buffer_store.open_buffer(project_path, cx))
                })?
                .await
        })
    }

    fn language_server_ids_for_request<R>(
        &self,
        buffer: &Entity<Buffer>,
        request: &R,
        cx: &mut App,
    ) -> FxHashSet<LanguageServerId>
    where
        R: LspCommand,
    {
        let local = &self.local;
        let buffer_id = buffer.read(cx).buffer_id();
        buffer.update(cx, |buffer, cx| {
            local
                .language_servers_for_buffer(buffer, cx)
                .filter(|(adapter, server)| lsp_command_allowed_for_buffer(local, request, buffer, adapter, server))
                .map(|(_, server)| server.server_id())
                .filter(|server_id| {
                    local.buffers_opened_in_servers.get(&buffer_id).is_some_and(|servers| servers.contains(server_id))
                })
                .collect()
        })
    }

    fn request_multiple_lsp_locally<R>(
        &mut self,
        buffer: &Entity<Buffer>,
        request: R,
        cx: &mut Context<Self>,
    ) -> Task<Vec<(LanguageServerId, R::Response)>>
    where
        R: LspCommand + Clone,
        <R::LspRequest as Request>::Result: Send,
        <R::LspRequest as Request>::Params: Send,
    {
        self.request_filtered_lsp_locally(buffer, request, None, cx)
    }

    fn request_filtered_lsp_locally<R>(
        &mut self,
        buffer: &Entity<Buffer>,
        request: R,
        only_servers: Option<&FxHashSet<LanguageServerId>>,
        cx: &mut Context<Self>,
    ) -> Task<Vec<(LanguageServerId, R::Response)>>
    where
        R: LspCommand + Clone,
        <R::LspRequest as Request>::Result: Send,
        <R::LspRequest as Request>::Params: Send,
    {
        let local = &self.local;

        let server_ids = buffer.update(cx, |buffer, cx| {
            local
                .language_servers_for_buffer(buffer, cx)
                .filter(|(adapter, server)| lsp_command_allowed_for_buffer(local, &request, buffer, adapter, server))
                .map(|(_, server)| server.server_id())
                .filter(|server_id| only_servers.is_none_or(|only_servers| only_servers.contains(server_id)))
                .filter(|server_id| {
                    let local = &self.local;
                    local
                        .buffers_opened_in_servers
                        .get(&buffer.buffer_id())
                        .is_some_and(|servers| servers.contains(server_id))
                })
                .collect::<Vec<_>>()
        });

        let mut response_results = server_ids
            .into_iter()
            .map(|server_id| {
                let task =
                    self.request_lsp(buffer.clone(), LanguageServerToQuery::Other(server_id), request.clone(), cx);
                async move { (server_id, task.await) }
            })
            .collect::<FuturesUnordered<_>>();

        cx.background_spawn(async move {
            let mut responses = Vec::with_capacity(response_results.len());
            while let Some((server_id, response_result)) = response_results.next().await {
                match response_result {
                    Ok(response) => responses.push((server_id, response)),
                    // rust-analyzer likes to error with this when its still loading up
                    Err(e)
                        if !should_log_lsp_response_error(&e) || !should_log_lsp_request_failure(&format!("{e:#}")) => {
                    }
                    Err(e) => log::error!("Error handling response for request {request:?}: {e:#}"),
                }
            }
            responses
        })
    }

    pub fn disk_based_diagnostics_started(&mut self, language_server_id: LanguageServerId, cx: &mut Context<Self>) {
        if let Some(language_server_status) = self.language_server_statuses.get_mut(&language_server_id) {
            language_server_status.has_pending_diagnostic_updates = true;
        }

        cx.emit(LspStoreEvent::DiskBasedDiagnosticsStarted { language_server_id });
    }

    pub fn disk_based_diagnostics_finished(&mut self, language_server_id: LanguageServerId, cx: &mut Context<Self>) {
        if let Some(language_server_status) = self.language_server_statuses.get_mut(&language_server_id) {
            language_server_status.has_pending_diagnostic_updates = false;
        }

        cx.emit(LspStoreEvent::DiskBasedDiagnosticsFinished { language_server_id });
    }

    // After saving a buffer using a language server that doesn't provide a disk-based progress token,
    // kick off a timer that will reset every time the buffer is saved. If the timer eventually fires,
    // simulate disk-based diagnostics being finished so that other pieces of UI (e.g., project
    // diagnostics view, diagnostic status bar) can update. We don't emit an event right away because
    // the language server might take some time to publish diagnostics.
    fn simulate_disk_based_diagnostics_events_if_needed(
        &mut self,
        language_server_id: LanguageServerId,
        cx: &mut Context<Self>,
    ) {
        const DISK_BASED_DIAGNOSTICS_DEBOUNCE: Duration = Duration::from_secs(1);

        let Some(LanguageServerState::Running { simulate_disk_based_diagnostics_completion, adapter, .. }) =
            self.local.language_servers.get_mut(&language_server_id)
        else {
            return;
        };

        if adapter.disk_based_diagnostics_progress_token.is_some() {
            return;
        }

        let prev_task = simulate_disk_based_diagnostics_completion.replace(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DISK_BASED_DIAGNOSTICS_DEBOUNCE).await;

            this.update(cx, |this, cx| {
                this.disk_based_diagnostics_finished(language_server_id, cx);

                if let Some(LanguageServerState::Running { simulate_disk_based_diagnostics_completion, .. }) =
                    this.local.language_servers.get_mut(&language_server_id)
                {
                    *simulate_disk_based_diagnostics_completion = None;
                }
            })
            .ok();
        }));

        if prev_task.is_none() {
            self.disk_based_diagnostics_started(language_server_id, cx);
        }
    }

    pub fn language_server_statuses(
        &self,
    ) -> impl DoubleEndedIterator<Item = (LanguageServerId, &LanguageServerStatus)> {
        self.language_server_statuses.iter().map(|(key, value)| (*key, value))
    }

    fn should_forward_untagged_binary_status(&self, server_name: &LanguageServerName) -> bool {
        {
            let local = &self.local;
            local.language_server_ids.keys().any(|seed| &seed.name == server_name)
                || self.language_server_statuses.values().any(|status| &status.name == server_name)
        }
    }

    pub(super) fn did_rename_entry(&self, worktree_id: WorktreeId, old_path: &Path, new_path: &Path, is_dir: bool) {
        (|| {
            let local_store = &self.local;

            let old_uri = lsp::Uri::from_file_path(old_path).ok().map(|uri| uri.to_string())?;
            let new_uri = lsp::Uri::from_file_path(new_path).ok().map(|uri| uri.to_string())?;

            for language_server in local_store.language_servers_for_worktree(worktree_id) {
                let Some(filter) =
                    local_store.language_server_paths_watched_for_rename.get(&language_server.server_id())
                else {
                    continue;
                };

                if filter.should_send_did_rename(&old_uri, is_dir) {
                    language_server
                        .notify::<DidRenameFiles>(RenameFilesParams {
                            files: vec![FileRename { old_uri: old_uri.clone(), new_uri: new_uri.clone() }],
                        })
                        .ok();
                }
            }
            Some(())
        })();
    }

    pub(super) fn will_rename_entry(
        this: WeakEntity<Self>,
        worktree_id: WorktreeId,
        old_path: &Path,
        new_path: &Path,
        is_dir: bool,
        push_to_history: bool,
        cx: AsyncApp,
    ) -> Task<ProjectTransaction> {
        let old_uri = lsp::Uri::from_file_path(old_path).ok().map(|uri| uri.to_string());
        let new_uri = lsp::Uri::from_file_path(new_path).ok().map(|uri| uri.to_string());
        cx.spawn(async move |cx| {
            let mut tasks = vec![];
            this.update(cx, |this, cx| {
                let local_store = &this.local;
                let old_uri = old_uri?;
                let new_uri = new_uri?;
                for language_server in local_store.language_servers_for_worktree(worktree_id) {
                    let Some(filter) =
                        local_store.language_server_paths_watched_for_rename.get(&language_server.server_id())
                    else {
                        continue;
                    };

                    if !filter.should_send_will_rename(&old_uri, is_dir) {
                        continue;
                    }
                    let request_timeout = LSP_REQUEST_TIMEOUT;

                    let apply_edit = cx.spawn({
                        let old_uri = old_uri.clone();
                        let new_uri = new_uri.clone();
                        let language_server = language_server.clone();
                        async move |this, cx| {
                            let edit = language_server
                                .request::<WillRenameFiles>(
                                    RenameFilesParams { files: vec![FileRename { old_uri, new_uri }] },
                                    request_timeout,
                                )
                                .await
                                .into_response()
                                .context("will rename files")
                                .log_err()
                                .flatten()?;

                            LocalLspStore::deserialize_workspace_edit(
                                this.upgrade()?,
                                edit,
                                push_to_history,
                                language_server.clone(),
                                cx,
                            )
                            .await
                            .ok()
                        }
                    });
                    tasks.push(apply_edit);
                }
                Some(())
            })
            .ok()
            .flatten();
            let mut merged_transaction = ProjectTransaction::default();
            for task in tasks {
                // Await on tasks sequentially so that the order of application of edits is deterministic
                // (at least with regards to the order of registration of language servers)
                if let Some(transaction) = task.await {
                    for (buffer, buffer_transaction) in transaction.0 {
                        merged_transaction.0.insert(buffer, buffer_transaction);
                    }
                }
            }
            merged_transaction
        })
    }

    fn lsp_notify_abs_paths_changed(&self, server_id: LanguageServerId, changes: Vec<PathEvent>) {
        (|| {
            let server = self.language_server_for_id(server_id)?;
            let changes = changes
                .into_iter()
                .filter_map(|event| {
                    let typ = match event.kind? {
                        PathEventKind::Created => lsp::FileChangeType::CREATED,
                        PathEventKind::Removed => lsp::FileChangeType::DELETED,
                        PathEventKind::Changed | PathEventKind::Rescan => lsp::FileChangeType::CHANGED,
                    };
                    Some(lsp::FileEvent { uri: file_path_to_lsp_url(&event.path).log_err()?, typ })
                })
                .collect::<Vec<_>>();
            if !changes.is_empty() {
                server.notify::<DidChangeWatchedFiles>(lsp::DidChangeWatchedFilesParams { changes }).ok();
            }
            Some(())
        })();
    }

    pub fn language_server_for_id(&self, id: LanguageServerId) -> Option<Arc<LanguageServer>> {
        self.local.language_server_for_id(id)
    }

    fn on_lsp_progress(
        &mut self,
        progress_params: lsp::ProgressParams,
        language_server_id: LanguageServerId,
        disk_based_diagnostics_progress_token: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match progress_params.value {
            lsp::ProgressParamsValue::WorkDone(progress) => {
                self.handle_work_done_progress(
                    progress,
                    language_server_id,
                    disk_based_diagnostics_progress_token,
                    ProgressToken::from_lsp(progress_params.token),
                    cx,
                );
            }
            lsp::ProgressParamsValue::WorkspaceDiagnostic(report) => {
                let lsp::NumberOrString::String(token) = progress_params.token else {
                    return;
                };
                let registration_id = token.split_once(WORKSPACE_DIAGNOSTICS_TOKEN_START).map(|(_, id)| id.to_owned());
                if let Some(LanguageServerState::Running { workspace_diagnostics_refresh_tasks, .. }) =
                    self.local.language_servers.get_mut(&language_server_id)
                    && let Some(workspace_diagnostics) = workspace_diagnostics_refresh_tasks.get_mut(&registration_id)
                    && workspace_diagnostics.current_request_token.as_deref() == Some(token.as_str())
                {
                    workspace_diagnostics.progress_tx.try_send(()).ok();
                    self.apply_workspace_diagnostic_report(
                        language_server_id,
                        report,
                        registration_id.map(SharedString::from),
                        cx,
                    )
                }
            }
        }
    }

    fn handle_work_done_progress(
        &mut self,
        progress: lsp::WorkDoneProgress,
        language_server_id: LanguageServerId,
        disk_based_diagnostics_progress_token: Option<String>,
        token: ProgressToken,
        cx: &mut Context<Self>,
    ) {
        let language_server_status = if let Some(status) = self.language_server_statuses.get_mut(&language_server_id) {
            status
        } else {
            return;
        };

        if !language_server_status.progress_tokens.contains(&token) {
            return;
        }

        let is_disk_based_diagnostics_progress = if let (Some(disk_based_token), ProgressToken::String(token)) =
            (&disk_based_diagnostics_progress_token, &token)
        {
            token.starts_with(disk_based_token)
        } else {
            false
        };

        match progress {
            lsp::WorkDoneProgress::Begin(report) => {
                if is_disk_based_diagnostics_progress {
                    self.disk_based_diagnostics_started(language_server_id, cx);
                }
                self.on_lsp_work_start(
                    language_server_id,
                    token.clone(),
                    LanguageServerProgress {
                        title: Some(report.title),
                        is_disk_based_diagnostics_progress,
                        is_cancellable: report.cancellable.unwrap_or(false),
                        message: report.message.clone(),
                        percentage: report.percentage.map(|p| p as usize),
                        last_update_at: cx.background_executor().now(),
                    },
                    cx,
                );
            }
            lsp::WorkDoneProgress::Report(report) => self.on_lsp_work_progress(
                language_server_id,
                token,
                LanguageServerProgress {
                    title: None,
                    is_disk_based_diagnostics_progress,
                    is_cancellable: report.cancellable.unwrap_or(false),
                    message: report.message,
                    percentage: report.percentage.map(|p| p as usize),
                    last_update_at: cx.background_executor().now(),
                },
                cx,
            ),
            lsp::WorkDoneProgress::End(_) => {
                language_server_status.progress_tokens.remove(&token);
                self.on_lsp_work_end(language_server_id, token.clone(), cx);
                if is_disk_based_diagnostics_progress {
                    self.disk_based_diagnostics_finished(language_server_id, cx);
                }
            }
        }
    }

    fn on_lsp_work_start(
        &mut self,
        language_server_id: LanguageServerId,
        token: ProgressToken,
        progress: LanguageServerProgress,
        cx: &mut Context<Self>,
    ) {
        if let Some(status) = self.language_server_statuses.get_mut(&language_server_id) {
            status.pending_work.insert(token, progress);
            cx.notify();
        }
        cx.emit(LspStoreEvent::PendingWorkUpdated);
    }

    fn on_lsp_work_progress(
        &mut self,
        language_server_id: LanguageServerId,
        token: ProgressToken,
        progress: LanguageServerProgress,
        cx: &mut Context<Self>,
    ) {
        let mut did_update = false;
        if let Some(status) = self.language_server_statuses.get_mut(&language_server_id) {
            match status.pending_work.entry(token) {
                btree_map::Entry::Vacant(entry) => {
                    entry.insert(progress);
                    did_update = true;
                }
                btree_map::Entry::Occupied(mut entry) => {
                    let entry = entry.get_mut();
                    if (progress.last_update_at - entry.last_update_at) >= SERVER_PROGRESS_THROTTLE_TIMEOUT {
                        entry.last_update_at = progress.last_update_at;
                        if progress.message.is_some() {
                            entry.message.clone_from(&progress.message);
                        }
                        if progress.percentage.is_some() {
                            entry.percentage = progress.percentage;
                        }
                        if progress.is_cancellable != entry.is_cancellable {
                            entry.is_cancellable = progress.is_cancellable;
                        }
                        did_update = true;
                    }
                }
            }
        }

        if did_update {
            cx.emit(LspStoreEvent::PendingWorkUpdated);
        }
    }

    fn on_lsp_work_end(&mut self, language_server_id: LanguageServerId, token: ProgressToken, cx: &mut Context<Self>) {
        if let Some(status) = self.language_server_statuses.get_mut(&language_server_id) {
            let refresh_inlay_hints =
                status.pending_work.remove(&token).is_some_and(|work| !work.is_disk_based_diagnostics_progress);
            if refresh_inlay_hints {
                self.refresh_inlay_hints_on_work_end(language_server_id, cx);
                self.refresh_missing_document_symbols(language_server_id, cx);
            }
            cx.notify();
        }
        cx.emit(LspStoreEvent::PendingWorkUpdated);
    }

    fn symbol_signature(&self, abs_path: &Path) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(abs_path.to_string_lossy().as_bytes());
        hasher.update(self.nonce.to_be_bytes());
        hasher.finalize().as_slice().try_into().unwrap()
    }

    pub fn last_formatting_failure(&self) -> Option<&str> {
        self.last_formatting_failure.as_deref()
    }

    pub fn reset_last_formatting_failure(&mut self) {
        self.last_formatting_failure = None;
    }

    pub fn environment_for_buffer(
        &self,
        buffer: &Entity<Buffer>,
        cx: &mut Context<Self>,
    ) -> Shared<Task<Option<FxHashMap<String, String>>>> {
        if let Some(environment) = &Some(self.local.environment.clone()) {
            environment.update(cx, |env, cx| env.buffer_environment(buffer, &self.worktree_store, cx))
        } else {
            Task::ready(None).shared()
        }
    }

    pub fn format(
        &mut self,
        buffers: FxHashSet<Entity<Buffer>>,
        target: LspFormatTarget,
        push_to_history: bool,
        trigger: FormatTrigger,
        cx: &mut Context<Self>,
    ) -> Task<anyhow::Result<ProjectTransaction>> {
        {
            let buffers = buffers
                .into_iter()
                .map(|buffer_handle| {
                    let buffer = buffer_handle.read(cx);
                    let buffer_abs_path = File::from_dyn(buffer.file()).map(|file| file.abs_path(cx));

                    (buffer_handle, buffer_abs_path, buffer.buffer_id())
                })
                .collect::<Vec<_>>();

            cx.spawn(async move |lsp_store, cx| {
                let mut formattable_buffers = Vec::with_capacity(buffers.len());

                for (handle, abs_path, id) in buffers {
                    let env =
                        lsp_store.update(cx, |lsp_store, cx| lsp_store.environment_for_buffer(&handle, cx))?.await;

                    let ranges = match &target {
                        LspFormatTarget::Buffers => None,
                        LspFormatTarget::Ranges(ranges) => {
                            Some(ranges.get(&id).context("No format ranges provided for buffer")?.clone())
                        }
                    };

                    formattable_buffers.push(FormattableBuffer { handle, abs_path, env, ranges });
                }

                let result =
                    LocalLspStore::format_locally(lsp_store.clone(), formattable_buffers, push_to_history, trigger, cx)
                        .await;

                lsp_store.update(cx, |lsp_store, _| {
                    lsp_store.update_last_formatting_failure(&result);
                })?;

                result
            })
        }
    }

    async fn shutdown_language_server(
        server_state: Option<LanguageServerState>,
        name: LanguageServerName,
        cx: &AsyncApp,
    ) {
        let server = match server_state {
            Some(LanguageServerState::Starting { startup, .. }) => {
                let mut timer = cx.background_executor().timer(SERVER_LAUNCHING_BEFORE_SHUTDOWN_TIMEOUT).fuse();

                select! {
                    server = startup.fuse() => server,
                    () = timer => {
                        log::info!("timeout waiting for language server {name} to finish launching before stopping");
                        None
                    },
                }
            }

            Some(LanguageServerState::Running { server, .. }) => Some(server),

            None => None,
        };

        let Some(server) = server else { return };
        if let Some(shutdown) = server.shutdown() {
            shutdown.await;
        }
    }

    // Returns a list of all of the worktrees which no longer have a language server and the root path
    // for the stopped server
    fn stop_local_language_server(&mut self, server_id: LanguageServerId, cx: &mut Context<Self>) -> Task<()> {
        let local = &mut self.local;

        // Remove this server ID from all entries in the given worktree.
        local.language_server_ids.retain(|_, state| state.id != server_id);
        self.buffer_store.update(cx, |buffer_store, cx| {
            for buffer in buffer_store.buffers() {
                buffer.update(cx, |buffer, cx| {
                    buffer.update_diagnostics(server_id, DiagnosticSet::new([], buffer), cx);
                    buffer.set_completion_triggers(server_id, BTreeSet::default(), cx);
                });
            }
        });

        let mut cleared_paths: Vec<ProjectPath> = Vec::new();
        for (worktree_id, summaries) in &mut self.diagnostic_summaries {
            summaries.retain(|path, summaries_by_server_id| {
                if summaries_by_server_id.remove(&server_id).is_some() {
                    cleared_paths.push(ProjectPath { worktree_id: *worktree_id, path: path.clone() });
                    !summaries_by_server_id.is_empty()
                } else {
                    true
                }
            });
        }
        if !cleared_paths.is_empty() {
            cx.emit(LspStoreEvent::DiagnosticsUpdated { server_id, paths: cleared_paths });
        }

        let local = &mut self.local;
        for diagnostics in local.diagnostics.values_mut() {
            diagnostics.retain(|_, diagnostics_by_server_id| {
                if let Ok(ix) = diagnostics_by_server_id.binary_search_by_key(&server_id, |e| e.0) {
                    diagnostics_by_server_id.remove(ix);
                    !diagnostics_by_server_id.is_empty()
                } else {
                    true
                }
            });
        }
        local.language_server_watched_paths.remove(&server_id);
        local.language_server_paths_watched_for_rename.remove(&server_id);
        local.language_server_dynamic_registrations.remove(&server_id);
        local.initial_server_capabilities.remove(&server_id);

        let server_state = local.language_servers.remove(&server_id);
        self.cleanup_lsp_data(server_id);
        let name = self.language_server_statuses.remove(&server_id).map(|status| status.name).or_else(|| {
            if let Some(LanguageServerState::Running { adapter, .. }) = server_state.as_ref() {
                Some(adapter.name())
            } else {
                None
            }
        });

        if let Some(name) = name {
            log::info!("stopping language server {name}");
            {
                let local = &self.local;
                local.update_binary_status(name.clone(), BinaryStatus::Stopping);
            }
            cx.notify();

            return cx.spawn(async move |lsp_store, cx| {
                Self::shutdown_language_server(server_state, name.clone(), cx).await;
                lsp_store
                    .update(cx, |lsp_store, cx| {
                        {
                            let local = &lsp_store.local;
                            local.update_binary_status(name, BinaryStatus::Stopped);
                        }
                        cx.emit(LspStoreEvent::LanguageServerRemoved(server_id));
                        cx.notify();
                    })
                    .ok();
            });
        }

        if server_state.is_some() {
            cx.emit(LspStoreEvent::LanguageServerRemoved(server_id));
        }
        Task::ready(())
    }

    pub fn stop_all_language_servers(&mut self, cx: &mut Context<Self>) {
        {
            let local = &mut self.local;
            local.auto_start_language_servers = false;
            local.language_server_start_overrides.clear();
        }
        self.shutdown_all_language_servers(cx).detach();
    }

    pub fn shutdown_all_language_servers(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let local = &mut self.local;
        local.language_server_restart_tasks.clear();
        let language_servers_to_stop = local.language_server_ids.values().map(|state| state.id).collect();
        local.lsp_tree.remove_nodes(&language_servers_to_stop);
        let tasks = language_servers_to_stop
            .into_iter()
            .map(|server| self.stop_local_language_server(server, cx))
            .collect::<Vec<_>>();
        cx.background_spawn(async move {
            join_all(tasks).await;
        })
    }

    pub fn restart_all_language_servers(&mut self, cx: &mut Context<Self>) {
        {
            let local = &mut self.local;
            local.auto_start_language_servers = true;
            local.language_server_start_overrides.clear();
        }
        let buffers = self.buffer_store.read(cx).buffers().collect();
        self.restart_language_servers_for_buffers(buffers, FxHashSet::default(), cx);
    }

    pub fn restart_language_servers_for_buffers(
        &mut self,
        buffers: Vec<Entity<Buffer>>,
        only_restart_servers: FxHashSet<LanguageServerSelector>,
        cx: &mut Context<Self>,
    ) {
        self.restart_local_language_servers_for_buffers(
            buffers,
            only_restart_servers,
            LanguageServerStartMode::Explicit,
            cx,
        );
    }

    pub fn stop_language_servers_for_buffers(
        &mut self,
        buffers: Vec<Entity<Buffer>>,
        also_stop_servers: FxHashSet<LanguageServerSelector>,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        let (stopped_names, task) = self.stop_local_language_servers_for_buffers(&buffers, also_stop_servers, cx);
        {
            let local = &mut self.local;
            local.language_server_start_overrides.extend(stopped_names.into_iter().map(|name| (name, false)));
        }
        cx.background_spawn(async move {
            task.await;
            Ok(())
        })
    }

    fn restart_local_language_servers_for_buffers(
        &mut self,
        buffers: Vec<Entity<Buffer>>,
        only_restart_servers: FxHashSet<LanguageServerSelector>,
        start_mode: LanguageServerStartMode,
        cx: &mut Context<Self>,
    ) {
        let local = &mut self.local;
        local.language_server_restart_tasks.retain(|task| !task.is_ready());
        let (_, stop_task) = if only_restart_servers.is_empty() {
            self.stop_local_language_servers_for_buffers(&buffers, FxHashSet::default(), cx)
        } else {
            self.stop_local_language_servers_for_buffers(&[], only_restart_servers.clone(), cx)
        };
        let stop_task = stop_task.shared();
        cx.background_spawn(stop_task.clone()).detach();
        let task = cx.spawn(async move |lsp_store, cx| {
            stop_task.await;
            lsp_store
                .update(cx, |lsp_store, cx| {
                    let local = &mut lsp_store.local;
                    for buffer in buffers {
                        if local.registered_buffers.contains_key(&buffer.read(cx).buffer_id()) {
                            local.register_buffer_with_language_servers(
                                &buffer,
                                only_restart_servers.clone(),
                                start_mode,
                                cx,
                            );
                        }
                    }
                })
                .ok();
        });
        {
            let local = &mut self.local;
            local.language_server_restart_tasks.push(task);
        }
    }

    fn stop_local_language_servers_for_buffers(
        &mut self,
        buffers: &[Entity<Buffer>],
        also_stop_servers: FxHashSet<LanguageServerSelector>,
        cx: &mut Context<Self>,
    ) -> (FxHashSet<LanguageServerName>, Task<()>) {
        let local = &mut self.local;
        let mut language_server_names_to_stop = BTreeSet::default();
        let mut language_servers_to_stop = also_stop_servers
            .into_iter()
            .filter_map(|selector| match selector {
                LanguageServerSelector::Id(id) => Some(id),
                LanguageServerSelector::Name(name) => {
                    language_server_names_to_stop.insert(name);
                    None
                }
            })
            .collect::<BTreeSet<_>>();

        let mut covered_worktrees = FxHashSet::default();
        for buffer in buffers {
            buffer.update(cx, |buffer, cx| {
                language_servers_to_stop.extend(local.language_server_ids_for_buffer(buffer, cx));
                if let Some(worktree_id) = buffer.file().map(|f| f.worktree_id(cx))
                    && covered_worktrees.insert(worktree_id)
                {
                    language_server_names_to_stop.retain(|name| {
                        let old_ids_count = language_servers_to_stop.len();
                        let all_language_servers_with_this_name = local
                            .language_server_ids
                            .iter()
                            .filter_map(|(seed, state)| seed.name.eq(name).then_some(state.id));
                        language_servers_to_stop.extend(all_language_servers_with_this_name);
                        old_ids_count == language_servers_to_stop.len()
                    });
                }
            });
        }
        for name in language_server_names_to_stop {
            language_servers_to_stop
                .extend(local.language_server_ids.iter().filter_map(|(seed, v)| seed.name.eq(&name).then_some(v.id)));
        }

        let stopped_names: FxHashSet<LanguageServerName> = language_servers_to_stop
            .iter()
            .filter_map(|id| {
                local.language_server_ids.iter().find(|(_, state)| state.id == *id).map(|(seed, _)| seed.name.clone())
            })
            .collect();

        local.lsp_tree.remove_nodes(&language_servers_to_stop);
        let tasks = language_servers_to_stop
            .into_iter()
            .map(|server| self.stop_local_language_server(server, cx))
            .collect::<Vec<_>>();

        (stopped_names, cx.background_spawn(join_all(tasks).map(|_| ())))
    }

    pub fn merge_lsp_diagnostics(
        &mut self,
        source_kind: DiagnosticSourceKind,
        lsp_diagnostics: Vec<DocumentDiagnosticsUpdate<lsp::PublishDiagnosticsParams>>,
        merge: impl Fn(&lsp::Uri, &Diagnostic, &App) -> bool + Clone,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let updates = lsp_diagnostics
            .into_iter()
            .filter_map(|update| {
                let abs_path = update.diagnostics.uri.to_file_path().ok()?;
                Some(DocumentDiagnosticsUpdate {
                    diagnostics: self.lsp_to_document_diagnostics(
                        abs_path,
                        source_kind,
                        update.server_id,
                        update.diagnostics,
                        &update.disk_based_sources,
                        update.registration_id.clone(),
                    ),
                    result_id: update.result_id,
                    server_id: update.server_id,
                    disk_based_sources: update.disk_based_sources,
                    registration_id: update.registration_id,
                })
            })
            .collect();
        self.merge_diagnostic_entries(updates, merge, cx)?;
        Ok(())
    }

    fn lsp_to_document_diagnostics(
        &mut self,
        document_abs_path: PathBuf,
        source_kind: DiagnosticSourceKind,
        server_id: LanguageServerId,
        mut lsp_diagnostics: lsp::PublishDiagnosticsParams,
        disk_based_sources: &[String],
        registration_id: Option<SharedString>,
    ) -> DocumentDiagnostics {
        let mut diagnostics = Vec::default();
        let mut primary_diagnostic_group_ids = FxHashMap::default();
        let mut sources_by_group_id = FxHashMap::default();
        let mut supporting_diagnostics = FxHashMap::default();

        let adapter = self.language_server_adapter_for_id(server_id);

        // Ensure that primary diagnostics are always the most severe
        lsp_diagnostics.diagnostics.sort_by_key(|item| item.severity);

        for diagnostic in &lsp_diagnostics.diagnostics {
            let source = diagnostic.source.as_ref();
            let range = range_from_lsp(diagnostic.range);
            let is_supporting = diagnostic.related_information.as_ref().is_some_and(|infos| {
                infos.iter().any(|info| {
                    primary_diagnostic_group_ids.contains_key(&(
                        source,
                        diagnostic.code.clone(),
                        range_from_lsp(info.location.range),
                    ))
                })
            });

            let is_unnecessary =
                diagnostic.tags.as_ref().is_some_and(|tags| tags.contains(&DiagnosticTag::UNNECESSARY));

            if is_supporting {
                supporting_diagnostics.insert(
                    (source, diagnostic.code.clone(), range),
                    (
                        diagnostic.severity,
                        is_unnecessary,
                        related_information_from_lsp(diagnostic, &lsp_diagnostics.uri),
                    ),
                );
            } else {
                let group_id = post_inc(&mut self.local.next_diagnostic_group_id);
                let is_disk_based = source.is_some_and(|source| disk_based_sources.contains(source));

                sources_by_group_id.insert(group_id, source);
                primary_diagnostic_group_ids.insert((source, diagnostic.code.clone(), range.clone()), group_id);

                let message = match &diagnostic.message {
                    lsp::DiagnosticMessage::String(message) => DiagnosticMessage::plain_with_adapter_markdown(
                        message.trim(),
                        adapter
                            .as_ref()
                            .and_then(|adapter| adapter.diagnostic_message_to_markdown(message))
                            .map(SharedString::from),
                    ),
                    lsp::DiagnosticMessage::MarkupContent(markup) => DiagnosticMessage::from_lsp_markup(markup),
                };
                diagnostics.push(DiagnosticEntry {
                    range,
                    related_information: related_information_from_lsp(diagnostic, &lsp_diagnostics.uri),
                    diagnostic: Diagnostic {
                        source: diagnostic.source.clone(),
                        source_kind,
                        code: diagnostic.code.clone(),
                        code_description: diagnostic.code_description.as_ref().and_then(|d| d.href.clone()),
                        severity: diagnostic.severity.unwrap_or(DiagnosticSeverity::ERROR),
                        message,
                        group_id,
                        is_primary: true,
                        is_disk_based,
                        is_unnecessary,
                        underline: true,
                        data: diagnostic.data.clone(),
                        registration_id: registration_id.clone(),
                    },
                });
                if let Some(infos) = &diagnostic.related_information {
                    for info in infos {
                        if info.location.uri == lsp_diagnostics.uri && !info.message.is_empty() {
                            let range = range_from_lsp(info.location.range);
                            diagnostics.push(DiagnosticEntry {
                                range,
                                related_information: None,
                                diagnostic: Diagnostic {
                                    source: diagnostic.source.clone(),
                                    source_kind,
                                    code: diagnostic.code.clone(),
                                    code_description: diagnostic.code_description.as_ref().and_then(|d| d.href.clone()),
                                    severity: DiagnosticSeverity::INFORMATION,
                                    message: DiagnosticMessage::plain_with_adapter_markdown(
                                        info.message.trim(),
                                        adapter
                                            .as_ref()
                                            .and_then(|adapter| adapter.diagnostic_message_to_markdown(&info.message))
                                            .map(SharedString::from),
                                    ),
                                    group_id,
                                    is_primary: false,
                                    is_disk_based,
                                    is_unnecessary: false,
                                    underline: true,
                                    data: diagnostic.data.clone(),
                                    registration_id: registration_id.clone(),
                                },
                            });
                        }
                    }
                }
            }
        }

        for entry in &mut diagnostics {
            if !entry.diagnostic.is_primary {
                let source = *sources_by_group_id.get(&entry.diagnostic.group_id).unwrap();
                if let Some((severity, is_unnecessary, related_information)) =
                    supporting_diagnostics.get(&(source, entry.diagnostic.code.clone(), entry.range.clone()))
                {
                    if let Some(severity) = severity {
                        entry.diagnostic.severity = *severity;
                    }
                    entry.diagnostic.is_unnecessary = *is_unnecessary;
                    entry.related_information = related_information.clone();
                }
            }
        }

        DocumentDiagnostics { diagnostics, document_abs_path, version: lsp_diagnostics.version }
    }

    fn insert_newly_running_language_server(
        &mut self,
        adapter: Arc<CachedLspAdapter>,
        language_server: Arc<LanguageServer>,
        server_id: LanguageServerId,
        key: LanguageServerSeed,
        language_name: LanguageName,
        workspace_folders: Arc<Mutex<BTreeSet<Uri>>>,
        cx: &mut Context<Self>,
    ) {
        let local = &mut self.local;
        // If the language server for this key doesn't match the server id, don't store the
        // server. Which will cause it to be dropped, killing the process
        if local.language_server_ids.get(&key).map(|state| state.id != server_id).unwrap_or(false) {
            return;
        }

        // Update language_servers collection with Running variant of LanguageServerState
        // indicating that the server is up and running and ready
        let workspace_folders = workspace_folders.lock().clone();
        language_server.set_workspace_folders(workspace_folders);
        let server_capabilities = language_server.capabilities();
        local.initial_server_capabilities.insert(server_id, server_capabilities.clone());

        let workspace_diagnostics_refresh_tasks = server_capabilities
            .diagnostic_provider
            .clone()
            .and_then(|provider| {
                let workspace_refresher =
                    lsp_workspace_diagnostics_refresh(None, provider, language_server.clone(), cx)?;

                Some((None, workspace_refresher))
            })
            .into_iter()
            .collect();
        local.language_servers.insert(
            server_id,
            LanguageServerState::Running {
                workspace_diagnostics_refresh_tasks,
                adapter: adapter.clone(),
                server: language_server.clone(),
                simulate_disk_based_diagnostics_completion: None,
            },
        );
        local.update_binary_status(adapter.name(), BinaryStatus::None);
        if let Some(file_ops_caps) =
            language_server.capabilities().workspace.as_ref().and_then(|ws| ws.file_operations.as_ref())
        {
            let did_rename_caps = file_ops_caps.did_rename.as_ref();
            let will_rename_caps = file_ops_caps.will_rename.as_ref();
            if did_rename_caps.or(will_rename_caps).is_some() {
                let watcher = RenamePathsWatchedForServer::default()
                    .with_did_rename_patterns(did_rename_caps)
                    .with_will_rename_patterns(will_rename_caps);
                local.language_server_paths_watched_for_rename.insert(server_id, watcher);
            }
        }

        self.language_server_statuses.insert(
            server_id,
            LanguageServerStatus {
                name: language_server.name(),
                language_name: Some(language_name),
                server_version: language_server.version(),
                server_readable_version: language_server.readable_version(),
                pending_work: BTreeMap::default(),
                has_pending_diagnostic_updates: false,
                progress_tokens: FxHashSet::default(),
                worktree: Some(key.worktree_id),
                binary: Some(language_server.binary().clone()),
                configuration: Some(language_server.configuration().clone()),
                workspace_folders: language_server.workspace_folders(),
                process_id: language_server.process_id(),
            },
        );

        cx.emit(LspStoreEvent::LanguageServerAdded(server_id, language_server.name(), Some(key.worktree_id)));

        self.lsp_server_capabilities.insert(server_id, server_capabilities);

        // Tell the language server about every open buffer in the worktree that matches the language.
        // Also check for buffers in worktrees that reused this server
        let mut worktrees_using_server = vec![key.worktree_id];
        {
            let local = &self.local;
            // Find all worktrees that have this server in their language server tree
            for (worktree_id, servers) in &local.lsp_tree.instances {
                if *worktree_id != key.worktree_id {
                    for server_map in servers.roots.values() {
                        if server_map.values().any(|(node, _)| node.id() == Some(server_id)) {
                            worktrees_using_server.push(*worktree_id);
                        }
                    }
                }
            }
        }

        let mut buffer_paths_registered = Vec::new();
        self.buffer_store.clone().update(cx, |buffer_store, cx| {
            let mut lsp_adapters = FxHashMap::default();
            for buffer_handle in buffer_store.buffers() {
                let buffer = buffer_handle.read(cx);
                let file = match File::from_dyn(buffer.file()) {
                    Some(file) => file,
                    None => continue,
                };
                let language = match buffer.language() {
                    Some(language) => language,
                    None => continue,
                };
                if LocalLspStore::language_server_line_length_limit_exceeded(buffer).is_some() {
                    continue;
                }

                if !worktrees_using_server.contains(&file.worktree.read(cx).id())
                    || !lsp_adapters
                        .entry(language.name())
                        .or_insert_with(|| self.languages.lsp_adapters(&language.name()))
                        .iter()
                        .any(|a| a.name == key.name)
                {
                    continue;
                }
                // didOpen
                let local = &mut self.local;

                let buffer_id = buffer.buffer_id();
                if local.registered_buffers.contains_key(&buffer_id) {
                    let abs_path = file.abs_path(cx);
                    let uri = match lsp::Uri::from_file_path(&abs_path) {
                        Ok(uri) => uri,
                        Err(()) => {
                            log::error!("failed to convert path to URI: {:?}", abs_path);
                            continue;
                        }
                    };

                    let versions = local
                        .buffer_snapshots
                        .entry(buffer_id)
                        .or_default()
                        .entry(server_id)
                        .and_modify(|_| panic!("There should not be an existing snapshot for a newly inserted buffer"))
                        .or_insert_with(|| vec![LspBufferSnapshot { version: 0, snapshot: buffer.text_snapshot() }]);

                    let snapshot = versions.last().unwrap();
                    let version = snapshot.version;
                    let initial_snapshot = &snapshot.snapshot;
                    language_server.register_buffer(
                        uri,
                        adapter.language_id(&language.name()),
                        version,
                        initial_snapshot.text_with_line_endings(),
                    );
                    buffer_paths_registered.push((buffer_id, abs_path));
                    local.buffers_opened_in_servers.entry(buffer_id).or_default().insert(server_id);
                }
                buffer_handle.update(cx, |buffer, cx| {
                    buffer.set_completion_triggers(
                        server_id,
                        language_server
                            .capabilities()
                            .completion_provider
                            .as_ref()
                            .and_then(|provider| {
                                provider
                                    .trigger_characters
                                    .as_ref()
                                    .map(|characters| characters.iter().cloned().collect())
                            })
                            .unwrap_or_default(),
                        cx,
                    )
                });
            }
        });

        for (buffer_id, abs_path) in buffer_paths_registered {
            cx.emit(LspStoreEvent::LanguageServerRegisteredForBuffer {
                language_server_id: server_id,
                name: Some(adapter.name()),
                buffer_id,
                buffer_abs_path: abs_path,
            });
        }

        cx.notify();
    }

    pub fn language_servers_running_disk_based_diagnostics(&self) -> impl Iterator<Item = LanguageServerId> + '_ {
        self.language_server_statuses
            .iter()
            .filter_map(|(id, status)| if status.has_pending_diagnostic_updates { Some(*id) } else { None })
    }

    pub(crate) fn cancel_language_server_work_for_buffers(
        &self,
        buffers: impl IntoIterator<Item = Entity<Buffer>>,
        cx: &mut Context<Self>,
    ) {
        {
            let local = &self.local;
            let servers = buffers
                .into_iter()
                .flat_map(|buffer| {
                    buffer.update(cx, |buffer, cx| local.language_server_ids_for_buffer(buffer, cx).into_iter())
                })
                .collect::<FxHashSet<_>>();
            for server_id in servers {
                self.cancel_language_server_work(server_id, None, cx);
            }
        }
    }

    pub(crate) fn cancel_language_server_work(
        &self,
        server_id: LanguageServerId,
        token_to_cancel: Option<ProgressToken>,
        _: &Context<Self>,
    ) {
        {
            let local = &self.local;
            let status = self.language_server_statuses.get(&server_id);
            let server = local.language_servers.get(&server_id);
            if let Some((LanguageServerState::Running { server, .. }, status)) = server.zip(status) {
                for (token, progress) in &status.pending_work {
                    if let Some(token_to_cancel) = token_to_cancel.as_ref()
                        && token != token_to_cancel
                    {
                        continue;
                    }
                    if progress.is_cancellable {
                        server
                            .notify::<WorkDoneProgressCancel>(WorkDoneProgressCancelParams { token: token.to_lsp() })
                            .ok();
                    }
                }
            }
        }
    }

    pub fn language_server_adapter_for_id(&self, id: LanguageServerId) -> Option<Arc<CachedLspAdapter>> {
        match self.local.language_servers.get(&id)? {
            LanguageServerState::Running { adapter, .. } => Some(adapter.clone()),
            _ => None,
        }
    }

    pub(super) fn update_local_worktree_language_servers(
        &mut self,
        worktree_handle: &Entity<Worktree>,
        changes: &[(Arc<RelPath>, ProjectEntryId, PathChange)],
        cx: &Context<Self>,
    ) {
        if changes.is_empty() {
            return;
        }

        let local = &mut self.local;

        let worktree_id = worktree_handle.read(cx).id();
        let mut language_server_ids = local
            .language_server_ids
            .iter()
            .filter_map(|(seed, v)| seed.worktree_id.eq(&worktree_id).then_some(v.id))
            .collect::<Vec<_>>();
        language_server_ids.sort_unstable();
        language_server_ids.dedup();

        // let abs_path = worktree_handle.read(cx).abs_path();
        for server_id in &language_server_ids {
            if let Some(LanguageServerState::Running { server, .. }) = local.language_servers.get(server_id)
                && let Some(watched_paths) = local
                    .language_server_watched_paths
                    .get_mut(server_id)
                    .and_then(|paths| paths.worktree_paths.get_mut(&worktree_id))
            {
                let params = lsp::DidChangeWatchedFilesParams {
                    changes: changes
                        .iter()
                        .filter_map(|(path, _, change)| {
                            let typ = match change {
                                PathChange::Loaded => return None,
                                PathChange::Added => lsp::FileChangeType::CREATED,
                                PathChange::Removed => lsp::FileChangeType::DELETED,
                                PathChange::Updated => lsp::FileChangeType::CHANGED,
                                PathChange::AddedOrUpdated => lsp::FileChangeType::CHANGED,
                            };
                            if !watched_paths.is_match(path.as_std_path()) {
                                return None;
                            }
                            let uri = lsp::Uri::from_file_path(worktree_handle.read(cx).absolutize(path)).ok()?;
                            Some(lsp::FileEvent { uri, typ })
                        })
                        .collect(),
                };
                if !params.changes.is_empty() {
                    server.notify::<DidChangeWatchedFiles>(params).ok();
                }
            }
        }
        for (path, _, _) in changes {
            if let Some(file_name) = path.file_name()
                && local.watched_manifest_filenames.contains(file_name)
            {
                self.request_workspace_config_refresh();
                break;
            }
        }
    }

    fn update_last_formatting_failure<T>(&mut self, formatting_result: &anyhow::Result<T>) {
        match &formatting_result {
            Ok(_) => self.last_formatting_failure = None,
            Err(error) => {
                let error_string = format!("{error:#}");
                log::error!("Formatting failed: {error_string}");
                self.last_formatting_failure.replace(error_string.lines().join(" "));
            }
        }
    }

    fn cleanup_lsp_data(&mut self, for_server: LanguageServerId) {
        self.lsp_server_capabilities.remove(&for_server);
        self.semantic_token_config.remove_server_data(for_server);
        for lsp_data in self.lsp_data.values_mut() {
            lsp_data.remove_server_data(for_server);
        }
        {
            let local = &mut self.local;
            local.buffer_pull_diagnostics_result_ids.remove(&for_server);
            local.workspace_pull_diagnostics_result_ids.remove(&for_server);
            for buffer_servers in local.buffers_opened_in_servers.values_mut() {
                buffer_servers.remove(&for_server);
            }
        }
    }

    pub fn result_id_for_buffer_pull(
        &self,
        server_id: LanguageServerId,
        buffer_id: BufferId,
        registration_id: &Option<SharedString>,
        cx: &App,
    ) -> Option<SharedString> {
        let abs_path = self
            .buffer_store
            .read(cx)
            .get(buffer_id)
            .and_then(|b| File::from_dyn(b.read(cx).file()))
            .map(|f| f.abs_path(cx))?;
        self.local.buffer_pull_diagnostics_result_ids.get(&server_id)?.get(registration_id)?.get(&abs_path)?.clone()
    }

    /// Gets all result_ids for a workspace diagnostics pull request.
    /// First, it tries to find buffer's result_id retrieved via the diagnostics pull; if it fails, it falls back to the workspace disagnostics pull result_id.
    /// The latter is supposed to be of lower priority as we keep on pulling diagnostics for open buffers eagerly.
    fn set_workspace_refresh_token(
        &mut self,
        server_id: LanguageServerId,
        registration_id: &Option<String>,
        token: Option<String>,
    ) {
        if let Some(workspace_diagnostics) =
            self.local.language_servers.get_mut(&server_id).and_then(|state| match state {
                LanguageServerState::Running { workspace_diagnostics_refresh_tasks, .. } => {
                    workspace_diagnostics_refresh_tasks.get_mut(registration_id)
                }
                _ => None,
            })
        {
            workspace_diagnostics.current_request_token = token;
        }
    }

    pub fn result_ids_for_workspace_refresh(
        &self,
        server_id: LanguageServerId,
        registration_id: &Option<SharedString>,
    ) -> FxHashMap<PathBuf, SharedString> {
        let local = &self.local;
        local
            .workspace_pull_diagnostics_result_ids
            .get(&server_id)
            .into_iter()
            .filter_map(|diagnostics| diagnostics.get(registration_id))
            .flatten()
            .filter_map(|(abs_path, result_id)| {
                let result_id = local
                    .buffer_pull_diagnostics_result_ids
                    .get(&server_id)
                    .and_then(|buffer_ids_result_ids| buffer_ids_result_ids.get(registration_id)?.get(abs_path))
                    .cloned()
                    .flatten()
                    .or_else(|| result_id.clone())?;
                Some((abs_path.clone(), result_id))
            })
            .collect()
    }

    pub fn pull_workspace_diagnostics(&mut self, server_id: LanguageServerId) {
        if let Some(LanguageServerState::Running { workspace_diagnostics_refresh_tasks, .. }) =
            self.local.language_servers.get_mut(&server_id)
        {
            for diagnostics in workspace_diagnostics_refresh_tasks.values_mut() {
                diagnostics.refresh_tx.try_send(None).ok();
            }
        }
    }

    /// Refreshes `textDocument/diagnostic` for all open buffers associated with the given server.
    /// This is called in response to `workspace/diagnostic/refresh` to comply with the LSP spec,
    /// which requires refreshing both workspace and document diagnostics.
    pub fn pull_document_diagnostics_for_server(
        &mut self,
        server_id: LanguageServerId,
        source_buffer_id: Option<BufferId>,
        cx: &mut Context<Self>,
    ) -> Shared<Task<()>> {
        let local = &mut self.local;
        let mut buffers_to_refresh = FxHashSet::default();
        for (buffer_id, server_ids) in &local.buffers_opened_in_servers {
            if server_ids.contains(&server_id) && Some(buffer_id) != source_buffer_id.as_ref() {
                buffers_to_refresh.insert(*buffer_id);
            }
        }

        self.refresh_background_diagnostics_for_buffers(buffers_to_refresh, cx)
    }

    pub fn pull_document_diagnostics_for_buffer_edit(&mut self, buffer_id: BufferId, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffer_store.read(cx).get(buffer_id) else {
            return;
        };
        let Some(language_servers) = self.language_server_ids_for_opened_buffer(buffer_id).cloned() else {
            return;
        };
        for server_id in language_servers {
            let inter_file_dependencies = self.text_document_capability_matches_for_server(
                &buffer,
                server_id,
                "textDocument/diagnostic",
                |capabilities| {
                    capabilities
                        .server_capabilities
                        .diagnostic_provider
                        .as_ref()
                        .is_some_and(diagnostics_inter_file_dependencies)
                },
                cx,
            );
            if inter_file_dependencies {
                drop(self.pull_document_diagnostics_for_server(server_id, Some(buffer_id), cx));
            }
        }
    }

    fn apply_workspace_diagnostic_report(
        &mut self,
        server_id: LanguageServerId,
        report: lsp::WorkspaceDiagnosticReportResult,
        registration_id: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let mut workspace_diagnostics =
            GetDocumentDiagnostics::deserialize_workspace_diagnostics_report(report, server_id, registration_id);
        workspace_diagnostics.retain(|d| match &d.diagnostics {
            LspPullDiagnostics::Response { server_id, registration_id, .. } => {
                self.diagnostic_registration_exists(*server_id, registration_id)
            }
            LspPullDiagnostics::Default => false,
        });
        let mut unchanged_buffers = FxHashMap::default();
        let workspace_diagnostics_updates = workspace_diagnostics
            .into_iter()
            .filter_map(|workspace_diagnostics| match workspace_diagnostics.diagnostics {
                LspPullDiagnostics::Response { server_id, uri, diagnostics, registration_id } => {
                    Some((server_id, uri, diagnostics, workspace_diagnostics.version, registration_id))
                }
                LspPullDiagnostics::Default => None,
            })
            .fold(FxHashMap::default(), |mut acc, (server_id, uri, diagnostics, version, new_registration_id)| {
                let (result_id, diagnostics) = match diagnostics {
                    PulledDiagnostics::Unchanged { result_id } => {
                        unchanged_buffers
                            .entry(new_registration_id.clone())
                            .or_insert_with(FxHashSet::default)
                            .insert(uri.clone());
                        (Some(result_id), Vec::new())
                    }
                    PulledDiagnostics::Changed { result_id, diagnostics } => (result_id, diagnostics),
                };
                let disk_based_sources = Cow::Owned(
                    self.language_server_adapter_for_id(server_id)
                        .as_ref()
                        .map(|adapter| adapter.disk_based_diagnostic_sources.as_slice())
                        .unwrap_or(&[])
                        .to_vec(),
                );

                let Some(abs_path) = uri.to_file_path().ok() else {
                    return acc;
                };
                let Some((worktree, relative_path)) = self.worktree_store.read(cx).find_worktree(abs_path.clone(), cx)
                else {
                    log::warn!("skipping workspace diagnostics update, no worktree found for path {abs_path:?}");
                    return acc;
                };
                let worktree_id = worktree.read(cx).id();
                let project_path = ProjectPath { worktree_id, path: relative_path };
                {
                    let local_lsp_store = &mut self.local;
                    local_lsp_store
                        .workspace_pull_diagnostics_result_ids
                        .entry(server_id)
                        .or_default()
                        .entry(new_registration_id.clone())
                        .or_default()
                        .insert(abs_path, result_id.clone());
                }
                // The LSP spec recommends that "diagnostics from a document pull should win over diagnostics from a workspace pull."
                // Since we actively pull diagnostics for documents with open buffers, we ignore contents of workspace pulls for these documents.
                if self.buffer_store.read(cx).get_by_path(&project_path).is_none() {
                    acc.entry(server_id)
                        .or_insert_with(FxHashMap::default)
                        .entry(new_registration_id.clone())
                        .or_insert_with(Vec::new)
                        .push(DocumentDiagnosticsUpdate {
                            server_id,
                            diagnostics: lsp::PublishDiagnosticsParams { uri, diagnostics, version },
                            result_id: result_id.map(SharedString::new),
                            disk_based_sources,
                            registration_id: new_registration_id,
                        });
                }
                acc
            });

        for diagnostic_updates in workspace_diagnostics_updates.into_values() {
            for (registration_id, diagnostic_updates) in diagnostic_updates {
                self.merge_lsp_diagnostics(
                    DiagnosticSourceKind::Pulled,
                    diagnostic_updates,
                    |document_uri, old_diagnostic, _| match old_diagnostic.source_kind {
                        DiagnosticSourceKind::Pulled => {
                            old_diagnostic.registration_id != registration_id
                                || unchanged_buffers
                                    .get(&old_diagnostic.registration_id)
                                    .is_some_and(|unchanged_buffers| unchanged_buffers.contains(document_uri))
                        }
                        DiagnosticSourceKind::Other | DiagnosticSourceKind::Pushed => true,
                    },
                    cx,
                )
                .log_err();
            }
        }
    }

    fn clear_unregistered_diagnostics(
        &mut self,
        server_id: LanguageServerId,
        cleared_registration_id: SharedString,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let mut affected_abs_paths: FxHashSet<PathBuf> = FxHashSet::default();

        self.buffer_store.update(cx, |buffer_store, cx| {
            for buffer_handle in buffer_store.buffers() {
                let buffer = buffer_handle.read(cx);
                let abs_path = File::from_dyn(buffer.file()).map(|f| f.abs_path(cx));
                let Some(abs_path) = abs_path else {
                    continue;
                };
                affected_abs_paths.insert(abs_path);
            }
        });

        let local = &self.local;
        for (worktree_id, diagnostics_for_tree) in &local.diagnostics {
            let Some(worktree) = self.worktree_store.read(cx).worktree_for_id(*worktree_id, cx) else {
                continue;
            };

            for (rel_path, diagnostics_by_server_id) in diagnostics_for_tree {
                if let Ok(ix) = diagnostics_by_server_id.binary_search_by_key(&server_id, |e| e.0) {
                    let has_matching_registration = diagnostics_by_server_id[ix]
                        .1
                        .iter()
                        .any(|entry| entry.diagnostic.registration_id.as_ref() == Some(&cleared_registration_id));
                    if has_matching_registration {
                        let abs_path = worktree.read(cx).absolutize(rel_path);
                        affected_abs_paths.insert(abs_path);
                    }
                }
            }
        }

        if affected_abs_paths.is_empty() {
            return Ok(());
        }

        // Send a fake diagnostic update which clears the state for the registration ID
        let clears: Vec<DocumentDiagnosticsUpdate<'static, DocumentDiagnostics>> = affected_abs_paths
            .into_iter()
            .map(|abs_path| DocumentDiagnosticsUpdate {
                diagnostics: DocumentDiagnostics {
                    diagnostics: Vec::new(),
                    document_abs_path: abs_path,
                    version: None,
                },
                result_id: None,
                registration_id: Some(cleared_registration_id.clone()),
                server_id,
                disk_based_sources: Cow::Borrowed(&[]),
            })
            .collect();

        let merge_registration_id = cleared_registration_id.clone();
        self.merge_diagnostic_entries(
            clears,
            move |_, diagnostic, _| {
                if diagnostic.source_kind == DiagnosticSourceKind::Pulled {
                    diagnostic.registration_id != Some(merge_registration_id.clone())
                } else {
                    true
                }
            },
            cx,
        )?;

        Ok(())
    }

    pub fn worktree_store(&self) -> Entity<WorktreeStore> {
        self.worktree_store.clone()
    }

    /// Gets what's stored in the LSP data for the given buffer.
    pub fn current_lsp_data(&mut self, buffer_id: BufferId) -> Option<&mut BufferLspData> {
        self.lsp_data.get_mut(&buffer_id)
    }

    /// Gets the most recent LSP data for the given buffer: if the data is absent or out of date,
    /// new [`BufferLspData`] will be created to replace the previous state.
    pub fn latest_lsp_data(&mut self, buffer: &Entity<Buffer>, cx: &mut App) -> &mut BufferLspData {
        let (buffer_id, buffer_version) = buffer.read_with(cx, |buffer, _| (buffer.buffer_id(), buffer.version()));
        let lsp_data = self.lsp_data.entry(buffer_id).or_insert_with(|| BufferLspData::new(buffer, cx));
        if buffer_version.changed_since(&lsp_data.buffer_version) {
            lsp_data.reset_for_newer_buffer_version(buffer, cx);
        }
        lsp_data
    }
}

fn document_selector_context_for_buffer(
    buffer: &Buffer,
    adapter: &CachedLspAdapter,
) -> Option<DocumentSelectorContext> {
    let language = buffer.language()?;
    Some(document_selector_context_for_language(&language.name(), adapter))
}

fn document_selector_context_for_language(
    language: &LanguageName,
    adapter: &CachedLspAdapter,
) -> DocumentSelectorContext {
    DocumentSelectorContext { language_id: adapter.language_id(language), scheme: "file" }
}

fn document_selector_matches(
    document_selector: Option<&lsp::DocumentSelector>,
    context: &DocumentSelectorContext,
) -> bool {
    let Some(document_selector) = document_selector else {
        return true;
    };

    document_selector.iter().any(|filter| {
        if let Some(language) = &filter.language
            && language != &context.language_id
        {
            return false;
        }

        if let Some(scheme) = &filter.scheme
            && !scheme.eq_ignore_ascii_case(context.scheme)
        {
            return false;
        }

        true
    })
}

fn dynamic_text_document_registration_allows_buffer(
    registration: &dynamic_registration::DynamicTextDocumentRegistration,
    buffer: &Buffer,
    adapter: &CachedLspAdapter,
) -> bool {
    let Some(context) = document_selector_context_for_buffer(buffer, adapter) else {
        return true;
    };

    document_selector_matches(registration.document_selector.as_ref(), &context)
}

fn text_document_registration_method(method: &str) -> &str {
    // Some related requests have distinct methods but share one registration method.
    match method {
        "textDocument/prepareRename" => "textDocument/rename",
        "textDocument/semanticTokens/full"
        | "textDocument/semanticTokens/full/delta"
        | "textDocument/semanticTokens/range" => "textDocument/semanticTokens",
        _ => method,
    }
}

fn text_document_capabilities_for_buffer<'a>(
    local: &'a LocalLspStore,
    method: &str,
    buffer: &'a Buffer,
    adapter: &'a CachedLspAdapter,
    server: &'a LanguageServer,
) -> impl Iterator<Item = AdapterServerCapabilities<'a>> {
    let code_action_kinds = server.code_action_kinds();
    let static_capabilities = local
        .initial_server_capabilities
        .get(&server.server_id())
        .map(move |server_capabilities| AdapterServerCapabilities { server_capabilities, code_action_kinds });

    let registration_method = text_document_registration_method(method);
    let dynamic_capabilities = local
        .language_server_dynamic_registrations
        .get(&server.server_id())
        .and_then(|registrations| registrations.text_documents.get(registration_method))
        .into_iter()
        .flat_map(|registrations| registrations.values())
        .filter(move |registration| dynamic_text_document_registration_allows_buffer(registration, buffer, adapter))
        .map(move |registration| AdapterServerCapabilities {
            server_capabilities: &registration.server_capabilities,
            code_action_kinds,
        });

    static_capabilities.into_iter().chain(dynamic_capabilities)
}

fn applicable_lsp_command_capabilities_for_buffer<'a, R>(
    local: &'a LocalLspStore,
    request: &'a R,
    buffer: &'a Buffer,
    adapter: &'a CachedLspAdapter,
    server: &'a LanguageServer,
) -> impl Iterator<Item = AdapterServerCapabilities<'a>>
where
    R: LspCommand,
{
    text_document_capabilities_for_buffer(local, <R::LspRequest as Request>::METHOD, buffer, adapter, server)
        .filter(move |capabilities| request.check_capabilities(*capabilities))
}

fn lsp_command_allowed_for_buffer<R>(
    local: &LocalLspStore,
    request: &R,
    buffer: &Buffer,
    adapter: &CachedLspAdapter,
    server: &LanguageServer,
) -> bool
where
    R: LspCommand,
{
    applicable_lsp_command_capabilities_for_buffer(local, request, buffer, adapter, server).next().is_some()
}

fn buffer_supports_lsp_formatting(
    local: &LocalLspStore,
    buffer: &Buffer,
    adapter: &CachedLspAdapter,
    server: &LanguageServer,
) -> bool {
    text_document_capabilities_for_buffer(local, "textDocument/formatting", buffer, adapter, server)
        .any(|capabilities| server_capabilities_support_formatting(capabilities.server_capabilities))
}

fn buffer_supports_lsp_range_formatting(
    local: &LocalLspStore,
    buffer: &Buffer,
    adapter: &CachedLspAdapter,
    server: &LanguageServer,
) -> bool {
    text_document_capabilities_for_buffer(local, "textDocument/rangeFormatting", buffer, adapter, server)
        .any(|capabilities| server_capabilities_support_range_formatting(capabilities.server_capabilities))
}

fn completion_trigger_characters_for_buffer(
    local: &LocalLspStore,
    server_id: LanguageServerId,
    adapter: &CachedLspAdapter,
    buffer: &Buffer,
) -> BTreeSet<String> {
    fn extend_triggers(triggers: &mut BTreeSet<String>, options: &lsp::CompletionOptions) {
        if let Some(characters) = &options.trigger_characters {
            triggers.extend(characters.iter().cloned());
        }
    }

    let mut triggers = BTreeSet::new();
    if let Some(options) = local
        .initial_server_capabilities
        .get(&server_id)
        .and_then(|capabilities| capabilities.completion_provider.as_ref())
    {
        extend_triggers(&mut triggers, options);
    }
    if let Some(registrations) = local
        .language_server_dynamic_registrations
        .get(&server_id)
        .and_then(|registrations| registrations.text_documents.get("textDocument/completion"))
    {
        for registration in registrations.values() {
            if dynamic_text_document_registration_allows_buffer(registration, buffer, adapter)
                && let Some(options) = registration.server_capabilities.completion_provider.as_ref()
            {
                extend_triggers(&mut triggers, options);
            }
        }
    }
    triggers
}

fn server_capabilities_support_formatting(capabilities: &lsp::ServerCapabilities) -> bool {
    matches!(
        capabilities.document_formatting_provider.as_ref(),
        Some(provider) if *provider != OneOf::Left(false)
    )
}

fn server_capabilities_support_range_formatting(capabilities: &lsp::ServerCapabilities) -> bool {
    matches!(
        capabilities.document_range_formatting_provider.as_ref(),
        Some(provider) if *provider != OneOf::Left(false)
    )
}

fn lsp_ranges_conflict(a: &lsp::Range, b: &lsp::Range) -> bool {
    if a.start == a.end || b.start == b.end { a.start <= b.end && b.start <= a.end } else { lsp_ranges_overlap(a, b) }
}

fn lsp_ranges_overlap(a: &lsp::Range, b: &lsp::Range) -> bool {
    a.start < b.end && b.start < a.end
}

async fn find_worktree_for_lsp_path(
    lsp_store: &WeakEntity<LspStore>,
    abs_path: &Path,
    cx: &AsyncApp,
) -> Result<Option<(Entity<Worktree>, Arc<RelPath>)>> {
    let (fs, worktree) = lsp_store.read_with(cx, |lsp_store, cx| {
        (Some(lsp_store.local.fs.clone()), lsp_store.worktree_store.read(cx).find_worktree(abs_path, cx))
    })?;
    match worktree {
        Some((worktree, relative_path)) => {
            let relative_path = normalize_lsp_relative_path(&worktree, abs_path, relative_path, cx).await?;
            Ok(Some((worktree, relative_path)))
        }
        None => {
            let Some(fs) = fs else {
                return Ok(None);
            };
            let Ok(canonical_path) = fs.canonicalize(abs_path).await else {
                return Ok(None);
            };
            let (worktree, mut scans) = lsp_store.read_with(cx, |lsp_store, cx| {
                let worktree_store = lsp_store.worktree_store.read(cx);
                if let Some(worktree) = worktree_store.find_worktree(&canonical_path, cx) {
                    return (Some(worktree), FuturesUnordered::new());
                }
                let scans = worktree_store
                    .worktrees()
                    .map(|worktree| {
                        let scan_complete = worktree.read(cx).scan_complete();
                        async move {
                            scan_complete.await;
                            worktree
                        }
                    })
                    .collect::<FuturesUnordered<_>>();
                (None, scans)
            })?;
            if worktree.is_some() {
                return Ok(worktree);
            }
            // Language servers may report files in symlinked external
            // directories by their canonical path. These directories are
            // known only after they are scanned. `scan_complete` resolves
            // immediately for worktrees that are not scanning.
            while let Some(worktree) = scans.next().await {
                let relative_path =
                    worktree.read_with(cx, |worktree, _| worktree.relative_path_for_external_abs_path(&canonical_path));
                if let Some(relative_path) = relative_path {
                    return Ok(Some((worktree, Arc::from(relative_path))));
                }
            }
            Ok(None)
        }
    }
}

async fn normalize_lsp_relative_path(
    worktree: &Entity<Worktree>,
    abs_path: &Path,
    relative_path: Arc<RelPath>,
    cx: &AsyncApp,
) -> Result<Arc<RelPath>> {
    let Some((fs, snapshot, worktree_root)) = worktree.read_with(cx, |worktree, _| {
        if worktree.fs_is_case_sensitive() {
            return None;
        }
        Some((worktree.fs().clone(), worktree.snapshot(), worktree.abs_path()))
    }) else {
        return Ok(relative_path);
    };
    if snapshot.entry_for_path(&relative_path).is_some() {
        return Ok(relative_path);
    }

    let mut normalized_path = RelPathBuf::new();
    let mut components = relative_path.components();
    while let Some(component) = components.next() {
        let mut exact_path = normalized_path.clone();
        exact_path.push_component(component)?;
        if snapshot.entry_for_path(&exact_path).is_some() {
            normalized_path = exact_path;
            continue;
        }
        let case_insensitive_match = snapshot
            .child_entries(&normalized_path)
            .find(|entry| entry.path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(component)))
            .map(|entry| entry.path.to_rel_path_buf());
        let Some(matched_path) = case_insensitive_match else {
            if let Ok(canonical_path) = fs.canonicalize(abs_path).await
                && let Ok(canonical_root) = fs.canonicalize(&worktree_root).await
                && let Ok(canonical_relative_path) = canonical_path.strip_prefix(&canonical_root)
                && let Ok(canonical_relative_path) = RelPath::new(canonical_relative_path)
            {
                return Ok(canonical_relative_path.into_arc());
            }
            exact_path.push(components.rest());
            return Ok(Arc::from(exact_path));
        };
        normalized_path = matched_path;
    }
    Ok(Arc::from(normalized_path))
}

fn subscribe_to_binary_statuses(languages: &Arc<LanguageRegistry>, cx: &Context<'_, LspStore>) -> Task<()> {
    let (mut server_statuses, subscription) = languages.language_server_binary_statuses();
    cx.spawn(async move |lsp_store, cx| {
        let _subscription = subscription;
        while let Some((source, server_name, binary_status)) = server_statuses.next().await {
            if lsp_store
                .update(cx, |lsp_store, cx| {
                    if source.is_some_and(|source| source != cx.entity_id())
                        || source.is_none() && !lsp_store.should_forward_untagged_binary_status(&server_name)
                    {
                        return;
                    }

                    cx.emit(LspStoreEvent::LanguageServerStatus {
                        // The binary might not have a language server id yet; receivers ignore it.
                        language_server_id: LanguageServerId(0),
                        name: Some(server_name),
                        status: LanguageServerStatusUpdate::Binary(binary_status),
                    });
                })
                .is_err()
            {
                break;
            }
        }
    })
}

fn lsp_workspace_diagnostics_refresh(
    registration_id: Option<String>,
    options: DiagnosticServerCapabilities,
    server: Arc<LanguageServer>,
    cx: &Context<'_, LspStore>,
) -> Option<WorkspaceRefreshTask> {
    let identifier = workspace_diagnostic_identifier(&options)?;
    let registration_id_shared = registration_id.as_ref().map(SharedString::from);

    let (progress_tx, mut progress_rx) = mpsc::channel(1);
    let (mut refresh_tx, mut refresh_rx) = mpsc::channel::<Option<oneshot::Sender<bool>>>(8);
    refresh_tx.try_send(None).ok();

    let timeout = LSP_REQUEST_TIMEOUT;

    let workspace_query_language_server = cx.spawn(async move |lsp_store, cx| {
        let mut attempts = 0;
        let max_attempts = 50;
        let retries_after_exhaustion = 3;
        let mut requests = 0;

        loop {
            let Some(completion_tx) = refresh_rx.next().await else {
                return;
            };
            let mut completion_txs = completion_tx.into_iter().collect::<Vec<_>>();
            let mut queued_completion_txs = Vec::<oneshot::Sender<bool>>::new();

            'request: loop {
                requests += 1;
                if attempts > max_attempts {
                    log::error!(
                        "Failed to pull workspace diagnostics {max_attempts} times, pausing until the next refresh"
                    );
                    for tx in completion_txs.drain(..).chain(queued_completion_txs.drain(..)) {
                        tx.send(false).ok();
                    }
                    attempts = max_attempts + 1 - retries_after_exhaustion;
                    break 'request;
                }
                let backoff_millis = (50 * (1 << attempts)).clamp(30, 1000);
                cx.background_executor().timer(Duration::from_millis(backoff_millis)).await;
                attempts += 1;

                // Absorb refresh requests that queued up in the meantime, so their
                // waiters are resolved by this attempt instead of waiting behind it.
                completion_txs.append(&mut queued_completion_txs);
                while let Ok(queued_refresh) = refresh_rx.try_recv() {
                    completion_txs.extend(queued_refresh);
                }

                let token = if let Some(registration_id) = &registration_id {
                    format!(
                        "workspace/diagnostic/{}/{requests}/{WORKSPACE_DIAGNOSTICS_TOKEN_START}{registration_id}",
                        server.server_id(),
                    )
                } else {
                    format!("workspace/diagnostic/{}/{requests}", server.server_id())
                };

                let Ok(previous_result_ids) = lsp_store.update(cx, |lsp_store, _| {
                    lsp_store.set_workspace_refresh_token(server.server_id(), &registration_id, Some(token.clone()));
                    lsp_store
                        .result_ids_for_workspace_refresh(server.server_id(), &registration_id_shared)
                        .into_iter()
                        .filter_map(|(abs_path, result_id)| {
                            let uri = file_path_to_lsp_url(&abs_path).ok()?;
                            Some(lsp::PreviousResultId { uri, value: result_id.to_string() })
                        })
                        .collect()
                }) else {
                    return;
                };

                progress_rx.try_recv().ok();
                let mut refresh_requested = false;
                let mut request = pin!(
                    server
                        .request::<lsp::WorkspaceDiagnosticRequest>(
                            lsp::WorkspaceDiagnosticParams {
                                previous_result_ids,
                                identifier: identifier.clone(),
                                work_done_progress_params: lsp::WorkDoneProgressParams::default(),
                                partial_result_params: lsp::PartialResultParams {
                                    partial_result_token: Some(lsp::ProgressToken::String(token)),
                                },
                            },
                            Duration::MAX,
                        )
                        .fuse()
                );
                let response_result = 'response: loop {
                    let mut inactivity_timer = pin!(server.request_timer(timeout).fuse());
                    loop {
                        let mut progress = pin!(progress_rx.next().fuse());
                        let mut refresh = pin!(refresh_rx.next().fuse());
                        select_biased! {
                            response = request => break 'response response,
                            new_progress = progress => match new_progress {
                                Some(()) => continue 'response,
                                None => return,
                            },
                            new_refresh = refresh => match new_refresh {
                                Some(completion_tx) => {
                                    refresh_requested = true;
                                    queued_completion_txs.extend(completion_tx);
                                }
                                None => return,
                            },
                            _ = inactivity_timer => {
                                // Release everyone waiting on this refresh, including waiters
                                // that queued up while the request was in flight, so they can
                                // fall back to cached diagnostics instead of waiting through
                                // every retry.
                                for tx in completion_txs
                                    .drain(..)
                                    .chain(queued_completion_txs.drain(..))
                                {
                                    tx.send(false).ok();
                                }
                                continue 'response;
                            }
                        }
                    }
                };
                if lsp_store
                    .update(cx, |lsp_store, _| {
                        lsp_store.set_workspace_refresh_token(server.server_id(), &registration_id, None);
                    })
                    .is_err()
                {
                    return;
                }

                // https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#diagnostic_refresh
                // >  If a server closes a workspace diagnostic pull request the client should re-trigger the request.
                match response_result {
                    ConnectionResult::Timeout => {
                        log::error!("Unexpected workspace diagnostics pull timeout without a request timer");
                        continue 'request;
                    }
                    ConnectionResult::ConnectionReset => {
                        log::error!("Server closed a workspace diagnostics pull request");
                        continue 'request;
                    }
                    ConnectionResult::Result(Err(e)) => {
                        if lsp_pull_cancelled_with_retrigger(&e) {
                            attempts = 0;
                        } else {
                            if should_log_lsp_response_error(&e) {
                                log::error!("Error during workspace diagnostics pull: {e:#}");
                            } else {
                                log::debug!("Workspace diagnostics pull denied: {e:#}");
                            }
                            for tx in completion_txs.drain(..) {
                                tx.send(false).ok();
                            }
                            if refresh_requested {
                                continue 'request;
                            }
                            break 'request;
                        }
                    }
                    ConnectionResult::Result(Ok(pulled_diagnostics)) => {
                        attempts = 0;
                        if lsp_store
                            .update(cx, |lsp_store, cx| {
                                lsp_store.apply_workspace_diagnostic_report(
                                    server.server_id(),
                                    pulled_diagnostics,
                                    registration_id_shared.clone(),
                                    cx,
                                )
                            })
                            .is_err()
                        {
                            return;
                        }
                        for tx in completion_txs.drain(..) {
                            tx.send(true).ok();
                        }
                    }
                }

                if refresh_requested {
                    continue 'request;
                }
                let mut repull_timer = pin!(cx.background_executor().timer(WORKSPACE_DIAGNOSTICS_REPULL_DELAY).fuse());
                let mut refresh = pin!(refresh_rx.next().fuse());
                select_biased! {
                    new_refresh = refresh => match new_refresh {
                        Some(completion_tx) => completion_txs.extend(completion_tx),
                        None => return,
                    },
                    _ = repull_timer => {}
                }
                continue 'request;
            }
        }
    });

    Some(WorkspaceRefreshTask {
        refresh_tx,
        progress_tx,
        current_request_token: None,
        task: workspace_query_language_server,
    })
}

const fn diagnostics_inter_file_dependencies(options: &DiagnosticServerCapabilities) -> bool {
    match options {
        lsp::DiagnosticServerCapabilities::Options(diagnostic_options) => diagnostic_options.inter_file_dependencies,
        lsp::DiagnosticServerCapabilities::RegistrationOptions(registration_options) => {
            registration_options.diagnostic_options.inter_file_dependencies
        }
    }
}

fn buffer_diagnostic_identifier(options: &DiagnosticServerCapabilities) -> Option<SharedString> {
    match &options {
        lsp::DiagnosticServerCapabilities::Options(diagnostic_options) => {
            diagnostic_options.identifier.as_deref().map(SharedString::new)
        }
        lsp::DiagnosticServerCapabilities::RegistrationOptions(registration_options) => {
            let diagnostic_options = &registration_options.diagnostic_options;
            diagnostic_options.identifier.as_deref().map(SharedString::new)
        }
    }
}

fn workspace_diagnostic_identifier(options: &DiagnosticServerCapabilities) -> Option<Option<String>> {
    match &options {
        lsp::DiagnosticServerCapabilities::Options(diagnostic_options) => {
            if !diagnostic_options.workspace_diagnostics {
                return None;
            }
            Some(diagnostic_options.identifier.clone())
        }
        lsp::DiagnosticServerCapabilities::RegistrationOptions(registration_options) => {
            let diagnostic_options = &registration_options.diagnostic_options;
            if !diagnostic_options.workspace_diagnostics {
                return None;
            }
            Some(diagnostic_options.identifier.clone())
        }
    }
}

fn resolve_word_completion(snapshot: &BufferSnapshot, completion: &mut Completion) {
    let CompletionSource::BufferWord { word_range, resolved } = &mut completion.source else {
        return;
    };
    if *resolved {
        return;
    }

    if completion.new_text != snapshot.text_for_range(word_range.clone()).collect::<String>() {
        return;
    }

    let mut offset = 0;
    for chunk in snapshot.chunks(word_range.clone(), LanguageAwareStyling { tree_sitter: true, diagnostics: true }) {
        let end_offset = offset + chunk.text.len();
        if let Some(highlight_id) = chunk.syntax_highlight_id {
            completion.label.runs.push((offset..end_offset, highlight_id));
        }
        offset = end_offset;
    }
    *resolved = true;
}

impl EventEmitter<LspStoreEvent> for LspStore {}

fn remove_empty_hover_blocks(mut hover: Hover) -> Option<Hover> {
    hover.contents.retain(|hover_block| !hover_block.text.trim().is_empty());
    if hover.contents.is_empty() { None } else { Some(hover) }
}

fn deduplicate_hovers(hovers: Vec<Hover>) -> Vec<Hover> {
    let mut unique_hovers = Vec::with_capacity(hovers.len());
    for hover in hovers {
        if !unique_hovers.iter().any(|unique: &Hover| unique.contents == hover.contents) {
            unique_hovers.push(hover);
        }
    }
    unique_hovers
}

async fn populate_labels_for_completions(
    new_completions: Vec<CoreCompletion>,
    language: Option<Arc<Language>>,
    lsp_adapter: Option<Arc<CachedLspAdapter>>,
) -> Vec<Completion> {
    let lsp_completions = new_completions
        .iter()
        .filter_map(|new_completion| {
            new_completion.source.lsp_completion(true).map(|lsp_completion| lsp_completion.into_owned())
        })
        .collect::<Vec<_>>();

    let mut labels = if let Some((language, lsp_adapter)) = language.as_ref().zip(lsp_adapter) {
        lsp_adapter.labels_for_completions(&lsp_completions, language).await.log_err().unwrap_or_default()
    } else {
        Vec::new()
    }
    .into_iter()
    .fuse();

    let mut completions = Vec::new();
    for completion in new_completions {
        match completion.source.lsp_completion(true) {
            Some(lsp_completion) => {
                let documentation = lsp_completion.documentation.clone().map(|docs| docs.into());

                let mut label = labels
                    .next()
                    .flatten()
                    .unwrap_or_else(|| CodeLabel::fallback_for_completion(&lsp_completion, language.as_deref()));
                ensure_uniform_list_compatible_label(&mut label);
                completions.push(Completion {
                    label,
                    documentation,
                    replace_range: completion.replace_range,
                    new_text: completion.new_text,
                    insert_text_mode: lsp_completion.insert_text_mode,
                    source: completion.source,
                    icon_path: None,
                    icon_color: None,
                    confirm: None,
                    match_start: None,
                    snippet_deduplication_key: None,
                    group: None,
                });
            }
            None => {
                let mut label = CodeLabel::plain(completion.new_text.clone(), None);
                ensure_uniform_list_compatible_label(&mut label);
                completions.push(Completion {
                    label,
                    documentation: None,
                    replace_range: completion.replace_range,
                    new_text: completion.new_text,
                    source: completion.source,
                    insert_text_mode: None,
                    icon_path: None,
                    icon_color: None,
                    confirm: None,
                    match_start: None,
                    snippet_deduplication_key: None,
                    group: None,
                });
            }
        }
    }
    completions
}

#[derive(Debug)]
pub enum LanguageServerToQuery {
    /// Query language servers in order of users preference, up until one capable of handling the request is found.
    FirstCapable,
    /// Query a specific language server.
    Other(LanguageServerId),
}

enum LanguageServerQueryOutcome<T> {
    Query(Arc<LanguageServer>),
    Respond(T),
}

#[derive(Default)]
struct RenamePathsWatchedForServer {
    did_rename: Vec<RenameActionPredicate>,
    will_rename: Vec<RenameActionPredicate>,
}

impl RenamePathsWatchedForServer {
    fn with_did_rename_patterns(mut self, did_rename: Option<&FileOperationRegistrationOptions>) -> Self {
        if let Some(did_rename) = did_rename {
            self.did_rename = did_rename.filters.iter().filter_map(|filter| filter.try_into().log_err()).collect();
        }
        self
    }
    fn with_will_rename_patterns(mut self, will_rename: Option<&FileOperationRegistrationOptions>) -> Self {
        if let Some(will_rename) = will_rename {
            self.will_rename = will_rename.filters.iter().filter_map(|filter| filter.try_into().log_err()).collect();
        }
        self
    }

    fn should_send_did_rename(&self, path: &str, is_dir: bool) -> bool {
        self.did_rename.iter().any(|pred| pred.eval(path, is_dir))
    }
    fn should_send_will_rename(&self, path: &str, is_dir: bool) -> bool {
        self.will_rename.iter().any(|pred| pred.eval(path, is_dir))
    }
}

impl TryFrom<&FileOperationFilter> for RenameActionPredicate {
    type Error = globset::Error;
    fn try_from(ops: &FileOperationFilter) -> Result<Self, globset::Error> {
        Ok(Self {
            kind: ops.pattern.matches.clone(),
            glob: GlobBuilder::new(&ops.pattern.glob)
                .case_insensitive(ops.pattern.options.as_ref().is_some_and(|ops| ops.ignore_case.unwrap_or(false)))
                .build()?
                .compile_matcher(),
        })
    }
}
struct RenameActionPredicate {
    glob: GlobMatcher,
    kind: Option<FileOperationPatternKind>,
}

impl RenameActionPredicate {
    // Returns true if language server should be notified
    fn eval(&self, path: &str, is_dir: bool) -> bool {
        self.kind.as_ref().is_none_or(|kind| {
            let expected_kind = if is_dir { FileOperationPatternKind::Folder } else { FileOperationPatternKind::File };
            kind == &expected_kind
        }) && self.glob.is_match(path)
    }
}

#[derive(Default)]
struct LanguageServerWatchedPaths {
    worktree_paths: FxHashMap<WorktreeId, LazyGlobSet>,
    abs_paths: FxHashMap<Arc<Path>, (LazyGlobSet, Task<()>)>,
}

#[derive(Default)]
struct LazyGlobSet {
    /// Globs keyed by registration ID.
    globs: FxHashMap<String, Vec<Glob>>,
    /// Compiled from `globs`, lazily on `is_match`. `None` when stale.
    compiled: Option<GlobSet>,
}

impl LazyGlobSet {
    fn add(&mut self, registration_id: &str, glob: Glob) {
        self.globs.entry(registration_id.to_string()).or_default().push(glob);
        self.compiled = None;
    }

    fn remove(&mut self, registration_id: &str) {
        if self.globs.remove(registration_id).is_some() {
            self.compiled = None;
        }
    }

    fn is_empty(&self) -> bool {
        self.globs.is_empty()
    }

    fn is_match<P: AsRef<Path>>(&mut self, path: P) -> bool {
        let compiled = self.compiled.get_or_insert_with(|| {
            let mut builder = GlobSetBuilder::new();
            for glob in self.globs.values().flatten() {
                builder.add(glob.clone());
            }
            builder.build().log_err().unwrap_or_default()
        });
        compiled.is_match(path)
    }
}

impl LanguageServerWatchedPaths {
    fn spawn_abs_path_watcher(
        abs_path: Arc<Path>,
        fs: Arc<dyn Fs>,
        language_server_id: LanguageServerId,
        cx: &Context<LspStore>,
    ) -> Task<()> {
        let lsp_store = cx.weak_entity();
        const LSP_ABS_PATH_OBSERVE: Duration = Duration::from_millis(100);

        cx.spawn({
            async move |_, cx| {
                async move {
                    let mut push_updates = cx
                        .background_spawn({
                            let abs_path = abs_path.clone();
                            async move { fs.watch(&abs_path, LSP_ABS_PATH_OBSERVE).await }
                        })
                        .await;
                    while let Some(update) = push_updates.0.next().await {
                        let action = lsp_store
                            .update(cx, |this, _| {
                                let local = &mut this.local;
                                let Some(watcher) = local.language_server_watched_paths.get_mut(&language_server_id)
                                else {
                                    return ControlFlow::Break(());
                                };
                                let Some((globs, _)) = watcher.abs_paths.get_mut(&abs_path) else {
                                    return ControlFlow::Break(());
                                };
                                let matching_entries =
                                    update.into_iter().filter(|event| globs.is_match(&event.path)).collect::<Vec<_>>();
                                this.lsp_notify_abs_paths_changed(language_server_id, matching_entries);
                                ControlFlow::Continue(())
                            })
                            .ok()?;

                        if action.is_break() {
                            break;
                        }
                    }
                    Some(())
                }
                .await;
            }
        })
    }
}

struct LspBufferSnapshot {
    version: i32,
    snapshot: TextBufferSnapshot,
}

/// A prompt requested by LSP server.
#[derive(Clone, Debug)]
pub struct LanguageServerPromptRequest {
    pub id: usize,
    pub level: PromptLevel,
    pub message: String,
    pub actions: Vec<MessageActionItem>,
    pub lsp_name: String,
    pub(crate) response_channel: async_channel::Sender<MessageActionItem>,
}

impl LanguageServerPromptRequest {
    pub fn new(
        level: PromptLevel,
        message: String,
        actions: Vec<MessageActionItem>,
        lsp_name: String,
        response_channel: async_channel::Sender<MessageActionItem>,
    ) -> Self {
        let id = NEXT_PROMPT_REQUEST_ID.fetch_add(1, atomic::Ordering::AcqRel);
        LanguageServerPromptRequest { id, level, message, actions, lsp_name, response_channel }
    }
    /// Whether showing this prompt would repeat `visible`: both offer no actions and have the
    /// same server, level and message.
    pub fn repeats(&self, visible: &Self) -> bool {
        self.actions.is_empty()
            && visible.actions.is_empty()
            && self.level == visible.level
            && self.lsp_name == visible.lsp_name
            && self.message == visible.message
    }

    pub async fn respond(self, index: usize) -> Option<()> {
        if let Some(response) = self.actions.into_iter().nth(index) {
            self.response_channel.send(response).await.ok()
        } else {
            None
        }
    }
}
impl PartialEq for LanguageServerPromptRequest {
    fn eq(&self, other: &Self) -> bool {
        self.message == other.message && self.actions == other.actions
    }
}

#[derive(Clone, Debug)]
pub struct LanguageServerShowDocumentRequest {
    pub uri: lsp::Uri,
    pub external: bool,
    pub take_focus: bool,
    pub selection: Option<lsp::Range>,
    pub(crate) response_channel: async_channel::Sender<bool>,
}

impl LanguageServerShowDocumentRequest {
    pub fn respond(self, success: bool) {
        self.response_channel.try_send(success).ok();
    }
}

impl PartialEq for LanguageServerShowDocumentRequest {
    fn eq(&self, other: &Self) -> bool {
        self.uri == other.uri
            && self.external == other.external
            && self.take_focus == other.take_focus
            && self.selection == other.selection
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LanguageServerLogType {
    Log(MessageType),
    Trace { verbose_info: Option<String> },
}

pub struct WorkspaceRefreshTask {
    refresh_tx: mpsc::Sender<Option<oneshot::Sender<bool>>>,
    progress_tx: mpsc::Sender<()>,
    current_request_token: Option<String>,
    #[allow(dead_code)]
    task: Task<()>,
}

pub enum LanguageServerState {
    Starting {
        startup: Task<Option<Arc<LanguageServer>>>,
        /// List of language servers that will be added to the workspace once it's initialization completes.
        pending_workspace_folders: Arc<Mutex<BTreeSet<Uri>>>,
    },

    Running {
        adapter: Arc<CachedLspAdapter>,
        server: Arc<LanguageServer>,
        simulate_disk_based_diagnostics_completion: Option<Task<()>>,
        workspace_diagnostics_refresh_tasks: FxHashMap<Option<String>, WorkspaceRefreshTask>,
    },
}

impl LanguageServerState {
    fn add_workspace_folder(&self, uri: Uri) {
        match self {
            LanguageServerState::Starting { pending_workspace_folders, .. } => {
                pending_workspace_folders.lock().insert(uri);
            }
            LanguageServerState::Running { server, .. } => {
                server.add_workspace_folder(uri);
            }
        }
    }
    fn _remove_workspace_folder(&self, uri: Uri) {
        match self {
            LanguageServerState::Starting { pending_workspace_folders, .. } => {
                pending_workspace_folders.lock().remove(&uri);
            }
            LanguageServerState::Running { server, .. } => server.remove_workspace_folder(uri),
        }
    }
}

impl fmt::Debug for LanguageServerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LanguageServerState::Starting { .. } => f.debug_struct("LanguageServerState::Starting").finish(),
            LanguageServerState::Running { .. } => f.debug_struct("LanguageServerState::Running").finish(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct LanguageServerProgress {
    pub is_disk_based_diagnostics_progress: bool,
    pub is_cancellable: bool,
    pub title: Option<String>,
    pub message: Option<String>,
    pub percentage: Option<usize>,
    #[serde(skip_serializing)]
    pub last_update_at: Instant,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize)]
pub struct DiagnosticSummary {
    pub error_count: usize,
    pub warning_count: usize,
}

impl DiagnosticSummary {
    pub fn new<'a, T: 'a>(diagnostics: impl IntoIterator<Item = &'a DiagnosticEntry<T>>) -> Self {
        let mut this = Self { error_count: 0, warning_count: 0 };

        for entry in diagnostics {
            if entry.diagnostic.is_primary {
                match entry.diagnostic.severity {
                    DiagnosticSeverity::ERROR => this.error_count += 1,
                    DiagnosticSeverity::WARNING => this.warning_count += 1,
                    _ => {}
                }
            }
        }

        this
    }

    pub const fn is_empty(&self) -> bool {
        self.error_count == 0 && self.warning_count == 0
    }
}

#[derive(Clone, Debug)]
pub enum CompletionDocumentation {
    /// There is no documentation for this completion.
    Undocumented,
    /// A single line of documentation.
    SingleLine(SharedString),
    /// Multiple lines of plain text documentation.
    MultiLinePlainText(SharedString),
    /// Markdown documentation.
    MultiLineMarkdown(SharedString),
    /// Both single line and multiple lines of plain text documentation.
    SingleLineAndMultiLinePlainText { single_line: SharedString, plain_text: Option<SharedString> },
}

impl From<lsp::Documentation> for CompletionDocumentation {
    fn from(docs: lsp::Documentation) -> Self {
        match docs {
            lsp::Documentation::String(text) => {
                if text.lines().count() <= 1 {
                    CompletionDocumentation::SingleLine(text.trim().to_string().into())
                } else {
                    CompletionDocumentation::MultiLinePlainText(text.into())
                }
            }

            lsp::Documentation::MarkupContent(lsp::MarkupContent { kind, value }) => match kind {
                lsp::MarkupKind::PlainText => {
                    if value.lines().count() <= 1 {
                        CompletionDocumentation::SingleLine(value.into())
                    } else {
                        CompletionDocumentation::MultiLinePlainText(value.into())
                    }
                }

                lsp::MarkupKind::Markdown => CompletionDocumentation::MultiLineMarkdown(value.into()),
            },
        }
    }
}

pub enum ResolvedHint {
    Resolved(InlayHint),
    Resolving(Shared<Task<Option<InlayHint>>>),
}

pub fn glob_literal_prefix(glob: &Path) -> PathBuf {
    glob.components()
        .take_while(|component| match component {
            path::Component::Normal(part) => !part.to_string_lossy().contains(['*', '?', '{', '}']),
            _ => true,
        })
        .collect()
}

pub struct LocalLspAdapterDelegate {
    lsp_store: WeakEntity<LspStore>,
    worktree: worktree::Snapshot,
    fs: Arc<dyn Fs>,
    language_registry: Arc<LanguageRegistry>,
    load_shell_env_task: Shared<Task<Option<FxHashMap<String, String>>>>,
}

impl LocalLspAdapterDelegate {
    pub fn new(
        language_registry: Arc<LanguageRegistry>,
        environment: &Entity<ProjectEnvironment>,
        lsp_store: WeakEntity<LspStore>,
        worktree: &Entity<Worktree>,
        fs: Arc<dyn Fs>,
        cx: &mut App,
    ) -> Arc<Self> {
        let load_shell_env_task = environment.update(cx, |env, cx| env.worktree_environment(worktree.clone(), cx));

        Arc::new(Self { lsp_store, worktree: worktree.read(cx).snapshot(), fs, language_registry, load_shell_env_task })
    }

    pub fn from_local_lsp(local: &LocalLspStore, worktree: &Entity<Worktree>, cx: &mut App) -> Arc<Self> {
        Self::new(local.languages.clone(), &local.environment, local.weak.clone(), worktree, local.fs.clone(), cx)
    }
}

#[async_trait]
impl LspAdapterDelegate for LocalLspAdapterDelegate {
    fn worktree_id(&self) -> WorktreeId {
        self.worktree.id()
    }

    fn worktree_root_path(&self) -> &Path {
        self.worktree.abs_path().as_ref()
    }

    fn resolve_relative_path(&self, path: PathBuf) -> PathBuf {
        self.worktree.resolve_relative_path(path)
    }

    async fn shell_env(&self) -> FxHashMap<String, String> {
        let task = self.load_shell_env_task.clone();
        task.await.unwrap_or_default()
    }

    async fn which(&self, command: &OsStr) -> Option<PathBuf> {
        let mut worktree_abs_path = self.worktree_root_path().to_path_buf();
        if self.fs.is_file(&worktree_abs_path).await {
            worktree_abs_path.pop();
        }

        let env = self.shell_env().await;

        let shell_path = env.get("PATH").cloned();

        which::which_in(command, shell_path.as_ref(), worktree_abs_path).ok()
    }

    async fn try_exec(&self, command: LanguageServerBinary) -> Result<()> {
        let mut working_dir = self.worktree_root_path().to_path_buf();
        if self.fs.is_file(&working_dir).await {
            working_dir.pop();
        }
        let output = command::new_command(&command.path)
            .args(command.arguments)
            .envs(command.env.clone().unwrap_or_default())
            .current_dir(working_dir)
            .output()
            .await?;

        anyhow::ensure!(
            output.status.success(),
            "{}, stdout: {:?}, stderr: {:?}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    fn status_source_id(&self) -> gpui::EntityId {
        self.lsp_store.entity_id()
    }

    fn update_status(&self, server_name: LanguageServerName, status: language::BinaryStatus) {
        self.language_registry.update_lsp_binary_status_for_entity(self.status_source_id(), server_name, status);
    }

    fn registered_lsp_adapters(&self) -> Vec<Arc<dyn LspAdapter>> {
        self.language_registry
            .all_lsp_adapters()
            .into_iter()
            .map(|adapter| adapter.adapter.clone() as Arc<dyn LspAdapter>)
            .sorted_by_key(|adapter| adapter.name())
            .collect()
    }

    async fn read_text_file(&self, path: &RelPath) -> Result<String> {
        let entry =
            self.worktree.entry_for_path(path).with_context(|| format!("no worktree entry for path {path:?}"))?;
        let abs_path = self.worktree.absolutize(&entry.path);
        self.fs.load(&abs_path).await
    }
}

async fn populate_labels_for_symbols(
    symbols: Vec<CoreSymbol>,
    language_registry: &Arc<LanguageRegistry>,
    lsp_adapter: Option<Arc<CachedLspAdapter>>,
    output: &mut Vec<Symbol>,
) {
    #[allow(clippy::mutable_key_type)]
    let mut symbols_by_language = FxHashMap::<Option<Arc<Language>>, Vec<CoreSymbol>>::default();

    let mut unknown_paths = BTreeSet::<Arc<str>>::new();
    for symbol in symbols {
        let Some(file_name) = symbol.path.file_name() else {
            continue;
        };
        let language = language_registry.load_language_for_file_path(Path::new(file_name)).await.ok().or_else(|| {
            unknown_paths.insert(file_name.into());
            None
        });
        symbols_by_language.entry(language).or_default().push(symbol);
    }

    for unknown_path in unknown_paths {
        log::info!("no language found for symbol in file {unknown_path:?}");
    }

    let mut label_params = Vec::new();
    for (language, mut symbols) in symbols_by_language {
        label_params.clear();
        label_params.extend(symbols.iter_mut().map(|symbol| language::Symbol {
            name: mem::take(&mut symbol.name),
            kind: symbol.kind,
            container_name: symbol.container_name.take(),
        }));

        let mut labels = Vec::new();
        if let Some(language) = language {
            let lsp_adapter =
                lsp_adapter.clone().or_else(|| language_registry.lsp_adapters(&language.name()).first().cloned());
            if let Some(lsp_adapter) = lsp_adapter {
                labels = lsp_adapter.labels_for_symbols(&label_params, &language).await.log_err().unwrap_or_default();
            }
        }

        for ((symbol, language::Symbol { name, container_name, .. }), label) in
            symbols.into_iter().zip(label_params.drain(..)).zip(labels.into_iter().chain(iter::repeat(None)))
        {
            output.push(Symbol {
                language_server_name: symbol.language_server_name,
                source_worktree_id: symbol.source_worktree_id,
                source_language_server_id: symbol.source_language_server_id,
                path: symbol.path,
                label: label.unwrap_or_else(|| CodeLabel::plain(name.clone(), None)),
                name,
                kind: symbol.kind,
                range: symbol.range,
                container_name,
            });
        }
    }
}

pub(crate) fn collapse_newlines(text: &str, separator: &str) -> String {
    text.lines().map(|line| line.trim()).filter(|line| !line.is_empty()).join(separator)
}

/// Converts the related information of a published diagnostic, putting the locations
/// of the document it was published for into that document's coordinates so that they
/// are converted and followed like the diagnostic's own range.
fn related_information_from_lsp(
    diagnostic: &lsp::Diagnostic,
    document_uri: &lsp::Uri,
) -> Option<Arc<[RelatedInformation<Unclipped<PointUtf16>>]>> {
    let infos = diagnostic.related_information.as_ref()?;
    if infos.is_empty() {
        return None;
    }
    Some(
        infos
            .iter()
            .map(|info| RelatedInformation {
                location: if &info.location.uri == document_uri {
                    RelatedLocation::InBuffer(range_from_lsp(info.location.range))
                } else {
                    RelatedLocation::InAnotherFile(info.location.clone())
                },
                message: info.message.clone(),
            })
            .collect(),
    )
}

fn include_text(server: &lsp::LanguageServer) -> Option<bool> {
    match server.capabilities().text_document_sync.as_ref()? {
        lsp::TextDocumentSyncCapability::Options(opts) => match opts.save.as_ref()? {
            // Server wants didSave but didn't specify includeText.
            lsp::TextDocumentSyncSaveOptions::Supported(true) => Some(false),
            // Server doesn't want didSave at all.
            lsp::TextDocumentSyncSaveOptions::Supported(false) => None,
            // Server provided SaveOptions.
            lsp::TextDocumentSyncSaveOptions::SaveOptions(save_options) => {
                Some(save_options.include_text.unwrap_or(false))
            }
        },
        // We do not have any save info. Kind affects didChange only.
        lsp::TextDocumentSyncCapability::Kind(_) => None,
    }
}

/// Completion items are displayed in a `UniformList`.
/// Usually, those items are single-line strings, but in LSP responses,
/// completion items `label`, `detail` and `label_details.description` may contain newlines or long spaces.
/// Many language plugins construct these items by joining these parts together, and we may use `CodeLabel::fallback_for_completion` that uses `label` at least.
/// All that may lead to a newline being inserted into resulting `CodeLabel.text`, which will force `UniformList` to bloat each entry to occupy more space,
/// breaking the completions menu presentation.
///
/// Sanitize the text to ensure there are no newlines, or, if there are some, remove them and also remove long space sequences if there were newlines.
pub fn ensure_uniform_list_compatible_label(label: &mut CodeLabel) {
    let mut new_text = String::with_capacity(label.text.len());
    let mut offset_map = vec![0; label.text.len() + 1];
    let mut last_char_was_space = false;
    let mut new_idx = 0;
    let chars = label.text.char_indices().fuse();
    let mut newlines_removed = false;

    for (idx, c) in chars {
        offset_map[idx] = new_idx;

        match c {
            '\r' | '\n' if last_char_was_space => {
                newlines_removed = true;
            }
            '\t' | ' ' if last_char_was_space => {}
            '\r' | '\n' if !last_char_was_space => {
                new_text.push(' ');
                new_idx += 1;
                last_char_was_space = true;
                newlines_removed = true;
            }
            ' ' | '\t' => {
                new_text.push(' ');
                new_idx += 1;
                last_char_was_space = true;
            }
            _ => {
                new_text.push(c);
                new_idx += c.len_utf8();
                last_char_was_space = false;
            }
        }
    }
    offset_map[label.text.len()] = new_idx;

    // Only modify the label if newlines were removed.
    if !newlines_removed {
        return;
    }

    let last_index = new_idx;
    let mut run_ranges_errors = Vec::new();
    label.runs.retain_mut(|(range, _)| {
        match offset_map.get(range.start) {
            Some(&start) => range.start = start,
            None => {
                run_ranges_errors.push(range.clone());
                return false;
            }
        }

        match offset_map.get(range.end) {
            Some(&end) => range.end = end,
            None => {
                run_ranges_errors.push(range.clone());
                range.end = last_index;
            }
        }
        true
    });
    if !run_ranges_errors.is_empty() {
        log::error!("Completion label has errors in its run ranges: {run_ranges_errors:?}, label text: {}", label.text);
    }

    let mut wrong_filter_range = None;
    if label.filter_range == (0..label.text.len()) {
        label.filter_range = 0..new_text.len();
    } else {
        let mut original_filter_range = Some(label.filter_range.clone());
        match offset_map.get(label.filter_range.start) {
            Some(&start) => label.filter_range.start = start,
            None => {
                wrong_filter_range = original_filter_range.take();
                label.filter_range.start = last_index;
            }
        }

        match offset_map.get(label.filter_range.end) {
            Some(&end) => label.filter_range.end = end,
            None => {
                wrong_filter_range = original_filter_range.take();
                label.filter_range.end = last_index;
            }
        }
    }
    if let Some(wrong_filter_range) = wrong_filter_range {
        log::error!("Completion label has an invalid filter range: {wrong_filter_range:?}, label text: {}", label.text);
    }

    label.text = new_text;
}

/// Apply edits to the buffer that will become part of the formatting transaction.
/// Fails if the buffer has been edited since the start of that transaction.
fn extend_formatting_transaction(
    buffer: &FormattableBuffer,
    formatting_transaction_id: text::TransactionId,
    cx: &mut AsyncApp,
    operation: impl FnOnce(&mut Buffer, &mut Context<Buffer>),
) -> anyhow::Result<()> {
    buffer.handle.update(cx, |buffer, cx| {
        let last_transaction_id = buffer.peek_undo_stack().map(|t| t.transaction_id());
        if last_transaction_id != Some(formatting_transaction_id) {
            anyhow::bail!("Buffer edited while formatting. Aborting")
        }
        buffer.start_transaction();
        operation(buffer, cx);
        if let Some(transaction_id) = buffer.end_transaction(cx) {
            buffer.merge_transactions(transaction_id, formatting_transaction_id);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_moves_lists_the_renamed_files() {
        let edit: lsp::WorkspaceEdit = serde_json::from_value(serde_json::json!({"documentChanges": [
            {"kind": "rename", "oldUri": "file:///p/report.rs", "newUri": "file:///p/summary.rs"},
            {"textDocument": {"uri": "file:///p/main.rs", "version": null}, "edits": []},
            {"kind": "delete", "uri": "file:///p/old.rs"},
        ]}))
        .unwrap();
        assert_eq!(file_moves(&edit), [(PathBuf::from("/p/report.rs"), PathBuf::from("/p/summary.rs"))]);
        assert_eq!(file_moves(&lsp::WorkspaceEdit::default()), []);
    }

    #[test]
    fn prompt_repeats_only_an_actionless_prompt_with_the_same_server_level_and_message() {
        let prompt = |level, message: &str, lsp_name: &str, actions: &[&str]| {
            let actions = actions
                .iter()
                .map(|title| MessageActionItem {
                    title: (*title).to_owned(),
                    properties: std::collections::HashMap::default(),
                })
                .collect();
            LanguageServerPromptRequest::new(
                level,
                message.to_owned(),
                actions,
                lsp_name.to_owned(),
                async_channel::bounded(1).0,
            )
        };
        let visible = prompt(PromptLevel::Warning, "theme not found", "json", &[]);
        assert!(prompt(PromptLevel::Warning, "theme not found", "json", &[]).repeats(&visible));
        assert!(!prompt(PromptLevel::Critical, "theme not found", "json", &[]).repeats(&visible));
        assert!(!prompt(PromptLevel::Warning, "other", "json", &[]).repeats(&visible));
        assert!(!prompt(PromptLevel::Warning, "theme not found", "yaml", &[]).repeats(&visible));
        // Prompts that ask for a choice stay independent.
        assert!(!prompt(PromptLevel::Warning, "theme not found", "json", &["Retry"]).repeats(&visible));
        let visible_with_action = prompt(PromptLevel::Warning, "theme not found", "json", &["Retry"]);
        assert!(!prompt(PromptLevel::Warning, "theme not found", "json", &[]).repeats(&visible_with_action));
    }
}
