# Project panel

## Fixed behaviour

- There are no project panel settings (`ProjectPanelSettingsContent` is
  gone). Fixed behaviour: left dock only, 360px default width, always-shown
  button, opens on startup when a folder is open, 20px indent with indent
  guides, comfortable spacing, sticky parent rows, 1.5s path tooltip.
- Entries: file icons, and an expand arrow before each folder icon (files keep
  the arrow's room so icons line up), git status colours (when
  git status is enabled), diagnostics marks and error/warning count badges for
  errors and warnings, no git status letter indicator. The root entry is always
  shown. Directories sort first, then case-insensitive natural name order; the
  open-path prompt also lists directories first.
- Single-child directories auto-fold. The active file is not revealed on its
  own (IntelliJ's "Always Select Opened File" off): the header's Select Opened
  File button (crosshair) and `alt-f1` (`pane::RevealInProjectPanel`,
  from an editor) expand to it and select it.
  The header's Collapse All closes every folder but the root, and External
  Libraries, and keeps the panel open; Project has no Hide button (hide it with `cmd-1` or its stripe
  button).
  Drag and drop is always on. New, pasted, and dropped files open.
  Drag and drop is internal only: files cannot be dragged out to Finder or
  other apps, nor dropped in from them. Exchange files with Finder through
  Copy / Cut / Paste (see Clipboard).
- A folder marked as the main project (`git.md`) has "main project" in grey after its name.
- "Hide Gitignored" and "Hide Hidden" toggles are per-panel session state
  (both off at start), not persisted.

## Clipboard

- Copy / Cut put the selected entries on the system clipboard as file URLs
  (like Finder's Copy), plus their absolute paths as text. So files can be
  pasted as real files into another window's project panel or Finder, and text
  targets (editor, terminal) still get the paths.
- Paste prefers the panel's own clipboard when the system clipboard still holds
  exactly the files this panel copied, so cut-moves and "copy" renaming on name
  clashes keep working. Otherwise, system-clipboard files (from another window
  or Finder) are copied into the selected folder, asking before replacing.
- Cut followed by paste in another window copies rather than moves; only the
  window that cut can move.
- Duplicate copies the selected entries next to themselves ("copy" renaming)
  without touching either clipboard: a pending Copy/Cut and the system
  clipboard survive it.

## Moving entries

- A drag over the panel looks like a drag over an editor pane: the target
  folder and its visible descendants share one slightly rounded box with the faint accent fill and an accent outline, open on whichever
  side is scrolled off. A folded-path component being targeted only gets the
  fill.
- When a drag-and-drop move or an undo/redo rename fails because the
  destination already exists, the error names both paths and says that a file
  or folder already exists there. Detection uses the error kind
  (`io::ErrorKind::AlreadyExists`), never the message text.

## Deleting

- There is a single `project_panel::Delete` action and a single "Delete"
  context-menu item. It always moves entries to the system trash; the panel
  never permanently deletes. Every successful delete is recorded on the
  panel's undo stack, and undo restores it from the trash.
- Backspace/Delete prompt first; Cmd-Backspace/Cmd-Delete skip the prompt
  (`skip_prompt: true`).
- Undo only works within the session: the mapping from undo entries to trashed
  items is in memory. After a restart, items are restored from the OS trash.
- Trashing uses the vendored `crates/trash` (macOS only). It merges
  upstream `trash-rs` fixes with Zed's fork, which is needed because upstream
  can't return the trashed item or restore on macOS:
  - macOS: `NSFileManager.trashItemAtURL` (no Finder/AppleScript, so no
    permission prompt and no "Put Back"); restore renames the item back.
  - Moves never overwrite: the destination is claimed with an empty
    placeholder before renaming, and an occupied restore path is a collision.
    Cross-filesystem moves fall back to copy + remove, both ways.

## External libraries

- A path inside a library (as recognized by a language's `LibraryProvider`)
  joins one worktree rooted at that library instead of getting its own
  single-file worktree. Later files from the same library reuse it. This
  includes visible opens such as a file passed on the command line. Opening
  the library's root folder itself still makes a normal project root.
- A library worktree is invisible: it is not a project root for the title,
  search, tasks or terminals. It reuses the project's running language servers.
  It is returned only after its first scan, so manifest lookups (the crate's
  `Cargo.toml`) never see a half-scanned library.
- A library is listed in the panel, and held strongly, once one of its files
  becomes the active item. Until then it lives only as long as something
  references it, so crates that only appear in inlay hints or hovers don't
  pile up. Libraries are not persisted.
- The panel groups all listed libraries under one collapsible
  "External Libraries" row after the project roots. Each library is a
  package-icon root, sorted by name and nested one level under that row.
  The group row is a one-entry section with ids no worktree uses, so row
  indexing, selection and scrolling treat it like any other row. Revealing a
  library file expands the group, including the first time its library is
  listed.
- Outside the panel, a library file is labeled by its full path (multibuffer
  headers), since a library-relative path like `src/lib.rs` reads
  as a project file.
- Library sources are read-only:
  - Buffers open with `Capability::ReadOnly`; the tab shows the lock icon.
  - `Project` refuses to create, rename, move into or out of, trash or delete
    library entries. Copying out of a library is allowed.
  - The context menu shows only non-mutating actions, plus "Remove Library" on
    a library root.
- Java files have IntelliJ's icons, a letter in a coloured circle: class (blue
  C), record (blue R), enum (purple E), interface (green I) and annotation
  (green @), here and wherever files are listed or open (tabs, finders, search,
  Structure). They keep their own colours. The kind is read from the file in the
  background when its icon first shows, a class until then, and again when the
  file changed; it is the type named like the file (`file_icons::java`).
  `module-info.java` and `package-info.java` keep the Java icon. Shelved files
  always show a class.
