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
3. `create_table`: send exactly the same scope and draft plus `previewSignature`
   and `confirmed: true`. This requires the existing **修改表结构** MCP permission.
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

Start with `get_mcp_capabilities` for the sidecar tool catalog, parameter schemas,
desktop version, supported UI actions, current context and permission groups.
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

`focus_row` / `focus_cell` first check loaded rows. With a complete `rowIdentity`,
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
`{kind, length, base64}`, without the content past 256 bytes in the compact layout. `truncated: true` means rows past the limit were left out.

On the control endpoint these are additive. `layout: "compact"` on `list_tables`,
`sample_rows`, `read_table_page`, `run_read_query` and `search_values` returns
`columns` once and each row as an array (`search_values` only drops its redundant
`reference`); without it the original one-object-per-row shape is unchanged. The
hello capability `table_query` announces `columns`, `filters` and `sort`; the MCP
refuses to send them to a desktop without it, which would ignore them.

Checks: `node --test sidecar/mcp-server.test.mjs`, `cargo test --manifest-path
src-tauri/Cargo.toml --lib -- table_read mysql_value`, and the same X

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
