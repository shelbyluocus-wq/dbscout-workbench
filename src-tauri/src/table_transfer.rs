//! 一键转表：运行 Windows 或 macOS 转表脚本，定位脚本
//! 产出的时间戳配置包，对用户选择的游戏工程目录执行带自动冲突处理的 SVN
//! 更新（等同于在该文件夹上点「SVN 更新」），最后把包内 `props` /
//! `src/props` 合并覆盖进工程。
//!
//! macOS 使用 Bash 执行 .sh/.command；所有写操作限定在用户
//! 选择的脚本工作目录与游戏工程目录内。

use std::collections::{HashMap, VecDeque};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, Window};

use crate::svn_client::{self, SvnClient};
use crate::types::{
    TableTransferProgress, TableTransferRunRequest, TableTransferRunResult,
    TableTransferTemplateConfig, TableTransferTemplatePaths, TableTransferTemplateSummary,
};
use crate::work_scheduler::WorkCancellation;

pub mod cleanup;

pub const TABLE_TRANSFER_PROGRESS_EVENT: &str = "table-transfer-progress";

const STAGE_SCRIPT: &str = "script";
const STAGE_LOCATE: &str = "locate";
const STAGE_SVN: &str = "svn";
const STAGE_COPY: &str = "copy";
const STAGE_DONE: &str = "done";

const STATUS_RUNNING: &str = "running";
const STATUS_SUCCEEDED: &str = "succeeded";
const STATUS_FAILED: &str = "failed";
const STATUS_CANCELLED: &str = "cancelled";

/// 脚本退出后留一点缓冲等产出目录落盘稳定。
const OUTPUT_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);
const OUTPUT_DISCOVERY_POLL: Duration = Duration::from_millis(500);
/// 系统时钟与文件系统时间戳之间允许的偏差。
const CREATED_SKEW_TOLERANCE: Duration = Duration::from_secs(5);
const COPY_PROGRESS_INTERVAL: u64 = 50;
const COMPLETED_JOB_HISTORY_LIMIT: usize = 64;
/// 脚本跑完后只把日志末尾送进界面；过程中不把 stdout 接进管道，
/// 避免 window.emit 堵住子进程（手动双击 20 秒、软件代跑变几分钟的根因）。
const SCRIPT_LOG_TAIL_LINES: usize = 80;
const SVN_LOG_TAIL_LINES: usize = 80;
const TEMPLATES_FILE_NAME: &str = "table-transfer-templates.json";
const MCP_LOG_CAPTURE_LIMIT: usize = 200;
const MCP_LOG_TAIL_LIMIT: usize = 40;
const MCP_ERROR_LOG_TAIL_LIMIT: usize = 20;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ── 任务注册表 ─────────────────────────────────────────────────

/// 一个进行中的转表任务：取消令牌 + 正在运行的脚本进程 PID（取消时按进程
/// 树杀掉，否则 `cmd /c` 派生的 node 子进程会变孤儿继续写产出目录）。
struct TableTransferJob {
    cancellation: WorkCancellation,
    child_pid: AtomicU32,
}

#[derive(Default)]
struct TableTransferJobState {
    active: Option<(String, Arc<TableTransferJob>)>,
    completed: VecDeque<String>,
}

/// 转表任务注册表：同一时刻只允许一个转表任务，任务结束（guard 掉落）后
/// 其 job_id 进入完成历史，防止同一任务被误重入。
#[derive(Default)]
pub struct TableTransferJobs {
    state: Arc<StdMutex<TableTransferJobState>>,
    templates: Arc<StdMutex<Option<Vec<TableTransferTemplateConfig>>>>,
}

pub struct TableTransferJobGuard {
    job_id: String,
    job: Arc<TableTransferJob>,
    state: Arc<StdMutex<TableTransferJobState>>,
}

impl TableTransferJobs {
    pub fn active_job_id(&self) -> Option<String> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.active.as_ref().map(|(id, _)| id.clone())
    }

    pub fn register(&self, job_id: &str) -> Result<TableTransferJobGuard, String> {
        let job_id = job_id.trim();
        if job_id.is_empty() {
            return Err("转表任务 ID 不能为空".into());
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.completed.iter().any(|completed| completed == job_id) {
            return Err("该转表任务已执行过，请重新开始转表".into());
        }
        if state.active.is_some() {
            return Err("已有转表任务正在进行，请等待完成或先取消".into());
        }
        let job = Arc::new(TableTransferJob {
            cancellation: WorkCancellation::new(),
            child_pid: AtomicU32::new(0),
        });
        state.active = Some((job_id.to_string(), Arc::clone(&job)));
        Ok(TableTransferJobGuard {
            job_id: job_id.to_string(),
            job,
            state: Arc::clone(&self.state),
        })
    }

    pub fn cancel(&self, job_id: &str) -> bool {
        let job = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match &state.active {
                Some((id, job)) if id == job_id.trim() => Some(Arc::clone(job)),
                _ => None,
            }
        };
        let Some(job) = job else {
            return false;
        };
        job.cancellation.cancel();
        let pid = job.child_pid.load(Ordering::Relaxed);
        if pid != 0 {
            kill_process_tree(pid);
        }
        true
    }
}

impl TableTransferJobGuard {
    fn cancellation(&self) -> WorkCancellation {
        self.job.cancellation.clone()
    }

    fn store_child_pid(&self, pid: u32) {
        self.job.child_pid.store(pid, Ordering::Relaxed);
    }

    fn clear_child_pid(&self) {
        self.job.child_pid.store(0, Ordering::Relaxed);
    }
}

impl Drop for TableTransferJobGuard {
    fn drop(&mut self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let is_current = state.active.as_ref().is_some_and(|(id, job)| {
            id == &self.job_id && Arc::ptr_eq(job, &self.job)
        });
        if is_current {
            state.active = None;
            if state.completed.len() >= COMPLETED_JOB_HISTORY_LIMIT {
                state.completed.pop_front();
            }
            state.completed.push_back(self.job_id.clone());
        }
    }
}

// ── 进度事件 ───────────────────────────────────────────────────

#[derive(Clone)]
enum ProgressTarget {
    Window(Window),
    App(AppHandle),
}

#[derive(Clone)]
struct ProgressEmitter {
    target: ProgressTarget,
    job_id: String,
    captured_logs: Option<Arc<StdMutex<VecDeque<String>>>>,
}

impl ProgressEmitter {
    fn new(window: &Window, job_id: &str) -> Self {
        Self {
            target: ProgressTarget::Window(window.clone()),
            job_id: job_id.to_string(),
            captured_logs: None,
        }
    }

    fn for_app(app: &AppHandle, job_id: &str) -> Self {
        Self {
            target: ProgressTarget::App(app.clone()),
            job_id: job_id.to_string(),
            captured_logs: Some(Arc::new(StdMutex::new(VecDeque::new()))),
        }
    }

    fn record_log_text(&self, text: &str) {
        let Some(buffer) = &self.captured_logs else {
            return;
        };
        let mut logs = buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for part in text.lines() {
            let trimmed = part.trim_end();
            if trimmed.trim().is_empty() {
                continue;
            }
            if logs.len() >= MCP_LOG_CAPTURE_LIMIT {
                logs.pop_front();
            }
            logs.push_back(trimmed.to_string());
        }
    }

    fn captured_tail(&self, max_lines: usize) -> Vec<String> {
        let Some(buffer) = &self.captured_logs else {
            return Vec::new();
        };
        let logs = buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let skip = logs.len().saturating_sub(max_lines);
        logs.iter().skip(skip).cloned().collect()
    }

    fn emit(&self, stage: &str, status: &str, message: impl Into<String>, line: Option<String>) {
        let message = message.into();
        if let Some(ref text) = line {
            self.record_log_text(text);
        } else if !message.trim().is_empty() {
            self.record_log_text(&message);
        }
        let payload = TableTransferProgress {
            job_id: self.job_id.clone(),
            stage: stage.to_string(),
            status: status.to_string(),
            message,
            line,
        };
        match &self.target {
            ProgressTarget::Window(window) => {
                let _ = window.emit(TABLE_TRANSFER_PROGRESS_EVENT, payload);
            }
            ProgressTarget::App(app) => {
                let _ = app.emit(TABLE_TRANSFER_PROGRESS_EVENT, payload);
            }
        }
    }

    fn log(&self, stage: &str, line: impl Into<String>) {
        self.emit(stage, STATUS_RUNNING, "", Some(line.into()));
    }
}

// ── 文件选择 ───────────────────────────────────────────────────

pub async fn pick_script() -> Result<Option<String>, String> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title("选择转表脚本");
    if cfg!(target_os = "windows") {
        dialog = dialog.add_filter("转表脚本", &["exe", "bat", "cmd", "lnk"]);
    } else {
        dialog = dialog.add_filter("转表脚本", &["sh", "command"]);
    }
    let file = dialog.pick_file().await;
    Ok(file.map(|file| file.path().to_string_lossy().to_string()))
}

pub async fn pick_project_dir() -> Result<Option<String>, String> {
    let folder = rfd::AsyncFileDialog::new()
        .set_title("选择游戏工程文件夹（或其中的 assets 目录）")
        .pick_folder()
        .await;
    Ok(folder.map(|folder| folder.path().to_string_lossy().to_string()))
}

// ── 路径自动探测 ───────────────────────────────────────────────

const TEMPLATE_JUESHENG_1: &str = "juesheng-1";
const TEMPLATE_JUESHENG_2: &str = "juesheng-2";

#[derive(Debug, Default, Clone)]
struct DiscoveredLayout {
    script_path: Option<PathBuf>,
    project_root: Option<PathBuf>,
}

fn is_c_drive_root(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    trimmed.eq_ignore_ascii_case("C:")
}

fn json_name_field(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("name")?.as_str().map(str::to_string)
}

fn is_jswz_project(dir: &Path) -> bool {
    dir.join("assets").is_dir() && json_name_field(&dir.join("package.json")).as_deref() == Some("jswz")
}

fn is_nzg_project(dir: &Path) -> bool {
    dir.join("assets").is_dir() && json_name_field(&dir.join("project.json")).as_deref() == Some("nzg")
}

fn is_supported_script_for_platform(path: &Path, windows: bool) -> bool {
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if windows {
        matches!(extension.as_str(), "bat" | "cmd" | "lnk" | "exe")
    } else {
        matches!(extension.as_str(), "sh" | "command")
    }
}

fn first_matching_script_for_platform(dir: &Path, stem: &str, windows: bool) -> Option<PathBuf> {
    let preferred_names: Vec<String> = if windows {
        vec![format!("{stem}.bat")]
    } else {
        vec![format!("{stem}.command"), format!("{stem}.sh")]
    };
    for prefer in &preferred_names {
        let candidate = dir.join(prefer);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut fallback = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_supported_script_for_platform(&path, windows) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.contains("生成全部配置") || name.contains("3区") {
            continue;
        }
        if name.contains(stem) {
            return Some(path);
        }
        if fallback.is_none() {
            fallback = Some(path);
        }
    }
    fallback
}

fn join_rel(root: &Path, parts: &[&str]) -> PathBuf {
    parts.iter().fold(root.to_path_buf(), |acc, part| acc.join(part))
}

fn script_dirs_walking_up(project: &Path, tails: &[&[&str]]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut current = project.parent();
    for _ in 0..5 {
        let Some(dir) = current else {
            break;
        };
        for tail in tails {
            dirs.push(join_rel(dir, tail));
        }
        current = dir.parent();
    }
    dirs
}

fn jswz_script_for_project_for_platform(project: &Path, windows: bool) -> Option<PathBuf> {
    let tails: &[&[&str]] = &[
        &["tool", "生成配置", "1-生成全部配置-客户端"],
        &["chengxu", "tool", "生成配置", "1-生成全部配置-客户端"],
        &["client", "tool", "生成配置", "1-生成全部配置-客户端"],
        &["工具", "生成配置", "1-生成全部配置-客户端"],
    ];
    for dir in script_dirs_walking_up(project, tails) {
        if let Some(script) = first_matching_script_for_platform(&dir, "4区生成全部配置", windows) {
            return Some(script);
        }
    }
    None
}

fn nzg_script_for_project_for_platform(project: &Path, windows: bool) -> Option<PathBuf> {
    let tails: &[&[&str]] = &[
        &["tools", "生成配置", "1-生成全部配置-客户端"],
        &["trunk", "tools", "生成配置", "1-生成全部配置-客户端"],
        &["工具", "生成配置", "1-生成全部配置-客户端"],
    ];
    for dir in script_dirs_walking_up(project, tails) {
        if let Some(script) = first_matching_script_for_platform(&dir, "1.生成全部配置", windows) {
            return Some(script);
        }
    }
    None
}

/// Project folder layouts relative to a drive root or one of its child folders.
const JSWZ_LAYOUTS: &[&[&str]] = &[
    &["chengxu", "client", "jswz"],
    &["client", "jswz"],
    &["客户端", "jswz"],
    &["jswz"],
    &[],
];
const NZG_LAYOUTS: &[&[&str]] = &[
    &["trunk", "client", "nzg"],
    &["client", "nzg"],
    &["客户端", "nzg"],
    &["Versions", "nzg"],
    &["nzg"],
    &[],
];

fn layout_candidates(root: &Path, layouts: &[&[&str]]) -> Vec<PathBuf> {
    layouts.iter().map(|layout| join_rel(root, layout)).collect()
}

/// Roots that discovery inspects: every non-C drive and its direct child folders.
fn discovery_bases(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut bases = Vec::new();
    for root in roots {
        if is_c_drive_root(root) {
            continue;
        }
        bases.push(root.clone());
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        bases.extend(
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir()),
        );
    }
    bases
}

/// Every jswz / nzg project folder in the known layouts, without stopping at
/// the first match, so callers can rank stale checkouts below current ones.
pub(crate) fn discover_game_projects() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for base in discovery_bases(&search_roots()) {
        let candidates = layout_candidates(&base, JSWZ_LAYOUTS)
            .into_iter()
            .filter(|path| is_jswz_project(path))
            .chain(
                layout_candidates(&base, NZG_LAYOUTS)
                    .into_iter()
                    .filter(|path| is_nzg_project(path)),
            );
        for candidate in candidates {
            if !found.contains(&candidate) {
                found.push(candidate);
            }
        }
    }
    found
}

fn try_fill_jswz(root: &Path, found: &mut DiscoveredLayout, windows: bool) {
    if found.project_root.is_some() && found.script_path.is_some() {
        return;
    }
    for relative in layout_candidates(root, JSWZ_LAYOUTS) {
        if !is_jswz_project(&relative) {
            continue;
        }
        if found.project_root.is_none() {
            found.project_root = Some(relative.clone());
        }
        if found.script_path.is_none() {
            found.script_path = jswz_script_for_project_for_platform(&relative, windows);
        }
        if found.project_root.is_some() && found.script_path.is_some() {
            return;
        }
    }
}

fn try_fill_nzg(root: &Path, found: &mut DiscoveredLayout, windows: bool) {
    if found.project_root.is_some() && found.script_path.is_some() {
        return;
    }
    for relative in layout_candidates(root, NZG_LAYOUTS) {
        if !is_nzg_project(&relative) {
            continue;
        }
        if found.project_root.is_none() {
            found.project_root = Some(relative.clone());
        }
        if found.script_path.is_none() {
            found.script_path = nzg_script_for_project_for_platform(&relative, windows);
        }
        if found.project_root.is_some() && found.script_path.is_some() {
            return;
        }
    }
}

fn discover_in_roots_for_platform(
    roots: &[PathBuf],
    hint_projects: &[PathBuf],
    windows: bool,
) -> HashMap<String, DiscoveredLayout> {
    let mut jswz = DiscoveredLayout::default();
    let mut nzg = DiscoveredLayout::default();
    for hint in hint_projects {
        try_fill_jswz(hint, &mut jswz, windows);
        try_fill_nzg(hint, &mut nzg, windows);
    }
    for base in discovery_bases(roots) {
        try_fill_jswz(&base, &mut jswz, windows);
        try_fill_nzg(&base, &mut nzg, windows);
    }
    let mut map = HashMap::new();
    map.insert(TEMPLATE_JUESHENG_2.to_string(), jswz);
    map.insert(TEMPLATE_JUESHENG_1.to_string(), nzg);
    map
}

fn search_roots() -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        (b'D'..=b'Z')
            .filter_map(|letter| {
                let root = PathBuf::from(format!("{}:\\", letter as char));
                root.exists().then_some(root)
            })
            .collect()
    }
    #[cfg(not(target_os = "windows"))]
    {
        // Avoid scanning ~/Documents on macOS, which triggers a blocking TCC
        // folder-access prompt on every freshly signed build. Built-in macOS
        // templates come from synced UI settings and bound client hints.
        Vec::new()
    }
}

fn has_valid_script(script_path: &str, windows: bool) -> bool {
    let trimmed = script_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = Path::new(trimmed);
    path.is_file() && is_supported_script_for_platform(path, windows)
}

fn has_valid_project(project_root: &str) -> bool {
    let trimmed = project_root.trim();
    if trimmed.is_empty() {
        return false;
    }
    resolve_assets_dir(Path::new(trimmed)).is_dir()
}

fn apply_discovered_for_platform(
    current: Vec<TableTransferTemplatePaths>,
    found: &HashMap<String, DiscoveredLayout>,
    windows: bool,
) -> Vec<TableTransferTemplatePaths> {
    let templates = if current.is_empty() {
        vec![
            TableTransferTemplatePaths {
                id: TEMPLATE_JUESHENG_1.to_string(),
                script_path: String::new(),
                project_root: String::new(),
            },
            TableTransferTemplatePaths {
                id: TEMPLATE_JUESHENG_2.to_string(),
                script_path: String::new(),
                project_root: String::new(),
            },
        ]
    } else {
        current
    };
    templates
        .into_iter()
        .map(|mut item| {
            let hit = found.get(item.id.trim());
            if !has_valid_script(&item.script_path, windows) {
                if let Some(path) = hit.and_then(|layout| layout.script_path.as_ref()) {
                    item.script_path = path.to_string_lossy().into_owned();
                }
            }
            if !has_valid_project(&item.project_root) {
                if let Some(path) = hit.and_then(|layout| layout.project_root.as_ref()) {
                    item.project_root = path.to_string_lossy().into_owned();
                }
            }
            item
        })
        .collect()
}

/// 当前路径仍然有效则保留；否则按已知仓库目录布局补全决胜1/决胜2
/// （Windows 扫非 C 盘；macOS 仅按已同步模板和绑定客户端路径补全，避免触发系统文件夹授权弹窗）。
pub fn discover_template_paths(
    current: Vec<TableTransferTemplatePaths>,
) -> Vec<TableTransferTemplatePaths> {
    discover_template_paths_with_hints(current, &[])
}

fn discover_template_paths_with_hints(
    current: Vec<TableTransferTemplatePaths>,
    hint_projects: &[PathBuf],
) -> Vec<TableTransferTemplatePaths> {
    let windows = cfg!(target_os = "windows");
    let needs_scan = current.iter().any(|item| {
        !has_valid_script(&item.script_path, windows) || !has_valid_project(&item.project_root)
    });
    let found = if needs_scan || current.is_empty() {
        discover_in_roots_for_platform(&search_roots(), hint_projects, windows)
    } else {
        HashMap::new()
    };
    apply_discovered_for_platform(current, &found, windows)
}

// ── 模板同步与外部 MCP 入口 ───────────────────────────────────

fn built_in_default_templates() -> Vec<TableTransferTemplateConfig> {
    vec![
        TableTransferTemplateConfig {
            id: TEMPLATE_JUESHENG_1.to_string(),
            name: "决胜1".to_string(),
            built_in: true,
            script_path: String::new(),
            project_root: String::new(),
            conflict_strategy: "theirs".to_string(),
            retention_days: 7,
        },
        TableTransferTemplateConfig {
            id: TEMPLATE_JUESHENG_2.to_string(),
            name: "决胜2".to_string(),
            built_in: true,
            script_path: String::new(),
            project_root: String::new(),
            conflict_strategy: "theirs".to_string(),
            retention_days: 7,
        },
    ]
}

fn sanitize_conflict_strategy_str(value: &str) -> String {
    match value.trim() {
        "mine" => "mine".to_string(),
        "manual" => "manual".to_string(),
        _ => "theirs".to_string(),
    }
}

fn sanitize_templates(entries: Vec<TableTransferTemplateConfig>) -> Vec<TableTransferTemplateConfig> {
    let mut by_id: HashMap<String, TableTransferTemplateConfig> = HashMap::new();
    let mut custom_order = Vec::new();
    for entry in entries {
        let id = entry.id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        let is_built_in = id == TEMPLATE_JUESHENG_1 || id == TEMPLATE_JUESHENG_2;
        if !is_built_in && !by_id.contains_key(&id) {
            custom_order.push(id.clone());
        }
        by_id.insert(
            id.clone(),
            TableTransferTemplateConfig {
                id,
                name: entry.name.trim().to_string(),
                built_in: is_built_in,
                script_path: entry.script_path.trim().to_string(),
                project_root: entry.project_root.trim().to_string(),
                conflict_strategy: sanitize_conflict_strategy_str(&entry.conflict_strategy),
                retention_days: entry.retention_days.min(3650),
            },
        );
    }
    let mut result = Vec::new();
    for default in built_in_default_templates() {
        if let Some(mut saved) = by_id.remove(&default.id) {
            saved.built_in = true;
            if saved.name.is_empty() {
                saved.name = default.name;
            }
            result.push(saved);
        } else {
            result.push(default);
        }
    }
    for id in custom_order {
        if let Some(custom) = by_id.remove(&id) {
            if !custom.name.is_empty() {
                result.push(custom);
            }
        }
    }
    result
}

fn templates_file_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join(TEMPLATES_FILE_NAME))
        .map_err(|error| format!("无法获取应用数据目录: {error}"))
}

fn save_templates_file(path: &Path, templates: &[TableTransferTemplateConfig]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建转表模板目录失败: {error}"))?;
    }
    let body = serde_json::to_vec_pretty(templates)
        .map_err(|error| format!("序列化转表模板失败: {error}"))?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, &body).map_err(|error| format!("写入转表模板失败: {error}"))?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&temp, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        format!("保存转表模板失败: {error}")
    })
}

fn read_templates_file(path: &Path) -> Option<Vec<TableTransferTemplateConfig>> {
    let bytes = std::fs::read(path).ok()?;
    let parsed: Vec<TableTransferTemplateConfig> = serde_json::from_slice(&bytes).ok()?;
    Some(sanitize_templates(parsed))
}

fn bound_client_hints(app: &AppHandle) -> Vec<PathBuf> {
    let Ok(dir) = app.path().app_data_dir() else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(dir.join("config-relations.json")) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let Some(servers) = json.get("servers").and_then(Value::as_object) else {
        return Vec::new();
    };
    servers
        .values()
        .filter_map(|entry| entry.get("client")?.get("path")?.as_str())
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .collect()
}

pub fn sync_templates(
    app: &AppHandle,
    jobs: &TableTransferJobs,
    templates: Vec<TableTransferTemplateConfig>,
) -> Result<(), String> {
    let sanitized = sanitize_templates(templates);
    {
        let mut slot = jobs
            .templates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = Some(sanitized.clone());
    }
    let path = templates_file_path(app)?;
    save_templates_file(&path, &sanitized)
}

fn resolve_templates_blocking(
    app: &AppHandle,
    cached: Option<Vec<TableTransferTemplateConfig>>,
) -> Vec<TableTransferTemplateConfig> {
    let mut templates = cached
        .or_else(|| templates_file_path(app).ok().and_then(|path| read_templates_file(&path)))
        .map(sanitize_templates)
        .unwrap_or_else(built_in_default_templates);
    let built_in_paths: Vec<TableTransferTemplatePaths> = templates
        .iter()
        .filter(|item| item.built_in)
        .map(|item| TableTransferTemplatePaths {
            id: item.id.clone(),
            script_path: item.script_path.clone(),
            project_root: item.project_root.clone(),
        })
        .collect();
    let hints = bound_client_hints(app);
    let discovered = discover_template_paths_with_hints(built_in_paths, &hints);
    for item in discovered {
        if let Some(target) = templates.iter_mut().find(|entry| entry.id == item.id) {
            if !item.script_path.is_empty() {
                target.script_path = item.script_path;
            }
            if !item.project_root.is_empty() {
                target.project_root = item.project_root;
            }
        }
    }
    templates
}

fn summarize_template_for_platform(
    template: &TableTransferTemplateConfig,
    windows: bool,
) -> TableTransferTemplateSummary {
    let script_trimmed = template.script_path.trim();
    let project_trimmed = template.project_root.trim();
    let issue = if script_trimmed.is_empty() && project_trimmed.is_empty() {
        Some("未配置转表脚本和游戏工程目录，请在黑猫「一键转表」中设置".to_string())
    } else if script_trimmed.is_empty() {
        Some("未配置转表脚本，请在黑猫「一键转表」中选择".to_string())
    } else if !Path::new(script_trimmed).is_file() {
        Some(format!("转表脚本不存在：{script_trimmed}"))
    } else if !is_supported_script_for_platform(Path::new(script_trimmed), windows) {
        Some(if windows {
            format!("当前脚本类型不支持 Windows 执行：{script_trimmed}")
        } else {
            format!("Mac 转表需使用 .sh 或 .command 脚本，当前为：{script_trimmed}")
        })
    } else if project_trimmed.is_empty() {
        Some("未配置游戏工程目录，请在黑猫「一键转表」中选择".to_string())
    } else if !has_valid_project(project_trimmed) {
        Some(format!(
            "游戏工程目录下没有 assets 目录：{}",
            resolve_assets_dir(Path::new(project_trimmed)).display()
        ))
    } else {
        None
    };
    TableTransferTemplateSummary {
        id: template.id.clone(),
        name: template.name.clone(),
        built_in: template.built_in,
        script_path: template.script_path.clone(),
        project_root: template.project_root.clone(),
        conflict_strategy: template.conflict_strategy.clone(),
        ready: issue.is_none(),
        issue,
    }
}

fn built_in_alias_id(query: &str) -> Option<&'static str> {
    let trimmed = query.trim();
    let compact: String = trimmed
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-' && *ch != '_')
        .collect::<String>()
        .to_lowercase();
    match compact.as_str() {
        "juesheng1" | "nzg" | "决胜1" | "決勝1" | "决胜之心" | "決勝之心" => {
            Some(TEMPLATE_JUESHENG_1)
        }
        "juesheng2" | "jswz" | "决胜2" | "決勝2" | "决胜王座" | "決勝王座" => {
            Some(TEMPLATE_JUESHENG_2)
        }
        _ => None,
    }
}

fn match_template<'a>(
    templates: &'a [TableTransferTemplateConfig],
    query: &str,
) -> Result<&'a TableTransferTemplateConfig, String> {
    let needle = query.trim();
    if needle.is_empty() {
        return Err("必须指定转表模板名称或 ID（如「决胜2」「决胜1」）".into());
    }
    if let Some(found) = templates
        .iter()
        .find(|item| item.id.eq_ignore_ascii_case(needle))
    {
        return Ok(found);
    }
    if let Some(found) = templates
        .iter()
        .find(|item| item.name.eq_ignore_ascii_case(needle))
    {
        return Ok(found);
    }
    if let Some(alias_id) = built_in_alias_id(needle) {
        if let Some(found) = templates.iter().find(|item| item.id == alias_id) {
            return Ok(found);
        }
    }
    let available = templates
        .iter()
        .map(|item| format!("{} ({})", item.name, item.id))
        .collect::<Vec<_>>()
        .join("、");
    Err(format!("找不到转表模板「{needle}」，可用模板：{available}"))
}

pub async fn list_for_mcp(app: &AppHandle, jobs: &TableTransferJobs) -> Result<Value, String> {
    let cached = jobs
        .templates
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let app_clone = app.clone();
    let templates = tokio::task::spawn_blocking(move || resolve_templates_blocking(&app_clone, cached))
        .await
        .map_err(|error| format!("读取转表模板失败: {error}"))?;
    let windows = cfg!(target_os = "windows");
    let summaries: Vec<TableTransferTemplateSummary> = templates
        .iter()
        .map(|item| summarize_template_for_platform(item, windows))
        .collect();
    let active_job_id = jobs.active_job_id();
    Ok(serde_json::json!({
        "running": active_job_id.is_some(),
        "activeJobId": active_job_id,
        "templates": summaries,
    }))
}

pub async fn run_for_mcp(
    app: &AppHandle,
    jobs: &TableTransferJobs,
    args: Value,
) -> Result<Value, String> {
    if args.get("confirmed").and_then(Value::as_bool) != Some(true) {
        return Err("一键转表必须先取得用户确认，并传入 confirmed=true".into());
    }
    let query = args
        .get("template")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if query.is_empty() {
        return Err("必须提供 template 参数（如「决胜2」「决胜1」或自定义模板名）".into());
    }
    let skip_svn_update = args
        .get("skipSvnUpdate")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let override_strategy = match args.get("conflictStrategy") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => match value.trim() {
            "theirs" | "mine" | "manual" => Some(value.trim().to_string()),
            other => {
                return Err(format!(
                    "conflictStrategy 无效（{other}），只支持 theirs / mine / manual"
                ))
            }
        },
        _ => return Err("conflictStrategy 必须是字符串（theirs / mine / manual）".into()),
    };

    let cached = jobs
        .templates
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let app_clone = app.clone();
    let templates = tokio::task::spawn_blocking(move || resolve_templates_blocking(&app_clone, cached))
        .await
        .map_err(|error| format!("读取转表模板失败: {error}"))?;
    let matched = match_template(&templates, query)?.clone();
    let summary = summarize_template_for_platform(&matched, cfg!(target_os = "windows"));
    if !summary.ready {
        return Err(format!(
            "模板「{}」（{}）尚未就绪：{}",
            matched.name,
            matched.id,
            summary.issue.unwrap_or_else(|| "缺少有效路径".to_string())
        ));
    }

    let conflict_strategy = override_strategy.unwrap_or_else(|| matched.conflict_strategy.clone());
    let job_id = format!("mcp-transfer-{}", uuid::Uuid::new_v4().simple());
    let request = TableTransferRunRequest {
        job_id: job_id.clone(),
        script_path: matched.script_path.clone(),
        project_root: matched.project_root.clone(),
        conflict_strategy: Some(conflict_strategy.clone()),
        skip_svn_update,
    };
    let guard = jobs.register(&request.job_id)?;
    let progress = ProgressEmitter::for_app(app, &guard.job_id);
    let started = Instant::now();
    let outcome = run_inner(app, &guard, &progress, &request).await;
    match &outcome {
        Ok(result) => progress.emit(
            STAGE_DONE,
            STATUS_SUCCEEDED,
            format!("转表完成：已覆盖 {} 个文件", result.copied_files),
            None,
        ),
        Err(_) if guard.cancellation().is_cancelled() => {
            progress.emit(STAGE_DONE, STATUS_CANCELLED, "转表已取消", None)
        }
        Err(error) => progress.emit(STAGE_DONE, STATUS_FAILED, error.clone(), None),
    }
    match outcome {
        Ok(result) => Ok(serde_json::json!({
            "jobId": job_id,
            "templateId": matched.id,
            "templateName": matched.name,
            "scriptPath": matched.script_path,
            "projectRoot": matched.project_root,
            "conflictStrategy": conflict_strategy,
            "skipSvnUpdate": skip_svn_update,
            "outputDir": result.output_dir,
            "updatedDirs": result.updated_dirs,
            "copiedFiles": result.copied_files,
            "durationMs": started.elapsed().as_millis() as u64,
            "logTail": progress.captured_tail(MCP_LOG_TAIL_LIMIT),
        })),
        Err(error) => {
            let tail = progress.captured_tail(MCP_ERROR_LOG_TAIL_LIMIT);
            if tail.is_empty() || error.contains('\n') {
                Err(error)
            } else {
                Err(format!("{error}\n最近日志：\n{}", tail.join("\n")))
            }
        }
    }
}

// ── 主流程 ─────────────────────────────────────────────────────

pub async fn run(
    app: &AppHandle,
    window: &Window,
    jobs: &TableTransferJobs,
    request: TableTransferRunRequest,
) -> Result<TableTransferRunResult, String> {
    let guard = jobs.register(&request.job_id)?;
    let progress = ProgressEmitter::new(window, &guard.job_id);
    let result = run_inner(app, &guard, &progress, &request).await;
    match &result {
        Ok(result) => progress.emit(
            STAGE_DONE,
            STATUS_SUCCEEDED,
            format!("转表完成：已覆盖 {} 个文件", result.copied_files),
            None,
        ),
        Err(_) if guard.cancellation().is_cancelled() => {
            progress.emit(STAGE_DONE, STATUS_CANCELLED, "转表已取消", None)
        }
        Err(error) => progress.emit(STAGE_DONE, STATUS_FAILED, error.clone(), None),
    }
    result
}

async fn run_inner(
    app: &AppHandle,
    guard: &TableTransferJobGuard,
    progress: &ProgressEmitter,
    request: &TableTransferRunRequest,
) -> Result<TableTransferRunResult, String> {
    let script = PathBuf::from(request.script_path.trim());
    if !script.is_file() {
        return Err(format!("转表脚本不存在: {}", script.display()));
    }
    let project_root = PathBuf::from(request.project_root.trim());
    let assets = resolve_assets_dir(&project_root);
    if !assets.is_dir() {
        return Err(format!(
            "游戏工程目录下没有 assets 目录: {}（可选择工程根目录或直接选择 assets 目录）",
            assets.display()
        ));
    }
    let strategy = parse_conflict_strategy(request.conflict_strategy.as_deref());
    // Check the next stage before doing potentially expensive generation.
    let svn_target = resolve_svn_update_dir(&project_root).to_path_buf();
    let mut svn = if request.skip_svn_update {
        None
    } else {
        Some(SvnClient::for_working_copy(app, &svn_target).await?)
    };

    // 1. 解析脚本（.lnk 先解析出真实目标），并启动。完整路径进日志，状态
    //    消息保持简短（对话框状态行空间有限）。
    let launch = resolve_script_launch(&script).await?;
    progress.log(
        STAGE_SCRIPT,
        format!("开始运行转表脚本: {}", launch.display()),
    );
    progress.emit(
        STAGE_SCRIPT,
        STATUS_RUNNING,
        "脚本运行中（完成后显示日志摘要）",
        None,
    );
    let started_at = SystemTime::now();
    let script_started = Instant::now();
    let status = run_script(&launch, guard, progress).await?;
    progress.log(
        STAGE_SCRIPT,
        format!(
            "脚本结束，耗时 {:.1} 秒",
            script_started.elapsed().as_secs_f64()
        ),
    );
    ensure_not_cancelled(guard)?;
    if !status.success() {
        return Err(format!("转表脚本执行失败（{status}），详见日志"));
    }

    // 2. 定位产出目录（脚本目录或其一层子目录下、本次开始后创建的
    //    时间戳文件夹，须含 props 与 src/props）。
    progress.emit(
        STAGE_LOCATE,
        STATUS_RUNNING,
        "脚本执行完成，正在定位转表产出目录…",
        None,
    );
    let output_dir = locate_output_dir(&launch.work_dir, started_at).await?;
    progress.emit(
        STAGE_LOCATE,
        STATUS_RUNNING,
        format!("找到产出目录: {}", output_dir.display()),
        None,
    );
    ensure_not_cancelled(guard)?;

    // 3. SVN 更新用户选择的游戏工程目录（等同于在资源管理器里对该文件夹
    //    点「SVN 更新」）。只更新 assets/props 与 src/props 时，工程里其它
    //    已提交改动不会被拉下来，日志会显示 At revision N，看起来像没更新。
    let props_dir = assets.join("props");
    let src_props_dir = assets.join("src").join("props");
    ensure_not_cancelled(guard)?;
    let updated_dirs = if let Some(svn) = svn.as_mut() {
        let svn_started = Instant::now();
        let leftover = svn_update_with_strategy(svn, &svn_target, strategy, progress).await?;
        progress.log(
            STAGE_SVN,
            format!(
                "SVN 更新结束，耗时 {:.1} 秒",
                svn_started.elapsed().as_secs_f64()
            ),
        );
        if !leftover.is_empty() {
            return Err(format_manual_conflict_error(&svn_target, &leftover));
        }
        vec![svn_target.to_string_lossy().to_string()]
    } else {
        progress.log(
            STAGE_SVN,
            "已在版本更新前置步骤完成 SVN 更新与文件同步，跳过转表内 SVN 更新".to_string(),
        );
        Vec::new()
    };

    // 4. 合并覆盖拷贝 props/* 与 src/props/* 进工程 assets。
    ensure_not_cancelled(guard)?;
    progress.emit(
        STAGE_COPY,
        STATUS_RUNNING,
        format!("开始拷贝产出到工程: {}", assets.display()),
        None,
    );
    let copy_pairs = [
        (output_dir.join("props"), props_dir),
        (output_dir.join("src").join("props"), src_props_dir),
    ];
    let copy_progress = progress.clone();
    let cancellation = guard.cancellation();
    let copy_started = Instant::now();
    let copied_files = tokio::task::spawn_blocking(move || {
        let mut count = 0u64;
        for (from, to) in &copy_pairs {
            merge_copy_dir(from, to, &mut count, Some(&copy_progress), &cancellation)?;
        }
        Ok::<u64, String>(count)
    })
    .await
    .map_err(|error| format!("拷贝任务执行失败: {error}"))??;
    progress.log(
        STAGE_COPY,
        format!(
            "拷贝结束，耗时 {:.1} 秒，共 {copied_files} 个文件",
            copy_started.elapsed().as_secs_f64()
        ),
    );

    Ok(TableTransferRunResult {
        output_dir: output_dir.to_string_lossy().to_string(),
        updated_dirs,
        copied_files,
    })
}

fn ensure_not_cancelled(guard: &TableTransferJobGuard) -> Result<(), String> {
    if guard.cancellation().is_cancelled() {
        Err("转表已取消".into())
    } else {
        Ok(())
    }
}

/// 用户既可能选工程根目录（`D:\client\jswz`），也可能直接选到 assets 层
/// （`D:\client\jswz\assets`）——两种情况都归一到 assets 目录。
fn resolve_assets_dir(project_root: &Path) -> PathBuf {
    let leaf_is_assets = project_root
        .file_name()
        .map(|name| name.to_string_lossy().eq_ignore_ascii_case("assets"))
        .unwrap_or(false);
    if leaf_is_assets {
        project_root.to_path_buf()
    } else {
        project_root.join("assets")
    }
}

/// 覆盖前 SVN 更新的目标：用户选的游戏工程文件夹（或其中的 assets）。
/// 等同于在该文件夹上点「SVN 更新」，而不是只更新 props 两个子目录。
fn resolve_svn_update_dir(project_root: &Path) -> &Path {
    project_root
}

// ── 脚本解析与执行 ─────────────────────────────────────────────

#[derive(Debug, PartialEq, Eq)]
enum ScriptKind {
    Exe,
    Batch,
}

struct ScriptLaunch {
    program: PathBuf,
    args: Vec<String>,
    work_dir: PathBuf,
    kind: ScriptKind,
}

impl ScriptLaunch {
    fn display(&self) -> String {
        self.program.to_string_lossy().to_string()
    }
}

/// 把用户选择的脚本解析成可直接执行的形态。`.lnk` 快捷方式先经
/// PowerShell COM 解析出目标/参数/工作目录；bat 类脚本的工作目录必须是
/// 脚本所在目录，因为脚本内部普遍使用 `../../props` 这类相对路径。
async fn resolve_script_launch(script: &Path) -> Result<ScriptLaunch, String> {
    let extension = script
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !cfg!(target_os = "windows") {
        if !matches!(extension.as_str(), "sh" | "command") {
            return Err("Mac 转表请选择 .sh / .command 启动脚本，不能直接运行 Windows 脚本".into());
        }
        return Ok(ScriptLaunch {
            program: script.to_path_buf(),
            args: Vec::new(),
            work_dir: script.parent().unwrap_or_else(|| Path::new(".")).to_path_buf(),
            kind: ScriptKind::Batch,
        });
    }
    match extension.as_str() {
        "exe" => Ok(ScriptLaunch {
            program: script.to_path_buf(),
            args: Vec::new(),
            work_dir: script
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".")),
            kind: ScriptKind::Exe,
        }),
        "bat" | "cmd" => Ok(ScriptLaunch {
            program: script.to_path_buf(),
            args: Vec::new(),
            work_dir: script
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".")),
            kind: ScriptKind::Batch,
        }),
        #[cfg(not(target_os = "windows"))]
        "lnk" => Err("快捷方式(.lnk)仅支持 Windows".into()),
        #[cfg(target_os = "windows")]
        "lnk" => {
            if !cfg!(target_os = "windows") {
                return Err("快捷方式(.lnk)仅支持 Windows".into());
            }
            let shortcut = resolve_windows_shortcut(script).await?;
            let target = PathBuf::from(shortcut.target_path.trim());
            if !target.is_file() {
                return Err(format!(
                    "快捷方式指向的目标不存在: {}",
                    target.display()
                ));
            }
            let target_extension = target
                .extension()
                .map(|value| value.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let kind = match target_extension.as_str() {
                "exe" => ScriptKind::Exe,
                "bat" | "cmd" => ScriptKind::Batch,
                other => {
                    return Err(format!(
                        "快捷方式指向的目标类型（.{other}）不是可执行脚本，仅支持 exe/bat/cmd"
                    ))
                }
            };
            let work_dir = if shortcut.working_directory.trim().is_empty() {
                target
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
            } else {
                PathBuf::from(shortcut.working_directory.trim())
            };
            Ok(ScriptLaunch {
                program: target,
                args: split_shortcut_arguments(&shortcut.arguments),
                work_dir,
                kind,
            })
        }
        other => Err(format!(
            "不支持的脚本类型（.{other}），请选择 exe / bat / cmd / lnk 转表脚本"
        )),
    }
}

#[cfg(target_os = "windows")]
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WindowsShortcutInfo {
    target_path: Option<String>,
    arguments: Option<String>,
    working_directory: Option<String>,
}

#[cfg(target_os = "windows")]
struct ResolvedShortcut {
    target_path: String,
    arguments: String,
    working_directory: String,
}

/// 通过 PowerShell 的 WScript.Shell COM 解析 .lnk。PowerShell 在受支持的
/// Windows 版本上始终可用；输出为 JSON，避免逐行文本解析的编码问题。
#[cfg(target_os = "windows")]
async fn resolve_windows_shortcut(path: &Path) -> Result<ResolvedShortcut, String> {
    let escaped = path.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{escaped}'); \
         [PSCustomObject]@{{ TargetPath=$s.TargetPath; Arguments=$s.Arguments; \
         WorkingDirectory=$s.WorkingDirectory }} | ConvertTo-Json -Compress"
    );
    let output = tokio_command_without_window("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .await
        .map_err(|error| format!("解析快捷方式失败: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "解析快捷方式失败（{}）: {}",
            output.status,
            decode_console(&output.stderr)
        ));
    }
    // PowerShell 在中文系统上按 GBK 输出，含中文路径时直接 from_slice 会因
    // 非法 UTF-8 字节失败；先经 decode_console（UTF-8 → GBK 回退）再解析。
    let info: WindowsShortcutInfo = serde_json::from_str(&decode_console(&output.stdout))
        .map_err(|error| format!("解析快捷方式结果失败: {error}"))?;
    let target_path = info.target_path.unwrap_or_default();
    if target_path.trim().is_empty() {
        return Err("快捷方式没有指向任何目标".into());
    }
    Ok(ResolvedShortcut {
        target_path,
        arguments: info.arguments.unwrap_or_default(),
        working_directory: info.working_directory.unwrap_or_default(),
    })
}

/// 快捷方式的参数字符串按空白切分。转表脚本约定"双击式无参数"，这里只为
/// 兼容带简单参数的快捷方式；含引号的复杂参数行不支持。
fn split_shortcut_arguments(arguments: &str) -> Vec<String> {
    arguments
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

#[cfg(target_os = "windows")]
fn build_script_command(launch: &ScriptLaunch) -> tokio::process::Command {
    if launch.kind == ScriptKind::Exe && launch.args.is_empty() {
        let mut command = tokio::process::Command::new(&launch.program);
        // tokio::process::Command 自带 creation_flags 固有方法，无需扩展 trait。
        command.creation_flags(CREATE_NO_WINDOW);
        return command;
    }
    // bat/cmd 经 cmd 解释执行。必须用 /d /s /c + raw_arg 手工拼命令行：
    // 用普通 .arg() 传带引号的字符串时，Rust 会把内嵌引号转义成 \"，
    // 而 cmd 不认这种转义，最终路径带着引号执行，报"不是内部或外部命令"。
    // /s /c ""path"" 是 cmd 官方文档形态：剥掉最外层引号后原样执行。
    let line = if launch.args.is_empty() {
        format!("\"{}\"", launch.program.display())
    } else {
        format!("\"{}\" {}", launch.program.display(), launch.args.join(" "))
    };
    let mut command = tokio::process::Command::new("cmd");
    command.creation_flags(CREATE_NO_WINDOW);
    {
        use std::os::windows::process::CommandExt;
        command
            .as_std_mut()
            .args(["/d", "/s", "/c"])
            .raw_arg(format!("\"{line}\""));
    }
    command
}

#[cfg(not(target_os = "windows"))]
fn build_script_command(launch: &ScriptLaunch) -> tokio::process::Command {
    let mut command = tokio::process::Command::new("/bin/bash");
    command.arg(&launch.program).args(&launch.args);
    // Finder-launched apps do not inherit the user's interactive shell PATH.
    let path = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    command.env("PATH", format!("{path}:{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"));
    #[cfg(unix)]
    command.process_group(0);
    command
}

/// 打开一份可被脚本进程和本进程同时使用的日志文件。Windows 必须显式
/// FILE_SHARE_READ|WRITE，否则子进程继承句柄后本进程无法再读。
fn open_shared_log_file(path: &Path) -> Result<std::fs::File, String> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true).read(true);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0x0000_0007);
    }
    opts.open(path)
        .map_err(|error| format!("创建脚本日志失败（{}）: {error}", path.display()))
}

fn script_log_path(job_id: &str) -> PathBuf {
    std::env::temp_dir().join(format!("dbscout-{job_id}-script.log"))
}

/// 读脚本日志并截成末尾若干行。中文 Windows 上 cmd/svn/node 常是 GBK。
fn read_log_tail(path: &Path, max_lines: usize) -> (usize, Vec<String>) {
    let bytes = std::fs::read(path).unwrap_or_default();
    let text = decode_console(&bytes);
    let lines: Vec<String> = text
        .lines()
        .map(|line| line.trim_end().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    let total = lines.len();
    if total <= max_lines {
        (total, lines)
    } else {
        (total, lines[total - max_lines..].to_vec())
    }
}

fn emit_log_tail<F: Fn(String)>(sink: &F, total: usize, tail: &[String], label: &str) {
    if total == 0 {
        return;
    }
    if total > tail.len() {
        sink(format!(
            "… {label}共 {total} 行，已省略前 {} 行",
            total - tail.len()
        ));
    }
    if !tail.is_empty() {
        sink(tail.join("\n"));
    }
}

/// 按既定方式启动转表脚本：工作目录、stdin 置 null（bat 末尾的 `pause`
/// 会因此立即返回而不是等按键）、stdout/stderr 写入共享日志文件、无窗口。
/// 不把输出接到管道上——管道一满且 UI 来不及读，脚本自己就会停。
fn spawn_script(
    launch: &ScriptLaunch,
    log_path: &Path,
) -> Result<tokio::process::Child, String> {
    let log_file = open_shared_log_file(log_path)?;
    let stdout = log_file
        .try_clone()
        .map_err(|error| format!("复制脚本日志句柄失败: {error}"))?;
    let mut command = build_script_command(launch);
    command
        .current_dir(&launch.work_dir)
        .stdin(std::process::Stdio::null())
        .stdout(stdout)
        .stderr(log_file)
        .kill_on_drop(true);
    command.spawn().map_err(|error| {
        format!(
            "启动转表脚本失败（{}）: {error}",
            launch.program.display()
        )
    })
}

/// 运行转表脚本。过程中不把输出转发到 UI；结束后把日志末尾一次送进 sink。
/// 取消时按进程树强杀。
async fn run_script(
    launch: &ScriptLaunch,
    guard: &TableTransferJobGuard,
    progress: &ProgressEmitter,
) -> Result<std::process::ExitStatus, String> {
    let progress = progress.clone();
    run_script_with_log_sink(launch, guard, move |line| progress.log(STAGE_SCRIPT, line)).await
}

async fn run_script_with_log_sink<F>(
    launch: &ScriptLaunch,
    guard: &TableTransferJobGuard,
    sink: F,
) -> Result<std::process::ExitStatus, String>
where
    F: Fn(String),
{
    let log_path = script_log_path(&guard.job_id);
    let mut child = spawn_script(launch, &log_path)?;
    if let Some(pid) = child.id() {
        guard.store_child_pid(pid);
    }

    let cancellation = guard.cancellation();
    let status = tokio::select! {
        result = child.wait() => {
            result.map_err(|error| format!("等待转表脚本结束失败: {error}"))?
        }
        _ = cancellation.cancelled() => {
            if let Some(pid) = child.id() {
                kill_process_tree(pid);
            }
            guard.clear_child_pid();
            let _ = std::fs::remove_file(&log_path);
            return Err("转表已取消".into());
        }
    };
    guard.clear_child_pid();
    let (total, tail) = read_log_tail(&log_path, SCRIPT_LOG_TAIL_LINES);
    emit_log_tail(&sink, total, &tail, "脚本输出");
    let _ = std::fs::remove_file(&log_path);
    Ok(status)
}

// ── 产出目录探测 ───────────────────────────────────────────────

/// 产出目录名形如 `2026-06-30 10-58-23`（YYYY-MM-DD HH-mm-ss，19 字符）。
fn is_timestamp_dir_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() != 19 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| match index {
        4 | 7 | 13 | 16 => *byte == b'-',
        10 => *byte == b' ',
        _ => byte.is_ascii_digit(),
    })
}

async fn locate_output_dir(work_dir: &Path, started_at: SystemTime) -> Result<PathBuf, String> {
    let deadline = tokio::time::Instant::now() + OUTPUT_DISCOVERY_TIMEOUT;
    loop {
        if let Some(dir) = find_latest_output_dir(work_dir, started_at) {
            return Ok(dir);
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(OUTPUT_DISCOVERY_POLL).await;
    }
    Err(format!(
        "没有在 {} 及其一层子目录里找到本次生成的转表产出目录（名称形如 \"YYYY-MM-DD HH-mm-ss\" 且包含 props 与 src/props 子目录）",
        work_dir.display()
    ))
}

/// 在脚本工作目录及其一层子目录（决胜2 会先套一层库名目录）里找最新的
/// 有效产出目录：名称是时间戳、创建时间不早于本次开始、含 props 与
/// src/props。
fn find_latest_output_dir(work_dir: &Path, started_at: SystemTime) -> Option<PathBuf> {
    let mut containers = vec![work_dir.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(work_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                containers.push(path);
            }
        }
    }
    let mut best: Option<(PathBuf, SystemTime)> = None;
    for container in containers {
        let Ok(entries) = std::fs::read_dir(&container) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !is_timestamp_dir_name(name) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let created = metadata
                .created()
                .or_else(|_| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            if created + CREATED_SKEW_TOLERANCE < started_at {
                continue;
            }
            if !path.join("props").is_dir() || !path.join("src").join("props").is_dir() {
                continue;
            }
            if best.as_ref().map_or(true, |(_, time)| created > *time) {
                best = Some((path, created));
            }
        }
    }
    best.map(|(path, _)| path)
}

// ── SVN 更新与冲突处理 ─────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConflictStrategy {
    Theirs,
    Mine,
    Manual,
}

fn parse_conflict_strategy(value: Option<&str>) -> ConflictStrategy {
    match value.map(str::trim) {
        Some("mine") => ConflictStrategy::Mine,
        Some("manual") => ConflictStrategy::Manual,
        _ => ConflictStrategy::Theirs,
    }
}

fn svn_update_accept_arg(strategy: ConflictStrategy) -> &'static str {
    match strategy {
        ConflictStrategy::Theirs => "theirs-full",
        ConflictStrategy::Mine => "mine-full",
        ConflictStrategy::Manual => "postpone",
    }
}

fn conflict_strategy_auto_resolves(strategy: ConflictStrategy) -> bool {
    !matches!(strategy, ConflictStrategy::Manual)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SvnConflictPath {
    path: PathBuf,
    is_tree: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TheirsConflictAction {
    CleanupWorkingCopy,
    RevertConflictedPaths,
    UpdateTheirsFull,
}

/// 「云端为准」消残留冲突：有树冲突时必须先清理工作副本，再还原冲突文件。
fn theirs_conflict_actions(has_tree_conflict: bool) -> &'static [TheirsConflictAction] {
    if has_tree_conflict {
        &[
            TheirsConflictAction::CleanupWorkingCopy,
            TheirsConflictAction::RevertConflictedPaths,
            TheirsConflictAction::CleanupWorkingCopy,
            TheirsConflictAction::UpdateTheirsFull,
        ]
    } else {
        &[
            TheirsConflictAction::RevertConflictedPaths,
            TheirsConflictAction::UpdateTheirsFull,
        ]
    }
}

fn format_theirs_conflict_progress(total: usize, tree_count: usize) -> String {
    if tree_count > 0 {
        format!(
            "发现 {total} 个残留冲突（含 {tree_count} 个树冲突），按「云端为准」先清理再还原…"
        )
    } else {
        format!("发现 {total} 个残留冲突，按「云端为准」自动处理…")
    }
}

fn conflict_paths(entries: &[SvnConflictPath]) -> Vec<PathBuf> {
    entries.iter().map(|entry| entry.path.clone()).collect()
}

fn format_manual_conflict_error(target: &Path, conflicts: &[PathBuf]) -> String {
    let listing = conflicts
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "发现 {} 个 SVN 冲突（{}），已暂停覆盖拷贝。当前是「遇到冲突由我处理」，请手动解决后再转表:\n{listing}",
        conflicts.len(),
        target.display()
    )
}

/// 对一个工作副本目录执行 update。云端/本地为准时自动消冲突；
/// 「由我处理」只 postpone，把残留冲突交还给调用方，不覆盖拷贝。
async fn svn_update_with_strategy(
    svn: &mut SvnClient,
    target: &Path,
    strategy: ConflictStrategy,
    progress: &ProgressEmitter,
) -> Result<Vec<PathBuf>, String> {
    progress.emit(
        STAGE_SVN,
        STATUS_RUNNING,
        format!("SVN 更新: {}", target.display()),
        None,
    );
    let accept = svn_update_accept_arg(strategy);
    // 不先 cleanup：大工作副本上每次 cleanup 都要扫一遍，多数时候是浪费。
    // 只有 update 报锁定时才清理再试。
    let update_args = ["update", "--non-interactive", "--accept", accept];
    let mut update_result = run_svn(svn, target, &update_args, progress).await;
    let update_error = update_result.as_ref().err().cloned();
    if let Some(first_error) = update_error {
        if is_working_copy_locked(&first_error) {
            progress.log(STAGE_SVN, "检测到工作副本锁定，自动清理后重试…".to_string());
            run_svn(svn, target, &["cleanup", "--non-interactive"], progress)
                .await
                .map_err(|error| {
                    format!("svn cleanup 重试失败（{}）: {error}", target.display())
                })?;
            update_result = run_svn(svn, target, &update_args, progress).await;
        }
        // 文本冲突、树冲突（E155027）都会让 update 以 exit 1 结束。
        // 「云端/本地为准」不能在这里直接失败，否则到不了后面的自动消冲突。
    }

    // A failed connection must not be turned into success by resolving old conflicts.
    if let Err(error) = &update_result {
        if svn_client::update_connection_failed(error) {
            return Err(error.clone());
        }
    }
    let conflicts = svn_conflicted_entries(svn, target).await?;
    if conflicts.is_empty() {
        update_result.map_err(|error| format!("svn update 失败（{}）: {error}", target.display()))?;
        return Ok(Vec::new());
    }
    if !conflict_strategy_auto_resolves(strategy) {
        progress.log(
            STAGE_SVN,
            format!(
                "发现 {} 个冲突，按「遇到冲突由我处理」暂停覆盖拷贝",
                conflicts.len()
            ),
        );
        return Ok(conflict_paths(&conflicts));
    }
    if strategy == ConflictStrategy::Theirs {
        let tree_count = conflicts.iter().filter(|entry| entry.is_tree).count();
        progress.log(
            STAGE_SVN,
            format_theirs_conflict_progress(conflicts.len(), tree_count),
        );
        resolve_conflicts_theirs(svn, target, &conflicts, &update_args, progress).await?;
    } else {
        progress.log(
            STAGE_SVN,
            format!(
                "发现 {} 个残留冲突，按\"本地为准\"自动处理…",
                conflicts.len()
            ),
        );
        run_svn(
            svn,
            target,
            &["resolve", "--accept", "working", "-R", "--non-interactive"],
            progress,
        )
        .await
        .map_err(|error| format!("svn resolve 失败（{}）: {error}", target.display()))?;
    }

    let remaining = svn_conflicted_entries(svn, target).await?;
    if !remaining.is_empty() {
        let listing = remaining
            .iter()
            .map(|entry| entry.path.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!(
            "仍有 {} 个 SVN 冲突无法自动处理（{}），请手动解决后重试:\n{listing}",
            remaining.len(),
            target.display()
        ));
    }
    Ok(Vec::new())
}

async fn svn_cleanup(
    svn: &mut SvnClient,
    target: &Path,
    progress: &ProgressEmitter,
) -> Result<(), String> {
    run_svn(svn, target, &["cleanup", "--non-interactive"], progress)
        .await
        .map_err(|error| format!("svn cleanup 失败（{}）: {error}", target.display()))
}

async fn revert_conflict_path(
    svn: &mut SvnClient,
    target: &Path,
    entry: &SvnConflictPath,
    progress: &ProgressEmitter,
) -> Result<(), String> {
    let revert_args = ["revert", "-R", "--non-interactive"];
    if run_svn(svn, &entry.path, &revert_args, progress).await.is_ok() {
        return Ok(());
    }
    progress.log(
        STAGE_SVN,
        format!("还原失败，先清理再重试: {}", entry.path.display()),
    );
    svn_cleanup(svn, target, progress).await?;
    if entry.is_tree {
        // 树冲突不能 theirs-full，只能先标成 working，再还原丢掉本地改动。
        let _ = run_svn(
            svn,
            &entry.path,
            &["resolve", "--accept", "working", "--non-interactive"],
            progress,
        )
        .await;
    }
    run_svn(svn, &entry.path, &revert_args, progress)
        .await
        .map_err(|error| format!("svn revert 失败（{}）: {error}", entry.path.display()))
}

async fn resolve_conflicts_theirs(
    svn: &mut SvnClient,
    target: &Path,
    conflicts: &[SvnConflictPath],
    update_args: &[&str],
    progress: &ProgressEmitter,
) -> Result<(), String> {
    let has_tree = conflicts.iter().any(|entry| entry.is_tree);
    for action in theirs_conflict_actions(has_tree) {
        match action {
            TheirsConflictAction::CleanupWorkingCopy => {
                progress.log(STAGE_SVN, "清理工作副本…".to_string());
                svn_cleanup(svn, target, progress).await?;
            }
            TheirsConflictAction::RevertConflictedPaths => {
                for entry in conflicts {
                    revert_conflict_path(svn, target, entry, progress).await?;
                }
            }
            TheirsConflictAction::UpdateTheirsFull => {
                run_svn(svn, target, update_args, progress)
                    .await
                    .map_err(|error| {
                        format!("冲突处理后 svn update 失败（{}）: {error}", target.display())
                    })?;
            }
        }
    }
    Ok(())
}

async fn run_svn(
    svn: &mut SvnClient,
    target: &Path,
    args: &[&str],
    progress: &ProgressEmitter,
) -> Result<(), String> {
    let output = svn
        .run(args, target, &|line| progress.log(STAGE_SVN, line))
        .await?;
    let stdout = decode_console(&output.stdout);
    let stderr = decode_console(&output.stderr);
    let svn_lines: Vec<String> = stdout
        .lines()
        .chain(stderr.lines())
        .map(|line| line.trim_end().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    let total = svn_lines.len();
    let tail = if total > SVN_LOG_TAIL_LINES {
        &svn_lines[total - SVN_LOG_TAIL_LINES..]
    } else {
        svn_lines.as_slice()
    };
    emit_log_tail(
        &|line| progress.log(STAGE_SVN, line),
        total,
        tail,
        &format!("svn {}", args[0]),
    );
    if output.status.success() {
        return Ok(());
    }
    Err(format_svn_command_error(
        args[0],
        output.status,
        &stdout,
        &stderr,
    ))
}

fn is_working_copy_locked(error: &str) -> bool {
    error.contains("locked") || error.contains("E155004") || error.contains("工作副本")
}

/// 失败说明只留 `svn:` 行。完整 U/A/D/C 清单已经进进度日志，再塞进错误
/// 会把转表弹框撑破。
fn format_svn_command_error(
    command: &str,
    status: impl std::fmt::Display,
    stdout: &str,
    stderr: &str,
) -> String {
    let summary = summarize_svn_error_lines(stdout, stderr);
    if summary.is_empty() {
        format!("svn {command} 失败: {status}")
    } else {
        format!("svn {command} 失败: {status}\n{summary}")
    }
}

fn summarize_svn_error_lines(stdout: &str, stderr: &str) -> String {
    stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .filter(|line| line.starts_with("svn:") || line.starts_with("svn："))
        .collect::<Vec<_>>()
        .join("\n")
}

async fn svn_conflicted_entries(
    svn: &mut SvnClient,
    target: &Path,
) -> Result<Vec<SvnConflictPath>, String> {
    let output = svn
        .run(&["status", "--non-interactive"], target, &|_| {})
        .await?;
    if !output.status.success() {
        return Err(format!(
            "svn status 失败: {}\n{}",
            output.status,
            decode_console(&output.stderr)
        ));
    }
    Ok(parse_svn_conflict_entries(&decode_console(&output.stdout)))
}

/// 解析 `svn status` 输出里的冲突项：首列 `C`（文本/属性冲突）或第 7 列
/// `C`（树冲突）。路径从第 9 列开始（前 8 字节是 ASCII 状态列，切片安全）。
/// 目标以绝对路径传给 svn 时，输出路径同样是绝对路径。
fn parse_svn_conflict_entries(status_output: &str) -> Vec<SvnConflictPath> {
    let mut entries = Vec::new();
    for line in status_output.lines() {
        let bytes = line.as_bytes();
        if bytes.len() <= 8 {
            continue;
        }
        let text_conflict = bytes[0] == b'C';
        let tree_conflict = bytes[6] == b'C';
        if !text_conflict && !tree_conflict {
            continue;
        }
        let path = line[8..].trim();
        if !path.is_empty() {
            entries.push(SvnConflictPath {
                path: PathBuf::from(path),
                is_tree: tree_conflict,
            });
        }
    }
    entries
}

#[cfg(test)]
fn parse_svn_conflicts(status_output: &str) -> Vec<PathBuf> {
    conflict_paths(&parse_svn_conflict_entries(status_output))
}

// ── 合并拷贝 ───────────────────────────────────────────────────

/// 递归合并拷贝：覆盖同名文件、保留目标目录里多出来的文件（.meta、
/// propfunction.js 等），不删除任何目标文件。`progress` 为 None 时只拷贝
/// 不上报（单元测试用）。
fn merge_copy_dir(
    from: &Path,
    to: &Path,
    count: &mut u64,
    progress: Option<&ProgressEmitter>,
    cancellation: &WorkCancellation,
) -> Result<(), String> {
    if cancellation.is_cancelled() {
        return Err("转表已取消".into());
    }
    std::fs::create_dir_all(to)
        .map_err(|error| format!("创建目录失败（{}）: {error}", to.display()))?;
    let entries = std::fs::read_dir(from)
        .map_err(|error| format!("读取目录失败（{}）: {error}", from.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("读取目录项失败（{}）: {error}", from.display()))?;
        let source = entry.path();
        let destination = to.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取文件类型失败（{}）: {error}", source.display()))?;
        if file_type.is_dir() {
            merge_copy_dir(&source, &destination, count, progress, cancellation)?;
        } else if file_type.is_file() {
            std::fs::copy(&source, &destination).map_err(|error| {
                format!(
                    "复制文件失败 {} → {}: {error}",
                    source.display(),
                    destination.display()
                )
            })?;
            *count += 1;
            if *count % COPY_PROGRESS_INTERVAL == 0 {
                if let Some(progress) = progress {
                    progress.emit(
                        STAGE_COPY,
                        STATUS_RUNNING,
                        format!("已复制 {count} 个文件…"),
                        None,
                    );
                }
            }
        }
    }
    Ok(())
}

// ── 工具 ───────────────────────────────────────────────────────

fn tokio_command_without_window(program: impl AsRef<Path>) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program.as_ref());
    #[cfg(target_os = "windows")]
    {
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Windows 控制台程序输出通常是 GBK（中文系统）；先按 UTF-8 尝试，失败再
/// 按 GBK 解码，保证脚本与 svn 的日志在前端可读。
pub(crate) fn decode_console(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    #[cfg(target_os = "windows")]
    {
        let (text, _, _) = encoding_rs::GBK.decode(bytes);
        return text.into_owned();
    }
    #[cfg(not(target_os = "windows"))]
    String::from_utf8_lossy(bytes).into_owned()
}

/// 按进程树强杀（cmd /c 派生的子进程一并结束）。尽力而为，失败静默。
pub(crate) fn kill_process_tree(pid: u32) {
    if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("taskkill");
        command.args(["/PID", &pid.to_string(), "/T", "/F"]);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let _ = command.status();
    } else {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[cfg(unix)]
    #[tokio::test]
    async fn mac_script_runs_without_executable_permission_and_preserves_spaces() {
        let temp = TestTempDir::create("mac-script");
        let script = temp.path().join("convert tables.command");
        std::fs::write(&script, "printf 'mac-output'; exit 7\n").unwrap();
        let launch = resolve_script_launch(&script).await.unwrap();
        let log = temp.path().join("output.log");
        let mut child = spawn_script(&launch, &log).unwrap();
        assert_eq!(child.wait().await.unwrap().code(), Some(7));
        assert_eq!(std::fs::read_to_string(log).unwrap(), "mac-output");
        assert!(resolve_script_launch(&temp.path().join("windows.bat")).await.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelling_mac_script_stops_its_children() {
        let temp = TestTempDir::create("mac-cancel");
        let script = temp.path().join("convert.command");
        let heartbeat = temp.path().join("heartbeat");
        std::fs::write(&script,
            "(trap '' TERM; while true; do echo tick >> heartbeat; sleep 0.02; done) &\nwait\n"
        ).unwrap();
        let launch = resolve_script_launch(&script).await.unwrap();
        let mut child = spawn_script(&launch, &temp.path().join("log")).unwrap();
        for _ in 0..100 {
            if heartbeat.exists() { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(heartbeat.exists());
        kill_process_tree(child.id().unwrap());
        tokio::time::timeout(Duration::from_secs(2), child.wait()).await.unwrap().unwrap();
        let before = std::fs::read(&heartbeat).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(before, std::fs::read(&heartbeat).unwrap());
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires local svn and svnadmin; only touches a temporary repository"]
    async fn mac_transfer_local_svn_and_merge() {
        let temp = TestTempDir::create("mac-transfer");
        let repository = temp.path().join("repository");
        let project = temp.path().join("游戏 工程");
        let svn = |args: &[&str]| {
            let output = std::process::Command::new("svn").args(args).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        };
        assert!(std::process::Command::new("svnadmin").arg("create").arg(&repository).status().unwrap().success());
        svn(&["checkout", &format!("file://{}", repository.display()), project.to_str().unwrap()]);
        std::fs::create_dir_all(project.join("assets/props")).unwrap();
        std::fs::write(project.join("assets/props/keep.meta"), "preserve").unwrap();
        svn(&["add", project.join("assets").to_str().unwrap()]);
        svn(&["commit", "-m", "fixture", project.to_str().unwrap()]);
        let script = temp.path().join("生成 配置.command");
        std::fs::write(&script, "mkdir -p 'config/2026-10-21 01-02-03/props' 'config/2026-10-21 01-02-03/src/props'\nprintf '{}' > 'config/2026-10-21 01-02-03/props/sample.json'\nprintf 'export {}' > 'config/2026-10-21 01-02-03/src/props/sample.ts'\n").unwrap();
        let started = SystemTime::now();
        let launch = resolve_script_launch(&script).await.unwrap();
        assert!(spawn_script(&launch, &temp.path().join("log")).unwrap().wait().await.unwrap().success());
        let output = locate_output_dir(temp.path(), started).await.unwrap();
        svn(&["update", "--non-interactive", "--accept", "postpone", project.to_str().unwrap()]);
        let mut count = 0;
        for relative in ["props", "src/props"] {
            merge_copy_dir(&output.join(relative), &project.join("assets").join(relative), &mut count, None, &WorkCancellation::default()).unwrap();
        }
        assert_eq!(count, 2);
        assert_eq!(std::fs::read_to_string(project.join("assets/props/keep.meta")).unwrap(), "preserve");
        assert!(project.join("assets/src/props/sample.ts").is_file());
    }

    static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    pub(super) struct TestTempDir {
        path: PathBuf,
    }

    impl TestTempDir {
        pub(super) fn create(prefix: &str) -> Self {
            let timestamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "{prefix}-{}-{timestamp}-{counter}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self { path }
        }

        pub(super) fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn shortcut_json_with_chinese_parses_after_console_decode() {
        // 中文系统上 PowerShell 输出 GBK 字节；decode_console 必须能还原含
        // 中文路径的 JSON，否则 serde_json 会报 invalid unicode code point。
        let json = r#"{"TargetPath":"D:\\client\\tool\\生成配置\\gen.bat","Arguments":"","WorkingDirectory":"D:\\client\\tool\\生成配置"}"#;
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode(json);
        let decoded = decode_console(gbk_bytes.as_ref());
        let info: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(
            info["TargetPath"].as_str().unwrap(),
            "D:\\client\\tool\\生成配置\\gen.bat"
        );
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn batch_script_with_gbk_output_and_pause_completes() {
        // 真实模拟转表 bat：GBK 编码的中文 echo + 末尾 pause。回归验证：
        // GBK 输出不再冲垮读取器（曾经 .lines() 遇 GBK 报错→管道关闭→
        // node 写输出撞 broken pipe 退出 1→pause 写不动退出码变 1）。
        let temp = TestTempDir::create("table-transfer-bat");
        let (gbk, _, _) = encoding_rs::GBK.encode("@echo off\r\necho 转表开始-决胜\r\npause\r\n");
        let bat_path = temp.path().join("gen.bat");
        std::fs::write(&bat_path, gbk.as_ref()).unwrap();
        let launch = ScriptLaunch {
            program: bat_path,
            args: Vec::new(),
            work_dir: temp.path().to_path_buf(),
            kind: ScriptKind::Batch,
        };
        let log_path = temp.path().join("script.log");
        let mut child = spawn_script(&launch, &log_path).expect("spawn bat");
        let status = child.wait().await.expect("wait bat");
        assert!(status.success(), "bat should exit 0, got {status}");
        let (_total, lines) = read_log_tail(&log_path, 50);
        assert!(
            lines.iter().any(|line| line.contains("转表开始-决胜")),
            "GBK 中文输出应被正确解码: {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("请按任意键继续") || line.contains("Press any key to continue")),
            "pause 的提示行也应出现: {lines:?}"
        );
    }

    fn write_identity(path: &Path, file_name: &str, name: &str) {
        std::fs::create_dir_all(path.join("assets")).unwrap();
        std::fs::write(
            path.join(file_name),
            format!(r#"{{"name":"{name}"}}"#),
        )
        .unwrap();
    }

    #[test]
    fn skips_c_drive_and_discovers_juesheng_layouts() {
        assert!(is_c_drive_root(Path::new(r"C:\")));
        assert!(is_c_drive_root(Path::new("C:")));
        assert!(!is_c_drive_root(Path::new(r"C:\Users")));
        assert!(!is_c_drive_root(Path::new(r"D:\client\jswz")));

        let temp = TestTempDir::create("table-transfer-discover");
        let jswz = temp.path().join("client").join("jswz");
        write_identity(&jswz, "package.json", "jswz");
        let jswz_script_dir = temp
            .path()
            .join("client")
            .join("tool")
            .join("生成配置")
            .join("1-生成全部配置-客户端");
        std::fs::create_dir_all(&jswz_script_dir).unwrap();
        let jswz_script = jswz_script_dir.join("4区生成全部配置.bat");
        std::fs::write(&jswz_script, b"@echo off\r\n").unwrap();
        std::fs::write(jswz_script_dir.join("3区生成全部配置.bat"), b"@echo off\r\n").unwrap();

        let nzg = temp.path().join("Versions").join("nzg");
        write_identity(&nzg, "project.json", "nzg");
        let nzg_script_dir = temp
            .path()
            .join("Versions")
            .join("tools")
            .join("生成配置")
            .join("1-生成全部配置-客户端");
        std::fs::create_dir_all(&nzg_script_dir).unwrap();
        let nzg_script = nzg_script_dir.join("1.生成全部配置.bat");
        std::fs::write(&nzg_script, b"@echo off\r\n").unwrap();

        let found = discover_in_roots_for_platform(&[temp.path().to_path_buf()], &[], true);
        let juesheng2 = found.get("juesheng-2").unwrap();
        assert_eq!(juesheng2.project_root.as_ref(), Some(&jswz));
        assert_eq!(juesheng2.script_path.as_ref(), Some(&jswz_script));
        let juesheng1 = found.get("juesheng-1").unwrap();
        assert_eq!(juesheng1.project_root.as_ref(), Some(&nzg));
        assert_eq!(juesheng1.script_path.as_ref(), Some(&nzg_script));
    }

    #[test]
    fn discover_keeps_existing_valid_paths_and_fills_missing() {
        let temp = TestTempDir::create("table-transfer-resolve");
        let jswz = temp.path().join("client").join("jswz");
        write_identity(&jswz, "package.json", "jswz");
        let script_dir = temp
            .path()
            .join("client")
            .join("tool")
            .join("生成配置")
            .join("1-生成全部配置-客户端");
        std::fs::create_dir_all(&script_dir).unwrap();
        let script = script_dir.join("4区生成全部配置.bat");
        std::fs::write(&script, b"@echo off\r\n").unwrap();
        let custom_script = temp.path().join("my.bat");
        std::fs::write(&custom_script, b"@echo off\r\n").unwrap();

        let found = discover_in_roots_for_platform(&[temp.path().to_path_buf()], &[], true);
        let resolved = apply_discovered_for_platform(
            vec![
                TableTransferTemplatePaths {
                    id: "juesheng-2".into(),
                    script_path: custom_script.to_string_lossy().into_owned(),
                    project_root: "Z:\\missing-project".into(),
                },
                TableTransferTemplatePaths {
                    id: "juesheng-1".into(),
                    script_path: String::new(),
                    project_root: String::new(),
                },
            ],
            &found,
            true,
        );
        assert_eq!(resolved[0].script_path, custom_script.to_string_lossy());
        assert_eq!(resolved[0].project_root, jswz.to_string_lossy());
        assert_eq!(resolved[1].script_path, "");
        assert_eq!(resolved[1].project_root, "");
    }

    #[test]
    fn discovers_svn_relative_chengxu_and_trunk_layouts() {
        let temp = TestTempDir::create("table-transfer-svn-layout");
        let repo2 = temp.path().join("juesheng2");
        let jswz = repo2.join("chengxu").join("client").join("jswz");
        write_identity(&jswz, "package.json", "jswz");
        let jswz_script_dir = repo2
            .join("chengxu")
            .join("tool")
            .join("生成配置")
            .join("1-生成全部配置-客户端");
        std::fs::create_dir_all(&jswz_script_dir).unwrap();
        let jswz_script = jswz_script_dir.join("4区生成全部配置.bat");
        std::fs::write(&jswz_script, b"@echo off\r\n").unwrap();

        let repo1 = temp.path().join("edota");
        let nzg = repo1.join("trunk").join("client").join("nzg");
        write_identity(&nzg, "project.json", "nzg");
        let nzg_script_dir = repo1
            .join("trunk")
            .join("tools")
            .join("生成配置")
            .join("1-生成全部配置-客户端");
        std::fs::create_dir_all(&nzg_script_dir).unwrap();
        let nzg_script = nzg_script_dir.join("1.生成全部配置.bat");
        std::fs::write(&nzg_script, b"@echo off\r\n").unwrap();

        let found = discover_in_roots_for_platform(&[temp.path().to_path_buf()], &[], true);
        let juesheng2 = found.get("juesheng-2").unwrap();
        assert_eq!(juesheng2.project_root.as_ref(), Some(&jswz));
        assert_eq!(juesheng2.script_path.as_ref(), Some(&jswz_script));
        let juesheng1 = found.get("juesheng-1").unwrap();
        assert_eq!(juesheng1.project_root.as_ref(), Some(&nzg));
        assert_eq!(juesheng1.script_path.as_ref(), Some(&nzg_script));
    }

    #[test]
    fn discovers_macos_chinese_folders_and_ignores_bat_only_scripts() {
        let temp = TestTempDir::create("table-transfer-macos-layout");
        let repo2 = temp.path().join("juesheng2");
        let jswz = repo2.join("客户端").join("jswz");
        write_identity(&jswz, "package.json", "jswz");
        let jswz_script_dir = repo2
            .join("工具")
            .join("生成配置")
            .join("1-生成全部配置-客户端");
        std::fs::create_dir_all(&jswz_script_dir).unwrap();
        std::fs::write(jswz_script_dir.join("4区生成全部配置.bat"), b"@echo off\r\n").unwrap();
        let mac_script = jswz_script_dir.join("4区生成全部配置.command");
        std::fs::write(&mac_script, b"#!/bin/bash\n").unwrap();

        let repo1 = temp.path().join("juesheng1");
        let nzg = repo1.join("nzg");
        write_identity(&nzg, "project.json", "nzg");
        let nzg_script_dir = repo1
            .join("tools")
            .join("生成配置")
            .join("1-生成全部配置-客户端");
        std::fs::create_dir_all(&nzg_script_dir).unwrap();
        std::fs::write(nzg_script_dir.join("1.生成全部配置.bat"), b"@echo off\r\n").unwrap();

        let found = discover_in_roots_for_platform(&[temp.path().to_path_buf()], &[], false);
        let juesheng2 = found.get("juesheng-2").unwrap();
        assert_eq!(juesheng2.project_root.as_ref(), Some(&jswz));
        assert_eq!(juesheng2.script_path.as_ref(), Some(&mac_script));
        let juesheng1 = found.get("juesheng-1").unwrap();
        assert_eq!(juesheng1.project_root.as_ref(), Some(&nzg));
        assert_eq!(juesheng1.script_path, None);
    }

    #[test]
    fn matches_templates_by_id_name_and_juesheng_aliases() {
        let templates = sanitize_templates(vec![
            TableTransferTemplateConfig {
                id: "juesheng-2".into(),
                name: "决胜2（4区）".into(),
                built_in: true,
                script_path: "/tmp/gen.command".into(),
                project_root: "/tmp/jswz".into(),
                conflict_strategy: "mine".into(),
                retention_days: 7,
            },
            TableTransferTemplateConfig {
                id: "custom-tw".into(),
                name: "决胜2 TW".into(),
                built_in: false,
                script_path: "/tmp/tw.command".into(),
                project_root: "/tmp/tw".into(),
                conflict_strategy: "theirs".into(),
                retention_days: 7,
            },
        ]);
        assert_eq!(match_template(&templates, "juesheng-1").unwrap().id, "juesheng-1");
        assert_eq!(match_template(&templates, "决胜1").unwrap().id, "juesheng-1");
        assert_eq!(match_template(&templates, "nzg").unwrap().id, "juesheng-1");
        assert_eq!(match_template(&templates, "决胜之心").unwrap().id, "juesheng-1");
        assert_eq!(match_template(&templates, "决胜2（4区）").unwrap().id, "juesheng-2");
        assert_eq!(match_template(&templates, "决胜2").unwrap().id, "juesheng-2");
        assert_eq!(match_template(&templates, "jswz").unwrap().id, "juesheng-2");
        assert_eq!(match_template(&templates, "JUESHENG2").unwrap().id, "juesheng-2");
        assert_eq!(match_template(&templates, "决胜2 TW").unwrap().id, "custom-tw");
        assert!(match_template(&templates, "不存在的模板").is_err());
    }

    #[test]
    fn summarizes_template_readiness_and_reports_issues() {
        let temp = TestTempDir::create("table-transfer-summary");
        let project = temp.path().join("jswz");
        std::fs::create_dir_all(project.join("assets")).unwrap();
        let mac_script = temp.path().join("gen.command");
        let win_script = temp.path().join("gen.bat");
        std::fs::write(&mac_script, "#!/bin/bash\n").unwrap();
        std::fs::write(&win_script, "@echo off\r\n").unwrap();

        let mac_ok = summarize_template_for_platform(
            &TableTransferTemplateConfig {
                id: "juesheng-2".into(),
                name: "决胜2".into(),
                built_in: true,
                script_path: mac_script.to_string_lossy().into_owned(),
                project_root: project.to_string_lossy().into_owned(),
                conflict_strategy: "theirs".into(),
                retention_days: 7,
            },
            false,
        );
        assert!(mac_ok.ready);
        assert_eq!(mac_ok.issue, None);

        let mac_wrong_ext = summarize_template_for_platform(
            &TableTransferTemplateConfig {
                id: "juesheng-1".into(),
                name: "决胜1".into(),
                built_in: true,
                script_path: win_script.to_string_lossy().into_owned(),
                project_root: project.to_string_lossy().into_owned(),
                conflict_strategy: "theirs".into(),
                retention_days: 7,
            },
            false,
        );
        assert!(!mac_wrong_ext.ready);
        assert!(mac_wrong_ext.issue.unwrap().contains(".sh 或 .command"));
    }

    #[test]
    fn assets_dir_accepts_both_project_root_and_assets_layer() {
        assert_eq!(
            resolve_assets_dir(Path::new("/client/jswz")),
            PathBuf::from("/client/jswz/assets")
        );
        assert_eq!(
            resolve_assets_dir(Path::new("/client/jswz/assets")),
            PathBuf::from("/client/jswz/assets")
        );
        assert_eq!(
            resolve_assets_dir(Path::new("/client/jswz/Assets")),
            PathBuf::from("/client/jswz/Assets")
        );
        assert_eq!(
            resolve_assets_dir(Path::new("/Versions/nzg")),
            PathBuf::from("/Versions/nzg/assets")
        );
    }

    #[test]
    fn svn_update_target_is_the_selected_game_project_folder() {
        // 覆盖前要跟手动点工程目录「SVN 更新」一样，不能只更新 props 子目录。
        assert_eq!(
            resolve_svn_update_dir(Path::new(r"D:\client2\jswz")),
            Path::new(r"D:\client2\jswz")
        );
        assert_eq!(
            resolve_svn_update_dir(Path::new(r"D:\client2\jswz\assets")),
            Path::new(r"D:\client2\jswz\assets")
        );
        assert_eq!(
            resolve_svn_update_dir(Path::new(r"D:\Versions\nzg")),
            Path::new(r"D:\Versions\nzg")
        );
    }

    #[test]
    fn timestamp_dir_name_matches_generation_format() {        assert!(is_timestamp_dir_name("2026-06-30 10-58-23"));
        assert!(is_timestamp_dir_name("2026-08-17 14-53-56"));
        assert!(!is_timestamp_dir_name("2026-06-30_10-58-23"));
        assert!(!is_timestamp_dir_name("2026-06-30 10:58:23"));
        assert!(!is_timestamp_dir_name("newsg_4cfg"));
        assert!(!is_timestamp_dir_name("2026-06-30 10-58-2"));
        assert!(!is_timestamp_dir_name(""));
    }

    #[test]
    fn finds_newest_valid_output_dir_in_first_level_subdir() {
        let temp = TestTempDir::create("table-transfer-output");
        // 决胜2 形态：工作目录下先套一层库名目录。
        let container = temp.path().join("newsg_4cfg");
        std::fs::create_dir(&container).unwrap();
        let package = container.join("2026-08-17 14-53-56");
        std::fs::create_dir_all(package.join("props")).unwrap();
        std::fs::create_dir_all(package.join("src").join("props")).unwrap();
        // 缺 src/props 的不合格目录不能被选中。
        let incomplete = temp.path().join("2026-08-17 15-00-00");
        std::fs::create_dir_all(incomplete.join("props")).unwrap();

        // 用一个过去的时间作为"本次开始时间"，刚创建的目录都算新产出。
        let started_at = SystemTime::now() - Duration::from_secs(60);
        assert_eq!(find_latest_output_dir(temp.path(), started_at), Some(package));
    }

    #[test]
    fn ignores_dirs_older_than_run_start() {
        let temp = TestTempDir::create("table-transfer-stale");
        let package = temp.path().join("2026-08-17 14-53-56");
        std::fs::create_dir_all(package.join("props")).unwrap();
        std::fs::create_dir_all(package.join("src").join("props")).unwrap();

        // "开始时间"在未来 → 目录视为上一轮产出，不能被选中。
        let started_at = SystemTime::now() + Duration::from_secs(3600);
        assert_eq!(find_latest_output_dir(temp.path(), started_at), None);
    }

    #[test]
    fn conflict_strategy_maps_to_svn_accept_and_manual_stops_copy() {
        assert_eq!(parse_conflict_strategy(None), ConflictStrategy::Theirs);
        assert_eq!(parse_conflict_strategy(Some("mine")), ConflictStrategy::Mine);
        assert_eq!(parse_conflict_strategy(Some("manual")), ConflictStrategy::Manual);
        assert_eq!(parse_conflict_strategy(Some("bogus")), ConflictStrategy::Theirs);
        assert_eq!(svn_update_accept_arg(ConflictStrategy::Theirs), "theirs-full");
        assert_eq!(svn_update_accept_arg(ConflictStrategy::Mine), "mine-full");
        assert_eq!(svn_update_accept_arg(ConflictStrategy::Manual), "postpone");
        assert!(!conflict_strategy_auto_resolves(ConflictStrategy::Manual));
        assert!(conflict_strategy_auto_resolves(ConflictStrategy::Theirs));

        let message = format_manual_conflict_error(
            Path::new(r"D:\client\jswz\assets\props"),
            &[PathBuf::from(r"D:\client\jswz\assets\props\hero.json")],
        );
        assert!(message.contains("已暂停覆盖拷贝"));
        assert!(message.contains("hero.json"));
        assert!(message.contains("由我处理"));
    }

    #[test]
    fn svn_failure_message_keeps_svn_errors_and_drops_file_lists() {
        let stdout = "\
Updating 'D:\\client2\\jswz':
C    D:\\client2\\jswz\\assets\\props\\props\\skillprop.json
U    D:\\client2\\jswz\\assets\\src\\debug.js
Updated to revision 283.
";
        let stderr = "svn: E155027: Tree conflict can only be resolved to 'working' state; 'soultreebaseprop.json' not resolved\n";
        let message = format_svn_command_error("update", "exit code: 1", stdout, stderr);
        assert!(message.contains("E155027"), "{message}");
        assert!(message.contains("soultreebaseprop.json"), "{message}");
        assert!(
            !message.contains("debug.js"),
            "失败说明不应夹带整段更新清单: {message}"
        );
        assert!(
            !message.contains("skillprop.json"),
            "失败说明不应夹带整段更新清单: {message}"
        );
    }

    #[test]
    fn parses_text_and_tree_conflicts_from_svn_status() {
        let output = "\
M       D:\\client\\jswz\\assets\\props\\hero.json
C       D:\\client\\jswz\\assets\\props\\skill.json
      C D:\\client\\jswz\\assets\\props\\monster.json
A       D:\\client\\jswz\\assets\\props\\new.json
?       D:\\client\\jswz\\assets\\props\\local.json
Summary of conflicts:
  Text conflicts: 1
  Tree conflicts: 1
";
        let conflicts = parse_svn_conflicts(output);
        assert_eq!(
            conflicts,
            vec![
                PathBuf::from("D:\\client\\jswz\\assets\\props\\skill.json"),
                PathBuf::from("D:\\client\\jswz\\assets\\props\\monster.json"),
            ]
        );
        let entries = parse_svn_conflict_entries(output);
        assert_eq!(entries.len(), 2);
        assert!(!entries[0].is_tree);
        assert!(entries[1].is_tree);
        assert_eq!(
            entries[1].path,
            PathBuf::from("D:\\client\\jswz\\assets\\props\\monster.json")
        );
    }

    #[test]
    fn theirs_strategy_cleans_up_and_reverts_tree_conflicts() {
        assert_eq!(
            theirs_conflict_actions(true),
            [
                TheirsConflictAction::CleanupWorkingCopy,
                TheirsConflictAction::RevertConflictedPaths,
                TheirsConflictAction::CleanupWorkingCopy,
                TheirsConflictAction::UpdateTheirsFull,
            ]
        );
        assert_eq!(
            theirs_conflict_actions(false),
            [
                TheirsConflictAction::RevertConflictedPaths,
                TheirsConflictAction::UpdateTheirsFull,
            ]
        );
        let message = format_theirs_conflict_progress(4, 1);
        assert!(message.contains("树冲突"), "{message}");
        assert!(message.contains("清理"), "{message}");
        assert!(message.contains("还原"), "{message}");
        assert!(message.contains("云端为准"), "{message}");
    }

    #[test]
    fn merge_copy_overwrites_same_name_and_keeps_extras() {
        let temp = TestTempDir::create("table-transfer-copy");
        let source = temp.path().join("src");
        let target = temp.path().join("dst");
        std::fs::create_dir_all(source.join("nested")).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(source.join("a.json"), "new-a").unwrap();
        std::fs::write(source.join("nested").join("b.json"), "new-b").unwrap();
        std::fs::write(target.join("a.json"), "old-a").unwrap();
        std::fs::write(target.join("keep.meta"), "keep").unwrap();

        let jobs = TableTransferJobs::default();
        let guard = jobs.register("copy-test").unwrap();
        let mut count = 0u64;
        merge_copy_dir(&source, &target, &mut count, None, &guard.cancellation()).unwrap();

        assert_eq!(count, 2);
        assert_eq!(std::fs::read_to_string(target.join("a.json")).unwrap(), "new-a");
        assert_eq!(
            std::fs::read_to_string(target.join("nested").join("b.json")).unwrap(),
            "new-b"
        );
        assert_eq!(std::fs::read_to_string(target.join("keep.meta")).unwrap(), "keep");
    }

    #[test]
    fn log_tail_keeps_last_lines_and_counts_total() {
        let temp = TestTempDir::create("table-transfer-log-tail");
        let path = temp.path().join("out.log");
        let body: String = (0..120).map(|index| format!("line-{index}\n")).collect();
        std::fs::write(&path, body).unwrap();
        let (total, tail) = read_log_tail(&path, 80);
        assert_eq!(total, 120);
        assert_eq!(tail.len(), 80);
        assert_eq!(tail[0], "line-40");
        assert_eq!(tail[79], "line-119");
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn chatty_script_does_not_block_on_slow_log_sink() {
        // 回归：脚本 stdout 若走管道且日志 sink（window.emit）在读取热路径上，
        // 4KB 管道一满子进程就会停写。手动双击 bat 是控制台、不堵；软件代跑
        // 就会从十几秒变成几分钟。这个测试用慢 sink 卡住读取，断言子进程
        // 仍能在几秒内跑完（输出改走文件，不再等 UI）。
        let temp = TestTempDir::create("table-transfer-chatty");
        let bat_path = temp.path().join("chatty.bat");
        std::fs::write(
            &bat_path,
            "@echo off\r\nnode -e \"for (let i=0;i<12000;i++) console.log('line-'+i)\"\r\n",
        )
        .unwrap();
        let launch = ScriptLaunch {
            program: bat_path,
            args: Vec::new(),
            work_dir: temp.path().to_path_buf(),
            kind: ScriptKind::Batch,
        };
        let jobs = TableTransferJobs::default();
        let guard = jobs.register("chatty-script").unwrap();
        let collected = std::sync::Mutex::new(Vec::<String>::new());
        let started = std::time::Instant::now();
        let status = run_script_with_log_sink(&launch, &guard, |line| {
            std::thread::sleep(Duration::from_millis(30));
            collected.lock().unwrap().push(line);
        })
        .await
        .expect("run chatty script");
        let elapsed = started.elapsed();
        assert!(status.success(), "chatty script failed: {status}");
        assert!(
            elapsed < Duration::from_secs(4),
            "转表脚本被日志转发堵住了（子进程 {elapsed:?} 才退出）。脚本输出必须离开管道读取热路径。"
        );
        let logs = collected.lock().unwrap().join("\n");
        assert!(
            logs.contains("line-11999") || logs.contains("line-11998"),
            "结束后仍应能看到脚本日志末尾: {logs}"
        );
    }

    #[test]
    fn cancelled_copy_stops_early() {
        let temp = TestTempDir::create("table-transfer-copy-cancel");
        let source = temp.path().join("src");
        let target = temp.path().join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("a.json"), "a").unwrap();

        let jobs = TableTransferJobs::default();
        let guard = jobs.register("copy-cancel-test").unwrap();
        guard.cancellation().cancel();
        let mut count = 0u64;
        let result = merge_copy_dir(&source, &target, &mut count, None, &guard.cancellation());
        assert!(result.is_err());
        assert_eq!(count, 0);
    }
}
