# macOS-only optimization upgrade (upstream neowu/editor, Nov–Dec 2026)

## What upstream did

- Upstream moved its work from `neo` to a new `main` branch. `upstream/neo` stopped
  at `8e3a4772` (2026-11-11); `upstream/main` builds on it with ~395 commits up to
  `f9087186` (2026-12-05).
- Part of that is a macOS-only rework of the platform layer: gpui runs straight on
  GCD, the smol runtime and the scheduler crate are gone, and everything Zed kept
  for Windows / Linux / headless use was deleted.
- The rest is not about macOS: tree-sitter replaced by an in-tree lexer, the
  tabular data preview deleted, `Action` derive replaced by `action!`, icons as
  consts, search redesigned as pills, 600-file lint passes, module splits. Taking
  all of `main` would collide with nearly every intelliED change, so only the
  macOS part was taken (2026-12-05, branch `macos-opt`).

## Taken

| upstream | intelliED | what it brings |
|---|---|---|
| `def55657` | `35d01466` | `async_macos`: processes, pipes, files and sockets on GCD dispatch sources; no smol / async-io reactor thread |
| `d2fd93e5` | `ceebe7ba` | pasteboard calls survive an unavailable pasteboard |
| `887b5d13` | `64550064` | thermal-state, idle-sleep and App Nap hooks removed |
| gpui crates at `8e1663aa` | `6576b02f` | tasks dispatched straight to GCD (no scheduler crate, no boxed spawns, one-task timers); subpixel text pipeline removed (macOS never enables it); platform hooks with no macOS implementation removed (jump list, async clipboard, GPU specs, popups, font prewarming, idle / timer hooks); cheaper pixel shaders; manual primitive clipping; spinners rotate without re-rendering their view; app restart / `workspace::Reload` removed |
| `9da442f6` | `ada75dbc` | git push / pull / fetch are "disclaimed", so ssh `ControlPersist` helpers they leave behind aren't charged to intelliED ("Allow in the Background") |
| `c4010c08` | `dcd42b0e` | `gpui_apple` merged into `gpui_macos`; keyboard layout read once per run |
| `98d10fa5` | `ddda05e0` | native views composited into the scene |
| `dd5a970d` | `9a488265` | sized CTFonts reused across `layout_line` calls (bounded cache) |

`b14db72a` (lint follow-up) was not taken: it depends on a colour-glyph cache from
an upstream commit not taken. Only its test fix was ported.

## How

- The first three were cherry-picks (`-x`, so the upstream hash is in each message).
- Cherry-picking `4c9f8af6` and `8e1663aa` failed: upstream split and re-linted the
  gpui files in between. Instead the gpui crates (`gpui`, `gpui_apple`,
  `gpui_macos`, `gpui_macros`, `gpui_util`, `gpui_shared_string`, `async_macos`)
  were taken whole at `8e1663aa`, and intelliED's own gpui commits re-applied on
  top. Later macOS commits were then cherry-picked onto that base.
- intelliED's gpui patches, which must be re-applied whenever gpui is taken again:
  - `b706ca45` background windows for `edctl` (`set_background_windows`)
  - `4dcaee52` path textures freed 10s after the last path frame and when idle
    (merged by hand into upstream's on-demand allocation)
  - `94e7b4fe` themes chosen from the macOS appearance
  - `af2780dd` / `6713b743` UI and the `intellied` action namespace
  - `526f671e` Rust 1.100 lint fix
- Callers adjusted for removed gpui API: `HistoryManager` (only fed the Windows
  jump list), `workspace::Reload` and app restart, `can_select_mixed_files_and_dirs`
  (always true on macOS), `truncate_to_bottom_n_sorted_by` (now in `fuzzy`),
  the LSP installer's process spawning. `ListState`'s uniform-height hint was kept:
  upstream removed it with the tabular data preview, which intelliED keeps.

## Trade-offs to know

- The keyboard layout is read once per run: switching layouts (e.g. US → Dvorak)
  needs a restart for shortcuts to follow. Input methods (Chinese, Japanese, ...)
  are unaffected.
- No app restart / `workspace::Reload`: quit and reopen instead.
- Glyphs are grayscale only (macOS has not drawn subpixel text since 10.14).

## Skipped on purpose

- Not macOS-specific, or upstream direction rather than optimization: the lexer
  replacing tree-sitter, deleting the tabular data preview, `action!` macro,
  icon consts, search pills, lint / module-split passes, git diff changes.
- `93a5bf38` / `403c3402` (open windows / About on the display under the mouse):
  behaviour changes; intelliED's spec opens windows on ed's frontmost window's display.
- `9b74eec1` (Nord Light theme), `3847128e` (CI build), `398445fd` (Windows-only fix).

## Verification

- clippy clean (Rust 1.100), tests pass for the gpui / platform / git / ui crates,
  `test/ui_layout.py` passes.
- Clicked through on a scratch repo: terminal mode shell, git panel, log graph,
  rebase from the commit menu, shelve, push (disclaimed), project search, opening,
  typing (including CJK fallback) and saving a file.
- Measured in the foreground (2026-12-05), dev builds (`opt-level = 3`), old =
  `f52ec22f` (before), new = `c642f531`, alternated twice on copies of
  `crates/editor/src` + `crates/gpui/src`:

  | | old | new | change |
  |---|---|---|---|
  | scrolling a 9k-line Rust file, 120 jumps: CPU | 8.08 / 8.10 s | 6.28 / 6.42 s | about -22% |
  | same, main thread | 6.99 / 7.05 s | 5.43 / 5.57 s | about -22% |
  | frame draw p50 | 16.0 / 16.5 ms | 11.8 / 11.9 ms | about -27% |
  | frame draw p95 | 29.7 / 29.4 ms | 23.0 / 24.3 ms | about -20% |
  | idle 20 s CPU | 15 / 20 ms | 14 / 15 ms | about the same |
  | memory (idle / after scroll / end) | 129 / 210 / 258 MB | 127 / 208 / 255 MB | about the same |
  | `seq 1 300000` in Terminal mode | 1.1 s, 0.77 s CPU | 1.0–1.1 s, 0.77 s CPU | about the same |

  The gain is in drawing (cheaper shaders, no subpixel path, CTFont reuse);
  idle cost and memory were already low and stay so. Launch time is the same
  (0.3 s; the old build's first 2.6 s was a cold start).

## Next pass

- Upstream commits after `8e1663aa` touching gpui were only taken where listed
  above; `upstream/main` has more (Taffy 0.16, sum-tree list simplification, ...).
  Start the next review from `f9087186` for macOS / performance changes.
- `neo` still mirrors `upstream/neo`, which upstream no longer updates.
