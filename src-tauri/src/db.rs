use std::{collections::HashMap, str::FromStr, time::Duration};

use reqwest::Url;
use sqlx::{
    mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlRow},
    MySqlPool, Row,
};

use crate::mysql_column_types::supports_table_design;
use crate::mysql_text;
use crate::natural_sort;
use crate::perf::{
    PerfContext, PerfEventDetails, PerfOutcome, PerfPhase, PerfStage, PerformanceRecorder,
};
use crate::types::*;

const MYSQL_POOL_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);

pub fn escape_ident(value: &str) -> String {
    value.replace('`', "``")
}

fn escape_sql_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "''")
}

pub fn qualified_table(database: &str, table_name: &str) -> String {
    format!(
        "`{}`.`{}`",
        escape_ident(database.trim()),
        escape_ident(table_name)
    )
}

fn table_ref_sql(database: Option<&str>, table_name: &str) -> String {
    if let Some(database) = database.filter(|value| !value.trim().is_empty()) {
        qualified_table(database, table_name)
    } else {
        format!("`{}`", escape_ident(table_name))
    }
}

fn normalized_column_data_type(column: &ColumnMeta) -> String {
    column
        .data_type
        .as_deref()
        .unwrap_or(&column.column_type)
        .trim()
        .to_ascii_lowercase()
        .split(|ch: char| ch == '(' || ch.is_whitespace())
        .find(|part| !part.is_empty())
        .unwrap_or_default()
        .to_string()
}

fn is_value_searchable_column(column: &ColumnMeta) -> bool {
    if column.column_name.trim().is_empty() {
        return false;
    }
    !matches!(
        normalized_column_data_type(column).as_str(),
        "binary"
            | "varbinary"
            | "bit"
            | "tinyblob"
            | "blob"
            | "mediumblob"
            | "longblob"
            | "geometry"
            | "point"
            | "linestring"
            | "polygon"
            | "multipoint"
            | "multilinestring"
            | "multipolygon"
            | "geometrycollection"
            | "vector"
    )
}

pub fn normalize_page_request(request: &TablePageRequest) -> (u32, u32) {
    let page = request.page.unwrap_or(1).max(1);
    let page_size = request.page_size.unwrap_or(100).clamp(1, 10000);
    (page, page_size)
}

pub fn normalize_page_offset(request: &TablePageRequest, page: u32, page_size: u32) -> u64 {
    request
        .offset
        .unwrap_or_else(|| (page.saturating_sub(1) as u64).saturating_mul(page_size as u64))
}

pub fn count_metadata_without_total(
    row_count: usize,
    page_size: u32,
    offset: u64,
) -> (u64, bool, bool) {
    let has_more = row_count as u32 >= page_size;
    let total_rows = offset.saturating_add(row_count as u64);
    (total_rows, false, has_more)
}

pub fn primary_keys(table: &TableMeta) -> Vec<String> {
    table
        .columns
        .iter()
        .filter(|column| column.is_primary_key)
        .map(|column| column.column_name.clone())
        .collect()
}

pub fn build_filter_sql(
    columns: &[ColumnMeta],
    request: &TablePageRequest,
) -> (String, Vec<String>) {
    let Some(filter) = request.filter.as_ref() else {
        return (String::new(), Vec::new());
    };
    let clauses = [
        query_filter_clause(columns, filter),
        crate::config_relations::filter::sql_clause(columns, filter.relation.as_ref()),
        column_filters_clause(columns, &filter.column_filters),
    ];
    let mut predicates = Vec::new();
    let mut binds = Vec::new();
    for (sql, values) in clauses.into_iter().flatten() {
        predicates.push(sql);
        binds.extend(values);
    }
    if predicates.is_empty() {
        return (String::new(), Vec::new());
    }
    (format!(" WHERE {}", predicates.join(" AND ")), binds)
}

fn is_numeric_column(column: &ColumnMeta) -> bool {
    matches!(
        normalized_column_data_type(column).as_str(),
        "tinyint"
            | "smallint"
            | "mediumint"
            | "int"
            | "integer"
            | "bigint"
            | "decimal"
            | "numeric"
            | "float"
            | "double"
            | "real"
            | "year"
    )
}

fn is_plain_decimal(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let start = if bytes[0] == b'-' || bytes[0] == b'+' { 1 } else { 0 };
    if start >= bytes.len() {
        return false;
    }
    let mut saw_digit = false;
    let mut saw_dot = false;
    for &b in &bytes[start..] {
        if b.is_ascii_digit() {
            saw_digit = true;
        } else if b == b'.' && !saw_dot {
            saw_dot = true;
        } else {
            return false;
        }
    }
    saw_digit
}

pub fn escape_like_prefix(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("{escaped}%")
}

pub fn column_filters_clause(
    columns: &[ColumnMeta],
    filters: &[ColumnFilter],
) -> Option<(String, Vec<String>)> {
    if filters.is_empty() {
        return None;
    }
    let mut predicates = Vec::new();
    let mut binds = Vec::new();

    for cf in filters {
        if cf.is_empty() {
            continue;
        }
        let target = cf.column.trim();
        let Some(column) = columns
            .iter()
            .find(|col| col.column_name.eq_ignore_ascii_case(target))
        else {
            continue;
        };
        let col_ident = format!("`{}`", escape_ident(&column.column_name));
        let mut col_parts = Vec::new();

        if !cf.values.is_empty() || cf.include_null {
            let mut val_parts = Vec::new();
            if !cf.values.is_empty() {
                let placeholders = vec!["?"; cf.values.len()].join(", ");
                val_parts.push(format!("CAST({col_ident} AS CHAR) IN ({placeholders})"));
                binds.extend(cf.values.iter().cloned());
            }
            if cf.include_null {
                val_parts.push(format!("{col_ident} IS NULL"));
            }
            if val_parts.len() == 1 {
                col_parts.push(val_parts.remove(0));
            } else {
                col_parts.push(format!("({})", val_parts.join(" OR ")));
            }
        }

        let op = cf.operator.trim();
        match op {
            "eq" if !cf.value.is_empty() => {
                col_parts.push(format!("CAST({col_ident} AS CHAR) = ?"));
                binds.push(cf.value.clone());
            }
            "neq" if !cf.value.is_empty() => {
                col_parts.push(format!("({col_ident} IS NULL OR CAST({col_ident} AS CHAR) <> ?)"));
                binds.push(cf.value.clone());
            }
            "contains" if !cf.value.is_empty() => {
                col_parts.push(format!(
                    "LOWER(CAST({col_ident} AS CHAR)) LIKE ? ESCAPE '\\\\'"
                ));
                binds.push(escape_like_pattern(&cf.value.to_lowercase()));
            }
            "notContains" if !cf.value.is_empty() => {
                col_parts.push(format!(
                    "({col_ident} IS NULL OR LOWER(CAST({col_ident} AS CHAR)) NOT LIKE ? ESCAPE '\\\\')"
                ));
                binds.push(escape_like_pattern(&cf.value.to_lowercase()));
            }
            "startsWith" if !cf.value.is_empty() => {
                col_parts.push(format!(
                    "LOWER(CAST({col_ident} AS CHAR)) LIKE ? ESCAPE '\\\\'"
                ));
                binds.push(escape_like_prefix(&cf.value.to_lowercase()));
            }
            "gt" | "gte" | "lt" | "lte" if !cf.value.is_empty() => {
                let sql_op = match op {
                    "gt" => ">",
                    "gte" => ">=",
                    "lt" => "<",
                    _ => "<=",
                };
                let trimmed = cf.value.trim();
                if is_numeric_column(column) && is_plain_decimal(trimmed) {
                    col_parts.push(format!(
                        "({col_ident} IS NOT NULL AND {col_ident} {sql_op} CAST(? AS DECIMAL(65, 10)))"
                    ));
                    binds.push(trimmed.to_string());
                } else if is_numeric_column(column) && trimmed.parse::<f64>().is_ok() {
                    col_parts.push(format!(
                        "({col_ident} IS NOT NULL AND ({col_ident} + 0) {sql_op} (? + 0))"
                    ));
                    binds.push(trimmed.to_string());
                } else {
                    col_parts.push(format!(
                        "({col_ident} IS NOT NULL AND CAST({col_ident} AS CHAR) {sql_op} ?)"
                    ));
                    binds.push(cf.value.clone());
                }
            }
            "isEmpty" => {
                col_parts.push(format!(
                    "({col_ident} IS NULL OR CAST({col_ident} AS CHAR) = '')"
                ));
            }
            "isNotEmpty" => {
                col_parts.push(format!(
                    "({col_ident} IS NOT NULL AND CAST({col_ident} AS CHAR) <> '')"
                ));
            }
            _ => {}
        }

        if col_parts.len() == 1 {
            predicates.push(col_parts.remove(0));
        } else if !col_parts.is_empty() {
            predicates.push(format!("({})", col_parts.join(" AND ")));
        }
    }

    if predicates.is_empty() {
        None
    } else {
        Some((format!("({})", predicates.join(" AND ")), binds))
    }
}

pub async fn read_column_distinct_values(
    pool: &MySqlPool,
    database: &str,
    table: &TableMeta,
    column_name: &str,
    search: Option<&str>,
    limit: u32,
    base_filter: Option<&TablePageFilter>,
) -> Result<ColumnDistinctValuesResult, String> {
    let target = column_name.trim();
    let column = table
        .columns
        .iter()
        .find(|col| col.column_name.eq_ignore_ascii_case(target))
        .ok_or_else(|| format!("列「{target}」不存在"))?;

    let col_ident = format!("`{}`", escape_ident(&column.column_name));
    let safe_limit = limit.clamp(1, 500) as usize;
    let fetch_limit = (safe_limit + 1) as i64;

    // 保留其它列筛选 / 搜索 / 关联筛选，但排除本列自身的筛选条件（Excel 自动筛选语义）。
    let scoped_filter = base_filter.map(|f| {
        let mut cloned = f.clone();
        cloned
            .column_filters
            .retain(|cf| !cf.column.eq_ignore_ascii_case(&column.column_name));
        cloned
    });
    let page_request = TablePageRequest {
        page: None,
        page_size: None,
        offset: None,
        include_total: None,
        filter: scoped_filter,
        sort: None,
    };
    let (mut where_sql, mut binds) = build_filter_sql(&table.columns, &page_request);
    if let Some(keyword) = search.map(str::trim).filter(|s| !s.is_empty()) {
        let clause = format!("LOWER(CAST({col_ident} AS CHAR)) LIKE ? ESCAPE '\\\\'");
        if where_sql.is_empty() {
            where_sql = format!(" WHERE {clause}");
        } else {
            where_sql.push_str(" AND ");
            where_sql.push_str(&clause);
        }
        binds.push(escape_like_pattern(&keyword.to_lowercase()));
    }

    let sql = format!(
        "SELECT /*+ MAX_EXECUTION_TIME(5000) */ \
         CAST({col_ident} AS CHAR) AS `val`, COUNT(*) AS `cnt` \
         FROM {}{where_sql} \
         GROUP BY CAST({col_ident} AS CHAR) \
         ORDER BY COUNT(*) DESC, CAST({col_ident} AS CHAR) ASC \
         LIMIT ?",
        qualified_table(database, &table.table_name),
    );
    let mut statement = sqlx::query(&sql);
    for bind in &binds {
        statement = statement.bind(bind);
    }
    statement = statement.bind(fetch_limit);

    let raw_rows = statement
        .fetch_all(pool)
        .await
        .map_err(|error| format!("读取列筛选值失败: {error}"))?;

    let truncated = raw_rows.len() > safe_limit;
    let mut values = raw_rows
        .into_iter()
        .take(safe_limit)
        .map(|row| {
            let value = mysql_text::optional_string(&row, "val").unwrap_or(None);
            let count = row
                .try_get::<i64, _>("cnt")
                .map(|v| v.max(0) as u64)
                .or_else(|_| row.try_get::<u64, _>("cnt"))
                .unwrap_or(0);
            ColumnDistinctValueItem { value, count }
        })
        .collect::<Vec<_>>();
    // 将空值置顶方便勾选，其余保持按频次降序。
    values.sort_by(|a, b| match (&a.value, &b.value) {
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        _ => std::cmp::Ordering::Equal,
    });

    Ok(ColumnDistinctValuesResult { values, truncated })
}

fn query_filter_clause(
    columns: &[ColumnMeta],
    filter: &TablePageFilter,
) -> Option<(String, Vec<String>)> {
    let query = filter.query.trim();
    if query.is_empty() {
        return None;
    }
    let requested = filter
        .columns
        .iter()
        .map(|value| value.to_lowercase())
        .collect::<Vec<_>>();
    let filter_columns = columns
        .iter()
        .filter(|column| {
            requested.is_empty() || requested.contains(&column.column_name.to_lowercase())
        })
        .collect::<Vec<_>>();
    if filter_columns.is_empty() {
        return None;
    }
    let exact = filter
        .mode
        .as_deref()
        .map(|value| value.eq_ignore_ascii_case("exact"))
        .unwrap_or(false);
    if exact {
        let sql = format!(
            "({})",
            filter_columns
                .iter()
                .map(|column| format!("CAST(`{}` AS CHAR) = ?", escape_ident(&column.column_name)))
                .collect::<Vec<_>>()
                .join(" OR ")
        );
        return Some((
            sql,
            filter_columns.iter().map(|_| query.to_string()).collect(),
        ));
    }

    let continuous = filter
        .mode
        .as_deref()
        .is_some_and(|value| value.eq_ignore_ascii_case("continuous"));
    let patterns = if continuous {
        vec![escape_like_pattern(&query.to_lowercase())]
    } else {
        fuzzy_search_patterns(query)
    };
    if patterns.is_empty() {
        return None;
    }
    let sql = format!(
        "({})",
        filter_columns
            .iter()
            .map(|column| {
                let column_name = escape_ident(&column.column_name);
                let column_predicates = patterns
                    .iter()
                    .map(|_| {
                        format!(
                            "LOWER(CAST(`{}` AS CHAR)) LIKE ? ESCAPE '\\\\'",
                            column_name
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" OR ");
                format!("({column_predicates})")
            })
            .collect::<Vec<_>>()
            .join(" OR ")
    );
    let binds = filter_columns
        .iter()
        .flat_map(|_| patterns.iter().cloned())
        .collect::<Vec<_>>();
    Some((sql, binds))
}

#[allow(dead_code)]
pub fn escape_like_pattern(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

#[allow(dead_code)]
pub fn escape_like_subsequence_pattern(value: &str) -> String {
    let parts = value
        .chars()
        .map(|ch| {
            ch.to_string()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        })
        .collect::<Vec<_>>();
    format!("%{}%", parts.join("%"))
}

#[allow(dead_code)]
pub fn value_search_pattern(query: &str) -> Option<String> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    Some(escape_like_pattern(query))
}

#[allow(dead_code)]
pub fn value_search_patterns(query: &str) -> Vec<String> {
    let normalized = query.trim().to_lowercase();
    let query = normalized.as_str();
    if query.is_empty() {
        return Vec::new();
    }
    vec![escape_like_pattern(query)]
}

pub fn value_search_preview(value: &str, query: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let value_chars = value.chars().collect::<Vec<_>>();
    if value_chars.len() <= max_chars {
        return value.to_string();
    }
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return value_chars.into_iter().take(max_chars).collect();
    }

    let mut normalized = String::new();
    let mut segments = Vec::new();
    for (original_index, ch) in value_chars.iter().enumerate() {
        for lowered in ch.to_lowercase() {
            let start = normalized.len();
            normalized.push(lowered);
            segments.push((start, normalized.len(), original_index));
        }
    }
    let Some(match_byte_start) = normalized.find(&needle) else {
        return value_chars.into_iter().take(max_chars).collect();
    };
    let match_byte_end = match_byte_start + needle.len();
    let match_start = segments
        .iter()
        .find(|(start, end, _)| *start <= match_byte_start && match_byte_start < *end)
        .map(|(_, _, original_index)| *original_index)
        .unwrap_or(0);
    let match_end = segments
        .iter()
        .filter(|(start, end, _)| *start < match_byte_end && match_byte_start < *end)
        .map(|(_, _, original_index)| original_index + 1)
        .max()
        .unwrap_or(match_start + 1);
    let window_len = max_chars
        .max(match_end.saturating_sub(match_start))
        .min(value_chars.len());
    let context_before = window_len.saturating_sub(match_end - match_start) / 2;
    let mut window_start = match_start.saturating_sub(context_before);
    if window_start + window_len < match_end {
        window_start = match_end - window_len;
    }
    window_start = window_start.min(value_chars.len() - window_len);
    value_chars[window_start..window_start + window_len]
        .iter()
        .collect()
}

fn fuzzy_search_patterns(query: &str) -> Vec<String> {
    let normalized = query.trim().to_lowercase();
    let query = normalized.as_str();
    if query.is_empty() {
        return Vec::new();
    }
    let contains = escape_like_pattern(query);
    let subsequence = escape_like_subsequence_pattern(query);
    if contains == subsequence {
        vec![contains]
    } else {
        vec![contains, subsequence]
    }
}

pub fn build_where(identity: &HashMap<String, String>) -> Result<(String, Vec<String>), String> {
    if identity.is_empty() {
        return Err("缺少行标识".into());
    }
    let mut keys = identity.keys().cloned().collect::<Vec<_>>();
    keys.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    Ok((
        keys.iter()
            .map(|key| format!("`{}` <=> ?", escape_ident(key)))
            .collect::<Vec<_>>()
            .join(" AND "),
        keys.iter()
            .map(|key| identity.get(key).cloned().unwrap_or_default())
            .collect(),
    ))
}

pub fn build_nullable_where(
    identity: &HashMap<String, Option<String>>,
) -> Result<(String, Vec<String>), String> {
    if identity.is_empty() {
        return Err("缺少行标识".into());
    }
    let mut keys = identity.keys().cloned().collect::<Vec<_>>();
    keys.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    let mut binds = Vec::new();
    let clauses = keys
        .iter()
        .map(
            |key| match identity.get(key).and_then(|value| value.as_ref()) {
                Some(value) => {
                    binds.push(value.clone());
                    format!("`{}` <=> ?", escape_ident(key))
                }
                None => format!("`{}` IS NULL", escape_ident(key)),
            },
        )
        .collect::<Vec<_>>();
    Ok((clauses.join(" AND "), binds))
}

#[allow(dead_code)]
pub fn build_value_search_sql(table: &TableMeta) -> Result<(String, usize), String> {
    if !table.columns.is_empty() {
        return build_value_search_sql_for_database(table, None);
    }

    let columns = table
        .columns
        .iter()
        .filter(|column| !column.column_name.trim().is_empty())
        .collect::<Vec<_>>();
    if columns.is_empty() {
        return Err("没有可搜索字段".into());
    }

    let select_sql = columns
        .iter()
        .map(|column| {
            format!(
                "CAST(`{}` AS CHAR) AS `{}`",
                escape_ident(&column.column_name),
                escape_ident(&column.column_name)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let where_sql = columns
        .iter()
        .map(|column| {
            format!(
                "CAST(`{}` AS CHAR) LIKE ? ESCAPE '\\\\'",
                escape_ident(&column.column_name)
            )
        })
        .collect::<Vec<_>>()
        .join(" OR ");
    let sql = format!(
        "SELECT {} FROM `{}` WHERE ({}) LIMIT 1",
        select_sql,
        escape_ident(&table.table_name),
        where_sql
    );
    Ok((sql, columns.len()))
}

pub fn build_value_search_sql_for_database(
    table: &TableMeta,
    database: Option<&str>,
) -> Result<(String, usize), String> {
    let columns = table
        .columns
        .iter()
        .filter(|column| is_value_searchable_column(column))
        .collect::<Vec<_>>();
    if columns.is_empty() {
        return Err("no searchable column".into());
    }

    let table_ref = table_ref_sql(database, &table.table_name);
    let sql = columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let column_name = escape_ident(&column.column_name);
            format!(
                "SELECT matched_column, preview_value FROM (SELECT '{}' AS matched_column, CAST(`{}` AS CHAR) AS preview_value FROM {} WHERE LOWER(CAST(`{}` AS CHAR)) LIKE ? ESCAPE '\\\\' LIMIT 1) AS `_value_hit_{}`",
                escape_sql_string(&column.column_name),
                column_name,
                table_ref,
                column_name,
                index
            )
        })
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    Ok((sql, columns.len()))
}

#[allow(dead_code)]
pub fn build_value_search_column_sql(
    table: &TableMeta,
    column: &ColumnMeta,
) -> Result<String, String> {
    if column.column_name.trim().is_empty() {
        return Err("no searchable column".into());
    }
    let column_name = escape_ident(&column.column_name);
    Ok(format!(
        "SELECT CAST(`{}` AS CHAR) AS preview_value FROM `{}` WHERE CAST(`{}` AS CHAR) LIKE ? ESCAPE '\\\\' LIMIT 1",
        column_name,
        escape_ident(&table.table_name),
        column_name
    ))
}

#[allow(dead_code)]
pub async fn search_value_matches(
    pool: &MySqlPool,
    table: &TableMeta,
    query: &str,
) -> Result<Vec<SearchValueItem>, String> {
    if !table.columns.is_empty() {
        return search_value_matches_in_database(pool, None, table, query).await;
    }

    let patterns = value_search_patterns(query);
    if patterns.is_empty() {
        return Ok(Vec::new());
    }

    let mut results = Vec::new();
    for pattern in patterns {
        for column in &table.columns {
            if results
                .iter()
                .any(|item: &SearchValueItem| item.column_name == column.column_name)
            {
                continue;
            }
            let sql = match build_value_search_column_sql(table, column) {
                Ok(value) => value,
                Err(_) => continue,
            };
            let row = sqlx::query(&sql)
                .bind(&pattern)
                .fetch_optional(pool)
                .await
                .map_err(|error| format!("搜索值失败: {error}"))?;
            let Some(row) = row else {
                continue;
            };
            let value = mysql_text::optional_string(&row, "preview_value")
                .unwrap_or(None)
                .unwrap_or_default();
            results.push(SearchValueItem {
                table_name: table.table_name.clone(),
                table_comment: table.table_comment.clone(),
                column_name: column.column_name.clone(),
                preview_value: value_search_preview(&value, query, 80),
                row_identity: None,
            });
        }
    }
    Ok(results)
}

pub async fn search_value_matches_in_database(
    pool: &MySqlPool,
    database: Option<&str>,
    table: &TableMeta,
    query: &str,
) -> Result<Vec<SearchValueItem>, String> {
    let patterns = value_search_patterns(query);
    if patterns.is_empty() {
        return Ok(Vec::new());
    }

    let mut results = Vec::new();
    let (sql, bind_count) = match build_value_search_sql_for_database(table, database) {
        Ok(value) => value,
        Err(_) => return Ok(Vec::new()),
    };
    for pattern in patterns {
        let mut statement = sqlx::query(&sql);
        for _ in 0..bind_count {
            statement = statement.bind(&pattern);
        }
        let rows = statement
            .fetch_all(pool)
            .await
            .map_err(|error| format!("搜索值失败: {error}"))?;
        for row in rows {
            let column_name = mysql_text::string(&row, "matched_column").unwrap_or_default();
            if column_name.is_empty()
                || results
                    .iter()
                    .any(|item: &SearchValueItem| item.column_name == column_name)
            {
                continue;
            }
            let value = mysql_text::optional_string(&row, "preview_value")
                .unwrap_or(None)
                .unwrap_or_default();
            results.push(SearchValueItem {
                table_name: table.table_name.clone(),
                table_comment: table.table_comment.clone(),
                column_name,
                preview_value: value_search_preview(&value, query, 80),
                row_identity: None,
            });
        }
    }
    Ok(results)
}

#[allow(dead_code)]
pub async fn search_first_value_match(
    pool: &MySqlPool,
    table: &TableMeta,
    query: &str,
) -> Result<Option<SearchValueItem>, String> {
    Ok(search_value_matches(pool, table, query)
        .await?
        .into_iter()
        .next())
}

pub fn friendly_mysql_connect_error(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    if lower.contains("access denied") || lower.contains("authentication") {
        return "认证失败：用户名或密码错误".into();
    }
    if lower.contains("host") && lower.contains("not allowed") {
        return "权限不足：该用户不允许从此主机连接".into();
    }
    if lower.contains("unknown database") {
        return "数据库不存在：请检查数据库名称".into();
    }
    if lower.contains("connection refused")
        || lower.contains("actively refused")
        || lower.contains("failed to connect")
    {
        return "无法连接到服务器：请检查主机和端口是否正确".into();
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return "连接超时：请检查网络或防火墙设置".into();
    }
    if lower.contains("unknown host")
        || lower.contains("failed to lookup")
        || lower.contains("dns")
        || lower.contains("name or service not known")
    {
        return "无法解析主机名：请检查主机地址是否正确".into();
    }
    if lower.contains("ssl") || lower.contains("tls") {
        return "安全连接失败：请检查 SSL/TLS 配置".into();
    }
    "连接失败：请检查连接参数后重试".into()
}

pub async fn connect_database(
    mysql_url: &str,
    database: Option<&str>,
) -> Result<MySqlPool, String> {
    connect_database_with_max_connections(mysql_url, database, 5).await
}

pub(crate) async fn connect_database_with_max_connections(
    mysql_url: &str,
    database: Option<&str>,
    max_connections: u32,
) -> Result<MySqlPool, String> {
    connect_database_with_pool_options(
        mysql_url,
        database,
        max_connections,
        MYSQL_POOL_ACQUIRE_TIMEOUT,
    )
    .await
}

pub(crate) async fn connect_database_with_pool_options(
    mysql_url: &str,
    database: Option<&str>,
    max_connections: u32,
    acquire_timeout: Duration,
) -> Result<MySqlPool, String> {
    let options = mysql_connect_options(mysql_url, database)?;
    let max_conns = max_connections.max(1);
    MySqlPoolOptions::new()
        .max_connections(max_conns)
        .min_connections(1.min(max_conns))
        .idle_timeout(Some(Duration::from_secs(300)))
        .acquire_timeout(acquire_timeout)
        .connect_with(options)
        .await
        .map_err(|error| format!("连接 MySQL 失败: {error}"))
}

pub(crate) fn table_count_pool_options() -> MySqlPoolOptions {
    MySqlPoolOptions::new().max_connections(1)
}

pub async fn connect_table_count_database(
    mysql_url: &str,
    database: &str,
) -> Result<MySqlPool, String> {
    let options = mysql_connect_options(mysql_url, Some(database))?;
    table_count_pool_options()
        .connect_with(options)
        .await
        .map_err(|error| format!("连接 MySQL 统计通道失败: {error}"))
}

pub(crate) fn mysql_connect_options(
    mysql_url: &str,
    database: Option<&str>,
) -> Result<MySqlConnectOptions, String> {
    let mut url = Url::parse(mysql_url).map_err(|error| format!("MySQL URL 无效: {error}"))?;
    // A server pool must not inherit a stale default database from a saved URL.
    // Database pools always apply the caller's current explicit selection.
    url.set_path("");
    let mut options = MySqlConnectOptions::from_str(url.as_str())
        .map_err(|error| format!("MySQL URL 无效: {error}"))?;
    if let Some(database) = database.filter(|value| !value.trim().is_empty()) {
        options = options.database(database.trim());
    }
    Ok(options)
}

const TEST_CONNECTION_TIMEOUT: Duration = Duration::from_secs(3);

async fn probe_database_connection(mysql_url: &str) -> Result<(), String> {
    let pool = connect_database(mysql_url, None)
        .await
        .map_err(|error| friendly_mysql_connect_error(&error))?;
    sqlx::query("SELECT 1")
        .execute(&pool)
        .await
        .map_err(|error| friendly_mysql_connect_error(&error.to_string()))?;
    pool.close().await;
    Ok(())
}

pub async fn test_database_connection(mysql_url: &str) -> Result<(), String> {
    match tokio::time::timeout(
        TEST_CONNECTION_TIMEOUT,
        probe_database_connection(mysql_url),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err("连接超时：请检查网络或防火墙设置".into()),
    }
}

async fn read_primary_key_orders(
    pool: &MySqlPool,
    database: &str,
    tables: &[&str],
) -> Result<HashMap<String, Vec<String>>, String> {
    if tables.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; tables.len()].join(", ");
    let sql = format!("SELECT TABLE_NAME, COLUMN_NAME FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = ? AND INDEX_NAME = 'PRIMARY' AND TABLE_NAME IN ({placeholders}) ORDER BY TABLE_NAME, SEQ_IN_INDEX");
    let mut query = sqlx::query(&sql).bind(database);
    for table in tables {
        query = query.bind(*table);
    }
    let rows = query
        .fetch_all(pool)
        .await
        .map_err(|error| format!("读取主键列序失败: {error}"))?;
    let mut result: HashMap<String, Vec<String>> = HashMap::new();
    for row in rows {
        let table = mysql_text::string(&row, "TABLE_NAME").map_err(|error| error.to_string())?;
        let column = mysql_text::string(&row, "COLUMN_NAME").map_err(|error| error.to_string())?;
        result.entry(table.to_lowercase()).or_default().push(column);
    }
    Ok(result)
}

pub async fn read_schema(
    pool: &MySqlPool,
    database: &str,
    table_name: &str,
) -> Result<TableMeta, String> {
    let table_row = sqlx::query(
        "SELECT TABLE_NAME, COALESCE(TABLE_COMMENT, '') AS TABLE_COMMENT \
         FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? LIMIT 1",
    )
    .bind(database)
    .bind(table_name)
    .fetch_optional(pool)
    .await
    .map_err(|error| format!("读取表信息失败: {error}"))?
    .ok_or_else(|| format!("表不存在: {table_name}"))?;

    let columns = sqlx::query(
        "SELECT COLUMN_NAME, COLUMN_TYPE, DATA_TYPE, CHARACTER_MAXIMUM_LENGTH, \
         NUMERIC_PRECISION, NUMERIC_SCALE, COALESCE(COLUMN_COMMENT, '') AS COLUMN_COMMENT, \
         COLUMN_KEY = 'PRI' AS IS_PRIMARY_KEY, IS_NULLABLE = 'YES' AS IS_NULLABLE, \
         COALESCE(EXTRA, '') AS EXTRA, COLUMN_DEFAULT, GENERATION_EXPRESSION \
         FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(database)
    .bind(table_name)
    .fetch_all(pool)
    .await
    .map_err(|error| format!("读取字段信息失败: {error}"))?
    .into_iter()
    .map(|row| column_meta_from_schema_row(&row))
    .collect::<Result<Vec<_>, String>>()?;

    Ok(TableMeta {
        primary_key_order: read_primary_key_orders(pool, database, &[table_name])
            .await?
            .remove(&table_name.to_lowercase())
            .unwrap_or_default(),
        table_name: mysql_text::string(&table_row, "TABLE_NAME")
            .unwrap_or_else(|_| table_name.to_string()),
        table_comment: mysql_text::string(&table_row, "TABLE_COMMENT").unwrap_or_default(),
        columns,
    })
}

fn column_meta_from_schema_row(row: &MySqlRow) -> Result<ColumnMeta, String> {
    let column_type = mysql_text::string(row, "COLUMN_TYPE").map_err(|error| error.to_string())?;
    let data_type = mysql_text::string(row, "DATA_TYPE").ok();
    let extra = mysql_text::string(row, "EXTRA").unwrap_or_default();
    let generation_expression =
        mysql_text::optional_string(row, "GENERATION_EXPRESSION").unwrap_or(None);
    let is_primary_key = row.try_get::<i8, _>("IS_PRIMARY_KEY").unwrap_or(0) != 0;
    let is_nullable = row.try_get::<i8, _>("IS_NULLABLE").unwrap_or(0) != 0;
    let default_value = mysql_text::optional_string(row, "COLUMN_DEFAULT").unwrap_or(None);
    let default_mode = Some(infer_default_mode(
        &default_value,
        data_type.as_deref().unwrap_or(""),
        &extra,
    ));
    let normalized_data_type = data_type.clone().unwrap_or_default().to_ascii_lowercase();
    Ok(ColumnMeta {
        column_name: mysql_text::string(row, "COLUMN_NAME").map_err(|error| error.to_string())?,
        column_type: column_type.clone(),
        column_comment: mysql_text::string(row, "COLUMN_COMMENT").unwrap_or_default(),
        is_primary_key,
        is_nullable,
        data_type,
        character_maximum_length: row.try_get("CHARACTER_MAXIMUM_LENGTH").ok(),
        numeric_precision: row.try_get("NUMERIC_PRECISION").ok(),
        numeric_scale: row.try_get("NUMERIC_SCALE").ok(),
        is_unsigned: column_type.to_ascii_lowercase().contains("unsigned"),
        is_auto_increment: extra.to_ascii_lowercase().contains("auto_increment"),
        enum_values: if normalized_data_type == "enum" {
            parse_enum_set_values(&column_type)
        } else {
            Vec::new()
        },
        set_values: if normalized_data_type == "set" {
            parse_enum_set_values(&column_type)
        } else {
            Vec::new()
        },
        is_generated: !generation_expression
            .as_deref()
            .unwrap_or_default()
            .trim()
            .is_empty(),
        default_value,
        default_mode,
    })
}

fn has_default_generated_extra(extra: &str) -> bool {
    extra
        .replace(',', " ")
        .split_whitespace()
        .any(|part| part.eq_ignore_ascii_case("default_generated"))
}

fn is_generated_column_extra(extra: &str) -> bool {
    let lower = extra.to_ascii_lowercase();
    lower.contains("virtual generated")
        || lower.contains("stored generated")
        || lower.contains("persistent generated")
}

fn is_timestamp_default(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    matches!(upper.as_str(), "CURRENT_TIMESTAMP" | "CURRENT_TIMESTAMP()")
        || upper.strip_prefix("CURRENT_TIMESTAMP(")
            .and_then(|rest| rest.strip_suffix(')'))
            .is_some_and(|precision| matches!(precision.as_bytes(), [b'0'..=b'6']))
}

fn infer_default_mode(default_value: &Option<String>, data_type: &str, extra: &str) -> String {
    match default_value.as_deref() {
        None => "none".into(),
        Some(_) if has_default_generated_extra(extra) => "expression".into(),
        // Older MySQL versions return CURRENT_TIMESTAMP without DEFAULT_GENERATED.
        Some(value) if matches!(data_type, "timestamp" | "datetime") && is_timestamp_default(value) => {
            "expression".into()
        }
        Some(_) => "value".into(),
    }
}

fn parse_enum_set_values(column_type: &str) -> Vec<String> {
    let Some(open) = column_type.find('(') else {
        return Vec::new();
    };
    let Some(close) = column_type.rfind(')') else {
        return Vec::new();
    };
    let mut values = Vec::new();
    let mut current = String::new();
    let mut in_quote = false;
    let mut chars = column_type[open + 1..close].chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if in_quote => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            '\'' if in_quote && chars.peek() == Some(&'\'') => {
                current.push('\'');
                chars.next();
            }
            '\'' => {
                if in_quote {
                    values.push(current.clone());
                    current.clear();
                }
                in_quote = !in_quote;
            }
            _ if in_quote => current.push(ch),
            _ => {}
        }
    }
    values
}

fn column_support(
    data_type: &str,
    extra: &str,
    generation_expression: &Option<String>,
) -> (bool, bool, Option<String>) {
    let generated = !generation_expression
        .as_deref()
        .unwrap_or_default()
        .trim()
        .is_empty()
        || is_generated_column_extra(extra);
    if generated {
        return (
            true,
            false,
            Some("generated columns are read-only in table design V1".into()),
        );
    }
    let supported = supports_table_design(data_type);
    if supported {
        (false, true, None)
    } else {
        (
            false,
            false,
            Some(format!("unsupported column type: {data_type}")),
        )
    }
}

pub async fn read_table_design(
    pool: &MySqlPool,
    database: &str,
    table_name: &str,
    connection_id: &str,
) -> Result<TableDesignMeta, String> {
    let table_row = sqlx::query(
        "SELECT t.TABLE_NAME, COALESCE(t.TABLE_COMMENT, '') AS TABLE_COMMENT, \
         COALESCE(t.ENGINE, '') AS TABLE_ENGINE, \
         COALESCE(t.TABLE_COLLATION, '') AS TABLE_COLLATION, \
         COALESCE(c.CHARACTER_SET_NAME, '') AS TABLE_CHARSET \
         FROM information_schema.TABLES t \
         LEFT JOIN information_schema.COLLATION_CHARACTER_SET_APPLICABILITY c \
           ON c.COLLATION_NAME = t.TABLE_COLLATION \
         WHERE t.TABLE_SCHEMA = ? AND t.TABLE_NAME = ? LIMIT 1",
    )
    .bind(database)
    .bind(table_name)
    .fetch_optional(pool)
    .await
    .map_err(|error| format!("读取表设计失败: {error}"))?
    .ok_or_else(|| format!("表不存在: {table_name}"))?;

    let columns = sqlx::query(
        "SELECT c.ORDINAL_POSITION, c.COLUMN_NAME, c.COLUMN_TYPE, c.DATA_TYPE, \
         c.CHARACTER_MAXIMUM_LENGTH, c.NUMERIC_PRECISION, c.NUMERIC_SCALE, \
         c.IS_NULLABLE = 'YES' AS IS_NULLABLE, c.COLUMN_KEY = 'PRI' AS IS_PRIMARY_KEY, \
         s.SEQ_IN_INDEX AS PRIMARY_KEY_ORDINAL, c.COLUMN_DEFAULT, \
         COALESCE(c.COLUMN_COMMENT, '') AS COLUMN_COMMENT, \
         COALESCE(c.EXTRA, '') AS EXTRA, c.GENERATION_EXPRESSION \
         FROM information_schema.COLUMNS c \
         LEFT JOIN information_schema.STATISTICS s \
           ON s.TABLE_SCHEMA = c.TABLE_SCHEMA AND s.TABLE_NAME = c.TABLE_NAME \
          AND s.INDEX_NAME = 'PRIMARY' AND s.COLUMN_NAME = c.COLUMN_NAME \
         WHERE c.TABLE_SCHEMA = ? AND c.TABLE_NAME = ? ORDER BY c.ORDINAL_POSITION",
    )
    .bind(database)
    .bind(table_name)
    .fetch_all(pool)
    .await
    .map_err(|error| format!("读取字段设计失败: {error}"))?
    .into_iter()
    .map(|row| {
        let data_type = mysql_text::string(&row, "DATA_TYPE").map_err(|error| error.to_string())?;
        let nullable = row.try_get::<i8, _>("IS_NULLABLE").unwrap_or(0) != 0;
        let primary_key = row.try_get::<i8, _>("IS_PRIMARY_KEY").unwrap_or(0) != 0;
        let default_value = mysql_text::optional_string(&row, "COLUMN_DEFAULT").unwrap_or(None);
        let extra = mysql_text::string(&row, "EXTRA").unwrap_or_default();
        let generation_expression = mysql_text::optional_string(&row, "GENERATION_EXPRESSION")
            .unwrap_or(None)
            .filter(|value| !value.trim().is_empty());
        let (is_generated, is_supported, unsupported_reason) =
            column_support(&data_type, &extra, &generation_expression);
        let column_name =
            mysql_text::string(&row, "COLUMN_NAME").map_err(|error| error.to_string())?;
        Ok(ColumnDesignMeta {
            ordinal: row.try_get::<u32, _>("ORDINAL_POSITION").unwrap_or(0),
            primary_key_ordinal: row
                .try_get::<Option<u32>, _>("PRIMARY_KEY_ORDINAL")
                .unwrap_or(None),
            column_name,
            column_type: mysql_text::string(&row, "COLUMN_TYPE")
                .map_err(|error| error.to_string())?,
            default_mode: infer_default_mode(&default_value, &data_type, &extra),
            data_type,
            length: row
                .try_get::<Option<u64>, _>("CHARACTER_MAXIMUM_LENGTH")
                .unwrap_or(None)
                .or_else(|| {
                    row.try_get::<Option<u64>, _>("NUMERIC_PRECISION")
                        .unwrap_or(None)
                }),
            scale: row
                .try_get::<Option<u64>, _>("NUMERIC_SCALE")
                .unwrap_or(None),
            is_nullable: nullable,
            is_primary_key: primary_key,
            default_value,
            column_comment: mysql_text::string(&row, "COLUMN_COMMENT").unwrap_or_default(),
            extra,
            generation_expression,
            live_definition: None,
            is_generated,
            is_supported,
            unsupported_reason,
        })
    })
    .collect::<Result<Vec<_>, String>>()?;

    let index_rows = sqlx::query(
        "SELECT INDEX_NAME, NON_UNIQUE, INDEX_TYPE, COLUMN_NAME, COALESCE(INDEX_COMMENT, '') AS INDEX_COMMENT \
         FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? AND INDEX_NAME <> 'PRIMARY' \
         ORDER BY INDEX_NAME, SEQ_IN_INDEX",
    )
    .bind(database)
    .bind(table_name)
    .fetch_all(pool)
    .await
    .map_err(|error| format!("读取索引设计失败: {error}"))?;

    let mut indexes: Vec<TableIndexMeta> = Vec::new();
    for row in index_rows {
        let name = mysql_text::string(&row, "INDEX_NAME").unwrap_or_default();
        let col_name = mysql_text::string(&row, "COLUMN_NAME").unwrap_or_default();
        if name.is_empty() || col_name.is_empty() {
            continue;
        }
        let non_unique = row.try_get::<i64, _>("NON_UNIQUE").unwrap_or(1) != 0;
        let raw_type = mysql_text::string(&row, "INDEX_TYPE").unwrap_or_default();
        let index_type = if raw_type.eq_ignore_ascii_case("FULLTEXT") {
            "FULLTEXT"
        } else if !non_unique {
            "UNIQUE"
        } else {
            "INDEX"
        }
        .to_string();
        let comment = mysql_text::string(&row, "INDEX_COMMENT").unwrap_or_default();
        if let Some(last) = indexes.last_mut().filter(|item| item.name == name) {
            last.columns.push(col_name);
        } else {
            indexes.push(TableIndexMeta {
                name,
                index_type,
                columns: vec![col_name],
                comment,
            });
        }
    }

    let mut design = TableDesignMeta {
        source: TableDesignSource {
            connection_id: connection_id.into(),
            database: database.into(),
            table_name: table_name.into(),
        },
        table_name: mysql_text::string(&table_row, "TABLE_NAME")
            .unwrap_or_else(|_| table_name.to_string()),
        table_comment: mysql_text::string(&table_row, "TABLE_COMMENT").unwrap_or_default(),
        engine: mysql_text::string(&table_row, "TABLE_ENGINE").unwrap_or_default(),
        charset: mysql_text::string(&table_row, "TABLE_CHARSET").unwrap_or_default(),
        collation: mysql_text::string(&table_row, "TABLE_COLLATION").unwrap_or_default(),
        schema_signature: None,
        columns,
        indexes,
    };
    design.schema_signature = Some(crate::ddl::schema_signature(&design));
    Ok(design)
}

#[derive(Debug, Clone)]
pub struct MysqlTableObservation {
    pub option: TableOption,
    pub update_time_ms: Option<i64>,
    pub create_time: Option<String>,
    pub create_time_ms: Option<i64>,
    pub write_count: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct MysqlDatabaseObservation {
    pub tables: Vec<MysqlTableObservation>,
    pub server_boot_epoch_secs: Option<i64>,
    pub server_now_epoch_secs: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct MysqlSingleTableObservation {
    pub table: MysqlTableObservation,
    pub server_boot_epoch_secs: Option<i64>,
    pub server_now_epoch_secs: Option<i64>,
}

fn list_tables_sql() -> &'static str {
    "SELECT TABLE_NAME, COALESCE(TABLE_COMMENT, '') AS TABLE_COMMENT, \
     CAST(COALESCE(DATA_LENGTH, 0) + COALESCE(INDEX_LENGTH, 0) AS CHAR) AS DATA_SIZE_BYTES, \
     DATE_FORMAT(UPDATE_TIME, '%Y-%m-%d %H:%i:%s') AS MODIFIED_AT \
     FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME"
}

fn observe_tables_sql() -> &'static str {
    "SELECT TABLE_NAME, COALESCE(TABLE_COMMENT, '') AS TABLE_COMMENT, \
     CAST(COALESCE(DATA_LENGTH, 0) + COALESCE(INDEX_LENGTH, 0) AS CHAR) AS DATA_SIZE_BYTES, \
     DATE_FORMAT(UPDATE_TIME, '%Y-%m-%d %H:%i:%s') AS MODIFIED_AT, \
     CAST(UNIX_TIMESTAMP(UPDATE_TIME) AS CHAR) AS UPDATE_TIME_UNIX, \
     DATE_FORMAT(CREATE_TIME, '%Y-%m-%d %H:%i:%s') AS CREATED_AT, \
     CAST(UNIX_TIMESTAMP(CREATE_TIME) AS CHAR) AS CREATE_TIME_UNIX, \
     CAST(UNIX_TIMESTAMP() AS CHAR) AS SERVER_NOW_UNIX \
     FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME"
}

fn observe_single_table_sql() -> &'static str {
    "SELECT TABLE_NAME, COALESCE(TABLE_COMMENT, '') AS TABLE_COMMENT, \
     CAST(COALESCE(DATA_LENGTH, 0) + COALESCE(INDEX_LENGTH, 0) AS CHAR) AS DATA_SIZE_BYTES, \
     DATE_FORMAT(UPDATE_TIME, '%Y-%m-%d %H:%i:%s') AS MODIFIED_AT, \
     CAST(UNIX_TIMESTAMP(UPDATE_TIME) AS CHAR) AS UPDATE_TIME_UNIX, \
     DATE_FORMAT(CREATE_TIME, '%Y-%m-%d %H:%i:%s') AS CREATED_AT, \
     CAST(UNIX_TIMESTAMP(CREATE_TIME) AS CHAR) AS CREATE_TIME_UNIX, \
     CAST(UNIX_TIMESTAMP() AS CHAR) AS SERVER_NOW_UNIX \
     FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? LIMIT 1"
}

fn observe_perf_writes_sql() -> &'static str {
    "SELECT 'u' AS KIND, '' AS OBJECT_NAME, CAST(VARIABLE_VALUE AS CHAR) AS VAL \
     FROM performance_schema.global_status WHERE VARIABLE_NAME = 'Uptime' \
     UNION ALL \
     SELECT 't' AS KIND, OBJECT_NAME, CAST(SUM(COUNT_WRITE) AS CHAR) AS VAL \
     FROM performance_schema.table_io_waits_summary_by_table \
     WHERE OBJECT_TYPE = 'TABLE' AND OBJECT_SCHEMA = ? \
     GROUP BY OBJECT_NAME"
}

fn observe_single_perf_writes_sql() -> &'static str {
    "SELECT 'u' AS KIND, CAST(VARIABLE_VALUE AS CHAR) AS VAL \
     FROM performance_schema.global_status WHERE VARIABLE_NAME = 'Uptime' \
     UNION ALL \
     SELECT 't' AS KIND, CAST(COALESCE(SUM(COUNT_WRITE), 0) AS CHAR) AS VAL \
     FROM performance_schema.table_io_waits_summary_by_table \
     WHERE OBJECT_TYPE = 'TABLE' AND OBJECT_SCHEMA = ? AND OBJECT_NAME = ?"
}

fn parse_mysql_data_size(value: &str) -> Option<u64> {
    value.trim().parse::<u64>().ok()
}

fn parse_mysql_unix_ms(unix_text: Option<&str>, formatted: Option<&str>) -> Option<i64> {
    if let Some(secs) = unix_text
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|secs| *secs > 0)
    {
        return Some(secs.saturating_mul(1000));
    }
    formatted.and_then(crate::table_modified::parse_timestamp_ms)
}

pub async fn observe_tables_from_db(
    pool: &MySqlPool,
    database: &str,
    server_key: &str,
    tracker: &crate::table_modified::TableModifiedState,
) -> Result<MysqlDatabaseObservation, String> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|error| format!("读取表列表失败: {error}"))?;
    let caps = tracker.capabilities_for(server_key);
    let mut stats_expiry_disabled = false;
    if caps.stats_expiry_supported != Some(false) {
        match sqlx::query("SET SESSION information_schema_stats_expiry = 0")
            .execute(&mut *conn)
            .await
        {
            Ok(_) => {
                stats_expiry_disabled = true;
                if caps.stats_expiry_supported.is_none() {
                    tracker.set_stats_expiry_supported(server_key, true);
                }
            }
            Err(error) => {
                let message = error.to_string();
                if message.contains("1193") || message.contains("Unknown system variable") {
                    tracker.set_stats_expiry_supported(server_key, false);
                }
            }
        }
    }

    let rows_result = sqlx::query(observe_tables_sql())
        .bind(database)
        .fetch_all(&mut *conn)
        .await;
    if stats_expiry_disabled {
        let _ = sqlx::query("SET SESSION information_schema_stats_expiry = DEFAULT")
            .execute(&mut *conn)
            .await;
    }
    let rows = rows_result.map_err(|error| format!("读取表列表失败: {error}"))?;

    let server_now_epoch_secs = rows.first().and_then(|row| {
        mysql_text::optional_string(row, "SERVER_NOW_UNIX")
            .unwrap_or(None)
            .and_then(|raw| raw.trim().parse::<i64>().ok())
            .filter(|secs| *secs > 0)
    });

    let mut tables = rows
        .into_iter()
        .map(|row| {
            let modified_at = mysql_text::optional_string(&row, "MODIFIED_AT").unwrap_or(None);
            let update_unix = mysql_text::optional_string(&row, "UPDATE_TIME_UNIX").unwrap_or(None);
            let create_time = mysql_text::optional_string(&row, "CREATED_AT").unwrap_or(None);
            let create_unix = mysql_text::optional_string(&row, "CREATE_TIME_UNIX").unwrap_or(None);
            let update_time_ms =
                parse_mysql_unix_ms(update_unix.as_deref(), modified_at.as_deref());
            let create_time_ms =
                parse_mysql_unix_ms(create_unix.as_deref(), create_time.as_deref());
            MysqlTableObservation {
                option: TableOption {
                    table_name: mysql_text::string(&row, "TABLE_NAME").unwrap_or_default(),
                    table_comment: mysql_text::string(&row, "TABLE_COMMENT").unwrap_or_default(),
                    column_count: None,
                    data_size_bytes: mysql_text::string(&row, "DATA_SIZE_BYTES")
                        .ok()
                        .and_then(|value| parse_mysql_data_size(&value)),
                    modified_at,
                    modified_source: None,
                    modified_actor: None,
                },
                update_time_ms,
                create_time,
                create_time_ms,
                write_count: None,
            }
        })
        .collect::<Vec<_>>();

    let mut server_boot_epoch_secs = None;
    if caps.perf_schema_supported != Some(false) {
        let perf_query = tokio::time::timeout(
            Duration::from_millis(800),
            sqlx::query(observe_perf_writes_sql())
                .bind(database)
                .fetch_all(&mut *conn),
        )
        .await;
        match perf_query {
            Ok(Ok(perf_rows)) => {
                let mut uptime_secs: Option<i64> = None;
                let mut write_counts: HashMap<String, i64> = HashMap::new();
                for row in perf_rows {
                    let kind = mysql_text::string(&row, "KIND").unwrap_or_default();
                    let val = mysql_text::optional_string(&row, "VAL")
                        .unwrap_or(None)
                        .and_then(|raw| raw.trim().parse::<i64>().ok());
                    if kind == "u" {
                        uptime_secs = val;
                    } else if kind == "t" {
                        let name = mysql_text::string(&row, "OBJECT_NAME")
                            .unwrap_or_default()
                            .to_lowercase();
                        if !name.is_empty() {
                            if let Some(count) = val {
                                write_counts.insert(name, count);
                            }
                        }
                    }
                }
                if let Some(uptime) = uptime_secs {
                    if caps.perf_schema_supported.is_none() {
                        tracker.set_perf_schema_supported(server_key, true);
                    }
                    server_boot_epoch_secs =
                        Some(chrono::Utc::now().timestamp().saturating_sub(uptime));
                    for table in &mut tables {
                        let key = table.option.table_name.to_lowercase();
                        table.write_count = Some(write_counts.get(&key).copied().unwrap_or(0));
                    }
                }
            }
            Ok(Err(error)) => {
                let message = error.to_string();
                if message.contains("1142")
                    || message.contains("1146")
                    || message.contains("denied")
                    || message.contains("doesn't exist")
                {
                    tracker.set_perf_schema_supported(server_key, false);
                }
            }
            Err(_) => {}
        }
    }

    Ok(MysqlDatabaseObservation {
        tables,
        server_boot_epoch_secs,
        server_now_epoch_secs,
    })
}

pub async fn observe_single_table_from_db(
    pool: &MySqlPool,
    database: &str,
    table_name: &str,
    server_key: &str,
    tracker: &crate::table_modified::TableModifiedState,
) -> Result<Option<MysqlSingleTableObservation>, String> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|error| format!("读取表状态失败: {error}"))?;
    let caps = tracker.capabilities_for(server_key);
    let mut stats_expiry_disabled = false;
    if caps.stats_expiry_supported != Some(false) {
        match sqlx::query("SET SESSION information_schema_stats_expiry = 0")
            .execute(&mut *conn)
            .await
        {
            Ok(_) => {
                stats_expiry_disabled = true;
                if caps.stats_expiry_supported.is_none() {
                    tracker.set_stats_expiry_supported(server_key, true);
                }
            }
            Err(error) => {
                let message = error.to_string();
                if message.contains("1193") || message.contains("Unknown system variable") {
                    tracker.set_stats_expiry_supported(server_key, false);
                }
            }
        }
    }

    let row_result = sqlx::query(observe_single_table_sql())
        .bind(database)
        .bind(table_name)
        .fetch_optional(&mut *conn)
        .await;
    if stats_expiry_disabled {
        let _ = sqlx::query("SET SESSION information_schema_stats_expiry = DEFAULT")
            .execute(&mut *conn)
            .await;
    }
    let Some(row) = row_result.map_err(|error| format!("读取表状态失败: {error}"))? else {
        return Ok(None);
    };

    let server_now_epoch_secs = mysql_text::optional_string(&row, "SERVER_NOW_UNIX")
        .unwrap_or(None)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .filter(|secs| *secs > 0);
    let modified_at = mysql_text::optional_string(&row, "MODIFIED_AT").unwrap_or(None);
    let update_unix = mysql_text::optional_string(&row, "UPDATE_TIME_UNIX").unwrap_or(None);
    let create_time = mysql_text::optional_string(&row, "CREATED_AT").unwrap_or(None);
    let create_unix = mysql_text::optional_string(&row, "CREATE_TIME_UNIX").unwrap_or(None);
    let update_time_ms = parse_mysql_unix_ms(update_unix.as_deref(), modified_at.as_deref());
    let create_time_ms = parse_mysql_unix_ms(create_unix.as_deref(), create_time.as_deref());
    let mut table = MysqlTableObservation {
        option: TableOption {
            table_name: mysql_text::string(&row, "TABLE_NAME").unwrap_or_default(),
            table_comment: mysql_text::string(&row, "TABLE_COMMENT").unwrap_or_default(),
            column_count: None,
            data_size_bytes: mysql_text::string(&row, "DATA_SIZE_BYTES")
                .ok()
                .and_then(|value| parse_mysql_data_size(&value)),
            modified_at,
            modified_source: None,
            modified_actor: None,
        },
        update_time_ms,
        create_time,
        create_time_ms,
        write_count: None,
    };

    let mut server_boot_epoch_secs = None;
    if caps.perf_schema_supported != Some(false) {
        let perf_query = tokio::time::timeout(
            Duration::from_millis(600),
            sqlx::query(observe_single_perf_writes_sql())
                .bind(database)
                .bind(&table.option.table_name)
                .fetch_all(&mut *conn),
        )
        .await;
        match perf_query {
            Ok(Ok(perf_rows)) => {
                let mut uptime_secs: Option<i64> = None;
                let mut write_count: Option<i64> = None;
                for perf_row in perf_rows {
                    let kind = mysql_text::string(&perf_row, "KIND").unwrap_or_default();
                    let val = mysql_text::optional_string(&perf_row, "VAL")
                        .unwrap_or(None)
                        .and_then(|raw| raw.trim().parse::<i64>().ok());
                    if kind == "u" {
                        uptime_secs = val;
                    } else if kind == "t" {
                        write_count = val;
                    }
                }
                if let Some(uptime) = uptime_secs {
                    if caps.perf_schema_supported.is_none() {
                        tracker.set_perf_schema_supported(server_key, true);
                    }
                    server_boot_epoch_secs =
                        Some(chrono::Utc::now().timestamp().saturating_sub(uptime));
                    table.write_count = Some(write_count.unwrap_or(0));
                }
            }
            Ok(Err(error)) => {
                let message = error.to_string();
                if message.contains("1142")
                    || message.contains("1146")
                    || message.contains("denied")
                    || message.contains("doesn't exist")
                {
                    tracker.set_perf_schema_supported(server_key, false);
                }
            }
            Err(_) => {}
        }
    }

    Ok(Some(MysqlSingleTableObservation {
        table,
        server_boot_epoch_secs,
        server_now_epoch_secs,
    }))
}

pub async fn list_tables_from_db(
    pool: &MySqlPool,
    database: &str,
) -> Result<Vec<TableOption>, String> {
    let rows = sqlx::query(list_tables_sql())
        .bind(database)
        .fetch_all(pool)
        .await
        .map_err(|error| format!("读取表列表失败: {error}"))?;

    Ok(rows
        .into_iter()
        .map(|row| TableOption {
            table_name: mysql_text::string(&row, "TABLE_NAME").unwrap_or_default(),
            table_comment: mysql_text::string(&row, "TABLE_COMMENT").unwrap_or_default(),
            column_count: None,
            data_size_bytes: mysql_text::string(&row, "DATA_SIZE_BYTES")
                .ok()
                .and_then(|value| parse_mysql_data_size(&value)),
            modified_at: mysql_text::optional_string(&row, "MODIFIED_AT").unwrap_or(None),
            modified_source: None,
            modified_actor: None,
        })
        .collect())
}

pub async fn read_schemas_for_tables(
    pool: &MySqlPool,
    database: &str,
    tables: &[TableOption],
) -> Result<Vec<TableMeta>, String> {
    if tables.is_empty() {
        return Ok(Vec::new());
    }

    let table_names = tables
        .iter()
        .map(|table| table.table_name.as_str())
        .collect::<Vec<_>>();
    let sql = build_schema_batch_sql(table_names.len());
    let mut query = sqlx::query(&sql).bind(database);
    for table_name in &table_names {
        query = query.bind(*table_name);
    }
    let mut comments = HashMap::new();
    for table in tables {
        comments.insert(table.table_name.to_lowercase(), table.table_comment.clone());
    }
    // MySQL 5.7 scans all databases for the TABLES side of an INFORMATION_SCHEMA
    // join, even when COLUMNS is constrained. Keep both metadata reads targeted.
    let comment_sql = build_schema_comments_sql(table_names.len());
    let mut comment_query = sqlx::query(&comment_sql).bind(database);
    for table_name in &table_names {
        comment_query = comment_query.bind(*table_name);
    }
    // A background schema job owns one scheduler pool permit. Do not fan out
    // into three connections and consume the foreground reservation.
    let rows = query.fetch_all(pool).await
        .map_err(|error| format!("读取字段信息失败: {error}"))?;
    let comment_rows = comment_query.fetch_all(pool).await
        .map_err(|error| format!("读取表信息失败: {error}"))?;
    let mut primary_orders = read_primary_key_orders(pool, database, &table_names).await?;
    for row in comment_rows {
        comments.insert(
            mysql_text::string(&row, "TABLE_NAME")
                .unwrap_or_default()
                .to_lowercase(),
            mysql_text::string(&row, "TABLE_COMMENT").unwrap_or_default(),
        );
    }

    let mut by_table: HashMap<String, Vec<ColumnMeta>> = HashMap::new();
    for row in rows {
        let table_name = mysql_text::string(&row, "TABLE_NAME").unwrap_or_default();
        let normalized_table_name = table_name.to_lowercase();
        let column = column_meta_from_schema_row(&row)?;
        by_table
            .entry(normalized_table_name)
            .or_default()
            .push(column);
    }

    Ok(tables
        .iter()
        .filter_map(|table| {
            by_table
                .remove(&table.table_name.to_lowercase())
                .map(|columns| TableMeta {
                    primary_key_order: primary_orders
                        .remove(&table.table_name.to_lowercase())
                        .unwrap_or_default(),
                    table_name: table.table_name.clone(),
                    table_comment: comments
                        .get(&table.table_name.to_lowercase())
                        .cloned()
                        .unwrap_or_default(),
                    columns,
                })
        })
        .collect())
}

fn build_schema_batch_sql(table_count: usize) -> String {
    let placeholders = std::iter::repeat("?")
        .take(table_count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "SELECT C.TABLE_NAME, \
         C.COLUMN_NAME, C.COLUMN_TYPE, C.DATA_TYPE, C.CHARACTER_MAXIMUM_LENGTH, \
         C.NUMERIC_PRECISION, C.NUMERIC_SCALE, COALESCE(C.COLUMN_COMMENT, '') AS COLUMN_COMMENT, \
         C.COLUMN_KEY = 'PRI' AS IS_PRIMARY_KEY, C.IS_NULLABLE = 'YES' AS IS_NULLABLE, \
         COALESCE(C.EXTRA, '') AS EXTRA, C.COLUMN_DEFAULT, C.GENERATION_EXPRESSION \
         FROM information_schema.COLUMNS AS C \
         WHERE C.TABLE_SCHEMA = ? AND C.TABLE_NAME IN ({placeholders}) \
         ORDER BY C.TABLE_NAME, C.ORDINAL_POSITION"
    )
}

fn build_schema_comments_sql(table_count: usize) -> String {
    let placeholders = std::iter::repeat("?")
        .take(table_count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "SELECT TABLE_NAME, COALESCE(TABLE_COMMENT, '') AS TABLE_COMMENT \
         FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = ? AND TABLE_NAME IN ({placeholders})"
    )
}

pub async fn read_db_page_in_database(
    pool: &MySqlPool,
    database: &str,
    table: &TableMeta,
    session_id: &str,
    request: &TablePageRequest,
) -> Result<TableSessionPage, String> {
    read_db_page_inner(pool, table, session_id, request, Some(database), None, None).await
}

pub async fn read_db_page_with_perf_in_database(
    pool: &MySqlPool,
    database: &str,
    table: &TableMeta,
    session_id: &str,
    request: &TablePageRequest,
    recorder: &PerformanceRecorder,
    context: &PerfContext,
) -> Result<TableSessionPage, String> {
    read_db_page_inner(
        pool,
        table,
        session_id,
        request,
        Some(database),
        None,
        Some((recorder, context)),
    )
    .await
}

pub(crate) fn build_table_count_sql(
    database: &str,
    table: &TableMeta,
    request: &TablePageRequest,
) -> (String, Vec<String>) {
    let (where_sql, binds) = build_filter_sql(&table.columns, request);
    (
        format!(
            "SELECT /*+ MAX_EXECUTION_TIME(10000) */ COUNT(*) AS cnt FROM {}{}",
            table_ref_sql(Some(database), &table.table_name),
            where_sql,
        ),
        binds,
    )
}

fn requested_sort_order_sql(table: &TableMeta, sort: &TablePageSort) -> String {
    let column_name = sort.column_name.trim();
    let qualified = format!(
        "`{}`.`{}`",
        escape_ident(&table.table_name),
        escape_ident(column_name)
    );
    let textual = table
        .columns
        .iter()
        .find(|column| column.column_name.eq_ignore_ascii_case(column_name))
        .is_some_and(natural_sort::is_textual_sort_column);
    format!(
        " ORDER BY {}",
        natural_sort::mysql_order_by_terms(&qualified, sort.descending, textual)
    )
}

fn default_primary_key_order_sql(table: &TableMeta) -> String {
    let terms = primary_key_order_terms(table, false);
    if terms.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {}", terms.join(", "))
    }
}

fn primary_key_order_terms(table: &TableMeta, descending: bool) -> Vec<String> {
    let direction = if descending { "DESC" } else { "ASC" };
    let names: Vec<&str> = if table.primary_key_order.is_empty() {
        table
            .columns
            .iter()
            .filter(|column| column.is_primary_key)
            .map(|column| column.column_name.as_str())
            .collect()
    } else {
        table.primary_key_order.iter().map(String::as_str).collect()
    };
    names
        .iter()
        .map(|name| {
            format!(
                "`{}`.`{}` {direction}",
                escape_ident(&table.table_name),
                escape_ident(name)
            )
        })
        .collect()
}

fn page_order_sql(table: &TableMeta, sort: Option<&TablePageSort>) -> String {
    match sort.filter(|sort| !sort.column_name.trim().is_empty()) {
        Some(sort) if sort.stable => {
            // The key follows the sort's direction, so an index on the sorted
            // column still answers the whole order.
            let mut terms = vec![requested_sort_order_sql(table, sort)];
            terms.extend(primary_key_order_terms(table, sort.descending));
            terms.join(", ")
        }
        Some(sort) => requested_sort_order_sql(table, sort),
        None => default_primary_key_order_sql(table),
    }
}

fn search_scan_order_sql(table: &TableMeta, sort: Option<&TablePageSort>) -> String {
    let requested_sort = sort.filter(|sort| {
        !sort.column_name.trim().is_empty()
            && table.columns.iter().any(|column| {
                column
                    .column_name
                    .eq_ignore_ascii_case(sort.column_name.trim())
            })
    });
    if let Some(sort) = requested_sort {
        return requested_sort_order_sql(table, sort);
    }
    default_primary_key_order_sql(table)
}

pub(crate) fn build_search_scan_sql(
    database: &str,
    table: &TableMeta,
    _offset: u64,
    _limit: u32,
    sort: Option<&TablePageSort>,
) -> String {
    let select_columns = table
        .columns
        .iter()
        .map(|column| {
            format!(
                "CAST(`{}` AS CHAR) AS `{}`",
                escape_ident(&column.column_name),
                escape_ident(&column.column_name)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "SELECT /*+ MAX_EXECUTION_TIME(3000) */ {} FROM {}{} LIMIT ? OFFSET ?",
        select_columns,
        table_ref_sql(Some(database), &table.table_name),
        search_scan_order_sql(table, sort),
    )
}

pub async fn read_db_search_scan_page_with_perf(
    pool: &MySqlPool,
    database: &str,
    table: &TableMeta,
    offset: u64,
    limit: u32,
    sort: Option<&TablePageSort>,
    recorder: &PerformanceRecorder,
    context: &PerfContext,
) -> Result<Vec<HashMap<String, String>>, String> {
    let sql = build_search_scan_sql(database, table, offset, limit, sort);
    let span = recorder.begin_span(
        "mysql.table_search_sql_wait",
        PerfPhase::Database,
        Some(context),
        || PerfEventDetails::stage(PerfStage::Query),
    );
    let result = sqlx::query(&sql)
        .bind(limit.clamp(1, 512))
        .bind(offset)
        .fetch_all(pool)
        .await;
    if let Some(span) = span {
        span.finish(
            if result.is_ok() {
                PerfOutcome::Success
            } else {
                PerfOutcome::Error
            },
            PerfEventDetails::default,
        );
    }
    let rows = result
        .map_err(|error| format!("搜索表数据失败: {error}"))?
        .into_iter()
        .map(|row| {
            table
                .columns
                .iter()
                .enumerate()
                .map(|(index, column)| {
                    let value = mysql_text::optional_string(&row, index)
                        .unwrap_or(None)
                        .unwrap_or_default();
                    (column.column_name.clone(), value)
                })
                .collect()
        })
        .collect::<Vec<_>>();
    Ok(rows)
}

pub async fn read_db_search_scan_page_in_database(
    pool: &MySqlPool,
    database: &str,
    table: &TableMeta,
    offset: u64,
    limit: u32,
    sort: Option<&TablePageSort>,
) -> Result<Vec<HashMap<String, String>>, String> {
    read_db_search_scan_page_with_perf(
        pool,
        database,
        table,
        offset,
        limit,
        sort,
        &PerformanceRecorder::default(),
        &PerfContext::default(),
    )
    .await
}

pub async fn read_db_table_count_with_perf(
    pool: &MySqlPool,
    database: &str,
    table: &TableMeta,
    request: &TablePageRequest,
    recorder: &PerformanceRecorder,
    context: &PerfContext,
) -> Result<TableCountResult, String> {
    let (sql, binds) = build_table_count_sql(database, table, request);
    let mut query = sqlx::query(&sql);
    for bind in &binds {
        query = query.bind(bind);
    }
    let span = recorder.begin_span(
        "mysql.count_sql_wait",
        PerfPhase::Database,
        Some(context),
        || PerfEventDetails::stage(PerfStage::Query),
    );
    let result = query.fetch_one(pool).await;
    if let Some(span) = span {
        span.finish(
            if result.is_ok() {
                PerfOutcome::Success
            } else {
                PerfOutcome::Error
            },
            PerfEventDetails::default,
        );
    }
    let total_rows = result
        .map_err(|error| format!("统计行数失败: {error}"))?
        .try_get::<i64, _>("cnt")
        .unwrap_or(0)
        .max(0) as u64;
    Ok(TableCountResult {
        total_rows,
        exact: true,
        estimated: false,
    })
}

pub async fn read_db_table_count_in_database(
    pool: &MySqlPool,
    database: &str,
    table: &TableMeta,
    request: &TablePageRequest,
) -> Result<TableCountResult, String> {
    read_db_table_count_with_perf(
        pool,
        database,
        table,
        request,
        &PerformanceRecorder::default(),
        &PerfContext::default(),
    )
    .await
}

#[derive(Debug, serde::Deserialize)]
pub struct PageAnchor {
    column: String,
    value: String,
}

#[derive(Debug, PartialEq)]
enum SeekValue {
    Signed(i64),
    Unsigned(u64),
}

// A page hint cannot change filtering, jump semantics or ordering. Require
// a real, single-column integer PRIMARY index, not just a unique/display key.
fn page_seek(
    table: &TableMeta,
    request: &TablePageRequest,
    anchor: Option<&PageAnchor>,
) -> Option<(String, SeekValue)> {
    let anchor = anchor?;
    if request.offset.unwrap_or(0) == 0 || request.filter.is_some() || request.sort.is_some() {
        return None;
    }
    let [key] = table.primary_key_order.as_slice() else {
        return None;
    };
    let column = table.columns.iter().find(|c| c.column_name == *key)?;
    if *key != anchor.column
        || !column.is_primary_key
        || column.is_nullable
        || !matches!(
            normalized_column_data_type(column).as_str(),
            "tinyint" | "smallint" | "mediumint" | "int" | "bigint"
        )
    {
        return None;
    }
    let value = if column.is_unsigned {
        SeekValue::Unsigned(anchor.value.parse().ok()?)
    } else {
        SeekValue::Signed(anchor.value.parse().ok()?)
    };
    let predicate = format!(
        " WHERE `{}`.`{}` > ?",
        escape_ident(&table.table_name),
        escape_ident(key)
    );
    Some((predicate, value))
}

pub(crate) async fn read_db_page_inner(
    pool: &MySqlPool,
    table: &TableMeta,
    session_id: &str,
    request: &TablePageRequest,
    database: Option<&str>,
    anchor: Option<&PageAnchor>,
    perf: Option<(&PerformanceRecorder, &PerfContext)>,
) -> Result<TableSessionPage, String> {
    let (page, page_size) = normalize_page_request(request);
    let offset = normalize_page_offset(request, page, page_size);
    let select_columns = table
        .columns
        .iter()
        .map(|column| {
            format!(
                "CAST(`{}` AS CHAR) AS `{}`",
                escape_ident(&column.column_name),
                escape_ident(&column.column_name)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let seek = page_seek(table, request, anchor);
    let (where_sql, binds) = match &seek {
        Some((predicate, _)) => (predicate.clone(), Vec::new()),
        None => build_filter_sql(&table.columns, request),
    };
    let table_ref = table_ref_sql(database, &table.table_name);
    // ORDER BY references the real (table-qualified) column rather than the
    // CAST(... AS CHAR) select alias. MySQL resolves an unqualified ORDER BY
    // name to the select-list alias first, which forced lexicographic string
    // sorting on every column type (#7). Qualifying with the table name makes
    // MySQL sort on the underlying column so numeric/date values use their
    // native ordering. Text columns add a prefix + first-number key so ids
    // like C12 sort before C111.
    let order_sql = page_order_sql(table, request.sort.as_ref());

    let sql = format!(
        "SELECT {} FROM {}{}{} LIMIT ? OFFSET ?",
        select_columns, table_ref, where_sql, order_sql
    );
    let mut query = sqlx::query(&sql);
    for bind in &binds {
        query = query.bind(bind);
    }
    // The logical offset still feeds row counts, even for a range scan.
    if let Some((_, value)) = seek {
        query = match value {
            SeekValue::Signed(key) => query.bind(key),
            SeekValue::Unsigned(key) => query.bind(key),
        };
        query = query.bind(page_size as u64).bind(0_u64);
    } else {
        query = query.bind(page_size as u64).bind(offset);
    }
    let query_span = perf.and_then(|(recorder, context)| {
        recorder.begin_span(
            "mysql.page_sql_wait",
            PerfPhase::Database,
            Some(context),
            || PerfEventDetails::stage(PerfStage::Query),
        )
    });
    let query_result = query.fetch_all(pool).await;
    if let Some(span) = query_span {
        span.finish(
            if query_result.is_ok() {
                PerfOutcome::Success
            } else {
                PerfOutcome::Error
            },
            PerfEventDetails::default,
        );
    }
    let raw_rows = query_result.map_err(|error| format!("读取数据失败: {error}"))?;
    let row_count = raw_rows.len() as u64;
    let conversion_span = perf.and_then(|(recorder, context)| {
        recorder.begin_span(
            "mysql.row_convert",
            PerfPhase::Conversion,
            Some(context),
            || PerfEventDetails {
                stage: Some(PerfStage::Convert),
                row_count: Some(row_count),
                column_count: Some(table.columns.len() as u64),
                ..PerfEventDetails::default()
            },
        )
    });
    let (rows, null_cells) = raw_rows
        .into_iter()
        .map(|row| {
            let mut out = HashMap::with_capacity(table.columns.len());
            let mut null_columns = Vec::new();
            // The SELECT list follows the schema exactly. Avoid a string
            // lookup in SQLx for every cell of a wide config table.
            for (index, column) in table.columns.iter().enumerate() {
                let value = mysql_text::optional_string(&row, index).unwrap_or(None);
                if value.is_none() {
                    null_columns.push(column.column_name.clone());
                }
                out.insert(column.column_name.clone(), value.unwrap_or_default());
            }
            (out, null_columns)
        })
        .unzip::<_, _, Vec<_>, Vec<_>>();
    if let Some(span) = conversion_span {
        span.finish(PerfOutcome::Success, PerfEventDetails::default);
    }
    let (total_rows, total_rows_exact, has_more) =
        count_metadata_without_total(rows.len(), page_size, offset);

    Ok(TableSessionPage {
        session_id: session_id.into(),
        table_name: table.table_name.clone(),
        table_comment: table.table_comment.clone(),
        columns: table.columns.clone(),
        primary_keys: primary_keys(table),
        rows,
        null_cells,
        total_rows,
        total_rows_exact,
        has_more,
        page,
        page_size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_seek_uses_a_bound_integer_in_index_order_or_falls_back() {
        let mut table = TableMeta {
            table_name: "a`b".into(),
            table_comment: String::new(),
            primary_key_order: vec!["id".into()],
            columns: vec![
                ColumnMeta::with_basic("name", "varchar(64)", "", false, false),
                ColumnMeta::with_basic("id", "bigint unsigned", "", true, false),
            ],
        };
        let mut request = TablePageRequest {
            offset: Some(90_000),
            ..Default::default()
        };
        let mut anchor: PageAnchor =
            serde_json::from_str(r#"{"column":"id","value":"18446744073709551615"}"#).unwrap();
        assert_eq!(
            page_seek(&table, &request, Some(&anchor)),
            Some((
                " WHERE `a``b`.`id` > ?".into(),
                SeekValue::Unsigned(u64::MAX)
            ))
        );
        assert_eq!(page_seek(&table, &request, None), None);
        anchor.value = "-2".into();
        assert_eq!(page_seek(&table, &request, Some(&anchor)), None);
        table.columns[1].is_unsigned = false;
        assert_eq!(
            page_seek(&table, &request, Some(&anchor)).unwrap().1,
            SeekValue::Signed(-2)
        );
        anchor.value = "1 OR 1=1".into();
        assert_eq!(page_seek(&table, &request, Some(&anchor)), None);
        anchor.value = "42".into();
        request.sort = Some(TablePageSort {
            column_name: "id".into(),
            descending: true,
            stable: false,
        });
        assert_eq!(page_seek(&table, &request, Some(&anchor)), None);
        request.sort = None;
        request.filter = Some(TablePageFilter {
            query: "a".into(),
            mode: None,
            columns: vec![],
            relation: None,
            column_filters: vec![],
        });
        assert_eq!(page_seek(&table, &request, Some(&anchor)), None);
        request.filter = None;
        request.offset = None;
        assert_eq!(page_seek(&table, &request, Some(&anchor)), None);
        request.offset = Some(90_000);
        table.primary_key_order.push("name".into());
        assert_eq!(page_seek(&table, &request, Some(&anchor)), None);
        table.primary_key_order.truncate(1);
        table.columns[1] = ColumnMeta::with_basic("id", "varchar(64)", "", true, false);
        assert_eq!(page_seek(&table, &request, Some(&anchor)), None);
        table.primary_key_order.clear();
        assert_eq!(page_seek(&table, &request, Some(&anchor)), None);
    }

    #[test]
    fn mysql_pool_acquire_timeout_is_bounded() {
        assert_eq!(MYSQL_POOL_ACQUIRE_TIMEOUT, Duration::from_secs(10));
    }

    #[test]
    fn server_options_drop_a_stale_url_database_and_database_options_override_it() {
        let url = "mysql://user:secret@127.0.0.1:3306/deleted_db?ssl-mode=REQUIRED";

        let server = mysql_connect_options(url, None).expect("server options");
        let database = mysql_connect_options(url, Some(" current_db ")).expect("database options");

        assert_eq!(server.get_database(), None);
        assert_eq!(database.get_database(), Some("current_db"));
        assert_eq!(server.get_host(), "127.0.0.1");
        assert_eq!(server.get_port(), 3306);
    }

    #[test]
    fn escape_ident_doubles_backticks() {
        assert_eq!(escape_ident("normal_name"), "normal_name");
        assert_eq!(escape_ident("bad`name"), "bad``name");
    }

    #[test]
    fn qualified_table_escapes_database_and_table() {
        assert_eq!(
            qualified_table("game-db", "order`item"),
            "`game-db`.`order``item`"
        );
    }

    #[test]
    fn table_design_metadata_supports_existing_enum_and_set_columns() {
        for data_type in ["enum", "set"] {
            let (generated, supported, reason) = column_support(data_type, "", &None);
            assert!(!generated);
            assert!(supported);
            assert_eq!(reason, None);
        }
    }

    #[test]
    fn normalize_page_request_clamps_page_size() {
        let request = TablePageRequest {
            page: Some(0),
            page_size: Some(999),
            offset: None,
            include_total: None,
            filter: None,
            sort: None,
        };

        assert_eq!(normalize_page_request(&request), (1, 999));
        assert_eq!(normalize_page_offset(&request, 1, 999), 0);

        let offset_request = TablePageRequest {
            page: Some(9),
            page_size: Some(999),
            offset: Some(1234),
            include_total: None,
            filter: None,
            sort: None,
        };
        assert_eq!(normalize_page_offset(&offset_request, 9, 999), 1234);
    }

    #[test]
    fn table_page_request_retains_the_legacy_include_total_wire_field() {
        let default_request = TablePageRequest::default();
        let explicit_fast_request = TablePageRequest {
            page: Some(1),
            page_size: Some(1000),
            offset: None,
            include_total: Some(false),
            filter: None,
            sort: None,
        };
        let exact_request = TablePageRequest {
            page: Some(1),
            page_size: Some(1000),
            offset: None,
            include_total: Some(true),
            filter: None,
            sort: None,
        };

        assert_eq!(default_request.include_total, None);
        assert_eq!(explicit_fast_request.include_total, Some(false));
        assert_eq!(exact_request.include_total, Some(true));
    }

    #[test]
    fn table_count_uses_a_single_connection_pool_and_server_timeout_hint() {
        let table = TableMeta {
            primary_key_order: Vec::new(),
            table_name: "hero".into(),
            table_comment: String::new(),
            columns: vec![ColumnMeta::with_basic(
                "name",
                "varchar(64)",
                "",
                false,
                false,
            )],
        };
        let request = TablePageRequest {
            page: Some(99),
            page_size: Some(1),
            offset: None,
            include_total: Some(true),
            filter: Some(TablePageFilter {
                query: "Alice".into(),
                columns: vec!["name".into()],
                mode: Some("exact".into()),
                relation: None,
                column_filters: Vec::new(),
            }),
            sort: None,
        };

        let (sql, binds) = build_table_count_sql("game", &table, &request);

        assert!(sql.starts_with("SELECT /*+ MAX_EXECUTION_TIME(10000) */ COUNT(*) AS cnt"));
        assert!(sql.contains("FROM `game`.`hero` WHERE"));
        assert!(!sql.to_ascii_lowercase().contains(" limit "));
        assert!(!sql.to_ascii_lowercase().contains(" offset "));
        assert_eq!(binds, vec!["Alice"]);
        assert_eq!(table_count_pool_options().get_max_connections(), 1);
    }

    #[test]
    fn table_search_scan_sql_is_bounded_timed_and_preserves_sort() {
        let table = TableMeta {
            primary_key_order: Vec::new(),
            table_name: "hero".into(),
            table_comment: String::new(),
            columns: vec![
                ColumnMeta::with_basic("id", "bigint", "", true, false),
                ColumnMeta::with_basic("name", "varchar(64)", "", false, false),
            ],
        };
        let sort = TablePageSort {
            column_name: "name".into(),
            descending: true,
            stable: false,
        };

        let sql = build_search_scan_sql("game", &table, 256, 128, Some(&sort));

        assert!(sql.starts_with(
            "SELECT /*+ MAX_EXECUTION_TIME(3000) */ CAST(`id` AS CHAR) AS `id`, CAST(`name` AS CHAR) AS `name` FROM `game`.`hero` ORDER BY "
        ));
        assert!(sql.contains("DECIMAL(40,0)"));
        assert!(sql.contains("`hero`.`name` DESC"));
        assert!(sql.ends_with(" LIMIT ? OFFSET ?"));
        assert_eq!(sql.matches('?').count(), 2);
    }

    #[test]
    fn table_search_scan_sql_keeps_native_order_for_numeric_sort() {
        let table = TableMeta {
            primary_key_order: Vec::new(),
            table_name: "hero".into(),
            table_comment: String::new(),
            columns: vec![
                ColumnMeta::with_basic("id", "bigint", "", true, false),
                ColumnMeta::with_basic("name", "varchar(64)", "", false, false),
            ],
        };
        let sort = TablePageSort {
            column_name: "id".into(),
            descending: true,
            stable: false,
        };

        let sql = build_search_scan_sql("game", &table, 256, 128, Some(&sort));

        assert!(sql.contains(" ORDER BY `hero`.`id` DESC "));
        assert!(!sql.contains("DECIMAL(40,0)"));
    }

    #[test]
    fn table_search_scan_sql_uses_primary_keys_for_stable_default_order() {
        let table = TableMeta {
            primary_key_order: Vec::new(),
            table_name: "hero".into(),
            table_comment: String::new(),
            columns: vec![
                ColumnMeta::with_basic("realm", "int", "", true, false),
                ColumnMeta::with_basic("id", "bigint", "", true, false),
            ],
        };

        let sql = build_search_scan_sql("game", &table, 0, 64, None);

        assert!(sql.contains(" ORDER BY `hero`.`realm` ASC, `hero`.`id` ASC "));
        assert!(sql.ends_with("LIMIT ? OFFSET ?"));
    }

    #[test]
    fn table_search_scan_sql_uses_index_order_for_text_primary_keys() {
        let table = TableMeta {
            primary_key_order: Vec::new(),
            table_name: "activecondprop".into(),
            table_comment: String::new(),
            columns: vec![
                ColumnMeta::with_basic("CondID", "varchar(32)", "", true, false),
                ColumnMeta::with_basic("Idx", "smallint unsigned", "", true, false),
            ],
        };

        let sql = build_search_scan_sql("newsg_4cfg", &table, 0, 64, None);

        assert!(!sql.contains("DECIMAL(40,0)"));
        assert!(sql.contains("`activecondprop`.`CondID` ASC"));
        assert!(sql.contains("`activecondprop`.`Idx` ASC"));
        assert!(
            sql.contains(" ORDER BY `activecondprop`.`CondID` ASC, `activecondprop`.`Idx` ASC ")
        );
    }

    #[test]
    fn default_order_follows_composite_index_order_without_reordering_display_columns() {
        let table = TableMeta {
            primary_key_order: vec!["b".into(), "a".into()],
            table_name: "t".into(),
            table_comment: String::new(),
            columns: vec![
                ColumnMeta::with_basic("a", "varchar(32)", "", true, false),
                ColumnMeta::with_basic("b", "int", "", true, false),
            ],
        };
        assert_eq!(
            default_primary_key_order_sql(&table),
            " ORDER BY `t`.`b` ASC, `t`.`a` ASC"
        );
        assert_eq!(table.columns[0].column_name, "a");
        assert!(!serde_json::to_value(&table)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("primary_key_order"));
    }

    #[test]
    fn count_metadata_without_total_uses_loaded_offset_as_lower_bound() {
        assert_eq!(
            count_metadata_without_total(1000, 1000, 0),
            (1000, false, true)
        );
        assert_eq!(
            count_metadata_without_total(400, 1000, 0),
            (400, false, false)
        );
        assert_eq!(
            count_metadata_without_total(1000, 1000, 2000),
            (3000, false, true)
        );
        assert_eq!(
            count_metadata_without_total(900, 900, 100),
            (1000, false, true)
        );
    }

    #[test]
    fn build_filter_sql_targets_requested_columns() {
        let columns = vec![
            ColumnMeta::with_basic("name", "varchar(64)", "", false, false),
            ColumnMeta::with_basic("remark`text", "text", "", false, true),
        ];
        let request = TablePageRequest {
            page: None,
            page_size: None,
            offset: None,
            include_total: None,
            filter: Some(TablePageFilter {
                query: "abc".into(),
                columns: vec!["remark`text".into()],
                mode: None,
                relation: None,
                column_filters: Vec::new(),
            }),
            sort: None,
        };

        let (sql, values) = build_filter_sql(&columns, &request);

        assert_eq!(
            sql,
            " WHERE ((LOWER(CAST(`remark``text` AS CHAR)) LIKE ? ESCAPE '\\\\' OR LOWER(CAST(`remark``text` AS CHAR)) LIKE ? ESCAPE '\\\\'))"
        );
        assert_eq!(values, vec!["%abc%", "%a%b%c%"]);
    }

    #[test]
    fn build_filter_sql_uses_the_same_fuzzy_patterns_as_value_search() {
        let columns = vec![ColumnMeta::with_basic(
            "name",
            "varchar(64)",
            "",
            false,
            false,
        )];
        let request = TablePageRequest {
            page: None,
            page_size: None,
            offset: None,
            include_total: None,
            filter: Some(TablePageFilter {
                query: "  Hrp  ".into(),
                columns: vec![],
                mode: None,
                relation: None,
                column_filters: Vec::new(),
            }),
            sort: None,
        };

        let (sql, values) = build_filter_sql(&columns, &request);

        assert_eq!(
            sql,
            " WHERE ((LOWER(CAST(`name` AS CHAR)) LIKE ? ESCAPE '\\\\' OR LOWER(CAST(`name` AS CHAR)) LIKE ? ESCAPE '\\\\'))"
        );
        assert_eq!(values, vec!["%hrp%".to_string(), "%h%r%p%".to_string()]);
    }

    #[test]
    fn build_filter_sql_supports_exact_mode() {
        let columns = vec![ColumnMeta::with_basic(
            "name",
            "varchar(64)",
            "",
            false,
            false,
        )];
        let request = TablePageRequest {
            page: None,
            page_size: None,
            offset: None,
            include_total: None,
            filter: Some(TablePageFilter {
                query: "Needle".into(),
                columns: vec![],
                mode: Some("exact".into()),
                relation: None,
                column_filters: Vec::new(),
            }),
            sort: None,
        };

        let (sql, values) = build_filter_sql(&columns, &request);

        assert_eq!(sql, " WHERE (CAST(`name` AS CHAR) = ?)");
        assert_eq!(values, vec!["Needle"]);
    }

    #[test]
    fn build_filter_sql_supports_continuous_mode_without_subsequence_pattern() {
        let columns = vec![ColumnMeta::with_basic(
            "name",
            "varchar(64)",
            "",
            false,
            false,
        )];
        let request = TablePageRequest {
            page: None,
            page_size: None,
            offset: None,
            include_total: None,
            filter: Some(TablePageFilter {
                query: "Hrp".into(),
                columns: vec![],
                mode: Some("continuous".into()),
                relation: None,
                column_filters: Vec::new(),
            }),
            sort: None,
        };

        let (sql, values) = build_filter_sql(&columns, &request);

        assert_eq!(
            sql,
            " WHERE ((LOWER(CAST(`name` AS CHAR)) LIKE ? ESCAPE '\\\\'))"
        );
        assert_eq!(values, vec!["%hrp%"]);
    }

    #[test]
    fn build_filter_sql_supports_column_value_lists_and_conditions() {
        let mut level = ColumnMeta::with_basic("level", "int(11)", "", false, false);
        level.data_type = Some("int".into());
        let columns = vec![
            ColumnMeta::with_basic("kind", "varchar(32)", "", false, true),
            level,
            ColumnMeta::with_basic("name", "varchar(64)", "", false, true),
        ];
        let request = TablePageRequest {
            page: None,
            page_size: None,
            offset: None,
            include_total: None,
            filter: Some(TablePageFilter {
                query: String::new(),
                columns: vec![],
                mode: None,
                relation: None,
                column_filters: vec![
                    ColumnFilter {
                        column: "kind".into(),
                        values: vec!["1".into(), "2".into()],
                        include_null: true,
                        operator: String::new(),
                        value: String::new(),
                    },
                    ColumnFilter {
                        column: "level".into(),
                        values: vec![],
                        include_null: false,
                        operator: "gte".into(),
                        value: "50".into(),
                    },
                    ColumnFilter {
                        column: "name".into(),
                        values: vec![],
                        include_null: false,
                        operator: "contains".into(),
                        value: "Hero_1".into(),
                    },
                    ColumnFilter {
                        column: "nonexistent".into(),
                        values: vec!["x".into()],
                        include_null: false,
                        operator: String::new(),
                        value: String::new(),
                    },
                ],
            }),
            sort: None,
        };

        let (sql, binds) = build_filter_sql(&columns, &request);
        assert_eq!(
            sql,
            " WHERE ((CAST(`kind` AS CHAR) IN (?, ?) OR `kind` IS NULL) AND (`level` IS NOT NULL AND `level` >= CAST(? AS DECIMAL(65, 10))) AND LOWER(CAST(`name` AS CHAR)) LIKE ? ESCAPE '\\\\')"
        );
        assert_eq!(binds, vec!["1", "2", "50", "%hero\\_1%"]);
    }

    #[test]
    fn build_where_uses_all_identity_columns() {
        let mut identity = HashMap::new();
        identity.insert("id".into(), "1".into());
        identity.insert("name`part".into(), "demo".into());

        let (sql, mut values) = build_where(&identity).expect("identity is valid");
        values.sort();

        assert!(sql.contains("`id` <=> ?"));
        assert!(sql.contains("`name``part` <=> ?"));
        assert_eq!(values, vec!["1", "demo"]);
    }

    #[test]
    fn build_nullable_where_distinguishes_sql_null_from_empty_text() {
        let identity = HashMap::from([
            ("empty".to_string(), Some(String::new())),
            ("missing".to_string(), None),
        ]);

        let (sql, values) = build_nullable_where(&identity).expect("nullable identity is valid");

        assert_eq!(sql, "`empty` <=> ? AND `missing` IS NULL");
        assert_eq!(values, vec![String::new()]);
    }

    #[test]
    fn escape_like_pattern_escapes_wildcards_and_backslashes() {
        assert_eq!(escape_like_pattern("a%b_c\\d"), "%a\\%b\\_c\\\\d%");
    }

    #[test]
    fn build_value_search_sql_batches_all_columns_for_one_table() {
        let table = TableMeta {
            primary_key_order: Vec::new(),
            table_name: "player`profile".into(),
            table_comment: String::new(),
            columns: vec![
                ColumnMeta::with_basic("nickname", "varchar(64)", "", false, false),
                ColumnMeta::with_basic("remark`text", "text", "", false, true),
                ColumnMeta::with_basic("avatar", "blob", "", false, true),
            ],
        };

        let (sql, bind_count) = build_value_search_sql(&table).expect("columns are searchable");

        assert!(sql.contains("FROM `player``profile`"));
        assert!(sql.contains("AS matched_column"));
        assert!(sql.contains("AS preview_value"));
        assert!(sql.contains("UNION ALL"));
        assert!(sql.contains("SELECT matched_column, preview_value FROM ("));
        assert!(sql.contains("LOWER(CAST(`nickname` AS CHAR)) LIKE ? ESCAPE '\\\\'"));
        assert!(sql.contains("LOWER(CAST(`remark``text` AS CHAR)) LIKE ? ESCAPE '\\\\'"));
        assert!(!sql.contains("`avatar`"));
        assert!(!sql.starts_with('('));
        assert_eq!(sql.matches(" LIMIT 1").count(), 2);
        assert_eq!(bind_count, 2);
    }

    #[test]
    fn build_value_search_column_sql_selects_preview_for_one_column() {
        let table = TableMeta {
            primary_key_order: Vec::new(),
            table_name: "player`profile".into(),
            table_comment: String::new(),
            columns: Vec::new(),
        };
        let column = ColumnMeta::with_basic("remark`text", "text", "", false, true);

        let sql = build_value_search_column_sql(&table, &column).expect("column is searchable");

        assert_eq!(
            sql,
            "SELECT CAST(`remark``text` AS CHAR) AS preview_value FROM `player``profile` WHERE CAST(`remark``text` AS CHAR) LIKE ? ESCAPE '\\\\' LIMIT 1"
        );
    }

    #[test]
    #[ignore = "requires scripts/perf/mysql-fixture.ps1 and DBSCOUT_TEST_MYSQL_URL"]
    fn mysql_schema_batch_plan_does_not_scan_unrelated_databases() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let url = std::env::var("DBSCOUT_TEST_MYSQL_URL")
                    .expect("use the isolated MySQL fixture");
                let pool = connect_database(&url, None).await.unwrap();
                let database = format!("dbscout_schema_plan_{}", uuid::Uuid::new_v4().simple());
                sqlx::query(&format!("CREATE DATABASE `{database}`"))
                    .execute(&pool)
                    .await
                    .unwrap();
                sqlx::query(&format!(
                    "CREATE TABLE `{database}`.`target` (id INT PRIMARY KEY)"
                ))
                .execute(&pool)
                .await
                .unwrap();
                let mut plans = Vec::new();
                for query in [build_schema_batch_sql(1), build_schema_comments_sql(1)] {
                    let sql = format!("EXPLAIN {query}");
                    plans.push(
                        sqlx::query(&sql)
                            .bind(&database)
                            .bind("target")
                            .fetch_all(&pool)
                            .await,
                    );
                }
                sqlx::query(&format!("DROP DATABASE `{database}`"))
                    .execute(&pool)
                    .await
                    .unwrap();
                pool.close().await;
                for row in plans.into_iter().flat_map(Result::unwrap) {
                    let extra =
                        mysql_text::string(&row, row.len() - 1).expect("EXPLAIN Extra text");
                    assert!(
                        !extra.contains("Scanned all databases"),
                        "opening one table must not scan other databases: {extra}"
                    );
                }
            });
    }

    #[test]
    fn batch_schema_sql_bounds_columns_and_comments_without_metadata_joins() {
        let sql = super::build_schema_batch_sql(3);
        let comments = super::build_schema_comments_sql(3);

        assert!(sql.contains("information_schema.COLUMNS AS C"));
        assert!(!sql.contains("JOIN"));
        assert!(sql.contains("C.TABLE_NAME IN (?, ?, ?)"));
        assert!(sql.contains("C.TABLE_SCHEMA = ?"));
        assert!(comments.contains("information_schema.TABLES"));
        assert!(comments.contains("TABLE_COMMENT"));
        assert!(comments.contains("TABLE_SCHEMA = ? AND TABLE_NAME IN (?, ?, ?)"));
        assert_eq!(sql.matches('?').count(), 4);
        assert_eq!(comments.matches('?').count(), 4);
    }

    #[test]
    fn table_list_size_uses_string_transport_for_mysql_numeric_expressions() {
        assert!(list_tables_sql()
            .contains("CAST(COALESCE(DATA_LENGTH, 0) + COALESCE(INDEX_LENGTH, 0) AS CHAR)"));
        assert_eq!(
            parse_mysql_data_size(" 18446744073709551615 "),
            Some(u64::MAX)
        );
        assert_eq!(parse_mysql_data_size("not-a-number"), None);
    }

    #[test]
    fn value_search_pattern_trims_and_rejects_empty_queries() {
        assert_eq!(
            value_search_pattern("  a%b_c\\d  "),
            Some("%a\\%b\\_c\\\\d%".into())
        );
        assert_eq!(value_search_pattern("   "), None);
    }

    #[test]
    fn value_search_patterns_only_build_contiguous_contains() {
        assert_eq!(value_search_patterns("  hrp  "), vec!["%hrp%".to_string()]);
        assert_eq!(value_search_patterns("h"), vec!["%h%".to_string()]);
    }

    #[test]
    fn value_search_patterns_normalize_case_for_database_search() {
        assert_eq!(
            value_search_patterns("  Alice  "),
            vec!["%alice%".to_string()]
        );
    }

    #[test]
    fn value_search_preview_keeps_a_late_contiguous_match_visible() {
        let value = format!("{}prefixAbC21020suffix", "前".repeat(90));

        let preview = value_search_preview(&value, "ABC21020", 80);

        assert!(preview.chars().count() <= 80);
        assert!(preview.to_lowercase().contains("abc21020"));
    }

    #[test]
    fn default_generated_extra_is_supported_as_expression_default_not_generated_column() {
        assert_eq!(
            column_support("json", "DEFAULT_GENERATED", &None),
            (false, true, None)
        );
        assert_eq!(
            column_support(
                "datetime",
                "DEFAULT_GENERATED on update CURRENT_TIMESTAMP",
                &None
            ),
            (false, true, None)
        );
        for extra in ["VIRTUAL GENERATED", "STORED GENERATED", "PERSISTENT GENERATED"] {
            let (generated, supported, reason) = column_support("int", extra, &None);
            assert!(generated, "{extra} should be marked generated");
            assert!(!supported, "{extra} should be unsupported for edit");
            assert!(reason.is_some());
        }
        let (generated, supported, reason) =
            column_support("int", "VIRTUAL GENERATED", &Some("a + 1".into()));
        assert!(generated);
        assert!(!supported);
        assert!(reason.is_some());

        assert_eq!(
            infer_default_mode(
                &Some("_utf8mb4'[]'".into()),
                "json",
                "DEFAULT_GENERATED"
            ),
            "expression"
        );
        assert_eq!(
            infer_default_mode(
                &Some("json_array()".into()),
                "json",
                "DEFAULT_GENERATED"
            ),
            "expression"
        );
    }

    #[test]
    fn mysql_string_defaults_are_literal_even_when_they_look_like_expressions() {
        for value in ["score(2)", "CURRENT_TIMESTAMP", "CURRENT_TIMESTAMP(6)", "NULL", "uuid()", ""] {
            assert_eq!(infer_default_mode(&Some(value.into()), "varchar", ""), "value", "{value}");
        }
        for value in ["current_timestamp", "CURRENT_TIMESTAMP()", "CURRENT_TIMESTAMP(6)"] {
            assert_eq!(infer_default_mode(&Some(value.into()), "datetime", ""), "expression");
        }
        assert_eq!(infer_default_mode(&None, "varchar", ""), "none");
    }
}
