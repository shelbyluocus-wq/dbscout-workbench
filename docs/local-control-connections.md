# Local control: connection discovery

## Creating an empty table

The database home context menu offers **Create table** on blank space and existing
rows, for writable MySQL connections only. It opens the existing design editor
with a name field and an initial integer `ID` primary key (not auto-increment).
Users can change the columns, ordered composite primary key, defaults and comments,
review the SQL, then confirm creation. Drafts survive tab changes and workspace
restore, but preview authority does not. Closing an edited draft asks before
discarding it. The completed draft becomes a normal design tab.

External MCP uses the same backend:

1. `preview_create_table`: explicit `connectionId`, `database`, `table`, and `draft`.
   New columns require `originalName: ""`. Returns SQL, warnings and `previewSignature`
   without writing data. Names are ASCII identifiers, at most 64 characters.
2. Show the target, fields and warnings to the user and obtain authorization.
3. `create_table`: send the same connection, database and table with the
   `previewId` of that preview and `confirmed: true`. The sidecar keeps the draft
   and its signature for 15 minutes and sends the desktop exactly what was
   previewed; `apply_table_design_change` works the same way. This requires the
   existing **修改表结构** MCP permission.
4. A `table-created` desktop event refreshes the currently selected database home;
   it does not navigate away from another database. Use `open_table` if navigation
   is wanted, or `select_database` when the target database is not selected.

Only an empty InnoDB table is created; database charset defaults are inherited.
Secondary indexes, foreign keys, generated fields and auto-increment are not part
of this draft format. An existing table or view is rejected both before execution
and by native `CREATE TABLE` itself (no `IF NOT EXISTS`, replacement or drop).
The preview digest binds the scope and definition; it is not a user-approval token.
The calling AI must obtain authorization rather than infer it from the digest.

Real DDL requires a pending audit entry before execution. DDL and the local audit
store cannot be committed atomically. An execution/network failure retains the
pending entry and asks the user to verify the table, rather than claiming rollback.
If creation succeeds but audit completion or schema readback fails, the result
truthfully reports `applied: true` with warnings. There is no automatic backup,
transaction undo, compensating drop, or silent retry. Demo/browser fixtures are
simulated and do not prove successful creation against a live MySQL server.

Regression commands:

```sh
node --test src/workbench/createTable.test.js src/workbench/useTableDesign.test.js
node --test sidecar/mcp-server.test.mjs
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib table_create
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib control_
node scripts/test-create-table-browser.mjs
```

The browser test requires a running frontend at port 1431, or
`DBSCOUT_CREATE_TABLE_TEST_URL`, and writes screenshots under `/tmp/blackcat-create-table`
unless `DBSCOUT_CREATE_TABLE_SCREENSHOTS` is set. Rebuilding/installing the desktop
and reconnecting the external MCP host are separate delivery steps.
`DBSCOUT_BROWSER_ENGINE=webkit` and `DBSCOUT_CREATE_TABLE_THEME=dark` exercise the
WebKit/dark variant. The test separately reports WebKit's existing ResizeObserver
delivery warnings (also reproducible on the unchanged home while resizing);
other page errors still fail the test.

## External MCP navigation

A client receives short usage instructions when it connects. `get_mcp_capabilities`
returns them again with the tool names, desktop version, supported UI actions,
current context and permission groups; `tools: [...]` adds the full parameter
schemas of the named tools.
`list_connections` exposes the credential-free connection discovery described below.
The sidecar catalog and the desktop `uiActions` are separate: a newly rebuilt sidecar
does not update an installed desktop, and an MCP host may cache tool descriptions
until reconnection. External host search ranking is not controlled by Blackcat.

`get_workbench_context` now asks the frontend for a fresh snapshot without revealing
the window. It includes open tabs, filter/sort, precise loaded-window offset,
loading/search-completion/total-exactness flags, selected cell/range endpoints and
the rendered cells intersecting the viewport. Hidden/unmounted grids return a null
viewport, not an invented visible range. Snapshot completion is not proof that a
screen animation has finished. Normal context synchronization avoids DOM reads;
viewport geometry is collected only for explicit requests and action completions.

`focus_cell` locates a column, a row or a cell, depending on whether `column`, a
row, or both are given (the desktop actions behind it, also used by
`run_ui_actions`, stay `focus_column`, `focus_row` and `focus_cell`).
It first checks loaded rows. With a complete `rowIdentity`,
an unloaded record opens in a separate exact-primary-key filtered tab, using every
composite-key member. The original tab, its filter and sorting remain untouched.
This is a bounded-result database lookup, not client-side traversal of every page
or a promise to show the record's original neighbours. The reused relation filter
is supported by MySQL/demo; other engines reject unloaded-key lookup. Database
query cost still depends on the existing filter planner and indexes.
`rowKey` remains loaded-row-only. Missing/partial
keys, unsafe numeric values, NULL/empty/edge-whitespace keys and tables without
primary keys report actionable errors rather than silently selecting a different row.
Use strings for large integer keys. `select_range` still requires loaded endpoints;
it does not materialize arbitrarily large selections. Invalid columns are errors.

`scroll_table` accepts `direction: up|down|left|right|top|bottom` and `screens: 1..5`.
It scrolls the actual focused grid, reuses loaded rows, directly fetches an unloaded
window when possible, and retains filters/sorting. Search views retain their own
paging rules; unsupported boundaries or busy loads report errors. Active editing
blocks navigation instead of implicitly saving a cell. Scrolls also protect insert
drafts. These actions, database selection, SQL opening and range selection require
the navigate permission; fresh context does not. Refresh remains ungated.

`run_ui_actions` runs 1–20 steps sequentially and stops on failure without rollback.
Default `mode: fast` adds no pauses. `mode: demo` labels each step in the existing
status bar and pauses between successful steps (`pauseMs: 100..3000`, default 600).
Default `detail: compact` returns per-step outcome/timing and one final context;
`detail: full` preserves complete per-step responses. Failure returns a zero-based
`stoppedIndex`. Timings measure completion responses, not screen paint. Window
reveal remains passive. Reconnect the MCP client after updating both components.

Validation: `node --test sidecar/mcp-server.test.mjs sidecar/uiActionBatch.test.mjs
src/workbench/controlNavigation.test.js` checks discovery, schemas, batches and
navigation helpers. `node scripts/test-mcp-navigation.mjs` exercises Chromium and
WebKit with the mock backend (cold/warm navigation, scrolling, live context,
invalid fields, selections and isolated exact-key lookup); it does not mutate a
real database or validate an installed app.

## Reading rows

`read_table_page` takes `columns`, `filters`, `sort`, `offset` and `limit`
(default 200, at most 1000). Conditions are combined with AND and use the grid's
column filters, so they behave like the filters a person sets; primary keys are
always returned. Unknown columns and incomplete conditions are errors, never
skipped. A requested sort is completed with the primary key, so paging over equal
values neither repeats nor misses a row. Filters work on MySQL and the demo data;
ClickHouse refuses them and points to `run_read_query`. Filters compare values as
text, so an exact lookup in a large table is faster as SQL on an indexed column.

`run_read_query` decodes every MySQL type by the column's own type
(`mysql_value.rs`, shared with the SQL console). JSON `null` always means SQL NULL.
Decimals, and integers beyond 2^53 - 1, are strings; zero dates stay
`0000-00-00`; repeated names become `id`, `id#2`; binary values are
`{kind, length, base64}`, without the content past 256 bytes in the compact
layout. `truncated: true` means rows past the limit were left out. A MySQL query
is stopped after 60 seconds, before the MCP gives up waiting at 90.

On the control endpoint these are additive. `layout: "compact"` on `list_tables`,
`sample_rows`, `read_table_page`, `run_read_query` and `search_values` returns
`columns` once and each row as an array (`search_values` only drops its redundant
`reference`); without it the original one-object-per-row shape is unchanged. The
hello capability `table_query` announces `columns`, `filters` and `sort`; the MCP
refuses to send them to a desktop without it, which would ignore them.

Checks: `node --test sidecar/mcp-server.test.mjs`, `cargo test --manifest-path
src-tauri/Cargo.toml --lib -- table_read mysql_value`, and the same with
`--ignored` and `DBSCOUT_TEST_MYSQL_URL` set to an isolated MySQL server.

## Checked writes

`preview_write_query` runs one INSERT, UPDATE, DELETE or REPLACE in a transaction
and always rolls it back. It returns `affectedRows` and up to 20 rows before and
after, and needs the **修改数据** permission because the statement really runs: it
holds row locks for that moment and can use up auto-increment numbers. Tables
that cannot be rolled back (views, MyISAM) answer `previewed: false` and nothing
runs. Only the statement's own targets are checked, not tables that a trigger
writes to.

`run_write_query` takes `expectedRows`. A different number of affected rows rolls
the statement back before anything is audited or committed, and the error names
both numbers. The MCP requires the field; `null` skips the check, for tables that
cannot be previewed. On the control endpoint it is optional, so other clients
keep working, and `rowsChecked` in the answer says whether it was used. For
UPDATE the count includes matched rows that already held the new value, and
REPLACE counts a replaced row twice: use the preview's number.
The hello capability `write_check` announces both; the MCP refuses checked writes
on a desktop without it, which would ignore the expected number.

## Undoing an AI write

An answer of `run_write_query` whose rows were recorded one by one carries an
`undoId`. `list_ai_writes` finds it again later: the last 20 AI writes of a
database, or with `undoId` the rows of one. `undo_ai_write` takes back the whole
statement, all its tables included, in one transaction (`agent/write_undo.rs`).

- Every row must still hold what the write left. A row changed since, or a key
  taken again, refuses the whole undo and names a row; nothing is overwritten.
- After restoring, the rows are read back and compared before the commit.
- The undo is recorded as a rollback of its own, so a person can revert it from
  the table's history. An undone write cannot be undone twice.
- Refused: tables with triggers or with foreign keys that cascade into other
  tables, tables whose columns changed since, writes without row detail, and more
  than 5,000 rows (the table's history in Blackcat has no such limit).
- An automatic `ON UPDATE` column returns to its old value when the write had
  changed it.
- Only `run_write_query` is covered, not imports, designs, copies or drops.

The hello capability `write_undo` announces both operations; undoing needs the
**修改数据** permission and `confirmed: true`.

Checks: `cargo test --manifest-path src-tauri/Cargo.toml --lib -- write_undo`, also
with `--ignored` and `DBSCOUT_TEST_MYSQL_URL` as above.

## One-click table transfer

`list_table_transfer_templates` returns the configured transfer templates (built-in
`juesheng-1` / `决胜1`, `juesheng-2` / `决胜2`, and user custom templates synced
from the workbench to `table-transfer-templates.json` plus built-in path discovery
on Windows and macOS), their readiness, any path issue, and whether a transfer job
is running. `run_table_transfer` runs one configured template by id, name, or
built-in alias (`决胜1`/`nzg`, `决胜2`/`jswz`), sharing the single-flight lock and
engine with the desktop dialog. Arbitrary external script or project paths are not
accepted. Optional `skipSvnUpdate` and `conflictStrategy` override the run;
`confirmed: true` and the **一键转表** (`tableTransfer`) permission are required.
Because table transfer does not use Blackcat's database pools, it does not wait for
all saved database connections to finish restoring on startup.
The hello capability `table_transfer` announces both operations.

Checks: `node --test sidecar/mcp-server.test.mjs sidecar/toolVisibility.test.mjs`,
`cargo test --manifest-path src-tauri/Cargo.toml --lib -- table_transfer control_server`.

## Tools follow the permissions

The MCP leaves out the tools of a switched-off permission group, so an AI does not
read about what it may not use (`sidecar/toolVisibility.mjs`). It reads the groups
from `control-config.json` beside the discovery file. Connected stdio clients are
notified within about a second of a change; over HTTP the next request sees it.
A client that ignores the notice has to reconnect. `get_mcp_capabilities` lists the
hidden tools with the permission that brings them back. This is not the permission
check: the desktop still checks every request, and settings that cannot be read hide
nothing. Clearing the master switch does not change the list.

## Requests side by side

Answers on a control connection carry the request's `id` and arrive when ready,
not in the order asked (`control_lanes.rs`). Reads run side by side, at most
three across all AI clients, so the person's browsing keeps database connections
free. Writes run one after another, together with `refresh_table`; interface
actions and context reads form a second ordered queue. A client that needs a
read to see its own write waits for the write's answer first.

Checks: `cargo test --manifest-path src-tauri/Cargo.toml --lib -- control_lanes
write_check lane_of`, and `write_check` with `--ignored` as above.

## Connection discovery

The authenticated JSON-lines control endpoint advertises `get_connections` in the hello response's `capabilities` array. This is an additive protocol-v1 capability; clients must check it before sending the new operation.

Request:

```json
{"op":"get_connections","id":"connections-1"}
```

Response example (illustrative values):

```json
{"id":"connections-1","ok":true,"data":[{"id":"mysql-7","label":"Config","kind":"mysql","host":"db.example","port":3306}]}
```

The operation waits for frontend connection restoration, uses the same per-launch-token authentication and external-MCP enable gate as other control requests, and does not reveal the window or change the selected connection. It returns runtime connections sorted by ID. Only `id`, `label`, `kind`, `host`, and `port` are exported; usernames, passwords and connection URLs are excluded.

Consumers such as Activity Studio match their configured server by host/port, verify the target database with the existing read-only `db_tool/list_databases` operation, and pass the resulting `connectionId` explicitly to `ui_action/open_table` or `ui_action/focus_row`. IDs such as `mysql-1` must not be hard-coded. Missing or ambiguous matches should produce an actionable error rather than use the currently selected server silently.

Legacy hosts without this capability remain usable when `get_context` identifies a current connection whose `list_databases` response contains the requested database. Otherwise the client should request switching the selected connection or updating Blackcat.

Validation: `cargo test --manifest-path src-tauri/Cargo.toml --lib control_server::tests` covers request parsing, restoration readiness, metadata allowlisting and existing authorization/dispatch contracts. Activity Studio's socket tests cover cross-server selection and legacy fallback. Rebuild/update the desktop executable for this capability to be available in an already installed Blackcat.
# Local Streamable HTTP MCP

Blackcat also serves `http://127.0.0.1:17839/mcp` while the desktop app is running.
In More → Blackcat MCP → connection instructions, copy the HTTP URL and Bearer
Token into Cindy (HTTP transport) or another Streamable HTTP client. This is not
the legacy SSE transport. Restart/newly create the client session after saving.
The token is masked in the dialog and copied separately; never place it in a URL.

The listener requires Node.js 20+ installed on the computer; it does not download
or bundle a runtime. Missing Node, an occupied port, or a failed process is shown
in the connection instructions without blocking database browsing or stdio MCP.
The app starts it asynchronously and closes it when the app exits. A closed or
hidden window is not necessarily an app exit. The MCP master switch and all
permission groups continue to gate tool calls through the existing control server.

The stable port and random 256-bit bearer token are stored in `mcp-http.json` in
the app data directory (owner-only file mode on Unix). To change the port or
rotate a compromised token, quit Blackcat, edit that file (token: 64 lowercase
hex characters), restart, then update clients. Invalid configuration is reported,
not silently replaced. Never expose this endpoint through a public proxy.
Only IPv4 loopback is bound; Host must match the endpoint and browser Origin
headers are rejected even with a token. Requests are limited to 4 MiB.

Checks: `node --test sidecar/mcpHttp.test.mjs sidecar/mcp-server.test.mjs`.
