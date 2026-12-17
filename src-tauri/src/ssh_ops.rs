//! Native SSH, SFTP, and Linux server monitoring engine for Blackcat using russh.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use chrono::DateTime;
use encoding_rs::{Encoding, GBK, UTF_8};
use reqwest::Url;
use russh::{
    client::{self, Config, Handle},
    keys::{decode_secret_key, HashAlg, PrivateKeyWithHashAlg},
    ChannelMsg, Disconnect,
};
use russh_sftp::client::SftpSession;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, Mutex},
    time::timeout,
};
use uuid::Uuid;

use crate::types::{AppState, DatabaseKind, OpsConnectionOptions};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const EXEC_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_CHUNK_SIZE: usize = 64 * 1024;
const PROGRESS_THROTTLE: Duration = Duration::from_millis(180);
const MAX_EXTERNAL_EDIT_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_PREVIEW_LINES: usize = 500;
const SSH_DATA_EVENT: &str = "ssh-data";
const SSH_CLOSE_EVENT: &str = "ssh-close";
const SSH_ERROR_EVENT: &str = "ssh-error";
const SSH_TRANSFER_EVENT: &str = "ssh-transfer";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshAuthType {
    Password,
    PrivateKey,
}

impl SshAuthType {
    pub fn from_option(value: Option<&str>) -> Self {
        match value.map(str::trim).unwrap_or("").to_ascii_lowercase().as_str() {
            "privatekey" | "private_key" | "key" => Self::PrivateKey,
            _ => Self::Password,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SshConnectionConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_type: SshAuthType,
    pub password: Option<String>,
    pub private_key: Option<String>,
    pub passphrase: Option<String>,
    pub charset: String,
}

impl SshConnectionConfig {
    pub fn from_url_and_options(
        raw_url: &str,
        options: Option<&OpsConnectionOptions>,
    ) -> Result<Self, String> {
        let parsed = Url::parse(raw_url.trim())
            .map_err(|e| format!("SSH 连接地址无效: {e}"))?;
        let host = parsed
            .host_str()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .ok_or_else(|| "SSH 主机地址不能为空".to_string())?
            .to_string();
        let port = parsed.port().unwrap_or(22);
        let username = if parsed.username().is_empty() {
            "root".to_string()
        } else {
            decode_percent_component(parsed.username())
        };
        let password = parsed.password().map(decode_percent_component);
        let auth_type = SshAuthType::from_option(
            options.and_then(|o| o.ssh_auth_type.as_deref()),
        );
        let private_key = options
            .and_then(|o| o.ssh_private_key.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let passphrase = options
            .and_then(|o| o.ssh_passphrase.as_deref())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let charset = match options
            .and_then(|o| o.ssh_charset.as_deref())
            .map(str::trim)
            .unwrap_or("utf8")
            .to_ascii_lowercase()
            .as_str()
        {
            "gbk" => "gbk".to_string(),
            _ => "utf8".to_string(),
        };

        Ok(Self {
            host,
            port,
            username,
            auth_type,
            password,
            private_key,
            passphrase,
            charset,
        })
    }
}

pub fn describe_url(raw_url: &str) -> Result<(String, u16, String), String> {
    let parsed = Url::parse(raw_url.trim())
        .map_err(|e| format!("SSH 连接地址无效: {e}"))?;
    let host = parsed
        .host_str()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "SSH 主机地址不能为空".to_string())?
        .to_string();
    let port = parsed.port().unwrap_or(22);
    let username = if parsed.username().is_empty() {
        "root".to_string()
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

#[derive(Clone, Default)]
struct BlackcatSshHandler;

impl client::Handler for BlackcatSshHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &russh::keys::ssh_key::PublicKey,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

enum PtyControl {
    Write(Vec<u8>),
    Resize { cols: u32, rows: u32 },
    Close,
}

struct ActiveSshSession {
    connection_id: String,
    config: SshConnectionConfig,
    handle: Arc<Handle<BlackcatSshHandler>>,
    pty_tx: mpsc::UnboundedSender<PtyControl>,
    sftp: Mutex<Option<Arc<SftpSession>>>,
}

#[derive(Default)]
pub struct SshManager {
    sessions: Mutex<HashMap<String, Arc<ActiveSshSession>>>,
    transfer_cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SshDataPayload {
    session_id: String,
    data: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SshClosePayload {
    session_id: String,
    reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SshErrorPayload {
    session_id: String,
    message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConnectSessionResult {
    pub session_id: String,
    pub connected: bool,
    pub cwd: String,
    pub charset: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshDirEntry {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size: u64,
    pub mtime: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshFilePreview {
    pub file_path: String,
    pub content: String,
    pub truncated: bool,
    pub total_lines: usize,
    pub preview_line_limit: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshTransferTask {
    pub transfer_id: String,
    pub connection_id: String,
    pub remote_path: String,
    pub local_path: String,
    pub status: String,
    pub transferred_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_second: u64,
    pub message: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshSystemMonitor {
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub hostname: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshCpuMonitor {
    pub load_avg: String,
    pub cores: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SshMemoryMonitor {
    pub total_mb: u64,
    pub used_mb: u64,
    pub free_mb: u64,
    pub used_percent: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshNetworkMonitor {
    pub name: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshDiskMonitor {
    pub filesystem: String,
    pub total: String,
    pub used: String,
    pub free: String,
    pub used_percent: String,
    pub mount: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshDiskIoMonitor {
    pub name: String,
    pub read_sectors: u64,
    pub write_sectors: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshTraceMonitor {
    pub raw: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshMonitorSnapshot {
    pub time: i64,
    pub system: SshSystemMonitor,
    pub cpu: SshCpuMonitor,
    pub memory: SshMemoryMonitor,
    pub networks: Vec<SshNetworkMonitor>,
    pub disks: Vec<SshDiskMonitor>,
    pub disk_io: Vec<SshDiskIoMonitor>,
    pub trace: SshTraceMonitor,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalEditorInfo {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalEditHandle {
    pub temp_path: String,
}

fn format_ssh_error(err: &dyn std::fmt::Display) -> String {
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("connection refused") || lower.contains("actively refused") {
        return format!("无法连接到 SSH 服务器，请检查主机和端口（{msg}）");
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return format!("SSH 连接超时：{msg}");
    }
    if lower.contains("decrypt") || lower.contains("passphrase") || lower.contains("encrypted") {
        return format!("私钥解密失败，请检查私钥内容或口令是否正确（{msg}）");
    }
    if lower.contains("authentication") || lower.contains("publickey") || lower.contains("permission denied") {
        return format!("SSH 认证失败：请检查用户名、密码或私钥（{msg}）");
    }
    msg
}

async fn connect_and_authenticate(config: &SshConnectionConfig) -> Result<Handle<BlackcatSshHandler>, String> {
    let client_cfg = Arc::new(Config {
        keepalive_interval: Some(Duration::from_secs(20)),
        keepalive_max: 3,
        inactivity_timeout: None,
        ..Default::default()
    });
    let target = (config.host.as_str(), config.port);
    let mut handle = timeout(CONNECT_TIMEOUT, client::connect(client_cfg, target, BlackcatSshHandler))
        .await
        .map_err(|_| format!("连接 SSH {}:{} 超时（12s）", config.host, config.port))?
        .map_err(|e| format_ssh_error(&e))?;

    match config.auth_type {
        SshAuthType::PrivateKey => {
            let key_pem = config
                .private_key
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "请提供 SSH 私钥内容".to_string())?;
            let key_pair = decode_secret_key(key_pem, config.passphrase.as_deref())
                .map_err(|e| format_ssh_error(&e))?;
            let best_rsa_hash = if key_pair.algorithm().is_rsa() {
                handle
                    .best_supported_rsa_hash()
                    .await
                    .ok()
                    .flatten()
                    .flatten()
                    .or(Some(HashAlg::Sha512))
            } else {
                None
            };
            let auth_key = PrivateKeyWithHashAlg::new(Arc::new(key_pair), best_rsa_hash);
            let res = timeout(
                CONNECT_TIMEOUT,
                handle.authenticate_publickey(&config.username, auth_key),
            )
            .await
            .map_err(|_| "SSH 私钥认证超时".to_string())?
            .map_err(|e| format_ssh_error(&e))?;
            if !res.success() {
                return Err("SSH 认证失败：私钥未被服务器接受".to_string());
            }
        }
        SshAuthType::Password => {
            let password = config.password.as_deref().unwrap_or("");
            let res = timeout(
                CONNECT_TIMEOUT,
                handle.authenticate_password(&config.username, password),
            )
            .await
            .map_err(|_| "SSH 密码认证超时".to_string())?
            .map_err(|e| format_ssh_error(&e))?;
            if !res.success() {
                // Fallback to keyboard-interactive (common with PAM SSHD)
                let kb_res = timeout(
                    CONNECT_TIMEOUT,
                    handle.authenticate_keyboard_interactive_start(&config.username, None),
                )
                .await
                .map_err(|_| "SSH 认证超时".to_string())?
                .map_err(|e| format_ssh_error(&e))?;
                match kb_res {
                    client::KeyboardInteractiveAuthResponse::Success => {}
                    client::KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                        let responses = vec![password.to_string(); prompts.len()];
                        let done = timeout(
                            CONNECT_TIMEOUT,
                            handle.authenticate_keyboard_interactive_respond(responses),
                        )
                        .await
                        .map_err(|_| "SSH 键盘交互认证超时".to_string())?
                        .map_err(|e| format_ssh_error(&e))?;
                        if !matches!(done, client::KeyboardInteractiveAuthResponse::Success) {
                            return Err("SSH 认证失败：用户名或密码错误".to_string());
                        }
                    }
                    client::KeyboardInteractiveAuthResponse::Failure { .. } => {
                        return Err("SSH 认证失败：用户名或密码错误".to_string());
                    }
                }
            }
        }
    }

    Ok(handle)
}

pub async fn test_connection(config: &SshConnectionConfig) -> Result<(), String> {
    let handle = connect_and_authenticate(config).await?;
    let _ = handle
        .disconnect(Disconnect::ByApplication, "", "en")
        .await;
    Ok(())
}

fn charset_encoding(charset: &str) -> &'static Encoding {
    if charset.eq_ignore_ascii_case("gbk") {
        GBK
    } else {
        UTF_8
    }
}

fn decode_bytes(bytes: &[u8], charset: &str) -> String {
    let encoding = charset_encoding(charset);
    let (decoded, _, _) = encoding.decode(bytes);
    decoded.into_owned()
}

fn encode_string(text: &str, charset: &str) -> Vec<u8> {
    let encoding = charset_encoding(charset);
    let (encoded, _, _) = encoding.encode(text);
    encoded.into_owned()
}

pub fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn normalize_linux_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    if replaced.is_empty() {
        return "/".to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", parts.join("/"))
    }
}

pub fn join_linux_path(parent: &str, name: &str) -> String {
    let clean_name = name.trim().trim_matches('/');
    let norm_parent = normalize_linux_path(parent);
    if clean_name.is_empty() {
        norm_parent
    } else if norm_parent == "/" {
        format!("/{clean_name}")
    } else {
        format!("{norm_parent}/{clean_name}")
    }
}

pub fn is_dir_delete_allowed(dir_path: &str, whitelist: &[String]) -> bool {
    let normalized = normalize_linux_path(dir_path);
    if normalized == "/" || dir_path.contains("..") {
        return false;
    }
    whitelist.iter().any(|root| {
        let root_norm = normalize_linux_path(root);
        if root_norm == "/" || normalized == root_norm {
            return false;
        }
        normalized.starts_with(&format!("{root_norm}/"))
    })
}

async fn exec_remote_command(
    handle: &Handle<BlackcatSshHandler>,
    command: &str,
    charset: &str,
    max_wait: Duration,
) -> Result<(String, i32), String> {
    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|e| format!("打开 SSH 执行通道失败: {e}"))?;
    channel
        .exec(true, command)
        .await
        .map_err(|e| format!("执行远程命令失败: {e}"))?;

    let mut stdout_bytes = Vec::new();
    let mut stderr_bytes = Vec::new();
    let mut exit_code: i32 = 0;

    let collect = async {
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => stdout_bytes.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, ext } if ext == 1 => {
                    stderr_bytes.extend_from_slice(&data);
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    exit_code = exit_status as i32;
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
    };

    if timeout(max_wait, collect).await.is_err() {
        let _ = channel.close().await;
        return Err("远程命令执行超时".to_string());
    }

    let text = if stdout_bytes.is_empty() && !stderr_bytes.is_empty() {
        decode_bytes(&stderr_bytes, charset)
    } else {
        decode_bytes(&stdout_bytes, charset)
    };
    Ok((text, exit_code))
}

impl ActiveSshSession {
    async fn get_sftp(&self) -> Result<Arc<SftpSession>, String> {
        let mut guard = self.sftp.lock().await;
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| format!("打开 SFTP 通道失败: {e}"))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| format!("启动 SFTP 子系统失败: {e}"))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| format!("初始化 SFTP 会话失败: {e}"))?;
        let arc = Arc::new(sftp);
        *guard = Some(arc.clone());
        Ok(arc)
    }
}

impl SshManager {
    async fn resolve_session(&self, session_id: &str) -> Result<Arc<ActiveSshSession>, String> {
        self.sessions
            .lock()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| "SSH 会话未连接或已断开".to_string())
    }

    pub async fn disconnect_session(&self, session_id: &str) {
        if let Some(session) = self.sessions.lock().await.remove(session_id) {
            let _ = session.pty_tx.send(PtyControl::Close);
            let _ = session
                .handle
                .disconnect(Disconnect::ByApplication, "", "en")
                .await;
        }
    }

    pub async fn disconnect_connection(&self, connection_id: &str) {
        let removed: Vec<Arc<ActiveSshSession>> = {
            let mut guard = self.sessions.lock().await;
            let keys: Vec<String> = guard
                .iter()
                .filter_map(|(k, v)| (v.connection_id == connection_id).then(|| k.clone()))
                .collect();
            keys.into_iter().filter_map(|k| guard.remove(&k)).collect()
        };
        for session in removed {
            let _ = session.pty_tx.send(PtyControl::Close);
            let _ = session
                .handle
                .disconnect(Disconnect::ByApplication, "", "en")
                .await;
        }
        let cancels = self.transfer_cancels.lock().await;
        for flag in cancels.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

fn build_monitor_command(host: &str) -> String {
    let quoted_host = shell_single_quote(host);
    format!(
        "printf '__SYS__\\n'; printf 'hostname='; hostname 2>/dev/null; printf 'kernel='; uname -r 2>/dev/null; printf 'arch='; uname -m 2>/dev/null; if [ -r /etc/os-release ]; then grep -E '^(PRETTY_NAME|NAME|VERSION)=' /etc/os-release; fi; printf '__LOAD__ '; cat /proc/loadavg 2>/dev/null; printf '\\n__CPU__ '; nproc 2>/dev/null || grep -c ^processor /proc/cpuinfo 2>/dev/null; printf '\\n__MEM__\\n'; cat /proc/meminfo 2>/dev/null; printf '__NET__\\n'; cat /proc/net/dev 2>/dev/null; printf '__DISK__\\n'; df -hP 2>/dev/null; printf '__DISKIO__\\n'; cat /proc/diskstats 2>/dev/null; printf '__TRACE__\\n'; if command -v traceroute >/dev/null 2>&1; then traceroute -n -w 1 -q 1 -m 12 {quoted_host} 2>&1 | head -n 16; elif command -v tracepath >/dev/null 2>&1; then tracepath -n -m 12 {quoted_host} 2>&1 | head -n 16; else ping -c 2 -W 1 {quoted_host} 2>&1; fi"
    )
}

fn get_section<'a>(output: &'a str, start: &str, end: &str) -> &'a str {
    let Some(start_idx) = output.find(start) else {
        return "";
    };
    let rest = &output[start_idx + start.len()..];
    if end.is_empty() {
        return rest.trim();
    }
    match rest.find(end) {
        Some(end_idx) => rest[..end_idx].trim(),
        None => rest.trim(),
    }
}

fn parse_kv(section: &str, key: &str) -> String {
    let prefix = format!("{key}=");
    for line in section.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix(&prefix) {
            return val.trim().trim_matches('"').to_string();
        }
    }
    String::new()
}

pub fn parse_monitor_output(output: &str, now_ms: i64) -> SshMonitorSnapshot {
    let sys_sec = get_section(output, "__SYS__", "__LOAD__");
    let pretty_name = parse_kv(sys_sec, "PRETTY_NAME");
    let name = parse_kv(sys_sec, "NAME");
    let version = parse_kv(sys_sec, "VERSION");
    let os = [pretty_name, name, version]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| "未知系统".to_string());
    let kernel = match parse_kv(sys_sec, "kernel") {
        s if s.is_empty() => "-".to_string(),
        s => s,
    };
    let arch = match parse_kv(sys_sec, "arch") {
        s if s.is_empty() => "-".to_string(),
        s => s,
    };
    let hostname = match parse_kv(sys_sec, "hostname") {
        s if s.is_empty() => "-".to_string(),
        s => s,
    };

    let load_sec = get_section(output, "__LOAD__", "__CPU__");
    let load_avg = load_sec.lines().next().unwrap_or("").trim().to_string();
    let cpu_sec = get_section(output, "__CPU__", "__MEM__");
    let cores = cpu_sec
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1)
        .max(1);

    let mem_sec = get_section(output, "__MEM__", "__NET__");
    let mut total_kb = 0_u64;
    let mut available_kb = 0_u64;
    let mut free_kb = 0_u64;
    for line in mem_sec.lines() {
        let mut parts = line.split_whitespace();
        let Some(k) = parts.next() else { continue };
        let Some(v) = parts.next().and_then(|s| s.parse::<u64>().ok()) else { continue };
        match k {
            "MemTotal:" => total_kb = v,
            "MemAvailable:" => available_kb = v,
            "MemFree:" => free_kb = v,
            _ => {}
        }
    }
    let avail = if available_kb > 0 { available_kb } else { free_kb };
    let used_kb = total_kb.saturating_sub(avail);
    let used_percent = if total_kb > 0 {
        ((used_kb as f64 * 10000.0 / total_kb as f64).round()) / 100.0
    } else {
        0.0
    };

    let net_sec = get_section(output, "__NET__", "__DISK__");
    let mut networks = Vec::new();
    for line in net_sec.lines() {
        let Some((iface, rest)) = line.trim().split_once(':') else {
            continue;
        };
        let iface_name = iface.trim();
        if iface_name == "lo" || iface_name.is_empty() {
            continue;
        }
        let nums: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|s| s.parse::<u64>().ok())
            .collect();
        if nums.len() >= 9 {
            networks.push(SshNetworkMonitor {
                name: iface_name.to_string(),
                rx_bytes: nums[0],
                tx_bytes: nums[8],
            });
        }
    }

    let disk_sec = get_section(output, "__DISK__", "__DISKIO__");
    let mut disks = Vec::new();
    for line in disk_sec.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 6 {
            continue;
        }
        disks.push(SshDiskMonitor {
            filesystem: parts[0].to_string(),
            total: parts[1].to_string(),
            used: parts[2].to_string(),
            free: parts[3].to_string(),
            used_percent: parts[4].to_string(),
            mount: parts[5..].join(" "),
        });
    }

    let diskio_sec = get_section(output, "__DISKIO__", "__TRACE__");
    let mut disk_io = Vec::new();
    for line in diskio_sec.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 14 {
            continue;
        }
        let dev = parts[2];
        if dev.starts_with("loop") || dev.starts_with("ram") {
            continue;
        }
        disk_io.push(SshDiskIoMonitor {
            name: dev.to_string(),
            read_sectors: parts[5].parse::<u64>().unwrap_or(0),
            write_sectors: parts[9].parse::<u64>().unwrap_or(0),
        });
    }

    let trace_sec = get_section(output, "__TRACE__", "");
    let trace_raw = if trace_sec.is_empty() {
        "未获取到路由跟踪输出".to_string()
    } else {
        trace_sec.to_string()
    };

    SshMonitorSnapshot {
        time: now_ms,
        system: SshSystemMonitor {
            os,
            kernel,
            arch,
            hostname,
        },
        cpu: SshCpuMonitor { load_avg, cores },
        memory: SshMemoryMonitor {
            total_mb: (total_kb + 512) / 1024,
            used_mb: (used_kb + 512) / 1024,
            free_mb: (avail + 512) / 1024,
            used_percent,
        },
        networks,
        disks,
        disk_io,
        trace: SshTraceMonitor { raw: trace_raw },
    }
}

fn format_mtime(secs: Option<u32>) -> String {
    let Some(ts) = secs else {
        return "-".to_string();
    };
    DateTime::from_timestamp(i64::from(ts), 0)
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "-".to_string())
}

fn emit_transfer(app: &AppHandle, task: &SshTransferTask) {
    let _ = app.emit(SSH_TRANSFER_EVENT, task);
}

#[tauri::command]
pub async fn ssh_connect_session(
    connection_id: String,
    session_id: String,
    cols: Option<u32>,
    rows: Option<u32>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SshConnectSessionResult, String> {
    let (url, ops_options) = {
        let rt = state.runtime.lock().await;
        let connection = rt
            .connections
            .get(&connection_id)
            .ok_or_else(|| "SSH 连接不存在".to_string())?;
        if connection.kind != DatabaseKind::Ssh {
            return Err(connection.kind.unsupported_feature("SSH 终端"));
        }
        let url = connection
            .ssh_url
            .clone()
            .ok_or_else(|| "SSH 连接地址未配置".to_string())?;
        (url, connection.ops_options.clone())
    };
    let config = SshConnectionConfig::from_url_and_options(&url, ops_options.as_ref())?;
    let handle = Arc::new(connect_and_authenticate(&config).await?);

    let cwd = match exec_remote_command(&handle, "pwd", &config.charset, Duration::from_secs(5)).await {
        Ok((out, 0)) => {
            let line = out.lines().next().unwrap_or("").trim();
            if line.starts_with('/') {
                line.to_string()
            } else {
                "/".to_string()
            }
        }
        _ => "/".to_string(),
    };

    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|e| format!("打开 SSH 终端通道失败: {e}"))?;
    let init_cols = cols.unwrap_or(100).max(20);
    let init_rows = rows.unwrap_or(28).max(5);
    channel
        .request_pty(true, "xterm-256color", init_cols, init_rows, 0, 0, &[])
        .await
        .map_err(|e| format!("申请 PTY 终端失败: {e}"))?;
    channel
        .request_shell(true)
        .await
        .map_err(|e| format!("启动远程 Shell 失败: {e}"))?;

    let (pty_tx, mut pty_rx) = mpsc::unbounded_channel::<PtyControl>();
    let charset_for_task = config.charset.clone();
    let app_for_task = app.clone();
    let sid_for_task = session_id.clone();

    tokio::spawn(async move {
        let mut decoder = charset_encoding(&charset_for_task).new_decoder();
        let mut close_reason = "远程终端已关闭".to_string();
        loop {
            tokio::select! {
                ctrl = pty_rx.recv() => {
                    match ctrl {
                        Some(PtyControl::Write(bytes)) => {
                            if let Err(err) = channel.data(&bytes[..]).await {
                                let _ = app_for_task.emit(SSH_ERROR_EVENT, SshErrorPayload {
                                    session_id: sid_for_task.clone(),
                                    message: format!("发送终端输入失败: {err}"),
                                });
                                break;
                            }
                        }
                        Some(PtyControl::Resize { cols, rows }) => {
                            let _ = channel.window_change(cols, rows, 0, 0).await;
                        }
                        Some(PtyControl::Close) | None => {
                            let _ = channel.eof().await;
                            let _ = channel.close().await;
                            close_reason = "会话已关闭".to_string();
                            break;
                        }
                    }
                }
                msg = channel.wait() => {
                    match msg {
                        Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                            let mut out = String::with_capacity(data.len() + 16);
                            let (_, _, _) = decoder.decode_to_string(&data, &mut out, false);
                            if !out.is_empty() {
                                let _ = app_for_task.emit(SSH_DATA_EVENT, SshDataPayload {
                                    session_id: sid_for_task.clone(),
                                    data: out,
                                });
                            }
                        }
                        Some(ChannelMsg::ExitStatus { exit_status }) => {
                            close_reason = format!("Shell 已退出（状态码 {exit_status}）");
                        }
                        Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }
        let mut tail = String::new();
        let _ = decoder.decode_to_string(&[], &mut tail, true);
        if !tail.is_empty() {
            let _ = app_for_task.emit(
                SSH_DATA_EVENT,
                SshDataPayload {
                    session_id: sid_for_task.clone(),
                    data: tail,
                },
            );
        }
        let _ = app_for_task.emit(
            SSH_CLOSE_EVENT,
            SshClosePayload {
                session_id: sid_for_task,
                reason: close_reason,
            },
        );
    });

    state.ssh.disconnect_session(&session_id).await;
    let active = Arc::new(ActiveSshSession {
        connection_id,
        config: config.clone(),
        handle,
        pty_tx,
        sftp: Mutex::new(None),
    });
    state
        .ssh
        .sessions
        .lock()
        .await
        .insert(session_id.clone(), active);

    Ok(SshConnectSessionResult {
        session_id,
        connected: true,
        cwd,
        charset: config.charset,
    })
}

#[tauri::command]
pub async fn ssh_disconnect_session(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.ssh.disconnect_session(&session_id).await;
    Ok(())
}

#[tauri::command]
pub async fn ssh_write(
    session_id: String,
    data: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let bytes = encode_string(&data, &session.config.charset);
    session
        .pty_tx
        .send(PtyControl::Write(bytes))
        .map_err(|_| "SSH 终端输入通道已关闭".to_string())
}

#[tauri::command]
pub async fn ssh_resize(
    session_id: String,
    cols: u32,
    rows: u32,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let _ = session.pty_tx.send(PtyControl::Resize {
        cols: cols.max(10),
        rows: rows.max(4),
    });
    Ok(())
}

#[tauri::command]
pub async fn ssh_list_dir(
    session_id: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<Vec<SshDirEntry>, String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let sftp = session.get_sftp().await?;
    let norm = normalize_linux_path(&path);
    let read_dir = sftp
        .read_dir(&norm)
        .await
        .map_err(|e| format!("读取目录 {norm} 失败: {e}"))?;
    let mut entries = Vec::new();
    for item in read_dir {
        let name = item.file_name();
        if name == "." || name == ".." || name.is_empty() {
            continue;
        }
        let meta = item.metadata();
        let is_dir = item.file_type().is_dir() || meta.is_dir();
        entries.push(SshDirEntry {
            path: join_linux_path(&norm, &name),
            name,
            is_directory: is_dir,
            size: if is_dir { 0 } else { meta.size.unwrap_or(0) },
            mtime: format_mtime(meta.mtime),
        });
    }
    entries.sort_by(|a, b| {
        b.is_directory
            .cmp(&a.is_directory)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(entries)
}

#[tauri::command]
pub async fn ssh_read_file_preview(
    session_id: String,
    file_path: String,
    max_lines: Option<usize>,
    state: State<'_, AppState>,
) -> Result<SshFilePreview, String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let norm = normalize_linux_path(&file_path);
    let limit = max_lines.unwrap_or(DEFAULT_PREVIEW_LINES).clamp(50, 5000);
    let cmd_str = format!("head -n {} -- {}", limit + 1, shell_single_quote(&norm));
    if let Ok((output, 0)) = exec_remote_command(&session.handle, &cmd_str, &session.config.charset, EXEC_TIMEOUT).await {
        let raw_lines: Vec<&str> = output.split('\n').collect();
        let truncated = raw_lines.len() > limit;
        let content = if truncated {
            raw_lines[..limit].join("\n")
        } else {
            output
        };
        let total_lines = content.split('\n').count();
        return Ok(SshFilePreview {
            file_path: norm,
            content,
            truncated,
            total_lines,
            preview_line_limit: limit,
        });
    }

    // Fallback: SFTP bounded read
    let sftp = session.get_sftp().await?;
    let mut file = sftp
        .open(&norm)
        .await
        .map_err(|e| format!("打开远程文件失败: {e}"))?;
    let mut buf = vec![0_u8; 512 * 1024];
    let mut read_total = 0;
    while read_total < buf.len() {
        let n = file
            .read(&mut buf[read_total..])
            .await
            .map_err(|e| format!("读取远程文件失败: {e}"))?;
        if n == 0 {
            break;
        }
        read_total += n;
    }
    let decoded = decode_bytes(&buf[..read_total], &session.config.charset);
    let all_lines: Vec<&str> = decoded.split('\n').collect();
    let truncated = all_lines.len() > limit || read_total == buf.len();
    let content = if all_lines.len() > limit {
        all_lines[..limit].join("\n")
    } else {
        decoded
    };
    let total_lines = content.split('\n').count();
    Ok(SshFilePreview {
        file_path: norm,
        content,
        truncated,
        total_lines,
        preview_line_limit: limit,
    })
}

#[tauri::command]
pub async fn ssh_read_file_content(
    session_id: String,
    file_path: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let sftp = session.get_sftp().await?;
    let norm = normalize_linux_path(&file_path);
    let meta = sftp
        .metadata(&norm)
        .await
        .map_err(|e| format!("获取文件信息失败: {e}"))?;
    if meta.size.unwrap_or(0) > MAX_EXTERNAL_EDIT_BYTES as u64 {
        return Err("文件超过 32MB，请使用下载功能传输到本地查看".to_string());
    }
    let mut file = sftp
        .open(&norm)
        .await
        .map_err(|e| format!("打开远程文件失败: {e}"))?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)
        .await
        .map_err(|e| format!("读取远程文件失败: {e}"))?;
    Ok(decode_bytes(&data, &session.config.charset))
}

#[tauri::command]
pub async fn ssh_write_file(
    session_id: String,
    file_path: String,
    content: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let sftp = session.get_sftp().await?;
    let norm = normalize_linux_path(&file_path);
    let bytes = encode_string(&content, &session.config.charset);
    let mut file = sftp
        .create(&norm)
        .await
        .map_err(|e| format!("写入远程文件失败: {e}"))?;
    file.write_all(&bytes)
        .await
        .map_err(|e| format!("写入远程文件内容失败: {e}"))?;
    file.shutdown()
        .await
        .map_err(|e| format!("保存远程文件失败: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn ssh_create_dir(
    session_id: String,
    parent_path: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let clean = name.trim().trim_matches('/');
    if clean.is_empty() || clean.contains('/') {
        return Err("目录名不能为空或包含 /".to_string());
    }
    let session = state.ssh.resolve_session(&session_id).await?;
    let sftp = session.get_sftp().await?;
    let target = join_linux_path(&parent_path, clean);
    sftp.create_dir(&target)
        .await
        .map_err(|e| format!("创建目录失败: {e}"))?;
    Ok(target)
}

#[tauri::command]
pub async fn ssh_create_file(
    session_id: String,
    parent_path: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let clean = name.trim().trim_matches('/');
    if clean.is_empty() || clean.contains('/') {
        return Err("文件名不能为空或包含 /".to_string());
    }
    let session = state.ssh.resolve_session(&session_id).await?;
    let sftp = session.get_sftp().await?;
    let target = join_linux_path(&parent_path, clean);
    let mut file = sftp
        .create(&target)
        .await
        .map_err(|e| format!("创建文件失败: {e}"))?;
    let _ = file.shutdown().await;
    Ok(target)
}

#[tauri::command]
pub async fn ssh_delete_file(
    session_id: String,
    file_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let sftp = session.get_sftp().await?;
    let norm = normalize_linux_path(&file_path);
    sftp.remove_file(&norm)
        .await
        .map_err(|e| format!("删除文件失败: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn ssh_delete_dir(
    session_id: String,
    dir_path: String,
    whitelist: Vec<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if !is_dir_delete_allowed(&dir_path, &whitelist) {
        return Err("安全拦截：只能删除白名单父目录下的子目录".to_string());
    }
    let session = state.ssh.resolve_session(&session_id).await?;
    let norm = normalize_linux_path(&dir_path);
    let cmd_str = format!("rm -rf -- {}", shell_single_quote(&norm));
    let (out, code) = exec_remote_command(&session.handle, &cmd_str, &session.config.charset, EXEC_TIMEOUT).await?;
    if code != 0 {
        return Err(format!("删除目录失败: {}", out.trim()));
    }
    Ok(())
}

async fn collect_remote_files(
    sftp: &SftpSession,
    remote_root: &str,
) -> Result<(Vec<(String, PathBuf, u64)>, u64), String> {
    let root_meta = sftp
        .metadata(remote_root)
        .await
        .map_err(|e| format!("无法访问远程路径 {remote_root}: {e}"))?;
    let base_name = Path::new(remote_root)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("download")
        .to_string();

    if !root_meta.is_dir() {
        let size = root_meta.size.unwrap_or(0);
        return Ok((vec![(remote_root.to_string(), PathBuf::from(&base_name), size)], size));
    }

    let mut files = Vec::new();
    let mut total = 0_u64;
    let mut queue = VecDeque::new();
    queue.push_back((remote_root.to_string(), PathBuf::from(&base_name)));

    while let Some((cur_remote, cur_rel)) = queue.pop_front() {
        let entries = sftp
            .read_dir(&cur_remote)
            .await
            .map_err(|e| format!("遍历目录 {cur_remote} 失败: {e}"))?;
        for item in entries {
            let name = item.file_name();
            if name == "." || name == ".." || name.is_empty() {
                continue;
            }
            let child_remote = join_linux_path(&cur_remote, &name);
            let child_rel = cur_rel.join(&name);
            let meta = item.metadata();
            if item.file_type().is_dir() || meta.is_dir() {
                queue.push_back((child_remote, child_rel));
            } else {
                let sz = meta.size.unwrap_or(0);
                total = total.saturating_add(sz);
                files.push((child_remote, child_rel, sz));
            }
        }
    }
    Ok((files, total))
}

async fn download_single_sftp_file(
    sftp: &SftpSession,
    remote_path: &str,
    local_path: &Path,
    cancel_flag: &AtomicBool,
    app: &AppHandle,
    task: &mut SshTransferTask,
    transferred_base: &mut u64,
    started: Instant,
    last_emit: &mut Instant,
) -> Result<(), String> {
    if let Some(parent) = local_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("创建本地目录失败: {e}"))?;
    }
    let mut remote_file = sftp
        .open(remote_path)
        .await
        .map_err(|e| format!("打开远程文件失败: {e}"))?;
    let mut local_file = tokio::fs::File::create(local_path)
        .await
        .map_err(|e| format!("创建本地文件失败: {e}"))?;
    let mut buf = vec![0_u8; DOWNLOAD_CHUNK_SIZE];

    loop {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("已由用户取消".to_string());
        }
        let n = remote_file
            .read(&mut buf)
            .await
            .map_err(|e| format!("读取远程文件数据失败: {e}"))?;
        if n == 0 {
            break;
        }
        local_file
            .write_all(&buf[..n])
            .await
            .map_err(|e| format!("写入本地文件失败: {e}"))?;
        *transferred_base = transferred_base.saturating_add(n as u64);
        if last_emit.elapsed() >= PROGRESS_THROTTLE {
            let elapsed_ms = started.elapsed().as_millis().max(1) as u64;
            task.transferred_bytes = *transferred_base;
            task.speed_bytes_per_second = (*transferred_base).saturating_mul(1000) / elapsed_ms;
            task.updated_at = chrono::Utc::now().timestamp_millis();
            emit_transfer(app, task);
            *last_emit = Instant::now();
        }
    }
    local_file
        .flush()
        .await
        .map_err(|e| format!("刷新本地文件失败: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn ssh_download_entry(
    session_id: String,
    remote_path: String,
    local_dir: String,
    compressed: bool,
    compress_reserve_percent: Option<u32>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SshTransferTask, String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let norm_remote = normalize_linux_path(&remote_path);
    if norm_remote == "/" {
        return Err("不支持直接下载根目录 /".to_string());
    }
    let resolved_local_dir = if local_dir.trim().is_empty() {
        default_download_dir_path()
    } else {
        PathBuf::from(local_dir.trim())
    };
    tokio::fs::create_dir_all(&resolved_local_dir)
        .await
        .map_err(|e| format!("创建本地下载目录失败: {e}"))?;

    let base_name = Path::new(&norm_remote)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("download")
        .to_string();
    let final_local_path = if compressed {
        resolved_local_dir.join(format!("{base_name}.tar.gz"))
    } else {
        resolved_local_dir.join(&base_name)
    };

    let transfer_id = format!("xfer-{}", Uuid::new_v4().simple());
    let cancel_flag = Arc::new(AtomicBool::new(false));
    state
        .ssh
        .transfer_cancels
        .lock()
        .await
        .insert(transfer_id.clone(), cancel_flag.clone());

    let mut task = SshTransferTask {
        transfer_id: transfer_id.clone(),
        connection_id: session.connection_id.clone(),
        remote_path: norm_remote.clone(),
        local_path: final_local_path.to_string_lossy().into_owned(),
        status: "running".to_string(),
        transferred_bytes: 0,
        total_bytes: 0,
        speed_bytes_per_second: 0,
        message: if compressed {
            "正在检查远程磁盘空间并打包压缩…".to_string()
        } else {
            "正在通过 SFTP 下载到本地…".to_string()
        },
        updated_at: chrono::Utc::now().timestamp_millis(),
    };
    emit_transfer(&app, &task);

    let sftp = session.get_sftp().await?;
    let started = Instant::now();
    let mut last_emit = Instant::now();
    let mut transferred = 0_u64;

    let result: Result<(), String> = if compressed {
        let reserve_pct = u64::from(compress_reserve_percent.unwrap_or(10).min(999));
        let quoted_remote = shell_single_quote(&norm_remote);
        let check_cmd = format!(
            "du -sb -- {quoted_remote} 2>/dev/null | awk '{{print $1}}'; printf '|'; df -PB1 /tmp 2>/dev/null | tail -n 1 | awk '{{print $2\" \"$4}}'"
        );
        let (check_out, _) = exec_remote_command(
            &session.handle,
            &check_cmd,
            &session.config.charset,
            EXEC_TIMEOUT,
        )
        .await?;
        if let Some((size_part, df_part)) = check_out.split_once('|') {
            let entry_bytes = size_part.trim().parse::<u64>().unwrap_or(0);
            let mut df_nums = df_part.split_whitespace();
            let disk_total = df_nums.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
            let disk_free = df_nums.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
            if disk_total > 0 {
                let required = entry_bytes
                    .saturating_add((disk_total.saturating_mul(reserve_pct)) / 100)
                    .saturating_add(1024 * 1024);
                if disk_free < required {
                    let _ = state.ssh.transfer_cancels.lock().await.remove(&transfer_id);
                    task.status = "error".to_string();
                    task.message = format!(
                        "远程 /tmp 剩余空间不足（可用 {} MB，需要约 {} MB）",
                        disk_free / 1024 / 1024,
                        required / 1024 / 1024
                    );
                    task.updated_at = chrono::Utc::now().timestamp_millis();
                    emit_transfer(&app, &task);
                    return Err(task.message.clone());
                }
            }
        }

        let parent_remote = Path::new(&norm_remote)
            .parent()
            .and_then(|p| p.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("/");
        let tmp_archive = format!("/tmp/blackcat_dl_{}.tar.gz", Uuid::new_v4().simple());
        let tar_cmd = format!(
            "tar -czf {} -C {} {}",
            shell_single_quote(&tmp_archive),
            shell_single_quote(parent_remote),
            shell_single_quote(&base_name)
        );
        let tar_res = exec_remote_command(
            &session.handle,
            &tar_cmd,
            &session.config.charset,
            Duration::from_secs(300),
        )
        .await;
        let dl_res = match tar_res {
            Ok((out, code)) if code == 0 => {
                if let Ok(meta) = sftp.metadata(&tmp_archive).await {
                    task.total_bytes = meta.size.unwrap_or(0);
                    task.message = "远程压缩完成，正在下载压缩包…".to_string();
                    emit_transfer(&app, &task);
                }
                let _ = out;
                download_single_sftp_file(
                    &sftp,
                    &tmp_archive,
                    &final_local_path,
                    &cancel_flag,
                    &app,
                    &mut task,
                    &mut transferred,
                    started,
                    &mut last_emit,
                )
                .await
            }
            Ok((out, _)) => Err(format!("远程压缩失败: {}", out.trim())),
            Err(e) => Err(e),
        };
        // Always remove remote temp archive
        let cleanup_cmd = format!("rm -f -- {}", shell_single_quote(&tmp_archive));
        let _ = exec_remote_command(
            &session.handle,
            &cleanup_cmd,
            &session.config.charset,
            Duration::from_secs(10),
        )
        .await;
        dl_res
    } else {
        let (files, total) = collect_remote_files(&sftp, &norm_remote).await?;
        task.total_bytes = total;
        emit_transfer(&app, &task);
        let mut download_res = Ok(());
        for (r_file, rel_path, _) in files {
            let dest = resolved_local_dir.join(rel_path);
            if let Err(err) = download_single_sftp_file(
                &sftp,
                &r_file,
                &dest,
                &cancel_flag,
                &app,
                &mut task,
                &mut transferred,
                started,
                &mut last_emit,
            )
            .await
            {
                download_res = Err(err);
                break;
            }
        }
        download_res
    };

    state.ssh.transfer_cancels.lock().await.remove(&transfer_id);
    let elapsed_ms = started.elapsed().as_millis().max(1) as u64;
    task.transferred_bytes = transferred;
    task.speed_bytes_per_second = transferred.saturating_mul(1000) / elapsed_ms;
    task.updated_at = chrono::Utc::now().timestamp_millis();

    match result {
        Ok(()) => {
            task.status = "success".to_string();
            task.message = "传输完成".to_string();
            emit_transfer(&app, &task);
            Ok(task)
        }
        Err(err) => {
            task.status = if cancel_flag.load(Ordering::Relaxed) {
                "canceled".to_string()
            } else {
                "error".to_string()
            };
            task.message = err.clone();
            emit_transfer(&app, &task);
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn ssh_upload_files(
    session_id: String,
    remote_dir: String,
    local_paths: Vec<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<SshTransferTask>, String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let sftp = session.get_sftp().await?;
    let norm_dir = normalize_linux_path(&remote_dir);
    let mut results = Vec::new();

    for local_path_str in local_paths {
        let local_path = PathBuf::from(&local_path_str);
        let file_name = local_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("无效的本地文件路径: {local_path_str}"))?
            .to_string();
        let meta = tokio::fs::metadata(&local_path)
            .await
            .map_err(|e| format!("无法读取本地文件 {local_path_str}: {e}"))?;
        let remote_target = join_linux_path(&norm_dir, &file_name);
        let transfer_id = format!("xfer-{}", Uuid::new_v4().simple());
        let cancel_flag = Arc::new(AtomicBool::new(false));
        state
            .ssh
            .transfer_cancels
            .lock()
            .await
            .insert(transfer_id.clone(), cancel_flag.clone());

        let mut task = SshTransferTask {
            transfer_id: transfer_id.clone(),
            connection_id: session.connection_id.clone(),
            remote_path: remote_target.clone(),
            local_path: local_path_str.clone(),
            status: "running".to_string(),
            transferred_bytes: 0,
            total_bytes: meta.len(),
            speed_bytes_per_second: 0,
            message: "正在上传到远程服务器…".to_string(),
            updated_at: chrono::Utc::now().timestamp_millis(),
        };
        emit_transfer(&app, &task);

        let started = Instant::now();
        let mut last_emit = Instant::now();
        let mut sent = 0_u64;

        let upload_res: Result<(), String> = async {
            let mut local_file = tokio::fs::File::open(&local_path)
                .await
                .map_err(|e| format!("打开本地文件失败: {e}"))?;
            let mut remote_file = sftp
                .create(&remote_target)
                .await
                .map_err(|e| format!("创建远程文件失败: {e}"))?;
            let mut buf = vec![0_u8; DOWNLOAD_CHUNK_SIZE];
            loop {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("已由用户取消".to_string());
                }
                let n = local_file
                    .read(&mut buf)
                    .await
                    .map_err(|e| format!("读取本地文件失败: {e}"))?;
                if n == 0 {
                    break;
                }
                remote_file
                    .write_all(&buf[..n])
                    .await
                    .map_err(|e| format!("上传写入远程文件失败: {e}"))?;
                sent = sent.saturating_add(n as u64);
                if last_emit.elapsed() >= PROGRESS_THROTTLE {
                    let elapsed_ms = started.elapsed().as_millis().max(1) as u64;
                    task.transferred_bytes = sent;
                    task.speed_bytes_per_second = sent.saturating_mul(1000) / elapsed_ms;
                    task.updated_at = chrono::Utc::now().timestamp_millis();
                    emit_transfer(&app, &task);
                    last_emit = Instant::now();
                }
            }
            remote_file
                .shutdown()
                .await
                .map_err(|e| format!("完成远程写入失败: {e}"))?;
            Ok(())
        }
        .await;

        state.ssh.transfer_cancels.lock().await.remove(&transfer_id);
        let elapsed_ms = started.elapsed().as_millis().max(1) as u64;
        task.transferred_bytes = sent;
        task.speed_bytes_per_second = sent.saturating_mul(1000) / elapsed_ms;
        task.updated_at = chrono::Utc::now().timestamp_millis();

        match upload_res {
            Ok(()) => {
                task.status = "success".to_string();
                task.message = "上传完成".to_string();
                emit_transfer(&app, &task);
                results.push(task);
            }
            Err(err) => {
                task.status = if cancel_flag.load(Ordering::Relaxed) {
                    "canceled".to_string()
                } else {
                    "error".to_string()
                };
                task.message = err.clone();
                emit_transfer(&app, &task);
                return Err(err);
            }
        }
    }
    Ok(results)
}

#[tauri::command]
pub async fn ssh_cancel_transfer(
    transfer_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    if let Some(flag) = state.ssh.transfer_cancels.lock().await.get(&transfer_id) {
        flag.store(true, Ordering::Relaxed);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
pub async fn ssh_monitor_snapshot(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<SshMonitorSnapshot, String> {
    let session = state.ssh.resolve_session(&session_id).await?;
    let cmd_str = build_monitor_command(&session.config.host);
    let (out, _) = exec_remote_command(
        &session.handle,
        &cmd_str,
        &session.config.charset,
        EXEC_TIMEOUT,
    )
    .await?;
    Ok(parse_monitor_output(&out, chrono::Utc::now().timestamp_millis()))
}

fn default_download_dir_path() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        let dl = PathBuf::from(&home).join("Downloads").join("sshDownLoad");
        return dl;
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        return PathBuf::from(profile).join("Downloads").join("sshDownLoad");
    }
    std::env::temp_dir().join("sshDownLoad")
}

#[tauri::command]
pub async fn ssh_get_default_download_dir() -> Result<String, String> {
    Ok(default_download_dir_path().to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn ssh_pick_download_dir() -> Result<Option<String>, String> {
    let folder = rfd::AsyncFileDialog::new()
        .set_title("选择下载目录")
        .pick_folder()
        .await;
    Ok(folder.map(|handle| handle.path().to_string_lossy().into_owned()))
}

#[tauri::command]
pub async fn ssh_pick_upload_files() -> Result<Vec<String>, String> {
    let files = rfd::AsyncFileDialog::new()
        .set_title("选择要上传的文件")
        .pick_files()
        .await;
    Ok(files
        .unwrap_or_default()
        .into_iter()
        .map(|f| f.path().to_string_lossy().into_owned())
        .collect())
}

#[tauri::command]
pub async fn ssh_search_external_editors() -> Result<Vec<ExternalEditorInfo>, String> {
    let mut found = Vec::new();
    #[cfg(target_os = "macos")]
    {
        let candidates = [
            ("Visual Studio Code", "/Applications/Visual Studio Code.app"),
            ("Cursor", "/Applications/Cursor.app"),
            ("Sublime Text", "/Applications/Sublime Text.app"),
            ("Zed", "/Applications/Zed.app"),
            ("CotEditor", "/Applications/CotEditor.app"),
            ("WebStorm", "/Applications/WebStorm.app"),
        ];
        for (name, path) in candidates {
            if Path::new(path).exists() {
                found.push(ExternalEditorInfo {
                    name: name.to_string(),
                    path: path.to_string(),
                });
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".to_string());
        let candidates = [
            ("Visual Studio Code", format!("{local}\\Programs\\Microsoft VS Code\\Code.exe")),
            ("Cursor", format!("{local}\\Programs\\cursor\\Cursor.exe")),
            ("Notepad++", format!("{pf}\\Notepad++\\notepad++.exe")),
            ("Sublime Text", format!("{pf}\\Sublime Text\\sublime_text.exe")),
        ];
        for (name, path) in candidates {
            if !path.is_empty() && Path::new(&path).exists() {
                found.push(ExternalEditorInfo {
                    name: name.to_string(),
                    path,
                });
            }
        }
    }
    Ok(found)
}

#[tauri::command]
pub async fn ssh_pick_external_editor() -> Result<Option<ExternalEditorInfo>, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_title("选择外部编辑器")
        .pick_file()
        .await;
    Ok(picked.map(|handle| {
        let path = handle.path().to_path_buf();
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("External Editor")
            .to_string();
        ExternalEditorInfo {
            name,
            path: path.to_string_lossy().into_owned(),
        }
    }))
}

fn external_edit_base_dir() -> PathBuf {
    std::env::temp_dir().join("blackcat-ssh-edit")
}

#[tauri::command]
pub async fn ssh_open_external_editor(
    session_id: String,
    file_path: String,
    editor_path: String,
    state: State<'_, AppState>,
) -> Result<ExternalEditHandle, String> {
    let editor_trimmed = editor_path.trim();
    if editor_trimmed.is_empty() {
        return Err("请先选择外部编辑器程序".to_string());
    }
    let content = ssh_read_file_content(session_id, file_path.clone(), state).await?;
    let base_dir = external_edit_base_dir();
    tokio::fs::create_dir_all(&base_dir)
        .await
        .map_err(|e| format!("创建临时目录失败: {e}"))?;
    let filename = Path::new(&file_path)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("remote-file.txt");
    let temp_path = base_dir.join(format!("{}_{}", Uuid::new_v4().simple(), filename));
    tokio::fs::write(&temp_path, content.as_bytes())
        .await
        .map_err(|e| format!("写入本地临时文件失败: {e}"))?;

    #[cfg(target_os = "macos")]
    {
        if editor_trimmed.ends_with(".app") {
            std::process::Command::new("open")
                .arg("-a")
                .arg(editor_trimmed)
                .arg(&temp_path)
                .spawn()
                .map_err(|e| format!("启动外部编辑器失败: {e}"))?;
        } else {
            std::process::Command::new(editor_trimmed)
                .arg(&temp_path)
                .spawn()
                .map_err(|e| format!("启动外部编辑器失败: {e}"))?;
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::process::Command::new(editor_trimmed)
            .arg(&temp_path)
            .spawn()
            .map_err(|e| format!("启动外部编辑器失败: {e}"))?;
    }

    Ok(ExternalEditHandle {
        temp_path: temp_path.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub async fn ssh_read_external_edit_file(temp_path: String) -> Result<String, String> {
    let base_dir = tokio::fs::canonicalize(external_edit_base_dir())
        .await
        .map_err(|_| "未找到临时编辑目录，请先用外部编辑器打开文件".to_string())?;
    let canonical = tokio::fs::canonicalize(&temp_path)
        .await
        .map_err(|_| "外部编辑临时文件不存在或已被清理".to_string())?;
    if !canonical.starts_with(&base_dir) {
        return Err("拒绝读取非黑猫临时编辑目录的文件".to_string());
    }
    tokio::fs::read_to_string(&canonical)
        .await
        .map_err(|e| format!("读取临时文件内容失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_shell_arguments_safely() {
        assert_eq!(shell_single_quote("/home/servbin/a b"), "'/home/servbin/a b'");
        assert_eq!(shell_single_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn enforces_directory_delete_whitelist() {
        let wl = vec![
            "/home/servbin/jswz_s4/logs".to_string(),
            "/home/servbin/jswz_s4/tmp".to_string(),
        ];
        assert!(is_dir_delete_allowed("/home/servbin/jswz_s4/logs/2026-12", &wl));
        assert!(!is_dir_delete_allowed("/", &wl));
        assert!(!is_dir_delete_allowed("/home/servbin/jswz_s4/logs", &wl));
        assert!(!is_dir_delete_allowed("/home/servbin/jswz_s4/logs2/foo", &wl));
        assert!(!is_dir_delete_allowed("/home/servbin/jswz_s4/logs/../config", &wl));
    }

    #[test]
    fn parses_linux_monitor_output_cleanly() {
        let sample = "\
__SYS__
hostname=jswz-prod-s4
kernel=5.14.0-427.el9.x86_64
arch=x86_64
PRETTY_NAME=\"CentOS Stream 9\"
__LOAD__ 3.84 3.41 2.96 2/412 24910
__CPU__ 16
__MEM__
MemTotal:       67108864 kB
MemFree:         2048000 kB
MemAvailable:   23908352 kB
__NET__
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 1420194810   1000    0    0    0     0          0         0 1420194810   1000    0    0    0     0       0          0
  eth0: 184920144020 500000 0   0    0     0          0         0 249102884100 600000 0   0    0     0       0          0
__DISK__
Filesystem      Size  Used Avail Use% Mounted on
/dev/nvme0n1p2  200G   74G  126G  37% /
__DISKIO__
   8       0 loop0 0 0 0 0 0 0 0 0 0 0 0
 259       0 nvme0n1 100 0 1940281 50 200 0 4820194 90 0 140 140
__TRACE__
 1  192.168.1.1  0.412 ms
";
        let snap = parse_monitor_output(sample, 123456);
        assert_eq!(snap.time, 123456);
        assert_eq!(snap.system.os, "CentOS Stream 9");
        assert_eq!(snap.system.hostname, "jswz-prod-s4");
        assert_eq!(snap.cpu.cores, 16);
        assert!(snap.cpu.load_avg.starts_with("3.84 3.41"));
        assert_eq!(snap.memory.total_mb, 65536);
        assert_eq!(snap.networks.len(), 1);
        assert_eq!(snap.networks[0].name, "eth0");
        assert_eq!(snap.networks[0].rx_bytes, 184920144020);
        assert_eq!(snap.disks.len(), 1);
        assert_eq!(snap.disks[0].mount, "/");
        assert_eq!(snap.disk_io.len(), 1);
        assert_eq!(snap.disk_io[0].name, "nvme0n1");
        assert_eq!(snap.disk_io[0].read_sectors, 1940281);
        assert_eq!(snap.disk_io[0].write_sectors, 4820194);
    }

    #[test]
    fn describes_ssh_urls() {
        assert_eq!(
            describe_url("ssh://ops%40admin:pass@192.168.1.243:2222").unwrap(),
            ("192.168.1.243".into(), 2222, "ops@admin".into())
        );
        assert_eq!(
            describe_url("ssh://192.168.1.243").unwrap(),
            ("192.168.1.243".into(), 22, "root".into())
        );
    }
}
