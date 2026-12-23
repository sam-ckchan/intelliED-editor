# neowu/editor (upstream)

- upstream forked repo: https://github.com/neowu/editor.git sync everytime before your work, this is mainly where the
  backend (GPUI rendering etc...) inspired from. Drop personal unused/unnecessary, only keep
  performance optimization changes

## Last synced

- `upstream/neo` at `8e3a4772` (2026-11-11). Checked 2026-11-16: no new commits.
- 2026-12-05: upstream moved its work to `upstream/main` (built on `neo`'s `8e3a4772`). Only its macOS
  optimization work was taken, up to `f9087186`: see `research/macos-upgrade.md`.
- 2026-12-05, second pass over `upstream/main` (to `f9087186`), performance and fixes:
  - taken: worktree index corruption with symlinks, terminal text runs not cloned
    before shaping, blame broken pipe on large untracked files, TS/TSX type
    highlighting, stale completion refreshes, markdown refresh skip, multi-cursor
    TSX edits, inlay hints duplicating, View Commit and Git panel leaks, status
    toast leak, markdown crash, line text not cloned before shaping, cut on the
    last line, indent guides not cloned per frame, many-cursor performance,
    zero-column tab mapping, path sorting without allocation, tooltip after
    scrolling, regex capture replacement before non-ASCII, buffer search Focus
    Editor, signed-zero hashing, GPU sprite atlas leaks, project search per-file
    limit, duplicate LSP notifications, cached status bar.
  - deferred: the editor row cache with paint replay (`3641f202`) and the minimap
    view cache (`a1daeb63`): both are built on upstream's split editor crate
    (`element/*.rs`, `config.rs`), which intelliED doesn't have; the cached tab
    bars of `40b86f47` (intelliED's tab bar differs).
  - skipped: whitespace markers only in selections (`6e89596c`; intelliED keeps
    the whitespace setting), Vue/Emmet completions, capability strings
    allocation, upstream's lexer, lint, module-split and feature commits.

- 2026-12-23, `upstream/main` from `f9087186` to `ce4fbcd4` (v2.34.0, 130 commits). `neo` has no new commits.
  - macOS / GPUI optimization, including the new presentation layer (a big architecture change): see
    `research/macos-upgrade.md`.
  - also taken: Git History commit ranges (`dbf3809a`, `894cd8e6`), git scans that
    never finished because a child inherited another command's pipe (`15756757`), ranged edit queries,
    fragment ids, on-demand terminal selection text, and fixes to auto-indent, uncomment and soft wrap.
  - deferred: `16fad57e` (needs the row cache of `3641f202`), `a06f8981` (line endings and unstaging; worth a look),
    list reveal (`862141ef`, `f149fb8a`), image decode limit (`e7e3d092`), SVG raster (`96e7c443`).

## How to sync

- `git fetch upstream`, then fast-forward `neo` to `upstream/neo` (`neo` is a read-only mirror) and merge `neo` into
  `intellied`. Push to `origin` only; never push to or open a PR against upstream.
- Branch rules, porting steps and the last reviewed upstream commit: `spec/upstream.md`.

## Keep / drop

- Keep: GPUI rendering and performance work, editor core, LSP and git correctness fixes.
- Drop: upstream's personal look and workflow (theme, layout, keymap, modes) where intelliED follows IntelliJ /
  OpenIDEA instead, and features this project doesn't use.
- Drop: per-project workspace persistence (`workspace.json`, `SerializableItem`, terminal layout saving). Removed
  here; when merging, discard upstream changes to it rather than re-adding it.
