# Editor

## Behaviour

- There is no bracket colorization (rainbow brackets). Bracket queries are
  used only for matching, autoclose and navigation; `brackets.scm` has no
  `rainbow.exclude` markers.
- Occurrence highlights — LSP document highlights (read/write symbol
  occurrences) and selected-text occurrence highlights — only run in
  single-file editors. Multibuffers (project search, find references, etc.)
  already highlight their matches, and stacking occurrence highlights on top
  made results unreadable. The selection itself and bracket highlights still
  show everywhere.
- Only one kind of occurrence highlight shows at a time: if a language server
  for the file supports document highlights, those are used and selected-text
  highlights are off; otherwise selected-text highlights are the fallback.
  Having both on the same page was messy.
- In a single-file editor, both kinds of occurrence highlights are also
  suppressed while buffer search is showing matches, so only the matches are
  highlighted and nothing can be confused with them. They come back once the
  matches are cleared (search dismissed, or the query finds nothing).
- Copy Reference (right click, `editor::CopyReference`, no key) copies what is at the caret as IntelliJ does:
  `package.Class`, `package.Class#member`, with the types of the parameters if the class has several methods of that
  name. Java only (`project::java_reference`, no language server), at declarations and uses, also of the JDK and
  libraries. Local variables, parameters, other text and other languages give `path:line`. A toast shows what was
  copied. A name that isn't certain is not copied, and the toast says why.
- Hovering a gutter row (after a short delay) shows a bookmark-icon button left
  of the line number. Clicking it copies the worktree-relative `path:line` to
  the clipboard. If the newest selection
  spans multiple lines and covers the clicked row, it copies `path:start-end`
  instead (same format as `editor::CopyFileLocation`). After copying, the
  button turns into a green check ("Copied!") for 2s, staying visible even
  after the mouse leaves, matching the shared copy-button feedback. The button is hidden for
  buffers without a worktree file, on rows with a run indicator, on the left
  side of a split diff, and in editors that hide runnables (previews).
  Singleton editors always reserve gutter space for it. The button (like run
  indicators, which share the slot) is centered between the git strip and the
  line numbers, so the gap stays even when numbers fill their column (1000+
  line files).
  The gutter right-click menu has a matching "Copy File Location" entry with
  the same row/selection behaviour.
- The imports of a file fold to `import ⋯` when it opens, as in IntelliJ (Java, Go, Rust, Python,
  JavaScript and TypeScript; `language::import_blocks` finds them in the syntax tree, so no language
  server is needed). A block on one line stays, as does one the cursor is sent to. It happens once per
  file and pane: reopening the file restores the folds it was left with. The gutter arrow folds and
  unfolds the block at any time.
- No vertical scrollbar: the minimap is the vertical scroll widget. The
  markers the scrollbar used to carry are drawn on the minimap, aligned with
  the minimap row of their line (so clicking a marker lands on it): cursor
  lines as a faint full-width band, git hunks as a thin bar on the left edge,
  search/selection/symbol occurrences and diagnostics as two lanes on the
  right edge. All marker kinds are always on (git hunks only when git diff is
  enabled); there are no editor `scrollbar` settings. In files longer than
  the minimap, off-screen markers scroll in with the minimap. Editors without
  a minimap have no vertical scroll widget.
- Fixed editor behaviour, with no settings: blinking bar cursor with movement
  animation; full-width current-line highlight; rounded selections (editor
  and terminal); selected-text occurrence highlights on; 75ms LSP document
  highlight debounce; hover popover on, sticky, 300ms show and hide delays;
  snippets sorted inline with other completions; 3-line vertical scroll
  margin; full editors scroll one page past the last line. The minimap shows
  only in the active editor, up to 80 columns wide, with an always-visible
  borderless thumb. Right-clicking it offers "Hide Minimap"; the text's
  right-click menu has "Hide Minimap" / "Show Minimap" (`editor::ToggleMinimap`,
  also in the View menu). It applies to every editor and is kept across restarts
  (the file `minimap-off` in the data folder). While it is off, its markers are
  gone too and there is no vertical scroll widget.
- The editor has no settings at all (no `EditorSettingsContent` or
  `EditorSettings`). Also fixed:
  - Mouse: alt adds cursors, cmd/ctrl follows links; shift+cmd/ctrl or
    shift+alt starts a columnar selection. Alt scrolls 4x faster. Clicks never
    autoscroll. No drag-and-drop of selected text and no middle-click paste.
    Double-click in a multibuffer selects a word like in a single file.
  - Search: starts with no options set, searches as you type, wraps around,
    no smartcase, and the status bar search button is always shown. Search
    seeds its query from the word under the cursor.
  - Enter in project search goes to the first match once there are results, unless the query was changed or
    `cmd-shift-f` was pressed in the meantime.
  - Project search results can't be edited until a plain click into a line or Enter on one, so that a stray key changes
    no file. An ignored key shows a small hint. Going back to a search field or a new search locks them again. Dragging,
    shift, alt and cmd clicks, the gutter, folding and next / previous match don't unlock. Replace, Replace All, undo,
    redo and Save work while locked. The usages' "Show Code" is not locked: nothing but a click or Enter leads there.
  - `cmd-shift-f` and `cmd-shift-r` in the Project panel search the selected folders, like Find in Folder
    (`cmd-alt-shift-f`, always a new tab): they are in the include field, as `folder/**`, since a plain path would match
    at any depth. A selected file or the project itself searches everything. Libraries can't be searched; that is said.
    Pressed elsewhere, the shortcuts take a folder's filter out again and put back what was there; a typed filter
    stays. Only `cmd-shift-r` inside of the search tab keeps the folder, so that it replaces in what is shown. A filter
    only works while the filter row is shown.
  - Navigation: go to definition shows the usages when it finds nothing else
    than the name itself, and centers the target. Results open in a multibuffer
    unless the action asks for the picker (`open_results_in`).
  - The popup that lists usages, definitions or implementations is as wide as its longest row needs, up to the window.
    Its sides, lower edge and lower corners can be dragged. It stays centered, never gets larger than the window, and
    the size is kept across restarts (`<data dir>/usages-popup-size`); a double click on an edge goes back to the
    default. A drag sideways leaves the height to the number of rows.
  - A row that is too long always shows the match, with what follows it for up to a third of the row: the start of the
    line is cut with "…", then the end. The whole line is in a tooltip.
  - Usages of several kinds (`languages.md`) are listed in groups with a title and their number, writes first; the same
    kind only has no title. Writes have their own title color and the background of a write in the editor. "Only
    Writes" beside the filter hides the rest, but not uncertain writes. The first usage is selected, not the initial
    value.
  - The usages tab (`alt-f7`, or the arrow beside the filter of the popup, which shows the same list in a tab) is a
    light list: kind, file, line. Groups and files fold by their header, Left and Right, or Expand All and Collapse All.
    A file is in every group that it has places of. Imports and the declaration come last, after the uncertain places:
    they are no usages and aren't counted. Without kinds (other languages, implementations, definitions) it is by file.
    - A click or Enter goes to a place, with cmd in the pane beside. The lines follow edits. The same search again
      takes the place of the earlier list and keeps what is folded.
    - "Show Code" opens the places with the code around them, to edit or search it there. That tab keeps the files
      whole, as a file can't be in it twice: writes have the background of a write, and "5 writes" lists them apart.
  - Show Code Actions says "No code actions here" in a toast when there are none.
  - LSP: diagnostics down to hints; inline code actions; document colors as
    inlays only; document links on.
  - Completions: kind letter always shown, details left-aligned, no scrollbar.
  - Multibuffers: 5 lines of excerpt context (`EXCERPT_CONTEXT_LINES`); expand
    by 5 lines. Highlighted text keeps an APCA contrast of at least 45.
  - Diffs open split, and fall back to unified below 100 columns. The
    unified/split toggle is a session-wide choice (`GlobalDiffViewStyle`): it
    switches every open diff view and applies to new ones, and is not saved.
- The minimap runs the full card height. The minimap thumb, its markers and the
  current-line highlight are plain square quads.
- Minimap text is drawn as blocks, not glyphs: each run of non-whitespace
  characters is one faded quad in its syntax color, on a one-cell-per-character
  grid (`WindowTextSystem::layout_monospace_line`, `ShapedLine::paint_blocks`).
  Its lines are never shaped by CoreText and it paints far fewer primitives.
  Laid-out minimap rows are kept across frames (`MinimapRowCache`) while the
  display snapshot would produce the same chunks (`same_chunks_as`: buffer
  edit/non-text counts, display map layer versions, highlights by content), so
  scrolling or a cursor blink only lays out rows that come into view. The
  theme is fixed for the process, so it isn't part of that check.
- The horizontal scrollbar matches the `ui` scrollbars (project panel): no
  track, a thin rounded thumb inset in a 14px hitbox.
  It auto-shows while scrolling or when the buffer has markers (git hunks,
  highlights, diagnostics, off-screen cursors). Panels and the terminal
  default their scrollbars to `auto` instead of inheriting from the editor;
  panels and the terminal have no `scrollbar` setting (always `auto`), and
  the project panel always scrolls horizontally for long file names.
- No sticky scroll: enclosing outline items are never pinned to the top of
  the editor (removed with its `sticky_scroll` setting). Multibuffer sticky
  buffer headers are a separate feature and remain.
- A multibuffer header's "Open File" button (or its addon label, e.g. "Open
  Revision") only shows while the header is hovered, on every header alike,
  with no key binding. Opening from a multibuffer is mouse-only (header
  button/filename, gutter line number, double-click): there is no
  `OpenExcerpts` action, and it always opens one buffer with one cursor at
  the clicked spot, never the multibuffer's selections.
- A multibuffer header's context menu ends with a "Fold All" / "Unfold All"
  group (every file in the multibuffer). Addons can drop its project-tree
  entries (Reveal In Project Panel, Open in Terminal) via
  `shows_project_file_actions`.
- Smooth scrolling is always on, with no setting. Jumps (page/half-page
  scrolls and autoscroll to the cursor: search, go-to-definition, `G`) move
  the scroll anchor at once; only drawing trails it, easing out (cubic) to ~95% in `motion::NAVIGATION`.
  Everything except painting (selections, events, saved position, LSP
  ranges) sees the destination immediately. Jumps of one row snap, so typing
  or stepping past the viewport edge never lags; jumps longer than a screen
  skip ahead and animate only the last screen. A new jump mid-animation starts
  from the drawn position. Both sides of a split diff animate together. Mouse
  and trackpad scrolling are not animated.
- Cursor animation (neovide-style trail) keeps the vscode-neovide-cursor
  timing proportions, scaled so a long move is ~95% there in
  `motion::NAVIGATION` (90ms). Each corner axis is a critically damped
  `gpui::SpringConfig` (`critically_damped(length)`);
  the trail logic (per-corner lengths, snapping) stays in `cursor_motion`.
- No mouse-wheel zoom: Cmd/Ctrl+scroll scrolls like a plain scroll and never
  changes the buffer font size (removed with its `mouse_wheel_zoom` setting).
- The gutter has no settings: line numbers (with space reserved for 4
  digits), runnables, implementation icons (`languages.md`), fold toggles and default-width git diff strips are
  always shown. There is no `gutter` settings block and no
  `editor::ToggleLineNumbers` action or keybinding.
- Gutter line numbers are always absolute. Relative line numbers are removed
  (no `relative_line_numbers` setting, no `editor::ToggleRelativeLineNumbers`).
- No signature help: no popup, actions, keybindings or settings. The LSP
  `textDocument/signatureHelp` request isn't sent, the client capability isn't
  advertised. Use go-to-definition or
  hover to see a function's parameters.
- Code lenses only appear in the hover popover: never as lines in the editor
  or in the code action menu. Lenses whose range covers the hovered position
  (i.e. hovering a definition's name) show as a clickable row at the top of
  the LSP hover popover, above the signature and docs; they're fetched and
  resolved alongside the hover request. Always on whenever a language server
  provides lenses: there is no `code_lens` setting or `editor::ToggleCodeLens`
  action. rust-analyzer's reference lenses are left out, as they are the usage
  counts at the ends of lines (see `languages.md`).
- Inlay hints and LSP semantic highlights are always on whenever a language
  server provides them; stop the server to get rid of them. Semantic tokens
  are requested only for languages with semantic token rules (see
  `configuration.md`); other languages never send semantic token requests. Semantic tokens always layer on top of tree-sitter
  highlighting, never replace it. There is no `semantic_tokens` setting, no
  `inlay_hints.enabled` / `inlay_hints.toggle_on_modifiers_press`, no
  `editor::ToggleInlayHints` / `editor::ToggleSemanticHighlights` action or
  keybinding. The per-kind `inlay_hints.show_*`
  filters, background and debounce settings remain.
- The hover popover's code lens row renders in the UI font, like the outline
  panel; the signature and docs below it use the shared hover markdown style.
- No breadcrumbs in editors (the status bar's navigation bar takes their
  place, see `ui-layout.md`; no breadcrumbs toolbar item, `Item::breadcrumbs`
  API, `toolbar` settings block or `editor::ToggleBreadcrumb`), and no quick
  action bar (selections menu, editor controls, code actions): those stay
  reachable through actions, keybindings and the command palette. Preview
  moved to the tab bar (see ui-layout.md). With no other toolbar item, an editor's card starts right
  at the text. No symbol path anywhere either: multibuffer headers show only
  the file name and its directory, so rendering them never waits on outlines
  or language servers.
- Search has no button anywhere (no tab bar toggle, no toolbar button, no
  close (✕) button on the search row): `cmd-f` (or the menu / action) opens
  or refocuses it and `escape` closes it. Normal files get no extra row:
  the search row appears only while search is open. Multi-buffer views with
  their own controls (unified/split, staging) keep a toolbar row, and the
  search field joins it while open.
- A tab that lists code locations of several files (references, implementations, definitions) opens with the
  caret at the first match, and has a toolbar row: Expand All, Collapse All, Previous / Next Occurrence and
  "3 of 12". A step goes from the caret to the next match in the tab, opens its file if folded, and wraps
  round; after Collapse All it goes on from the current match. IntelliJ's keys for it (`cmd-alt-up/down`) are
  Add Cursor Above / Below here, so it has none. File headers show their number of matches.
- The matches in those tabs have their own background (`editor_occurrence_background`, amber; the current one
  `editor_occurrence_current_background`, stronger), apart from the find, diff and error colours. The
  highlights of the symbol under the caret and of the selected text are off there.
- Block rows (buffer headers, split-diff spacers) never get the current-line
  highlight: the split's left side draws no header of its own, so a cursor in
  a folded file would otherwise leave a stray band beside the header. A
  hovered buffer header stays opaque (hover tint flattened onto the header
  background) so the split divider doesn't show through it.
- Diagnostics views (project and current file) have no toolbar: they always
  show errors and warnings (no warnings toggle, `include_warnings` setting or
  `ToggleWarnings`), and update live from language server events, so there is
  no refresh/stop button or `ToggleDiagnosticsRefresh`; restarting a language
  server clears and republishes its diagnostics.
- No outline modal ("Go to Symbol in Editor", `outline::Toggle`,
  `cmd-shift-o`): the outline panel is the way to browse a buffer's symbols.
- Read-only editors (Git History revisions and commit diffs, read-only
  buffers) share the editing UI but leave out what can only edit: controls
  follow the editor's capability, not the mode it is shown in, and are hidden
  rather than disabled since they can never apply there. Buffer search offers no
  replace (no toggle, row, or `ToggleReplace`/replace-deploy) on any search
  item that is not editable.
- Read-only is a property of the file, never a user toggle. A worktree
  buffer is `Capability::ReadOnly` when the file isn't writable or is a
  library source (there is no `read_only_files` setting); this is re-derived on
  every worktree entry change, so `chmod` takes effect live (entries carry
  `is_writable`). Git revisions and commit views are read-only too.
  There is no "Make Tab Read-Only/Editable" menu entry, no
  `workspace::ToggleReadOnlyFile` action, and no soft-read-only (`Read`)
  `Capability`.
- A read-only item shows a plain lock icon in place of its leading (file)
  icon, the same on every tab kind and on multibuffer excerpt headers;
  trailing slots stay for things the user can act on.
- Multibuffers filter edits per excerpt by each buffer's capability; a
  capability change counts as a non-text state update, so multibuffers
  resnapshot and stop editing that buffer immediately.
- Diagnostics have one per-editor switch, `editor::ToggleDiagnostics`, which turns underlines,
  inline messages, problem navigation and LSP pulls on or off together. Inline
  messages always show while diagnostics are on: there is no
  `editor::ToggleInlineDiagnostics` action and no `diagnostics.inline.enabled`
  setting (the other `diagnostics.inline` settings remain).
- Run/test code lenses are never requested: gutter runnables cover them.
  rust-analyzer isn't told the client supports `rust-analyzer.runSingle` (so
  it omits "Run" / "Run Test" lenses), and gopls's `test` codelens is left at
  its default (off). Lens commands handled client-side are limited to showing
  locations.
- Text inside highlights (search matches, selections, etc.) is recolored to
  keep `minimum_contrast_for_highlights` against the highlight background.
  The Markdown preview applies the same rule to its search matches and
  selection. Both use the shared `ui::utils::highlight_contrast` helpers, so
  anything else that paints text highlights should go through them too.
- Line endings default to `enforce_lf`: every file is converted to LF on
  format/save. There is no line-ending selector or status bar indicator; to
  keep CRLF for specific files, set `line_ending` (e.g. `detect`) per language
  or project.
- LSP on-type formatting (e.g. after Enter) waits for pending autoindent: the
  request position and the cursors kept in place by the formatting edits are
  both taken after the indentation is inserted, so the server sees the
  indented column.
- There is no notion of private files or secrets: no `private_files` or
  `redact_private_values` settings, no `redactions.scm` queries, and no
  is-private flag on worktree entries or files. `.env`, key and
  certificate files open, copy, rename and jump-to-symbol like any other file.
  Logs and error messages are not scrubbed for secret-looking environment
  variables; logs stay local.
- Move Statement (`cmd-shift-up` / `-down`) moves what the syntax tree says is one
  unit: a method, class, field or Rust item from its signature, closing line,
  doc comment or annotations, elsewhere the statement, match arm, enum constant
  or JSON element, or all that the selection touches. It changes places with its
  neighbour; blank lines between them and list separators stay where they are.
  It needs no language server, and parses the text itself so that a held key
  never works on an old tree.
  - It never leaves its block (IntelliJ moves a statement out of or into the
    neighbouring one): the first and last stay. So do an import next to a class
    and a statement before a Rust block's value.
  - The line moves instead where the tree has no answer: blank lines, several
    carets, and languages other than Java, Rust, Go, JavaScript, TypeScript,
    TSX, JSON, CSS and Python.
  - Input fields, views on several files and read-only files keep the select to
    start / end that these keys have elsewhere.
- Previous / next method (`ctrl-shift-up` / `-down`) puts the caret on the
  method's name, in the same languages; elsewhere the keys select by paragraph.
- Project search include/exclude fields take globs, not fuzzy queries like the
  file finder: they are yes/no filters, and a glob's literal prefix limits which
  gitignored directories are scanned. A pattern without glob syntax matches
  that path at any depth (`editor` matches every `editor` directory or file).

## Markdown

- Markdown rendering, the preview and Mermaid diagrams: see `markdown/`.

## Tabular data preview

- CSV-like grid preview and column resizing: see `tabular-data-preview.md`.

## Spell checking

- Spell checking, the bundled dictionaries and word lists: see `spellcheck.md`.
