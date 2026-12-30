use std::{
    collections::{HashMap, HashSet},
    env,
    sync::atomic::AtomicBool,
};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum DatabaseKind {
    #[serde(rename = "mysql")]
    MySql,
    #[serde(rename = "clickhouse")]
    ClickHouse,
    #[serde(rename = "mongodb")]
    MongoDb,
    #[serde(rename = "redis")]
    Redis,
    #[serde(rename = "ssh")]
    Ssh,
}

impl DatabaseKind {
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "clickhouse" | "click_house" | "ch" => Self::ClickHouse,
            "mongodb" | "mongo" | "mongodb+srv" => Self::MongoDb,
            "redis" | "rediss" => Self::Redis,
            "ssh" | "sftp" => Self::Ssh,
            _ => Self::MySql,
        }
    }

    pub fn infer(kind: Option<&str>, url: &str) -> Self {
        if let Some(kind) = kind.filter(|value| !value.trim().is_empty()) {
            return Self::from_wire(kind);
        }
        let lower = url.trim().to_ascii_lowercase();
        if lower.starts_with("mongodb://") || lower.starts_with("mongodb+srv://") {
            Self::MongoDb
        } else if lower.starts_with("redis://") || lower.starts_with("rediss://") {
            Self::Redis
        } else if lower.starts_with("ssh://") {
            Self::Ssh
        } else if lower.starts_with("http://") || lower.starts_with("https://") {
            Self::ClickHouse
        } else {
            Self::MySql
        }
    }

    pub fn is_read_only(self) -> bool {
        matches!(self, Self::ClickHouse)
    }

    pub fn is_workspace_kind(self) -> bool {
        matches!(self, Self::Redis | Self::Ssh)
    }

    pub fn default_port(self) -> u16 {
        match self {
            Self::MySql => 3306,
            Self::ClickHouse => 8123,
            Self::MongoDb => 27017,
            Self::Redis => 6379,
            Self::Ssh => 22,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MySql => "MySQL",
            Self::ClickHouse => "ClickHouse",
            Self::MongoDb => "MongoDB",
            Self::Redis => "Redis",
            Self::Ssh => "SSH",
        }
    }

    pub fn unsupported_feature(self, feature: &str) -> String {
        format!("{} 连接不支持{feature}", self.label())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OpsConnectionOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redis_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_auth_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_private_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_passphrase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_charset: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RuntimeConnection {
    pub id: String,
    pub kind: DatabaseKind,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub mysql_url: Option<String>,
    pub clickhouse_url: Option<String>,
    pub mongodb_url: Option<String>,
    pub redis_url: Option<String>,
    pub ssh_url: Option<String>,
    pub ops_options: Option<OpsConnectionOptions>,
    pub database: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkbenchConnection {
    pub id: String,
    pub kind: DatabaseKind,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub database: Option<String>,
    pub connected: bool,
    /// Closed by the user: registered (its id and address are kept) but not
    /// connected until it is opened again.
    pub closed: bool,
    pub read_only: bool,
    /// Served from the built-in sample data rather than a real server, so
    /// features that read the server directly (config relations) are off.
    pub sample_data: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redis_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_auth_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_charset: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PerfFixtureMetadata {
    pub profile: String,
    pub version: String,
    pub hash: String,
    pub scenario: String,
    pub debug_assertions: bool,
    pub frontend_source: String,
    pub uses_external_database: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PerfFixtureResetResult {
    pub reset: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableOption {
    pub table_name: String,
    pub table_comment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_count: Option<u64>,
    #[serde(default)]
    pub data_size_bytes: Option<u64>,
    #[serde(default)]
    pub modified_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_actor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectDatabaseResponse {
    pub table_count: u64,
    pub column_count: u64,
    pub tables: Vec<TableOption>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ColumnMeta {
    pub column_name: String,
    pub column_type: String,
    pub column_comment: String,
    pub is_primary_key: bool,
    pub is_nullable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_maximum_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numeric_precision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numeric_scale: Option<u64>,
    #[serde(default)]
    pub is_unsigned: bool,
    #[serde(default)]
    pub is_auto_increment: bool,
    #[serde(default)]
    pub enum_values: Vec<String>,
    #[serde(default)]
    pub set_values: Vec<String>,
    #[serde(default)]
    pub is_generated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_mode: Option<String>,
}

impl ColumnMeta {
    pub fn with_basic(
        column_name: impl Into<String>,
        column_type: impl Into<String>,
        column_comment: impl Into<String>,
        is_primary_key: bool,
        is_nullable: bool,
    ) -> Self {
        let column_type = column_type.into();
        let data_type = column_type
            .trim()
            .to_ascii_lowercase()
            .split(|ch: char| ch == '(' || ch.is_whitespace())
            .find(|part| !part.is_empty())
            .map(str::to_string);
        Self {
            column_name: column_name.into(),
            column_type: column_type.clone(),
            column_comment: column_comment.into(),
            is_primary_key,
            is_nullable,
            data_type,
            character_maximum_length: None,
            numeric_precision: None,
            numeric_scale: None,
            is_unsigned: column_type.to_ascii_lowercase().contains("unsigned"),
            is_auto_increment: false,
            enum_values: Vec::new(),
            set_values: Vec::new(),
            is_generated: false,
            default_value: None,
            default_mode: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TableMeta {
    /// Backend-only index order; display columns retain their ordinal order.
    #[serde(skip)]
    pub primary_key_order: Vec<String>,
    pub table_name: String,
    pub table_comment: String,
    pub columns: Vec<ColumnMeta>,
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ColumnFilter {
    pub column: String,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub include_null: bool,
    #[serde(default)]
    pub operator: String,
    #[serde(default)]
    pub value: String,
}

impl ColumnFilter {
    pub fn is_empty(&self) -> bool {
        if self.column.trim().is_empty() {
            return true;
        }
        let op = self.operator.trim();
        let has_values = !self.values.is_empty() || self.include_null;
        let has_condition = match op {
            "isEmpty" | "isNotEmpty" => true,
            "eq" | "neq" | "contains" | "notContains" | "startsWith" | "gt" | "gte" | "lt"
            | "lte" => !self.value.is_empty(),
            _ => false,
        };
        !has_values && !has_condition
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TablePageFilter {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub mode: Option<String>,
    /// Restricts rows to those linked by a config relation; combined with
    /// `query` using AND.
    #[serde(default)]
    pub relation: Option<RelationFilter>,
    /// Per-column Excel-style value / condition filters; combined using AND.
    #[serde(default)]
    pub column_filters: Vec<ColumnFilter>,
}

impl TablePageFilter {
    pub fn is_empty(&self) -> bool {
        self.query.trim().is_empty()
            && self.relation.as_ref().is_none_or(RelationFilter::is_empty)
            && self.column_filters.iter().all(ColumnFilter::is_empty)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDistinctValuesRequest {
    pub session_id: String,
    pub column_name: String,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub filter: Option<TablePageFilter>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDistinctValueItem {
    pub value: Option<String>,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDistinctValuesResult {
    pub values: Vec<ColumnDistinctValueItem>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum RelationMatchKind {
    /// The column value equals one of `values`.
    #[default]
    Equals,
    /// The column holds a JSON list of objects whose `item_key` field equals
    /// one of `values`, e.g. `[{"ID":1001,"Num":2}]`.
    ListContains,
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelationFilter {
    pub column: String,
    #[serde(default)]
    pub kind: RelationMatchKind,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub item_key: Option<String>,
    #[serde(default)]
    pub parser: Option<crate::config_relations::parser::ReferenceParser>,
    #[serde(default)]
    pub source_constraints: Vec<crate::config_relations::constraints::RowConstraint>,
}

impl RelationFilter {
    pub const DEFAULT_ITEM_KEY: &'static str = "ID";

    pub fn is_empty(&self) -> bool {
        self.column.trim().is_empty()
    }

    pub fn item_key(&self) -> &str {
        self.item_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .unwrap_or(Self::DEFAULT_ITEM_KEY)
    }

    /// Trimmed, de-duplicated values in their original order.
    pub fn normalized_values(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        self.values
            .iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty() && seen.insert(value.clone()))
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TablePageSort {
    pub column_name: String,
    #[serde(default)]
    pub descending: bool,
    /// Order equal values by primary key, so a caller walking the table page by
    /// page never meets a row twice or misses one.
    #[serde(skip)]
    pub stable: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TablePageRequest {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub offset: Option<u64>,
    #[serde(default)]
    pub include_total: Option<bool>,
    pub filter: Option<TablePageFilter>,
    pub sort: Option<TablePageSort>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableSessionPage {
    pub session_id: String,
    pub table_name: String,
    pub table_comment: String,
    pub columns: Vec<ColumnMeta>,
    pub primary_keys: Vec<String>,
    pub rows: Vec<HashMap<String, String>>,
    /// Column names whose values are SQL NULL, parallel to `rows`. Cell values
    /// stay string-shaped for compatibility while the frontend restores nulls.
    pub null_cells: Vec<Vec<String>>,
    pub total_rows: u64,
    pub total_rows_exact: bool,
    pub has_more: bool,
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableCountResult {
    pub total_rows: u64,
    pub exact: bool,
    pub estimated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CancelTableCountResult {
    pub cancelled: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableSearchBeginRequest {
    pub session_id: String,
    pub query: String,
    #[serde(default)]
    pub mode: Option<String>,
    pub sort: Option<TablePageSort>,
    pub result_page_size: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableSearchNextRequest {
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableSearchPage {
    pub job_id: String,
    pub rows: Vec<HashMap<String, String>>,
    pub row_keys: Vec<String>,
    pub matches: Vec<crate::table_search::ScannedCellMatch>,
    pub scanned_rows: u64,
    pub complete: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CancelTableSearchResult {
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseTableSessionResponse {
    pub closed: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCellRequest {
    pub session_id: String,
    pub row_identity: RowIdentity,
    pub column_name: String,
    /// Value read before editing. `None` means the cell originally contained
    /// SQL NULL; `Some("")` remains a distinct empty string.
    pub old_value: Option<String>,
    /// New cell value. `None`/null means write SQL NULL; `Some("")` means an
    /// explicit empty string. Keeping these distinct lets nullable columns
    /// store NULL while non-string columns still accept "" where allowed (#5).
    pub new_value: Option<String>,
}

pub type RowIdentity = HashMap<String, Option<String>>;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellUpdateChange {
    pub column_name: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRowPatch {
    pub row_identity: RowIdentity,
    pub changes: Vec<CellUpdateChange>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCellsRequest {
    pub session_id: String,
    pub rows: Vec<UpdateRowPatch>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCellsResult {
    pub updated: u64,
    pub conflict: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceInTableRequest {
    pub session_id: String,
    pub query: String,
    pub replacement: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub whole_cell: bool,
    #[serde(default)]
    pub column_name: Option<String>,
    /// 只统计命中数，不执行写入（全部替换前的预览确认）。
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceInTableResult {
    pub replaced_cells: u64,
    pub replaced_rows: u64,
    /// 实际执行的逐行变更（仅正式执行时返回），前端据此登记 Ctrl+Z 撤销项。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<UpdateRowPatch>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindInTableRequest {
    pub session_id: String,
    pub query: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub whole_cell: bool,
    #[serde(default)]
    pub column_name: Option<String>,
    /// 返回的命中单元格上限（默认 500）；统计数字不受影响。
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableMatchItem {
    pub row_identity: RowIdentity,
    pub column_name: String,
    pub value: String,
    pub occurrences: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindInTableResult {
    pub matches: Vec<TableMatchItem>,
    pub total_cells: u64,
    pub total_occurrences: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCellResult {
    pub updated: bool,
    pub conflict: bool,
    /// The value now stored in the cell. `None` means SQL NULL was written (or
    /// is currently present for a conflict report), serialized as JSON null so
    /// the frontend can render "NULL" (#5).
    pub value: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsertRowRequest {
    pub session_id: String,
    pub draft: HashMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportRowsRequest {
    pub session_id: String,
    pub rows: Vec<HashMap<String, String>>,
    #[serde(default)]
    pub preview_only: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceTableRowsRequest {
    pub session_id: String,
    pub rows: Vec<HashMap<String, String>>,
    #[serde(default)]
    pub mapped_columns: Vec<String>,
    #[serde(default)]
    pub require_xlsx_backup: bool,
    #[serde(default)]
    pub preview_only: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceTableRowsResult {
    pub inserted: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub deleted: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outcomes: Vec<TableReplacementRowOutcome>,
    /// One lightweight status per incoming row. Preview callers use this to
    /// build an uncapped, paged comparison without returning every cell value.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub row_statuses: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableReplacementRowOutcome {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    pub preview: BatchImportRowPreview,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportRowOutcome {
    pub index: usize,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<BatchImportRowPreview>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportRowPreview {
    pub identity: HashMap<String, String>,
    pub changes: Vec<BatchImportCellChange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<HashMap<String, Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<HashMap<String, Option<String>>>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportCellChange {
    pub column_name: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub old_value_truncated: bool,
    pub new_value_truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportRowError {
    pub index: usize,
    pub column_name: Option<String>,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportRowsResult {
    pub inserted: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub errors: Vec<BatchImportRowError>,
    pub outcomes: Vec<BatchImportRowOutcome>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteRowsRequest {
    pub session_id: String,
    pub row_identities: Vec<RowIdentity>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RowMutationResult {
    pub affected: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InsertRowResult {
    pub affected: u64,
    pub row: Option<HashMap<String, String>>,
    pub row_identity: HashMap<String, String>,
    pub null_columns: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSearchRequest {
    pub query: String,
    pub scope: Option<String>,
    pub table_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSearchItem {
    pub kind: String,
    pub table_name: String,
    pub column_name: Option<String>,
    pub label: String,
    pub preview: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchValuesRequest {
    pub connection_id: Option<String>,
    pub database: Option<String>,
    pub query: String,
    pub limit: Option<usize>,
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub priority_tables: Vec<String>,
    #[serde(default)]
    pub included_tables: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchValuesProgress {
    pub job_id: String,
    pub query: String,
    pub database: String,
    pub done: u64,
    pub total: u64,
    pub matches: u64,
    pub current_table: Option<String>,
    pub message: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchValueItem {
    pub table_name: String,
    pub table_comment: String,
    pub column_name: String,
    pub preview_value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_identity: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableDesignSource {
    pub connection_id: String,
    pub database: String,
    pub table_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDesignMeta {
    pub ordinal: u32,
    pub column_name: String,
    pub column_type: String,
    pub data_type: String,
    pub length: Option<u64>,
    pub scale: Option<u64>,
    pub is_nullable: bool,
    pub is_primary_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_key_ordinal: Option<u32>,
    pub default_mode: String,
    pub default_value: Option<String>,
    pub column_comment: String,
    pub extra: String,
    pub generation_expression: Option<String>,
    /// A definition read from SHOW CREATE TABLE for this preview/apply only.
    #[serde(skip)]
    pub(crate) live_definition: Option<String>,
    pub is_generated: bool,
    pub is_supported: bool,
    pub unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableIndexMeta {
    pub name: String,
    pub index_type: String,
    pub columns: Vec<String>,
    #[serde(default)]
    pub comment: String,
}

fn default_index_type() -> String {
    "INDEX".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableIndexDraft {
    #[serde(default)]
    pub original_name: String,
    pub name: String,
    #[serde(default = "default_index_type")]
    pub index_type: String,
    pub columns: Vec<String>,
    #[serde(default)]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableDesignMeta {
    pub source: TableDesignSource,
    pub table_name: String,
    pub table_comment: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub charset: String,
    #[serde(default)]
    pub collation: String,
    pub schema_signature: Option<String>,
    pub columns: Vec<ColumnDesignMeta>,
    #[serde(default)]
    pub indexes: Vec<TableIndexMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDesignDraft {
    pub original_name: String,
    pub name: String,
    #[serde(rename = "type", alias = "dataType", alias = "data_type")]
    pub data_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsigned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_increment: Option<bool>,
    pub length: Option<u64>,
    pub scale: Option<u64>,
    pub nullable: bool,
    pub primary_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_key_ordinal: Option<u32>,
    pub default_mode: String,
    pub default_value: Option<String>,
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableDesignDraft {
    pub table_comment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collation: Option<String>,
    pub columns: Vec<ColumnDesignDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexes: Option<Vec<TableIndexDraft>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaCommentEdit {
    /// None selects the table itself.
    pub column_name: Option<String>,
    pub expected_comment: String,
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum TableDesignEdit {
    Comment(SchemaCommentEdit),
    Design(TableDesignDraft),
}

impl From<TableDesignDraft> for TableDesignEdit {
    fn from(draft: TableDesignDraft) -> Self {
        Self::Design(draft)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableDesignPreviewRequest {
    pub connection_id: String,
    pub database: String,
    pub table_name: String,
    pub draft: TableDesignEdit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableDesignPreview {
    pub signature: String,
    pub preview_signature: String,
    pub source_signature: String,
    pub schema_signature: String,
    pub statements: Vec<String>,
    pub warnings: Vec<String>,
    pub has_changes: bool,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub human_descriptions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApplyTableDesignRequest {
    pub connection_id: String,
    pub database: String,
    pub table_name: String,
    pub draft: TableDesignEdit,
    #[serde(default)]
    pub schema_signature: Option<String>,
    #[serde(default)]
    pub source_signature: Option<String>,
    #[serde(default)]
    pub preview_signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApplyTableDesignResult {
    pub applied: bool,
    pub schema: TableDesignMeta,
    pub statements: Vec<String>,
    pub warnings: Vec<String>,
    pub preview_signature: String,
    pub schema_signature: String,
}

impl ApplyTableDesignResult {
    pub(crate) fn from_preview(schema: TableDesignMeta, preview: TableDesignPreview) -> Self {
        Self {
            applied: preview.has_changes,
            schema,
            statements: preview.statements,
            warnings: preview.warnings,
            preview_signature: preview.preview_signature,
            schema_signature: preview.schema_signature,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewDatabaseSyncRequest {
    pub connection_id: String,
    pub source_database: String,
    pub target_database: String,
    #[serde(default)]
    pub excluded_tables: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseSyncTablePlan {
    pub name: String,
    pub action: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreviewDatabaseSyncResponse {
    pub source_tables: Vec<String>,
    pub target_tables: Vec<String>,
    pub included_tables: Vec<String>,
    pub excluded_tables: Vec<String>,
    pub target_only_tables_to_drop: Vec<String>,
    pub preserved_target_tables: Vec<String>,
    pub estimated_rows: u64,
    pub warnings: Vec<String>,
    pub tables: Vec<DatabaseSyncTablePlan>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDatabaseOverwriteRequest {
    pub job_id: String,
    pub connection_id: String,
    pub source_database: String,
    pub target_database: String,
    #[serde(default)]
    pub excluded_tables: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncDatabaseOverwriteResponse {
    pub job_id: String,
    pub status: String,
    pub copied_tables: Vec<String>,
    pub copied_rows: u64,
    pub dropped_tables: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_snapshot_path: Option<String>,
    pub message: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CancelDatabaseSyncResponse {
    pub cancelled: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyTablesRequest {
    #[serde(alias = "connectionId")]
    pub source_connection_id: String,
    pub source_database: String,
    pub table_names: Vec<String>,
    pub target_connection_id: String,
    pub target_database: String,
    /// "copy"（默认）：重名自动添加 _copy 后缀创建副本；
    /// "overwrite"：覆盖目标库同名表，使其与源表完全一致。
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub structure_only: bool,
    #[serde(default)]
    pub operation_id: Option<String>,
}

/// 判断 copy_tables 请求是否为覆盖模式。
pub fn is_overwrite_copy_mode(mode: &str) -> bool {
    mode.trim().eq_ignore_ascii_case("overwrite")
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CopyTablesProgressEvent {
    pub operation_id: String,
    pub done: usize,
    pub total: usize,
    pub copied: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_table: Option<String>,
    pub stage: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CopyTablesResult {
    pub original_name: String,
    pub target_name: String,
    pub row_count: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CopyTablesResponse {
    pub status: String,
    pub copied: Vec<CopyTablesResult>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropTablesRequest {
    pub connection_id: String,
    pub database: String,
    #[serde(default, alias = "tableNames")]
    pub tables: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DropTablesResult {
    pub table_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DropTablesResponse {
    pub dropped: Vec<DropTablesResult>,
    pub failed: Vec<DropTablesResult>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RenameTableResponse {
    pub renamed: bool,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseSyncProgress {
    pub stage: String,
    pub job_id: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_table: Option<String>,
    pub completed_tables: u64,
    pub total_tables: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_rows: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_rows: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_snapshot_path: Option<String>,
    pub status: String,
    pub done: u64,
    pub total: u64,
}

#[derive(Debug, Clone)]
pub struct TableSession {
    pub connection_id: String,
    pub kind: DatabaseKind,
    pub database: String,
    pub table_name: String,
    pub clickhouse_url: Option<String>,
    pub mongodb_url: Option<String>,
    pub pool_key: Option<crate::runtime_resources::PoolKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoProfile {
    Stress,
    Performance(crate::perf_fixture::PerfFixtureScenario),
}

impl DemoProfile {
    pub(crate) fn performance_selection(self) -> Option<crate::perf_fixture::PerfFixtureSelection> {
        match self {
            Self::Performance(scenario) => Some(
                crate::perf_fixture::PerfFixtureSelection::for_scenario(scenario),
            ),
            Self::Stress => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RuntimeOptions {
    pub demo_profile: Option<DemoProfile>,
}

impl RuntimeOptions {
    pub fn for_current_build() -> Self {
        let performance_profile = env::var("DBSCOUT_PERF_PROFILE").ok();
        Self::for_environment(cfg!(debug_assertions), performance_profile.as_deref())
    }

    pub fn for_environment(debug_assertions: bool, performance_profile: Option<&str>) -> Self {
        if let Some(selection) = crate::perf_fixture::parse_fixture_selection(performance_profile) {
            return Self {
                demo_profile: Some(DemoProfile::Performance(selection.scenario)),
            };
        }
        Self {
            demo_profile: if debug_assertions {
                Some(DemoProfile::Stress)
            } else {
                None
            },
        }
    }
}

pub struct RuntimeState {
    pub connections: HashMap<String, RuntimeConnection>,
    /// Connections the user closed. They keep their id so that aliases and
    /// other per-connection settings still match when they are opened again,
    /// but every lookup through `connections` treats them as absent.
    pub closed_connections: HashMap<String, RuntimeConnection>,
    /// Open saved connections whose ids were pre-reserved at startup but whose
    /// first live connect has not completed yet.
    pub pending_connections: HashSet<String>,
    pub selected_connection_id: String,
    pub selected_database: String,
    pub schema: Vec<TableMeta>,
    pub sessions: crate::table_sessions::TableSessionStore,
    pub demo_profile: Option<DemoProfile>,
    pub demo_schema_overrides: HashMap<String, Vec<TableMeta>>,
    pub demo_removed_databases: HashSet<String>,
    pub demo_rows: HashMap<String, Vec<HashMap<String, String>>>,
}

fn performance_fixture_connection(connection_id: &str, database: &str) -> RuntimeConnection {
    RuntimeConnection {
        id: connection_id.into(),
        kind: DatabaseKind::MySql,
        label: "Deterministic Performance Fixture".into(),
        host: "fixture".into(),
        port: 3306,
        username: "fixture".into(),
        mysql_url: None,
        clickhouse_url: None,
        mongodb_url: None,
        redis_url: None,
        ssh_url: None,
        ops_options: None,
        database: Some(database.into()),
    }
}

pub struct AppState {
    pub runtime: Mutex<RuntimeState>,
    pub resources: crate::runtime_resources::RuntimeResources,
    pub work_scheduler: crate::work_scheduler::WorkScheduler,
    pub schema_cache: crate::schema_cache::SchemaCache,
    pub table_counts: crate::table_count::TableCountManager,
    pub table_search: crate::table_search::TableSearchManager,
    pub database_sync_jobs: crate::database_sync_jobs::DatabaseSyncJobs,
    pub sql_console: crate::sql_console::SqlConsoleState,
    pub sql_history: crate::sql_history::SqlHistoryState,
    pub agent_sidecar: Mutex<Option<crate::agent::AgentSidecar>>,
    pub backup: BackupState,
    pub audit_sync: AuditSyncState,
    pub account: AccountState,
    pub perf: crate::perf::PerformanceRecorder,
    pub table_transfer: crate::table_transfer::TableTransferJobs,
    pub cocos_build: crate::cocos_build::CocosBuildJobs,
    pub release_client_sync: crate::release_flow::ReleaseClientSyncJobs,
    pub config_relations: crate::config_relations::engine::ConfigRelationsState,
    pub table_modified: crate::table_modified::TableModifiedState,
    pub redis: crate::redis_ops::RedisManager,
    pub ssh: crate::ssh_ops::SshManager,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeUpdateInfo {
    pub available: bool,
    pub version: u64,
    pub size: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeStatusResponse {
    pub state: String,
    pub ready: bool,
    pub installed_version: Option<u64>,
    pub available_version: Option<u64>,
    pub size: Option<u64>,
    pub update_available: bool,
    pub needs_directory: bool,
    pub min_app_version: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeProgressPayload {
    pub stage: String,
    pub percent: u8,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub message: String,
}

pub struct AuditSyncState {
    pub signal_tx: tokio::sync::mpsc::Sender<AuditSyncSignal>,
    pub signal_rx: std::sync::Mutex<Option<tokio::sync::mpsc::Receiver<AuditSyncSignal>>>,
    pub push_lock: tokio::sync::Mutex<()>,
    pub worker_started: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditSyncSignal {
    Push,
    Shutdown,
}

impl Default for AuditSyncState {
    fn default() -> Self {
        let (signal_tx, signal_rx) = tokio::sync::mpsc::channel(1);
        Self {
            signal_tx,
            signal_rx: std::sync::Mutex::new(Some(signal_rx)),
            push_lock: tokio::sync::Mutex::new(()),
            worker_started: AtomicBool::new(false),
        }
    }
}

/// Backup/audit runtime state. The SQLite audit pool is lazily initialized
/// (AppState::new is sync and cannot await) on first use via audit::ensure_audit_pool,
/// and held in a Mutex<Option<Pool>> so it can be reset when storage_dir changes.
/// BackupConfig is file-backed (backup/config.json) rather than held in memory.
pub struct BackupState {
    pub audit_pool: tokio::sync::Mutex<Option<sqlx::SqlitePool>>,
    pub snapshot_jobs: tokio::sync::Mutex<HashMap<String, ()>>,
}

impl Default for BackupState {
    fn default() -> Self {
        Self {
            audit_pool: tokio::sync::Mutex::new(None),
            snapshot_jobs: tokio::sync::Mutex::new(HashMap::new()),
        }
    }
}

/// A logged-in user session. Persisted (token + identity) so the app can
/// restore the session across restarts. Token-based (no password): the central
/// server issues an opaque token on register/login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSession {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub token: String,
}

/// Persisted account config stored at `<app_data_dir>/account/session.json`.
/// `server_url` is the central service base URL (e.g. http://192.168.1.243:8766);
/// `session` is `None` when logged out. `server_url_migration_version` tracks
/// one-time default-server migrations so manual overrides are never reverted.
/// `loaded` is an in-memory-only flag (never serialized) tracking whether the
/// on-disk config has been read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountConfig {
    #[serde(default)]
    pub server_url: Option<String>,
    #[serde(default)]
    pub session: Option<UserSession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_url_migration_version: Option<u32>,
    #[serde(default, skip)]
    pub loaded: bool,
}

/// Runtime account state held in `AppState`. `config` is the persisted
/// server-url + session (mutable, locked); `http` is a shared reqwest client;
/// `recovery_lock` serializes concurrent 401 re-login / invalidation attempts.
pub struct AccountState {
    pub config: tokio::sync::Mutex<AccountConfig>,
    pub http: reqwest::Client,
    pub recovery_lock: tokio::sync::Mutex<()>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_interval_minutes")]
    pub interval_minutes: u64,
    #[serde(default = "default_large_table_threshold")]
    pub large_table_threshold: u64,
    #[serde(default = "default_max_per_db")]
    pub max_per_db: u32,
    #[serde(default = "default_databases_scope")]
    pub databases_scope: String,
    #[serde(default = "default_snapshot_enabled_databases")]
    pub snapshot_enabled_databases: Vec<SnapshotDatabaseKey>,
    #[serde(default = "default_audit_retention_days")]
    pub audit_retention_days: u32,
    #[serde(default = "default_storage_dir")]
    pub storage_dir: Option<String>,
}

/// One entry in the per-database snapshot opt-in whitelist. A database is
/// snapshotted by the scheduler only when `databases_scope == "selected"` and
/// a matching (connection_id, database) key is present here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDatabaseKey {
    pub connection_id: String,
    pub database: String,
}

fn default_enabled() -> bool {
    true
}
fn default_interval_minutes() -> u64 {
    30
}
fn default_large_table_threshold() -> u64 {
    50_000
}
fn default_max_per_db() -> u32 {
    50
}
fn default_databases_scope() -> String {
    // "selected" = only databases in `snapshot_enabled_databases` are snapshotted.
    // "all" (legacy value) = every database of every snapshotable connection.
    // New installs default to "selected" with an empty whitelist, so snapshots
    // are opt-in per database. Existing config files that stored "all" keep it.
    "selected".into()
}
fn default_snapshot_enabled_databases() -> Vec<SnapshotDatabaseKey> {
    Vec::new()
}
fn default_audit_retention_days() -> u32 {
    90
}
fn default_storage_dir() -> Option<String> {
    None
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            interval_minutes: default_interval_minutes(),
            large_table_threshold: default_large_table_threshold(),
            max_per_db: default_max_per_db(),
            databases_scope: default_databases_scope(),
            snapshot_enabled_databases: default_snapshot_enabled_databases(),
            audit_retention_days: default_audit_retention_days(),
            storage_dir: default_storage_dir(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupConfigResponse {
    pub enabled: bool,
    pub interval_minutes: u64,
    pub large_table_threshold: u64,
    pub max_per_db: u32,
    pub databases_scope: String,
    pub snapshot_enabled_databases: Vec<SnapshotDatabaseKey>,
    pub audit_retention_days: u32,
    pub storage_dir: Option<String>,
    pub resolved_storage_dir: String,
}

impl BackupConfigResponse {
    pub fn from_config(config: BackupConfig, resolved_storage_dir: String) -> Self {
        Self {
            enabled: config.enabled,
            interval_minutes: config.interval_minutes,
            large_table_threshold: config.large_table_threshold,
            max_per_db: config.max_per_db,
            databases_scope: config.databases_scope,
            snapshot_enabled_databases: config.snapshot_enabled_databases,
            audit_retention_days: config.audit_retention_days,
            storage_dir: config.storage_dir,
            resolved_storage_dir,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListAuditLogsRequest {
    pub connection_id: Option<String>,
    #[serde(default)]
    pub server_scope_connection_id: Option<String>,
    pub database: Option<String>,
    pub table_name: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
    pub from_ts: Option<String>,
    pub to_ts: Option<String>,
    #[serde(default)]
    pub committed_only: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditLogEntry {
    pub id: i64,
    pub ts: String,
    pub connection_id: String,
    pub database: String,
    pub table_name: String,
    pub operation: String,
    pub row_identity: Option<serde_json::Value>,
    pub column_name: Option<String>,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub forward_sql: Option<String>,
    pub inverse_sql: Option<String>,
    pub rollback_strategy: String,
    pub source: String,
    pub status: String,
    pub is_rollback: bool,
    pub rollback_of: Option<i64>,
    pub notes: Option<String>,
    /// Display name of the user who made the change (None when logged out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// Client-generated UUID; the idempotency key for syncing to the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Atomic batch identifier shared by all rows of a single user operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    /// Committed entry count belonging to `operation_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_size: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuditSummaryActor {
    #[serde(default)]
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub operation_count: u64,
    pub entry_count: u64,
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuditSummaryMeta {
    #[serde(default)]
    pub actors: Vec<AuditSummaryActor>,
    pub operation_count: u64,
    pub entry_count: u64,
    #[serde(default)]
    pub no_net_change: bool,
}

/// A shared change-log entry fetched from the central server. Mirrors the
/// server's `SharedAuditLogEntry` and includes the actor's display name so the
/// UI can show "who changed what" across all users.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedAuditLogEntry {
    pub client_id: String,
    pub ts: String,
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub connection_id: String,
    pub database: String,
    pub table_name: String,
    pub operation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_identity: Option<serde_json::Value>,
    pub column_name: Option<String>,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub source: String,
    pub status: String,
    pub is_rollback: bool,
    pub rollback_of_client_id: Option<String>,
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_meta: Option<AuditSummaryMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedAuditTableEntry {
    pub database: String,
    pub table_name: String,
    pub latest_ts: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListTableExternalChangesRequest {
    pub connection_id: Option<String>,
    pub database: String,
    pub table_name: String,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableExternalChangeEntry {
    pub event_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_key: Option<String>,
    pub database: String,
    pub table_name: String,
    pub ts: String,
    pub ts_ms: i64,
    pub time_kind: String,
    pub signal: String,
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence_count: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObserveTableExternalChangeRequest {
    pub connection_id: String,
    pub database: String,
    pub table_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObserveTableExternalChangeResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_meta: Option<TableOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_event: Option<TableExternalChangeEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAccountServerRequest {
    pub server_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterAccountRequest {
    pub username: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginAccountRequest {
    pub username: String,
}

/// Account info returned to the frontend (mirrors the server's `AccountInfo`).
/// The token is included so the frontend can echo it; persistence lives in Rust.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub token: String,
}

/// The account config surfaced to the frontend via `get_account`. The token is
/// omitted (the frontend doesn't need it), so this is safe to log.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub server_url: Option<String>,
    pub session: Option<UserSession>,
}

/// Startup reachability check result for the central account server.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountStartupProbeView {
    pub server_url: Option<String>,
    pub session: Option<UserSession>,
    pub reachable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditSyncResult {
    pub accepted: u64,
    pub skipped: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackRequest {
    pub audit_id: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackResult {
    pub rolled_back: bool,
    pub new_audit_id: Option<i64>,
    pub conflict: bool,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSnapshotRequest {
    pub connection_id: Option<String>,
    pub database: Option<String>,
}

/// Toggle the per-database snapshot opt-in for a single (connection, database).
/// When switching scope from `"all"` to `"selected"`, the backend first seeds
/// the whitelist with every snapshotable database before applying this toggle.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetSnapshotEnabledRequest {
    pub connection_id: String,
    pub database: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotInfo {
    pub path: String,
    pub connection_id: String,
    pub database: String,
    pub ts: String,
    pub size_bytes: u64,
    pub table_count: u32,
    pub manifest: Option<serde_json::Value>,
    pub location: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSnapshotRequest {
    pub snapshot_path: String,
    pub connection_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectSnapshotFileRequest {
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFileInspection {
    pub source_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub origin_connection_id: Option<String>,
    pub origin_database: Option<String>,
    pub origin_ts: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSnapshotRequest {
    pub source_path: String,
    pub connection_id: String,
    pub database: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSnapshotsRequest {
    pub connection_id: Option<String>,
    pub database: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneSnapshotsRequest {
    pub connection_id: Option<String>,
    pub database: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GmBackupListRequest {
    pub database: Option<String>,
    pub date: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmBackupItem {
    pub date: String,
    pub hour: String,
    pub file_name: String,
    pub host: String,
    pub database: String,
    pub ts: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GmBackupListResponse {
    pub status: String,
    pub enabled: bool,
    pub backup_dir_configured: bool,
    pub databases: Vec<String>,
    pub dates: Vec<String>,
    pub items: Vec<GmBackupItem>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmBackupTablesRequest {
    pub date: String,
    pub hour: String,
    pub file_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmBackupTableInfo {
    pub name: String,
    pub has_data: bool,
    pub insert_batches: u32,
    pub approx_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GmBackupTablesResponse {
    pub database: String,
    pub ts: String,
    pub tables: Vec<GmBackupTableInfo>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreGmBackupRequest {
    pub connection_id: String,
    pub database: String,
    pub date: String,
    pub hour: String,
    pub file_name: String,
    #[serde(default)]
    pub tables: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreGmBackupResponse {
    pub database: String,
    pub source_database: String,
    pub ts: String,
    pub restored_tables: Vec<String>,
    pub statement_count: usize,
    pub pre_restore_snapshot_path: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GmTableBackupListRequest {
    pub database: Option<String>,
    pub search: Option<String>,
    #[serde(default)]
    pub include_deleted: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmTableBackupSummary {
    pub database: String,
    pub table_name: String,
    pub version_count: u32,
    pub latest_version_id: String,
    pub latest_version_ts: String,
    pub latest_size_bytes: u64,
    pub latest_schema_changed: bool,
    pub present_in_latest: bool,
    pub last_seen_ts: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GmTableBackupListResponse {
    pub status: String,
    pub enabled: bool,
    pub max_versions: usize,
    pub last_run_ts: Option<String>,
    pub databases: Vec<String>,
    pub items: Vec<GmTableBackupSummary>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmTableBackupVersionsRequest {
    pub database: String,
    pub table_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmTableBackupVersion {
    pub version_id: String,
    pub backup_ts: String,
    pub backup_date: String,
    pub source_file_name: String,
    pub content_hash: String,
    pub schema_changed: bool,
    pub has_data: bool,
    pub compressed_bytes: u64,
    pub raw_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GmTableBackupVersionsResponse {
    pub database: String,
    pub table_name: String,
    pub present_in_latest: bool,
    pub last_seen_ts: String,
    pub max_versions: usize,
    pub versions: Vec<GmTableBackupVersion>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreGmTableBackupRequest {
    pub connection_id: String,
    pub database: String,
    pub source_database: String,
    pub table_name: String,
    pub version_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmTableBackupRunResponse {
    pub databases_scanned: usize,
    pub tables_scanned: usize,
    pub tables_changed: usize,
    pub tables_missing: usize,
    pub skipped_archives: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemFontFamilyInfo {
    pub family: String,
    pub weights: Vec<u16>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemFontListResponse {
    pub fonts: Vec<SystemFontFamilyInfo>,
}

impl RuntimeState {
    pub fn new(mysql_url: Option<String>, options: RuntimeOptions) -> Self {
        let mut connections = HashMap::new();
        let mut selected_connection_id = String::new();
        let mut selected_database = String::new();
        let mut schema = Vec::new();
        let performance_profile = matches!(options.demo_profile, Some(DemoProfile::Performance(_)));
        let mysql_url = if performance_profile { None } else { mysql_url };
        let demo_profile = if mysql_url.is_some() {
            None
        } else {
            options.demo_profile
        };

        if let Some(selection) = demo_profile.and_then(DemoProfile::performance_selection) {
            selected_connection_id = crate::perf_fixture::fixture_connection_id().into();
            selected_database = crate::perf_fixture::fixture_database().into();
            connections.insert(
                selected_connection_id.clone(),
                performance_fixture_connection(&selected_connection_id, &selected_database),
            );
            schema = crate::perf_fixture::fixture_schema(&selection);
        } else if let Some(url) = &mysql_url {
            selected_connection_id = "mysql-env".into();
            selected_database = "game_db".into();
            connections.insert(
                "mysql-env".into(),
                RuntimeConnection {
                    id: "mysql-env".into(),
                    kind: DatabaseKind::MySql,
                    label: "MySQL".into(),
                    host: "configured".into(),
                    port: 3306,
                    username: "env".into(),
                    mysql_url: Some(url.clone()),
                    clickhouse_url: None,
                    mongodb_url: None,
                    redis_url: None,
                    ssh_url: None,
                    ops_options: None,
                    database: Some(selected_database.clone()),
                },
            );
            schema = crate::demo::demo_schema();
        } else if matches!(demo_profile, Some(DemoProfile::Stress)) {
            selected_connection_id = crate::demo::stress_connection_id().into();
            selected_database = crate::demo::stress_default_database().into();
            connections.insert(
                selected_connection_id.clone(),
                RuntimeConnection {
                    id: selected_connection_id.clone(),
                    kind: DatabaseKind::MySql,
                    label: "Stress Demo".into(),
                    host: "demo".into(),
                    port: 3306,
                    username: "root".into(),
                    mysql_url: None,
                    clickhouse_url: None,
                    mongodb_url: None,
                    redis_url: None,
                    ssh_url: None,
                    ops_options: None,
                    database: Some(selected_database.clone()),
                },
            );
            schema = crate::demo::stress_schema_for(&selected_database);
        }

        Self {
            connections,
            closed_connections: HashMap::new(),
            pending_connections: HashSet::new(),
            selected_connection_id,
            selected_database,
            schema,
            sessions: crate::table_sessions::TableSessionStore::default(),
            demo_profile,
            demo_schema_overrides: HashMap::new(),
            demo_removed_databases: HashSet::new(),
            demo_rows: HashMap::new(),
        }
    }

    pub fn reset_performance_fixture(&mut self) -> Result<(), String> {
        let selection = self
            .demo_profile
            .and_then(DemoProfile::performance_selection)
            .ok_or_else(|| "确定性性能数据集未启用".to_string())?;
        let connection_id = crate::perf_fixture::fixture_connection_id().to_string();
        let database = crate::perf_fixture::fixture_database().to_string();

        self.selected_connection_id = connection_id.clone();
        self.selected_database = database.clone();
        self.schema = crate::perf_fixture::fixture_schema(&selection);
        self.sessions.clear();
        self.demo_schema_overrides.clear();
        self.demo_removed_databases.clear();
        self.demo_rows.clear();
        self.connections.clear();
        self.closed_connections.clear();
        self.pending_connections.clear();
        self.connections.insert(
            connection_id.clone(),
            performance_fixture_connection(&connection_id, &database),
        );
        Ok(())
    }
}

impl AppState {
    pub fn new() -> Self {
        let mysql_url = env::var("DBSCOUT_MYSQL_URL")
            .ok()
            .filter(|value| !value.trim().is_empty());
        Self::with_runtime_options(mysql_url, RuntimeOptions::for_current_build())
    }

    pub fn with_runtime_options(mysql_url: Option<String>, options: RuntimeOptions) -> Self {
        Self {
            runtime: Mutex::new(RuntimeState::new(mysql_url, options)),
            resources: crate::runtime_resources::RuntimeResources::default(),
            work_scheduler: crate::work_scheduler::WorkScheduler::default(),
            schema_cache: crate::schema_cache::SchemaCache::default(),
            table_counts: crate::table_count::TableCountManager::default(),
            table_search: crate::table_search::TableSearchManager::default(),
            database_sync_jobs: crate::database_sync_jobs::DatabaseSyncJobs::default(),
            sql_console: crate::sql_console::SqlConsoleState::default(),
            sql_history: crate::sql_history::SqlHistoryState::default(),
            agent_sidecar: Mutex::new(None),
            backup: BackupState::default(),
            audit_sync: AuditSyncState::default(),
            account: AccountState {
                // The persisted session.json lives under app_data_dir, which is
                // not available until the Tauri app is built. Load it lazily on
                // first use via account::ensure_loaded (mirrors ensure_audit_pool).
                config: tokio::sync::Mutex::new(AccountConfig::default()),
                http: build_account_http_client(),
                recovery_lock: tokio::sync::Mutex::new(()),
            },
            perf: crate::perf::PerformanceRecorder::default(),
            table_transfer: crate::table_transfer::TableTransferJobs::default(),
            cocos_build: crate::cocos_build::CocosBuildJobs::default(),
            release_client_sync: crate::release_flow::ReleaseClientSyncJobs::default(),
            config_relations: crate::config_relations::engine::ConfigRelationsState::default(),
            table_modified: crate::table_modified::TableModifiedState::default(),
            redis: crate::redis_ops::RedisManager::default(),
            ssh: crate::ssh_ops::SshManager::default(),
        }
    }
}

fn build_account_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .no_proxy()
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// 一键转表运行参数。`conflict_strategy` 为 "theirs"（云端为准，默认）、
/// "mine"（本地为准）或 "manual"（遇到冲突由我处理，暂停覆盖拷贝）。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableTransferRunRequest {
    pub job_id: String,
    pub script_path: String,
    pub project_root: String,
    pub conflict_strategy: Option<String>,
    #[serde(default)]
    pub skip_svn_update: bool,
}

/// 一键转表进度事件（table-transfer-progress）。`stage` 取值：
/// script / locate / svn / copy / done；`status` 取值：
/// running / succeeded / failed / cancelled。脚本与 svn 的逐行输出通过
/// `line` 携带，`message` 携带阶段说明。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableTransferProgress {
    pub job_id: String,
    pub stage: String,
    pub status: String,
    pub message: String,
    pub line: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableTransferRunResult {
    pub output_dir: String,
    pub updated_dirs: Vec<String>,
    pub copied_files: u64,
}

/// 一键转表路径自动探测：传入当前模板路径，缺的或不存在的用本机搜到的补上。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableTransferTemplatePaths {
    pub id: String,
    pub script_path: String,
    pub project_root: String,
}

/// 一键转表完整模板配置：由前端同步到应用数据目录，供外部 MCP 查询和执行。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableTransferTemplateConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub built_in: bool,
    #[serde(default)]
    pub script_path: String,
    #[serde(default)]
    pub project_root: String,
    #[serde(default = "default_table_transfer_conflict_strategy")]
    pub conflict_strategy: String,
    #[serde(default = "default_table_transfer_retention_days")]
    pub retention_days: u32,
}

fn default_table_transfer_conflict_strategy() -> String {
    "theirs".to_string()
}

fn default_table_transfer_retention_days() -> u32 {
    7
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableTransferTemplateSummary {
    pub id: String,
    pub name: String,
    pub built_in: bool,
    pub script_path: String,
    pub project_root: String,
    pub conflict_strategy: String,
    pub ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_session_retains_connection_and_database_source() {
        let session = TableSession {
            connection_id: "mysql-stage".into(),
            kind: DatabaseKind::MySql,
            database: "stage_game".into(),
            table_name: "hero".into(),
            clickhouse_url: None,
            mongodb_url: None,
            pool_key: Some(crate::runtime_resources::PoolKey::new(
                "mysql-stage",
                "stage_game",
            )),
        };

        assert_eq!(session.connection_id, "mysql-stage");
        assert_eq!(session.database, "stage_game");
        assert_eq!(session.table_name, "hero");
        assert_eq!(session.kind, DatabaseKind::MySql);
    }

    #[test]
    fn app_state_owns_the_shared_default_work_scheduler() {
        let state =
            AppState::with_runtime_options(None, RuntimeOptions::for_environment(true, None));
        let config = state.work_scheduler.config();

        assert_eq!(config.pool_capacity(), 5);
        assert!(config.foreground_reserved() >= 2);
        assert_eq!(config.max_background(), 2);
        assert_eq!(state.schema_cache.entry_count(), 0);
    }

    #[test]
    fn table_search_begin_request_uses_the_frontend_camel_case_contract() {
        let request: TableSearchBeginRequest = serde_json::from_value(serde_json::json!({
            "sessionId": "session-1",
            "query": "needle",
            "mode": "fuzzy",
            "sort": { "columnName": "id", "descending": true },
            "resultPageSize": 75
        }))
        .expect("table search request should deserialize");

        assert_eq!(request.session_id, "session-1");
        assert_eq!(request.query, "needle");
        assert_eq!(request.mode.as_deref(), Some("fuzzy"));
        assert_eq!(
            request.sort.as_ref().map(|sort| sort.column_name.as_str()),
            Some("id")
        );
        assert_eq!(request.result_page_size, Some(75));
    }

    #[test]
    fn table_search_page_serializes_bounded_result_metadata() {
        let page = TableSearchPage {
            job_id: "job-1".into(),
            rows: vec![HashMap::from([("id".into(), "7".into())])],
            row_keys: vec!["id=7".into()],
            matches: vec![crate::table_search::ScannedCellMatch {
                row_index: 0,
                source_row_index: 6,
                column_index: 1,
                column_name: "name".into(),
                kind: "contains".into(),
                rank: 2,
                score: 0,
                ranges: vec![crate::table_search::SearchMatchRange { start: 1, end: 4 }],
            }],
            scanned_rows: 128,
            complete: false,
        };

        let value = serde_json::to_value(page).expect("table search page should serialize");

        assert_eq!(value["jobId"], "job-1");
        assert_eq!(value["rowKeys"][0], "id=7");
        assert_eq!(value["matches"][0]["sourceRowIndex"], 6);
        assert_eq!(value["scannedRows"], 128);
        assert_eq!(value["complete"], false);
    }

    #[test]
    fn app_state_owns_the_shared_table_search_manager() {
        let state =
            AppState::with_runtime_options(None, RuntimeOptions::for_environment(true, None));

        assert_eq!(state.table_search.len(), 0);
    }

    #[test]
    fn select_database_response_carries_the_single_table_list_payload() {
        let response = SelectDatabaseResponse {
            table_count: 1,
            column_count: 0,
            tables: vec![TableOption {
                table_name: "hero".into(),
                table_comment: "Heroes".into(),
                column_count: None,
                data_size_bytes: Some(1024),
                modified_at: Some("2026-07-13 12:00:00".into()),
                modified_source: None,
                modified_actor: None,
            }],
        };
        let value = serde_json::to_value(response).unwrap();

        assert_eq!(value["tableCount"], 1);
        assert_eq!(value["columnCount"], 0);
        assert_eq!(value["tables"][0]["table_name"], "hero");
        assert_eq!(value["tables"][0]["data_size_bytes"], 1024);
        assert_eq!(value["tables"][0]["modified_at"], "2026-07-13 12:00:00");
    }

    #[test]
    fn account_http_client_disables_proxy_lookup() {
        let source = include_str!("types.rs").replace("\r\n", "\n");
        let marker = "fn build_account_http_client() -> reqwest::Client";
        let body = source
            .split(marker)
            .nth(1)
            .and_then(|tail| tail.split("\n}").next())
            .expect("account HTTP client builder should be factored for proxy policy");
        assert!(
            body.contains(&[".", "no_proxy", "()"].concat()),
            "account HTTP client must bypass system/env proxies for LAN center-server traffic"
        );
    }

    #[test]
    fn clickhouse_connections_are_read_only() {
        assert_eq!(
            DatabaseKind::from_wire("clickhouse"),
            DatabaseKind::ClickHouse
        );
        assert_eq!(DatabaseKind::from_wire("mysql"), DatabaseKind::MySql);
        assert!(DatabaseKind::ClickHouse.is_read_only());
        assert!(!DatabaseKind::MySql.is_read_only());
        assert_eq!(DatabaseKind::from_wire("mongodb"), DatabaseKind::MongoDb);
        assert_eq!(DatabaseKind::from_wire("mongo"), DatabaseKind::MongoDb);
        assert_eq!(
            DatabaseKind::infer(None, "mongodb://127.0.0.1:27017"),
            DatabaseKind::MongoDb
        );
        assert_eq!(
            DatabaseKind::infer(None, "mongodb+srv://user:pass@cluster.mongodb.net"),
            DatabaseKind::MongoDb
        );
        assert!(!DatabaseKind::MongoDb.is_read_only());
        assert_eq!(DatabaseKind::MongoDb.default_port(), 27017);
        assert_eq!(DatabaseKind::MongoDb.label(), "MongoDB");
        assert_eq!(DatabaseKind::from_wire("redis"), DatabaseKind::Redis);
        assert_eq!(DatabaseKind::from_wire("rediss"), DatabaseKind::Redis);
        assert_eq!(DatabaseKind::from_wire("ssh"), DatabaseKind::Ssh);
        assert_eq!(DatabaseKind::from_wire("sftp"), DatabaseKind::Ssh);
        assert_eq!(
            DatabaseKind::infer(None, "redis://:pass@127.0.0.1:6379"),
            DatabaseKind::Redis
        );
        assert_eq!(
            DatabaseKind::infer(None, "rediss://127.0.0.1:6380"),
            DatabaseKind::Redis
        );
        assert_eq!(
            DatabaseKind::infer(None, "ssh://root:pass@192.168.1.243:22"),
            DatabaseKind::Ssh
        );
        assert!(DatabaseKind::Redis.is_workspace_kind());
        assert!(DatabaseKind::Ssh.is_workspace_kind());
        assert!(!DatabaseKind::MySql.is_workspace_kind());
        assert_eq!(DatabaseKind::Redis.default_port(), 6379);
        assert_eq!(DatabaseKind::Ssh.default_port(), 22);
        assert_eq!(DatabaseKind::Redis.label(), "Redis");
        assert_eq!(DatabaseKind::Ssh.label(), "SSH");
    }

    #[test]
    fn release_like_runtime_has_no_demo_connections_without_mysql_url() {
        let runtime = RuntimeState::new(None, RuntimeOptions { demo_profile: None });

        assert!(runtime.connections.is_empty());
        assert_eq!(runtime.selected_connection_id, "");
        assert_eq!(runtime.selected_database, "");
        assert!(runtime.schema.is_empty());
        assert_eq!(runtime.demo_profile, None);
        assert!(runtime.demo_rows.is_empty());
    }

    #[test]
    fn release_performance_profile_wins_over_mysql_without_retaining_external_url() {
        let options =
            RuntimeOptions::for_environment(false, Some("deterministic-v1:rows-100k-500-pk"));
        let runtime = RuntimeState::new(
            Some("mysql://root:secret@127.0.0.1:8306/private".into()),
            options,
        );

        assert_eq!(runtime.connections.len(), 1);
        assert_eq!(runtime.selected_connection_id, "perf-fixture");
        assert_eq!(runtime.selected_database, "perf_db");
        assert!(matches!(
            runtime.demo_profile,
            Some(DemoProfile::Performance(scenario))
                if scenario.as_str() == "rows-100k-500-pk"
        ));
        assert!(runtime
            .connections
            .values()
            .all(|connection| connection.mysql_url.is_none()));
        assert_eq!(runtime.schema.len(), 1);
        assert_eq!(runtime.schema[0].columns.len(), 500);
    }

    #[test]
    fn blank_or_unknown_release_profile_preserves_normal_mysql_behavior() {
        for value in [None, Some(""), Some("unknown")] {
            let options = RuntimeOptions::for_environment(false, value);
            let runtime = RuntimeState::new(
                Some("mysql://root:secret@127.0.0.1:8306/private".into()),
                options,
            );

            assert!(runtime.connections.contains_key("mysql-env"));
            assert_eq!(runtime.demo_profile, None);
        }
    }

    #[test]
    fn release_performance_profile_without_mysql_uses_deterministic_fixture() {
        let options = RuntimeOptions::for_environment(false, Some("deterministic-v1"));
        let runtime = RuntimeState::new(None, options);

        assert_eq!(runtime.selected_connection_id, "perf-fixture");
        assert_eq!(runtime.selected_database, "perf_db");
        assert_eq!(runtime.schema.len(), 1);
        assert_eq!(runtime.schema[0].columns.len(), 12);
        assert!(matches!(
            runtime.demo_profile,
            Some(DemoProfile::Performance(scenario)) if scenario.as_str() == "smoke"
        ));
    }

    #[test]
    fn blank_or_unknown_release_profile_without_mysql_keeps_no_demo_behavior() {
        for value in [None, Some(""), Some("  "), Some("unknown")] {
            let options = RuntimeOptions::for_environment(false, value);
            let runtime = RuntimeState::new(None, options);

            assert!(runtime.connections.is_empty());
            assert!(runtime.schema.is_empty());
            assert_eq!(runtime.demo_profile, None);
        }
    }

    #[test]
    fn performance_fixture_reset_clears_mutable_sample_state() {
        let options =
            RuntimeOptions::for_environment(false, Some("deterministic-v1:rows-100k-500-pk"));
        let mut runtime = RuntimeState::new(None, options);
        let stale_session_id = runtime
            .sessions
            .open(TableSession {
                connection_id: "perf-fixture".into(),
                kind: DatabaseKind::MySql,
                database: crate::perf_fixture::fixture_database().into(),
                table_name: "changed".into(),
                clickhouse_url: None,
                mongodb_url: None,
                pool_key: Some(crate::runtime_resources::PoolKey::new(
                    "perf-fixture",
                    crate::perf_fixture::fixture_database(),
                )),
            })
            .unwrap();
        runtime.demo_rows.insert("changed".into(), Vec::new());
        runtime
            .demo_schema_overrides
            .insert("changed".into(), Vec::new());
        runtime.connections.insert(
            "unexpected".into(),
            RuntimeConnection {
                id: "unexpected".into(),
                kind: DatabaseKind::MySql,
                label: "unexpected".into(),
                host: "configured".into(),
                port: 3306,
                username: "mysql".into(),
                mysql_url: Some("mysql://secret".into()),
                clickhouse_url: None,
                mongodb_url: None,
                redis_url: None,
                ssh_url: None,
                ops_options: None,
                database: None,
            },
        );

        runtime.reset_performance_fixture().unwrap();

        assert!(runtime.sessions.acquire(&stale_session_id).is_none());
        assert_eq!(runtime.sessions.len(), 0);
        assert!(runtime.demo_rows.is_empty());
        assert!(runtime.demo_schema_overrides.is_empty());
        assert_eq!(runtime.connections.len(), 1);
        assert!(runtime.connections.contains_key("perf-fixture"));
        assert_eq!(runtime.schema[0].columns.len(), 500);
    }

    #[test]
    fn debug_stress_runtime_has_stress_demo_connection_without_mysql_url() {
        let runtime = RuntimeState::new(
            None,
            RuntimeOptions {
                demo_profile: Some(DemoProfile::Stress),
            },
        );

        assert_eq!(runtime.connections.len(), 1);
        assert_eq!(runtime.selected_connection_id, "demo-stress");
        assert_eq!(runtime.selected_database, "game_db_01");
        assert_eq!(runtime.demo_profile, Some(DemoProfile::Stress));
        assert_eq!(runtime.schema.len(), 800);
        assert!(runtime.demo_rows.is_empty());
    }

    #[test]
    fn mysql_runtime_ignores_demo_profile() {
        let runtime = RuntimeState::new(
            Some("mysql://root:secret@127.0.0.1:3306".into()),
            RuntimeOptions {
                demo_profile: Some(DemoProfile::Stress),
            },
        );

        assert_eq!(runtime.connections.len(), 1);
        assert!(runtime.connections.contains_key("mysql-env"));
        assert_eq!(runtime.selected_connection_id, "mysql-env");
        assert_eq!(runtime.demo_profile, None);
    }
}
