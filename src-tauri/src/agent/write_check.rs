//! Reconciles an AI write with what its author expected.
//!
//! A preview runs the statement in a transaction and always undoes it. The real
//! write states the number of rows it expects; any other number undoes it. Both
//! promises need tables whose changes can be undone, so that is checked first.

use serde_json::{json, Value};
use sqlx::{MySql, MySqlPool, Transaction};

use super::write_audit::{self, WriteExecutionOutcome};
use crate::audit::{AuditEntry, PendingAudit};
use crate::mysql_text;

const SAMPLE_ROWS: usize = 20;
const SAMPLE_TEXT_CHARS: usize = 300;

/// `None` (absent or null) leaves the write unchecked.
pub fn expected_rows(args: &Value) -> Result<Option<u64>, String> {
    match args.get("expectedRows") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| "expectedRows 必须是不小于 0 的整数".into()),
    }
}

/// Hands the transaction back only when the count is the expected one.
pub async fn undo_unless_expected<'a>(
    tx: Transaction<'a, MySql>,
    expected: Option<u64>,
    affected: u64,
) -> Result<Transaction<'a, MySql>, String> {
    let Some(message) = expected.and_then(|expected| mismatch(expected, affected)) else {
        return Ok(tx);
    };
    tx.rollback()
        .await
        .map_err(|error| format!("行数与预计不符，撤销时连接中断，请核对数据: {error}"))?;
    Err(message)
}

fn mismatch(expected: u64, affected: u64) -> Option<String> {
    (expected != affected).then(|| {
        format!(
            "预计影响 {expected} 行，实际会影响 {affected} 行，已自动撤销，数据没有改动。\
             请用 preview_write_query 核对条件和受影响的行，并重新向用户确认"
        )
    })
}

/// Why this statement could not be undone, if so.
pub async fn cannot_undo(
    pool: &MySqlPool,
    database: &str,
    sql: &str,
) -> Result<Option<String>, String> {
    let targets = write_audit::parse_dml_target_tables(database, sql);
    if targets.is_empty() {
        return Ok(Some("无法识别要修改的表".into()));
    }
    for (schema, table) in targets {
        if let Some(reason) = table_cannot_undo(pool, &schema, &table).await? {
            return Ok(Some(reason));
        }
    }
    Ok(None)
}

pub async fn table_cannot_undo(
    pool: &MySqlPool,
    schema: &str,
    table: &str,
) -> Result<Option<String>, String> {
    let row = sqlx::query(
        "SELECT e.TRANSACTIONS AS transactional FROM information_schema.TABLES t \
         LEFT JOIN information_schema.ENGINES e ON e.ENGINE = t.ENGINE \
         WHERE t.TABLE_SCHEMA = ? AND t.TABLE_NAME = ?",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(|error| format!("读取表信息失败: {error}"))?
    .ok_or_else(|| format!("找不到表 {schema}.{table}"))?;
    let transactional = mysql_text::optional_string(&row, "transactional")
        .map_err(|error| format!("读取表信息失败: {error}"))?;
    let transactional = transactional.is_some_and(|value| value.eq_ignore_ascii_case("YES"));
    Ok((!transactional).then(|| format!("{schema}.{table} 是视图，或所用存储引擎不支持撤销")))
}

/// The rows a write touched, for a person to compare before and after.
pub fn describe(outcome: &WriteExecutionOutcome) -> Value {
    let rows = outcome.table_batches.iter().flat_map(|batch| {
        batch.pendings.iter().map(|change: &PendingAudit| ChangedRow {
            table: &batch.table_name,
            operation: change.operation,
            column: &change.column_name,
            before: &change.old_value,
            after: &change.new_value,
            identity: &change.row_identity,
        })
    });
    // An UPDATE also counts matched rows that already held the new value.
    let mut value = describe_rows(rows);
    value["affectedRows"] = json!(outcome.affected_rows);
    value["auditMode"] = json!(outcome.mode.as_str());
    if let Some(note) = &outcome.note {
        value["auditNote"] = json!(note);
    }
    value
}

/// The same for a write read back from the audit store.
pub fn describe_entries(entries: &[AuditEntry]) -> Value {
    describe_rows(entries.iter().map(|entry| ChangedRow {
        table: &entry.table_name,
        operation: &entry.operation,
        column: &entry.column_name,
        before: &entry.old_value,
        after: &entry.new_value,
        identity: &entry.row_identity,
    }))
}

struct ChangedRow<'a> {
    table: &'a str,
    operation: &'a str,
    column: &'a Option<String>,
    before: &'a Option<String>,
    after: &'a Option<String>,
    identity: &'a Option<Value>,
}

fn describe_rows<'a>(rows: impl Iterator<Item = ChangedRow<'a>>) -> Value {
    let mut total = 0;
    let mut changes = Vec::new();
    // Statements recorded without row detail have no row to show.
    for row in rows.filter(|row| row.identity.is_some()) {
        total += 1;
        if changes.len() < SAMPLE_ROWS {
            changes.push(describe_row(&row));
        }
    }
    if total == 0 {
        return json!({});
    }
    json!({ "changedRows": total, "changesTruncated": total > changes.len(), "changes": changes })
}

fn describe_row(change: &ChangedRow) -> Value {
    let side = |text: &Option<String>| match (change.column, text) {
        // A single changed field is recorded as its bare value.
        (Some(column), value) => json!({ column.as_str(): value.as_deref().map(shorten) }),
        (None, Some(row)) => serde_json::from_str::<Value>(row)
            .map(shorten_fields)
            .unwrap_or_else(|_| json!(shorten(row))),
        (None, None) => Value::Null,
    };
    let mut value = json!({
        "operation": change.operation,
        "table": change.table,
        "row": change.identity,
    });
    if change.operation != "INSERT" {
        value["before"] = side(change.before);
    }
    if change.operation != "DELETE" {
        value["after"] = side(change.after);
    }
    value
}

fn shorten(text: &str) -> String {
    match text.char_indices().nth(SAMPLE_TEXT_CHARS) {
        Some((end, _)) => format!("{}…（共 {} 字）", &text[..end], text.chars().count()),
        None => text.to_string(),
    }
}

fn shorten_fields(mut row: Value) -> Value {
    for cell in row.as_object_mut().into_iter().flat_map(|row| row.values_mut()) {
        if let Value::String(text) = cell {
            *text = shorten(text);
        }
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::write_audit::{execute_and_capture_write, validate_single_dml};

    #[test]
    fn expected_rows_accepts_only_a_count_or_an_explicit_absence() {
        assert_eq!(expected_rows(&json!({})), Ok(None));
        assert_eq!(expected_rows(&json!({ "expectedRows": null })), Ok(None));
        assert_eq!(expected_rows(&json!({ "expectedRows": 0 })), Ok(Some(0)));
        for value in [json!("3"), json!(-1), json!(1.5), json!(true)] {
            assert!(expected_rows(&json!({ "expectedRows": value })).is_err());
        }
    }

    #[test]
    fn only_a_different_count_is_a_mismatch() {
        assert_eq!(mismatch(12, 12), None);
        let message = mismatch(12, 340).unwrap();
        assert!(message.contains("12 行") && message.contains("340 行"));
    }

    #[test]
    fn long_texts_are_cut_with_their_length() {
        assert_eq!(shorten("抽卡"), "抽卡");
        let cut = shorten(&"卡".repeat(301));
        assert!(cut.starts_with(&"卡".repeat(300)) && cut.ends_with("（共 301 字）"));
    }

    #[tokio::test]
    #[ignore = "requires DBSCOUT_TEST_MYSQL_URL pointing at an isolated MySQL fixture"]
    async fn mysql_previews_show_changes_and_leave_no_trace() {
        let url = std::env::var("DBSCOUT_TEST_MYSQL_URL").unwrap();
        let pool = MySqlPool::connect(&url).await.unwrap();
        let database = format!("write_check_{}", uuid::Uuid::new_v4().simple());
        let run = |sql: String| {
            let pool = pool.clone();
            async move { sqlx::query(&sql).execute(&pool).await.unwrap() }
        };
        run(format!("CREATE DATABASE `{database}`")).await;
        run(format!("CREATE TABLE `{database}`.hero (id int PRIMARY KEY, name varchar(20), level int) ENGINE=InnoDB")).await;
        run(format!("CREATE TABLE `{database}`.old_log (id int PRIMARY KEY) ENGINE=MyISAM")).await;
        run(format!("CREATE VIEW `{database}`.hero_view AS SELECT * FROM `{database}`.hero")).await;
        run(format!("INSERT INTO `{database}`.hero VALUES (1,'甲',1),(2,'乙',5),(3,'丙',NULL)")).await;

        for (sql, affected, changed, first) in [
            (
                "UPDATE hero SET level = 5 WHERE id <= 2",
                2,
                1,
                json!({ "operation": "UPDATE", "table": "hero", "row": { "id": "1" }, "before": { "level": "1" }, "after": { "level": "5" } }),
            ),
            (
                "DELETE FROM hero WHERE id = 3",
                1,
                1,
                json!({ "operation": "DELETE", "table": "hero", "row": { "id": "3" }, "before": { "id": "3", "name": "丙", "level": null } }),
            ),
            (
                "INSERT INTO hero VALUES (4,'丁',9)",
                1,
                1,
                json!({ "operation": "INSERT", "table": "hero", "row": { "id": "4" }, "after": { "id": "4", "name": "丁", "level": "9" } }),
            ),
        ] {
            assert_eq!(cannot_undo(&pool, &database, sql).await, Ok(None));
            // The bridge's pools select the database; this one names it.
            let sql = sql.replace("hero ", &format!("`{database}`.hero "));
            let validated = validate_single_dml(&sql).unwrap();
            let mut tx = pool.begin().await.unwrap();
            let outcome = execute_and_capture_write(&pool, &mut tx, &database, &sql, &validated)
                .await
                .unwrap();
            tx.rollback().await.unwrap();
            let value = describe(&outcome);
            assert_eq!(value["affectedRows"], affected, "{sql}");
            assert_eq!(value["changedRows"], changed, "{sql}");
            assert_eq!(value["changes"][0], first, "{sql}");
        }
        let left: String = sqlx::query_scalar(&format!(
            "SELECT GROUP_CONCAT(CONCAT_WS(':', id, name, level) ORDER BY id) FROM `{database}`.hero"
        ))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(left, "1:甲:1,2:乙:5,3:丙");

        let sql = format!("DELETE FROM `{database}`.hero WHERE id <= 2");
        for (expected, rows_left) in [(Some(1), 3), (Some(2), 1)] {
            let validated = validate_single_dml(&sql).unwrap();
            let mut tx = pool.begin().await.unwrap();
            let outcome = execute_and_capture_write(&pool, &mut tx, &database, &sql, &validated)
                .await
                .unwrap();
            match undo_unless_expected(tx, expected, outcome.affected_rows).await {
                Ok(tx) => tx.commit().await.unwrap(),
                Err(message) => assert!(message.contains("实际会影响 2 行")),
            }
            let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{database}`.hero"))
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(count, rows_left, "expected {expected:?}");
        }

        for sql in ["DELETE FROM old_log", "UPDATE hero_view SET level = 1"] {
            assert!(cannot_undo(&pool, &database, sql).await.unwrap().is_some(), "{sql}");
        }
        assert!(cannot_undo(&pool, &database, "DELETE FROM missing").await.is_err());
        run(format!("DROP DATABASE `{database}`")).await;
    }
}
