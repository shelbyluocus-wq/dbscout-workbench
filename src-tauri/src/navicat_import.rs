use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use reqwest::Url;
use serde::{Deserialize, Serialize};

use crate::natural_sort::compare_sort_values;
use crate::navicat_crypto::{decrypt_navicat_password, CipherPreference, DecryptedPassword};

const MAX_NAVICAT_FOLDER_NAME_CHARS: usize = 40;
const MAX_VGROUP_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SQL_FILE_BYTES: u64 = 256 * 1024;
const MAX_SQL_QUERIES_PER_CONN: usize = 50;
const MAX_SQL_QUERIES_TOTAL: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NavicatImportedTableFolder {
    pub database: String,
    pub name: String,
    pub table_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NavicatImportedSqlQuery {
    pub title: String,
    pub database: String,
    pub sql: String,
    pub file_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NavicatImportedConnection {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
    pub database: String,
    pub url: String,
    pub password_status: String,
    pub warnings: Vec<String>,
    pub source: String,
    pub source_label: String,
    #[serde(default)]
    pub group_name: String,
    #[serde(default)]
    pub table_folders: Vec<NavicatImportedTableFolder>,
    #[serde(default)]
    pub sql_queries: Vec<NavicatImportedSqlQuery>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NavicatScanResult {
    pub supported: bool,
    pub platform: String,
    pub source: String,
    pub connections: Vec<NavicatImportedConnection>,
    pub skipped_unsupported: usize,
    pub notice: String,
    #[serde(default)]
    pub group_order: Vec<String>,
}

#[derive(Debug, Clone)]
struct RawNavicatEntry {
    name: String,
    kind: String,
    source: String,
    source_label: String,
    values: HashMap<String, String>,
    cipher_preference: CipherPreference,
}

fn current_platform_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

fn first_non_empty<'a>(values: &'a HashMap<String, String>, keys: &[&str]) -> String {
    for key in keys {
        if let Some(value) = values.get(*key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

fn parse_bool_flag(values: &HashMap<String, String>, keys: &[&str]) -> Option<bool> {
    for key in keys {
        if let Some(raw) = values.get(*key) {
            let normalized = raw.trim().to_ascii_lowercase();
            if matches!(normalized.as_str(), "1" | "true" | "yes") {
                return Some(true);
            }
            if matches!(normalized.as_str(), "0" | "false" | "no") {
                return Some(false);
            }
        }
    }
    None
}

fn normalize_port(raw: &str, default_port: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(port) = trimmed.parse::<u16>() {
        if port > 0 {
            return port.to_string();
        }
    }
    default_port.to_string()
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(val) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or_default(),
                16,
            ) {
                out.push(val);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn split_host_and_port(raw_host: &str, fallback_port: &str) -> (String, String) {
    let trimmed = raw_host.trim();
    if trimmed.is_empty() {
        return (String::new(), fallback_port.to_string());
    }
    // IPv6 bracket notation: [::1]:27017
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((addr, after)) = rest.split_once(']') {
            let port = after
                .strip_prefix(':')
                .map(|p| normalize_port(p, fallback_port))
                .unwrap_or_else(|| fallback_port.to_string());
            return (format!("[{addr}]"), port);
        }
    }
    if let Some((host, port)) = trimmed.rsplit_once(':') {
        if !host.contains(':') && port.parse::<u16>().ok().filter(|&p| p > 0).is_some() {
            return (host.trim().to_string(), port.trim().to_string());
        }
    }
    (trimmed.to_string(), fallback_port.to_string())
}

fn resolve_password(
    values: &HashMap<String, String>,
    preference: CipherPreference,
    requires_password: bool,
) -> (String, String) {
    let encrypted = first_non_empty(values, &["pwd", "password"]);
    let save_password = parse_bool_flag(values, &["savepassword", "savepwd"]);

    if encrypted.is_empty() {
        if save_password == Some(false) || requires_password {
            return (String::new(), "missing".into());
        }
        return (String::new(), "empty".into());
    }

    match decrypt_navicat_password(&encrypted, preference) {
        DecryptedPassword::Decrypted(plain) => (plain, "decrypted".into()),
        DecryptedPassword::Unreadable => (String::new(), "unreadable".into()),
    }
}

fn is_mongo_uri(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("mongodb://") || lower.starts_with("mongodb+srv://")
}

fn build_mongo_url_from_parts(
    host_list: &str,
    username: &str,
    password: &str,
    database: &str,
    query_pairs: &[(&str, String)],
) -> String {
    let mut url = String::from("mongodb://");
    if !username.is_empty() {
        url.push_str(&percent_encode_component(username));
        if !password.is_empty() {
            url.push(':');
            url.push_str(&percent_encode_component(password));
        }
        url.push('@');
    }
    url.push_str(host_list);
    if !database.is_empty() || !query_pairs.is_empty() {
        url.push('/');
        if !database.is_empty() {
            url.push_str(&percent_encode_component(database));
        }
    }
    if !query_pairs.is_empty() {
        url.push('?');
        for (index, (k, v)) in query_pairs.iter().enumerate() {
            if index > 0 {
                url.push('&');
            }
            url.push_str(k);
            url.push('=');
            url.push_str(&percent_encode_component(v));
        }
    }
    url
}

fn parse_mysql_entry(entry: &RawNavicatEntry, index: usize) -> Option<NavicatImportedConnection> {
    let raw_host = first_non_empty(&entry.values, &["host", "server", "hostname"]);
    if raw_host.is_empty() {
        return None;
    }
    let fallback_port = normalize_port(&first_non_empty(&entry.values, &["port"]), "3306");
    let (host, port) = split_host_and_port(&raw_host, &fallback_port);
    if host.is_empty() {
        return None;
    }
    let username = {
        let user = first_non_empty(&entry.values, &["username", "user"]);
        if user.is_empty() {
            "root".to_string()
        } else {
            user
        }
    };
    let database = first_non_empty(
        &entry.values,
        &["initialdatabase", "database", "dbname", "defaultdatabase"],
    );
    let (password, password_status) = resolve_password(&entry.values, entry.cipher_preference, true);

    let mut warnings = Vec::new();
    if parse_bool_flag(&entry.values, &["usessh", "ssh"]) == Some(true) {
        warnings.push("ssh_tunnel".into());
    }
    if parse_bool_flag(&entry.values, &["usessl", "ssl"]) == Some(true) {
        warnings.push("ssl_enabled".into());
    }

    let name = if entry.name.trim().is_empty() {
        format!("{username}@{host}:{port}")
    } else {
        entry.name.trim().to_string()
    };

    Some(NavicatImportedConnection {
        id: format!("{}:mysql:{}", entry.source, index),
        name,
        kind: "mysql".into(),
        host,
        port,
        username,
        password,
        database,
        url: String::new(),
        password_status,
        warnings,
        source: entry.source.clone(),
        source_label: entry.source_label.clone(),
        group_name: String::new(),
        table_folders: Vec::new(),
        sql_queries: Vec::new(),
    })
}

fn parse_mongodb_entry(entry: &RawNavicatEntry, index: usize) -> Option<NavicatImportedConnection> {
    let mut warnings = Vec::new();
    if parse_bool_flag(&entry.values, &["usessh", "ssh"]) == Some(true) {
        warnings.push("ssh_tunnel".into());
    }

    let use_uri_flag = parse_bool_flag(&entry.values, &["useuri"]);
    let raw_uri_candidate = first_non_empty(&entry.values, &["uri", "connectionuri", "connectionstring"]);
    let raw_host_field = first_non_empty(&entry.values, &["host", "hosts", "server", "hostname"]);

    let uri_string = if use_uri_flag != Some(false) && is_mongo_uri(&raw_uri_candidate) {
        Some(raw_uri_candidate)
    } else if is_mongo_uri(&raw_host_field) {
        Some(raw_host_field.clone())
    } else {
        None
    };

    if let Some(raw_uri) = uri_string {
        let mut parsed = Url::parse(raw_uri.trim()).ok()?;
        let host = parsed.host_str()?.to_string();
        let port = parsed.port().unwrap_or(27017).to_string();
        let mut username = percent_decode_lossy(parsed.username());
        if username.is_empty() {
            username = first_non_empty(&entry.values, &["username", "user"]);
            if !username.is_empty() {
                let _ = parsed.set_username(&username);
            }
        }
        let database = percent_decode_lossy(parsed.path().trim_start_matches('/'))
            .split('/')
            .next()
            .unwrap_or_default()
            .to_string();

        let (password, password_status) = if let Some(uri_pwd) = parsed.password() {
            if !uri_pwd.is_empty() {
                (percent_decode_lossy(uri_pwd), "decrypted".to_string())
            } else {
                let (dec, status) =
                    resolve_password(&entry.values, entry.cipher_preference, !username.is_empty());
                if !dec.is_empty() && !username.is_empty() {
                    let _ = parsed.set_password(Some(&dec));
                }
                (dec, status)
            }
        } else {
            let (dec, status) =
                resolve_password(&entry.values, entry.cipher_preference, !username.is_empty());
            if !dec.is_empty() && !username.is_empty() {
                let _ = parsed.set_password(Some(&dec));
            }
            (dec, status)
        };

        let name = if entry.name.trim().is_empty() {
            if username.is_empty() {
                format!("{host}:{port}")
            } else {
                format!("{username}@{host}:{port}")
            }
        } else {
            entry.name.trim().to_string()
        };

        return Some(NavicatImportedConnection {
            id: format!("{}:mongodb:{}", entry.source, index),
            name,
            kind: "mongodb".into(),
            host,
            port,
            username,
            password,
            database,
            url: parsed.to_string(),
            password_status,
            warnings,
            source: entry.source.clone(),
            source_label: entry.source_label.clone(),
            group_name: String::new(),
            table_folders: Vec::new(),
            sql_queries: Vec::new(),
        });
    }

    if raw_host_field.is_empty() {
        return None;
    }

    let fallback_port = normalize_port(&first_non_empty(&entry.values, &["port"]), "27017");
    let host_tokens: Vec<(String, String)> = raw_host_field
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| split_host_and_port(part, &fallback_port))
        .filter(|(h, _)| !h.is_empty())
        .collect();
    let (primary_host, primary_port) = host_tokens.first()?.clone();

    let username = first_non_empty(&entry.values, &["username", "user"]);
    let database = first_non_empty(
        &entry.values,
        &["initialdatabase", "database", "dbname", "defaultdatabase"],
    );
    let (password, password_status) =
        resolve_password(&entry.values, entry.cipher_preference, !username.is_empty());

    let auth_source = first_non_empty(
        &entry.values,
        &["authsource", "authdatabase", "authenticationdatabase", "authdb"],
    );
    let auth_mechanism = first_non_empty(&entry.values, &["authmechanism"]);
    let use_replica_set = parse_bool_flag(&entry.values, &["usereplicaset"]);
    let replica_set = if use_replica_set == Some(false) {
        String::new()
    } else {
        first_non_empty(&entry.values, &["replicaset", "replicasetname"])
    };
    let use_ssl = parse_bool_flag(&entry.values, &["usessl", "ssl", "usetls", "tls"]) == Some(true);

    let mut query_pairs: Vec<(&str, String)> = Vec::new();
    if !auth_source.is_empty() {
        query_pairs.push(("authSource", auth_source));
    }
    if let Some(mechanism) = crate::mongodb::canonical_auth_mechanism(&auth_mechanism) {
        query_pairs.push(("authMechanism", mechanism.to_string()));
    }
    if !replica_set.is_empty() {
        query_pairs.push(("replicaSet", replica_set));
    }
    if use_ssl {
        query_pairs.push(("tls", "true".into()));
    }

    let url = if host_tokens.len() > 1 || !query_pairs.is_empty() {
        let host_list = host_tokens
            .iter()
            .map(|(h, p)| format!("{h}:{p}"))
            .collect::<Vec<_>>()
            .join(",");
        build_mongo_url_from_parts(&host_list, &username, &password, &database, &query_pairs)
    } else {
        String::new()
    };

    let name = if entry.name.trim().is_empty() {
        if username.is_empty() {
            format!("{primary_host}:{primary_port}")
        } else {
            format!("{username}@{primary_host}:{primary_port}")
        }
    } else {
        entry.name.trim().to_string()
    };

    Some(NavicatImportedConnection {
        id: format!("{}:mongodb:{}", entry.source, index),
        name,
        kind: "mongodb".into(),
        host: primary_host,
        port: primary_port,
        username,
        password,
        database,
        url,
        password_status,
        warnings,
        source: entry.source.clone(),
        source_label: entry.source_label.clone(),
        group_name: String::new(),
        table_folders: Vec::new(),
        sql_queries: Vec::new(),
    })
}

fn flatten_navicat_folder_path(segments: &[String], max_chars: usize) -> String {
    let mut parts = Vec::new();
    for segment in segments {
        for sub in segment.split(['/', '\\']) {
            let trimmed = sub.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        }
    }
    if parts.is_empty() || max_chars == 0 {
        return String::new();
    }
    let joined = parts.join(" / ");
    let truncated: String = joined.chars().take(max_chars).collect();
    truncated
        .trim_end_matches(|c: char| c.is_whitespace() || c == '/')
        .trim()
        .to_string()
}

fn normalize_navicat_server_kind(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "MYSQL" | "CTMYSQL" | "MARIADB" | "CTMARIADB" => Some("mysql"),
        "MONGO" | "MONGODB" | "CTMONGO" | "CTMONGODB" => Some("mongodb"),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
struct VGroupScopeHint {
    server_name: Option<String>,
    server_kind: Option<String>,
    database: Option<String>,
}

#[derive(Debug, Clone)]
struct ParsedConnectionGroupMembership {
    connection_name: String,
    server_kind: Option<String>,
    group_name: String,
}

#[derive(Debug, Clone)]
struct ParsedTableFolderMembership {
    connection_name: Option<String>,
    server_kind: Option<String>,
    database: String,
    folder_name: String,
    table_names: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct ParsedVGroupData {
    group_order: Vec<String>,
    connection_groups: Vec<ParsedConnectionGroupMembership>,
    table_folders: Vec<ParsedTableFolderMembership>,
}

#[derive(Debug, Clone, Default)]
struct VGroupWalkCtx {
    server_name: Option<String>,
    server_kind: Option<String>,
    database: Option<String>,
    group_type: Option<String>,
    folder_path: Vec<String>,
    depth: usize,
}

fn push_unique_group_order(order: &mut Vec<String>, seen_lower: &mut HashSet<String>, name: &str) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return;
    }
    let key = trimmed.to_lowercase();
    if seen_lower.insert(key) {
        order.push(trimmed.to_string());
    }
}

fn json_str(map: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> Option<String> {
    for target in keys {
        for (k, v) in map {
            if k.eq_ignore_ascii_case(target) {
                if let Some(s) = v.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

fn json_key<'a>(
    map: &'a serde_json::Map<String, serde_json::Value>,
    target: &str,
) -> Option<&'a serde_json::Value> {
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target))
        .map(|(_, v)| v)
}

fn record_vgroup_leaf(
    out: &mut ParsedVGroupData,
    seen_group_order: &mut HashSet<String>,
    ctx: &VGroupWalkCtx,
    item_name: &str,
    item_type: Option<&str>,
    server_name: Option<&str>,
    server_kind: Option<&str>,
    database: Option<&str>,
) {
    let trimmed_name = item_name.trim();
    if trimmed_name.is_empty() || ctx.folder_path.is_empty() {
        return;
    }
    let folder_name = flatten_navicat_folder_path(&ctx.folder_path, MAX_NAVICAT_FOLDER_NAME_CHARS);
    if folder_name.is_empty() {
        return;
    }
    let eff_type = item_type
        .map(|s| s.trim().to_ascii_uppercase())
        .or_else(|| ctx.group_type.clone());

    match eff_type.as_deref() {
        Some("CONNECTION") | Some("SERVER") => {
            push_unique_group_order(&mut out.group_order, seen_group_order, &folder_name);
            out.connection_groups.push(ParsedConnectionGroupMembership {
                connection_name: trimmed_name.to_string(),
                server_kind: server_kind.map(str::to_string),
                group_name: folder_name,
            });
        }
        Some("TABLE") | Some("COLLECTION") => {
            if let Some(db) = database.map(str::trim).filter(|s| !s.is_empty()) {
                out.table_folders.push(ParsedTableFolderMembership {
                    connection_name: server_name.map(str::to_string),
                    server_kind: server_kind.map(str::to_string),
                    database: db.to_string(),
                    folder_name,
                    table_names: vec![trimmed_name.to_string()],
                });
            }
        }
        None => {
            if let Some(db) = database.map(str::trim).filter(|s| !s.is_empty()) {
                out.table_folders.push(ParsedTableFolderMembership {
                    connection_name: server_name.map(str::to_string),
                    server_kind: server_kind.map(str::to_string),
                    database: db.to_string(),
                    folder_name,
                    table_names: vec![trimmed_name.to_string()],
                });
            } else {
                push_unique_group_order(&mut out.group_order, seen_group_order, &folder_name);
                out.connection_groups.push(ParsedConnectionGroupMembership {
                    connection_name: trimmed_name.to_string(),
                    server_kind: server_kind.map(str::to_string),
                    group_name: folder_name,
                });
            }
        }
        _ => {}
    }
}

fn walk_vgroup_value(
    value: &serde_json::Value,
    ctx: &VGroupWalkCtx,
    hinted_item_type: Option<&str>,
    out: &mut ParsedVGroupData,
    seen_group_order: &mut HashSet<String>,
) {
    if ctx.depth >= 16 {
        return;
    }

    match value {
        serde_json::Value::Array(arr) => {
            for elem in arr {
                match elem {
                    serde_json::Value::String(text) => {
                        record_vgroup_leaf(
                            out,
                            seen_group_order,
                            ctx,
                            text,
                            hinted_item_type,
                            ctx.server_name.as_deref(),
                            ctx.server_kind.as_deref(),
                            ctx.database.as_deref(),
                        );
                    }
                    serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                        walk_vgroup_value(
                            elem,
                            &VGroupWalkCtx {
                                depth: ctx.depth + 1,
                                ..ctx.clone()
                            },
                            hinted_item_type,
                            out,
                            seen_group_order,
                        );
                    }
                    _ => {}
                }
            }
        }
        serde_json::Value::Object(map) => {
            let explicit_group_name = json_str(map, &["vgroup_name", "group_name"]);
            let generic_name = json_str(map, &["name", "title"]);
            let raw_type = json_str(map, &["type", "object_type"]).map(|s| s.to_ascii_uppercase());
            let raw_group_type = json_str(map, &["vgroup_type", "group_type"])
                .map(|s| s.to_ascii_uppercase())
                .or_else(|| match raw_type.as_deref() {
                    Some("CONNECTION" | "SERVER" | "TABLE" | "COLLECTION")
                        if explicit_group_name.is_some() =>
                    {
                        raw_type.clone()
                    }
                    _ => None,
                });

            const CHILD_KEYS: &[(&str, Option<&str>)] = &[
                ("items", None),
                ("children", None),
                ("subgroups", None),
                ("vgroups", None),
                ("groups", None),
                ("data", None),
                ("objects", None),
                ("tables", Some("TABLE")),
                ("connections", Some("CONNECTION")),
            ];

            let has_child_arrays = CHILD_KEYS
                .iter()
                .any(|(key, _)| json_key(map, key).is_some_and(|v| v.is_array() || v.is_object()));

            let mut next_server_name = json_str(
                map,
                &[
                    "server_name",
                    "conn_name",
                    "connection_name",
                    "server",
                    "connection",
                ],
            )
            .or_else(|| ctx.server_name.clone());

            let next_server_kind = json_str(
                map,
                &["server_type", "conn_type", "db_type", "connection_type"],
            )
            .and_then(|s| normalize_navicat_server_kind(&s).map(str::to_string))
            .or_else(|| ctx.server_kind.clone());

            let mut next_database = json_str(
                map,
                &[
                    "db_name",
                    "database",
                    "database_name",
                    "schema_name",
                    "schema",
                ],
            )
            .or_else(|| ctx.database.clone());

            let next_group_type = raw_group_type.clone().or_else(|| ctx.group_type.clone());

            let is_database_container = explicit_group_name.is_none()
                && matches!(raw_type.as_deref(), Some("DATABASE" | "SCHEMA"));
            if is_database_container {
                if let Some(db) = generic_name.clone() {
                    next_database = Some(db);
                }
            }

            let is_connection_container = explicit_group_name.is_none()
                && has_child_arrays
                && matches!(raw_type.as_deref(), Some("CONNECTION" | "SERVER"));
            if is_connection_container {
                if let Some(conn) = generic_name.clone() {
                    next_server_name = Some(conn);
                }
            }

            let group_label = explicit_group_name.or_else(|| {
                if is_database_container || is_connection_container {
                    return None;
                }
                let name = generic_name.as_ref()?;
                let is_group_type = matches!(raw_type.as_deref(), Some("VGROUP" | "GROUP" | "FOLDER"));
                let has_vgroup_type = raw_group_type.is_some()
                    && !matches!(
                        raw_type.as_deref(),
                        Some("CONNECTION" | "SERVER" | "TABLE" | "COLLECTION" | "DATABASE" | "SCHEMA")
                    );
                if is_group_type || has_vgroup_type || has_child_arrays {
                    Some(name.clone())
                } else {
                    None
                }
            });

            let mut next_folder_path = ctx.folder_path.clone();
            if let Some(ref label) = group_label {
                next_folder_path.push(label.clone());
                let flat = flatten_navicat_folder_path(&next_folder_path, MAX_NAVICAT_FOLDER_NAME_CHARS);
                if !flat.is_empty()
                    && matches!(
                        next_group_type.as_deref(),
                        Some("CONNECTION") | Some("SERVER") | None
                    )
                    && next_database.is_none()
                {
                    push_unique_group_order(&mut out.group_order, seen_group_order, &flat);
                }
            }

            let child_ctx = VGroupWalkCtx {
                server_name: next_server_name.clone(),
                server_kind: next_server_kind.clone(),
                database: next_database.clone(),
                group_type: next_group_type.clone(),
                folder_path: next_folder_path,
                depth: ctx.depth + 1,
            };

            let mut handled_typed_wrapper = false;
            for (wrapper_key, wrapper_type) in [("CONNECTION", "CONNECTION"), ("TABLE", "TABLE")] {
                if let Some(val) = json_key(map, wrapper_key) {
                    if val.is_array() || val.is_object() {
                        handled_typed_wrapper = true;
                        walk_vgroup_value(
                            val,
                            &VGroupWalkCtx {
                                group_type: Some(wrapper_type.to_string()),
                                ..child_ctx.clone()
                            },
                            Some(wrapper_type),
                            out,
                            seen_group_order,
                        );
                    }
                }
            }

            if has_child_arrays {
                for (key, child_hint) in CHILD_KEYS {
                    if let Some(child_val) = json_key(map, key) {
                        if child_val.is_array() || child_val.is_object() {
                            walk_vgroup_value(
                                child_val,
                                &child_ctx,
                                (*child_hint).or(hinted_item_type),
                                out,
                                seen_group_order,
                            );
                        }
                    }
                }
                return;
            }

            if handled_typed_wrapper || group_label.is_some() {
                return;
            }

            let leaf_name = json_str(
                map,
                &[
                    "name",
                    "table_name",
                    "table",
                    "object_name",
                    "connection_name",
                    "conn_name",
                    "title",
                ],
            );
            if let Some(name) = leaf_name {
                let eff_type = raw_type.as_deref().or(hinted_item_type);
                record_vgroup_leaf(
                    out,
                    seen_group_order,
                    ctx,
                    &name,
                    eff_type,
                    next_server_name.as_deref(),
                    next_server_kind.as_deref(),
                    next_database.as_deref(),
                );
            }
        }
        _ => {}
    }
}

fn parse_navicat_vgroup_json(raw_json: &str, scope_hint: Option<&VGroupScopeHint>) -> ParsedVGroupData {
    let cleaned = raw_json.trim_start_matches('\u{feff}').trim();
    if cleaned.is_empty() {
        return ParsedVGroupData::default();
    }
    let Ok(root) = serde_json::from_str::<serde_json::Value>(cleaned) else {
        return ParsedVGroupData::default();
    };
    let mut out = ParsedVGroupData::default();
    let mut seen_group_order = HashSet::new();
    let ctx = VGroupWalkCtx {
        server_name: scope_hint.and_then(|h| h.server_name.clone()),
        server_kind: scope_hint.and_then(|h| h.server_kind.clone()),
        database: scope_hint.and_then(|h| h.database.clone()),
        group_type: None,
        folder_path: Vec::new(),
        depth: 0,
    };
    walk_vgroup_value(&root, &ctx, None, &mut out, &mut seen_group_order);
    out
}

fn merge_vgroup_data(target: &mut ParsedVGroupData, incoming: ParsedVGroupData) {
    let mut seen_lower: HashSet<String> = target
        .group_order
        .iter()
        .map(|s| s.to_lowercase())
        .collect();
    for name in incoming.group_order {
        push_unique_group_order(&mut target.group_order, &mut seen_lower, &name);
    }
    target.connection_groups.extend(incoming.connection_groups);
    target.table_folders.extend(incoming.table_folders);
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn is_regular_non_symlink_file(path: &Path, max_bytes: u64) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    !meta.file_type().is_symlink() && meta.is_file() && meta.len() <= max_bytes
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn is_non_symlink_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    !meta.file_type().is_symlink() && meta.is_dir()
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn decode_navicat_text_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 2 {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let trimmed_bom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(trimmed_bom) {
        return text.to_string();
    }
    let (decoded, _, _) = encoding_rs::GB18030.decode(trimmed_bom);
    decoded.into_owned()
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn read_vgroup_file_into(
    path: &Path,
    scope_hint: Option<&VGroupScopeHint>,
    out_vgroup: &mut ParsedVGroupData,
) {
    if !is_regular_non_symlink_file(path, MAX_VGROUP_FILE_BYTES) {
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let text = decode_navicat_text_bytes(&bytes);
    let parsed = parse_navicat_vgroup_json(&text, scope_hint);
    merge_vgroup_data(out_vgroup, parsed);
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn read_sql_file_into(
    path: &Path,
    database: &str,
    out_queries: &mut Vec<NavicatImportedSqlQuery>,
) {
    if out_queries.len() >= MAX_SQL_QUERIES_PER_CONN {
        return;
    }
    let is_sql = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"));
    if !is_sql || !is_regular_non_symlink_file(path, MAX_SQL_FILE_BYTES) {
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let sql = decode_navicat_text_bytes(&bytes);
    if sql.trim().is_empty() {
        return;
    }
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Query")
        .to_string();
    out_queries.push(NavicatImportedSqlQuery {
        title,
        database: database.to_string(),
        sql: sql.trim_start_matches('\u{feff}').to_string(),
        file_path: path.to_string_lossy().to_string(),
    });
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn scan_navicat_server_dir(
    server_dir: &Path,
    server_name: &str,
    kind: &str,
    out_vgroup: &mut ParsedVGroupData,
    out_queries: &mut Vec<NavicatImportedSqlQuery>,
) {
    if !is_non_symlink_dir(server_dir) {
        return;
    }
    let server_hint = VGroupScopeHint {
        server_name: Some(server_name.to_string()),
        server_kind: Some(kind.to_string()),
        database: None,
    };
    read_vgroup_file_into(&server_dir.join("vgroup.json"), Some(&server_hint), out_vgroup);

    let Ok(entries) = std::fs::read_dir(server_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_non_symlink_dir(&path) {
            let db_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            if db_name.is_empty() {
                continue;
            }
            let db_hint = VGroupScopeHint {
                server_name: Some(server_name.to_string()),
                server_kind: Some(kind.to_string()),
                database: Some(db_name.clone()),
            };
            read_vgroup_file_into(&path.join("vgroup.json"), Some(&db_hint), out_vgroup);

            if kind == "mysql" && out_queries.len() < MAX_SQL_QUERIES_PER_CONN {
                if let Ok(db_entries) = std::fs::read_dir(&path) {
                    for db_entry in db_entries.flatten() {
                        if out_queries.len() >= MAX_SQL_QUERIES_PER_CONN {
                            break;
                        }
                        read_sql_file_into(&db_entry.path(), &db_name, out_queries);
                    }
                }
            }
        } else if kind == "mysql" {
            read_sql_file_into(&path, "", out_queries);
        }
    }

    out_queries.sort_by(|a, b| {
        compare_sort_values(&a.database, &b.database)
            .then_with(|| compare_sort_values(&a.title, &b.title))
    });
    let mut seen_paths = HashSet::new();
    out_queries.retain(|q| seen_paths.insert(q.file_path.to_lowercase()));
}

fn match_connection_name_rank(
    candidate_name: &str,
    candidate_kind: Option<&str>,
    target_name: &str,
    target_kind: &str,
) -> Option<u8> {
    let cand = candidate_name.trim();
    let tgt = target_name.trim();
    if cand.is_empty() || tgt.is_empty() {
        return None;
    }
    let kind_rank = match candidate_kind {
        Some(k) if k == target_kind => 0u8,
        None => 2u8,
        Some(_) => return None,
    };
    let name_rank = if cand == tgt {
        0u8
    } else if cand.eq_ignore_ascii_case(tgt) || cand.to_lowercase() == tgt.to_lowercase() {
        1u8
    } else {
        return None;
    };
    Some(kind_rank + name_rank)
}

fn attach_navicat_metadata(
    raw_entries: &[RawNavicatEntry],
    indexed_connections: &mut [(usize, NavicatImportedConnection)],
    vgroup: &ParsedVGroupData,
    queries_by_index: &HashMap<usize, Vec<NavicatImportedSqlQuery>>,
) -> Vec<String> {
    let mut total_queries = 0usize;

    for (entry_index, conn) in indexed_connections.iter_mut() {
        let Some(entry) = raw_entries.get(*entry_index) else {
            continue;
        };
        let lookup_name = if entry.name.trim().is_empty() {
            conn.name.trim()
        } else {
            entry.name.trim()
        };

        let best_group = vgroup
            .connection_groups
            .iter()
            .filter_map(|m| {
                match_connection_name_rank(
                    &m.connection_name,
                    m.server_kind.as_deref(),
                    lookup_name,
                    &conn.kind,
                )
                .map(|rank| (rank, &m.group_name))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, group)| group.clone());

        let direct_group = first_non_empty(&entry.values, &["group", "groupname", "vgroup", "folder", "path"]);
        let fallback_group = if direct_group.is_empty() {
            String::new()
        } else {
            flatten_navicat_folder_path(&[direct_group], MAX_NAVICAT_FOLDER_NAME_CHARS)
        };
        conn.group_name = best_group.unwrap_or(fallback_group);

        let mut folder_order: Vec<(String, String)> = Vec::new();
        let mut folders_map: HashMap<(String, String), (String, String, Vec<String>, HashSet<String>)> =
            HashMap::new();

        for tf in &vgroup.table_folders {
            let Some(ref cand_conn) = tf.connection_name else {
                continue;
            };
            if match_connection_name_rank(cand_conn, tf.server_kind.as_deref(), lookup_name, &conn.kind)
                .is_none()
            {
                continue;
            }
            let db = tf.database.trim();
            let fname = tf.folder_name.trim();
            if db.is_empty() || fname.is_empty() {
                continue;
            }
            let key = (db.to_lowercase(), fname.to_lowercase());
            let entry_slot = folders_map.entry(key.clone()).or_insert_with(|| {
                folder_order.push(key);
                (db.to_string(), fname.to_string(), Vec::new(), HashSet::new())
            });
            for table in &tf.table_names {
                let tname = table.trim();
                if !tname.is_empty() && entry_slot.3.insert(tname.to_string()) {
                    entry_slot.2.push(tname.to_string());
                }
            }
        }

        conn.table_folders = folder_order
            .into_iter()
            .filter_map(|key| {
                let (database, name, table_names, _) = folders_map.remove(&key)?;
                if table_names.is_empty() {
                    None
                } else {
                    Some(NavicatImportedTableFolder {
                        database,
                        name,
                        table_names,
                    })
                }
            })
            .collect();

        if conn.kind == "mysql" && total_queries < MAX_SQL_QUERIES_TOTAL {
            if let Some(queries) = queries_by_index.get(entry_index) {
                let remaining = MAX_SQL_QUERIES_TOTAL - total_queries;
                let taken: Vec<NavicatImportedSqlQuery> =
                    queries.iter().take(remaining).cloned().collect();
                total_queries += taken.len();
                conn.sql_queries = taken;
            }
        }
    }

    let present_groups: HashSet<String> = indexed_connections
        .iter()
        .map(|(_, c)| c.group_name.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let canonical_by_lower: HashMap<String, String> = indexed_connections
        .iter()
        .filter_map(|(_, c)| {
            let trimmed = c.group_name.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some((trimmed.to_lowercase(), trimmed.to_string()))
            }
        })
        .collect();

    let mut group_order = Vec::new();
    let mut seen_order = HashSet::new();
    for g in &vgroup.group_order {
        let lower = g.trim().to_lowercase();
        if present_groups.contains(&lower) {
            let canonical = canonical_by_lower.get(&lower).map(String::as_str).unwrap_or(g);
            push_unique_group_order(&mut group_order, &mut seen_order, canonical);
        }
    }
    for (_, conn) in indexed_connections.iter() {
        if !conn.group_name.is_empty() {
            push_unique_group_order(&mut group_order, &mut seen_order, &conn.group_name);
        }
    }
    group_order
}

fn parse_navicat_entry(entry: &RawNavicatEntry, index: usize) -> Option<NavicatImportedConnection> {
    match entry.kind.as_str() {
        "mysql" => parse_mysql_entry(entry, index),
        "mongodb" => parse_mongodb_entry(entry, index),
        _ => None,
    }
}

fn sort_imported_connections(connections: &mut [NavicatImportedConnection]) {
    connections.sort_by(|left, right| {
        let kind_rank = |kind: &str| match kind {
            "mysql" => 0u8,
            "mongodb" => 1u8,
            _ => 2u8,
        };
        kind_rank(&left.kind)
            .cmp(&kind_rank(&right.kind))
            .then_with(|| compare_sort_values(&left.name, &right.name))
            .then_with(|| left.host.cmp(&right.host))
            .then_with(|| left.port.cmp(&right.port))
    });
}

fn ncx_cipher_preference(version: Option<&str>) -> CipherPreference {
    let Some(ver) = version.map(str::trim).filter(|v| !v.is_empty()) else {
        return CipherPreference::AesFirst;
    };
    let mut parts = ver.split('.');
    let major = parts.next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(1);
    let minor = parts.next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(2);
    if major < 1 || (major == 1 && minor < 2) {
        CipherPreference::BlowfishFirst
    } else {
        CipherPreference::AesFirst
    }
}

fn ncx_node_group_label(node: roxmltree::Node<'_, '_>) -> Option<String> {
    ["Name", "GroupName", "VGroupName", "Title"]
        .into_iter()
        .find_map(|attr_name| {
            node.attributes()
                .find(|a| a.name().eq_ignore_ascii_case(attr_name))
                .map(|a| a.value().trim().to_string())
                .filter(|v| !v.is_empty())
        })
}

fn collect_ncx_vgroup_node(
    node: roxmltree::Node<'_, '_>,
    folder_path: &[String],
    inherited_server: Option<&str>,
    inherited_kind: Option<&str>,
    inherited_db: Option<&str>,
    out: &mut ParsedVGroupData,
    seen_order: &mut HashSet<String>,
) {
    let tag = node.tag_name().name();
    let attr = |names: &[&str]| -> Option<String> {
        for name in names {
            if let Some(val) = node.attributes().find(|a| a.name().eq_ignore_ascii_case(name)) {
                let trimmed = val.value().trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
        None
    };

    let next_server = attr(&["ServerName", "ConnName", "ConnectionName", "Server"]).or_else(|| inherited_server.map(str::to_string));
    let next_kind = attr(&["ServerType", "ConnType", "Type"])
        .and_then(|s| normalize_navicat_server_kind(&s).map(str::to_string))
        .or_else(|| inherited_kind.map(str::to_string));
    let next_db = attr(&["DBName", "Database", "DatabaseName", "SchemaName", "Schema"]).or_else(|| inherited_db.map(str::to_string));

    if tag.eq_ignore_ascii_case("VGroup") || tag.eq_ignore_ascii_case("Group") || tag.eq_ignore_ascii_case("Folder") {
        let mut next_path = folder_path.to_vec();
        if let Some(label) = ncx_node_group_label(node) {
            next_path.push(label);
        }
        let vgroup_type = attr(&["VGroupType", "GroupType", "Type"]).map(|s| s.to_ascii_uppercase());
        if matches!(vgroup_type.as_deref(), Some("CONNECTION") | Some("SERVER") | None) && next_db.is_none() {
            let flat = flatten_navicat_folder_path(&next_path, MAX_NAVICAT_FOLDER_NAME_CHARS);
            if !flat.is_empty() {
                push_unique_group_order(&mut out.group_order, seen_order, &flat);
            }
        }
        for child in node.children().filter(|c| c.is_element()) {
            collect_ncx_vgroup_node(
                child,
                &next_path,
                next_server.as_deref(),
                next_kind.as_deref(),
                next_db.as_deref(),
                out,
                seen_order,
            );
        }
        return;
    }

    if tag.eq_ignore_ascii_case("VGroups") || tag.eq_ignore_ascii_case("Groups") {
        for child in node.children().filter(|c| c.is_element()) {
            collect_ncx_vgroup_node(
                child,
                folder_path,
                next_server.as_deref(),
                next_kind.as_deref(),
                next_db.as_deref(),
                out,
                seen_order,
            );
        }
        return;
    }

    if folder_path.is_empty() {
        return;
    }

    let flat_group = flatten_navicat_folder_path(folder_path, MAX_NAVICAT_FOLDER_NAME_CHARS);
    if flat_group.is_empty() {
        return;
    }

    let item_name = attr(&["ConnectionName", "Name", "TableName", "Table", "ObjectName"]);
    let Some(name) = item_name else {
        return;
    };

    let item_type = attr(&["Type", "ObjectType"]).map(|s| s.to_ascii_uppercase());
    if tag.eq_ignore_ascii_case("Table") || matches!(item_type.as_deref(), Some("TABLE" | "COLLECTION")) {
        if let Some(db) = next_db {
            out.table_folders.push(ParsedTableFolderMembership {
                connection_name: next_server,
                server_kind: next_kind,
                database: db,
                folder_name: flat_group,
                table_names: vec![name],
            });
        }
    } else if tag.eq_ignore_ascii_case("Connection")
        || matches!(item_type.as_deref(), Some("CONNECTION" | "SERVER"))
        || next_db.is_none()
    {
        push_unique_group_order(&mut out.group_order, seen_order, &flat_group);
        out.connection_groups.push(ParsedConnectionGroupMembership {
            connection_name: name,
            server_kind: next_kind,
            group_name: flat_group,
        });
    }
}

pub fn parse_navicat_ncx_xml(xml: &str) -> Result<NavicatScanResult, String> {
    let cleaned = xml.trim_start_matches('\u{feff}');
    let doc = roxmltree::Document::parse(cleaned)
        .map_err(|error| format!("Navicat 导出文件 (.ncx) 格式无效: {error}"))?;

    let root = doc.root_element();
    let preference = ncx_cipher_preference(root.attribute("Ver").or_else(|| root.attribute("ver")));

    let mut raw_entries = Vec::new();
    let mut skipped_unsupported = 0usize;
    let mut vgroup = ParsedVGroupData::default();
    let mut seen_order = HashSet::new();

    for node in doc.descendants().filter(|n| {
        n.is_element()
            && (n.tag_name().name().eq_ignore_ascii_case("VGroups")
                || n.tag_name().name().eq_ignore_ascii_case("Groups"))
    }) {
        collect_ncx_vgroup_node(node, &[], None, None, None, &mut vgroup, &mut seen_order);
    }

    for node in doc.descendants().filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("Connection")) {
        let mut values = HashMap::new();
        for attr in node.attributes() {
            values.insert(attr.name().to_ascii_lowercase(), attr.value().to_string());
        }

        let conn_type = first_non_empty(&values, &["conntype", "type"]).to_ascii_uppercase();
        let (kind, source_label) = match conn_type.as_str() {
            "MYSQL" | "CTMYSQL" => ("mysql", "MySQL"),
            "MARIADB" | "CTMARIADB" => ("mysql", "MariaDB"),
            "MONGO" | "MONGODB" | "CTMONGO" | "CTMONGODB" => ("mongodb", "MongoDB"),
            _ => {
                skipped_unsupported += 1;
                continue;
            }
        };

        let mut ancestor_segments: Vec<String> = node
            .ancestors()
            .skip(1)
            .filter(|anc| {
                anc.is_element()
                    && matches!(
                        anc.tag_name().name().to_ascii_lowercase().as_str(),
                        "group" | "vgroup" | "folder"
                    )
            })
            .filter_map(ncx_node_group_label)
            .collect();
        ancestor_segments.reverse();

        let direct_group = first_non_empty(&values, &["group", "groupname", "vgroup", "folder", "path"]);
        if !direct_group.is_empty() {
            ancestor_segments.push(direct_group);
        }
        let flattened_group = flatten_navicat_folder_path(&ancestor_segments, MAX_NAVICAT_FOLDER_NAME_CHARS);
        if !flattened_group.is_empty() {
            values.insert("group".to_string(), flattened_group.clone());
            push_unique_group_order(&mut vgroup.group_order, &mut seen_order, &flattened_group);
        }

        let name = first_non_empty(&values, &["connectionname", "name"]);
        raw_entries.push(RawNavicatEntry {
            name,
            kind: kind.to_string(),
            source: "ncx".to_string(),
            source_label: source_label.to_string(),
            values,
            cipher_preference: preference,
        });
    }

    let mut indexed_connections: Vec<(usize, NavicatImportedConnection)> = raw_entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| parse_navicat_entry(entry, index).map(|conn| (index, conn)))
        .collect();
    let empty_queries = HashMap::new();
    let group_order = attach_navicat_metadata(
        &raw_entries,
        &mut indexed_connections,
        &vgroup,
        &empty_queries,
    );
    let mut connections: Vec<NavicatImportedConnection> =
        indexed_connections.into_iter().map(|(_, conn)| conn).collect();
    sort_imported_connections(&mut connections);

    Ok(NavicatScanResult {
        supported: true,
        platform: current_platform_name().to_string(),
        source: "ncx".to_string(),
        connections,
        skipped_unsupported,
        notice: String::new(),
        group_order,
    })
}

#[cfg(target_os = "windows")]
fn expand_windows_env_vars(raw: &str) -> String {
    let mut out = raw.trim().to_string();
    for var in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "HOMEDRIVE", "HOMEPATH"] {
        if let Ok(val) = std::env::var(var) {
            let needle = format!("%{var}%");
            if let Some(pos) = out.to_ascii_uppercase().find(&needle) {
                let mut replaced = String::with_capacity(out.len() + val.len());
                replaced.push_str(&out[..pos]);
                replaced.push_str(&val);
                replaced.push_str(&out[pos + needle.len()..]);
                out = replaced;
            }
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn discover_windows_documents_dir(hkcu: &winreg::RegKey) -> Option<PathBuf> {
    use winreg::enums::KEY_READ;
    for subkey in [
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders",
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Shell Folders",
    ] {
        if let Ok(key) = hkcu.open_subkey_with_flags(subkey, KEY_READ) {
            if let Ok(raw) = key.get_value::<String, _>("Personal") {
                let expanded = expand_windows_env_vars(&raw);
                if !expanded.is_empty() {
                    let candidate = PathBuf::from(expanded);
                    if is_non_symlink_dir(&candidate) {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    std::env::var("USERPROFILE")
        .ok()
        .map(|p| PathBuf::from(p).join("Documents"))
        .filter(|p| is_non_symlink_dir(p))
}

#[cfg(target_os = "windows")]
fn collect_windows_vgroup_paths(
    hkcu: &winreg::RegKey,
    documents_dir: Option<&Path>,
    raw_entries: &[RawNavicatEntry],
) -> Vec<PathBuf> {
    use winreg::enums::{KEY_READ, REG_EXPAND_SZ, REG_SZ};
    use winreg::types::FromRegValue;

    let mut candidate_dirs: Vec<PathBuf> = Vec::new();
    let reg_roots = [
        "Software\\PremiumSoft\\NavicatPremium",
        "Software\\PremiumSoft\\Navicat",
        "Software\\PremiumSoft\\NavicatMARIADB",
        "Software\\PremiumSoft\\NavicatMONGODB",
    ];
    for root_path in reg_roots {
        for sub in [root_path.to_string(), format!("{root_path}\\General")] {
            if let Ok(key) = hkcu.open_subkey_with_flags(&sub, KEY_READ) {
                for (val_name, reg_val) in key.enum_values().flatten() {
                    let lower = val_name.to_ascii_lowercase();
                    if !(lower.contains("profile") || lower.contains("settings")) {
                        continue;
                    }
                    if matches!(reg_val.vtype, REG_SZ | REG_EXPAND_SZ) {
                        if let Ok(raw) = String::from_reg_value(&reg_val) {
                            let expanded = expand_windows_env_vars(raw.trim_end_matches('\0'));
                            if !expanded.is_empty() {
                                candidate_dirs.push(PathBuf::from(expanded));
                            }
                        }
                    }
                }
            }
        }
    }

    for entry in raw_entries {
        let settings_path = first_non_empty(&entry.values, &["settingssavepath", "settingslocation"]);
        if !settings_path.is_empty() {
            let expanded = PathBuf::from(expand_windows_env_vars(&settings_path));
            if let Some(parent1) = expanded.parent() {
                candidate_dirs.push(parent1.join("profiles"));
                candidate_dirs.push(parent1.join("Profiles"));
                if let Some(parent2) = parent1.parent() {
                    candidate_dirs.push(parent2.join("profiles"));
                    candidate_dirs.push(parent2.join("Profiles"));
                }
            }
        }
    }

    if let Some(docs) = documents_dir {
        let navicat_docs = docs.join("Navicat");
        for sub in ["Premium", "MySQL", "MariaDB", "MongoDB"] {
            candidate_dirs.push(navicat_docs.join(sub).join("profiles"));
        }
        if is_non_symlink_dir(&navicat_docs) {
            if let Ok(entries) = std::fs::read_dir(&navicat_docs) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if is_non_symlink_dir(&p) {
                        candidate_dirs.push(p.join("profiles"));
                        candidate_dirs.push(p.join("Profiles"));
                    }
                }
            }
        }
    }

    for env_var in ["APPDATA", "LOCALAPPDATA"] {
        if let Ok(base) = std::env::var(env_var) {
            let cyber_root = PathBuf::from(base).join("PremiumSoft CyberTech");
            for base_dir in [cyber_root.clone(), cyber_root.join("Navicat CC")] {
                if is_non_symlink_dir(&base_dir) {
                    if let Ok(entries) = std::fs::read_dir(&base_dir) {
                        for entry in entries.flatten() {
                            let p = entry.path();
                            if is_non_symlink_dir(&p) {
                                candidate_dirs.push(p.join("Profiles"));
                                candidate_dirs.push(p.join("profiles"));
                            }
                        }
                    }
                }
            }
        }
    }

    let mut seen_paths = HashSet::new();
    let mut files_with_mtime: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for dir in candidate_dirs {
        for candidate in [
            dir.join("vgroup.json"),
            dir.join("profiles").join("vgroup.json"),
            dir.join("Profiles").join("vgroup.json"),
        ] {
            if !is_regular_non_symlink_file(&candidate, MAX_VGROUP_FILE_BYTES) {
                continue;
            }
            let norm = candidate.to_string_lossy().to_lowercase();
            if seen_paths.insert(norm) {
                let mtime = std::fs::metadata(&candidate)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                files_with_mtime.push((mtime, candidate));
            }
        }
    }

    files_with_mtime.sort_by(|a, b| b.0.cmp(&a.0));
    files_with_mtime.into_iter().map(|(_, path)| path).collect()
}

#[cfg(target_os = "windows")]
fn read_windows_registry_connections() -> Result<NavicatScanResult, String> {
    use std::io::ErrorKind;
    use winreg::enums::*;
    use winreg::types::FromRegValue;
    use winreg::RegKey;

    const SUPPORTED_HIVES: &[(&str, &str, &str)] = &[
        ("Software\\PremiumSoft\\Navicat\\Servers", "mysql", "MySQL"),
        (
            "Software\\PremiumSoft\\NavicatMARIADB\\Servers",
            "mysql",
            "MariaDB",
        ),
        (
            "Software\\PremiumSoft\\NavicatMONGODB\\Servers",
            "mongodb",
            "MongoDB",
        ),
    ];

    const UNSUPPORTED_HIVES: &[&str] = &[
        "Software\\PremiumSoft\\NavicatPG\\Servers",
        "Software\\PremiumSoft\\NavicatOra\\Servers",
        "Software\\PremiumSoft\\NavicatMSSQL\\Servers",
        "Software\\PremiumSoft\\NavicatSQLite\\Servers",
        "Software\\PremiumSoft\\NavicatREDIS\\Servers",
        "Software\\PremiumSoft\\NavicatSNOWFLAKE\\Servers",
    ];

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let mut raw_entries = Vec::new();
    let mut skipped_unsupported = 0usize;

    for &(subkey_path, kind, source_label) in SUPPORTED_HIVES {
        let servers_key = match hkcu.open_subkey_with_flags(subkey_path, KEY_READ) {
            Ok(key) => key,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(_) => continue,
        };

        for server_name in servers_key.enum_keys().flatten() {
            let Ok(server_key) = servers_key.open_subkey_with_flags(&server_name, KEY_READ) else {
                continue;
            };
            let mut values = HashMap::new();
            for (val_name, reg_val) in server_key.enum_values().flatten() {
                let parsed = match reg_val.vtype {
                    REG_SZ | REG_EXPAND_SZ => String::from_reg_value(&reg_val)
                        .ok()
                        .map(|s| s.trim_end_matches('\0').to_string()),
                    REG_DWORD => u32::from_reg_value(&reg_val).ok().map(|n| n.to_string()),
                    REG_QWORD => u64::from_reg_value(&reg_val).ok().map(|n| n.to_string()),
                    _ => None,
                };
                if let Some(text) = parsed {
                    values.insert(val_name.to_ascii_lowercase(), text);
                }
            }
            raw_entries.push(RawNavicatEntry {
                name: server_name,
                kind: kind.to_string(),
                source: "registry".to_string(),
                source_label: source_label.to_string(),
                values,
                cipher_preference: CipherPreference::BlowfishFirst,
            });
        }
    }

    for &subkey_path in UNSUPPORTED_HIVES {
        if let Ok(servers_key) = hkcu.open_subkey_with_flags(subkey_path, KEY_READ) {
            skipped_unsupported += servers_key.enum_keys().filter_map(Result::ok).count();
        }
    }

    let documents_dir = discover_windows_documents_dir(&hkcu);
    let mut vgroup = ParsedVGroupData::default();
    for vgroup_path in collect_windows_vgroup_paths(&hkcu, documents_dir.as_deref(), &raw_entries) {
        read_vgroup_file_into(&vgroup_path, None, &mut vgroup);
    }

    let mut queries_by_index: HashMap<usize, Vec<NavicatImportedSqlQuery>> = HashMap::new();
    for (index, entry) in raw_entries.iter().enumerate() {
        let mut server_dirs = Vec::new();
        let explicit_dir = first_non_empty(&entry.values, &["settingssavepath", "settingslocation"]);
        if !explicit_dir.is_empty() {
            server_dirs.push(PathBuf::from(expand_windows_env_vars(&explicit_dir)));
        }
        if let Some(docs) = documents_dir.as_deref() {
            let navicat_docs = docs.join("Navicat");
            let preferred_subdirs: &[&str] = if entry.kind == "mongodb" {
                &["MongoDB", "Premium"]
            } else if entry.source_label == "MariaDB" {
                &["MariaDB", "Premium", "MySQL"]
            } else {
                &["MySQL", "Premium", "MariaDB"]
            };
            for sub in preferred_subdirs {
                server_dirs.push(navicat_docs.join(sub).join("servers").join(&entry.name));
            }
        }
        let mut seen_dirs = HashSet::new();
        let mut conn_queries = Vec::new();
        for dir in server_dirs {
            let norm = dir.to_string_lossy().to_lowercase();
            if seen_dirs.insert(norm) && is_non_symlink_dir(&dir) {
                scan_navicat_server_dir(&dir, &entry.name, &entry.kind, &mut vgroup, &mut conn_queries);
            }
        }
        if !conn_queries.is_empty() {
            queries_by_index.insert(index, conn_queries);
        }
    }

    let mut indexed_connections: Vec<(usize, NavicatImportedConnection)> = raw_entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| parse_navicat_entry(entry, index).map(|conn| (index, conn)))
        .collect();
    let group_order = attach_navicat_metadata(
        &raw_entries,
        &mut indexed_connections,
        &vgroup,
        &queries_by_index,
    );
    let mut connections: Vec<NavicatImportedConnection> =
        indexed_connections.into_iter().map(|(_, conn)| conn).collect();
    sort_imported_connections(&mut connections);

    Ok(NavicatScanResult {
        supported: true,
        platform: "windows".to_string(),
        source: "registry".to_string(),
        connections,
        skipped_unsupported,
        notice: String::new(),
        group_order,
    })
}

#[cfg(not(target_os = "windows"))]
fn read_windows_registry_connections() -> Result<NavicatScanResult, String> {
    Ok(NavicatScanResult {
        supported: false,
        platform: current_platform_name().to_string(),
        source: "registry".to_string(),
        connections: Vec::new(),
        skipped_unsupported: 0,
        notice: String::new(),
        group_order: Vec::new(),
    })
}

#[tauri::command]
pub async fn scan_navicat_connections() -> Result<NavicatScanResult, String> {
    tokio::task::spawn_blocking(read_windows_registry_connections)
        .await
        .map_err(|error| format!("扫描 Navicat 连接失败: {error}"))?
}

#[tauri::command]
pub async fn import_navicat_ncx_file(
    path: Option<String>,
    content: Option<String>,
) -> Result<Option<NavicatScanResult>, String> {
    if let Some(xml) = content {
        return parse_navicat_ncx_xml(&xml).map(Some);
    }

    let chosen_path = if let Some(explicit) = path.filter(|p| !p.trim().is_empty()) {
        Some(PathBuf::from(explicit))
    } else {
        tokio::task::spawn_blocking(|| {
            rfd::FileDialog::new()
                .add_filter("Navicat Connections (*.ncx)", &["ncx"])
                .pick_file()
        })
        .await
        .map_err(|error| format!("打开文件选择器失败: {error}"))?
    };

    let Some(file_path) = chosen_path else {
        return Ok(None);
    };

    let raw_bytes = tokio::fs::read(&file_path)
        .await
        .map_err(|error| format!("读取 .ncx 文件失败: {error}"))?;
    let xml = String::from_utf8(raw_bytes)
        .map_err(|_| "无法读取 .ncx 文件：请确认为 UTF-8 编码的 Navicat 连接导出文件".to_string())?;
    parse_navicat_ncx_xml(&xml).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(kind: &str, name: &str, pairs: &[(&str, &str)]) -> RawNavicatEntry {
        RawNavicatEntry {
            name: name.to_string(),
            kind: kind.to_string(),
            source: "registry".to_string(),
            source_label: if kind == "mongodb" { "MongoDB" } else { "MySQL" }.to_string(),
            values: pairs
                .iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), (*v).to_string()))
                .collect(),
            cipher_preference: CipherPreference::BlowfishFirst,
        }
    }

    #[test]
    fn parses_windows_registry_mysql_entry_with_blowfish_password_and_warnings() {
        let entry = raw(
            "mysql",
            "线上配置库",
            &[
                ("Host", "192.168.1.223"),
                ("Port", "8306"),
                ("UserName", "root"),
                ("Pwd", "15057D7BA390"),
                ("SavePassword", "1"),
                ("InitialDatabase", "newsg_4cfg"),
                ("UseSSH", "1"),
                ("UseSSL", "1"),
            ],
        );

        let parsed = parse_navicat_entry(&entry, 0).expect("mysql entry");
        assert_eq!(parsed.name, "线上配置库");
        assert_eq!(parsed.kind, "mysql");
        assert_eq!(parsed.host, "192.168.1.223");
        assert_eq!(parsed.port, "8306");
        assert_eq!(parsed.username, "root");
        assert_eq!(parsed.password, "123456");
        assert_eq!(parsed.database, "newsg_4cfg");
        assert_eq!(parsed.password_status, "decrypted");
        assert_eq!(parsed.warnings, vec!["ssh_tunnel", "ssl_enabled"]);
    }

    #[test]
    fn parses_mongodb_host_port_with_auth_source_and_replica_set_into_url() {
        let entry = raw(
            "mongodb",
            "游戏日志 Mongo",
            &[
                ("Host", "10.0.0.8"),
                ("Port", "27018"),
                ("UserName", "admin"),
                ("Pwd", "0EA71F51DD37BFB60CCBA219BE3A"),
                ("AuthDatabase", "admin"),
                ("ReplicaSet", "rs0"),
                ("UseSSL", "1"),
            ],
        );

        let parsed = parse_navicat_entry(&entry, 1).expect("mongodb entry");
        assert_eq!(parsed.kind, "mongodb");
        assert_eq!(parsed.host, "10.0.0.8");
        assert_eq!(parsed.port, "27018");
        assert_eq!(parsed.username, "admin");
        assert_eq!(parsed.password, "This is a test");
        assert_eq!(parsed.password_status, "decrypted");
        assert_eq!(
            parsed.url,
            "mongodb://admin:This%20is%20a%20test@10.0.0.8:27018/?authSource=admin&replicaSet=rs0&tls=true"
        );
    }

    #[test]
    fn mongodb_keeps_only_auth_mechanisms_the_driver_accepts() {
        let entry = |mechanism: &str| {
            raw(
                "mongodb",
                "本地 Mongo",
                &[
                    ("Host", "localhost"),
                    ("Port", "28018"),
                    ("UserName", "admin"),
                    ("AuthDatabase", "admin"),
                    ("AuthMechanism", mechanism),
                ],
            )
        };

        let navicat_label = parse_navicat_entry(&entry("Password"), 0).expect("mongodb entry");
        assert_eq!(navicat_label.url, "mongodb://admin@localhost:28018/?authSource=admin");

        let lowercase = parse_navicat_entry(&entry("scram-sha-256"), 0).expect("mongodb entry");
        assert_eq!(
            lowercase.url,
            "mongodb://admin@localhost:28018/?authSource=admin&authMechanism=SCRAM-SHA-256"
        );
    }

    #[test]
    fn parses_mongodb_uri_mode_and_injects_separate_decrypted_password() {
        let entry = raw(
            "mongodb",
            "Atlas 集群",
            &[
                ("UseURI", "1"),
                ("URI", "mongodb+srv://gameuser@cluster0.example.net/gamedb?authSource=admin"),
                ("Pwd", "15057D7BA390"),
            ],
        );

        let parsed = parse_navicat_entry(&entry, 2).expect("mongodb uri entry");
        assert_eq!(parsed.host, "cluster0.example.net");
        assert_eq!(parsed.port, "27017");
        assert_eq!(parsed.username, "gameuser");
        assert_eq!(parsed.password, "123456");
        assert_eq!(parsed.database, "gamedb");
        assert_eq!(
            parsed.url,
            "mongodb+srv://gameuser:123456@cluster0.example.net/gamedb?authSource=admin"
        );
    }

    #[test]
    fn parses_ncx_v14_mysql_and_mongodb_and_skips_unsupported_engines() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="1.4">
  <Connection ConnectionName="游戏库 10" ConnType="MYSQL" Host="10.0.0.10" Port="3306" UserName="root" Password="833E4ABBC56C89041A9070F043641E3B" SavePassword="true" />
  <Connection ConnectionName="游戏库 2" ConnType="MARIADB" Host="10.0.0.2" Port="3307" UserName="dev" Password="" SavePassword="false" />
  <Connection ConnectionName="活动 Mongo" ConnType="MONGO" Host="10.0.0.20" Port="27017" UserName="" Password="" />
  <Connection ConnectionName="分析 PG" ConnType="PGSQL" Host="10.0.0.30" Port="5432" UserName="pg" />
  <Connection ConnectionName="缓存 Redis" ConnType="REDIS" Host="10.0.0.31" Port="6379" />
</Connections>"#;

        let result = parse_navicat_ncx_xml(xml).expect("parse ncx");
        assert_eq!(result.source, "ncx");
        assert_eq!(result.skipped_unsupported, 2);
        assert_eq!(result.connections.len(), 3);

        // Natural sort keeps 游戏库 2 before 游戏库 10, MySQL before MongoDB
        assert_eq!(result.connections[0].name, "游戏库 2");
        assert_eq!(result.connections[0].source_label, "MariaDB");
        assert_eq!(result.connections[0].password_status, "missing");

        assert_eq!(result.connections[1].name, "游戏库 10");
        assert_eq!(result.connections[1].password, "123456");
        assert_eq!(result.connections[1].password_status, "decrypted");

        assert_eq!(result.connections[2].name, "活动 Mongo");
        assert_eq!(result.connections[2].kind, "mongodb");
        assert_eq!(result.connections[2].password_status, "empty");
    }

    #[test]
    fn parses_ncx_v11_blowfish_passwords() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="1.1">
  <Connection ConnectionName="Legacy" ConnType="MYSQL" Host="127.0.0.1" Port="3306" UserName="root" Password="15057D7BA390" SavePassword="true" />
</Connections>"#;

        let result = parse_navicat_ncx_xml(xml).expect("parse v1.1 ncx");
        assert_eq!(result.connections.len(), 1);
        assert_eq!(result.connections[0].password, "123456");
        assert_eq!(result.connections[0].password_status, "decrypted");
    }

    #[test]
    fn parses_vgroup_json_flat_and_nested_connection_groups_with_truncation_and_kind_disambiguation() {
        let json = r#"\u{feff}[
          {
            "vgroup_name": "生产/华东",
            "vgroup_type": "CONNECTION",
            "items": [
              { "name": "4区配置库", "type": "CONNECTION", "server_type": "MYSQL" }
            ]
          },
          {
            "vgroup_name": "日志平台",
            "vgroup_type": "CONNECTION",
            "items": [
              {
                "vgroup_name": "超长嵌套分组名称一二三四五六七八九十零一二三四五六七八九十零一二三四五六七八九十",
                "items": [
                  { "name": "同名称连接", "type": "CONNECTION", "server_type": "MONGODB" }
                ]
              }
            ]
          },
          {
            "vgroup_name": "测试组",
            "vgroup_type": "CONNECTION",
            "items": [
              { "name": "同名称连接", "type": "CONNECTION", "server_type": "MYSQL" }
            ]
          }
        ]"#;
        let json = json.strip_prefix("\\u{feff}").unwrap();
        let parsed = parse_navicat_vgroup_json(&format!("\u{feff}{json}"), None);

        let raw_entries = vec![
            raw("mysql", "4区配置库", &[("Host", "10.0.0.1")]),
            raw("mysql", "同名称连接", &[("Host", "10.0.0.2")]),
            raw("mongodb", "同名称连接", &[("Host", "10.0.0.3")]),
        ];
        let mut indexed: Vec<(usize, NavicatImportedConnection)> = raw_entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| parse_navicat_entry(e, i).map(|c| (i, c)))
            .collect();
        let order = attach_navicat_metadata(&raw_entries, &mut indexed, &parsed, &HashMap::new());

        assert_eq!(indexed[0].1.group_name, "生产 / 华东");
        assert_eq!(indexed[1].1.group_name, "测试组");
        assert!(indexed[2].1.group_name.starts_with("日志平台 / "));
        assert_eq!(indexed[2].1.group_name.chars().count(), MAX_NAVICAT_FOLDER_NAME_CHARS);
        assert_eq!(order.len(), 3);
        assert_eq!(order[0], "生产 / 华东");
        assert_eq!(order[2], "测试组");
    }

    #[test]
    fn parses_vgroup_json_global_and_scoped_table_folders() {
        let global_json = r#"[
          {
            "vgroup_name": "核心表",
            "vgroup_type": "TABLE",
            "server_name": "4区配置库",
            "server_type": "MYSQL",
            "db_name": "newsg_4cfg",
            "items": [
              {
                "vgroup_name": "英雄",
                "items": [
                  { "name": "heroprop", "type": "TABLE" },
                  "skillprop"
                ]
              }
            ]
          }
        ]"#;
        let mut vgroup = parse_navicat_vgroup_json(global_json, None);

        let scoped_json = r#"[
          {
            "vgroup_name": "活动/运营",
            "vgroup_type": "TABLE",
            "items": ["activityprop", "heroprop"]
          }
        ]"#;
        let scoped = parse_navicat_vgroup_json(
            scoped_json,
            Some(&VGroupScopeHint {
                server_name: Some("4区配置库".into()),
                server_kind: Some("mysql".into()),
                database: Some("newsg_4cfg".into()),
            }),
        );
        merge_vgroup_data(&mut vgroup, scoped);

        let raw_entries = vec![raw("mysql", "4区配置库", &[("Host", "10.0.0.1")])];
        let mut indexed: Vec<(usize, NavicatImportedConnection)> = raw_entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| parse_navicat_entry(e, i).map(|c| (i, c)))
            .collect();
        attach_navicat_metadata(&raw_entries, &mut indexed, &vgroup, &HashMap::new());

        assert_eq!(indexed[0].1.table_folders.len(), 2);
        assert_eq!(indexed[0].1.table_folders[0].database, "newsg_4cfg");
        assert_eq!(indexed[0].1.table_folders[0].name, "核心表 / 英雄");
        assert_eq!(
            indexed[0].1.table_folders[0].table_names,
            vec!["heroprop", "skillprop"]
        );
        assert_eq!(indexed[0].1.table_folders[1].name, "活动 / 运营");
        assert_eq!(
            indexed[0].1.table_folders[1].table_names,
            vec!["activityprop", "heroprop"]
        );
    }

    #[test]
    fn scans_local_server_dir_for_table_vgroup_and_mysql_sql_queries_only() {
        let base = std::env::temp_dir().join(format!(
            "blackcat_navicat_scan_test_{}",
            uuid::Uuid::new_v4()
        ));
        let db_dir = base.join("newsg_4cfg");
        std::fs::create_dir_all(&db_dir).expect("create temp dir");

        std::fs::write(
            db_dir.join("vgroup.json"),
            r#"[{"vgroup_name":"常用","vgroup_type":"TABLE","items":["heroprop"]}]"#,
        )
        .expect("write vgroup");
        std::fs::write(
            db_dir.join("查询英雄.sql"),
            "\u{feff}SELECT * FROM heroprop LIMIT 10;",
        )
        .expect("write db sql");
        std::fs::write(base.join("全局脚本.SQL"), "SHOW DATABASES;").expect("write root sql");

        let mut mysql_vgroup = ParsedVGroupData::default();
        let mut mysql_queries = Vec::new();
        scan_navicat_server_dir(&base, "4区配置库", "mysql", &mut mysql_vgroup, &mut mysql_queries);
        assert_eq!(mysql_vgroup.table_folders.len(), 1);
        assert_eq!(mysql_vgroup.table_folders[0].database, "newsg_4cfg");
        assert_eq!(mysql_queries.len(), 2);
        assert_eq!(mysql_queries[0].database, "");
        assert_eq!(mysql_queries[0].title, "全局脚本");
        assert_eq!(mysql_queries[1].database, "newsg_4cfg");
        assert_eq!(mysql_queries[1].title, "查询英雄");
        assert_eq!(mysql_queries[1].sql, "SELECT * FROM heroprop LIMIT 10;");

        let mut mongo_vgroup = ParsedVGroupData::default();
        let mut mongo_queries = Vec::new();
        scan_navicat_server_dir(&base, "日志Mongo", "mongodb", &mut mongo_vgroup, &mut mongo_queries);
        assert_eq!(mongo_vgroup.table_folders.len(), 1);
        assert!(mongo_queries.is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_ncx_groups_from_attributes_ancestors_and_vgroups_block() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="1.4">
  <Group Name="项目A">
    <Folder Name="正式服">
      <Connection ConnectionName="主库" ConnType="MYSQL" Host="10.0.0.1" Port="3306" UserName="root" />
    </Folder>
  </Group>
  <Connection ConnectionName="测试库" ConnType="MYSQL" Host="10.0.0.2" Port="3306" UserName="root" Group="研发\测试" />
  <Connection ConnectionName="日志库" ConnType="MONGO" Host="10.0.0.3" Port="27017" />
  <VGroups>
    <VGroup Name="大数据" VGroupType="CONNECTION">
      <Connection ConnectionName="日志库" ServerType="MONGODB" />
    </VGroup>
  </VGroups>
</Connections>"#;

        let result = parse_navicat_ncx_xml(xml).expect("parse ncx with groups");
        let by_name: HashMap<String, &NavicatImportedConnection> = result
            .connections
            .iter()
            .map(|c| (c.name.clone(), c))
            .collect();

        assert_eq!(by_name["主库"].group_name, "项目A / 正式服");
        assert_eq!(by_name["测试库"].group_name, "研发 / 测试");
        assert_eq!(by_name["日志库"].group_name, "大数据");
        assert_eq!(
            result.group_order,
            vec!["大数据", "项目A / 正式服", "研发 / 测试"]
        );
    }

    #[test]
    fn ignores_malformed_vgroup_json_without_failing() {
        let parsed = parse_navicat_vgroup_json("{ not valid json", None);
        assert!(parsed.group_order.is_empty());
        assert!(parsed.connection_groups.is_empty());
        assert!(parsed.table_folders.is_empty());
    }
}
