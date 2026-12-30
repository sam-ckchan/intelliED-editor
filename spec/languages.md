# Languages

- Language settings: each language's complete `LanguageSettings` is a
  function in its own module in `crates/languages/src` (e.g. `rust::settings()`;
  Diff, Env, Git Commit and Plain Text have small modules of their own),
  registered with the language. There is no global default to override and no
  merging, so a language's settings are read in one place. Languages that share
  settings call the same function (JSON/JSONC, TypeScript/TSX/JavaScript,
  Markdown/Markdown-Inline, Go Mod/Go Work). Buffers without a
  registered language use `LanguageSettings::fallback()` (in `language`).
  - Per-language fields are only those a language may need to differ in: tab
    size, hard tabs, soft wrap, preferred line length, wrap guides, format on
    save, formatter, code actions on format, trailing whitespace / final
    newline on save, document symbols source, rewrap scope, on-type
    formatting, auto-indent on paste, and word completions.
  - Everything else is an editor-wide constant in `language::language_settings`
    (soft-wrap indent, indent guides, line ending, LSP folding ranges, visible
    whitespace, inlay hints, auto-indent mode, LSP completion options) or always on with no setting: comment/list continuation,
    list indent on tab, autoclose and auto-surround, linked edits, completions
    on input and their documentation, word diff, language tasks (LSP tasks
    preferred), and language servers.
  - JSX tag auto-close applies to languages whose `config.toml` has a
    `[jsx_tag_auto_close]` section (JavaScript, TSX); there is no setting.
  - Extra file globs that select a language before path suffixes (`tsconfig*.json`
    → JSONC, `.env.*` → Env, agent rule files → Markdown) are registered with the
    language's settings. `config.toml` carries no settings (tab size, hard tabs,
    soft wrap, auto-indent on paste).
  - There are no per-language task variables, so the Rust run/target-dir and
    Python test-runner overrides are gone.
- Tree-sitter grammars are only bundled for languages edited seriously: Bash,
  CSS, Go, HTML (with injected JS/CSS), Java, JavaScript, JSON/JSONC, Markdown,
  Python, Rust, TSX, TypeScript, YAML. They drive highlighting plus
  structure-aware features (auto-indent, brackets, outline, text objects,
  runnables, string/comment scopes). They are always compiled in (no feature gate).
- One language, one file: everything for a language lives in
  `crates/languages/src`. Its module (`rust.rs`) has a `languages()` function
  returning its `LanguageDef`s: tree-sitter grammar, LSP adapters, task
  context, manifest name, semantic token rules, settings and extra file globs.
  Next to it, its directory (`rust/`) holds `config.toml` and the tree-sitter
  queries, embedded and looked up by directory name. `languages::init` is the
  single place that lists the modules and registers every definition.
  - Modules that cover several languages return them all (Go/Go Mod/Go Work,
    JSON/JSONC, Markdown/Markdown-Inline, Terraform/Terraform Vars,
    TSX/TypeScript/JavaScript). Env uses the Bash grammar, JSONC the JSON
    grammar and JavaScript the TSX grammar.
  - The grammar is passed to the registry with the loaded language. There is
    no grammar-name registry and `config.toml` has no `grammar` key.
- Markdown uses the upstream `tree-sitter-md` crate from crates.io (no fork).
  Outlines use LSP document symbols by default
  (`document_symbols: "on"`), but Markdown overrides this to tree-sitter
  (`"off"`) because there is no Markdown language server; headings make up the
  outline. LSP symbols are fetched per buffer, so in a multibuffer refreshing one
  file never cancels another file's pending fetch.
- As long as the language server has no symbols for a file (not installed, still loading, failed, empty answer), the
  outline comes from the syntax tree. An empty answer isn't final: the server is asked again when it finishes work or
  asks for a refresh of hints or tokens, as there is no such request for symbols. The first empty answer for a file
  whose syntax tree has symbols is logged. In Structure, folds and the selection stay when the source changes.
- Diff, Git Commit, Go Mod, Go Work, Terraform, Terraform Vars and TOML are
  still registered languages (file matching, comments, brackets, gopls for Go
  Mod/Work, terraform-ls for Terraform, tombi for TOML, Diff's
  keep-trailing-whitespace settings, the Git Commit editor)
  but have no grammar, so they get rough highlighting only and none of the
  structure-aware features.
- TOML's language server is `tombi` (`tombi lsp`). It provides formatting
  (the TOML formatter under `"auto"`), lint diagnostics, completions and schema
  validation; configuration comes from the project's `tombi.toml` /
  `[tool.tombi]`.
- Terraform (`.tf`) and Terraform Vars (`.tfvars`) use `terraform-ls`
  (`terraform-ls serve`, from `PATH` only) with LSP language ids `terraform`
  and `terraform-vars`. It provides completions, navigation, references,
  hover, diagnostics, document symbols (the outline) and formatting (the
  formatter under `"auto"`). Other HCL files (`.hcl`, stacks, tests) are not
  registered and stay Plain Text.
- rust-analyzer's check runs `cargo clippy`. Clippy's Cargo-group lints
  (`wildcard_dependencies`, etc.) have no span and are reported at line 1 of
  the clippy config, once per crate and target. rust-analyzer drops
  diagnostics for files outside its VFS, and a virtual workspace root isn't in
  it, so the adapter adds the worktree root's `clippy.toml` / `.clippy.toml`
  (absolute paths) to `vfs.extraIncludes`. Exact duplicate diagnostics in a
  publish are collapsed to one. These warnings show in the diagnostics pane
  under the clippy config, not at the offending `Cargo.toml` line.
- C and C++ are not registered languages (no clangd, comments, brackets or
  per-language settings): their files open as Plain Text and are highlighted
  by the fallback below.
- SQL, Dockerfile, JSDoc, Regex and the hidden Zed Keybind Context
  languages are removed. Their files open as Plain Text and are still
  highlighted by the fallback below.
- A buffer's language comes only from its file (name/extension, first
  line) or a manual pick in the language selector. Untitled buffers
  are never detected from their contents (no ML detection, no
  `language_detection` setting) and stay Plain Text until saved or picked.
- The status bar language button and the language selector follow the buffer
  under the cursor, including in multi-buffer views (diffs, commits), and act
  on the pane shown in the current mode (the history pane in Git History).
- Buffers loaded from disk defer tree-sitter parsing:
  most bulk loads (project search, multi-file diffs) are never displayed, and
  a syntax tree costs many times the file's size. Parsing starts, and then
  stays on, when an editor draws any of the buffer's rows, or when a feature
  reads the tree off-screen (outline items without LSP symbols, a remote task
  context). Off-screen readers wait for that parse to finish before reading.
  Until then the buffer reports its file's language and resolves scopes from
  it. Edits to a still-deferred buffer skip autoindent: it needs the pre-edit
  syntax tree, and a blocking parse to get one isn't worth it for buffers
  nobody looks at. Diff base texts are not deferred this way (see `git.md`).
- Fallback highlighting: any buffer whose language has no tree-sitter grammar
  (including plain text) is highlighted with the Sublime/TextMate syntaxes
  bundled by `two-face` (syntect, Oniguruma regex). The syntax is picked by
  file name/extension, then language name, then the first line (shebang).
  A single file opened on its own (the file is its own worktree root) is
  detected by its file name like any other file.
  TextMate scopes are mapped onto the theme's syntax captures (keyword,
  string, comment, ...); accuracy is "good enough", not tree-sitter quality.
  - A few bundled syntaxes are replaced by patched copies vendored in
    `crates/language/src/fallback_syntaxes`, loaded as a small separate set
    that is looked up first (rebuilding the bundled set is too slow). TOML is
    patched for TOML 1.1 inline tables: spanning lines, comments and a
    trailing comma, as tombi formats them. SQL is replaced by one syntax for
    PostgreSQL, MySQL and ClickHouse, as the bundled one leaves AND, AS, ON,
    EXPLAIN and most dialect words plain. It matches words, not grammar: names
    after a dot and type words used as column names (`date`) stay plain.
  - Tokenization is lazy (only up to the rows being shown) and incremental:
    an edit re-tokenizes from the nearest checkpoint until the parser state
    converges with the state recorded before the edit.
  - The status bar language button shows the fallback syntax name (e.g.
    "TOML") when a buffer has no language or is Plain Text.
  - Buffers over 1 MiB and lines over 4096 bytes are not highlighted.
  - Injections (e.g. Markdown code blocks) whose language is unknown or has no
    grammar (```sql, ```c, ```toml, ...) are highlighted the same way, with the
    syntax looked up by the injection's language name. Each injection is
    tokenized from its start, independently of the rest of the buffer;
    injections over 64 KiB are not highlighted.
  - Search query inputs (buffer search, project search, text finder) are
    highlighted with the bundled "Regular Expression" syntax while regex mode
    is on, and stay unhighlighted otherwise.
  - LSP semantic tokens layer on top as usual.
- HTML uses `vscode-html-language-server` (from `vscode-langservers-extracted`),
  started with `--stdio` and `provideFormatter: true`.
- Jupyter notebooks and integrated REPL execution are removed, including kernel
  management, remote kernel launching, execution controls, settings, and shortcuts.
- Python source editing remains supported. `.ipynb` files open as ordinary text.
- Python tooling is uv-only:
  - The only Python language servers are `ty` (types, completions) and `ruff`
    (lint, format, organize imports); both run by default and `ruff` is the
    formatter. pyright, basedpyright and pylsp are removed.
  - Each resolves from the worktree's `.venv/bin`, then `PATH`, then
    `uvx <tool> server` (latest release from uv's cache).
  - There is no toolchain/virtual-environment discovery, selector, status bar
    item or persisted toolchain. The only environment ed knows is `.venv` at
    the worktree root; ty finds it on its own.
  - Built-in Python tasks (run file/module/selection, pytest) run
    through `uv run python …` from the worktree root.
  - `terminal.detect_venv` (bool, default true): terminals and tasks opened in a
    worktree with a `.venv` get `VIRTUAL_ENV` set and `.venv/bin` prepended to
    `PATH`; no activation script is run.
- Messages to a language server (requests, responses, notifications) are written
  in the order they were sent, through one queue. Notifications are serialized
  lazily but never overtake an earlier request, so e.g. a formatting request
  always sees the document version from the `didChange` sent before it.
- `initialize` sends the workspace as `workspaceFolders` plus `rootUri` (for
  servers that predate workspace folders); the long-deprecated `rootPath` is
  not sent.
- `editor::RestartLanguageServer` restarts the servers relevant to the current
  buffer, including servers previously stopped with `editor::StopLanguageServer`.
- The status-bar LSP menu keeps a stopped server listed as "Stopped" under the
  worktree it last ran in, so "Restart Server" and "Restart All Servers" stay
  reachable after stopping one or all servers.
- JSON schemas are not bundled. json-language-server downloads the SchemaStore
  schemas for `tsconfig*.json` and `package.json` itself on each start (no
  schema completion/validation offline); JSONC files get an inline
  trailing-comma schema. The `vscode/content` schema request is not handled.
- There is no managed Node.js runtime and no `node` settings (`node.path`,
  `node.npm_path` are removed). Node-based tooling uses `node`/`npx` from the
  shell `PATH`.
- Language servers are only installed when the user accepts the install pop-up
  (below), and there is no setting for a
  server's binary path (`lsp.<server>.binary.path` is removed). A server starts
  from a user installation the adapter finds (`PATH`, or the project). Node-based
  servers (css/html/json, yaml, bash, tombi) then fall back to
  `npx --yes --package <pkg> <bin>`, unpinned: npx prefers a version installed
  in the project, else the latest release from npm's cache, downloading it on
  first use.
- A missing server is not an error: its binary status is "Not Installed"
  (`BinaryStatus::NotInstalled`, raised by `find_binary` returning
  `ServerNotInstalled`). The LSP menu still lists it, greyed out like a stopped
  server and labelled "Not Installed", with "View Message" naming the binary
  it looked for on `PATH`; the activity indicator and the LSP button's
  indicator dot show nothing. Restarting the server after installing it starts
  it. A server is tied to its worktree when a buffer registers with it, before
  it runs, and the LSP button records that even before its menu exists;
  otherwise a server that never starts would have no menu entry. Any other
  startup problem (spawn or initialize failure, tsgo finding
  TypeScript < 7) is still a failure ("Failed to run …", "Error").
- Install pop-up (like OpenIDEA): when a server reports "Not Installed" and has
  a known install command, a notification "<server> is not installed" asks
  "Code insight for <languages> needs <binary>. Install it via <command>?"
  with an "Install" button. Install runs the command in the background in the
  project's shell environment, shows "Installing …", then either "installed"
  (auto-dismissed) and restarts the servers that command installs in that
  window's project, or "Failed to install" with the command's last output
  lines. Each install command is offered at most once per app session, across
  windows, whether accepted or dismissed. Only single user-level commands are
  used: `rustup component add rust-analyzer`; `brew install` for gopls,
  terraform-ls, ruff, ty, vscode-langservers-extracted (html/css/json),
  yaml-language-server, bash-language-server and tombi (Python and Node servers
  are only missing when `uvx`/`npx` are too, so not uv/npm). Project-resolved
  servers (tsgo, biome) have no install command and are never prompted for,
  so nothing is installed into the user's project. The table lives in
  `language_tools::lsp_install`.
- JavaScript, TypeScript and TSX run two servers, `tsgo` and `biome`. vtsls,
  typescript-language-server and ESLint are removed.
  - `tsgo` is the TypeScript 7 native language server (`tsc --lsp --stdio`).
    It provides completions, navigation, rename, hover, inlay hints and type
    errors. Only TypeScript 7+ is supported: the nearest
    `node_modules/typescript` at or above the worktree root is used when its
    major version is ≥ 7, and the server refuses to start (naming the found
    version) when it is older. Projects without `typescript` run
    `npx --yes --package typescript@^7 tsc --lsp --stdio`. `tsc` on `PATH` is
    never used, since it is commonly an old global install.
  - JavaScript gets the same tsgo features. Type errors only show where the
    project opts in (`checkJs` / `// @ts-check`).
- `biome` (`biome lsp-proxy`) runs for JavaScript, TypeScript, TSX, JSON, JSONC
  and CSS (alongside the JSON and CSS servers for those). It provides lint
  diagnostics and code actions (`source.fixAll.biome`,
  `source.organizeImports.biome`). It resolves like the Biome formatter, from the
  worktree root. Formatting stays on the Biome CLI (below).
- There are no `lsp.<server>` settings. Each adapter hardcodes its server's
  binary arguments, initialization options and workspace configuration
  (rust-analyzer: nightly rustfmt, clippy check, all cargo features). A
  settings change never restarts a server, since nothing that settings control
  feeds into a server's identity. yaml/json don't resolve relative schema paths
  against the worktree.
- YAML files under a `kube/` directory (`**/kube/**/*.yaml`, `*.yml`) use
  yaml-language-server's built-in `kubernetes` schema for completion, hover
  and validation. Core Kubernetes types only; a
  `# yaml-language-server: $schema=<url>` modeline covers other files and CRDs.
- Server binary statuses no longer include checking-for-update or downloading.
- No Vue.js support: no grammar, language server, `tsserver/request` bridge,
  default settings or `.vue` file icon. `.vue` files open as Plain Text.
- No Tailwind CSS or Emmet support: the `tailwindcss-language-server` and
  `emmet-language-server` adapters, Emmet abbreviation actions and the
  editor's inline input block are removed.
- No LSP call hierarchy: no Show Incoming/Outgoing Calls actions, menu items or
  picker. The client does not advertise `callHierarchy` capability, so servers
  never offer it.
- Grammar configs cannot scope language servers to syntax regions
  (`scope_opt_in_language_servers` / `opt_into_language_servers` removed).
- Which servers run for a language, and their order, is decided in code only:
  every adapter registered for the language runs, in registration order (the
  first is the primary server). The `languages.<lang>.language_servers` setting
  (`"!name"` / `"..."` syntax) is removed, as are "available" adapters that only
  start when named in settings. There is no `enable_language_server` setting.
- No direnv integration (`load_direnv` removed). A project's environment is the
  login shell's environment captured after `cd` into the worktree, so shell
  hooks (direnv, mise, asdf) still apply if configured in the user's shell.
- Yarn Plug'n'Play is not supported. LSP locations inside `.zip` archives or Yarn
  `__virtual__` paths are not resolved, and tsgo only uses
  `node_modules/typescript` (never `.yarn/sdks`).
  Yarn remains usable as a package manager / task runner (`yarn.lock` detection).
- Prettier is removed (no Prettier server, default Prettier install, plugins,
  `prettier` language setting, or `"prettier"` formatter value). Built-in formatting
  for web languages uses Biome instead:
  - `formatter: "auto"` formats CSS, GraphQL, JavaScript, JSON, JSONC, TSX and
    TypeScript with Biome; the list is hardcoded with no setting. Other languages
    under `"auto"` use the primary language server.
  - Biome resolves in order: nearest `node_modules/.bin/biome` above the file,
    `biome` on the shell `PATH`, then `npx --yes @biomejs/biome`.
  - Each format runs `biome format --stdin-file-path <path>` once, from the file's
    directory, so the project's `biome.json` applies. Unsaved buffers use
    `untitled.<ext>`. Editor settings such as `tab_size` are not passed to Biome.
  - Format Selections formats the whole buffer and keeps only edits that overlap
    the selections.
  - As with other `"auto"` formatters, Biome failures are logged and not shown to the user.
- Rename (`shift-f6`, or `ctrl-n` in a code editor) needs a language server that supports it; Java has its own, below.
  It changes every usage in the project, also in files that aren't open, and saves them straight away without formatting; nothing
  is staged. A notification gives the number of usages and files, with Undo.
  - Undo in any of the files whose last change is the rename takes it back in all of them and saves that; redo makes it
    again. Files that the server moved along (a Rust module) move back too. Later edits stay; a file where the renamed
    text itself changed since is left out and named. The last 5 renames can be taken back (`project::rename`).
  - Unsaved edits that a file already had are saved along, and the notification names that file.
  - A file that is read-only, changed on disk or can't be written is named with the reason, and opens in a tab with the
    edit still unsaved.
  - When nothing can be renamed, a notification gives the reason: no server for the language, server not running or still
    loading, read-only file, or the server's own words.
- Java rename needs no language server (`project::java_rename`). Names are resolved from the source of the project, of
  repositories next to it and of the JDK's `src.zip`, read for each rename and dropped afterwards, so nothing is kept
  in memory between renames.
  - It covers local variables, parameters (with their `@param`), type parameters, fields, enum constants, methods with
    all their overrides, record components (field, accessor and constructor parameter), and classes, interfaces, enums,
    records and annotations. A top-level type named like its file moves the file along.
  - The edits first show in a read-only tab, old name struck through and the new one after it. No file or buffer changes
    until `cmd-s` or the Rename button, which changes and saves all of them as one undo step, as above. Closing the tab
    or Cancel drops the rename.
  - `backspace` or Leave Out leaves the usage at the cursor out, `shift-backspace` or Whole File all of its file; the
    same again takes them in.
  - A usage that can't be resolved for certain, such as a member of a value whose type comes from a library without
    source, is never renamed. The tab and the notification count these places, and a button lists them in a tab.
  - Refused, with the reason: names declared in a library, methods that override a library's, methods of a class that
    inherits from a class without source, a name that itself can't be resolved, packages, labels, an annotation's
    `value`, keywords and invalid names, and names that would clash or change what another name refers to. The plan is
    checked by resolving all touched names again as if it were made.
  - Strings, other comments and files that aren't Java stay as they are.
- Java inline (`project::java_inline`): Show Code Actions (`alt-enter`) and the right-click menu replace a local variable,
  a private field or a constant (`static final`) that has a value at its declaration with that value and remove the
  declaration. From a use, Show Code Actions also offers to replace only that one. It has no shortcut of its own.
  - The menu is made by a look at the file alone, so it is there at once. Everything else is checked when it is chosen;
    a refusal says why in a toast and changes nothing. There is no "inline anyway".
  - What the code does has to stay the same (`project::java_effects`). A value that may do something, or gives another
    result each time, is only inlined where it is used exactly once and nothing that matters runs before that place: not
    in a loop, lambda, branch or `try`. A value that reads what other code may change isn't moved past code that may
    change it. Constants, variables that aren't written again, methods of `String`, numbers and `java.time` can go anywhere.
  - Calls of the project's own methods always count as doing something; their code isn't looked at.
  - A constant that another file uses is refused, and the file is named: its declaration couldn't go. Only one use of it
    can still be replaced.
  - Parentheses and a cast to the declared type are only added where they matter. Casts that the compiler would warn
    about (needless or unchecked ones) are refused instead, as builds with `-Xlint:all -Werror` would fail.
  - The plan is checked as a rename's is: the names around every changed place are resolved again and have to mean the
    same.
  - It is one undo step, together with the imports that only the inline has made unused. Others stay.
- Java imports (`project::java_imports`, `project::java_classes`), without a language server:
  - Import class: for a name that nothing in the file, its package, `java.lang` or a superclass explains, Show Code
    Actions lists the classes that fit, up to 12. The right-click menu has Import Class, which imports the only one or
    opens that list. The most imported one in the project comes first.
  - Candidates are public classes of the project's modules that the module depends on, of the repositories next to it, of
    the JDK's exported packages and of the libraries in Gradle's cache. Gradle's record of the last build
    (`.gradle/**/executionHistory.bin`) tells what the module and source set were compiled with; without it, every
    library that the project uses counts. Nested classes are found in the project and next to it; those of the JDK and
    of libraries only if the module imports them elsewhere.
  - The new import goes where the file's order has it: others, `javax` with `java`, static ones, an empty line between
    these and each sorted by character. Existing imports are never moved.
  - Remove unused imports: in Show Code Actions, in the right-click menu on an import, and with `ctrl-alt-o` (optimise
    imports), which only removes and doesn't sort. In a file with a syntax error it refuses.
  - An import goes only if its name is nowhere in the code but after a dot. So wildcard imports always stay, a static one
    stays if its name is anywhere, and any import stays that a Javadoc reference (`{@link …}`, `@see`, `@throws` and the
    like) names. Names in other comments and strings don't count.
- Java extract (`project::java_extract`), without a language server: a selected expression becomes a variable or a
  constant, from Show Code Actions (`alt-enter`) and, only when it fits, the right-click menu. No shortcuts.
  - The selection must be exactly one expression with a value; spaces around it and the `;` behind it don't matter.
    Assignments, `null`, `this`, names of classes and calls without a result are refused.
  - Variable: declared before the statement. A branch, loop or `case ->` without braces gets them, with a `yield` where
    the case has a value. It is refused where the expression would run at another time, a different number of times, before
    code that comes first now, or outside of its `try`: in the right side of `&&`, a branch of `?:`, the condition of a
    loop, a lambda. Values that nothing can change may leave those.
  - The type is written out, with its import; `var` is for `new X()`, as in the project, and for types with wildcards.
    Where the type isn't certain or comes from the place, it is refused.
  - Constant: `private static final`, after the constants at the top of the class, below those that it uses. Only for
    literals, other constants and objects of the JDK that never change, made of those. Not for something that can be
    changed (arrays, own objects), and not in interfaces or the arguments of enum constants.
  - Equal expressions are a second entry (`… for All Equal Expressions`), never done unasked. For a variable: those after
    it in the same block, if nothing can change the value. For a constant: those in the same class.
  - The result is resolved again like that of an inline before anything is changed.
  - The new name is then selected at all its places (`editor::java_naming`) and what is typed there belongs to the same
    undo step. Enter ends that and asks for another name if it isn't valid or taken; Escape or selecting something else
    ends it as it is.
- Usages (`alt-f7`) open in the references tab (`editor.md`), from a declaration or a usage. Java needs no language
  server for it (`project::java_usages`); it reads the source as the rename does and keeps nothing in memory.
  - It covers methods, classes, fields, constructors, enum constants, record components, parameters, local variables
    and type parameters. The declaration itself, imports and comments aren't usages.
  - A method's usages include calls through the interface or superclass methods it overrides or implements, as in
    IntelliJ, not calls to the methods that override it. A class's usages include `new`; a constructor's are its calls,
    with `this(…)` and `super(…)`.
  - Places that can't be resolved for certain are never mixed in: the tab has a yellow "3 places are uncertain" that
    lists them in their own tab, and the list below shows them in a group of their own.
  - The kinds of Java usages come from the syntax around the name (`project::java_usage_kinds`), in this order:
    - Fields, variables, parameters: Write (assignment, compound assignment, `++`, `--`, an annotation's element) and
      Read. `x += 1` is only a write. Storing into an array or into a member of `x` reads `x`.
    - Types: used in a declaration (extends, implements, `throws`, the type of a field, parameter, variable or
      result), new instance, and other (casts, `instanceof`, static access, class literals, annotations, new arrays).
    - Methods and constructors: call and method reference.
    - Code that doesn't parse has an unknown kind, in a group that says so. The kind of an uncertain place is only
      shown by its color, in the uncertain group.
    - The initial value in a declaration is listed with the writes, but it isn't a usage and isn't counted, so that the
      numbers add up to the usage count.
    - An assignment in a setter is a write of the field; calls of the setter are only usages of the setter.
  - Language servers don't tell the kind of a reference, so usages in other languages have no groups.
  - No usages is said in a toast, which adds when the method overrides a library's, as the library may call it.
  - Folders outside git that the project hasn't looked into yet are searched too, without build output. Files that git
    ignores are not.
  - In a file of a repository next to the project (a local clone of a dependency) the `src` folders of that repository
    and its modules are searched together with the project. They are only read, and nothing is kept. From a file of the
    project, that repository isn't searched. Files of the JDK and Maven libraries have no usages; that is said.
- Usage counts: "5 usages" in the style of an inlay hint at the end of the line that declares something, in the files
  of the project (`editor::usage_counts`). A click on it, plain or with cmd, does what cmd-click on the name does and
  leaves the caret alone. A number that may be wrong isn't shown:
  - Java, for classes, constructors, methods and fields (`project::java_counts`): the numbers are those of `alt-f7`.
    "5+ usages" means that there are uncertain places too. "no usages" is only said when that is sure. Nothing is shown
    when only uncertain places were found, or when something other than the source may use it: constructors, `main`,
    whatever has an annotation other than the likes of `@Override`, fields next to annotated ones, methods that
    override a library's or an annotated one, and classes with annotated members or a library supertype.
  - Rust, for types, traits, functions and constants (`lsp_store::usage_counts`), not fields: the numbers are
    rust-analyzer's, with imports and implementations of a trait's method as in its list of references. No usages is
    never shown, as the server doesn't tell it from a call through a trait or a macro.
  - A line that declares several things has no number.
  - They are counted in the background when a file is shown, and again 2 s after the last change in the file, on disk
    or, for Rust, in what the server knows. A change or closing the file stops the count. Rust starts with what is on
    the screen and waits until the server has loaded the project. Meanwhile the old numbers stay at the ends of their
    lines.
  - Only the numbers in open editors are kept: there is no index.
- Icons right of the line number, as in IntelliJ, lead from a declaration to what implements or overrides it (arrow
  down) and from a method to what it implements or overrides (arrow up); green for interfaces, traits and abstract
  methods, blue for classes and methods with code (`editor::relations`). The tooltip names the only place or counts
  them; a click goes there or lists several as usages are listed. They come with the usage counts, by the same rules.
  Such files always have room for one icon in a line, and for two where a line has both.
  - Java (`project::java_implementations`): types with classes below them at any depth, with anonymous classes, enums
    and records but not interfaces; methods with an overriding method that has code, also one that a class inherits
    from a class which doesn't know the interface. The way up goes to the nearest methods, also in libraries whose
    source is known. Lambdas and method references aren't looked for. What isn't certain is only counted in the
    tooltip and shown in a group of its own in the list; there is no icon if nothing is certain.
  - Files of libraries have the icons too, without counts. They are found once, when the file is opened.
  - Rust (`lsp_store::rust_implementations`): traits and their methods, as rust-analyzer counts them, and the methods
    in an `impl` of a trait, not associated types and constants.
- Go to implementation (`cmd-alt-b`, the context menu) in Java needs no language server and does the same as a click on
  the arrow down. It also works from a call or the name of a type; then the code that is named comes first if it has a
  body, as it may be what runs.
  - What a library declares is also looked for in libraries: for a repository next to the project in that repository,
    for the JDK and Maven libraries in all that the project is compiled with, and in the JDK for its own types.
  - The libraries' archives are read in memory (`project::java_libraries`); only files with results are taken out, and
    nothing is kept. That takes 0.2 s for a repository and 0.5 to 1 s for the rest, so 100 files of libraries are
    looked into at most, those of the declaring library first. A toast says if there are more.
  - Another search, Escape or closing the file stops it.
- Go to definition (cmd-click, `cmd-b`) on the name of a declaration goes to its usages, in every language: one is
  jumped to, several show in a list at the caret, none says so. A plain click only places the caret.
  - No click ends in silence: whatever can't be looked up says why in a toast, also a click on something without a name.
- External library sources (e.g. dependency crates) open as library worktrees,
  see "External libraries" in `project-panel.md`. Each language recognizes its
  own library paths through a `LibraryProvider` registered by the `languages`
  crate. Rust recognizes, by directory layout only (any `CARGO_HOME` /
  `RUSTUP_HOME`):
  - `registry/src/<index>/<name>-<version>/`, named `<name>-<version>`
  - `git/checkouts/<repo>-<hash>/<rev>/`, named `<repo>@<rev>`
  - `lib/rustlib/src/rust/library/<crate>/` (std sources), named `<crate>`

## Java

- No language server: jdtls was measured at ~1.2–2.4 GB with its Gradle daemon,
  needs JDK 25 and writes Eclipse metadata into every module
  (`research/java-support.html`). Java gets a tree-sitter grammar and, for
  navigation, an in-process index instead.
- Highlighting follows Darcula's roles rather than colouring every identifier:
  method declarations, fields (declared, `this.x`, `Type.x`) and ALL_CAPS
  constants, enum constants, annotations, keywords and primitive types are
  coloured; calls, locals, parameters and type uses stay plain. Javadoc
  (`/** */`) is `comment.doc`.
- Structure comes from `outline.scm` (`document_symbols` off): types, fields
  (one row per declarator), enum constants, and methods / constructors shown
  with their whole parameter list, `handle(List<String> ids, int retries)`.
- Go to definition (cmd-click, cmd-hover underline) needs no server. The resolver of rename and usages answers first
  when it is certain, for names in the project, in a repository next to it, in the JDK and in Maven libraries, and from
  any of these files.
  It knows the type of every step of a chain (`START.plusDays(1).withHour(0)`, `list.get(0).name()`), with generics,
  lambdas, `var` and inherited members, and tells overloads apart by the types of the arguments; if several still fit
  they open as a list.
  - A member of what a call returns is never guessed: if a step's type isn't known, nothing opens.
  - A click on a name that leads nowhere says so in a toast: its source wasn't found, or it isn't certain what it
    means, with the libraries whose source is missing.
- Other names that the resolver isn't certain about are looked up by their text (`project::java_navigation`), from the
  `package` / `import` lines:
  explicit imports, nested types (`Outer.Inner`, an import of a nested type),
  types declared in the same file, the same package, then wildcard imports and
  `java.lang`. `Type.member` and static imports resolve the member (method,
  field, constant, enum constant, nested type) declared in that type. Comments
  are blanked first, so prose never reads as a declaration.
  - Overloads are told apart by the number of arguments only; what is left
    opens as a list.
  - A bare ALL_CAPS name that isn't imported is a constant first (in this file,
    then of `import static X.*` classes and supertypes), but may also be a type
    of that name.
  - `variable.member` goes through the variable's declared type: the nearest
    field, parameter, local, for-each, catch or pattern declaration of that
    name before the click (else the first after it, a field declared below),
    generics and arrays dropped; `var x = new Foo()` takes `Foo`. A declared variable comes before a type of that
    name, so `START.plusDays()` works for a constant.
  - A bare name or `this.name` is looked up in the file's outline (any type in
    the file); a bare name that isn't a call and has a declaration in the file
    jumps to that local, parameter or field.
  - A member not declared in its type is looked up in what the type extends
    or implements (`Enum` and `Record` included), resolved with that file's
    imports, nearest first (at most 24 types visited), and last in `Object`.
  - A fully qualified name is looked up as `<package path>/<Class>.java` under
    every project `src/<set>/java` folder (found in the worktrees, the file
    checked on disk since deep folders outside a git repository are scanned
    lazily; no Gradle), then
    under sibling repositories of the project's folders,
    `../<repo>/<module>/src/main/java` or `../<repo>/src/main/java`: a local
    clone of a dependency, such as core-ng next to ub-project, is found with no
    configuration.
  - The JDK's own classes (`java.*`, `javax.*`, `jdk.*`, …) come from its
    `lib/src.zip`: the clicked class alone is taken out with `unzip` (~10 ms)
    into `~/.cache/intelliED/jdk-sources/jdk-<version>/`, which opens as a
    read-only library. The JDK is `JAVA_HOME`, else macOS's default
    (`/usr/libexec/java_home`), else any installed one with sources; the
    project's toolchain version is not read.
  - Classes of Maven libraries come last, from the `-sources.jar` files in Gradle's cache (`project::java_maven`).
    Nothing is downloaded, Gradle isn't run and its folder is only read. The clicked class alone is taken out into
    `~/.cache/intelliED/maven-sources/<group>/<artifact>-<version>/`, which opens as a read-only library.
    - Which artifact has a class is known from an index of the packages in the cached jars, made at the first use
      (~0.1 s) and kept; it is made again when an artifact was added.
    - The version is the one that most class paths of the project's last builds have, from the record in
      `<project>/.gradle/<version>/executionHistory`, but not below one that the build files or version catalogs name;
      without a record the named one, else the highest in the cache. The POM files can't tell, as Gradle deletes them
      from its cache after a while. The record's format is Gradle's own, so only the jar paths in it are read; jars
      close to each other are taken for one class path.
    - Whenever a click opens a library whose version isn't certain by that, a toast names the version, the others and
      why. If the version that is used has no source jar, none of another version is opened: a toast names the library, that
      its source has to be downloaded first, the versions that have it, and about how large it is, going by the jar
      (0.7 of it, as for most libraries that have both). Whether it was published can't be known offline.
    - Go to definition and go to implementation read them. Usages, rename and inline treat Maven libraries as unknown.
  - Jars that the project keeps itself are libraries too (`project::java_jars`): those that a module's build file names
    as a dependency with `files("lib/a-1.0.jar")`, or in a folder with `fileTree("lib")`, with `a-1.0-sources.jar` next
    to them. They open and are searched like Maven libraries.
    - Who sees one decides, as several libraries and modules may have a class of the same name: the module itself, and
      those that depend on it if it is an `api` dependency. The classes of the module and of the modules that it depends
      on come first, then its own jars, then everything else.
    - Without a source jar, a toast says that it is missing. The class of another library with the same name isn't shown
      instead, and nothing is decompiled.
    - Only paths written as text are read, relative to the module: no variables and no `rootProject.files(…)`.
  - What changes code (rename, inline, extract, imports) works in files of the project only.
  - The declaration inside the file comes from its outline, so the cursor lands
    on the type or member name. Buffers opened for this are parsed at once
    (they would otherwise defer parsing until shown).
  - A sibling repository opens as a read-only library worktree named after it
    (`JavaSourcesLibraryProvider`, only for repositories that resolved a name).
    Once per session, if the repository's latest tag differs from the version
    the project pins for that module in `gradle/libs.versions.toml`, a toast
    says so (`core-ng-project is at 9.7.0, but this project uses core-ng
    9.6.7`).
- Saving changes nothing: no format on save, no trailing-whitespace or final
  newline fixes, so files shared with IntelliJ users don't pick up whitespace
  diffs.
