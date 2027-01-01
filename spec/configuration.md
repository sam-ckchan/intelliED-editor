# Configuration

## Decision

Settings are hardcoded in Rust: each remaining `Settings` type (worktree,
terminal) builds its own value in `Settings::built_in()`, shared by every
project. There is no `SettingsContent`/`*SettingsContent` intermediate, no
default-settings JSON, and no separate user/default settings layer. Language settings are not part of it: each
language's complete settings are hardcoded next to its language support (see
"Language settings" in `languages.md`). Keymaps and snippets are
also constructed in Rust, including the personal bindings and snippets.
Changing persistent settings, shortcuts, or snippets requires editing code and
rebuilding. There is no settings UI, keymap editor, snippet UI, settings/keymap
migrator, or Vim/Helix mode.

## Behaviour

- There is no database (no SQLite, key-value store, or `db`/`sqlez`/`session`
  crates). App state lives in one JSON file, outside every project:
  `~/.local/share/intelliED/projects.json`: recent projects (local root folders in the
  window's order, and which of them is marked as the main project; the same folders in another order are the same
  project), most recent first and
  capped at 100, each flagged `open` while it has a window (the open list
  is the recents, not a separate list) and with the files last active in it, for the file finder's
  history (`file-finder.md`). Window bounds are not saved. It is
  read once at launch; unreadable contents count as empty. Every change
  rewrites the whole file. A project moves to the front of the recents when
  opened or its window is focused.
  There is no Remote Servers modal.
- No per-project layout: no layout file is written into project folders (the
  former `.intellied/workspace.json` is gone). A project always opens with
  the default layout: no tabs restored, default docks, an empty Terminal mode
  and empty Back/Forward history, which then lives only as long as the window.
- No hot exit: unsaved edits are never persisted. Closing a window (with or
  without a root folder) or quitting prompts to save its dirty buffers,
  untitled ones included.
- Restore on startup (not configurable) reopens the projects flagged open at
  quit (closing a window clears its flag; quitting keeps it; removing a
  project from the recents drops it), most recent on top, falling back to the
  most recent project whose folders still exist. If nothing is restored, a
  window opens with an empty buffer.
- Autosave (not configurable) saves a buffer when focus leaves it and when the
  window deactivates, formatting on save; closing a dirty, autosavable buffer
  saves it instead of prompting. Reopening a file in the same pane restores
  its selections, folds and scroll position.
- Not persisted: panel sizes (except the commit details' height, see `git.md`, and the usages popup's size, see
  `editor.md`), window bounds (every new window, restored
  ones included, is created filling the visible area of its display so all
  windows match; not zoomed, since macOS zooms a not-yet-shown window against
  the wrong screen. The display is ed's frontmost window's, which works even
  when ed isn't the active app, else the screen the user is on (macOS
  `NSScreen.mainScreen`, gpui `App::main_display`)), dock layout for new
  windows, native (macOS) window state, the Text Finder's last query and
  filters, git panel commit drafts/signoff/commit-editor collapse, outline panel
  state, and the registry of git worktrees ed created.
- There is no restricted mode or worktree trust: every opened project is
  trusted, so its project settings apply and its language servers start
  without a prompt.
- Single-instance checks are bypassed only in debug builds.
- Settings types use ordinary Serde derives without optional-field macros or
  custom flattened-settings parsing. Ordinary optional fields reject invalid
  values and remain `None` when missing. Settings JSON error recovery and
  field-path diagnostics are removed. Bundled semantic-token rules use ordinary
  Serde errors; callers identify the source file when reporting failures.
- There is one settings layer and no merging anywhere, so settings types have
  no merge trait or derive macros (`settings_macros` is removed). Lists and maps
  are plain values; there is no `"..."` splicing or extend-only list type.
  The `settings` crate has no store or registry: each remaining settings type
  (`WorktreeSettings`, `TerminalSettings`) exposes `Type::get()`, a lazily
  built `&'static` value. Settings never change at runtime, so nothing
  observes settings changes (no `SettingsStore` global, no `settings_changed`
  handlers).
- User, global, server, and `.intellied/settings.json` files are not loaded, watched,
  created, or rewritten. There are no settings profiles or project overrides.
  Changing persistent preferences requires editing the built-in settings and
  rebuilding. Existing settings controls affect only the running session.
- Built-in preferences preserve the applicable values from the personal Zed
  configuration, including per-language values and Rust language-server options.
  Entries for removed features are omitted. Preferences that never varied are
  removed as settings and hardcoded:
  - title bar: no expanded menu bar, no open-on-hover menus; the project
    name, worktree and branch pickers, and the branch change-status icon are
    always shown; there are no title bar settings;
  - terminal: no title breadcrumbs, no count badge, no bell sound (the tab
    still marks the bell), does not open on startup, always docked at the
    bottom (no `dock` or `default_width` setting); always uses the buffer
    font family, fallbacks and size with normal weight and ligatures off (no
    terminal font settings);
  - git panel: no file icons, no count badge, does not open on startup;
    there are no git panel settings (see `git.md`);
  - git: there are no `git` settings (see `git.md`);
  - project panel: folder labels are not bold; there are no project panel
    settings (see `project-panel.md`);
  - status bar: no active file name item; the cursor position item always
    uses the long selection format (`2 selections, 3 lines, 12 characters`);
  - outline panel (Structure): docked left only, after Project and Commit, 360px default width, 20px indent with
    indent guides, file and folder icons (no folder chevrons), single-child
    directories auto-fold, the active entry is always revealed, outlines are
    not collapsed by default depth; there are no outline panel settings;
  - file finder: file icons, width `window − 768px` (at least the default
    modal width), the active file is skipped as the first history match unless
    the query has a position, ignored files follow the worktree unless toggled,
    and the query is pre-filled from the focused selection; file icons also
    show in the open-path prompt and language selector;
  - tab switcher: previews the selected tab while cycling;
  - diagnostics: status bar button shown; LSP pull diagnostics on with a 50ms
    debounce; inline diagnostics show errors only, 150ms debounce, 4 columns
    after the line end;
  - image viewer: file sizes in binary units (KiB, MiB);
  - mouse cursor hides on typing and on keystrokes that resolve to an action;
  - workspace: a panel's focus toggle never closes the panel; the window title
    is fixed to `<project names> — <active file name>` (no title template, so
    no settings or Git branch subscriptions drive title updates);
  - language servers: there are no global LSP settings; requests time out
    after 120s (`lsp::LSP_REQUEST_TIMEOUT`), buffers with a line over 20000
    characters skip language servers, prompts without actions auto-dismiss
    after 5s, and the status bar LSP button is always shown;
  - no accessible mode.
- Markdown preview preferences are hardcoded too: UI font family and size for
  text, buffer font family for code, semibold (600) headings, content centered
  and capped at 1200px, and no auto-opening of markdown files in the preview.
  Preview zoom (cmd +/-/0) is in-memory only.
- Fonts and font sizes are not settings; see "Fonts" in `ui-layout.md`. There
  are no theme settings: buffer line height (1.618) and unnecessary-code fade
  (0.3) are constants in `theme::built_in`.
- Semantic token rules are per language only, with no fallback rules: each
  language's `semantic_token_rules.json` (Rust, Go, Python) is complete and is
  registered with the language's settings in `AllLanguageSettings`. TypeScript,
  TSX and JavaScript share one deliberately partial file: only `class`, `enum`
  and `enumMember` are mapped, since those are the tokens where tsgo beats
  tree-sitter (identifiers in value position) and the built-in theme has a
  distinct colour; token types without a rule produce no highlight. A language
  without rules gets no semantic highlighting (tree-sitter only), and editors
  don't request semantic tokens for it. Earlier rules take precedence; style names are tried in
  order. The Rust file is written against the built-in theme: one theme key per
  token type rust-analyzer emits by default, no fallback chains, and no rules
  for specialised punctuation/operator tokens (not enabled). Enums and
  all other types share `type`; enum variants use `variant` (they sit in value
  and pattern position, so they read as constructors, not types); modules are
  `variable`; lifetimes and
  labels use `lifetime`; format specifiers use `string.escape`. Three rules
  carry what only the server knows: `unsafe` is orange on any token type (a
  modifier-only rule, kept first); `mutable` bindings (variables, parameters,
  `self`, statics) are underlined, but not `&mut self` methods or compound
  assignments; and `?` (`operator` + `controlFlow`) is coloured as a keyword. There is no
  default-rules viewer.
- Settings-file actions, shortcuts, menu entries, and welcome/error links are
  removed, along with the project/server settings commands and profile selector.
  The default-settings view is removed too.
- User and bundled keymap JSON files are removed from the loading path. There is
  no keymap watcher, file editor/viewer action, base-keymap selection, or keymap
  JSON schema. Task files are not supported (see `tasks.md`).
- EditorConfig and file modelines (vim/emacs `vim:`/`-*-` comments) are not
  supported, so language settings come only from code. There is no
  project-local settings layer.
  Settings lookups are global only (`Type::get()`); there is no
  per-file/worktree location argument.
- The built-in keymap follows IntelliJ IDEA's macOS keymap wherever the editor
  has the matching action. Tool windows: see `ui-layout.md`. Navigation:
  `cmd-shift-o` file, `cmd-o` / `cmd-alt-o` symbol, `cmd-shift-a` action,
  `cmd-e` recent tabs, `cmd-b` declaration, `cmd-alt-b` implementation,
  `cmd-shift-b` type, `alt-f7` usages, `cmd-l` line, `f2` / `shift-f2` next /
  previous problem, `alt-f1` select in Project, `cmd-[` / `cmd-]` back /
  forward. Editing: `cmd-d` duplicate line, `cmd-backspace` delete line,
  `alt-up` / `alt-down` extend / shrink selection, `alt-shift-up` / `-down`
  move line, `cmd-shift-up` / `-down` move statement and `ctrl-shift-up` /
  `-down` previous / next method (both in code editors only, see `editor.md`),
  `alt-pageup` / `alt-pagedown` add a caret above / below, `ctrl-g` add next
  occurrence, `cmd-/` and `cmd-alt-/` comment,
  `cmd-alt-l` reformat, `ctrl-alt-o` optimise imports, `shift-f6` rename (also
  `ctrl-n`, see `languages.md`; menus show `shift-f6`),
  `alt-enter` code actions, `ctrl-j` quick documentation, `cmd--` / `cmd-=`
  fold / unfold (with shift: all). Search: `cmd-f`, `cmd-r` replace,
  `cmd-shift-f` find in files, `cmd-shift-r` replace in files. Git: `cmd-k`
  commit, `cmd-shift-k` push, `cmd-t` pull, `cmd-alt-z` roll back. Double
  Shift opens Search Everywhere (the file finder): two taps of Shift alone
  within 400ms, with no key, other modifier or mouse press in between. It is
  not a keymap binding (keymaps can't express a modifier tap); the workspace
  watches modifier changes (`workspace::double_shift`). Not covered: actions
  the editor lacks. macOS has its own shortcuts on `ctrl-shift-up` / `-down`
  (slow Mission Control and App Exposé); while those are on, the system may
  take the keys first.
- The built-in keymap retains contexts and binding order. Only the US/ABC QWERTY
  layout is supported: macOS has no per-layout key-equivalent remapping, so
  shortcuts always bind to the literal key. The keymap, menu bar, and dock menu
  are built once at startup.
- Keymap (right of Window in the menu bar, no shortcut of its own) lists what every shortcut does: one plain line, where
  it works, and the keys as macOS shows them. It is read only and closes with Escape or a second call. Mouse gestures and
  double Shift are in the list too. It is also in Find Action.
  - A click opens the list, not a menu: a menu in the menu bar with a single action does it on mouse down. Moving along
    the open menu bar, or the keyboard, only opens the menu with that one entry, so the list never opens by accident.
  - Groups are short enough to scan (a test sets the limit). A column on the left names them with their number of
    shortcuts, marks the one at the top of the list and jumps to a group on a click. The header of the group stays at the
    top while its rows scroll.
  - The place more than half of a group shares is named once, in its header; only rows that differ name their own.
  - The filter takes words or keys (`⇧⌘F`, `cmd shift f`) and leaves only groups with matches, with their number.
  - The keys come from the built-in keymap; only the lines are written by hand (`settings::shortcuts`). Tests fail when a
    binding has no line, when a line has no binding left, and when two bindings in the same context have the same keys.
    Plain arrows, Enter, Tab and Escape, bindings without effect and accepted clashes are listed there by name.
  - In files, a binding for every text field gives way to a later one for files or for everywhere, so its keys are not
    shown.
- Keybindings should be simple single keystrokes. There is no UI for pending
  multi-stroke input (no which-key popup or status bar indicator).
- Personal bindings are applied last: global `cmd-[`/`cmd-]` navigate backward/
  forward, Editor `f1` opens documentation and `cmd-shift-u` toggles case, and
  Terminal `shift-enter` sends Escape followed by carriage return.
- JSON schemas are not generated: nothing derives `JsonSchema` and `schemars`
  is not a dependency. Actions still derive `Deserialize`, because the built-in
  keymap builds actions from a name plus JSON input. Bindings may omit input,
  so an action whose fields have non-`false` defaults uses struct-level
  `#[serde(default)]` with a hand-written `Default`; `Default::default()` and
  deserializing `{}` give the same action. Built-in data that is never omitted
  (settings, task templates, language `config.toml`) states every such field
  explicitly instead of relying on serde defaults. The JSON language server
  only gets the SchemaStore `tsconfig.json`/`package.json` schema URLs and a
  trailing-comma schema for JSONC files (see `languages.md`); there are no settings, keymap, or
  per-action schemas, and no language-server configuration schema probing.
- The upstream documentation website preprocessor is removed; this fork does not
  build the upstream mdBook site.
- The command palette has no "Add/Change Keybinding" flow; secondary confirm runs
  the selected command. It lists every available action as-is: there is no
  global action filter or query interceptor (`command_palette_hooks` is removed).
- The command palette keeps no persisted state: commands are listed
  alphabetically with no usage-based ranking, there is no query history
  (up/down only moves the selection), and no `command_palette` setting.
- Pickers keep no persisted state: every picker opens at its fixed size, except
  the popup of usages, definitions and implementations (see `editor.md`).
  `PickerDelegate` has no `name()` key.
- Terminal-panel (dock) terminals keep no persisted state: they and their
  splits are not restored after a restart, and the panel opens a fresh shell
  when it is first shown empty.
- Terminal mode keeps no persisted state either: its terminals and splits are
  not restored after a restart. No shell starts until the mode is first shown
  in the window.
- App-level actions (quit, about, font size, `NoAction`/`Unbind`, ...)
  use the `intellied` namespace (`intellied::Quit`, shown as "intellied: quit"), not upstream's
  `zed`. Keymaps using `zed::*` names do not resolve.
- Actions resolve only by their current names. Deprecated aliases and action
  deprecation metadata are removed; built-in bindings use the current names.
- Snippets are built in (`snippet` crate): Rust has `main`, `async_main`,
  `tests`, `test`, and `async_test`. Language snippets are offered with global
  ones and do not require a project. The user snippets directory is not loaded or
  watched, and there is no snippet picker/configure action or snippets JSON schema.
- `vim_mode`, `helix_mode`, and the `vim` settings section do not exist. There is
  no Vim keymap layer, mode indicator, Vim/Helix toggles (quick action bar), or Vim-style keybinding notation.
- Journaling is removed: no journal entry command or `journal` settings section.
- Onboarding is removed: no first-launch onboarding page, `ed::OpenOnboarding`,
  base keymap picker, or multibuffer hint toolbar. There is no VS Code/Cursor
  settings importer (actions or the underlying translation code). The first
  launch opens an empty editor like any other launch.
- The welcome page is removed: no `ed::ShowWelcome` action, no Get Started /
  Recent Projects page, and no `welcome::OpenRecentProject` (cmd-1…5) bindings.
  Every empty pane shows the keybinding hints instead (see ui-layout.md).
- Bookmarks are removed: no bookmark actions, labels, navigation, project view,
  bookmark gutter markers, or `gutter.bookmarks` setting (the gutter hover
  button now copies the file location; see editor.md).
