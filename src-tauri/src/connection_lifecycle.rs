//! Opening, closing and registering runtime connections.
//!
//! A closed connection leaves `RuntimeState::connections` for
//! `closed_connections`: every command that resolves a connection treats it as
//! absent, so nothing reconnects behind the user's back, while its id and
//! address stay reserved. Ids are allocated from the number of known
//! connections, so keeping closed ones counted keeps the ids of the others
//! (and the aliases, order and groups keyed by them) stable. At startup a
//! saved connection also takes back the id it had before, so adding, removing
//! or re-saving another connection never moves it.

use reqwest::Url;
use serde::Deserialize;
use sqlx::MySqlPool;
use tauri::{AppHandle, Emitter, State};

use crate::clickhouse;
use crate::commands::{
    runtime_connection_matches_url, TableSessionsInvalidatedPayload,
    TABLE_SESSIONS_INVALIDATED_EVENT,
};
use crate::db::connect_database;
use crate::mongodb;
use crate::mysql_text;
use crate::runtime_resources::ServerPoolKey;
use crate::types::{AppState, DatabaseKind, OpsConnectionOptions, RuntimeConnection, RuntimeState};

const MYSQL_SYSTEM_DATABASES: [&str; 4] =
    ["information_schema", "mysql", "performance_schema", "sys"];

fn decode_percent_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = &raw[index + 1..index + 3];
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

pub(crate) fn describe_mysql_url(raw: &str) -> (String, u16, String) {
    let Ok(url) = Url::parse(raw) else {
        return ("configured".to_string(), 3306, "mysql".to_string());
    };
    let host = url
        .host_str()
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "configured".to_string());
    let port = url.port().unwrap_or(3306);
    let username = if url.username().is_empty() {
        "mysql".to_string()
    } else {
        decode_percent_component(url.username())
    };
    (host, port, username)
}

fn describe_connection_url(kind: DatabaseKind, url: &str) -> Result<(String, u16, String), String> {
    match kind {
        DatabaseKind::MySql => Ok(describe_mysql_url(url)),
        DatabaseKind::ClickHouse => clickhouse::describe_url(url),
        DatabaseKind::MongoDb => mongodb::describe_url(url),
        DatabaseKind::Redis => crate::redis_ops::describe_url(url),
        DatabaseKind::Ssh => crate::ssh_ops::describe_url(url),
    }
}

fn kind_naming(kind: DatabaseKind) -> (&'static str, &'static str) {
    match kind {
        DatabaseKind::MySql => ("mysql", "MySQL"),
        DatabaseKind::ClickHouse => ("clickhouse", "ClickHouse"),
        DatabaseKind::MongoDb => ("mongodb", "MongoDB"),
        DatabaseKind::Redis => ("redis", "Redis"),
        DatabaseKind::Ssh => ("ssh", "SSH"),
    }
}

fn connection_url(connection: &RuntimeConnection) -> Option<&str> {
    match connection.kind {
        DatabaseKind::MySql => connection.mysql_url.as_deref(),
        DatabaseKind::ClickHouse => connection.clickhouse_url.as_deref(),
        DatabaseKind::MongoDb => connection.mongodb_url.as_deref(),
        DatabaseKind::Redis => connection.redis_url.as_deref(),
        DatabaseKind::Ssh => connection.ssh_url.as_deref(),
    }
}

fn id_taken(rt: &RuntimeState, id: &str) -> bool {
    rt.connections.contains_key(id) || rt.closed_connections.contains_key(id)
}

/// The number for a new connection id: one past every known connection, and
/// never one that is still in use (a connection removed from the middle
/// would otherwise hand its successor's id to the next new connection).
pub(crate) fn next_connection_number(rt: &RuntimeState, kind: DatabaseKind) -> usize {
    let (prefix, _) = kind_naming(kind);
    let mut number = rt.connections.len() + rt.closed_connections.len() + 1;
    while id_taken(rt, &format!("{prefix}-{number}")) {
        number += 1;
    }
    number
}

pub(crate) fn new_runtime_connection_with_options(
    kind: DatabaseKind,
    number: usize,
    url: String,
    host: String,
    port: u16,
    username: String,
    ops_options: Option<OpsConnectionOptions>,
) -> RuntimeConnection {
    let (prefix, label) = kind_naming(kind);
    RuntimeConnection {
        id: format!("{prefix}-{number}"),
        kind,
        label: format!("{label} {number}"),
        host,
        port,
        username,
        mysql_url: (kind == DatabaseKind::MySql).then(|| url.clone()),
        clickhouse_url: (kind == DatabaseKind::ClickHouse).then(|| url.clone()),
        mongodb_url: (kind == DatabaseKind::MongoDb).then(|| url.clone()),
        redis_url: (kind == DatabaseKind::Redis).then(|| url.clone()),
        ssh_url: (kind == DatabaseKind::Ssh).then_some(url),
        ops_options,
        database: None,
    }
}

pub(crate) fn new_runtime_connection(
    kind: DatabaseKind,
    number: usize,
    url: String,
    host: String,
    port: u16,
    username: String,
) -> RuntimeConnection {
    new_runtime_connection_with_options(kind, number, url, host, port, username, None)
}

fn find_open_id(rt: &RuntimeState, kind: DatabaseKind, url: &str) -> Option<String> {
    rt.connections.iter().find_map(|(id, connection)| {
        runtime_connection_matches_url(connection, kind, url).then(|| id.clone())
    })
}

fn find_closed_id(rt: &RuntimeState, kind: DatabaseKind, url: &str) -> Option<String> {
    rt.closed_connections.iter().find_map(|(id, connection)| {
        runtime_connection_matches_url(connection, kind, url).then(|| id.clone())
    })
}

/// The id of a known connection to this address. A closed one is opened
/// again: callers only reuse an id after they connected to it successfully.
pub(crate) fn reuse_connection_id(
    rt: &mut RuntimeState,
    kind: DatabaseKind,
    url: &str,
) -> Option<String> {
    if let Some(id) = find_open_id(rt, kind, url) {
        return Some(id);
    }
    let id = find_closed_id(rt, kind, url)?;
    reopen_entry(rt, &id);
    Some(id)
}

fn reopen_entry(rt: &mut RuntimeState, connection_id: &str) -> bool {
    match rt.closed_connections.remove(connection_id) {
        Some(connection) => {
            rt.connections.insert(connection_id.to_string(), connection);
            true
        }
        None => rt.connections.contains_key(connection_id),
    }
}

/// When the selected connection leaves the open set, another open one (if
/// any) becomes the backend's default selection.
pub(crate) fn reselect_after_detach(rt: &mut RuntimeState, connection_id: &str) {
    if rt.selected_connection_id != connection_id {
        return;
    }
    let next_id = rt.connections.keys().next().cloned().unwrap_or_default();
    rt.selected_connection_id = next_id.clone();
    if let Some(next) = rt.connections.get(&next_id) {
        rt.selected_database = next.database.clone().unwrap_or_default();
    } else {
        rt.selected_database.clear();
        rt.schema.clear();
    }
}

/// Closes every pool, cache and session that belongs to the connection and
/// tells the windows that its table sessions are gone.
pub(crate) async fn release_connection_resources(
    app: &AppHandle,
    state: &State<'_, AppState>,
    connection_id: String,
    mongodb_url: Option<String>,
    detached_pools: Vec<MySqlPool>,
    reason: &str,
) {
    if let Some(url) = mongodb_url {
        mongodb::disconnect(&url).await;
    }
    state.redis.disconnect(&connection_id).await;
    state.ssh.disconnect_connection(&connection_id).await;
    state.schema_cache.invalidate_connection(&connection_id);
    state.table_counts.invalidate_connection(&connection_id);
    state
        .table_counts
        .close_connection_pools(&connection_id)
        .await;
    for pool in detached_pools {
        pool.close().await;
    }
    let _ = app.emit(
        TABLE_SESSIONS_INVALIDATED_EVENT,
        TableSessionsInvalidatedPayload {
            connection_id,
            session_ids: Vec::new(),
            reason: reason.into(),
        },
    );
}

/// Connects to a MySQL server and lists its user databases.
pub(crate) async fn connect_mysql_server(url: &str) -> Result<(MySqlPool, Vec<String>), String> {
    let pool = connect_database(url, None).await?;
    let rows = sqlx::query("SHOW DATABASES")
        .fetch_all(&pool)
        .await
        .map_err(|error| format!("读取数据库列表失败: {error}"))?;
    let databases = rows
        .into_iter()
        .filter_map(|row| mysql_text::string(&row, 0).ok())
        .filter(|name| !MYSQL_SYSTEM_DATABASES.contains(&name.as_str()))
        .collect();
    Ok((pool, databases))
}

fn detach_for_close(
    rt: &mut RuntimeState,
    connection_id: &str,
) -> Result<Option<Option<String>>, String> {
    if rt.closed_connections.contains_key(connection_id) {
        return Ok(None);
    }
    let connection = rt
        .connections
        .get(connection_id)
        .ok_or_else(|| "连接不存在".to_string())?;
    if connection_url(connection).is_none() {
        return Err("演示连接无需关闭".into());
    }
    let connection = rt
        .connections
        .remove(connection_id)
        .expect("connection was just found");
    rt.pending_connections.remove(connection_id);
    rt.sessions.invalidate_connection(connection_id);
    reselect_after_detach(rt, connection_id);
    let mongodb_url = connection.mongodb_url.clone();
    rt.closed_connections
        .insert(connection_id.to_string(), connection);
    Ok(Some(mongodb_url))
}

#[tauri::command]
pub async fn close_connection(
    connection_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let (mongodb_url, pools) = {
        let mut rt = state.runtime.lock().await;
        let Some(mongodb_url) = detach_for_close(&mut rt, &connection_id)? else {
            return Ok(());
        };
        let pools = state.resources.detach_connection(&connection_id).await;
        (mongodb_url, pools)
    };
    release_connection_resources(
        &app,
        &state,
        connection_id,
        mongodb_url,
        pools,
        "connection-closed",
    )
    .await;
    Ok(())
}

/// Connects a closed connection again under the same id and returns its
/// databases. An open connection is only listed.
#[tauri::command]
pub async fn open_connection(
    connection_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let (kind, url, ops_options) = {
        let rt = state.runtime.lock().await;
        let connection = rt
            .closed_connections
            .get(&connection_id)
            .or_else(|| rt.connections.get(&connection_id))
            .ok_or_else(|| "连接不存在".to_string())?;
        let url = connection_url(connection)
            .ok_or_else(|| "演示连接无需打开".to_string())?
            .to_string();
        (connection.kind, url, connection.ops_options.clone())
    };
    let (pool, databases) = match kind {
        DatabaseKind::MySql => {
            let (pool, databases) = connect_mysql_server(&url).await?;
            (Some(pool), databases)
        }
        DatabaseKind::ClickHouse => (None, clickhouse::list_databases(&url).await?),
        DatabaseKind::MongoDb => (None, mongodb::list_databases(&url).await?),
        DatabaseKind::Redis => {
            let config =
                crate::redis_ops::RedisConnectionConfig::from_url_and_options(&url, ops_options.as_ref())?;
            state.redis.connect_with_config(&connection_id, config).await?;
            (None, Vec::new())
        }
        DatabaseKind::Ssh => {
            let config =
                crate::ssh_ops::SshConnectionConfig::from_url_and_options(&url, ops_options.as_ref())?;
            crate::ssh_ops::test_connection(&config).await?;
            (None, Vec::new())
        }
    };
    if let Some(pool) = pool {
        let mut installed = false;
        let pool_for_cleanup = pool.clone();
        let attach_result = state
            .resources
            .get_or_connect_server(ServerPoolKey::new(&connection_id), || async {
                installed = true;
                Ok(pool)
            })
            .await;
        if !installed {
            pool_for_cleanup.close().await;
        }
        attach_result?;
    }
    {
        let mut rt = state.runtime.lock().await;
        if !reopen_entry(&mut rt, &connection_id) {
            return Err("连接不存在".into());
        }
        rt.pending_connections.remove(&connection_id);
    }
    Ok(databases)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedConnectionSpec {
    pub kind: Option<String>,
    pub url: String,
    #[serde(default)]
    pub closed: bool,
    /// The id the connection had before. It is handed back while no other
    /// connection holds it, so the settings keyed by it stay with this server.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub options: Option<OpsConnectionOptions>,
}

/// A saved connection ready to register.
struct SavedEntry {
    kind: DatabaseKind,
    url: String,
    host: String,
    port: u16,
    username: String,
    closed: bool,
    previous_id: Option<String>,
    options: Option<OpsConnectionOptions>,
}

impl SavedEntry {
    fn parse(spec: SavedConnectionSpec) -> Option<Self> {
        let url = spec.url.trim().to_string();
        if url.is_empty() {
            return None;
        }
        let kind = DatabaseKind::infer(spec.kind.as_deref(), &url);
        let (host, port, username) = describe_connection_url(kind, &url).ok()?;
        Some(Self {
            kind,
            url,
            host,
            port,
            username,
            closed: spec.closed,
            previous_id: spec.id,
            options: spec.options,
        })
    }
}

/// The number of the entry's previous id, while that id is still free and has
/// the form this kind's ids take.
fn returning_number(rt: &RuntimeState, entry: &SavedEntry) -> Option<usize> {
    let id = entry.previous_id.as_deref()?.trim();
    let (prefix, _) = kind_naming(entry.kind);
    let number: usize = id.strip_prefix(prefix)?.strip_prefix('-')?.parse().ok()?;
    (number > 0 && id == format!("{prefix}-{number}") && !id_taken(rt, id)).then_some(number)
}

fn register_saved_entry(rt: &mut RuntimeState, entry: &SavedEntry) -> String {
    if let Some(id) = find_open_id(rt, entry.kind, &entry.url) {
        return id;
    }
    if let Some(id) = find_closed_id(rt, entry.kind, &entry.url) {
        if !entry.closed {
            reopen_entry(rt, &id);
            rt.pending_connections.insert(id.clone());
        }
        return id;
    }
    let number = returning_number(rt, entry)
        .unwrap_or_else(|| next_connection_number(rt, entry.kind));
    let connection = new_runtime_connection_with_options(
        entry.kind,
        number,
        entry.url.clone(),
        entry.host.clone(),
        entry.port,
        entry.username.clone(),
        entry.options.clone(),
    );
    let id = connection.id.clone();
    if entry.closed {
        rt.closed_connections.insert(id.clone(), connection);
    } else {
        rt.connections.insert(id.clone(), connection);
        rt.pending_connections.insert(id.clone());
    }
    id
}

/// Registers saved connections and returns their ids in the given order (empty
/// for one without a usable address). The connections taking back a previous
/// id go first, so one without an id never lands on an id another still owns.
fn register_saved_entries(rt: &mut RuntimeState, entries: &[Option<SavedEntry>]) -> Vec<String> {
    let mut ids = vec![String::new(); entries.len()];
    for returning in [true, false] {
        for (id, entry) in ids.iter_mut().zip(entries) {
            let Some(entry) = entry else { continue };
            if id.is_empty() && (!returning || returning_number(rt, entry).is_some()) {
                *id = register_saved_entry(rt, entry);
            }
        }
    }
    ids
}

/// Reserves runtime ids for all saved connections without touching the
/// network: each takes back its previous id when it can, the rest are numbered
/// in saved order. Closed entries stay in `closed_connections`; open entries
/// enter `connections` + `pending_connections` until connected.
#[tauri::command]
pub async fn register_saved_connections(
    entries: Vec<SavedConnectionSpec>,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let entries: Vec<Option<SavedEntry>> = entries.into_iter().map(SavedEntry::parse).collect();
    let mut rt = state.runtime.lock().await;
    Ok(register_saved_entries(&mut rt, &entries))
}

/// Updates credentials/address of an existing runtime connection in place
/// without allocating a duplicate id. Tests the new credentials first so an
/// invalid password never disturbs the existing runtime entry.
#[tauri::command]
pub async fn update_connection_credentials(
    connection_id: String,
    kind: Option<String>,
    url: String,
    options: Option<OpsConnectionOptions>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let trimmed = url.trim().to_string();
    let kind = DatabaseKind::infer(kind.as_deref(), &trimmed);
    let (host, port, username) = describe_connection_url(kind, &trimmed)?;
    let (pool, databases) = match kind {
        DatabaseKind::MySql => {
            let (pool, databases) = connect_mysql_server(&trimmed).await?;
            (Some(pool), databases)
        }
        DatabaseKind::ClickHouse => (None, clickhouse::list_databases(&trimmed).await?),
        DatabaseKind::MongoDb => (None, mongodb::list_databases(&trimmed).await?),
        DatabaseKind::Redis => {
            let config =
                crate::redis_ops::RedisConnectionConfig::from_url_and_options(&trimmed, options.as_ref())?;
            crate::redis_ops::test_connection(&config).await?;
            (None, Vec::new())
        }
        DatabaseKind::Ssh => {
            let config =
                crate::ssh_ops::SshConnectionConfig::from_url_and_options(&trimmed, options.as_ref())?;
            crate::ssh_ops::test_connection(&config).await?;
            (None, Vec::new())
        }
    };

    let (old_mongo_url, old_pools) = {
        let mut rt = state.runtime.lock().await;
        if let Some(closed) = rt.closed_connections.remove(&connection_id) {
            rt.connections.insert(connection_id.clone(), closed);
        }
        let Some(connection) = rt.connections.get_mut(&connection_id) else {
            if let Some(pool) = pool {
                pool.close().await;
            }
            return Err("连接不存在".into());
        };
        let previous_mongo = connection
            .mongodb_url
            .clone()
            .filter(|old| kind != DatabaseKind::MongoDb || old != &trimmed);
        connection.kind = kind;
        connection.host = host;
        connection.port = port;
        connection.username = username;
        connection.mysql_url = (kind == DatabaseKind::MySql).then(|| trimmed.clone());
        connection.clickhouse_url = (kind == DatabaseKind::ClickHouse).then(|| trimmed.clone());
        connection.mongodb_url = (kind == DatabaseKind::MongoDb).then(|| trimmed.clone());
        connection.redis_url = (kind == DatabaseKind::Redis).then(|| trimmed.clone());
        connection.ssh_url = (kind == DatabaseKind::Ssh).then(|| trimmed.clone());
        connection.ops_options = options.clone();
        rt.pending_connections.insert(connection_id.clone());
        rt.sessions.invalidate_connection(&connection_id);
        let pools = state.resources.detach_connection(&connection_id).await;
        (previous_mongo, pools)
    };

    release_connection_resources(
        &app,
        &state,
        connection_id.clone(),
        old_mongo_url,
        old_pools,
        "connection-reconnected",
    )
    .await;

    if kind == DatabaseKind::Redis {
        let config =
            crate::redis_ops::RedisConnectionConfig::from_url_and_options(&trimmed, options.as_ref())?;
        state.redis.connect_with_config(&connection_id, config).await?;
    }

    if let Some(pool) = pool {
        state
            .resources
            .get_or_connect_server(ServerPoolKey::new(&connection_id), || async { Ok(pool) })
            .await?;
    }

    {
        let mut rt = state.runtime.lock().await;
        rt.pending_connections.remove(&connection_id);
    }

    Ok(databases)
}

fn register_entry_with_options(
    rt: &mut RuntimeState,
    kind: DatabaseKind,
    url: String,
    host: String,
    port: u16,
    username: String,
    ops_options: Option<OpsConnectionOptions>,
) -> String {
    if let Some(id) = find_open_id(rt, kind, &url).or_else(|| find_closed_id(rt, kind, &url)) {
        return id;
    }
    let number = next_connection_number(rt, kind);
    let connection = new_runtime_connection_with_options(
        kind,
        number,
        url,
        host,
        port,
        username,
        ops_options,
    );
    let id = connection.id.clone();
    rt.closed_connections.insert(id.clone(), connection);
    id
}

#[cfg(test)]
fn register_entry(
    rt: &mut RuntimeState,
    kind: DatabaseKind,
    url: String,
    host: String,
    port: u16,
    username: String,
) -> String {
    register_entry_with_options(rt, kind, url, host, port, username, None)
}

/// Reserves an id for a saved connection the user left closed, without
/// touching the network, so the connections restored after it keep theirs.
#[tauri::command]
pub async fn register_connection(
    kind: Option<String>,
    url: String,
    options: Option<OpsConnectionOptions>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let kind = DatabaseKind::infer(kind.as_deref(), &url);
    let (host, port, username) = describe_connection_url(kind, &url)?;
    let mut rt = state.runtime.lock().await;
    Ok(register_entry_with_options(&mut rt, kind, url, host, port, username, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::RuntimeOptions;

    fn runtime() -> RuntimeState {
        RuntimeState::new(None, RuntimeOptions::for_environment(false, None))
    }

    fn mysql(rt: &mut RuntimeState, url: &str) -> String {
        let number = next_connection_number(rt, DatabaseKind::MySql);
        let connection = new_runtime_connection(
            DatabaseKind::MySql,
            number,
            url.into(),
            "configured".into(),
            3306,
            "mysql".into(),
        );
        let id = connection.id.clone();
        rt.connections.insert(id.clone(), connection);
        id
    }

    #[test]
    fn closing_keeps_the_id_reserved_and_hides_the_connection() {
        let mut rt = runtime();
        let first = mysql(&mut rt, "mysql://a@1:3306");
        let second = mysql(&mut rt, "mysql://b@2:3306");
        rt.selected_connection_id = first.clone();

        assert_eq!(detach_for_close(&mut rt, &first), Ok(Some(None)));
        assert!(!rt.connections.contains_key(&first));
        assert!(rt.closed_connections.contains_key(&first));
        assert_eq!(rt.selected_connection_id, second);
        assert_eq!(detach_for_close(&mut rt, &first), Ok(None));

        let third = mysql(&mut rt, "mysql://c@3:3306");
        assert_eq!(third, "mysql-3");
    }

    #[test]
    fn new_ids_skip_ids_still_in_use_after_a_removal() {
        let mut rt = runtime();
        mysql(&mut rt, "mysql://a@1:3306");
        let second = mysql(&mut rt, "mysql://b@2:3306");
        mysql(&mut rt, "mysql://c@3:3306");
        rt.connections.remove(&second);

        let next = mysql(&mut rt, "mysql://d@4:3306");
        assert_eq!(next, "mysql-4");
        assert_eq!(rt.connections.len(), 3);
    }

    #[test]
    fn registering_reserves_ids_in_order_and_reuses_known_addresses() {
        let mut rt = runtime();
        let closed = register_entry(
            &mut rt,
            DatabaseKind::MySql,
            "mysql://a@1:3306".into(),
            "configured".into(),
            3306,
            "mysql".into(),
        );
        assert_eq!(closed, "mysql-1");
        assert!(rt.closed_connections.contains_key(&closed));
        assert_eq!(mysql(&mut rt, "mysql://b@2:3306"), "mysql-2");

        let again = register_entry(
            &mut rt,
            DatabaseKind::MySql,
            "mysql://a@1:3306".into(),
            "configured".into(),
            3306,
            "mysql".into(),
        );
        assert_eq!(again, closed);
        assert_eq!(rt.closed_connections.len(), 1);
    }

    #[test]
    fn reusing_a_closed_address_opens_it_under_its_id() {
        let mut rt = runtime();
        let id = mysql(&mut rt, "mysql://a@1:3306");
        detach_for_close(&mut rt, &id).unwrap();

        assert_eq!(
            reuse_connection_id(&mut rt, DatabaseKind::MySql, "mysql://a@1:3306"),
            Some(id.clone())
        );
        assert!(rt.connections.contains_key(&id));
        assert!(rt.closed_connections.is_empty());
        assert_eq!(
            reuse_connection_id(&mut rt, DatabaseKind::ClickHouse, "mysql://a@1:3306"),
            None
        );
    }

    #[test]
    fn sample_data_connections_cannot_be_closed() {
        let mut rt = RuntimeState::new(None, RuntimeOptions::for_environment(true, None));
        let id = rt.selected_connection_id.clone();
        assert!(detach_for_close(&mut rt, &id).is_err());
        assert!(rt.connections.contains_key(&id));
    }

    #[test]
    fn describe_mysql_url_extracts_real_host_port_and_username() {
        assert_eq!(
            describe_mysql_url("mysql://game_cn:secret@127.0.0.1:13306"),
            ("127.0.0.1".into(), 13306, "game_cn".into())
        );
        assert_eq!(
            describe_mysql_url("mysql://ops%40admin:secret@192.168.1.243"),
            ("192.168.1.243".into(), 3306, "ops@admin".into())
        );
        assert_eq!(
            describe_mysql_url("not-a-url"),
            ("configured".into(), 3306, "mysql".into())
        );
    }

    fn saved(kind: &str, url: &str, closed: bool, id: Option<&str>) -> Option<SavedEntry> {
        SavedEntry::parse(SavedConnectionSpec {
            kind: Some(kind.into()),
            url: url.into(),
            closed,
            id: id.map(str::to_string),
            options: None,
        })
    }

    #[test]
    fn register_saved_entry_reserves_ids_in_order_and_tracks_pending_vs_closed() {
        let mut rt = runtime();
        let entries = [
            saved("mysql", "mysql://root:a@10.0.0.1:3306", false, None),
            saved("mongodb", "mongodb://127.0.0.1:27117", true, None),
            saved("clickhouse", "http://default:@127.0.0.1:18123", false, None),
        ];
        let ids = register_saved_entries(&mut rt, &entries);
        let [id1, id2, id3] = [&ids[0], &ids[1], &ids[2]];
        assert_eq!(id1, "mysql-1");
        assert_eq!(id2, "mongodb-2");
        assert_eq!(id3, "clickhouse-3");
        assert!(rt.connections.contains_key(id1));
        assert!(rt.pending_connections.contains(id1));
        assert!(rt.closed_connections.contains_key(id2));
        assert!(!rt.pending_connections.contains(id2));
        assert!(rt.connections.contains_key(id3));
        assert!(rt.pending_connections.contains(id3));

        // Idempotent re-registration returns the exact same ids.
        assert_eq!(register_saved_entries(&mut rt, &entries[..1]), vec![id1.clone()]);
        assert_eq!(rt.connections.len(), 2);
        assert_eq!(rt.closed_connections.len(), 1);
    }

    #[test]
    fn saved_connections_take_back_their_ids_after_one_before_them_is_removed() {
        let mut rt = runtime();
        let ids = register_saved_entries(
            &mut rt,
            &[
                saved("mysql", "mysql://root:a@10.0.0.1:3306", false, Some("mysql-1")),
                saved("clickhouse", "http://default:@10.0.0.3:8123", true, Some("clickhouse-3")),
                saved("mysql", "mysql://root:a@10.0.0.4:3306", false, Some("mysql-4")),
            ],
        );
        assert_eq!(ids, ["mysql-1", "clickhouse-3", "mysql-4"]);
        assert!(rt.closed_connections.contains_key("clickhouse-3"));
        assert!(rt.pending_connections.contains("mysql-4"));
    }

    #[test]
    fn a_saved_connection_without_an_id_never_takes_one_another_still_owns() {
        let mut rt = runtime();
        let ids = register_saved_entries(
            &mut rt,
            &[
                saved("mysql", "mysql://root:a@10.0.0.9:3306", false, None),
                saved("mysql", "mysql://root:a@10.0.0.1:3306", false, Some("mysql-1")),
                saved("mysql", "mysql://root:a@10.0.0.2:3306", false, Some("mysql-3")),
            ],
        );
        assert_eq!(ids, ["mysql-4", "mysql-1", "mysql-3"]);
    }

    #[test]
    fn an_unusable_previous_id_gets_a_new_one() {
        let mut rt = runtime();
        mysql(&mut rt, "mysql://env@10.0.0.100:3306");
        let ids = register_saved_entries(
            &mut rt,
            &[
                saved("mysql", "mysql://root:a@10.0.0.1:3306", false, Some("mysql-1")),
                saved("mysql", "mysql://root:a@10.0.0.2:3306", false, Some("clickhouse-7")),
                saved("mysql", "mysql://root:a@10.0.0.3:3306", false, Some("saved-mysql:10.0.0.3:3306:root")),
                saved("mysql", "mysql://root:a@10.0.0.4:3306", false, Some("mysql-08")),
                saved("mysql", "mysql://root:a@10.0.0.5:3306", false, Some("mysql-0")),
                saved("mysql", "mysql://root:a@10.0.0.6:3306", false, Some("mysql-9")),
                saved("mysql", "mysql://root:a@10.0.0.7:3306", false, Some("mysql-9")),
                saved("mysql", "", false, Some("mysql-12")),
            ],
        );
        assert_eq!(
            ids,
            ["mysql-3", "mysql-4", "mysql-5", "mysql-6", "mysql-7", "mysql-9", "mysql-8", ""]
        );
    }
}
