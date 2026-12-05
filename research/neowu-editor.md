# neowu/editor (upstream)

- upstream forked repo: https://github.com/neowu/editor.git sync everytime before your work, this is mainly where the
  backend (GPUI rendering etc...) inspired from. Drop personal unused/unnecessary, only keep
  performance optimization changes

## Last synced

- `upstream/neo` at `8e3a4772` (2026-11-11). Checked 2026-11-16: no new commits.
- 2026-12-05: upstream moved its work to `upstream/main` (built on `neo`'s `8e3a4772`). Only its macOS
  optimization work was taken, up to `f9087186`: see `research/macos-upgrade.md`.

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
