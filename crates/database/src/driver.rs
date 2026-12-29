//! Talks to the databases through their own command-line clients, as git
//! support uses the system `git`: `psql --csv` for PostgreSQL, `mysql --xml`
//! for MySQL and ClickHouse's HTTP interface through `curl`. Nothing here
//! links a database driver.

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use serde::Deserialize;
use serde::Serialize;

/// Rows kept from one result; the rest are dropped and the result is marked truncated.
pub const MAX_ROWS: usize = 1000;
/// Rows shown when a table is opened.
pub const PREVIEW_ROWS: usize = 500;
/// What `psql` prints for NULL, so it can't be confused with an empty string.
const PSQL_NULL: &str = "\u{1}";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbKind {
    Postgres,
    MySql,
    ClickHouse,
}

impl DbKind {
    pub const ALL: [DbKind; 3] = [DbKind::Postgres, DbKind::MySql, DbKind::ClickHouse];

    pub const fn label(self) -> &'static str {
        match self {
            DbKind::Postgres => "PostgreSQL",
            DbKind::MySql => "MySQL",
            DbKind::ClickHouse => "ClickHouse",
        }
    }

    pub const fn default_port(self) -> u16 {
        match self {
            DbKind::Postgres => 5432,
            DbKind::MySql => 3306,
            DbKind::ClickHouse => 8123,
        }
    }

    /// The command-line client this kind runs.
    pub const fn program(self) -> &'static str {
        match self {
            DbKind::Postgres => "psql",
            DbKind::MySql => "mysql",
            DbKind::ClickHouse => "curl",
        }
    }

    /// How to get the client when it isn't installed.
    pub const fn install_hint(self) -> &'static str {
        match self {
            DbKind::Postgres => "brew install libpq",
            DbKind::MySql => "brew install mysql-client",
            DbKind::ClickHouse => "curl ships with macOS",
        }
    }

    /// What the tree's second level is called: PostgreSQL schemas, MySQL and ClickHouse databases.
    pub const fn schema_noun(self) -> &'static str {
        match self {
            DbKind::Postgres => "schema",
            DbKind::MySql | DbKind::ClickHouse => "database",
        }
    }
}

/// Everything needed to connect, with the password already read from the Keychain.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionParams {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Option<String>,
    /// PostgreSQL's database; for MySQL and ClickHouse the default database, may be empty.
    pub database: String,
}

/// A statement's result: column names and rows (`None` is SQL NULL), or a message for
/// statements that return no rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// Rows past [`MAX_ROWS`] were dropped.
    pub truncated: bool,
    /// For a statement without rows: the client's status (e.g. `UPDATE 3`) or "OK".
    pub message: Option<String>,
}

/// One run of a client: program arguments, extra environment, standard input, and a
/// file holding credentials that must exist while it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub stdin: String,
    pub credentials_file: Option<(PathBuf, String)>,
}

/// Builds the client invocation that runs `sql`. `scratch_dir` holds the MySQL
/// credentials file, so the password never shows in the process list.
pub fn invocation(kind: DbKind, params: &ConnectionParams, sql: &str, scratch_dir: &Path) -> Invocation {
    match kind {
        DbKind::Postgres => {
            let mut args: Vec<String> = [
                "--no-psqlrc",
                "--csv",
                "-v",
                "ON_ERROR_STOP=1",
                "-P",
                &format!("null={PSQL_NULL}"),
                "-h",
                &params.host,
                "-p",
                &params.port.to_string(),
                "-f",
                "-",
            ]
            .map(String::from)
            .to_vec();
            if !params.user.is_empty() {
                args.extend(["-U".to_string(), params.user.clone()]);
            }
            if !params.database.is_empty() {
                args.extend(["-d".to_string(), params.database.clone()]);
            }
            let mut env = vec![
                ("PGCONNECT_TIMEOUT".to_string(), "10".to_string()),
                ("PGAPPNAME".to_string(), "intelliED".to_string()),
            ];
            if let Some(password) = &params.password {
                env.push(("PGPASSWORD".to_string(), password.clone()));
            }
            Invocation { args, env, stdin: sql.to_string(), credentials_file: None }
        }
        DbKind::MySql => {
            let credentials = scratch_dir.join(format!("intellied-mysql-{}.cnf", std::process::id()));
            let mut file = String::from("[client]\n");
            if let Some(password) = &params.password {
                writeln!(file, "password=\"{}\"", password.replace('\\', "\\\\").replace('"', "\\\"")).ok();
            }
            // `--defaults-extra-file` must come first.
            let mut args = vec![
                format!("--defaults-extra-file={}", credentials.display()),
                // XML, unlike `--batch`'s tab-separated text, tells NULL from the string "NULL".
                "--batch".to_string(),
                "--xml".to_string(),
                "--protocol=TCP".to_string(),
                "--connect-timeout=10".to_string(),
                "--default-character-set=utf8mb4".to_string(),
                "-h".to_string(),
                params.host.clone(),
                "-P".to_string(),
                params.port.to_string(),
            ];
            if !params.user.is_empty() {
                args.extend(["-u".to_string(), params.user.clone()]);
            }
            if !params.database.is_empty() {
                args.extend(["-D".to_string(), params.database.clone()]);
            }
            Invocation { args, env: Vec::new(), stdin: sql.to_string(), credentials_file: Some((credentials, file)) }
        }
        DbKind::ClickHouse => {
            let mut url = format!("{}/?default_format=TabSeparatedWithNames", clickhouse_base_url(params));
            if !params.database.is_empty() {
                write!(url, "&database={}", percent_encode(&params.database)).ok();
            }
            // Everything goes in a curl config on stdin, so neither the password nor the
            // statement shows in the process list.
            let mut config = format!("url = {}\n", curl_config_string(&url));
            let user = if params.user.is_empty() { "default" } else { &params.user };
            writeln!(
                config,
                "user = {}",
                curl_config_string(&format!("{user}:{}", params.password.as_deref().unwrap_or_default()))
            )
            .ok();
            writeln!(config, "data-binary = {}", curl_config_string(sql)).ok();
            let args = ["-sS", "--fail-with-body", "--connect-timeout", "10", "--max-time", "600", "-K", "-"]
                .map(String::from)
                .to_vec();
            Invocation { args, env: Vec::new(), stdin: config, credentials_file: None }
        }
    }
}

/// The HTTP interface's base URL. A bare host on ClickHouse's TLS ports (443, 8443)
/// gets `https`, as the JDBC driver does; plain `http` there gets an empty reply.
fn clickhouse_base_url(params: &ConnectionParams) -> String {
    if params.host.starts_with("http://") || params.host.starts_with("https://") {
        return params.host.trim_end_matches('/').to_string();
    }
    let scheme = if matches!(params.port, 443 | 8443) { "https" } else { "http" };
    format!("{scheme}://{}:{}", params.host, params.port)
}

/// A double-quoted curl config value.
fn curl_config_string(value: &str) -> String {
    let mut quoted = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Where to look for a client: PATH (an app opened from Finder has a short one),
/// then Homebrew's prefixes, including the keg-only `libpq` and `mysql-client`.
pub fn program_candidates(kind: DbKind, path_env: Option<&str>) -> Vec<PathBuf> {
    let program = kind.program();
    let mut dirs: Vec<PathBuf> = path_env.into_iter().flat_map(|path| path.split(':')).map(PathBuf::from).collect();
    for prefix in ["/opt/homebrew", "/usr/local"] {
        dirs.push(PathBuf::from(format!("{prefix}/bin")));
        match kind {
            DbKind::Postgres => dirs.push(PathBuf::from(format!("{prefix}/opt/libpq/bin"))),
            DbKind::MySql => dirs.push(PathBuf::from(format!("{prefix}/opt/mysql-client/bin"))),
            DbKind::ClickHouse => {}
        }
    }
    dirs.push(PathBuf::from("/usr/bin"));
    dirs.into_iter().filter(|dir| !dir.as_os_str().is_empty()).map(|dir| dir.join(program)).collect()
}

/// The client for `kind`, or an error saying how to install it.
pub fn find_program(kind: DbKind) -> Result<PathBuf> {
    let path = std::env::var("PATH").ok();
    program_candidates(kind, path.as_deref())
        .into_iter()
        .find(|candidate| candidate.is_file())
        .with_context(|| format!("`{}` was not found. Install it with `{}`.", kind.program(), kind.install_hint()))
}

/// Turns a client's output into a result of at most `max_rows` rows. `stdout` is the whole output of
/// a successful run.
pub fn parse_output(kind: DbKind, stdout: &str, max_rows: usize) -> QueryResult {
    let records = match kind {
        DbKind::Postgres => {
            // A statement without rows prints its command tag (`UPDATE 3`, `CREATE TABLE`).
            let trimmed = stdout.trim();
            if is_command_tag(trimmed) {
                return QueryResult { message: Some(trimmed.to_string()), ..Default::default() };
            }
            parse_csv(stdout)
                .into_iter()
                .map(|record| record.into_iter().map(|field| field.filter(|value| value != PSQL_NULL)).collect())
                .collect::<Vec<Vec<Option<String>>>>()
        }
        DbKind::MySql => return parse_mysql_xml(stdout, max_rows),
        DbKind::ClickHouse => parse_tsv(stdout, "\\N"),
    };
    let mut records = records.into_iter();
    let Some(header) = records.next() else {
        return QueryResult { message: Some("OK".to_string()), ..Default::default() };
    };
    let columns: Vec<String> = header.into_iter().map(Option::unwrap_or_default).collect();
    let mut rows: Vec<Vec<Option<String>>> = records.by_ref().take(max_rows).collect();
    let truncated = records.next().is_some();
    for row in &mut rows {
        row.resize(columns.len(), None);
    }
    QueryResult { columns, rows, truncated, message: None }
}

/// `mysql --xml` output: the first result set's rows; SQL NULL is `xsi:nil="true"`. A result
/// set without rows names no columns, so it is reported as "0 rows".
fn parse_mysql_xml(xml: &str, max_rows: usize) -> QueryResult {
    let Some(start) = xml.find("<resultset") else {
        return QueryResult { message: Some("OK".to_string()), ..Default::default() };
    };
    let resultset = &xml[start..xml[start..].find("</resultset>").map_or(xml.len(), |end| start + end)];
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    let mut truncated = false;
    for row_text in resultset.split("<row>").skip(1) {
        let row_text = row_text.split("</row>").next().unwrap_or_default();
        if rows.len() == max_rows {
            truncated = true;
            break;
        }
        let mut row = Vec::new();
        for field in row_text.split("<field name=\"").skip(1) {
            let Some((name, rest)) = field.split_once('"') else {
                continue;
            };
            if rows.is_empty() {
                columns.push(unescape_xml(name));
            }
            let rest = rest.trim_start();
            if rest.starts_with("xsi:nil=\"true\"") {
                row.push(None);
            } else {
                let value = rest.strip_prefix('>').unwrap_or(rest);
                let value = value.rsplit_once("</field>").map_or(value, |(value, _)| value);
                row.push(Some(unescape_xml(value)));
            }
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return QueryResult { message: Some("0 rows".to_string()), ..Default::default() };
    }
    for row in &mut rows {
        row.resize(columns.len(), None);
    }
    QueryResult { columns, rows, truncated, message: None }
}

fn unescape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';') else {
            break;
        };
        let entity = &rest[1..semi];
        let decoded = match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `psql`'s status line for a statement without rows: upper-case words, then counts.
fn is_command_tag(text: &str) -> bool {
    !text.is_empty()
        && !text.contains('\n')
        && text.split(' ').all(|word| {
            !word.is_empty()
                && (word.chars().all(|c| c.is_ascii_uppercase()) || word.chars().all(|c| c.is_ascii_digit()))
        })
        && text.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

/// RFC 4180 CSV (quoted fields may hold commas, quotes and newlines). Every field is `Some`.
fn parse_csv(text: &str) -> Vec<Vec<Option<String>>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    let mut at_record_start = true;
    while let Some(c) = chars.next() {
        at_record_start = false;
        if in_quotes {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => in_quotes = false,
                c => field.push(c),
            }
            continue;
        }
        match c {
            '"' => in_quotes = true,
            ',' => record.push(Some(std::mem::take(&mut field))),
            '\r' => {}
            '\n' => {
                record.push(Some(std::mem::take(&mut field)));
                records.push(std::mem::take(&mut record));
                at_record_start = true;
            }
            c => field.push(c),
        }
    }
    if !at_record_start {
        record.push(Some(field));
        records.push(record);
    }
    records
}

/// Tab-separated rows with backslash escapes, as `mysql --batch` and ClickHouse print them.
/// A field equal to `null` is SQL NULL.
fn parse_tsv(text: &str, null: &str) -> Vec<Vec<Option<String>>> {
    text.lines()
        .map(|line| {
            line.split('\t').map(|field| if field == null { None } else { Some(unescape_tsv(field)) }).collect()
        })
        .collect()
}

fn unescape_tsv(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// The client's error text, without curl's own trailer.
pub fn error_message(stdout: &str, stderr: &str) -> String {
    let stderr = stderr.lines().filter(|line| !line.starts_with("curl: (22)")).collect::<Vec<_>>().join("\n");
    let text = [stdout.trim(), stderr.trim()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
    if text.is_empty() { "The client failed without a message.".to_string() } else { text.join("\n") }
}

/// The SQL that lists a PostgreSQL server's databases the user can connect to, as IntelliJ's tree
/// does: no templates, and not the managed services' internal ones (Cloud SQL's `cloudsqladmin`,
/// RDS's `rdsadmin`), which grant CONNECT but refuse every login. One name per row.
pub const POSTGRES_DATABASES_SQL: &str = "SELECT datname FROM pg_database WHERE datallowconn AND NOT \
                                          datistemplate AND has_database_privilege(datname, 'CONNECT') AND \
                                          datname NOT IN ('cloudsqladmin', 'rdsadmin') ORDER BY 1";

/// The SQL that lists a connection's schemas (PostgreSQL) or databases, one name per row.
pub const fn schemas_sql(kind: DbKind) -> &'static str {
    match kind {
        DbKind::Postgres => {
            "SELECT schema_name FROM information_schema.schemata WHERE schema_name NOT IN ('pg_catalog', \
             'information_schema') AND schema_name NOT LIKE 'pg\\_toast%' AND schema_name NOT LIKE 'pg\\_temp%' \
             ORDER BY 1"
        }
        DbKind::MySql => {
            "SELECT schema_name FROM information_schema.schemata WHERE schema_name NOT IN ('mysql', \
             'information_schema', 'performance_schema', 'sys') ORDER BY 1"
        }
        DbKind::ClickHouse => {
            "SELECT name FROM system.databases WHERE name NOT IN ('system', 'INFORMATION_SCHEMA', \
             'information_schema') ORDER BY name"
        }
    }
}

/// The SQL that lists a schema's tables: name, and whether it is a view.
pub fn tables_sql(kind: DbKind, schema: &str) -> String {
    let schema = quote_literal(kind, schema);
    match kind {
        DbKind::Postgres | DbKind::MySql => format!(
            "SELECT table_name, CASE WHEN table_type = 'VIEW' THEN 'view' ELSE 'table' END FROM \
             information_schema.tables WHERE table_schema = {schema} ORDER BY 1"
        ),
        DbKind::ClickHouse => format!(
            "SELECT name, if(engine LIKE '%View', 'view', 'table') FROM system.tables WHERE database = {schema} \
             ORDER BY name"
        ),
    }
}

/// The SQL that gives a schema's table sizes in bytes: name, total and, when known, the part taken by
/// indexes. Apart from [`tables_sql`], as PostgreSQL waits for a table that is locked (e.g. by `ALTER TABLE`).
pub fn table_sizes_sql(kind: DbKind, schema: &str) -> String {
    let schema = quote_literal(kind, schema);
    match kind {
        DbKind::Postgres => format!(
            "SELECT c.relname, pg_total_relation_size(c.oid), pg_indexes_size(c.oid) FROM pg_class c JOIN \
             pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = {schema} AND c.relkind = 'r' ORDER BY 1"
        ),
        DbKind::MySql => format!(
            "SELECT table_name, data_length + index_length, index_length FROM information_schema.tables WHERE \
             table_schema = {schema} AND table_type = 'BASE TABLE' ORDER BY 1"
        ),
        DbKind::ClickHouse => format!(
            "SELECT name, total_bytes FROM system.tables WHERE database = {schema} AND total_bytes IS NOT NULL \
             ORDER BY name"
        ),
    }
}

/// The SQL that lists a table's columns: name, type and default (NULL without one), in table order.
pub fn columns_sql(kind: DbKind, schema: &str, table: &str) -> String {
    let (schema, table) = (quote_literal(kind, schema), quote_literal(kind, table));
    match kind {
        DbKind::Postgres => format!(
            "SELECT column_name, data_type, column_default FROM information_schema.columns WHERE table_schema = \
             {schema} AND table_name = {table} ORDER BY ordinal_position"
        ),
        // MySQL gives a literal default without its quotes, which would hide an empty string.
        DbKind::MySql => format!(
            "SELECT column_name, data_type, IF(column_default IS NULL OR numeric_precision IS NOT NULL OR extra LIKE \
             '%DEFAULT_GENERATED%' OR column_default LIKE 'CURRENT_TIMESTAMP%', column_default, \
             QUOTE(column_default)) FROM information_schema.columns WHERE table_schema = {schema} AND table_name = \
             {table} ORDER BY ordinal_position"
        ),
        DbKind::ClickHouse => format!(
            "SELECT name, type, nullIf(default_expression, '') FROM system.columns WHERE database = {schema} AND \
             table = {table} ORDER BY position"
        ),
    }
}

/// The first rows of a table.
pub fn preview_sql(kind: DbKind, schema: &str, table: &str) -> String {
    format!("SELECT * FROM {}.{} LIMIT {PREVIEW_ROWS}", quote_ident(kind, schema), quote_ident(kind, table))
}

pub fn quote_ident(kind: DbKind, name: &str) -> String {
    match kind {
        DbKind::Postgres => format!("\"{}\"", name.replace('"', "\"\"")),
        DbKind::MySql | DbKind::ClickHouse => format!("`{}`", name.replace('`', "``")),
    }
}

fn quote_literal(kind: DbKind, value: &str) -> String {
    match kind {
        DbKind::Postgres => format!("'{}'", value.replace('\'', "''")),
        DbKind::MySql | DbKind::ClickHouse => format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'")),
    }
}

/// The statement to run from a console: the selection when there is one, else the
/// `;`-separated statement around `cursor` (a byte offset). Semicolons inside quotes and
/// comments don't split.
pub fn statement_at(text: &str, cursor: usize) -> Option<&str> {
    let mut start = 0;
    let mut statements = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            } else if b == b'\\' && q != b'"' {
                i += 1;
            }
        } else if b == b'\'' || b == b'"' || b == b'`' {
            quote = Some(b);
        } else if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        } else if b == b';' {
            statements.push(start..i + 1);
            start = i + 1;
        }
        i += 1;
    }
    statements.push(start..text.len());
    let non_empty: Vec<_> = statements.into_iter().filter(|range| !is_blank_sql(&text[range.clone()])).collect();
    // The statement the cursor is in, or the last one ending before it.
    let chosen = non_empty
        .iter()
        .find(|range| cursor <= range.end && cursor >= range.start)
        .or_else(|| non_empty.iter().rev().find(|range| range.end <= cursor))
        .or_else(|| non_empty.first())?;
    let statement = text[chosen.clone()].trim().trim_end_matches(';').trim();
    (!statement.is_empty()).then_some(statement)
}

/// Whether `sql` asks for a plan: its first word, after comments, is EXPLAIN.
pub fn is_explain(sql: &str) -> bool {
    let mut rest = sql.trim_start();
    loop {
        rest = if rest.starts_with("--") {
            rest.split_once('\n').map_or("", |(_, rest)| rest)
        } else if rest.starts_with("/*") {
            rest.split_once("*/").map_or("", |(_, rest)| rest)
        } else {
            break;
        }
        .trim_start();
    }
    rest.split(|c: char| !c.is_ascii_alphanumeric()).next().is_some_and(|word| word.eq_ignore_ascii_case("explain"))
}

/// Whether `text` has nothing but whitespace, `;` and comments.
fn is_blank_sql(text: &str) -> bool {
    text.lines()
        .map(|line| line.split("--").next().unwrap_or_default())
        .all(|line| line.trim().trim_matches(';').trim().is_empty())
}

/// Runs `sql` with the client for `kind` and returns its result, or the client's error.
pub async fn run(kind: DbKind, params: ConnectionParams, sql: String) -> Result<QueryResult> {
    let program = find_program(kind)?;
    let scratch = std::env::temp_dir();
    let invocation = invocation(kind, &params, &sql, &scratch);
    if let Some((path, contents)) = &invocation.credentials_file {
        write_private_file(path, contents)?;
    }
    let output = async {
        let mut command = async_macos::command::new_command(&program);
        command.args(&invocation.args).envs(invocation.env.iter().cloned());
        command.stdin(std::process::Stdio::piped());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());
        let mut child = command.spawn().with_context(|| format!("starting {}", program.display()))?;
        if let Some(mut stdin) = child.stdin.take() {
            use futures::AsyncWriteExt as _;
            stdin.write_all(invocation.stdin.as_bytes()).await?;
            stdin.close().await?;
        }
        child.output().await.context("waiting for the database client")
    }
    .await;
    if let Some((path, _)) = &invocation.credentials_file {
        std::fs::remove_file(path).ok();
    }
    let output = output?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        bail!("{}", error_message(&stdout, &String::from_utf8_lossy(&output.stderr)));
    }
    // A plan has a row per line and is only useful whole.
    let max_rows = if is_explain(&sql) { usize::MAX } else { MAX_ROWS };
    Ok(parse_output(kind, &stdout, max_rows))
}

fn write_private_file(path: &Path, contents: &str) -> Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> ConnectionParams {
        ConnectionParams {
            host: "db.local".into(),
            port: 5432,
            user: "sam".into(),
            password: Some("p\"w\\d".into()),
            database: "app".into(),
        }
    }

    #[test]
    fn test_postgres_invocation_keeps_the_password_in_the_environment() {
        let inv = invocation(DbKind::Postgres, &params(), "select 1", Path::new("/tmp"));
        assert!(inv.args.contains(&"--csv".to_string()));
        assert!(inv.args.windows(2).any(|w| w == ["-d", "app"]));
        assert!(!inv.args.iter().any(|arg| arg.contains("p\"w")));
        assert!(inv.env.contains(&("PGPASSWORD".to_string(), "p\"w\\d".to_string())));
        assert_eq!(inv.stdin, "select 1");
    }

    #[test]
    fn test_mysql_invocation_puts_the_password_in_a_credentials_file() {
        let inv =
            invocation(DbKind::MySql, &ConnectionParams { port: 3306, ..params() }, "select 1", Path::new("/tmp"));
        assert!(inv.args[0].starts_with("--defaults-extra-file=/tmp/intellied-mysql-"));
        assert!(!inv.args.iter().any(|arg| arg.contains("p\"w")));
        let (_, contents) = inv.credentials_file.unwrap();
        assert_eq!(contents, "[client]\npassword=\"p\\\"w\\\\d\"\n");
    }

    #[test]
    fn test_clickhouse_invocation_sends_everything_through_the_curl_config() {
        let inv = invocation(
            DbKind::ClickHouse,
            &ConnectionParams { port: 8123, database: "my db".into(), ..params() },
            "select 'a\"b'\n",
            Path::new("/tmp"),
        );
        assert!(inv.args.ends_with(&["-K".to_string(), "-".to_string()]));
        assert!(
            inv.stdin.contains("url = \"http://db.local:8123/?default_format=TabSeparatedWithNames&database=my%20db\"")
        );
        assert!(inv.stdin.contains("user = \"sam:p\\\"w\\\\d\""));
        assert!(inv.stdin.contains("data-binary = \"select 'a\\\"b'\\n\""));
        let https = invocation(
            DbKind::ClickHouse,
            &ConnectionParams { host: "https://ch.example/".into(), database: String::new(), ..params() },
            "x",
            Path::new("/tmp"),
        );
        assert!(https.stdin.contains("url = \"https://ch.example/?default_format=TabSeparatedWithNames\""));
    }

    #[test]
    fn test_clickhouse_base_url_uses_https_on_tls_ports() {
        let url = |host: &str, port| clickhouse_base_url(&ConnectionParams { host: host.into(), port, ..params() });
        assert_eq!(url("ch.dev", 8123), "http://ch.dev:8123");
        assert_eq!(url("ch.dev", 443), "https://ch.dev:443");
        assert_eq!(url("ch.dev", 8443), "https://ch.dev:8443");
        assert_eq!(url("http://ch.dev:443/", 443), "http://ch.dev:443");
    }

    #[test]
    fn test_postgres_databases_sql_hides_templates_and_managed_service_databases() {
        assert!(POSTGRES_DATABASES_SQL.contains("NOT datistemplate"));
        assert!(POSTGRES_DATABASES_SQL.contains("has_database_privilege(datname, 'CONNECT')"));
        assert!(POSTGRES_DATABASES_SQL.contains("NOT IN ('cloudsqladmin', 'rdsadmin')"));
    }

    #[test]
    fn test_program_candidates_include_keg_only_homebrew_clients() {
        let pg = program_candidates(DbKind::Postgres, Some("/a:/b"));
        assert_eq!(pg[0], PathBuf::from("/a/psql"));
        assert!(pg.contains(&PathBuf::from("/opt/homebrew/opt/libpq/bin/psql")));
        let mysql = program_candidates(DbKind::MySql, None);
        assert!(mysql.contains(&PathBuf::from("/opt/homebrew/opt/mysql-client/bin/mysql")));
        assert_eq!(program_candidates(DbKind::ClickHouse, None).last().unwrap(), &PathBuf::from("/usr/bin/curl"));
    }

    #[test]
    fn test_parse_postgres_csv() {
        let out = "id,name,note\n1,\"a, \"\"b\"\"\",\u{1}\n2,\"multi\nline\",\n";
        let result = parse_output(DbKind::Postgres, out, MAX_ROWS);
        assert_eq!(result.columns, ["id", "name", "note"]);
        assert_eq!(
            result.rows,
            [
                vec![Some("1".into()), Some("a, \"b\"".into()), None],
                vec![Some("2".into()), Some("multi\nline".into()), Some(String::new())],
            ]
        );
        assert_eq!(parse_output(DbKind::Postgres, "UPDATE 3\n", MAX_ROWS).message.as_deref(), Some("UPDATE 3"));
        assert_eq!(parse_output(DbKind::Postgres, "CREATE TABLE\n", MAX_ROWS).message.as_deref(), Some("CREATE TABLE"));
        // An empty single-column result keeps its header.
        assert_eq!(parse_output(DbKind::Postgres, "count\n", MAX_ROWS).columns, ["count"]);
    }

    #[test]
    fn test_parse_tsv_outputs() {
        let clickhouse = parse_output(DbKind::ClickHouse, "a\tb\n\\N\tline\\nbreak\\\\\n", MAX_ROWS);
        assert_eq!(clickhouse.rows, [vec![None, Some("line\nbreak\\".into())]]);
        assert_eq!(parse_output(DbKind::ClickHouse, "", MAX_ROWS).message.as_deref(), Some("OK"));
    }

    #[test]
    fn test_parse_mysql_xml() {
        let xml = "<?xml version=\"1.0\"?>\n\n<resultset statement=\"select\" xmlns:xsi=\"x\">\n  <row>\n\t<field \
                   name=\"id\">1</field>\n\t<field name=\"note\">NULL</field>\n\t<field name=\"q\" xsi:nil=\"true\" \
                   />\n  </row>\n  <row>\n\t<field name=\"id\">2</field>\n\t<field name=\"note\">a &lt;b&gt; &amp; \
                   &#20013;\nline</field>\n\t<field name=\"q\">3</field>\n  </row>\n</resultset>\n";
        let result = parse_output(DbKind::MySql, xml, MAX_ROWS);
        assert_eq!(result.columns, ["id", "note", "q"]);
        assert_eq!(result.rows[0], [Some("1".into()), Some("NULL".into()), None]);
        assert_eq!(result.rows[1], [Some("2".into()), Some("a <b> & 中\nline".into()), Some("3".into())]);
        let empty = "<?xml version=\"1.0\"?>\n<resultset statement=\"x\" xmlns:xsi=\"x\"></resultset>\n";
        assert_eq!(parse_output(DbKind::MySql, empty, MAX_ROWS).message.as_deref(), Some("0 rows"));
        assert_eq!(parse_output(DbKind::MySql, "", MAX_ROWS).message.as_deref(), Some("OK"));
        assert_eq!(unescape_xml("&bogus; &#x41;&"), "&bogus; A&");
    }

    #[test]
    fn test_parse_output_truncates_past_max_rows() {
        let mut out = String::from("n\n");
        for i in 0..MAX_ROWS + 5 {
            writeln!(out, "{i}").ok();
        }
        let result = parse_output(DbKind::ClickHouse, &out, MAX_ROWS);
        assert_eq!(result.rows.len(), MAX_ROWS);
        assert!(result.truncated);
    }

    #[test]
    fn test_error_message_drops_curls_trailer() {
        assert_eq!(
            error_message(
                "Code: 60. DB::Exception: Table x doesn't exist.\n",
                "curl: (22) The requested URL returned error: 404\n"
            ),
            "Code: 60. DB::Exception: Table x doesn't exist."
        );
        assert_eq!(error_message("", "psql: error: connection refused\n"), "psql: error: connection refused");
        assert_eq!(error_message("", ""), "The client failed without a message.");
    }

    #[test]
    fn test_introspection_sql_quotes_names() {
        assert!(tables_sql(DbKind::Postgres, "o'brien").contains("table_schema = 'o''brien'"));
        assert!(tables_sql(DbKind::MySql, "a\\b").contains("table_schema = 'a\\\\b'"));
        assert!(columns_sql(DbKind::ClickHouse, "db", "t").contains("database = 'db' AND table = 't'"));
        assert!(table_sizes_sql(DbKind::Postgres, "o'brien").contains("nspname = 'o''brien'"));
        assert!(table_sizes_sql(DbKind::MySql, "app").contains("table_schema = 'app'"));
        assert!(table_sizes_sql(DbKind::ClickHouse, "db").contains("database = 'db'"));
        assert!(columns_sql(DbKind::Postgres, "public", "t").contains("column_default"));
        assert_eq!(
            preview_sql(DbKind::Postgres, "public", "we\"ird"),
            "SELECT * FROM \"public\".\"we\"\"ird\" LIMIT 500"
        );
        assert_eq!(preview_sql(DbKind::MySql, "app", "t`x"), "SELECT * FROM `app`.`t``x` LIMIT 500");
    }

    #[test]
    fn test_statement_at_cursor() {
        let text = "select 1;\n-- a; comment\nselect ';' as s;\n\nselect 3";
        assert_eq!(statement_at(text, 0), Some("select 1"));
        assert_eq!(statement_at(text, 30), Some("-- a; comment\nselect ';' as s"));
        assert_eq!(statement_at(text, text.len()), Some("select 3"));
        // Past the end of a statement, on blank lines: the one before.
        assert_eq!(statement_at("select 1;\n\n", 11), Some("select 1"));
        assert_eq!(statement_at("  \n ", 1), None);
        assert_eq!(statement_at("/* ; */ select 2", 0), Some("/* ; */ select 2"));
    }

    #[test]
    fn test_is_explain() {
        assert!(is_explain("EXPLAIN SELECT 1"));
        assert!(is_explain("-- why slow?\n/* a */ explain(analyze) select 1"));
        assert!(!is_explain("SELECT 'explain'"));
        assert!(!is_explain("explained"));
        assert!(!is_explain("-- explain"));
        assert!(!is_explain(""));
    }

    #[test]
    fn test_parse_output_keeps_a_whole_plan() {
        let out = format!("QUERY PLAN\n{}", "Seq Scan\n".repeat(MAX_ROWS + 5));
        let plan = parse_output(DbKind::Postgres, &out, usize::MAX);
        assert_eq!((plan.rows.len(), plan.truncated), (MAX_ROWS + 5, false));
    }
}
