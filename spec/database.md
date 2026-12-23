# Database

## Decision

The Database tool window talks to databases through their own command-line
clients, as git support uses the system `git`; no database driver is linked
and no async runtime is added:

| kind | client | output |
|---|---|---|
| PostgreSQL | `psql --csv` (`brew install libpq`) | CSV, NULL printed as `\x01` |
| MySQL | `mysql --batch --xml` (`brew install mysql-client`) | XML, NULL is `xsi:nil` |
| ClickHouse | `curl` to the HTTP interface | `TabSeparatedWithNames`, NULL is `\N` |

IntelliJ uses JDBC drivers (needs a JVM) and OpenIDEA links `sqlx` on tokio;
both were ruled out as too heavy. Clients are looked up on PATH, then in
Homebrew's prefixes including the keg-only `libpq` and `mysql-client`. A
missing client is an error naming the `brew install` that provides it.

## Data sources

- Saved in `<data dir>/databases.json` (kind, name, host, port, user,
  database), shared by every project and never written into one. Passwords
  are in the login Keychain (service `intelliED.database`, account the
  source's id), read with `security` for each run.
- Passwords never appear in a process's arguments: `PGPASSWORD` for psql, a
  0600 `--defaults-extra-file` (deleted after the run) for mysql, and a curl
  config on stdin (`-K -`) that also carries the statement for ClickHouse.
- Add / Edit Data Source: kind (PostgreSQL / MySQL / ClickHouse), name
  (defaults to `kind host`), host, port (follows the kind's default while
  untouched), user, password (masked; as IntelliJ, editing leaves the field
  empty with a `<hidden>` placeholder: empty keeps the saved password, which
  Test Connection then uses, and anything typed or pasted replaces it whole,
  minus a trailing newline), database
  (optional for MySQL and ClickHouse). Test Connection runs `SELECT 1`. A
  ClickHouse host may be a full `http(s)://` URL;
  a bare host uses `https` on ports 443 and 8443, `http` otherwise.
- Delete asks first and removes the Keychain password; the database is not
  touched.

## Tool window

- In the right dock (`database::ToggleFocus`), so the right stripe shows its
  "Database" button. A toolbar: New Data Source, Refresh (the selected node,
  or every expanded source), New Query Console.
- The tree: data source → (PostgreSQL) the server's databases → schemas, or
  (MySQL, ClickHouse) databases; system ones hidden → tables and views →
  columns with their types and defaults (`varchar = 'new'`). Tables show their
  size (with indexes; the tooltip splits it, except on ClickHouse), read by a
  second query after the tables are listed: PostgreSQL waits for a locked table
  there, which must not hold up the tree. A failure only leaves the sizes out.
  As in IntelliJ, PostgreSQL lists every database
  the user may connect to (not templates, nor Cloud SQL's `cloudsqladmin` /
  RDS's `rdsadmin`), not just the source's own: a PostgreSQL connection is per
  database, so everything under a database node, its tables' data and its
  consoles connect to that database. A row keeps its name whole and cuts the
  muted `user@host` detail first. Each level is listed from `information_schema` / `system.*` the
  first time it is expanded; errors show in place.
- Icons follow OpenIDEA (Apache-2.0, `assets/icons/database`): coloured brand
  icons per data source kind (light / dark variants), drawn as images since
  icon SVGs are single-colour; schema, table, view and column glyphs are tinted
  like other tree icons.
- Right-click: New Query Console, Refresh, Edit / Delete Data Source (on a
  source); Open Data and Copy Name (on a table). Double-clicking a table opens
  its data.

## Query console

- A tab per console: an SQL editor over a results grid (the tabular data
  preview's `TableView`). `cmd-enter` (`database::RunStatement`) runs the
  selection, or the `;`-separated statement under the cursor (semicolons in
  quotes and comments don't split). One statement per run.
- Results keep the first 1,000 rows ("first 1000 rows" in the summary); NULL
  shows as a muted `<null>`. A statement without rows shows the client's status
  (`UPDATE 1`) or "OK"; an empty MySQL result shows "0 rows" (its XML names
  no columns). Errors show the client's message.
- Open Data is a console with `SELECT * … LIMIT 500`, run at once, with a
  few-line editor so the grid takes most of the tab.
- Not yet: editing rows in the grid, SQL highlighting and completion,
  cancelling a running statement, multiple result sets.
