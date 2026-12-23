//! Undoes one AI write: every row of it, or nothing.
//!
//! The rows must still hold what the write left behind. A later change by anyone
//! is a conflict, never something to overwrite. An undo is audited like any
//! other change, so a person can revert it from the table's history.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Value};
use sqlx::{MySql, MySqlPool, Row, SqlitePool, Transaction};

use super::write_audit::{
    self, build_table_audit_spec, diff_table_rows, fetch_rows_by_pk_tuples, CapturedRow,
    TableAuditBatch, TableAuditSpec, WriteAuditMode, WriteExecutionOutcome,
};
use super::write_check;
use crate::audit::{self, AuditEntry};
use crate::db;

/// Rows go back one statement each, within the time an AI client waits.
const MAX_UNDO_ROWS: usize = 5_000;
const LISTED_WRITES: i64 = 20;

/// One write touches several tables under several operation ids but one time.
struct RecordedWrite {
    entries: Vec<AuditEntry>,
    time: String,
}

async fn load(
    audit_pool: &SqlitePool,
    connection_id: &str,
    database: &str,
    undo_id: &str,
) -> Result<RecordedWrite, String> {
    let rows = sqlx::query(
        "SELECT * FROM audit_log WHERE connection_id = ? AND source = ? AND ts = \
         (SELECT ts FROM audit_log WHERE operation_id = ? AND connection_id = ? AND database = ? \
          AND source = ? LIMIT 1) ORDER BY id",
    )
    .bind(connection_id)
    .bind(audit::SOURCE_AGENT)
    .bind(undo_id)
    .bind(connection_id)
    .bind(database)
    .bind(audit::SOURCE_AGENT)
    .fetch_all(audit_pool)
    .await
    .map_err(|error| format!("读取修改记录失败: {error}"))?;
    let first = rows.first().ok_or(
        "在这个连接和数据库中找不到这次修改；它可能不是 AI 做的，或记录已过期清理",
    )?;
    let time = first.try_get("ts").map_err(|error| error.to_string())?;
    let mut sizes = HashMap::<String, (i64, i64)>::new();
    for row in &rows {
        let operation: Option<String> = row.try_get("operation_id").unwrap_or_default();
        let size: Option<i64> = row.try_get("operation_size").unwrap_or_default();
        sizes.entry(operation.unwrap_or_default()).or_insert((0, size.unwrap_or(0))).0 += 1;
    }
    if sizes.values().any(|(count, size)| count != size) {
        return Err("这次修改的记录不完整，不能撤销".into());
    }
    Ok(RecordedWrite { entries: rows.iter().map(audit::audit_entry).collect(), time })
}

/// Why the records alone already rule an undo out.
fn blocked(entries: &[AuditEntry]) -> Option<&'static str> {
    if entries.iter().any(|entry| entry.status == audit::STATUS_ROLLED_BACK) {
        return Some("这次修改已经撤销过");
    }
    if entries.iter().any(|entry| entry.status != audit::STATUS_COMMITTED) {
        return Some("这次修改没有确认完成，不能撤销");
    }
    if entries.iter().any(|entry| entry.rollback_strategy != audit::STRATEGY_AUTO) {
        return Some("这次修改没有逐行记录，只能手动还原");
    }
    if entries.len() > MAX_UNDO_ROWS {
        return Some("这次修改的行数太多，请用户在黑猫的表修改记录中恢复");
    }
    None
}

/// Recent AI writes in a database, newest first; with `undo_id`, its rows.
pub async fn list(
    audit_pool: &SqlitePool,
    connection_id: &str,
    database: &str,
    undo_id: Option<&str>,
) -> Result<Value, String> {
    if let Some(undo_id) = undo_id {
        let write = load(audit_pool, connection_id, database, undo_id).await?;
        let mut value = write_check::describe_entries(&write.entries);
        value["undoId"] = json!(undo_id);
        value["time"] = json!(write.time);
        value["undoable"] = json!(blocked(&write.entries).is_none());
        if let Some(reason) = blocked(&write.entries) {
            value["reason"] = json!(reason);
        }
        return Ok(value);
    }
    // SQLite takes `operation_id` from the row that holds the single MIN.
    let rows = sqlx::query(
        "SELECT MIN(id) AS first_id, operation_id, ts, COUNT(*) AS row_count, \
         group_concat(DISTINCT table_name) AS tables, \
         SUM(operation = 'INSERT') AS inserted, SUM(operation = 'UPDATE') AS updated, \
         SUM(operation = 'DELETE') AS deleted, SUM(status = 'rolled_back') AS undone, \
         SUM(rollback_strategy != 'auto') AS manual \
         FROM audit_log WHERE connection_id = ? AND database = ? AND source = ? \
         AND operation_id IS NOT NULL AND status IN ('committed', 'rolled_back') \
         GROUP BY ts ORDER BY first_id DESC LIMIT ?",
    )
    .bind(connection_id)
    .bind(database)
    .bind(audit::SOURCE_AGENT)
    .bind(LISTED_WRITES)
    .fetch_all(audit_pool)
    .await
    .map_err(|error| format!("读取修改记录失败: {error}"))?;
    let writes = rows
        .iter()
        .map(|row| {
            let count = |name: &str| row.try_get::<i64, _>(name).unwrap_or(0);
            let undone = count("undone") > 0;
            json!({
                "undoId": row.try_get::<String, _>("operation_id").unwrap_or_default(),
                "time": row.try_get::<String, _>("ts").unwrap_or_default(),
                "tables": row.try_get::<String, _>("tables").unwrap_or_default(),
                "inserted": count("inserted"),
                "updated": count("updated"),
                "deleted": count("deleted"),
                "undone": undone,
                "undoable": !undone && count("manual") == 0
                    && count("row_count") <= MAX_UNDO_ROWS as i64,
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({ "writes": writes }))
}

pub async fn undo(
    pool: &MySqlPool,
    audit_pool: &SqlitePool,
    connection_id: &str,
    database: &str,
    undo_id: &str,
    (actor, client_id): (Option<String>, String),
) -> Result<WriteExecutionOutcome, String> {
    let write = load(audit_pool, connection_id, database, undo_id).await?;
    if let Some(reason) = blocked(&write.entries) {
        return Err(reason.into());
    }
    let mut tables = BTreeMap::<(String, String), Vec<&AuditEntry>>::new();
    for entry in &write.entries {
        tables
            .entry((entry.database.clone(), entry.table_name.clone()))
            .or_default()
            .push(entry);
    }
    let mut specs = Vec::with_capacity(tables.len());
    for (schema, table) in tables.keys() {
        if let Some(reason) = side_effects(pool, schema, table).await? {
            return Err(format!("{reason}，不能保证完整撤销，未改动数据"));
        }
        let meta = db::read_schema(pool, schema, table).await?;
        specs.push(build_table_audit_spec(schema, &meta)?);
    }

    let mut tx = restoring_transaction(pool).await?;
    let mut table_batches = Vec::with_capacity(specs.len());
    for (spec, entries) in specs.iter().zip(tables.values()) {
        // Dropping the transaction on an error undoes the tables before it.
        table_batches.push(undo_table(&mut tx, spec, entries).await?);
    }

    let (ts, _) = audit::new_operation_meta();
    let mut undo_ids = Vec::new();
    let recorded = async {
        for batch in &table_batches {
            let context = audit::AuditContext {
                connection_id: connection_id.to_string(),
                database: batch.database.clone(),
                table_name: batch.table_name.clone(),
                session_id: None,
                source: audit::SOURCE_ROLLBACK,
                actor: actor.clone(),
                client_id: client_id.clone(),
            };
            undo_ids.extend(
                audit::record_pending_batch_in_operation(
                    audit_pool,
                    &context,
                    &batch.pendings,
                    &ts,
                    &audit::new_operation_meta().1,
                    batch.pendings.len() as i64,
                )
                .await?,
            );
        }
        audit::mark_committed_required_batch(audit_pool, &undo_ids).await
    }
    .await;
    if let Err(error) = recorded {
        tx.rollback().await.ok();
        let _ = audit::mark_aborted_batch(audit_pool, &undo_ids).await;
        return Err(format!("无法写入修改记录，没有撤销: {error}"));
    }
    if let Err(error) = tx.commit().await {
        let _ = audit::mark_aborted_batch(audit_pool, &undo_ids).await;
        return Err(format!("撤销提交失败，请核对数据后再决定是否重试: {error}"));
    }
    // If this is lost, a second undo still finds the rows changed and refuses.
    for entry in &write.entries {
        audit::mark_rolled_back(audit_pool, entry.id).await;
    }
    Ok(WriteExecutionOutcome {
        affected_rows: undo_ids.len() as u64,
        last_insert_id: 0,
        mode: WriteAuditMode::Row,
        note: None,
        touched_targets: tables.into_keys().collect(),
        table_batches,
    })
}

/// Changes a write may have caused outside its own rows, which no row record shows.
async fn side_effects(
    pool: &MySqlPool,
    schema: &str,
    table: &str,
) -> Result<Option<String>, String> {
    if let Some(reason) = write_check::table_cannot_undo(pool, schema, table).await? {
        return Ok(Some(reason));
    }
    for (sql, what) in [
        (
            "SELECT COUNT(*) FROM information_schema.TRIGGERS \
             WHERE EVENT_OBJECT_SCHEMA = ? AND EVENT_OBJECT_TABLE = ?",
            "触发器",
        ),
        (
            "SELECT COUNT(*) FROM information_schema.REFERENTIAL_CONSTRAINTS \
             WHERE UNIQUE_CONSTRAINT_SCHEMA = ? AND REFERENCED_TABLE_NAME = ? \
             AND (DELETE_RULE NOT IN ('NO ACTION', 'RESTRICT') \
                  OR UPDATE_RULE NOT IN ('NO ACTION', 'RESTRICT'))",
            "会连带修改其他表的外键",
        ),
    ] {
        let count: i64 = sqlx::query_scalar(sql)
            .bind(schema)
            .bind(table)
            .fetch_one(pool)
            .await
            .map_err(|error| format!("检查表的关联失败: {error}"))?;
        if count > 0 {
            return Ok(Some(format!("{schema}.{table} 有{what}")));
        }
    }
    Ok(None)
}

/// Accepts every value a row may already have held, such as id 0 and zero dates.
async fn restoring_transaction(pool: &MySqlPool) -> Result<Transaction<'static, MySql>, String> {
    let mut connection = pool.acquire().await.map_err(|error| error.to_string())?;
    // The session mode must not reach ordinary editing.
    connection.close_on_drop();
    sqlx::query(
        "SET SESSION sql_mode = 'STRICT_ALL_TABLES,ALLOW_INVALID_DATES,NO_AUTO_VALUE_ON_ZERO'",
    )
    .execute(&mut *connection)
    .await
    .map_err(|error| format!("准备撤销失败: {error}"))?;
    Transaction::begin(connection, None)
        .await
        .map_err(|error| format!("准备撤销失败: {error}"))
}

/// What a row holds since the write, and what it held before it.
struct Step {
    now: Option<CapturedRow>,
    target: Option<CapturedRow>,
}

impl Step {
    fn read(entry: &AuditEntry, spec: &TableAuditSpec) -> Result<Self, String> {
        let damaged = || "修改记录无法解析，不能撤销".to_string();
        let row = |raw: &Option<String>| -> Result<CapturedRow, String> {
            match &entry.column_name {
                Some(column) => Ok(BTreeMap::from([(column.clone(), raw.clone())])),
                None => serde_json::from_str(raw.as_deref().ok_or_else(damaged)?)
                    .map_err(|_| damaged()),
            }
        };
        let step = match entry.operation.as_str() {
            "INSERT" => Self { now: Some(row(&entry.new_value)?), target: None },
            "DELETE" => Self { now: None, target: Some(row(&entry.old_value)?) },
            "UPDATE" => {
                let identity: CapturedRow = entry
                    .row_identity
                    .clone()
                    .and_then(|identity| serde_json::from_value(identity).ok())
                    .ok_or_else(damaged)?;
                let mut now = identity.clone();
                now.extend(row(&entry.new_value)?);
                let mut target = identity;
                target.extend(row(&entry.old_value)?);
                Self { now: Some(now), target: Some(target) }
            }
            _ => return Err("这次修改包含不支持撤销的操作".into()),
        };
        let whole_rows = entry.operation != "UPDATE";
        for row in step.now.iter().chain(&step.target) {
            if row.keys().any(|column| !spec.insertable_cols.contains(column))
                || (whole_rows && row.len() != spec.insertable_cols.len())
            {
                return Err(format!("{} 的结构后来变过，不能撤销", spec.table_name));
            }
        }
        Ok(step)
    }
}

fn key(spec: &TableAuditSpec, row: &CapturedRow) -> Result<Vec<String>, String> {
    spec.pk_cols
        .iter()
        .map(|column| row.get(column).cloned().flatten())
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "修改记录缺少主键，不能撤销".into())
}

async fn undo_table(
    tx: &mut Transaction<'_, MySql>,
    spec: &TableAuditSpec,
    entries: &[&AuditEntry],
) -> Result<TableAuditBatch, String> {
    let steps = entries
        .iter()
        .map(|entry| Step::read(entry, spec))
        .collect::<Result<Vec<_>, _>>()?;
    let mut keys = Vec::with_capacity(steps.len());
    let mut seen = HashSet::new();
    for row in steps.iter().flat_map(|step| step.now.iter().chain(&step.target)) {
        let key = key(spec, row)?;
        if seen.insert(key.clone()) {
            keys.push(key);
        }
    }

    let before = fetch_rows_by_pk_tuples(tx, spec, &keys, true).await?;
    let changed = differing(spec, &before, steps.iter().map(|step| (&step.now, &step.target)))?;
    if let Some(first) = changed.first() {
        return Err(format!(
            "{} 有 {} 行在这次修改之后又变过（如主键 {}），为避免覆盖后来的改动，没有撤销任何数据",
            spec.table_name,
            changed.len(),
            first.join(", ")
        ));
    }

    // Rows leave before others take back their old keys and unique values.
    for step in &steps {
        if let (Some(now), None) = (&step.now, &step.target) {
            run(tx, format!("DELETE FROM {} WHERE", table_sql(spec)), &[], Some(&key(spec, now)?), spec).await?;
        }
    }
    for step in &steps {
        if let (Some(now), Some(target)) = (&step.now, &step.target) {
            let columns = target.iter().filter(|(column, value)| now.get(*column) != Some(*value));
            let (names, values): (Vec<_>, Vec<_>) = columns.unzip();
            let set = names.iter().map(|name| format!("{} = ?", quoted(name))).collect::<Vec<_>>();
            let sql = format!("UPDATE {} SET {} WHERE", table_sql(spec), set.join(", "));
            run(tx, sql, &values, Some(&key(spec, now)?), spec).await?;
        }
    }
    for step in &steps {
        if let (None, Some(target)) = (&step.now, &step.target) {
            let names = target.keys().map(|name| quoted(name)).collect::<Vec<_>>();
            let marks = vec!["?"; names.len()].join(", ");
            let sql = format!("INSERT INTO {} ({}) VALUES ({marks})", table_sql(spec), names.join(", "));
            run(tx, sql, &target.values().collect::<Vec<_>>(), None, spec).await?;
        }
    }

    let after = fetch_rows_by_pk_tuples(tx, spec, &keys, true).await?;
    if !differing(spec, &after, steps.iter().map(|step| (&step.target, &step.now)))?.is_empty() {
        return Err(format!("{} 无法恢复成原来的值，没有撤销任何数据", spec.table_name));
    }
    let single_update = matches!(steps.as_slice(), [Step { now: Some(_), target: Some(_) }]);
    let mut pendings = diff_table_rows(spec, &before, &after, single_update)?.pendings;
    for pending in &mut pendings {
        pending.notes = Some("撤销 AI 的修改".into());
    }
    Ok(TableAuditBatch {
        database: spec.database.clone(),
        table_name: spec.table_name.clone(),
        pendings,
    })
}

/// Keys whose row is not as `expected`, or that exist though only `other` has them.
fn differing<'a>(
    spec: &TableAuditSpec,
    rows: &[CapturedRow],
    steps: impl Iterator<Item = (&'a Option<CapturedRow>, &'a Option<CapturedRow>)>,
) -> Result<Vec<Vec<String>>, String> {
    let mut found = HashMap::with_capacity(rows.len());
    for row in rows {
        found.insert(key(spec, row)?, row);
    }
    let mut result = Vec::new();
    for (expected, other) in steps {
        let expected_key = expected.as_ref().map(|row| key(spec, row)).transpose()?;
        if let (Some(expected), Some(expected_key)) = (expected, &expected_key) {
            let same = found.get(expected_key).is_some_and(|row| {
                expected.iter().all(|(column, value)| row.get(column) == Some(value))
            });
            if !same {
                result.push(expected_key.clone());
                continue;
            }
        }
        if let Some(other) = other {
            let other_key = key(spec, other)?;
            if Some(&other_key) != expected_key.as_ref() && found.contains_key(&other_key) {
                result.push(other_key);
            }
        }
    }
    Ok(result)
}

async fn run(
    tx: &mut Transaction<'_, MySql>,
    mut sql: String,
    values: &[&Option<String>],
    row_key: Option<&[String]>,
    spec: &TableAuditSpec,
) -> Result<(), String> {
    if row_key.is_some() {
        let conditions = spec.pk_cols.iter().map(|name| format!("{} = ?", quoted(name)));
        sql = format!("{sql} {}", conditions.collect::<Vec<_>>().join(" AND "));
    }
    let mut query = sqlx::query(&sql);
    for value in values {
        query = query.bind(value.as_deref());
    }
    for value in row_key.into_iter().flatten() {
        query = query.bind(value);
    }
    let affected = query
        .execute(&mut **tx)
        .await
        .map_err(|error| format!("{} 与现有数据冲突，没有撤销任何数据: {error}", spec.table_name))?
        .rows_affected();
    if affected != 1 {
        return Err(format!("{} 的数据与记录不符，没有撤销任何数据", spec.table_name));
    }
    Ok(())
}

fn quoted(name: &str) -> String {
    format!("`{}`", db::escape_ident(name))
}

fn table_sql(spec: &TableAuditSpec) -> String {
    db::qualified_table(&spec.database, &spec.table_name)
}

/// The id a write's answer carries when `undo` can take it back.
pub fn undo_id(outcome: &WriteExecutionOutcome, operation_ids: &[String]) -> Option<String> {
    let pendings = || outcome.table_batches.iter().flat_map(|batch| &batch.pendings);
    (outcome.mode == write_audit::WriteAuditMode::Row
        && pendings().count() <= MAX_UNDO_ROWS
        && pendings().all(|change| change.rollback_strategy == audit::STRATEGY_AUTO))
    .then(|| operation_ids.first().cloned())
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::write_audit::{execute_and_capture_write, validate_single_dml};

    async fn audit_store() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        audit::ensure_schema(&pool).await.unwrap();
        pool
    }

    fn context(database: &str, table: &str, source: &'static str) -> audit::AuditContext {
        audit::AuditContext {
            connection_id: "c".into(),
            database: database.into(),
            table_name: table.into(),
            session_id: None,
            source,
            actor: None,
            client_id: String::new(),
        }
    }

    /// Records an outcome as `run_write_query` does; returns the undo id.
    async fn record(store: &SqlitePool, outcome: &WriteExecutionOutcome) -> Option<String> {
        let (ts, _) = audit::new_operation_meta();
        let mut operation_ids = Vec::new();
        for batch in &outcome.table_batches {
            let operation_id = audit::new_operation_meta().1;
            let ids = audit::record_pending_batch_in_operation(
                store,
                &context(&batch.database, &batch.table_name, audit::SOURCE_AGENT),
                &batch.pendings,
                &ts,
                &operation_id,
                batch.pendings.len() as i64,
            )
            .await
            .unwrap();
            audit::mark_committed_required_batch(store, &ids).await.unwrap();
            operation_ids.push(operation_id);
        }
        undo_id(outcome, &operation_ids)
    }

    #[tokio::test]
    async fn only_ai_writes_of_the_named_database_are_listed_and_found() {
        let store = audit_store().await;
        let pending = audit::PendingAudit {
            operation: "UPDATE",
            column_name: Some("level".into()),
            old_value: Some("1".into()),
            new_value: Some("5".into()),
            row_identity: Some(json!({ "id": "1" })),
            forward_sql: String::new(),
            forward_binds: vec![],
            inverse_sql: Some("x".into()),
            inverse_binds: vec![],
            rollback_strategy: audit::STRATEGY_AUTO,
            notes: None,
        };
        for source in [audit::SOURCE_AGENT, audit::SOURCE_GRID] {
            let ids = audit::record_pending_batch(&store, &context("db", "hero", source), &[pending.clone()])
                .await
                .unwrap();
            audit::mark_committed_required_batch(&store, &ids).await.unwrap();
        }
        let listed = list(&store, "c", "db", None).await.unwrap();
        assert_eq!(listed["writes"].as_array().unwrap().len(), 1);
        let write = &listed["writes"][0];
        assert_eq!((&write["tables"], &write["updated"]), (&json!("hero"), &json!(1)));
        assert_eq!((&write["undoable"], &write["undone"]), (&json!(true), &json!(false)));
        let id = write["undoId"].as_str().unwrap();
        let detail = list(&store, "c", "db", Some(id)).await.unwrap();
        assert_eq!(detail["changes"][0]["before"], json!({ "level": "1" }));
        assert_eq!(detail["undoable"], true);
        assert!(load(&store, "c", "other", id).await.is_err());
        assert!(load(&store, "other", "db", id).await.is_err());
        let grid: String = sqlx::query_scalar("SELECT operation_id FROM audit_log WHERE source = 'grid'")
            .fetch_one(&store)
            .await
            .unwrap();
        assert!(load(&store, "c", "db", &grid).await.is_err());

        sqlx::query("UPDATE audit_log SET operation_size = 2").execute(&store).await.unwrap();
        assert!(load(&store, "c", "db", id).await.is_err());
        sqlx::query("UPDATE audit_log SET operation_size = 1, status = 'rolled_back'")
            .execute(&store)
            .await
            .unwrap();
        let entries = load(&store, "c", "db", id).await.unwrap().entries;
        assert_eq!(blocked(&entries), Some("这次修改已经撤销过"));
    }

    #[tokio::test]
    #[ignore = "requires DBSCOUT_TEST_MYSQL_URL pointing at an isolated MySQL fixture"]
    async fn mysql_undo_restores_every_row_or_none() {
        let url = std::env::var("DBSCOUT_TEST_MYSQL_URL").unwrap();
        let server = MySqlPool::connect(&url).await.unwrap();
        let database = format!("write_undo_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE `{database}`")).execute(&server).await.unwrap();
        let pool = MySqlPool::connect(&format!("{url}/{database}")).await.unwrap();
        let store = audit_store().await;
        let run = |sql: &'static str| {
            let pool = pool.clone();
            async move { sqlx::raw_sql(sql).execute(&pool).await.unwrap() }
        };
        let snapshot = |table: &'static str| {
            let pool = pool.clone();
            async move {
                let rows = sqlx::raw_sql(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
                    .fetch_all(&pool)
                    .await
                    .unwrap();
                rows.iter()
                    .map(|row| (0..row.len()).map(|i| crate::mysql_value::json(row, i, crate::mysql_value::Wire::Text)).collect::<Vec<_>>())
                    .collect::<Vec<_>>()
            }
        };
        let write = |sql: &'static str| {
            let (pool, store, database) = (pool.clone(), store.clone(), database.clone());
            async move {
                let validated = validate_single_dml(sql).unwrap();
                let mut tx = pool.begin().await.unwrap();
                let outcome = execute_and_capture_write(&pool, &mut tx, &database, sql, &validated).await.unwrap();
                tx.commit().await.unwrap();
                record(&store, &outcome).await
            }
        };
        let take_back = |id: String| {
            let (pool, store, database) = (pool.clone(), store.clone(), database.clone());
            async move { undo(&pool, &store, "c", &database, &id, (None, String::new())).await }
        };

        run("SET SESSION sql_mode = ''; CREATE TABLE hero (id int NOT NULL AUTO_INCREMENT PRIMARY KEY, name varchar(20) UNIQUE, \
             power decimal(20,4), rate float, extra json, born datetime NOT NULL, \
             seen timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP, \
             double_power decimal(21,4) AS (power * 2) STORED); \
             INSERT INTO hero (id, name, power, rate, extra, born, seen) VALUES \
             (1, '甲', 12345678901234.5678, 0.1, '{\"a\": [1, 2]}', '0000-00-00 00:00:00', '2020-01-01 00:00:00'), \
             (2, '乙', NULL, 2.5, NULL, '2024-02-29 01:02:03', '2020-01-02 00:00:00'), \
             (3, 'O''Brien\\\\', 0, NULL, '\"x\"', '2024-01-01 00:00:00', '2020-01-03 00:00:00'); \
             CREATE TABLE bag (hero_id int, slot int, item varchar(9), PRIMARY KEY (hero_id, slot)); \
             INSERT INTO bag VALUES (1, 1, 'a'), (1, 2, NULL), (2, 1, 'c')").await;
        for sql in [
            "UPDATE hero SET rate = 9.75, power = 1, extra = '{\"b\": 1}', name = CONCAT(name, '!') WHERE id <= 3",
            "UPDATE hero SET id = 30 WHERE id = 3",
            "DELETE FROM hero WHERE id IN (1, 2)",
            "INSERT INTO hero (name, born) VALUES ('丁', '2024-01-01'), ('戊', '2024-01-01')",
            "REPLACE INTO bag VALUES (1, 1, 'z'), (9, 9, 'new')",
            "DELETE FROM bag WHERE hero_id = 1",
            "UPDATE hero h JOIN bag b ON b.hero_id = h.id SET h.power = 7, b.item = 'q' WHERE h.id = 2",
        ] {
            let before = (snapshot("hero").await, snapshot("bag").await);
            let id = write(sql).await.unwrap_or_else(|| panic!("no undo id: {sql}"));
            assert_ne!((snapshot("hero").await, snapshot("bag").await), before, "{sql}");
            let outcome = take_back(id.clone()).await.unwrap_or_else(|error| panic!("{sql}: {error}"));
            assert_eq!((snapshot("hero").await, snapshot("bag").await), before, "{sql}");
            assert!(write_check::describe(&outcome)["changes"].as_array().is_some());
            assert_eq!(take_back(id).await.unwrap_err(), "这次修改已经撤销过");
        }
        let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE status = 'pending'")
            .fetch_one(&store)
            .await
            .unwrap();
        assert_eq!(pending, 0);

        // One row changed since: the other two stay as the write left them.
        let id = write("UPDATE hero SET power = 5 WHERE id <= 3").await.unwrap();
        run("UPDATE hero SET power = 6 WHERE id = 2").await;
        let left = snapshot("hero").await;
        let error = take_back(id).await.unwrap_err();
        assert!(error.contains("有 1 行") && error.contains("主键 2"), "{error}");
        assert_eq!(snapshot("hero").await, left);

        // A row put back under a deleted key is not replaced.
        let id = write("DELETE FROM bag WHERE hero_id = 2").await.unwrap();
        run("INSERT INTO bag VALUES (2, 1, 'later')").await;
        assert!(take_back(id).await.unwrap_err().contains("有 1 行"));

        let id = write("UPDATE bag SET item = 't' WHERE hero_id = 1").await.unwrap();
        run("CREATE TRIGGER bag_log AFTER UPDATE ON bag FOR EACH ROW SET @x = 1").await;
        assert!(take_back(id).await.unwrap_err().contains("触发器"));
        sqlx::query(&format!("DROP DATABASE `{database}`")).execute(&server).await.unwrap();
    }
}
