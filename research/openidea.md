# OpenIDEA (UI reference)

- OpenIDEA IDE, https://github.com/l0ng-ai/openidea, refer to its UI layout and install language server as you go (
  pop-up), this is the mainly where the intellij UI you get inspired from.

It is a Tauri app (React/CSS frontend), so nothing is merged; designs are
re-implemented in GPUI.

## Last referenced

- Commit `8f076dcd` (2026-12-23), see the update below. The
  2026-12-05 pass (`452d8970`) took the IntelliJ chrome metrics (tool window header 41px, status bar 30px, tab padding 8px / gap 4px,
  stripe padding 5px, toolbar start 83px).
- Next pass (the `update` steps in `AGENTS.md`): diff from that commit to the
  latest. These files hold the layout and colours; look at the commit subjects
  for the rest:

  ```sh
  git clone https://github.com/l0ng-ai/openidea.git /tmp/openidea
  cd /tmp/openidea
  git diff 8f076dcd..HEAD -- src/styles/tokens.css src/ui/Tabs.module.css \
      src/workbench/toolwindows/ToolWindows.module.css \
      src/workbench/TitleBar.module.css src/workbench/StatusBar.module.css
  ```

  Port nothing yet. Show the changes as a numbered table (what changed, where it
  shows in the UI, take / skip / maybe, why), with the not decided ones below,
  and port only the numbers that are picked. Update the commit above, and record
  every listed change with its state in a table like the one of 2026-12-23, so
  that undecided ones outlive the commit.
- Don't keep a long-lived clone: delete `/tmp/openidea` when the pass is
  finished, so the reference is always the latest.

## What was taken, and from where

- `src/styles/tokens.css` (`:root`, Islands Dark): every colour in
  `crates/theme/src/built_in.rs`. That covers the frame and island surfaces,
  text, accent and link, the selected tab and tree row, file status colours,
  the editor scheme and the terminal ANSI palette. It also gave the metrics:
  `--island-gap` 6px, `--island-radius` 10px, `--h-titlebar` 40px,
  `--h-header` 40px, `--h-tab` 28px, `--radius-tab` 6px,
  `--stripe-icon-button` 30px, `--stripe-outer-padding` 4px and
  `--h-statusbar` 30px.
  The dark palette has since been replaced by Darcula (below); Islands Light
  and High Contrast still come from here.
- `src/platform/iclsDarcula.ts`: IntelliJ's bundled Darcula editor scheme,
  used for the dark theme's editor and terminal colours (2026-12-06, at the
  user's request). Its UI colours are IntelliJ's Darcula theme on the islands
  layout.
- `src/ui/openidea/database/*.svg`: data source, schema, table, view and
  column icons in `assets/icons/database`.
- `src/ui/Tabs.module.css`: pill tabs in the editor island's top row. The
  selected tab has a fill plus a 1px inset outline. There is no underline and
  no separator.
- `src/workbench/toolwindows/ToolWindows.module.css`:
  - tool windows are islands on the frame, separated by gaps;
  - stripes sit on the frame, transparent;
  - stripe buttons have 6px corners and a white wash when active;
  - each tool window has a 40px title header.
- `src/workbench/TitleBar.module.css`: the main toolbar sits on the frame with
  no divider and leaves room on the left for the traffic lights.
- `src/workbench/StatusBar.module.css`: the status bar sits on the frame with
  no divider.
- `src/workbench/projectColor.ts` and `--project-color-N` tokens: project
  colour slot (Java string hash of the name mod 9), the initials badge and the
  toolbar wash (`.framed` in `Workbench.module.css`).
- `ToolWindows.module.css` `.stripeWithNames`: tool window names on the
  stripes (here a View toggle instead of dragging the stripe edge).
- `--bg-tab-selected-inactive` / `--border-tab-selected-inactive`: the gray
  selected tab of an unfocused pane.
- `Workbench.tsx` navigation bar (default position `statusBar`): breadcrumbs
  at the start of the status bar.
- `[data-theme="light"]` and `[data-theme="dark-hc"]`: Islands Light and the
  high-contrast dark theme, only through `ED_THEME`: Darcula always applies.
- `src/features/tools/missing.ts`: the "<server> is not installed — Install"
  notification.

## Update 2026-11-16 (`de9c8db` → `5436b720`)

- `--wave-typo` (new token): the misspelling underline is IntelliJ's green
  (`#59A869` dark, `#3D9950` light, `#6CBB7D` high contrast) instead of the
  info blue.

## Layout pass against a screenshot (2026-11-12)

Compared with a screenshot of the reference UI, and matched: named stripes by
default with larger icons, Structure in the left stripe, Git / Terminal /
Problems at the stripe's bottom, no right stripe when it is empty, dropdown
arrows on the project and branch widgets, no back/forward buttons in the
toolbar, a Hide button in tool window headers (not in Project's), expand arrows in the Project
tree, the empty editor's right-aligned hints with accent shortcuts, and status
widgets on the right.

Still different there: tool window header actions (expand all, options), the stripe's "more" button, Bookmarks / TODO / Notifications
tool windows, the run configuration widget, and coloured file-type icons.

## Git log (2026-11-16)

Not from OpenIDEA: laid out after a screenshot of IntelliJ's Git tool window
(Log tab). Matched: the branches tree on the left, the "Text or hash" field
and Branch filter above the log, no column header, ref labels after the
subject, author then date, and the changed files over the commit details on
the right.

It is docked at the bottom under the editors, like IntelliJ's pinned tool
window.

Still different: no User / Date / Paths filters; no tags or favourites in the branches
tree; no Console or Worktrees tabs.

## Update 2026-12-23 (`452d8970` → `8f076dcd`)

About 2,500 commits, mostly agents, plugins, mobile and other languages; the
shell's layout barely changed.

| Change | Where | State |
| --- | --- | --- |
| Blame a file once per revision and map edits onto it (#8690) | Blame annotations | taken |
| Ref labels coloured by kind, a branch and its remotes in one label, `--vcs-log-ref-remote` (#10512) | Git log | taken |
| Column defaults and table sizes (#10379, #9709); sizes are always on here, ClickHouse has them too | Database tree | taken |
| Import `.idea/dataSources.xml` (#11462) | Database | not decided |
| Row shading (#11735, #11582) | Data grid | not decided |
| Copy Commit Message (#9483) | Git log menu | not decided |
| Merge tabs follow outside changes (#11966) | Merge editor | not decided |
| URLs end at CJK punctuation (#12367) | Links in text | not decided |
| `*` and CamelHump (#8329, #10467) | Go to File | not decided |
| Where the caret goes after unfolding (#8921) | Editor | not decided |
| Type parameter colour (#11454) | Java highlighting | not decided |
| Import conflicts (#8352) | Java imports | not decided |
| Cancel a hung commit (#11571) | Commit window | not decided |
| Shift+click hides a tool window (#8734) | Stripes | not decided |
| SQL in Java strings (#8938, #10414) | Java highlighting | not decided |

## Not taken

- Undocking tool windows, distraction-free mode, LightEdit, the welcome
  frame, and everything outside the UI shell (plugins, debugger, database,
  HTTP client, settings UI).
