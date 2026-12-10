//! MySQL requires the full column definition even to change just its comment.
//! Use the server's own DDL, which includes attributes absent from the designer.

use std::collections::HashMap;

use sha2::{Digest, Sha256};
use sqlx::{pool::PoolConnection, MySql, MySqlPool};

use crate::agent::write_audit::{tokenize_mysql, SqlTokenKind};
use crate::types::{
    ColumnDesignMeta, SchemaCommentEdit, TableDesignEdit, TableDesignMeta, TableDesignPreview,
};
use crate::{db, ddl, sync, table_design_validation};

const DEFINITION_ERROR: &str = "Cannot preserve the original MySQL column definition";
pub(crate) const MISSING_COLUMN: &str = "schema-comment:missing-column";
const STALE_COMMENT: &str = "schema-comment:stale";

/// Extract only column clauses. Splitting lines or commas would split defaults,
/// enum values and comments. Slice to the delimiter to retain versioned options
/// (for example /*!80023 INVISIBLE */), which are trivia to the tokenizer.
fn column_definitions(create: &str) -> Result<HashMap<&str, &str>, String> {
    let tokens = tokenize_mysql(create).map_err(|_| DEFINITION_ERROR)?.tokens;
    if !matches!(tokens.as_slice(), [a, b, ..] if
        matches!(&a.kind, SqlTokenKind::Word(w) if w.eq_ignore_ascii_case("CREATE")) &&
        matches!(&b.kind, SqlTokenKind::Word(w) if w.eq_ignore_ascii_case("TABLE")))
    {
        return Err(DEFINITION_ERROR.into());
    }
    let open = tokens
        .iter()
        .position(|t| t.kind == SqlTokenKind::Punct('('))
        .ok_or(DEFINITION_ERROR)?;
    let mut first = open + 1;
    let mut depth = 1;
    let mut definitions = HashMap::new();
    for (index, token) in tokens.iter().enumerate().skip(first) {
        match token.kind {
            SqlTokenKind::Punct(',' | ')') if depth == 1 => {
                let name = &tokens[first];
                if let SqlTokenKind::QuotedIdent(_) = &name.kind {
                    definitions.insert(
                        &create[name.start..name.end],
                        create[name.end..token.start].trim(),
                    );
                }
                if token.kind == SqlTokenKind::Punct(')') {
                    return Ok(definitions);
                }
                first = index + 1;
            }
            SqlTokenKind::Punct('(') => depth += 1,
            SqlTokenKind::Punct(')') => depth -= 1,
            _ => {}
        }
    }
    Err(DEFINITION_ERROR.into())
}

pub(crate) fn replace_comment(definition: &str, comment: &str) -> Result<String, String> {
    let literal = ddl::sql_string(comment);
    let tokens = tokenize_mysql(definition)
        .map_err(|_| DEFINITION_ERROR)?
        .tokens;
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            SqlTokenKind::Punct('(') => depth += 1,
            SqlTokenKind::Punct(')') => depth -= 1,
            SqlTokenKind::Word(w) if depth == 0 && w.eq_ignore_ascii_case("COMMENT") => {
                let value = tokens.get(index + 1).ok_or(DEFINITION_ERROR)?;
                if !matches!(value.kind, SqlTokenKind::StringLit { .. }) {
                    return Err(DEFINITION_ERROR.into());
                }
                return Ok(format!(
                    "{}{}{}",
                    &definition[..value.start],
                    literal,
                    &definition[value.end..]
                ));
            }
            _ => {}
        }
    }
    Ok(format!("{definition} COMMENT {literal}"))
}

fn target_column<'a>(
    current: &'a TableDesignMeta,
    name: &str,
) -> Result<&'a ColumnDesignMeta, String> {
    current
        .columns
        .iter()
        .find(|c| c.column_name.eq_ignore_ascii_case(name))
        .ok_or_else(|| MISSING_COLUMN.into())
}

pub(crate) fn prepare_demo_edit(
    current: &mut TableDesignMeta,
    edit: &TableDesignEdit,
) -> Result<(), String> {
    if let TableDesignEdit::Comment(edit) = edit {
        if let Some(name) = &edit.column_name {
            let column = current
                .columns
                .iter_mut()
                .find(|c| c.column_name.eq_ignore_ascii_case(name))
                .ok_or(MISSING_COLUMN)?;
            if column.column_comment != edit.comment
                && column.column_comment == edit.expected_comment
            {
                column.live_definition = Some(ddl::column_definition_sql(
                    &ddl::current_as_draft(column),
                    column,
                )?);
            }
        }
    }
    Ok(())
}

/// Only load SHOW CREATE on a real edit of an existing column's comment. Each
/// apply re-reads it, so its actual attributes are bound to the preview signature.
pub(crate) async fn prepare_mysql_edit(
    pool: &MySqlPool,
    database: &str,
    table: &str,
    connection_id: &str,
    edit: &TableDesignEdit,
) -> Result<(TableDesignMeta, Option<PoolConnection<MySql>>), String> {
    let mut current = db::read_table_design(pool, database, table, connection_id).await?;
    let indices: Vec<usize> = match edit {
        TableDesignEdit::Comment(edit) => {
            let Some(name) = edit.column_name.as_ref() else {
                return Ok((current, None));
            };
            let index = current
                .columns
                .iter()
                .position(|col| col.column_name.eq_ignore_ascii_case(name))
                .ok_or(MISSING_COLUMN)?;
            let old = &current.columns[index].column_comment;
            if old == &edit.comment {
                return Ok((current, None));
            }
            if old != &edit.expected_comment {
                return Err(STALE_COMMENT.into());
            }
            vec![index]
        }
        TableDesignEdit::Design(draft) => {
            let lookup: HashMap<_, _> = current
                .columns
                .iter()
                .enumerate()
                .map(|(index, col)| (col.column_name.to_ascii_lowercase(), index))
                .collect();
            let mut indices = Vec::new();
            for column in &draft.columns {
                let Some(&index) = lookup.get(&column.original_name.to_ascii_lowercase()) else {
                    continue;
                };
                let old = &current.columns[index];
                if old.column_comment != column.comment
                    && !old.is_generated
                    && old.is_supported
                    && !ddl::column_attributes_changed(old, column)?
                {
                    indices.push(index);
                }
            }
            indices
        }
    };
    if indices.is_empty() {
        return Ok((current, None));
    }
    // SHOW CREATE and ALTER must agree on quote and backslash semantics.
    let mut connection = table_design_validation::ddl_connection(pool).await?;
    let sql = sync::show_create_table(
        &mut connection,
        &current.source.database,
        &current.table_name,
    )
    .await?;
    let definitions = column_definitions(&sql)?;
    for index in indices {
        let column = &mut current.columns[index];
        let key = format!("`{}`", db::escape_ident(&column.column_name));
        let definition = definitions
            .get(key.as_str())
            .filter(|d| !d.is_empty())
            .ok_or(DEFINITION_ERROR)?;
        column.live_definition = Some((*definition).to_string());
    }
    Ok((current, Some(connection)))
}

pub(crate) fn preview(
    current: &TableDesignMeta,
    edit: &SchemaCommentEdit,
) -> Result<TableDesignPreview, String> {
    let column = edit
        .column_name
        .as_deref()
        .map(|name| target_column(current, name))
        .transpose()?;
    let old = column.map_or(&current.table_comment, |c| &c.column_comment);
    let mut statements = Vec::new();
    let mut human_descriptions = Vec::new();
    if old != &edit.comment {
        if old != &edit.expected_comment {
            return Err(STALE_COMMENT.into());
        }
        let table = db::qualified_table(&current.source.database, &current.table_name);
        let clause = if let Some(column) = column {
            let definition = column.live_definition.as_deref().ok_or(DEFINITION_ERROR)?;
            human_descriptions.push(format!(
                "修改字段「{}」的备注：{} → {}",
                column.column_name, old, edit.comment
            ));
            format!(
                "MODIFY COLUMN `{}` {}",
                db::escape_ident(&column.column_name),
                replace_comment(definition, &edit.comment)?
            )
        } else {
            human_descriptions.push(format!("修改表备注：{} → {}", old, edit.comment));
            format!("COMMENT = {}", ddl::sql_string(&edit.comment))
        };
        statements.push(format!("ALTER TABLE {table} {clause}"));
    }
    let schema_signature = ddl::schema_signature(current);
    let original_definition = column.and_then(|col| col.live_definition.as_deref());
    let bytes = serde_json::to_vec(&(&schema_signature, original_definition, edit, &statements))
        .map_err(|e| e.to_string())?;
    let preview_signature = format!("comment:{:x}", Sha256::digest(bytes));
    Ok(TableDesignPreview {
        signature: preview_signature.clone(),
        preview_signature,
        source_signature: schema_signature.clone(),
        schema_signature,
        has_changes: !statements.is_empty(),
        statements,
        human_descriptions,
        conflicts: Vec::new(),
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ApplyTableDesignRequest;

    #[test]
    fn extracts_complete_column_clauses_and_replaces_only_the_comment_literal() {
        let original = "enum('COMMENT', 'a,b)', 'it''s', '行\n二') CHARACTER SET utf8mb4 COLLATE utf8mb4_bin DEFAULT 'COMMENT' COMMENT '旧,\n备注' /*!80023 INVISIBLE */";
        let create = format!("CREATE TABLE `sample` (`a``b` {original}, `value` text DEFAULT (concat('COMMENT', ',)')), KEY `by_value` (`value`(5))) ENGINE=InnoDB COMMENT='keep'");
        let defs = column_definitions(&create).unwrap();
        assert_eq!(defs.len(), 2);
        assert_eq!(defs["`a``b`"], original);
        assert_eq!(
            replace_comment(defs["`a``b`"], "书's\\path").unwrap(),
            original.replace("'旧,\n备注'", "'书''s\\\\path'")
        );
        assert_eq!(
            replace_comment(defs["`value`"], "新").unwrap(),
            "text DEFAULT (concat('COMMENT', ',)')) COMMENT '新'"
        );
        assert!(column_definitions("CREATE VIEW `sample` AS SELECT (1)").is_err());
        assert!(column_definitions("CREATE TABLE `sample` (`a` int").is_err());
    }

    async fn save(
        pool: &MySqlPool,
        database: &str,
        column: &str,
        before: &str,
        after: &str,
    ) -> Result<(), String> {
        let edit = TableDesignEdit::Comment(SchemaCommentEdit {
            column_name: Some(column.into()),
            expected_comment: before.into(),
            comment: after.into(),
        });
        let (first, _) = prepare_mysql_edit(pool, database, "sample", "fixture", &edit).await?;
        let preview = ddl::preview_edit(&first, &edit)?;
        let (current, session) =
            prepare_mysql_edit(pool, database, "sample", "fixture", &edit).await?;
        let request = ApplyTableDesignRequest {
            connection_id: "fixture".into(),
            database: database.into(),
            table_name: "sample".into(),
            draft: edit,
            preview_signature: Some(preview.preview_signature),
            schema_signature: Some(preview.schema_signature),
            source_signature: None,
        };
        let verified = ddl::verify_table_design_apply(&current, &request)?;
        assert_eq!(verified.statements.len(), 1);
        table_design_validation::execute_mysql_ddl_strict(pool, session, &verified.statements)
            .await?;
        let fresh = db::read_table_design(pool, database, "sample", "fixture").await?;
        assert_eq!(target_column(&fresh, column)?.column_comment, after);
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires DBSCOUT_TEST_MYSQL_URL pointing at an isolated MySQL 8.0.23+ fixture"]
    async fn mysql_comment_saves_round_trip_exact_definitions() {
        let url = std::env::var("DBSCOUT_TEST_MYSQL_URL").unwrap();
        let pool = sqlx::mysql::MySqlPoolOptions::new().max_connections(2)
            .after_connect(|conn, _| Box::pin(async move {
                sqlx::query("SET SESSION sql_mode = 'ANSI,NO_BACKSLASH_ESCAPES', SESSION sql_quote_show_create = 0")
                    .execute(conn).await?;
                Ok(())
            })).connect(&url).await.unwrap();
        let db = format!("comment_test_{}", uuid::Uuid::new_v4().simple());
        let table = db::qualified_table(&db, "sample");
        sqlx::query(&format!("CREATE DATABASE `{db}`"))
            .execute(&pool)
            .await
            .unwrap();
        let result: Result<(), String> = async {
            let create = format!("CREATE TABLE {table} (\
                `id` int unsigned NOT NULL AUTO_INCREMENT, \
                `formula` varchar(64) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL DEFAULT 'score(2)' COMMENT 'old', \
                `expr` text NOT NULL DEFAULT (concat('(',')')) COMMENT 'old', \
                `js` json DEFAULT (json_array(1,2)) COMMENT 'old', \
                `changed` timestamp(6) DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6) COMMENT 'old', \
                `secret` enum('COMMENT','a,b') INVISIBLE COMMENT 'old', \
                `computed` int GENERATED ALWAYS AS (char_length(`formula`)) STORED COMMENT 'old', \
                `raw``value` varchar(64) DEFAULT 'NULL' COMMENT 'old', \
                PRIMARY KEY (`id`), INDEX `by-formula` (`formula`(3))\
            ) COMMENT=' table note '");
            sqlx::query(&create).execute(&pool).await.map_err(|e| e.to_string())?;
            sqlx::query(&format!("INSERT INTO {table} () VALUES ()")).execute(&pool).await.map_err(|e| e.to_string())?;
            let original = sync::show_create_table(&mut *table_design_validation::ddl_connection(&pool).await?, &db, "sample").await?;
            for name in ["formula", "expr", "js", "changed", "secret", "computed", "raw`value", "id"] {
                let initial = if name == "id" { "" } else { "old" };
                let new = "地图战功 (x), 'quoted' \\path\n第二行";
                save(&pool, &db, name, initial, new).await?;
                save(&pool, &db, name, new, initial).await?;
                let restored = sync::show_create_table(&mut *table_design_validation::ddl_connection(&pool).await?, &db, "sample").await?;
                assert_eq!(original, restored, "definition drift after editing {name}");
            }
            let row = sqlx::query(&format!("SELECT `formula`, `expr`, CAST(`js` AS CHAR), `raw``value` FROM {table}"))
                .fetch_one(&pool).await.map_err(|e| e.to_string())?;
            for (index, expected) in ["score(2)", "()", "[1, 2]", "NULL"].iter().enumerate() {
                assert_eq!(crate::mysql_text::string(&row, index).unwrap(), *expected);
            }

            // Column collation is absent from the designer's metadata. Even so,
            // an intervening collation change must invalidate the signed SQL.
            let edit = TableDesignEdit::Comment(SchemaCommentEdit {
                column_name: Some("formula".into()), expected_comment: "old".into(), comment: "new".into(),
            });
            let (before, _) = prepare_mysql_edit(&pool, &db, "sample", "fixture", &edit).await?;
            let first = ddl::preview_edit(&before, &edit)?;
            sqlx::query(&format!("ALTER TABLE {table} MODIFY COLUMN `formula` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'score(2)' COMMENT 'old'"))
                .execute(&pool).await.map_err(|e| e.to_string())?;
            let (after, _) = prepare_mysql_edit(&pool, &db, "sample", "fixture", &edit).await?;
            let request = ApplyTableDesignRequest {
                connection_id: "fixture".into(), database: db.clone(), table_name: "sample".into(), draft: edit,
                preview_signature: Some(first.preview_signature), schema_signature: Some(first.schema_signature), source_signature: None,
            };
            assert!(ddl::verify_table_design_apply(&after, &request).unwrap_err().contains("signature mismatch"));
            Ok(())
        }.await;
        sqlx::query(&format!("DROP DATABASE `{db}`"))
            .execute(&pool)
            .await
            .unwrap();
        result.unwrap();
    }
}
