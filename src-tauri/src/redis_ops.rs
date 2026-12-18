//! Native Redis workspace engine for Blackcat (Single & Cluster with NAT rewrite).

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap, HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::future::join_all;
use redis::{aio::MultiplexedConnection, cmd, Cmd, ConnectionAddr, ConnectionInfo, RedisConnectionInfo, Value};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use tauri::{AppHandle, Emitter, State};
use tokio::{
    sync::Mutex,
    time::{sleep, timeout},
};

use crate::types::{AppState, DatabaseKind, OpsConnectionOptions};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CMD_TIMEOUT: Duration = Duration::from_secs(12);
const PING_HEALTH_TIMEOUT: Duration = Duration::from_secs(3);
const SLOW_LINK_THRESHOLD: Duration = Duration::from_millis(5000);
const LARGE_KEY_BYTES_THRESHOLD: i64 = 2 * 1024 * 1024;
const PREVIEW_STRING_BYTES: usize = 4096;
const PREVIEW_COLLECTION_COUNT: usize = 50;
const FULL_STREAM_MAX_COUNT: usize = 500;
const INTERACTIVE_SCAN_BATCH_SIZE: usize = 1000;
const INTERACTIVE_SCAN_MAX_ITERATIONS: usize = 10_000;
const INTERACTIVE_SCAN_TIME_BUDGET: Duration = Duration::from_secs(20);
const MEMORY_ANALYZE_BATCH_SIZE: usize = 500;
const MEMORY_ANALYZE_MAX_KEYS_PER_NODE: usize = 200_000;
const REDIS_MEMORY_PROGRESS_EVENT: &str = "redis-memory-progress";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedisMode {
    Cluster,
    Single,
}

impl RedisMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cluster => "cluster",
            Self::Single => "single",
        }
    }

    pub fn from_option(value: Option<&str>) -> Self {
        match value.map(str::trim).unwrap_or("").to_ascii_lowercase().as_str() {
            "single" => Self::Single,
            _ => Self::Cluster,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RedisConnectionConfig {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tls: bool,
    pub db: i64,
    pub mode: RedisMode,
}

impl RedisConnectionConfig {
    pub fn from_url_and_options(
        raw_url: &str,
        options: Option<&OpsConnectionOptions>,
    ) -> Result<Self, String> {
        let parsed = Url::parse(raw_url.trim())
            .map_err(|e| format!("Redis 连接地址无效: {e}"))?;
        let tls = parsed.scheme().eq_ignore_ascii_case("rediss");
        let host = parsed
            .host_str()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .ok_or_else(|| "Redis 主机地址不能为空".to_string())?
            .to_string();
        let port = parsed.port().unwrap_or(6379);
        let username = if parsed.username().is_empty() {
            None
        } else {
            Some(decode_percent_component(parsed.username()))
        };
        let password = parsed.password().map(decode_percent_component).filter(|p| !p.is_empty());
        let db = parsed
            .path()
            .trim_start_matches('/')
            .split('/')
            .next()
            .and_then(|segment| {
                if segment.is_empty() {
                    None
                } else {
                    segment.parse::<i64>().ok()
                }
            })
            .unwrap_or(0);
        let mode = RedisMode::from_option(
            options.and_then(|o| o.redis_mode.as_deref()),
        );
        Ok(Self {
            host,
            port,
            username,
            password,
            tls,
            db,
            mode,
        })
    }

    fn connection_info(&self, host: &str, port: u16) -> ConnectionInfo {
        let addr = if self.tls {
            ConnectionAddr::TcpTls {
                host: host.to_string(),
                port,
                insecure: true,
                tls_params: None,
            }
        } else {
            ConnectionAddr::Tcp(host.to_string(), port)
        };
        ConnectionInfo {
            addr,
            redis: RedisConnectionInfo {
                db: if self.mode == RedisMode::Single { self.db } else { 0 },
                username: self.username.clone(),
                password: self.password.clone(),
                ..Default::default()
            },
        }
    }
}

pub fn describe_url(raw_url: &str) -> Result<(String, u16, String), String> {
    let parsed = Url::parse(raw_url.trim())
        .map_err(|e| format!("Redis 连接地址无效: {e}"))?;
    let host = parsed
        .host_str()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "Redis 主机地址不能为空".to_string())?
        .to_string();
    let port = parsed.port().unwrap_or(6379);
    let username = if parsed.username().is_empty() {
        String::new()
    } else {
        decode_percent_component(parsed.username())
    };
    Ok((host, port, username))
}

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

#[derive(Debug, Clone)]
struct RedisNodeEntry {
    connect_host: String,
    connect_port: u16,
    display_addr: String,
    slots: Vec<(u16, u16)>,
    conn: MultiplexedConnection,
}

#[derive(Debug)]
pub(crate) struct ActiveRedisSession {
    config: RedisConnectionConfig,
    nodes: Vec<RedisNodeEntry>,
    nat_host_map: HashMap<String, String>,
    slow_link: bool,
    warnings: Vec<String>,
}

#[derive(Default)]
pub struct RedisManager {
    sessions: Mutex<HashMap<String, Arc<Mutex<ActiveRedisSession>>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisConnectSummary {
    pub connected: bool,
    pub mode: String,
    pub nodes: Vec<String>,
    pub slow_link: bool,
    pub warnings: Vec<String>,
    pub used_memory_human: String,
    pub total_keys: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisKeyspaceItem {
    pub node: String,
    pub db: String,
    pub keys: u64,
    pub expires: u64,
    pub avg_ttl: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisServerStatus {
    pub connected: bool,
    pub mode: String,
    pub nodes: Vec<String>,
    pub warnings: Vec<String>,
    pub info: BTreeMap<String, String>,
    pub cluster_info: Option<BTreeMap<String, String>>,
    pub keyspace: Vec<RedisKeyspaceItem>,
    pub total_keys: u64,
    pub used_memory_human: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisKeySummary {
    pub key: String,
    #[serde(rename = "type")]
    pub key_type: String,
    pub ttl: i64,
    pub bytes: i64,
    pub memory_human: String,
    pub node: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisScanResult {
    pub keys: Vec<RedisKeySummary>,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub truncated: bool,
    pub partial_failure: bool,
    pub scanned_nodes: usize,
    pub total_nodes: usize,
    pub reconnected: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct NodeScanOutcome {
    pub keys: Vec<String>,
    pub total_scanned: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ClusterScanBatch {
    pub candidates: Vec<(String, usize)>,
    pub node_errors: Vec<(String, String)>,
    pub truncated_nodes: Vec<String>,
    pub scanned_nodes: usize,
    pub total_nodes: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisKeyPreviewMeta {
    pub truncated: bool,
    pub bytes: i64,
    pub memory_human: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisKeyDetail {
    pub key: String,
    #[serde(rename = "type")]
    pub key_type: String,
    pub ttl: i64,
    pub value: JsonValue,
    pub editable: bool,
    pub preview: RedisKeyPreviewMeta,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisSetKeyRequest {
    pub connection_id: String,
    pub key: String,
    #[serde(rename = "type")]
    pub key_type: String,
    pub value: JsonValue,
    #[serde(default = "default_ttl")]
    pub ttl: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisMutateItemRequest {
    pub connection_id: String,
    pub key: String,
    #[serde(rename = "type")]
    pub key_type: String,
    pub operation: String,
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default)]
    pub old_field: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub member: Option<String>,
    #[serde(default)]
    pub old_member: Option<String>,
    #[serde(default)]
    pub score: Option<String>,
    #[serde(default)]
    pub index: Option<i64>,
    #[serde(default)]
    pub old_value: Option<String>,
    #[serde(default)]
    pub position: Option<String>,
    #[serde(default)]
    pub ttl: Option<i64>,
    #[serde(default)]
    pub safe_preview: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisMutateItemResult {
    pub key_deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<RedisKeyDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

fn default_ttl() -> i64 {
    -1
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisMemoryUsageItem {
    pub key: String,
    pub node: String,
    pub bytes: i64,
    pub human: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisMemorySummary {
    pub scanned: u64,
    pub nodes: usize,
    pub usage_errors: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisMemoryAnalysisResult {
    pub usages: Vec<RedisMemoryUsageItem>,
    pub summary: RedisMemorySummary,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RedisMemoryProgressPayload {
    connection_id: String,
    node: String,
    node_index: usize,
    node_total: usize,
    scanned: u64,
    percent: u8,
}

/// Computes the CRC16-XMODEM Redis Cluster hash slot (`0..16384`), respecting `{hash_tag}`.
pub fn redis_hash_slot(key: &str) -> u16 {
    let bytes = key.as_bytes();
    let slice = if let Some(start) = bytes.iter().position(|&b| b == b'{') {
        if let Some(rel_end) = bytes[start + 1..].iter().position(|&b| b == b'}') {
            if rel_end > 0 {
                &bytes[start + 1..start + 1 + rel_end]
            } else {
                bytes
            }
        } else {
            bytes
        }
    } else {
        bytes
    };

    let mut crc: u16 = 0;
    for &byte in slice {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc % 16384
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedClusterMaster {
    pub host: String,
    pub port: u16,
    pub slots: Vec<(u16, u16)>,
}

/// Parses `CLUSTER NODES` output into master endpoints and slot ranges.
pub fn parse_cluster_nodes(raw: &str) -> Vec<ParsedClusterMaster> {
    let mut masters = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 8 {
            continue;
        }
        let flags = parts[2];
        if !flags.split(',').any(|f| f == "master")
            || flags.split(',').any(|f| matches!(f, "fail" | "fail?" | "noaddr" | "handshake"))
        {
            continue;
        }
        let addr_part = parts[1].split('@').next().unwrap_or("");
        let Some((host, port)) = split_host_port(addr_part) else {
            continue;
        };
        let mut slots = Vec::new();
        for token in &parts[8..] {
            if token.starts_with('[') {
                continue;
            }
            if let Some((start_s, end_s)) = token.split_once('-') {
                if let (Ok(start), Ok(end)) = (start_s.parse::<u16>(), end_s.parse::<u16>()) {
                    if start <= end && end < 16384 {
                        slots.push((start, end));
                    }
                }
            } else if let Ok(single) = token.parse::<u16>() {
                if single < 16384 {
                    slots.push((single, single));
                }
            }
        }
        masters.push(ParsedClusterMaster { host, port, slots });
    }
    masters
}

pub fn should_map_cluster_nodes_to_entry_host(
    entry_host: &str,
    masters: &[ParsedClusterMaster],
) -> HashMap<String, String> {
    let mut nat_map = HashMap::new();
    if masters.is_empty() {
        return nat_map;
    }
    let hosts: HashSet<&str> = masters.iter().map(|m| m.host.as_str()).collect();
    let ports: HashSet<u16> = masters.iter().map(|m| m.port).collect();
    if hosts.len() == 1 && (ports.len() == masters.len() || hosts.contains("127.0.0.1") || hosts.contains("0.0.0.0")) {
        let reported = hosts.into_iter().next().unwrap_or("");
        if !reported.eq_ignore_ascii_case(entry_host.trim()) {
            for master in masters {
                nat_map.insert(
                    format!("{}:{}", master.host, master.port),
                    format!("{}:{}", entry_host.trim(), master.port),
                );
            }
        }
    }
    nat_map
}

fn split_host_port(addr: &str) -> Option<(String, u16)> {
    let trimmed = addr.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = after.strip_prefix(':')?.parse::<u16>().ok()?;
        return Some((host.to_string(), port));
    }
    let (host, port_str) = trimmed.rsplit_once(':')?;
    let port = port_str.parse::<u16>().ok()?;
    if host.trim().is_empty() {
        return None;
    }
    Some((host.trim().to_string(), port))
}

pub fn parse_info_map(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = trimmed.split_once(':') {
            map.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    map
}

pub fn parse_keyspace_entries(node: &str, raw: &str) -> Vec<RedisKeyspaceItem> {
    let mut items = Vec::new();
    for (db, val) in parse_info_map(raw) {
        if !db.starts_with("db") {
            continue;
        }
        let mut keys = 0_u64;
        let mut expires = 0_u64;
        let mut avg_ttl = 0_u64;
        for part in val.split(',') {
            if let Some((k, v)) = part.split_once('=') {
                match k.trim() {
                    "keys" => keys = v.trim().parse().unwrap_or(0),
                    "expires" => expires = v.trim().parse().unwrap_or(0),
                    "avg_ttl" => avg_ttl = v.trim().parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
        items.push(RedisKeyspaceItem {
            node: node.to_string(),
            db,
            keys,
            expires,
            avg_ttl,
        });
    }
    items
}

pub fn round_robin_merge(per_node_lists: Vec<Vec<(String, usize)>>, limit: usize) -> Vec<(String, usize)> {
    let mut merged = Vec::new();
    let mut seen = HashSet::new();
    let max_len = per_node_lists.iter().map(Vec::len).max().unwrap_or(0);
    'outer: for idx in 0..max_len {
        for list in &per_node_lists {
            if let Some((key, node_idx)) = list.get(idx) {
                if seen.insert(key.clone()) {
                    merged.push((key.clone(), *node_idx));
                    if merged.len() >= limit {
                        break 'outer;
                    }
                }
            }
        }
    }
    merged
}

pub fn format_bytes(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_string();
    }
    let val = bytes as f64;
    if val >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} GB", val / 1024.0 / 1024.0 / 1024.0)
    } else if val >= 1024.0 * 1024.0 {
        format!("{:.2} MB", val / 1024.0 / 1024.0)
    } else if val >= 1024.0 {
        format!("{:.2} KB", val / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_redis_error(err: &dyn std::fmt::Display) -> String {
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("wrongpass") || lower.contains("noauth") || lower.contains("invalid password") || lower.contains("authentication") {
        return format!("认证失败：Redis 密码或用户名不正确（{msg}）");
    }
    if lower.contains("cluster support disabled") {
        return "该实例未开启 Cluster 集群模式，请在连接设置中切换为「单机 Single」后重试".to_string();
    }
    if lower.contains("connection refused") || lower.contains("actively refused") {
        return format!("无法连接到 Redis 服务器，请检查主机和端口（{msg}）");
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return format!("连接或命令超时：{msg}");
    }
    msg
}

pub fn is_transient_lan_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("no route to host")
        || lower.contains("host is unreachable")
        || lower.contains("network is unreachable")
        || lower.contains("operation not permitted")
    {
        return true;
    }
    let mut search = lower.as_str();
    while let Some(idx) = search.find("os error ") {
        let rest = &search[idx + "os error ".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if matches!(digits.as_str(), "65" | "51" | "113" | "101" | "10065" | "10051") {
            return true;
        }
        search = &search[idx + "os error ".len()..];
    }
    false
}

pub(crate) fn is_recoverable_connection_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("wrongpass")
        || lower.contains("noauth")
        || lower.contains("noperm")
        || lower.contains("invalid password")
        || lower.contains("authentication")
        || lower.contains("unknown command")
        || lower.contains("syntax error")
        || lower.contains("wrongtype")
        || lower.contains("cluster support disabled")
        || lower.contains("wrong number of arguments")
    {
        return false;
    }
    lower.contains("broken pipe")
        || lower.contains("connection reset")
        || lower.contains("connection closed")
        || lower.contains("connection refused")
        || lower.contains("actively refused")
        || lower.contains("unexpected eof")
        || lower.contains("channel closed")
        || lower.contains("connection dropped")
        || lower.contains("io error")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("超时")
        || lower.contains("无法连接到 redis")
        || lower.contains("disconnected")
        || lower.contains("not connected")
        || lower.contains("no route to host")
        || lower.contains("host is unreachable")
        || lower.contains("network is unreachable")
        || lower.contains("os error")
        || lower.contains("eof")
}

pub(crate) fn is_scan_type_unsupported_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("syntax error") || lower.contains("wrong number of arguments")
}

pub(crate) fn matches_type_filter(actual_type: &str, filter: &str) -> bool {
    if filter.eq_ignore_ascii_case("ReJSON-RL") || filter.eq_ignore_ascii_case("json") {
        actual_type.eq_ignore_ascii_case("ReJSON-RL") || actual_type.eq_ignore_ascii_case("json")
    } else {
        actual_type.eq_ignore_ascii_case(filter)
    }
}

fn native_scan_type_arg(filter: &str) -> Option<&'static str> {
    match filter.trim().to_ascii_lowercase().as_str() {
        "string" => Some("string"),
        "hash" => Some("hash"),
        "zset" => Some("zset"),
        "list" => Some("list"),
        "set" => Some("set"),
        "stream" => Some("stream"),
        _ => None,
    }
}

fn push_case_insensitive_glob_body(out: &mut String, text: &str) {
    for ch in text.chars() {
        if ch == '\\' {
            out.push_str("\\\\");
        } else if ch.is_ascii_alphabetic() {
            out.push('[');
            out.push(ch.to_ascii_lowercase());
            out.push(ch.to_ascii_uppercase());
            out.push(']');
        } else {
            out.push(ch);
        }
    }
}

pub(crate) fn build_scan_glob(raw_pattern: &str) -> (String, bool) {
    let trimmed = raw_pattern.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return ("*".to_string(), false);
    }
    let has_glob = trimmed.contains('*') || trimmed.contains('?') || trimmed.contains('[');
    if has_glob {
        if trimmed.contains('[') || trimmed.contains('\\') || trimmed.chars().count() > 128 {
            return (trimmed.to_string(), false);
        }
        let mut expanded = String::with_capacity(trimmed.len() * 2);
        push_case_insensitive_glob_body(&mut expanded, trimmed);
        return (expanded, false);
    }

    let mut glob = String::with_capacity(trimmed.len() * 4 + 2);
    glob.push('*');
    if trimmed.chars().count() > 128 {
        for ch in trimmed.chars() {
            if ch == '\\' {
                glob.push_str("\\\\");
            } else {
                glob.push(ch);
            }
        }
    } else {
        push_case_insensitive_glob_body(&mut glob, trimmed);
    }
    glob.push('*');
    (glob, true)
}

pub(crate) fn rank_key_match(key: &str, query: &str) -> u8 {
    if key == query {
        0
    } else if key.eq_ignore_ascii_case(query) {
        1
    } else if key.starts_with(query) {
        2
    } else if key
        .to_ascii_lowercase()
        .starts_with(&query.to_ascii_lowercase())
    {
        3
    } else if key.contains(query) {
        4
    } else {
        5
    }
}

pub(crate) fn finalize_cluster_scan(
    batch: ClusterScanBatch,
    limit: usize,
) -> Result<(Vec<(String, usize)>, Vec<String>, bool, bool, usize, usize), String> {
    if batch.scanned_nodes == 0 && !batch.node_errors.is_empty() {
        return Err(format!(
            "扫描 Redis Key 失败（{}/{} 个节点异常）：{}",
            batch.node_errors.len(),
            batch.total_nodes,
            batch.node_errors[0].1
        ));
    }

    let mut warnings = Vec::new();
    for (addr, err) in &batch.node_errors {
        warnings.push(format!("节点 {addr} 扫描失败，该节点 Key 可能未展示：{err}"));
    }
    if !batch.truncated_nodes.is_empty() {
        warnings.push(
            "部分节点 Key 数量极大，已达到单次扫描上限，可能仍有未扫到的 Key，建议输入更精确的前缀或通配符"
                .to_string(),
        );
    }

    Ok((
        batch.candidates.into_iter().take(limit).collect(),
        warnings,
        !batch.truncated_nodes.is_empty(),
        !batch.node_errors.is_empty(),
        batch.scanned_nodes,
        batch.total_nodes,
    ))
}

fn matches_entry_endpoint(config: &RedisConnectionConfig, conn_host: &str, conn_port: u16) -> bool {
    conn_port == config.port && conn_host.trim().eq_ignore_ascii_case(config.host.trim())
}

async fn open_multiplexed_once(config: &RedisConnectionConfig, host: &str, port: u16) -> Result<MultiplexedConnection, String> {
    let info = config.connection_info(host, port);
    let client = redis::Client::open(info).map_err(|e| format_redis_error(&e))?;
    let mut conn = timeout(CONNECT_TIMEOUT, client.get_multiplexed_async_connection())
        .await
        .map_err(|_| format!("连接 {host}:{port} 超时（10s）"))?
        .map_err(|e| format_redis_error(&e))?;
    let _: String = timeout(CMD_TIMEOUT, cmd("PING").query_async(&mut conn))
        .await
        .map_err(|_| format!("PING {host}:{port} 超时"))?
        .map_err(|e| format_redis_error(&e))?;
    Ok(conn)
}

async fn open_multiplexed(config: &RedisConnectionConfig, host: &str, port: u16) -> Result<MultiplexedConnection, String> {
    const RETRY_DELAYS_MS: &[u64] = &[200, 500];
    let mut attempt = 0;
    loop {
        match open_multiplexed_once(config, host, port).await {
            Ok(conn) => return Ok(conn),
            Err(err) => {
                if attempt >= RETRY_DELAYS_MS.len() || !is_transient_lan_error(&err) {
                    return Err(err);
                }
                sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt])).await;
                attempt += 1;
            }
        }
    }
}

pub(crate) async fn build_session(config: RedisConnectionConfig) -> Result<ActiveRedisSession, String> {
    let started = Instant::now();
    let mut entry_conn = open_multiplexed(&config, &config.host, config.port).await?;
    let elapsed = started.elapsed();

    if config.mode == RedisMode::Single {
        let display_addr = format!("{}:{}", config.host, config.port);
        let node = RedisNodeEntry {
            connect_host: config.host.clone(),
            connect_port: config.port,
            display_addr,
            slots: vec![(0, 16383)],
            conn: entry_conn,
        };
        let warnings = Vec::new();
        let slow_link = elapsed >= SLOW_LINK_THRESHOLD;
        return Ok(ActiveRedisSession {
            config,
            nodes: vec![node],
            nat_host_map: HashMap::new(),
            slow_link,
            warnings,
        });
    }

    // Cluster mode: inspect CLUSTER NODES
    let nodes_raw: String = timeout(CMD_TIMEOUT, cmd("CLUSTER").arg("NODES").query_async(&mut entry_conn))
        .await
        .map_err(|_| "获取 Redis 集群节点超时".to_string())?
        .map_err(|e| format_redis_error(&e))?;
    let mut masters = parse_cluster_nodes(&nodes_raw);
    if masters.is_empty() {
        return Err("未能从 CLUSTER NODES 解析到可用的主节点".to_string());
    }
    let nat_host_map = should_map_cluster_nodes_to_entry_host(&config.host, &masters);
    let mut warnings = Vec::new();

    let mut entry_conn_opt = Some(entry_conn);
    let mut nodes = Vec::new();
    let mut node_errors = Vec::new();
    let mut remote_masters = Vec::new();

    for master in masters.drain(..) {
        let orig_addr = format!("{}:{}", master.host, master.port);
        let mapped_addr = nat_host_map.get(&orig_addr).cloned().unwrap_or_else(|| orig_addr.clone());
        let (conn_host, conn_port) = split_host_port(&mapped_addr)
            .unwrap_or_else(|| (config.host.clone(), master.port));
        if matches_entry_endpoint(&config, &conn_host, conn_port) {
            if let Some(conn) = entry_conn_opt.take() {
                nodes.push(RedisNodeEntry {
                    connect_host: conn_host,
                    connect_port: conn_port,
                    display_addr: mapped_addr,
                    slots: master.slots,
                    conn,
                });
                continue;
            }
        }
        remote_masters.push((orig_addr, mapped_addr, conn_host, conn_port, master.slots));
    }

    let connect_tasks = remote_masters.into_iter().map(
        |(orig_addr, mapped_addr, conn_host, conn_port, slots)| {
            let cfg = config.clone();
            async move {
                let conn_res = open_multiplexed(&cfg, &conn_host, conn_port).await;
                (orig_addr, mapped_addr, conn_host, conn_port, slots, conn_res)
            }
        },
    );

    let results = join_all(connect_tasks).await;
    for (_orig_addr, mapped_addr, conn_host, conn_port, slots, res) in results {
        match res {
            Ok(conn) => {
                nodes.push(RedisNodeEntry {
                    connect_host: conn_host,
                    connect_port: conn_port,
                    display_addr: mapped_addr,
                    slots,
                    conn,
                });
            }
            Err(err) => {
                let msg = format!("节点 {mapped_addr} 连接失败: {err}");
                warnings.push(msg.clone());
                node_errors.push(msg);
            }
        }
    }

    if nodes.is_empty() {
        return Err(node_errors
            .into_iter()
            .next()
            .unwrap_or_else(|| "无法连接到任何 Redis 集群主节点".to_string()));
    }

    let slow_link = started.elapsed() >= SLOW_LINK_THRESHOLD;

    Ok(ActiveRedisSession {
        config,
        nodes,
        nat_host_map,
        slow_link,
        warnings,
    })
}

pub async fn test_connection(config: &RedisConnectionConfig) -> Result<(), String> {
    build_session(config.clone()).await.map(|_| ())
}

async fn resolve_connection_config(
    connection_id: &str,
    state: &AppState,
) -> Result<RedisConnectionConfig, String> {
    let (url, ops_options) = {
        let rt = state.runtime.lock().await;
        let connection = rt
            .connections
            .get(connection_id)
            .ok_or_else(|| "Redis 连接不存在".to_string())?;
        if connection.kind != DatabaseKind::Redis {
            return Err(connection.kind.unsupported_feature("Redis 操作"));
        }
        let url = connection
            .redis_url
            .clone()
            .ok_or_else(|| "Redis 连接地址未配置".to_string())?;
        (url, connection.ops_options.clone())
    };
    RedisConnectionConfig::from_url_and_options(&url, ops_options.as_ref())
}

async fn verify_connections_alive(conns: &[MultiplexedConnection]) -> bool {
    if conns.is_empty() {
        return false;
    }
    let checks = conns.iter().map(|c| {
        let mut conn = c.clone();
        async move {
            matches!(
                timeout(PING_HEALTH_TIMEOUT, cmd("PING").query_async::<String>(&mut conn)).await,
                Ok(Ok(_))
            )
        }
    });
    join_all(checks).await.into_iter().all(|ok| ok)
}

impl RedisManager {
    pub(crate) async fn store_session(&self, connection_id: &str, session: ActiveRedisSession) {
        let arc = Arc::new(Mutex::new(session));
        self.sessions.lock().await.insert(connection_id.to_string(), arc);
    }

    pub async fn connect_with_config(
        &self,
        connection_id: &str,
        config: RedisConnectionConfig,
    ) -> Result<RedisConnectSummary, String> {
        let session = build_session(config).await?;
        let summary = compute_connect_summary(&session).await;
        self.store_session(connection_id, session).await;
        Ok(summary)
    }

    pub async fn disconnect(&self, connection_id: &str) {
        self.sessions.lock().await.remove(connection_id);
    }

    async fn reconnect_session(
        &self,
        connection_id: &str,
        state: &AppState,
    ) -> Result<Arc<Mutex<ActiveRedisSession>>, String> {
        let config = resolve_connection_config(connection_id, state).await?;
        let session = build_session(config).await?;
        let arc = Arc::new(Mutex::new(session));
        self.sessions
            .lock()
            .await
            .insert(connection_id.to_string(), arc.clone());
        Ok(arc)
    }

    async fn get_healthy_session(
        &self,
        connection_id: &str,
        state: &AppState,
    ) -> Result<(Arc<Mutex<ActiveRedisSession>>, bool), String> {
        let existing = self.sessions.lock().await.get(connection_id).cloned();
        if let Some(session_arc) = existing {
            let conns: Vec<MultiplexedConnection> = {
                let guard = session_arc.lock().await;
                guard.nodes.iter().map(|n| n.conn.clone()).collect()
            };
            if verify_connections_alive(&conns).await {
                return Ok((session_arc, false));
            }
            let fresh = self.reconnect_session(connection_id, state).await?;
            return Ok((fresh, true));
        }
        let fresh = self.reconnect_session(connection_id, state).await?;
        Ok((fresh, false))
    }

    async fn get_or_connect_session(
        &self,
        connection_id: &str,
        state: &AppState,
    ) -> Result<Arc<Mutex<ActiveRedisSession>>, String> {
        if let Some(existing) = self.sessions.lock().await.get(connection_id).cloned() {
            return Ok(existing);
        }
        self.reconnect_session(connection_id, state).await
    }
}

async fn compute_connect_summary(session: &ActiveRedisSession) -> RedisConnectSummary {
    let nodes: Vec<String> = session.nodes.iter().map(|n| n.display_addr.clone()).collect();
    let tasks = session.nodes.iter().enumerate().map(|(idx, node)| {
        let addr = node.display_addr.clone();
        let mut conn = node.conn.clone();
        async move {
            let mut node_keys = 0_u64;
            let mut node_mem = 0_u64;
            let mut node_mem_human: Option<String> = None;
            let mut node_warning: Option<String> = None;

            match timeout(
                CMD_TIMEOUT,
                cmd("INFO").arg("keyspace").query_async::<String>(&mut conn),
            )
            .await
            {
                Ok(Ok(keyspace_raw)) => {
                    for item in parse_keyspace_entries(&addr, &keyspace_raw) {
                        node_keys = node_keys.saturating_add(item.keys);
                    }
                }
                Ok(Err(err)) => {
                    if let Ok(Ok(dbsize)) =
                        timeout(CMD_TIMEOUT, cmd("DBSIZE").query_async::<u64>(&mut conn)).await
                    {
                        node_keys = dbsize;
                    }
                    node_warning = Some(format!(
                        "节点 {addr} 获取 Key 统计失败: {}",
                        format_redis_error(&err)
                    ));
                }
                Err(_) => {
                    if let Ok(Ok(dbsize)) =
                        timeout(CMD_TIMEOUT, cmd("DBSIZE").query_async::<u64>(&mut conn)).await
                    {
                        node_keys = dbsize;
                    }
                    node_warning = Some(format!("节点 {addr} 获取 Key 统计超时"));
                }
            }

            match timeout(
                CMD_TIMEOUT,
                cmd("INFO").arg("memory").query_async::<String>(&mut conn),
            )
            .await
            {
                Ok(Ok(mem_raw)) => {
                    let map = parse_info_map(&mem_raw);
                    if let Some(bytes) = map.get("used_memory").and_then(|v| v.parse::<u64>().ok()) {
                        node_mem = bytes;
                    }
                    if let Some(human) = map.get("used_memory_human") {
                        node_mem_human = Some(human.clone());
                    }
                }
                Ok(Err(err)) => {
                    if node_warning.is_none() {
                        node_warning = Some(format!(
                            "节点 {addr} 获取内存统计失败: {}",
                            format_redis_error(&err)
                        ));
                    }
                }
                Err(_) => {
                    if node_warning.is_none() {
                        node_warning = Some(format!("节点 {addr} 获取内存统计超时"));
                    }
                }
            }

            (idx, node_keys, node_mem, node_mem_human, node_warning)
        }
    });

    let mut total_keys = 0_u64;
    let mut used_memory = 0_u64;
    let mut used_memory_human = String::from("-");
    let mut warnings = Vec::new();
    let mut seen_warnings = HashSet::new();
    for w in &session.warnings {
        if seen_warnings.insert(w.clone()) {
            warnings.push(w.clone());
        }
    }

    for (_idx, node_keys, node_mem, node_mem_human, node_warning) in join_all(tasks).await {
        total_keys = total_keys.saturating_add(node_keys);
        used_memory = used_memory.saturating_add(node_mem);
        if used_memory_human == "-" {
            if let Some(human) = node_mem_human {
                used_memory_human = human;
            }
        }
        if let Some(w) = node_warning {
            if seen_warnings.insert(w.clone()) {
                warnings.push(w);
            }
        }
    }

    if session.nodes.len() > 1 && used_memory > 0 {
        used_memory_human = format_bytes(used_memory.min(i64::MAX as u64) as i64);
    }

    RedisConnectSummary {
        connected: true,
        mode: session.config.mode.as_str().to_string(),
        nodes,
        slow_link: session.slow_link,
        warnings,
        used_memory_human,
        total_keys,
    }
}

fn node_index_for_key(session: &ActiveRedisSession, key: &str) -> usize {
    if session.config.mode == RedisMode::Single || session.nodes.len() <= 1 {
        return 0;
    }
    let slot = redis_hash_slot(key);
    session
        .nodes
        .iter()
        .position(|node| node.slots.iter().any(|(s, e)| slot >= *s && slot <= *e))
        .unwrap_or(0)
}

fn parse_moved_or_ask(err_msg: &str) -> Option<(bool, u16, String)> {
    let parts: Vec<&str> = err_msg.split_whitespace().collect();
    if parts.len() >= 3 && (parts[0] == "MOVED" || parts[0] == "ASK") {
        let is_moved = parts[0] == "MOVED";
        let slot = parts[1].parse::<u16>().ok()?;
        let addr = parts[2].to_string();
        return Some((is_moved, slot, addr));
    }
    None
}

async fn resolve_target_node_index(
    session: &mut ActiveRedisSession,
    raw_addr: &str,
) -> Result<usize, String> {
    let mapped = session
        .nat_host_map
        .get(raw_addr)
        .cloned()
        .unwrap_or_else(|| {
            if let Some((_, port)) = split_host_port(raw_addr) {
                if !session.nat_host_map.is_empty() {
                    return format!("{}:{port}", session.config.host);
                }
            }
            raw_addr.to_string()
        });
    if let Some(idx) = session.nodes.iter().position(|n| n.display_addr == mapped) {
        return Ok(idx);
    }
    let (host, port) = split_host_port(&mapped)
        .ok_or_else(|| format!("无效的集群重定向地址: {raw_addr}"))?;
    let conn = open_multiplexed(&session.config, &host, port).await?;
    session.nodes.push(RedisNodeEntry {
        connect_host: host,
        connect_port: port,
        display_addr: mapped,
        slots: Vec::new(),
        conn,
    });
    Ok(session.nodes.len() - 1)
}

async fn query_key_cmd<T: redis::FromRedisValue>(
    session: &mut ActiveRedisSession,
    key: &str,
    command: Cmd,
) -> Result<(T, usize), String> {
    let mut node_idx = node_index_for_key(session, key);
    for attempt in 0..3 {
        let mut conn = session.nodes[node_idx].conn.clone();
        match timeout(CMD_TIMEOUT, command.query_async::<T>(&mut conn)).await {
            Ok(Ok(val)) => return Ok((val, node_idx)),
            Ok(Err(err)) => {
                let msg = err.to_string();
                if attempt < 2 {
                    if let Some((is_moved, slot, raw_addr)) = parse_moved_or_ask(&msg) {
                        let new_idx = resolve_target_node_index(session, &raw_addr).await?;
                        if is_moved {
                            session.nodes[new_idx].slots.push((slot, slot));
                        }
                        node_idx = new_idx;
                        if !is_moved {
                            let _ = cmd("ASKING")
                                .query_async::<Value>(&mut session.nodes[node_idx].conn.clone())
                                .await;
                        }
                        continue;
                    }
                }
                return Err(format_redis_error(&err));
            }
            Err(_) => return Err(format!("命令执行超时（{}）", session.nodes[node_idx].display_addr)),
        }
    }
    Err("Redis 集群重定向次数过多".to_string())
}

fn redis_value_to_string(v: &Value) -> Option<String> {
    match v {
        Value::BulkString(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        Value::SimpleString(s) => Some(s.clone()),
        Value::Okay => Some("OK".to_string()),
        Value::Int(n) => Some(n.to_string()),
        Value::Double(f) => Some(f.to_string()),
        Value::Boolean(b) => Some(b.to_string()),
        Value::VerbatimString { text, .. } => Some(text.clone()),
        Value::Nil => None,
        _ => None,
    }
}

fn redis_value_to_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) => Some(*n),
        Value::BulkString(bytes) => String::from_utf8_lossy(bytes).trim().parse::<i64>().ok(),
        Value::SimpleString(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn redis_value_to_strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(items) | Value::Set(items) => items.iter().filter_map(redis_value_to_string).collect(),
        _ => Vec::new(),
    }
}

fn parse_scan_reply(val: &Value) -> Option<(String, Vec<String>)> {
    if let Value::Array(items) = val {
        if items.len() >= 2 {
            let cursor = redis_value_to_string(&items[0])?;
            let keys = redis_value_to_strings(&items[1]);
            return Some((cursor, keys));
        }
    }
    None
}

async fn scan_single_node(
    mut conn: MultiplexedConnection,
    pattern: &str,
    limit: usize,
    max_keys_cap: usize,
    type_filter: Option<&str>,
    batch_size: usize,
    max_iterations: usize,
    time_budget: Option<Duration>,
    on_batch: Option<(&AppHandle, String, String, usize, usize)>,
) -> Result<NodeScanOutcome, String> {
    let mut cursor = String::from("0");
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    let mut total_scanned = 0_u64;
    let mut iterations = 0_usize;
    let started = Instant::now();
    let mut server_type_filter = type_filter.and_then(native_scan_type_arg);

    loop {
        iterations += 1;
        let mut scan_cmd = cmd("SCAN");
        scan_cmd
            .arg(&cursor)
            .arg("MATCH")
            .arg(pattern)
            .arg("COUNT")
            .arg(batch_size);
        if let Some(tf) = server_type_filter {
            scan_cmd.arg("TYPE").arg(tf);
        }

        let reply: Value = match timeout(CMD_TIMEOUT, scan_cmd.query_async::<Value>(&mut conn)).await {
            Ok(Ok(val)) => val,
            Ok(Err(err)) => {
                let raw_msg = err.to_string();
                if server_type_filter.is_some() && is_scan_type_unsupported_error(&raw_msg) {
                    server_type_filter = None;
                    iterations = iterations.saturating_sub(1);
                    continue;
                }
                return Err(format_redis_error(&err));
            }
            Err(_) => return Err("SCAN 命令执行超时".to_string()),
        };

        let (next_cursor, batch) = parse_scan_reply(&reply)
            .ok_or_else(|| "无法解析 Redis SCAN 响应".to_string())?;
        total_scanned = total_scanned.saturating_add(batch.len() as u64);

        let mut fresh_keys = Vec::with_capacity(batch.len());
        for k in batch {
            if seen.insert(k.clone()) {
                fresh_keys.push(k);
            }
        }

        if let (Some(tf), None) = (type_filter, server_type_filter) {
            if !fresh_keys.is_empty() {
                for chunk in fresh_keys.chunks(200) {
                    let mut pipe = redis::pipe();
                    for key in chunk {
                        pipe.cmd("TYPE").arg(key);
                    }
                    let types = timeout(CMD_TIMEOUT, pipe.query_async::<Vec<Value>>(&mut conn))
                        .await
                        .map_err(|_| "TYPE 检查超时".to_string())?
                        .map_err(|e| format_redis_error(&e))?;
                    for (key, val) in chunk.iter().zip(types.iter()) {
                        if let Some(actual_type) = redis_value_to_string(val) {
                            if matches_type_filter(&actual_type, tf) {
                                keys.push(key.clone());
                                if keys.len() >= limit || keys.len() >= max_keys_cap {
                                    break;
                                }
                            }
                        }
                    }
                    if keys.len() >= limit || keys.len() >= max_keys_cap {
                        break;
                    }
                }
            }
        } else {
            for k in fresh_keys {
                keys.push(k);
                if keys.len() >= limit || keys.len() >= max_keys_cap {
                    break;
                }
            }
        }

        if let Some((app, ref conn_id, ref node_label, node_idx, node_total)) = on_batch {
            let base = (node_idx * 100) / node_total.max(1);
            let span = 100 / node_total.max(1);
            let approx = (iterations.min(20) * span) / 22;
            let _ = app.emit(
                REDIS_MEMORY_PROGRESS_EVENT,
                RedisMemoryProgressPayload {
                    connection_id: conn_id.clone(),
                    node: node_label.clone(),
                    node_index: node_idx,
                    node_total,
                    scanned: total_scanned,
                    percent: (base + approx).min(98) as u8,
                },
            );
        }

        let reached_limit = keys.len() >= limit || keys.len() >= max_keys_cap;
        let hit_cap = iterations >= max_iterations;
        let hit_budget = time_budget.is_some_and(|budget| started.elapsed() >= budget);
        if next_cursor == "0" || reached_limit || hit_cap || hit_budget {
            let truncated = next_cursor != "0" && !reached_limit;
            return Ok(NodeScanOutcome {
                keys,
                total_scanned,
                truncated,
            });
        }
        cursor = next_cursor;
    }
}

async fn scan_pattern_across_nodes(
    nodes: &[(String, MultiplexedConnection)],
    pattern: &str,
    limit: usize,
    merge_limit: usize,
    type_filter: Option<&str>,
) -> ClusterScanBatch {
    let total_nodes = nodes.len();
    let per_node_cap = limit.max(1);
    let tasks = nodes.iter().enumerate().map(|(idx, (addr, conn))| {
        let addr = addr.clone();
        let conn = conn.clone();
        let pat = pattern.to_string();
        let tf = type_filter.map(str::to_string);
        async move {
            let res = scan_single_node(
                conn,
                &pat,
                per_node_cap,
                per_node_cap,
                tf.as_deref(),
                INTERACTIVE_SCAN_BATCH_SIZE,
                INTERACTIVE_SCAN_MAX_ITERATIONS,
                Some(INTERACTIVE_SCAN_TIME_BUDGET),
                None,
            )
            .await;
            (idx, addr, res)
        }
    });

    let mut per_node_results = Vec::new();
    let mut node_errors = Vec::new();
    let mut truncated_nodes = Vec::new();
    let mut scanned_nodes = 0_usize;

    for (idx, addr, res) in join_all(tasks).await {
        match res {
            Ok(outcome) => {
                scanned_nodes += 1;
                if outcome.truncated {
                    truncated_nodes.push(addr);
                }
                per_node_results.push(outcome.keys.into_iter().map(|k| (k, idx)).collect());
            }
            Err(err) => {
                node_errors.push((addr, err));
            }
        }
    }

    ClusterScanBatch {
        candidates: round_robin_merge(per_node_results, merge_limit),
        node_errors,
        truncated_nodes,
        scanned_nodes,
        total_nodes,
    }
}

async fn enrich_keys_batch(
    display_addr: &str,
    conn: &MultiplexedConnection,
    keys: &[String],
) -> Vec<RedisKeySummary> {
    let mut out = Vec::with_capacity(keys.len());
    for chunk in keys.chunks(100) {
        let mut meta_pipe = redis::pipe();
        for key in chunk {
            meta_pipe.cmd("TYPE").arg(key);
            meta_pipe.cmd("TTL").arg(key);
        }
        let mut meta_conn = conn.clone();
        let Ok(Ok(meta_values)) =
            timeout(CMD_TIMEOUT, meta_pipe.query_async::<Vec<Value>>(&mut meta_conn)).await
        else {
            for key in chunk {
                out.push(RedisKeySummary {
                    key: key.clone(),
                    key_type: "unknown".to_string(),
                    ttl: -1,
                    bytes: 0,
                    memory_human: "0 B".to_string(),
                    node: display_addr.to_string(),
                });
            }
            continue;
        };

        let mut mem_pipe = redis::pipe();
        for key in chunk {
            mem_pipe.cmd("MEMORY").arg("USAGE").arg(key).arg("SAMPLES").arg(0);
        }
        let mut mem_conn = conn.clone();
        let mem_values = timeout(CMD_TIMEOUT, mem_pipe.query_async::<Vec<Value>>(&mut mem_conn))
            .await
            .ok()
            .and_then(Result::ok);

        for (i, key) in chunk.iter().enumerate() {
            let base = i * 2;
            let key_type = meta_values
                .get(base)
                .and_then(redis_value_to_string)
                .unwrap_or_else(|| "none".to_string());
            if key_type == "none" {
                continue;
            }
            let ttl = meta_values
                .get(base + 1)
                .and_then(redis_value_to_i64)
                .unwrap_or(-1);
            let bytes = mem_values
                .as_ref()
                .and_then(|vals| vals.get(i))
                .and_then(redis_value_to_i64)
                .unwrap_or(0)
                .max(0);
            out.push(RedisKeySummary {
                key: key.clone(),
                key_type,
                ttl,
                bytes,
                memory_human: format_bytes(bytes),
                node: display_addr.to_string(),
            });
        }
    }
    out
}

async fn read_string_value(
    session: &mut ActiveRedisSession,
    key: &str,
    truncated_mode: bool,
) -> Result<(JsonValue, Option<u64>, Option<usize>), String> {
    if truncated_mode {
        let (len, _) = query_key_cmd::<i64>(session, key, {
            let mut c = cmd("STRLEN");
            c.arg(key);
            c
        })
        .await?;
        let (preview, _) = query_key_cmd::<Vec<u8>>(session, key, {
            let mut c = cmd("GETRANGE");
            c.arg(key).arg(0).arg((PREVIEW_STRING_BYTES - 1) as isize);
            c
        })
        .await?;
        let text = String::from_utf8_lossy(&preview).into_owned();
        return Ok((
            JsonValue::String(text),
            Some(len.max(0) as u64),
            Some(preview.len()),
        ));
    }
    let (bytes_opt, _) = query_key_cmd::<Option<Vec<u8>>>(session, key, {
        let mut c = cmd("GET");
        c.arg(key);
        c
    })
    .await?;
    let text = bytes_opt
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    Ok((JsonValue::String(text), None, None))
}

async fn read_hash_value(
    session: &mut ActiveRedisSession,
    key: &str,
    truncated_mode: bool,
) -> Result<(JsonValue, Option<u64>, Option<usize>), String> {
    if truncated_mode {
        let (total, _) = query_key_cmd::<u64>(session, key, {
            let mut c = cmd("HLEN");
            c.arg(key);
            c
        })
        .await?;
        let (scan_val, _) = query_key_cmd::<Value>(session, key, {
            let mut c = cmd("HSCAN");
            c.arg(key).arg(0).arg("COUNT").arg(PREVIEW_COLLECTION_COUNT);
            c
        })
        .await?;
        let pairs = parse_scan_reply(&scan_val).map(|(_, p)| p).unwrap_or_default();
        let mut obj = serde_json::Map::new();
        for pair in pairs.chunks_exact(2) {
            obj.insert(pair[0].clone(), JsonValue::String(pair[1].clone()));
            if obj.len() >= PREVIEW_COLLECTION_COUNT {
                break;
            }
        }
        let count = obj.len();
        return Ok((JsonValue::Object(obj), Some(total), Some(count)));
    }
    let (flat, _) = query_key_cmd::<Vec<String>>(session, key, {
        let mut c = cmd("HGETALL");
        c.arg(key);
        c
    })
    .await?;
    let mut obj = serde_json::Map::new();
    for pair in flat.chunks_exact(2) {
        obj.insert(pair[0].clone(), JsonValue::String(pair[1].clone()));
    }
    Ok((JsonValue::Object(obj), None, None))
}

async fn read_list_value(
    session: &mut ActiveRedisSession,
    key: &str,
    truncated_mode: bool,
) -> Result<(JsonValue, Option<u64>, Option<usize>), String> {
    if truncated_mode {
        let (total, _) = query_key_cmd::<u64>(session, key, {
            let mut c = cmd("LLEN");
            c.arg(key);
            c
        })
        .await?;
        let (items, _) = query_key_cmd::<Vec<String>>(session, key, {
            let mut c = cmd("LRANGE");
            c.arg(key).arg(0).arg((PREVIEW_COLLECTION_COUNT - 1) as isize);
            c
        })
        .await?;
        let count = items.len();
        return Ok((
            JsonValue::Array(items.into_iter().map(JsonValue::String).collect()),
            Some(total),
            Some(count),
        ));
    }
    let (items, _) = query_key_cmd::<Vec<String>>(session, key, {
        let mut c = cmd("LRANGE");
        c.arg(key).arg(0).arg(-1);
        c
    })
    .await?;
    Ok((
        JsonValue::Array(items.into_iter().map(JsonValue::String).collect()),
        None,
        None,
    ))
}

async fn read_set_value(
    session: &mut ActiveRedisSession,
    key: &str,
    truncated_mode: bool,
) -> Result<(JsonValue, Option<u64>, Option<usize>), String> {
    if truncated_mode {
        let (total, _) = query_key_cmd::<u64>(session, key, {
            let mut c = cmd("SCARD");
            c.arg(key);
            c
        })
        .await?;
        let (scan_val, _) = query_key_cmd::<Value>(session, key, {
            let mut c = cmd("SSCAN");
            c.arg(key).arg(0).arg("COUNT").arg(PREVIEW_COLLECTION_COUNT);
            c
        })
        .await?;
        let members = parse_scan_reply(&scan_val).map(|(_, m)| m).unwrap_or_default();
        let truncated_members: Vec<JsonValue> = members
            .into_iter()
            .take(PREVIEW_COLLECTION_COUNT)
            .map(JsonValue::String)
            .collect();
        let count = truncated_members.len();
        return Ok((JsonValue::Array(truncated_members), Some(total), Some(count)));
    }
    let (members, _) = query_key_cmd::<Vec<String>>(session, key, {
        let mut c = cmd("SMEMBERS");
        c.arg(key);
        c
    })
    .await?;
    Ok((
        JsonValue::Array(members.into_iter().map(JsonValue::String).collect()),
        None,
        None,
    ))
}

async fn read_zset_value(
    session: &mut ActiveRedisSession,
    key: &str,
    truncated_mode: bool,
) -> Result<(JsonValue, Option<u64>, Option<usize>), String> {
    let end_idx: isize = if truncated_mode {
        (PREVIEW_COLLECTION_COUNT - 1) as isize
    } else {
        -1
    };
    let total = if truncated_mode {
        Some(
            query_key_cmd::<u64>(session, key, {
                let mut c = cmd("ZCARD");
                c.arg(key);
                c
            })
            .await?
            .0,
        )
    } else {
        None
    };
    let (flat, _) = query_key_cmd::<Vec<String>>(session, key, {
        let mut c = cmd("ZRANGE");
        c.arg(key).arg(0).arg(end_idx).arg("WITHSCORES");
        c
    })
    .await?;
    let mut rows = Vec::new();
    for pair in flat.chunks_exact(2) {
        rows.push(json!({ "member": pair[0], "score": pair[1] }));
    }
    let preview_count = if truncated_mode { Some(rows.len()) } else { None };
    Ok((JsonValue::Array(rows), total, preview_count))
}

async fn read_stream_value(
    session: &mut ActiveRedisSession,
    key: &str,
    truncated_mode: bool,
) -> Result<(JsonValue, Option<u64>, Option<usize>), String> {
    let limit = if truncated_mode { 20 } else { FULL_STREAM_MAX_COUNT };
    let total = query_key_cmd::<u64>(session, key, {
        let mut c = cmd("XLEN");
        c.arg(key);
        c
    })
    .await?
    .0;
    let (raw, _) = query_key_cmd::<Value>(session, key, {
        let mut c = cmd("XRANGE");
        c.arg(key).arg("-").arg("+").arg("COUNT").arg(limit);
        c
    })
    .await?;
    let mut entries = Vec::new();
    if let Value::Array(items) = raw {
        for item in items {
            if let Value::Array(pair) = item {
                if pair.len() >= 2 {
                    let id = redis_value_to_string(&pair[0]).unwrap_or_default();
                    let kv_list = redis_value_to_strings(&pair[1]);
                    let mut fields = serde_json::Map::new();
                    for kv in kv_list.chunks_exact(2) {
                        fields.insert(kv[0].clone(), JsonValue::String(kv[1].clone()));
                    }
                    entries.push(json!({ "id": id, "fields": fields }));
                }
            }
        }
    }
    let preview_count = if truncated_mode { Some(entries.len()) } else { None };
    Ok((
        JsonValue::Array(entries),
        if truncated_mode { Some(total) } else { None },
        preview_count,
    ))
}

async fn read_rejson_value(
    session: &mut ActiveRedisSession,
    key: &str,
) -> Result<JsonValue, String> {
    for path in [".", "$", ""] {
        let mut c = cmd("JSON.GET");
        c.arg(key);
        if !path.is_empty() {
            c.arg(path);
        }
        if let Ok((Some(raw_str), _)) = query_key_cmd::<Option<String>>(session, key, c).await {
            if let Ok(mut parsed) = serde_json::from_str::<JsonValue>(&raw_str) {
                if path == "$" {
                    if let JsonValue::Array(ref mut arr) = parsed {
                        if arr.len() == 1 {
                            return Ok(arr.remove(0));
                        }
                    }
                }
                return Ok(parsed);
            }
            return Ok(JsonValue::String(raw_str));
        }
    }
    Err("读取 ReJSON 数据失败".to_string())
}

async fn read_key_detail_internal(
    session: &mut ActiveRedisSession,
    key: &str,
    safe_preview: Option<bool>,
) -> Result<RedisKeyDetail, String> {
    let (key_type, _) = query_key_cmd::<String>(session, key, {
        let mut c = cmd("TYPE");
        c.arg(key);
        c
    })
    .await?;
    if key_type == "none" {
        return Err(format!("Key \"{key}\" 不存在或已过期"));
    }
    let (ttl, _) = query_key_cmd::<i64>(session, key, {
        let mut c = cmd("TTL");
        c.arg(key);
        c
    })
    .await
    .unwrap_or((-1, 0));

    let bytes = query_key_cmd::<Option<i64>>(session, key, {
        let mut c = cmd("MEMORY");
        c.arg("USAGE").arg(key).arg("SAMPLES").arg(0);
        c
    })
    .await
    .ok()
    .and_then(|(v, _)| v)
    .unwrap_or(0)
    .max(0);

    let memory_human = format_bytes(bytes);
    let use_safe = safe_preview.unwrap_or(session.slow_link);
    let is_large = bytes > LARGE_KEY_BYTES_THRESHOLD;
    let truncated_mode = use_safe && is_large;

    let (value, total_count, preview_count) = match key_type.as_str() {
        "string" => read_string_value(session, key, truncated_mode).await?,
        "hash" => read_hash_value(session, key, truncated_mode).await?,
        "list" => read_list_value(session, key, truncated_mode).await?,
        "set" => read_set_value(session, key, truncated_mode).await?,
        "zset" => read_zset_value(session, key, truncated_mode).await?,
        "stream" => read_stream_value(session, key, truncated_mode).await?,
        "ReJSON-RL" | "json" => {
            if truncated_mode {
                (
                    json!({
                        "_notice": "Large ReJSON key truncated in safe preview mode",
                        "bytes": bytes,
                        "memoryHuman": memory_human,
                    }),
                    Some(1),
                    Some(0),
                )
            } else {
                (read_rejson_value(session, key).await?, None, None)
            }
        }
        other => (
            JsonValue::String(format!("(暂不支持预览的 Redis 类型: {other})")),
            None,
            None,
        ),
    };

    let editable = !truncated_mode
        && matches!(
            key_type.as_str(),
            "string" | "hash" | "list" | "set" | "zset" | "stream" | "ReJSON-RL" | "json"
        );
    let message = truncated_mode.then(|| {
        format!(
            "大 Key（{}）已开启安全预览，仅展示局部样本并锁定编辑",
            memory_human
        )
    });

    Ok(RedisKeyDetail {
        key: key.to_string(),
        key_type,
        ttl,
        value,
        editable,
        preview: RedisKeyPreviewMeta {
            truncated: truncated_mode,
            bytes,
            memory_human,
            total_count,
            preview_count,
            message,
        },
    })
}

fn json_scalar_to_string(value: &JsonValue) -> String {
    match value {
        JsonValue::String(s) => s.clone(),
        JsonValue::Null => String::new(),
        other => other.to_string(),
    }
}

enum PreparedWrite {
    String(String),
    Hash(Vec<(String, String)>),
    List(Vec<String>),
    Set(Vec<String>),
    ZSet(Vec<(String, String)>),
    Stream(Vec<(String, Vec<(String, String)>)>),
    ReJson(String),
}

fn prepare_write_payload(key_type: &str, value: &JsonValue) -> Result<PreparedWrite, String> {
    match key_type {
        "string" => Ok(PreparedWrite::String(json_scalar_to_string(value))),
        "hash" => {
            let obj = value
                .as_object()
                .ok_or_else(|| "Hash 类型的值必须是 JSON 对象（{ \"field\": \"value\" }）".to_string())?;
            Ok(PreparedWrite::Hash(
                obj.iter()
                    .map(|(k, v)| (k.clone(), json_scalar_to_string(v)))
                    .collect(),
            ))
        }
        "list" => {
            let arr = value
                .as_array()
                .ok_or_else(|| "List 类型的值必须是 JSON 数组".to_string())?;
            Ok(PreparedWrite::List(
                arr.iter().map(json_scalar_to_string).collect(),
            ))
        }
        "set" => {
            let arr = value
                .as_array()
                .ok_or_else(|| "Set 类型的值必须是 JSON 数组".to_string())?;
            Ok(PreparedWrite::Set(
                arr.iter().map(json_scalar_to_string).collect(),
            ))
        }
        "zset" => {
            let arr = value
                .as_array()
                .ok_or_else(|| "ZSet 类型的值必须是 [{\"member\": \"...\", \"score\": 100}] 数组".to_string())?;
            let mut pairs = Vec::with_capacity(arr.len());
            for item in arr {
                let obj = item
                    .as_object()
                    .ok_or_else(|| "ZSet 元素必须是包含 member 和 score 的对象".to_string())?;
                let member = obj
                    .get("member")
                    .or_else(|| obj.get("value"))
                    .map(json_scalar_to_string)
                    .ok_or_else(|| "ZSet 元素缺少 member 字段".to_string())?;
                let score_raw = obj
                    .get("score")
                    .map(json_scalar_to_string)
                    .ok_or_else(|| "ZSet 元素缺少 score 字段".to_string())?;
                score_raw
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| format!("ZSet score 必须是合法数字: {score_raw}"))?;
                pairs.push((score_raw, member));
            }
            Ok(PreparedWrite::ZSet(pairs))
        }
        "stream" => {
            let arr = value
                .as_array()
                .ok_or_else(|| "Stream 类型的值必须是 JSON 数组".to_string())?;
            let mut entries = Vec::with_capacity(arr.len());
            for item in arr {
                let obj = item
                    .as_object()
                    .ok_or_else(|| "Stream 每条消息必须是对象".to_string())?;
                let id = obj
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("*")
                    .to_string();
                let fields_obj = obj
                    .get("fields")
                    .and_then(|v| v.as_object())
                    .unwrap_or(obj);
                let mut kvs = Vec::new();
                for (k, v) in fields_obj {
                    if obj.get("fields").is_none() && k == "id" {
                        continue;
                    }
                    kvs.push((k.clone(), json_scalar_to_string(v)));
                }
                if kvs.is_empty() {
                    return Err("Stream 消息至少需要包含一个字段".to_string());
                }
                entries.push((id, kvs));
            }
            Ok(PreparedWrite::Stream(entries))
        }
        "ReJSON-RL" | "json" => {
            let serialized = serde_json::to_string(value)
                .map_err(|e| format!("ReJSON 数据序列化失败: {e}"))?;
            Ok(PreparedWrite::ReJson(serialized))
        }
        other => Err(format!("暂不支持写入 Redis 类型: {other}")),
    }
}

#[tauri::command]
pub async fn redis_connect(
    connection_id: String,
    state: State<'_, AppState>,
) -> Result<RedisConnectSummary, String> {
    let (session_arc, _) = state
        .redis
        .get_healthy_session(&connection_id, &state)
        .await?;
    let session = session_arc.lock().await;
    Ok(compute_connect_summary(&session).await)
}

#[tauri::command]
pub async fn redis_disconnect(
    connection_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.redis.disconnect(&connection_id).await;
    Ok(())
}

#[tauri::command]
pub async fn redis_status(
    connection_id: String,
    state: State<'_, AppState>,
) -> Result<RedisServerStatus, String> {
    let (session_arc, _) = state
        .redis
        .get_healthy_session(&connection_id, &state)
        .await?;
    let session = session_arc.lock().await;
    let nodes: Vec<String> = session.nodes.iter().map(|n| n.display_addr.clone()).collect();
    let mut primary_info = BTreeMap::new();
    let mut cluster_info = None;
    let mut keyspace = Vec::new();
    let mut total_keys = 0_u64;
    let mut total_mem_bytes = 0_u64;

    for (idx, node) in session.nodes.iter().enumerate() {
        let mut conn = node.conn.clone();
        if let Ok(Ok(info_raw)) = timeout(
            CMD_TIMEOUT,
            cmd("INFO").query_async::<String>(&mut conn),
        )
        .await
        {
            let map = parse_info_map(&info_raw);
            if let Some(bytes) = map.get("used_memory").and_then(|v| v.parse::<u64>().ok()) {
                total_mem_bytes = total_mem_bytes.saturating_add(bytes);
            }
            if idx == 0 {
                primary_info = map;
            }
        }
        if let Ok(Ok(ks_raw)) = timeout(
            CMD_TIMEOUT,
            cmd("INFO").arg("keyspace").query_async::<String>(&mut conn),
        )
        .await
        {
            for item in parse_keyspace_entries(&node.display_addr, &ks_raw) {
                total_keys = total_keys.saturating_add(item.keys);
                keyspace.push(item);
            }
        }
        if idx == 0 && session.config.mode == RedisMode::Cluster {
            if let Ok(Ok(c_raw)) = timeout(
                CMD_TIMEOUT,
                cmd("CLUSTER").arg("INFO").query_async::<String>(&mut conn),
            )
            .await
            {
                cluster_info = Some(parse_info_map(&c_raw));
            }
        }
    }

    let used_memory_human = if total_mem_bytes > 0 {
        format_bytes(total_mem_bytes.min(i64::MAX as u64) as i64)
    } else {
        primary_info
            .get("used_memory_human")
            .cloned()
            .unwrap_or_else(|| "-".to_string())
    };

    Ok(RedisServerStatus {
        connected: true,
        mode: session.config.mode.as_str().to_string(),
        nodes,
        warnings: session.warnings.clone(),
        info: primary_info,
        cluster_info,
        keyspace,
        total_keys,
        used_memory_human,
    })
}

#[tauri::command]
pub async fn redis_scan_keys(
    connection_id: String,
    pattern: Option<String>,
    limit: Option<usize>,
    type_filter: Option<String>,
    state: State<'_, AppState>,
) -> Result<RedisScanResult, String> {
    let limit = limit.unwrap_or(50).clamp(1, 10_000);
    let raw_pattern = pattern.unwrap_or_else(|| "*".to_string());
    let trimmed = raw_pattern.trim();
    let type_filter = type_filter
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "all");
    let (scan_glob, is_plain_keyword) = build_scan_glob(trimmed);

    for attempt in 0..2 {
        let reconnected = attempt > 0;
        let session_arc = if attempt == 0 {
            state
                .redis
                .get_or_connect_session(&connection_id, &state)
                .await?
        } else {
            state
                .redis
                .reconnect_session(&connection_id, &state)
                .await?
        };

        let (exact_hit, node_snapshots) = {
            let mut session = session_arc.lock().await;
            let mut exact_hit = None;
            if is_plain_keyword {
                match query_key_cmd::<String>(&mut session, trimmed, {
                    let mut c = cmd("TYPE");
                    c.arg(trimmed);
                    c
                })
                .await
                {
                    Ok((exact_type, exact_node)) => {
                        if exact_type != "none"
                            && type_filter
                                .as_deref()
                                .is_none_or(|tf| matches_type_filter(&exact_type, tf))
                        {
                            exact_hit = Some((trimmed.to_string(), exact_node));
                        }
                    }
                    Err(err) => {
                        if attempt == 0 && is_recoverable_connection_error(&err) {
                            continue;
                        }
                    }
                }
            }
            let snapshots: Vec<(String, MultiplexedConnection)> = session
                .nodes
                .iter()
                .map(|n| (n.display_addr.clone(), n.conn.clone()))
                .collect();
            (exact_hit, snapshots)
        };

        let total_nodes = node_snapshots.len();
        let batch = if limit == 1 && exact_hit.is_some() {
            ClusterScanBatch {
                candidates: Vec::new(),
                node_errors: Vec::new(),
                truncated_nodes: Vec::new(),
                scanned_nodes: total_nodes,
                total_nodes,
            }
        } else {
            let merge_cap = limit.saturating_mul(total_nodes.max(1));
            scan_pattern_across_nodes(
                &node_snapshots,
                &scan_glob,
                limit,
                merge_cap,
                type_filter.as_deref(),
            )
            .await
        };

        if attempt == 0
            && batch
                .node_errors
                .iter()
                .any(|(_, err)| is_recoverable_connection_error(err))
        {
            continue;
        }

        let (scan_candidates, warnings, truncated, partial_failure, scanned_nodes, total_nodes) =
            if exact_hit.is_some() && batch.scanned_nodes == 0 && !batch.node_errors.is_empty() {
                let mut warns = Vec::new();
                for (addr, err) in &batch.node_errors {
                    warns.push(format!("节点 {addr} 扫描失败，该节点 Key 可能未展示：{err}"));
                }
                (
                    Vec::new(),
                    warns,
                    false,
                    true,
                    batch.scanned_nodes,
                    batch.total_nodes,
                )
            } else {
                finalize_cluster_scan(batch, usize::MAX)?
            };

        let mut candidate_keys: Vec<(String, usize)> = Vec::new();
        let mut seen = HashSet::new();
        if let Some((exact_key, exact_node)) = exact_hit {
            if seen.insert(exact_key.clone()) {
                candidate_keys.push((exact_key, exact_node));
            }
        }
        for (k, node_idx) in scan_candidates {
            if seen.insert(k.clone()) {
                candidate_keys.push((k, node_idx));
            }
        }
        if is_plain_keyword {
            candidate_keys.sort_by_key(|(k, _)| rank_key_match(k, trimmed));
        }
        candidate_keys.truncate(limit);

        let mut by_node: HashMap<usize, Vec<String>> = HashMap::new();
        for (k, idx) in &candidate_keys {
            by_node.entry(*idx).or_default().push(k.clone());
        }
        let mut summary_map: HashMap<String, RedisKeySummary> = HashMap::new();
        for (idx, node_keys) in by_node {
            if let Some((addr, conn)) = node_snapshots.get(idx) {
                for item in enrich_keys_batch(addr, conn, &node_keys).await {
                    summary_map.insert(item.key.clone(), item);
                }
            }
        }

        let mut ordered = Vec::new();
        for (k, _) in candidate_keys {
            if let Some(item) = summary_map.remove(&k) {
                if let Some(ref tf) = type_filter {
                    if !matches_type_filter(&item.key_type, tf) {
                        continue;
                    }
                }
                ordered.push(item);
                if ordered.len() >= limit {
                    break;
                }
            }
        }

        return Ok(RedisScanResult {
            keys: ordered,
            warnings,
            truncated,
            partial_failure,
            scanned_nodes,
            total_nodes,
            reconnected,
        });
    }

    Err("扫描 Redis Key 失败".to_string())
}

#[tauri::command]
pub async fn redis_get_key(
    connection_id: String,
    key: String,
    safe_preview: Option<bool>,
    state: State<'_, AppState>,
) -> Result<RedisKeyDetail, String> {
    for attempt in 0..2 {
        let session_arc = if attempt == 0 {
            state
                .redis
                .get_or_connect_session(&connection_id, &state)
                .await?
        } else {
            state
                .redis
                .reconnect_session(&connection_id, &state)
                .await?
        };
        let mut session = session_arc.lock().await;
        match read_key_detail_internal(&mut session, &key, safe_preview).await {
            Ok(detail) => return Ok(detail),
            Err(err) if attempt == 0 && is_recoverable_connection_error(&err) => {
                drop(session);
                continue;
            }
            Err(err) => return Err(err),
        }
    }
    Err("读取 Key 详情失败".to_string())
}

async fn set_key_internal(
    session: &mut ActiveRedisSession,
    key: &str,
    prepared: PreparedWrite,
    ttl: i64,
) -> Result<RedisKeyDetail, String> {
    match prepared {
        PreparedWrite::String(val) => {
            let mut c = cmd("SET");
            c.arg(key).arg(&val);
            let _: Value = query_key_cmd(session, key, c).await?.0;
        }
        PreparedWrite::ReJson(json_str) => {
            let mut c = cmd("JSON.SET");
            c.arg(key).arg("$").arg(&json_str);
            if let Err(err) = query_key_cmd::<Value>(session, key, c).await {
                let mut legacy = cmd("JSON.SET");
                legacy.arg(key).arg(".").arg(&json_str);
                query_key_cmd::<Value>(session, key, legacy)
                    .await
                    .map_err(|_| err)?;
            }
        }
        PreparedWrite::Hash(pairs) => {
            let _ = query_key_cmd::<Value>(session, key, {
                let mut d = cmd("DEL");
                d.arg(key);
                d
            })
            .await?;
            if !pairs.is_empty() {
                for chunk in pairs.chunks(200) {
                    let mut c = cmd("HSET");
                    c.arg(key);
                    for (f, v) in chunk {
                        c.arg(f).arg(v);
                    }
                    let _: Value = query_key_cmd(session, key, c).await?.0;
                }
            }
        }
        PreparedWrite::List(items) => {
            let _ = query_key_cmd::<Value>(session, key, {
                let mut d = cmd("DEL");
                d.arg(key);
                d
            })
            .await?;
            for chunk in items.chunks(200) {
                let mut c = cmd("RPUSH");
                c.arg(key);
                for item in chunk {
                    c.arg(item);
                }
                let _: Value = query_key_cmd(session, key, c).await?.0;
            }
        }
        PreparedWrite::Set(members) => {
            let _ = query_key_cmd::<Value>(session, key, {
                let mut d = cmd("DEL");
                d.arg(key);
                d
            })
            .await?;
            for chunk in members.chunks(200) {
                let mut c = cmd("SADD");
                c.arg(key);
                for member in chunk {
                    c.arg(member);
                }
                let _: Value = query_key_cmd(session, key, c).await?.0;
            }
        }
        PreparedWrite::ZSet(pairs) => {
            let _ = query_key_cmd::<Value>(session, key, {
                let mut d = cmd("DEL");
                d.arg(key);
                d
            })
            .await?;
            for chunk in pairs.chunks(200) {
                let mut c = cmd("ZADD");
                c.arg(key);
                for (score, member) in chunk {
                    c.arg(score).arg(member);
                }
                let _: Value = query_key_cmd(session, key, c).await?.0;
            }
        }
        PreparedWrite::Stream(entries) => {
            let _ = query_key_cmd::<Value>(session, key, {
                let mut d = cmd("DEL");
                d.arg(key);
                d
            })
            .await?;
            for (id, kvs) in entries {
                let mut c = cmd("XADD");
                c.arg(key).arg(&id);
                for (k, v) in &kvs {
                    c.arg(k).arg(v);
                }
                let _: Value = query_key_cmd(session, key, c).await?.0;
            }
        }
    }

    if ttl >= 0 {
        let mut c = cmd("EXPIRE");
        c.arg(key).arg(ttl);
        let _: Value = query_key_cmd(session, key, c).await?.0;
    } else {
        let mut c = cmd("PERSIST");
        c.arg(key);
        let _ = query_key_cmd::<Value>(session, key, c).await;
    }

    read_key_detail_internal(session, key, Some(false)).await
}

#[tauri::command]
pub async fn redis_set_key(
    request: RedisSetKeyRequest,
    state: State<'_, AppState>,
) -> Result<RedisKeyDetail, String> {
    let key = request.key.trim().to_string();
    if key.is_empty() {
        return Err("Key 名称不能为空".to_string());
    }
    let prepared = prepare_write_payload(request.key_type.trim(), &request.value)?;
    let session_arc = state
        .redis
        .get_or_connect_session(&request.connection_id, &state)
        .await?;
    let mut session = session_arc.lock().await;
    match set_key_internal(&mut session, &key, prepared, request.ttl).await {
        Ok(detail) => Ok(detail),
        Err(err) => {
            drop(session);
            if is_recoverable_connection_error(&err) {
                state.redis.disconnect(&request.connection_id).await;
            }
            Err(err)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ValidatedItemMutation {
    HashSet {
        field: String,
        value: String,
        old_field: Option<String>,
    },
    HashDel {
        field: String,
    },
    ZSetSet {
        member: String,
        score: String,
        old_member: Option<String>,
    },
    ZSetDel {
        member: String,
    },
    ListSet {
        index: i64,
        value: String,
        old_value: Option<String>,
    },
    ListPush {
        value: String,
        head: bool,
    },
    ListDel {
        index: i64,
        old_value: String,
    },
    SetAdd {
        member: String,
    },
    SetReplace {
        old_member: String,
        member: String,
    },
    SetDel {
        member: String,
    },
    SetTtl {
        ttl: i64,
    },
}

impl ValidatedItemMutation {
    fn expected_redis_type(&self) -> Option<&'static str> {
        match self {
            Self::HashSet { .. } | Self::HashDel { .. } => Some("hash"),
            Self::ZSetSet { .. } | Self::ZSetDel { .. } => Some("zset"),
            Self::ListSet { .. } | Self::ListPush { .. } | Self::ListDel { .. } => Some("list"),
            Self::SetAdd { .. } | Self::SetReplace { .. } | Self::SetDel { .. } => Some("set"),
            Self::SetTtl { .. } => None,
        }
    }
}

pub(crate) fn validate_mutate_item_request(
    request: &RedisMutateItemRequest,
) -> Result<ValidatedItemMutation, String> {
    if request.key.trim().is_empty() {
        return Err("Key 名称不能为空".to_string());
    }
    let op = request.operation.trim();
    match op {
        "hash_set" => {
            let field = request
                .field
                .clone()
                .filter(|f| !f.is_empty())
                .ok_or_else(|| "字段名不能为空".to_string())?;
            let value = request.value.clone().unwrap_or_default();
            Ok(ValidatedItemMutation::HashSet {
                field,
                value,
                old_field: request.old_field.clone(),
            })
        }
        "hash_del" => {
            let field = request
                .field
                .clone()
                .filter(|f| !f.is_empty())
                .ok_or_else(|| "要删除的字段名不能为空".to_string())?;
            Ok(ValidatedItemMutation::HashDel { field })
        }
        "zset_set" => {
            let member = request
                .member
                .clone()
                .filter(|m| !m.is_empty())
                .ok_or_else(|| "成员名不能为空".to_string())?;
            let score_raw = request
                .score
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("0");
            let parsed = score_raw
                .parse::<f64>()
                .map_err(|_| "分值 Score 必须是合法数字".to_string())?;
            if !parsed.is_finite() {
                return Err("分值 Score 必须是合法数字".to_string());
            }
            Ok(ValidatedItemMutation::ZSetSet {
                member,
                score: score_raw.to_string(),
                old_member: request.old_member.clone(),
            })
        }
        "zset_del" => {
            let member = request
                .member
                .clone()
                .filter(|m| !m.is_empty())
                .ok_or_else(|| "要删除的成员名不能为空".to_string())?;
            Ok(ValidatedItemMutation::ZSetDel { member })
        }
        "list_set" => {
            let index = request
                .index
                .filter(|idx| *idx >= 0)
                .ok_or_else(|| "List 索引必须是非负整数".to_string())?;
            let value = request.value.clone().unwrap_or_default();
            Ok(ValidatedItemMutation::ListSet {
                index,
                value,
                old_value: request.old_value.clone(),
            })
        }
        "list_push" => {
            let value = request.value.clone().unwrap_or_default();
            let pos = request
                .position
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .unwrap_or("tail");
            let head = match pos {
                "head" => true,
                "tail" => false,
                _ => return Err("List 插入方向仅支持 head 或 tail".to_string()),
            };
            Ok(ValidatedItemMutation::ListPush { value, head })
        }
        "list_del" => {
            let index = request
                .index
                .filter(|idx| *idx >= 0)
                .ok_or_else(|| "List 索引必须是非负整数".to_string())?;
            let old_value = request
                .old_value
                .clone()
                .ok_or_else(|| "删除 List 元素需要提供当前值校验".to_string())?;
            Ok(ValidatedItemMutation::ListDel { index, old_value })
        }
        "set_add" => {
            let member = request
                .member
                .clone()
                .filter(|m| !m.is_empty())
                .ok_or_else(|| "成员名不能为空".to_string())?;
            Ok(ValidatedItemMutation::SetAdd { member })
        }
        "set_replace" => {
            let old_member = request
                .old_member
                .clone()
                .filter(|m| !m.is_empty())
                .ok_or_else(|| "原成员名不能为空".to_string())?;
            let member = request
                .member
                .clone()
                .filter(|m| !m.is_empty())
                .ok_or_else(|| "新成员名不能为空".to_string())?;
            Ok(ValidatedItemMutation::SetReplace { old_member, member })
        }
        "set_del" => {
            let member = request
                .member
                .clone()
                .filter(|m| !m.is_empty())
                .ok_or_else(|| "要删除的成员名不能为空".to_string())?;
            Ok(ValidatedItemMutation::SetDel { member })
        }
        "set_ttl" => {
            let ttl = request
                .ttl
                .filter(|t| *t >= -1)
                .ok_or_else(|| "TTL 必须是 -1 或非负整数秒".to_string())?;
            Ok(ValidatedItemMutation::SetTtl { ttl })
        }
        _ => Err("不支持的 Redis 条目操作".to_string()),
    }
}

async fn verify_list_slot(
    session: &mut ActiveRedisSession,
    key: &str,
    index: i64,
    expected: &str,
) -> Result<(), String> {
    let (actual_opt, _) = query_key_cmd::<Option<Vec<u8>>>(session, key, {
        let mut c = cmd("LINDEX");
        c.arg(key).arg(index);
        c
    })
    .await?;
    match actual_opt {
        None => Err("列表索引已越界，可能已被其他端修改，请刷新后重试".to_string()),
        Some(bytes) => {
            let actual = String::from_utf8_lossy(&bytes);
            if actual != expected {
                return Err("列表该位置内容已变化，请刷新后再修改".to_string());
            }
            Ok(())
        }
    }
}

async fn mutate_item_execute(
    session: &mut ActiveRedisSession,
    key: &str,
    mutation: ValidatedItemMutation,
    safe_preview: Option<bool>,
) -> Result<RedisMutateItemResult, String> {
    let mut message: Option<String> = None;

    match mutation {
        ValidatedItemMutation::HashSet {
            field,
            value,
            old_field,
        } => {
            let mut c = cmd("HSET");
            c.arg(key).arg(&field).arg(&value);
            let _: Value = query_key_cmd(session, key, c).await?.0;
            if let Some(old) = old_field {
                if old != field {
                    let mut del = cmd("HDEL");
                    del.arg(key).arg(&old);
                    let _: Value = query_key_cmd(session, key, del).await?.0;
                }
            }
        }
        ValidatedItemMutation::HashDel { field } => {
            let mut del = cmd("HDEL");
            del.arg(key).arg(&field);
            let _: Value = query_key_cmd(session, key, del).await?.0;
        }
        ValidatedItemMutation::ZSetSet {
            member,
            score,
            old_member,
        } => {
            let mut c = cmd("ZADD");
            c.arg(key).arg(&score).arg(&member);
            let _: Value = query_key_cmd(session, key, c).await?.0;
            if let Some(old) = old_member {
                if old != member {
                    let mut rem = cmd("ZREM");
                    rem.arg(key).arg(&old);
                    let _: Value = query_key_cmd(session, key, rem).await?.0;
                }
            }
        }
        ValidatedItemMutation::ZSetDel { member } => {
            let mut rem = cmd("ZREM");
            rem.arg(key).arg(&member);
            let _: Value = query_key_cmd(session, key, rem).await?.0;
        }
        ValidatedItemMutation::ListSet {
            index,
            value,
            old_value,
        } => {
            if let Some(expected) = old_value {
                verify_list_slot(session, key, index, &expected).await?;
            }
            let mut c = cmd("LSET");
            c.arg(key).arg(index).arg(&value);
            let _: Value = query_key_cmd(session, key, c).await?.0;
        }
        ValidatedItemMutation::ListPush { value, head } => {
            let mut c = cmd(if head { "LPUSH" } else { "RPUSH" });
            c.arg(key).arg(&value);
            let _: Value = query_key_cmd(session, key, c).await?.0;
        }
        ValidatedItemMutation::ListDel { index, old_value } => {
            let sentinel = format!(
                "__blackcat_lrem_{}_{}__",
                std::process::id(),
                chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
            );
            let lua_script = "local cur = redis.call('LINDEX', KEYS[1], tonumber(ARGV[1])); if cur == false then return -2 end; if cur ~= ARGV[2] then return -1 end; redis.call('LSET', KEYS[1], tonumber(ARGV[1]), ARGV[3]); return redis.call('LREM', KEYS[1], 1, ARGV[3])";
            let mut eval_cmd = cmd("EVAL");
            eval_cmd
                .arg(lua_script)
                .arg(1)
                .arg(key)
                .arg(index)
                .arg(&old_value)
                .arg(&sentinel);
            match query_key_cmd::<i64>(session, key, eval_cmd).await {
                Ok((-2, _)) => {
                    return Err("列表索引已越界，可能已被其他端修改，请刷新后重试".to_string());
                }
                Ok((-1, _)) => {
                    return Err("列表该位置内容已变化，请刷新后再修改".to_string());
                }
                Ok((_, _)) => {}
                Err(err) => {
                    let lower = err.to_ascii_lowercase();
                    if lower.contains("noperm")
                        || lower.contains("unknown command")
                        || lower.contains("not allowed")
                    {
                        verify_list_slot(session, key, index, &old_value).await?;
                        let mut set_sentinel = cmd("LSET");
                        set_sentinel.arg(key).arg(index).arg(&sentinel);
                        let _: Value = query_key_cmd(session, key, set_sentinel).await?.0;
                        let mut rem_sentinel = cmd("LREM");
                        rem_sentinel.arg(key).arg(1).arg(&sentinel);
                        let _: Value = query_key_cmd(session, key, rem_sentinel).await?.0;
                    } else {
                        return Err(err);
                    }
                }
            }
        }
        ValidatedItemMutation::SetAdd { member } => {
            let mut c = cmd("SADD");
            c.arg(key).arg(&member);
            let (added, _) = query_key_cmd::<i64>(session, key, c).await?;
            if added == 0 {
                message = Some("该成员已存在于 Set 中".to_string());
            }
        }
        ValidatedItemMutation::SetReplace { old_member, member } => {
            if old_member != member {
                let mut add_cmd = cmd("SADD");
                add_cmd.arg(key).arg(&member);
                let _: Value = query_key_cmd(session, key, add_cmd).await?.0;
                let mut rem_cmd = cmd("SREM");
                rem_cmd.arg(key).arg(&old_member);
                let _: Value = query_key_cmd(session, key, rem_cmd).await?.0;
            }
        }
        ValidatedItemMutation::SetDel { member } => {
            let mut rem_cmd = cmd("SREM");
            rem_cmd.arg(key).arg(&member);
            let _: Value = query_key_cmd(session, key, rem_cmd).await?.0;
        }
        ValidatedItemMutation::SetTtl { ttl } => {
            if ttl < 0 {
                let mut c = cmd("PERSIST");
                c.arg(key);
                let _: Value = query_key_cmd(session, key, c).await?.0;
            } else {
                let mut c = cmd("EXPIRE");
                c.arg(key).arg(ttl);
                let _: Value = query_key_cmd(session, key, c).await?.0;
            }
        }
    }

    let (post_type, _) = query_key_cmd::<String>(session, key, {
        let mut c = cmd("TYPE");
        c.arg(key);
        c
    })
    .await?;
    if post_type == "none" {
        return Ok(RedisMutateItemResult {
            key_deleted: true,
            detail: None,
            message: Some("该 Key 已无剩余元素或已过期，已从 Redis 移除".to_string()),
        });
    }

    let detail = read_key_detail_internal(session, key, safe_preview).await?;
    Ok(RedisMutateItemResult {
        key_deleted: false,
        detail: Some(detail),
        message,
    })
}

#[tauri::command]
pub async fn redis_mutate_item(
    request: RedisMutateItemRequest,
    state: State<'_, AppState>,
) -> Result<RedisMutateItemResult, String> {
    let key = request.key.trim().to_string();
    let mutation = validate_mutate_item_request(&request)?;

    let mut session_arc = state
        .redis
        .get_or_connect_session(&request.connection_id, &state)
        .await?;

    let mut session = session_arc.lock().await;
    let actual_type = match query_key_cmd::<String>(&mut session, &key, {
        let mut c = cmd("TYPE");
        c.arg(&key);
        c
    })
    .await
    {
        Ok((t, _)) => t,
        Err(err) if is_recoverable_connection_error(&err) => {
            drop(session);
            session_arc = state
                .redis
                .reconnect_session(&request.connection_id, &state)
                .await?;
            session = session_arc.lock().await;
            query_key_cmd::<String>(&mut session, &key, {
                let mut c = cmd("TYPE");
                c.arg(&key);
                c
            })
            .await?
            .0
        }
        Err(err) => return Err(err),
    };

    if actual_type == "none" {
        return Err(format!("Key \"{key}\" 不存在或已过期"));
    }
    if let Some(expected_type) = mutation.expected_redis_type() {
        if actual_type != expected_type {
            return Err(format!(
                "Key \"{key}\" 类型已变更为 {actual_type}，请刷新后重试"
            ));
        }
    }

    match mutate_item_execute(&mut session, &key, mutation, request.safe_preview).await {
        Ok(result) => Ok(result),
        Err(err) => {
            drop(session);
            if is_recoverable_connection_error(&err) {
                state.redis.disconnect(&request.connection_id).await;
            }
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn redis_delete_key(
    connection_id: String,
    key: String,
    confirm: Option<bool>,
    state: State<'_, AppState>,
) -> Result<u64, String> {
    if !confirm.unwrap_or(false) {
        return Err("删除操作需要明确确认".to_string());
    }
    let session_arc = state
        .redis
        .get_or_connect_session(&connection_id, &state)
        .await?;
    let mut session = session_arc.lock().await;
    match query_key_cmd::<u64>(&mut session, &key, {
        let mut c = cmd("DEL");
        c.arg(&key);
        c
    })
    .await
    {
        Ok((deleted, _)) => Ok(deleted),
        Err(err) => {
            drop(session);
            if is_recoverable_connection_error(&err) {
                state.redis.disconnect(&connection_id).await;
            }
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn redis_analyze_memory(
    connection_id: String,
    pattern: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RedisMemoryAnalysisResult, String> {
    let (session_arc, _) = state
        .redis
        .get_healthy_session(&connection_id, &state)
        .await?;
    let node_snapshots: Vec<(String, MultiplexedConnection)> = {
        let session = session_arc.lock().await;
        session
            .nodes
            .iter()
            .map(|n| (n.display_addr.clone(), n.conn.clone()))
            .collect()
    };

    let pat = pattern
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "*".to_string());
    let scan_pattern = if pat.contains('*') || pat.contains('?') || pat.contains('[') {
        pat
    } else {
        format!("*{pat}*")
    };

    let node_total = node_snapshots.len().max(1);
    let mut total_scanned = 0_u64;
    let mut usage_errors = 0_u64;
    // Min-heap keeping Top 100 largest keys: Reverse((bytes, key, node))
    let mut top_heap: BinaryHeap<Reverse<(i64, String, String)>> = BinaryHeap::new();

    for (node_idx, (node_label, mut conn)) in node_snapshots.into_iter().enumerate() {
        let outcome = scan_single_node(
            conn.clone(),
            &scan_pattern,
            MEMORY_ANALYZE_MAX_KEYS_PER_NODE,
            MEMORY_ANALYZE_MAX_KEYS_PER_NODE,
            None,
            MEMORY_ANALYZE_BATCH_SIZE,
            5000,
            None,
            Some((&app, connection_id.clone(), node_label.clone(), node_idx, node_total)),
        )
        .await?;
        let keys = outcome.keys;
        total_scanned = total_scanned.saturating_add(outcome.total_scanned);

        for chunk in keys.chunks(MEMORY_ANALYZE_BATCH_SIZE) {
            let mut pipe = redis::pipe();
            for key in chunk {
                pipe.cmd("MEMORY").arg("USAGE").arg(key).arg("SAMPLES").arg(0);
            }
            let res: Result<Vec<Value>, _> = timeout(CMD_TIMEOUT, pipe.query_async(&mut conn))
                .await
                .map_err(|_| ())
                .and_then(|r| r.map_err(|_| ()));
            match res {
                Ok(values) => {
                    for (key, val) in chunk.iter().zip(values.iter()) {
                        let Some(bytes) = redis_value_to_i64(val) else {
                            usage_errors += 1;
                            continue;
                        };
                        top_heap.push(Reverse((bytes, key.clone(), node_label.clone())));
                        if top_heap.len() > 100 {
                            top_heap.pop();
                        }
                    }
                }
                Err(_) => {
                    usage_errors += chunk.len() as u64;
                }
            }
        }

        let percent = (((node_idx + 1) * 100) / node_total).min(100) as u8;
        let _ = app.emit(
            REDIS_MEMORY_PROGRESS_EVENT,
            RedisMemoryProgressPayload {
                connection_id: connection_id.clone(),
                node: node_label,
                node_index: node_idx,
                node_total,
                scanned: total_scanned,
                percent,
            },
        );
    }

    let mut usages: Vec<RedisMemoryUsageItem> = top_heap
        .into_iter()
        .map(|Reverse((bytes, key, node))| RedisMemoryUsageItem {
            key,
            node,
            bytes,
            human: format_bytes(bytes),
        })
        .collect();
    usages.sort_by(|a, b| b.bytes.cmp(&a.bytes));

    Ok(RedisMemoryAnalysisResult {
        usages,
        summary: RedisMemorySummary {
            scanned: total_scanned,
            nodes: node_total,
            usage_errors,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_slot_handles_plain_and_tagged_keys() {
        assert_eq!(redis_hash_slot("foo"), 12182);
        assert_eq!(redis_hash_slot("{foo}.bar"), redis_hash_slot("foo"));
        assert_eq!(redis_hash_slot("{user:100842}:profile"), redis_hash_slot("user:100842"));
        assert_eq!(redis_hash_slot("{}abc"), redis_hash_slot("{}abc"));
    }

    #[test]
    fn nat_mapping_rewrites_single_host_cluster_behind_lan_ip() {
        let raw = "\
node1 127.0.0.1:7001@17001 master - 0 0 1 connected 0-5460
node2 127.0.0.1:7002@17002 master - 0 0 2 connected 5461-10922
node3 127.0.0.1:7003@17003 master - 0 0 3 connected 10923-16383
node4 127.0.0.1:7004@17004 slave node1 0 0 1 connected
";
        let masters = parse_cluster_nodes(raw);
        assert_eq!(masters.len(), 3);
        assert_eq!(masters[0].slots, vec![(0, 5460)]);
        assert_eq!(masters[2].slots, vec![(10923, 16383)]);

        let nat = should_map_cluster_nodes_to_entry_host("192.168.1.243", &masters);
        assert_eq!(nat.get("127.0.0.1:7001").map(String::as_str), Some("192.168.1.243:7001"));
        assert_eq!(nat.get("127.0.0.1:7003").map(String::as_str), Some("192.168.1.243:7003"));

        // Multi-host real cluster is NOT rewritten.
        let multi = vec![
            ParsedClusterMaster { host: "10.0.0.1".into(), port: 6379, slots: vec![(0, 8000)] },
            ParsedClusterMaster { host: "10.0.0.2".into(), port: 6379, slots: vec![(8001, 16383)] },
        ];
        assert!(should_map_cluster_nodes_to_entry_host("10.0.0.1", &multi).is_empty());
    }

    #[test]
    fn parses_info_and_keyspace_statistics() {
        let info = "# Server\r\nredis_version:7.2.5\r\n# Keyspace\r\ndb0:keys=6240,expires=4810,avg_ttl=18420000\r\n";
        let map = parse_info_map(info);
        assert_eq!(map.get("redis_version").map(String::as_str), Some("7.2.5"));
        let ks = parse_keyspace_entries("192.168.1.243:7001", info);
        assert_eq!(ks.len(), 1);
        assert_eq!(ks[0].db, "db0");
        assert_eq!(ks[0].keys, 6240);
        assert_eq!(ks[0].expires, 4810);
        assert_eq!(ks[0].avg_ttl, 18420000);
    }

    #[test]
    fn round_robin_merge_interleaves_and_dedups_shards() {
        let merged = round_robin_merge(
            vec![
                vec![("a1".into(), 0), ("a2".into(), 0)],
                vec![("b1".into(), 1), ("a1".into(), 1), ("b2".into(), 1)],
            ],
            3,
        );
        assert_eq!(merged, vec![("a1".into(), 0), ("b1".into(), 1), ("a2".into(), 0)]);
    }

    #[test]
    fn describes_redis_urls_with_and_without_password() {
        assert_eq!(
            describe_url("redis://:s%40cret@192.168.1.243:7001").unwrap(),
            ("192.168.1.243".into(), 7001, String::new())
        );
        assert_eq!(
            describe_url("rediss://10.0.0.5").unwrap(),
            ("10.0.0.5".into(), 6379, String::new())
        );
    }

    #[test]
    fn transient_lan_error_matches_expected_routes_and_skips_auth_or_unrelated_codes() {
        assert!(is_transient_lan_error("No route to host (os error 65)"));
        assert!(is_transient_lan_error("Network is unreachable (os error 51)"));
        assert!(is_transient_lan_error("Host is unreachable"));
        assert!(is_transient_lan_error("Operation not permitted"));
        assert!(is_transient_lan_error("socket failure: OS Error 10065"));
        assert!(is_transient_lan_error("connect error: os error 10051 while dialing"));
        assert!(is_transient_lan_error("os error 113"));
        assert!(is_transient_lan_error("os error 101"));

        assert!(!is_transient_lan_error("WRONGPASS invalid username-password pair"));
        assert!(!is_transient_lan_error("Connection refused (os error 61)"));
        assert!(!is_transient_lan_error("os error 650"));
        assert!(!is_transient_lan_error("连接 192.168.1.243:7701 超时（10s）"));
    }

    #[test]
    fn matches_entry_endpoint_handles_case_trim_and_nat_mappings() {
        let cfg = RedisConnectionConfig {
            host: " 192.168.1.243 ".to_string(),
            port: 7701,
            username: None,
            password: None,
            tls: false,
            db: 0,
            mode: RedisMode::Cluster,
        };
        assert!(matches_entry_endpoint(&cfg, "192.168.1.243", 7701));
        assert!(!matches_entry_endpoint(&cfg, "192.168.1.243", 7702));
        assert!(!matches_entry_endpoint(&cfg, "192.168.1.244", 7701));

        let host_cfg = RedisConnectionConfig {
            host: "Redis.Local".to_string(),
            port: 7701,
            username: None,
            password: None,
            tls: false,
            db: 0,
            mode: RedisMode::Cluster,
        };
        assert!(matches_entry_endpoint(&host_cfg, "redis.local", 7701));

        let masters = vec![
            ParsedClusterMaster { host: "127.0.0.1".into(), port: 7701, slots: vec![(0, 5460)] },
            ParsedClusterMaster { host: "127.0.0.1".into(), port: 7702, slots: vec![(5461, 16383)] },
        ];
        let nat = should_map_cluster_nodes_to_entry_host("192.168.1.243", &masters);
        let mapped_entry = nat.get("127.0.0.1:7701").unwrap();
        let (mapped_host, mapped_port) = split_host_port(mapped_entry).unwrap();
        assert!(matches_entry_endpoint(&cfg, &mapped_host, mapped_port));
    }

    fn base_mutate_req(operation: &str, key_type: &str) -> RedisMutateItemRequest {
        RedisMutateItemRequest {
            connection_id: "redis-1".into(),
            key: "player:profile:100842".into(),
            key_type: key_type.into(),
            operation: operation.into(),
            field: None,
            old_field: None,
            value: None,
            member: None,
            old_member: None,
            score: None,
            index: None,
            old_value: None,
            position: None,
            ttl: None,
            safe_preview: None,
        }
    }

    #[test]
    fn validate_mutate_item_request_accepts_all_valid_operations_and_preserves_whitespace() {
        let mut hash_set = base_mutate_req("hash_set", "hash");
        hash_set.field = Some("  title ".into());
        hash_set.old_field = Some("old_title".into());
        hash_set.value = Some(" v ".into());
        assert_eq!(
            validate_mutate_item_request(&hash_set).unwrap(),
            ValidatedItemMutation::HashSet {
                field: "  title ".into(),
                value: " v ".into(),
                old_field: Some("old_title".into()),
            }
        );

        let mut hash_del = base_mutate_req("hash_del", "hash");
        hash_del.field = Some("title".into());
        assert_eq!(
            validate_mutate_item_request(&hash_del).unwrap(),
            ValidatedItemMutation::HashDel {
                field: "title".into(),
            }
        );

        let mut zset_set = base_mutate_req("zset_set", "zset");
        zset_set.member = Some("uid:1".into());
        zset_set.old_member = Some("uid:0".into());
        zset_set.score = Some(" 42.5 ".into());
        assert_eq!(
            validate_mutate_item_request(&zset_set).unwrap(),
            ValidatedItemMutation::ZSetSet {
                member: "uid:1".into(),
                score: "42.5".into(),
                old_member: Some("uid:0".into()),
            }
        );

        let mut zset_del = base_mutate_req("zset_del", "zset");
        zset_del.member = Some("uid:1".into());
        assert_eq!(
            validate_mutate_item_request(&zset_del).unwrap(),
            ValidatedItemMutation::ZSetDel {
                member: "uid:1".into(),
            }
        );

        let mut list_set = base_mutate_req("list_set", "list");
        list_set.index = Some(0);
        list_set.value = Some("updated".into());
        list_set.old_value = Some("prev".into());
        assert_eq!(
            validate_mutate_item_request(&list_set).unwrap(),
            ValidatedItemMutation::ListSet {
                index: 0,
                value: "updated".into(),
                old_value: Some("prev".into()),
            }
        );

        let mut list_push = base_mutate_req("list_push", "list");
        list_push.value = Some("head_item".into());
        list_push.position = Some("head".into());
        assert_eq!(
            validate_mutate_item_request(&list_push).unwrap(),
            ValidatedItemMutation::ListPush {
                value: "head_item".into(),
                head: true,
            }
        );

        let mut list_del = base_mutate_req("list_del", "list");
        list_del.index = Some(2);
        list_del.old_value = Some("gone".into());
        assert_eq!(
            validate_mutate_item_request(&list_del).unwrap(),
            ValidatedItemMutation::ListDel {
                index: 2,
                old_value: "gone".into(),
            }
        );

        let mut set_add = base_mutate_req("set_add", "set");
        set_add.member = Some("m1".into());
        assert_eq!(
            validate_mutate_item_request(&set_add).unwrap(),
            ValidatedItemMutation::SetAdd { member: "m1".into() }
        );

        let mut set_replace = base_mutate_req("set_replace", "set");
        set_replace.old_member = Some("m1".into());
        set_replace.member = Some("m2".into());
        assert_eq!(
            validate_mutate_item_request(&set_replace).unwrap(),
            ValidatedItemMutation::SetReplace {
                old_member: "m1".into(),
                member: "m2".into(),
            }
        );

        let mut set_del = base_mutate_req("set_del", "set");
        set_del.member = Some("m2".into());
        assert_eq!(
            validate_mutate_item_request(&set_del).unwrap(),
            ValidatedItemMutation::SetDel { member: "m2".into() }
        );

        let mut set_ttl = base_mutate_req("set_ttl", "hash");
        set_ttl.ttl = Some(-1);
        assert_eq!(
            validate_mutate_item_request(&set_ttl).unwrap(),
            ValidatedItemMutation::SetTtl { ttl: -1 }
        );
    }

    #[test]
    fn validate_mutate_item_request_rejects_invalid_inputs() {
        let mut empty_key = base_mutate_req("hash_set", "hash");
        empty_key.key = "   ".into();
        empty_key.field = Some("a".into());
        assert!(validate_mutate_item_request(&empty_key).is_err());

        let mut empty_field = base_mutate_req("hash_set", "hash");
        empty_field.field = Some(String::new());
        assert!(validate_mutate_item_request(&empty_field).is_err());

        for bad_score in ["abc", "NaN", "inf", "-inf"] {
            let mut req = base_mutate_req("zset_set", "zset");
            req.member = Some("u1".into());
            req.score = Some(bad_score.into());
            assert!(validate_mutate_item_request(&req).is_err());
        }

        let mut neg_index = base_mutate_req("list_set", "list");
        neg_index.index = Some(-1);
        assert!(validate_mutate_item_request(&neg_index).is_err());

        let mut bad_pos = base_mutate_req("list_push", "list");
        bad_pos.position = Some("middle".into());
        assert!(validate_mutate_item_request(&bad_pos).is_err());

        let mut missing_old = base_mutate_req("list_del", "list");
        missing_old.index = Some(0);
        assert!(validate_mutate_item_request(&missing_old).is_err());

        let mut bad_ttl = base_mutate_req("set_ttl", "hash");
        bad_ttl.ttl = Some(-2);
        assert!(validate_mutate_item_request(&bad_ttl).is_err());

        let unknown = base_mutate_req("bogus", "hash");
        assert!(validate_mutate_item_request(&unknown).is_err());
    }

    #[test]
    fn build_scan_glob_handles_plain_wildcards_explicit_brackets_and_unicode() {
        assert_eq!(build_scan_glob(""), ("*".into(), false));
        assert_eq!(build_scan_glob(" * "), ("*".into(), false));
        assert_eq!(
            build_scan_glob("union"),
            ("*[uU][nN][iI][oO][nN]*".into(), true)
        );
        assert_eq!(
            build_scan_glob("player:100842"),
            ("*[pP][lL][aA][yY][eE][rR]:100842*".into(), true)
        );
        assert_eq!(
            build_scan_glob("union*"),
            ("[uU][nN][iI][oO][nN]*".into(), false)
        );
        assert_eq!(
            build_scan_glob("u?ion"),
            ("[uU]?[iI][oO][nN]".into(), false)
        );
        assert_eq!(
            build_scan_glob("user:[0-9]*"),
            ("user:[0-9]*".into(), false)
        );
        assert_eq!(build_scan_glob("公会_union"), ("*公会_[uU][nN][iI][oO][nN]*".into(), true));
    }

    #[test]
    fn rank_key_match_orders_exact_prefix_and_contains_with_case_priority() {
        let query = "union";
        let mut keys = vec![
            "player:Union:1",
            "player:union:1",
            "Union:1",
            "union:1",
            "UNION",
            "union",
        ];
        keys.sort_by_key(|k| rank_key_match(k, query));
        assert_eq!(
            keys,
            vec![
                "union",
                "UNION",
                "union:1",
                "Union:1",
                "player:union:1",
                "player:Union:1",
            ]
        );
    }

    #[test]
    fn matches_type_filter_handles_native_and_json_aliases() {
        assert!(matches_type_filter("string", "string"));
        assert!(matches_type_filter("HASH", "hash"));
        assert!(!matches_type_filter("hash", "string"));
        assert!(matches_type_filter("ReJSON-RL", "ReJSON-RL"));
        assert!(matches_type_filter("ReJSON-RL", "json"));
        assert!(matches_type_filter("json", "ReJSON-RL"));
    }

    #[test]
    fn recoverable_connection_error_classifies_transport_vs_auth_and_command_errors() {
        assert!(is_recoverable_connection_error("Broken pipe (os error 32)"));
        assert!(is_recoverable_connection_error("Connection reset by peer"));
        assert!(is_recoverable_connection_error("unexpected eof"));
        assert!(is_recoverable_connection_error("SCAN 命令执行超时"));
        assert!(is_recoverable_connection_error("channel closed"));

        assert!(!is_recoverable_connection_error("WRONGPASS invalid username-password pair"));
        assert!(!is_recoverable_connection_error("NOAUTH Authentication required"));
        assert!(!is_recoverable_connection_error("NOPERM User has no permissions to run the 'scan' command"));
        assert!(!is_recoverable_connection_error("ERR syntax error"));
        assert!(!is_recoverable_connection_error("WRONGTYPE Operation against a key holding the wrong kind of value"));
    }

    #[test]
    fn scan_type_unsupported_error_detects_redis5_syntax_fallback() {
        assert!(is_scan_type_unsupported_error("ERR syntax error"));
        assert!(is_scan_type_unsupported_error("ERR wrong number of arguments for 'scan' command"));
        assert!(!is_scan_type_unsupported_error("NOPERM this user has no permissions"));
        assert!(!is_scan_type_unsupported_error("Broken pipe"));
    }

    #[test]
    fn finalize_cluster_scan_errors_on_total_failure_and_warns_on_partial_or_truncated() {
        let total_fail = ClusterScanBatch {
            candidates: Vec::new(),
            node_errors: vec![
                ("192.168.1.243:7701".into(), "SCAN 命令执行超时".into()),
                ("192.168.1.243:7702".into(), "Broken pipe".into()),
            ],
            truncated_nodes: Vec::new(),
            scanned_nodes: 0,
            total_nodes: 2,
        };
        let err = finalize_cluster_scan(total_fail, 50).unwrap_err();
        assert!(err.contains("2/2 个节点异常"));

        let partial = ClusterScanBatch {
            candidates: vec![("k1".into(), 0), ("k2".into(), 0), ("k3".into(), 0)],
            node_errors: vec![("192.168.1.243:7702".into(), "Broken pipe".into())],
            truncated_nodes: vec!["192.168.1.243:7701".into()],
            scanned_nodes: 1,
            total_nodes: 2,
        };
        let (keys, warnings, truncated, partial_failure, scanned_nodes, total_nodes) =
            finalize_cluster_scan(partial, 2).unwrap();
        assert_eq!(keys.len(), 2);
        assert!(truncated);
        assert!(partial_failure);
        assert_eq!(scanned_nodes, 1);
        assert_eq!(total_nodes, 2);
        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].contains("192.168.1.243:7702"));
        assert!(warnings[1].contains("单次扫描上限"));
    }
}
