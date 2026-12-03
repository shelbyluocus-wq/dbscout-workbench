//! 黑猫 MCP 配置表结构变更。

use std::collections::HashSet;

use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{MySqlConnection, Row};
use uuid::Uuid;

use crate::mcp_mysql::{identifier, mark_committed, AuditContext, Connection};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    connection_id: String,
    table: String,
    change: Change,
    confirmed: Option<bool>,
    preview_token: Option<String>,
    request_id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
enum Change {
    CreateTable { columns: Vec<Column>, primary_key: Vec<String>, comment: String },
    AddColumns { columns: Vec<Column> },
    RenameColumn { from: String, to: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Column {
    name: String,
    #[serde(rename = "type")]
    column_type: ColumnType,
    length: Option<u16>,
    default: Option<Value>,
    comment: String,
    after: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum ColumnType {
    Tinyint,
    Smallint,
    Int,
    TinyintUnsigned,
    SmallintUnsigned,
    IntUnsigned,
    Char,
    Varchar,
    Text,
    Json,
}

fn name(value: &str) -> Result<String, String> {
    let mut bytes = value.bytes();
    if value.len() <= 64
        && bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Ok(identifier(value));
    }
    Err("字段名格式无效".into())
}

fn literal(value: &str, limit: usize) -> Result<String, String> {
    if value.chars().count() > limit || value.contains('\\') || value.chars().any(char::is_control) {
        return Err("文本过长或含反斜杠、控制字符".into());
    }
    Ok(format!("'{}'", value.replace('\'', "''")))
}

impl Column {
    fn definition(&self, adding: bool) -> Result<String, String> {
        let id = name(&self.name)?;
        let (kind, int_range) = match self.column_type {
            ColumnType::Tinyint => ("TINYINT", Some((-128, 127))),
            ColumnType::Smallint => ("SMALLINT", Some((-32768, 32767))),
            ColumnType::Int => ("INT", Some((i32::MIN as i64, i32::MAX as i64))),
            ColumnType::TinyintUnsigned => ("TINYINT UNSIGNED", Some((0, u8::MAX as i64))),
            ColumnType::SmallintUnsigned => ("SMALLINT UNSIGNED", Some((0, u16::MAX as i64))),
            ColumnType::IntUnsigned => ("INT UNSIGNED", Some((0, u32::MAX as i64))),
            ColumnType::Char => ("CHAR", None),
            ColumnType::Varchar => ("VARCHAR", None),
            ColumnType::Text => ("TEXT", None),
            ColumnType::Json => ("JSON", None),
        };
        let string_limit = match (kind, self.length) {
            ("CHAR" | "VARCHAR", Some(n @ 1..=255)) => Some(n as usize),
            ("CHAR" | "VARCHAR", _) => return Err("字符列长度必须是 1–255".into()),
            (_, None) => None,
            _ => return Err("该类型不支持 length".into()),
        };
        let kind = match string_limit {
            Some(n) => format!("{kind}({n})"),
            None => kind.to_string(),
        };
        let default = match (&self.default, int_range, string_limit) {
            (Some(v), Some((min, max)), _) => {
                let value = v.as_i64().filter(|n| (min..=max).contains(n)).ok_or("整数默认值超出范围")?;
                format!(" DEFAULT {value}")
            }
            (Some(Value::String(v)), _, Some(n)) => format!(" DEFAULT {}", literal(v, n)?),
            (None, _, _) if !adding => String::new(),
            (None, _, _) => return Err("追加列必须提供显式默认值".into()),
            _ => return Err("默认值与列类型不匹配".into()),
        };
        let after = match (&self.after, adding) {
            (Some(field), true) => format!(" AFTER {}", name(field)?),
            (Some(_), false) => return Err("建表时按 columns 顺序排列，无需 after".into()),
            (None, _) => String::new(),
        };
        let comment = literal(&self.comment, 1024)?;
        Ok(format!("{id} {kind} NOT NULL{default} COMMENT {comment}{after}"))
    }
}

impl Change {
    fn statement(&self, table: &str) -> Result<String, String> {
        let (columns, adding) = match self {
            Self::CreateTable { columns, .. } => (columns, false),
            Self::AddColumns { columns } => (columns, true),
            Self::RenameColumn { from, to } => {
                if from == to {
                    return Err("新旧列名相同".into());
                }
                return Ok(format!("ALTER TABLE {table} RENAME COLUMN {} TO {}", name(from)?, name(to)?));
            }
        };
        if !(1..=64).contains(&columns.len()) {
            return Err("columns 必须包含 1–64 个字段".into());
        }
        let mut seen = HashSet::new();
        let mut definitions = Vec::new();
        for column in columns {
            if !seen.insert(column.name.to_ascii_lowercase()) {
                return Err("列名重复".into());
            }
            let definition = column.definition(adding)?;
            definitions.push(if adding { format!("ADD COLUMN {definition}") } else { definition });
        }
        if let Self::CreateTable { primary_key, comment, .. } = self {
            if !(1..=16).contains(&primary_key.len()) {
                return Err("primaryKey 必须包含 1–16 个字段".into());
            }
            let mut keys = Vec::new();
            for field in primary_key {
                if !seen.remove(&field.to_ascii_lowercase()) {
                    return Err("主键列不存在或重复".into());
                }
                keys.push(name(field)?);
            }
            definitions.push(format!("PRIMARY KEY ({})", keys.join(", ")));
            let comment = literal(comment, 2048)?;
            return Ok(format!("CREATE TABLE {table} ({}) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT={comment}", definitions.join(", ")));
        }
        Ok(format!("ALTER TABLE {table} {}", definitions.join(", ")))
    }
}

fn token(before: Option<&str>, statement: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(before.unwrap_or("").as_bytes());
    hash.update([0]);
    hash.update(statement.as_bytes());
    format!("{:x}", hash.finalize())
}

async fn show_create(db: &mut MySqlConnection, table: &str) -> Result<Option<String>, String> {
    match sqlx::query(&format!("SHOW CREATE TABLE {table}")).fetch_one(db).await {
        Ok(row) if row.columns().len() == 2 => row.try_get(1).map(Some).map_err(|_| "无法读取完整表结构".into()),
        Ok(_) => Err("只支持 MySQL 基表".into()),
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42S02") => Ok(None),
        Err(_) => Err("SHOW CREATE TABLE 失败，请核对 MySQL 权限或表名".into()),
    }
}

/// 返回当前结构、生成的 SQL 和预览凭据。提交时重新读取结构并核对凭据，
/// MySQL 执行前保存审计意图。状态待确认时同一 requestId 不会再次执行。
pub async fn change_schema(
    connection: &Connection,
    request: Request,
    audit: AuditContext<'_>,
    apply: bool,
) -> Result<Value, String> {
    if request.connection_id != connection.id {
        return Err("连接与请求不匹配".into());
    }
    let table = connection.table_sql(&request.table)?;
    let statement = request.change.statement(&table)?;
    let mut receipt = None;
    if apply {
        if request.confirmed != Some(true) || request.preview_token.is_none() {
            return Err("执行前须预览并明确确认".into());
        }
        let request_id = request.request_id.ok_or("缺少 requestId")?;
        let audit_id = format!("mcp:{}:{request_id}", audit.user.id);
        let status = sqlx::query_scalar::<_, String>("SELECT status FROM mcp_write_receipts WHERE audit_id = ?")
            .bind(&audit_id).fetch_optional(audit.pool).await.map_err(|_| "无法核对请求状态")?;
        if let Some(status) = status {
            return Ok(json!({"auditId":audit_id,"status":status,"duplicate":true}));
        }
        receipt = Some(audit_id);
    }

    let pool = connection.pool().await?;
    let mut db = pool.acquire().await.map_err(|_| "无法建立专用 MySQL 会话")?;
    if apply {
        // 关闭专用会话时自动释放命名锁，包括 RPC 超时或断连。
        db.close_on_drop();
        let table_lock = token(Some(&table.to_ascii_lowercase()), "blackcat-mcp-schema");
        let locked = sqlx::query_scalar::<_, Option<i32>>("SELECT GET_LOCK(?, 5)")
            .bind(table_lock).fetch_one(&mut *db).await.map_err(|_| "无法取得表结构变更锁")?;
        if locked != Some(1) {
            return Err("该表正由另一项黑猫结构变更占用".into());
        }
        sqlx::query("SET SESSION lock_wait_timeout = 8")
            .execute(&mut *db).await.map_err(|_| "无法设置 MySQL 元数据锁超时")?;
    }
    let before = show_create(&mut db, &table).await?;
    let creates = matches!(request.change, Change::CreateTable { .. });
    if creates == before.is_some() {
        return Err(if creates { "表已存在，请预览追加列或改名" } else { "目标表不存在" }.into());
    }
    if !creates && !before.as_deref().is_some_and(|sql| sql.contains("ENGINE=InnoDB")) {
        return Err("仅支持修改 InnoDB 基表".into());
    }
    let preview_token = token(before.as_deref(), &statement);
    let Some(audit_id) = receipt else {
        return Ok(json!({"database":connection.database,"table":request.table,
            "before":before,"sql":statement,"previewToken":preview_token}));
    };
    if request.preview_token.as_deref() != Some(&preview_token) {
        return Err("表结构或请求已变化，请重新预览并确认".into());
    }
    record_intent(connection, &request.table, &audit_id, before.as_deref(), &statement, &audit).await?;
    if let Err(error) = sqlx::query(&statement).execute(&mut *db).await {
        if let sqlx::Error::Database(error) = error {
            let mut tx = audit.pool.begin().await.map_err(|_| "无法更新失败审计")?;
            sqlx::query("UPDATE mcp_write_receipts SET status = 'mcp_failed' WHERE audit_id = ?")
                .bind(&audit_id).execute(&mut *tx).await.map_err(|_| "无法更新失败审计")?;
            sqlx::query("UPDATE audit_log SET status = 'mcp_failed' WHERE client_id = ?")
                .bind(&audit_id).execute(&mut *tx).await.map_err(|_| "无法更新失败审计")?;
            tx.commit().await.map_err(|_| "无法提交失败审计")?;
            return Err(format!("MySQL 拒绝结构变更。审计 ID {audit_id}。{}", error.message()));
        }
        return Err(format!("结构变更结果待核对。审计 ID {audit_id}。"));
    }
    let after = show_create(&mut db, &table).await.ok().flatten();
    let audited = mark_committed(audit.pool, &audit_id).await.is_ok();
    Ok(json!({"changed":true,"auditId":audit_id,"status":if audited {"committed"} else {"mcp_pending"},
        "after":after}))
}

async fn record_intent(
    connection: &Connection,
    table: &str,
    audit_id: &str,
    before: Option<&str>,
    sql: &str,
    audit: &AuditContext<'_>,
) -> Result<(), String> {
    let timestamp = Utc::now().to_rfc3339();
    let mut tx = audit.pool.begin().await.map_err(|_| "无法开启审计事务")?;
    sqlx::query("INSERT INTO mcp_write_receipts (audit_id,status) VALUES (?,'mcp_pending')")
        .bind(audit_id).execute(&mut *tx).await.map_err(|_| "请求已登记或审计不可用")?;
    sqlx::query("INSERT INTO audit_log (client_id,ts,user_id,username,connection_id,database,table_name,\
        operation,old_value,new_value,source,status,synced_at,server_key,svn_username) \
        VALUES (?,?,?,?,?,?,?,'DDL',?,?,'agent','mcp_pending',?,?,?)")
        .bind(audit_id).bind(&timestamp).bind(&audit.user.id).bind(&audit.user.username)
        .bind(&connection.id).bind(&connection.database).bind(table).bind(before).bind(sql)
        .bind(&timestamp).bind(connection.server_key()?).bind(audit.svn_username)
        .execute(&mut *tx).await.map_err(|_| "无法保存结构变更审计")?;
    tx.commit().await.map_err(|_| "无法提交结构变更审计".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_create_with_composite_key_and_quoted_comment() {
        let change: Change = serde_json::from_value(json!({
            "kind":"createTable","columns":[{"name":"SeasonID","type":"intUnsigned","comment":"赛季"},
                {"name":"Idx","type":"smallintUnsigned","comment":"序号"},
                {"name":"Remark","type":"varchar","length":64,"default":"","comment":"NPC's remark"}],
            "primaryKey":["SeasonID","Idx"],"comment":"赛季配置"
        })).unwrap();
        let sql = change.statement("cfg.exampleprop").unwrap();
        assert!(sql.contains("PRIMARY KEY (`SeasonID`, `Idx`)"));
        assert!(sql.contains("DEFAULT '' COMMENT 'NPC''s remark'"));
        assert_ne!(token(None, &sql), token(Some("existing"), &sql));
    }

    #[test]
    fn rejects_missing_defaults_and_sql_fragments_in_identifiers() {
        let change: Change = serde_json::from_value(json!({
            "kind":"addColumns","columns":[{"name":"NewID","type":"intUnsigned","comment":"新字段"}]
        })).unwrap();
        assert!(change.statement("cfg.exampleprop").is_err());
        let change = Change::RenameColumn { from: "OldID".into(), to: "x; DROP TABLE y".into() };
        assert!(change.statement("cfg.exampleprop").is_err());
    }
}
