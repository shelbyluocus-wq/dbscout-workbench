//! What an AI tool may ask of a table page, and the shape rows come back in.
//!
//! `Records` is the original control-endpoint contract (one object per row) and
//! stays the default for existing local clients. `Compact` names the columns
//! once and sends each row as an array, which is what language models get.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::types::*;

pub const MAX_PAGE_SIZE: u32 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowLayout {
    Records,
    Compact,
}

impl RowLayout {
    pub fn from_args(args: &Value) -> Self {
        match args.get("layout").and_then(Value::as_str) {
            Some("compact") => Self::Compact,
            _ => Self::Records,
        }
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct ReadArgs {
    offset: Option<u64>,
    limit: Option<u64>,
    columns: Option<Vec<String>>,
    filters: Vec<FilterArg>,
    sort: Option<SortArg>,
}

#[derive(Debug, Deserialize)]
struct FilterArg {
    column: String,
    op: String,
    #[serde(default)]
    value: Value,
    #[serde(default)]
    values: Vec<Value>,
}

#[derive(Debug, Deserialize)]
struct SortArg {
    column: String,
    #[serde(default)]
    descending: bool,
}

/// A checked page request. Unknown columns and incomplete conditions are errors
/// here, because the shared filter builder skips them and would answer with
/// rows that do not match.
#[derive(Debug)]
pub struct TableRead {
    pub offset: u64,
    pub limit: u32,
    pub layout: RowLayout,
    /// Columns in the answer, primary keys included; `None` means all.
    projection: Option<Vec<String>>,
    filters: Vec<ColumnFilter>,
    sort: Option<TablePageSort>,
}

impl TableRead {
    pub fn parse(args: &Value, table: &TableMeta) -> Result<Self, String> {
        let layout = RowLayout::from_args(args);
        let args: ReadArgs = serde_json::from_value(args.clone())
            .map_err(|error| format!("读取参数无效：{error}"))?;
        let projection = args
            .columns
            .map(|names| project(table, &names))
            .transpose()?;
        Ok(Self {
            offset: args.offset.unwrap_or(0),
            limit: args
                .limit
                .map_or(MAX_PAGE_SIZE, |limit| limit.clamp(1, u64::from(MAX_PAGE_SIZE)) as u32),
            layout,
            projection,
            filters: args
                .filters
                .into_iter()
                .map(|filter| column_filter(table, filter))
                .collect::<Result<_, _>>()?,
            sort: args
                .sort
                .map(|sort| {
                    Ok::<_, String>(TablePageSort {
                        column_name: known_column(table, &sort.column)?,
                        descending: sort.descending,
                        stable: true,
                    })
                })
                .transpose()?,
        })
    }

    pub fn is_filtered(&self) -> bool {
        !self.filters.is_empty()
    }

    /// The table as the query needs to see it: only the requested columns plus
    /// those the filters and the sort look at.
    pub fn scope(&self, table: &TableMeta) -> TableMeta {
        let Some(projection) = &self.projection else {
            return table.clone();
        };
        let needed = projection
            .iter()
            .chain(self.filters.iter().map(|filter| &filter.column))
            .chain(self.sort.iter().map(|sort| &sort.column_name))
            .collect::<HashSet<_>>();
        let mut scoped = table.clone();
        scoped
            .columns
            .retain(|column| needed.contains(&column.column_name));
        scoped
    }

    pub fn request(&self) -> TablePageRequest {
        TablePageRequest {
            page: Some(1),
            // Read one look-ahead row so hasMore is exact even when the returned
            // page happens to be completely full.
            page_size: Some(self.limit.saturating_add(1)),
            offset: Some(self.offset),
            include_total: Some(false),
            filter: self.is_filtered().then(|| TablePageFilter {
                column_filters: self.filters.clone(),
                ..TablePageFilter::default()
            }),
            sort: self.sort.clone(),
        }
    }

    pub fn page_value(
        &self,
        database: &str,
        table: &TableMeta,
        mut rows: Vec<HashMap<String, String>>,
        mut null_cells: Vec<Vec<String>>,
        backend_has_more: bool,
        total_rows: Option<u64>,
    ) -> Value {
        let has_more = rows.len() > self.limit as usize || backend_has_more;
        rows.truncate(self.limit as usize);
        null_cells.resize(rows.len(), Vec::new());
        let columns = self
            .projection
            .clone()
            .unwrap_or_else(|| column_names(table));
        let primary_keys = crate::db::primary_keys(table);
        let next_offset = self.offset.saturating_add(rows.len() as u64);
        let warning = primary_keys
            .is_empty()
            .then_some("该表没有主键；分页期间若数据同时发生变化，可能出现重复或遗漏行");
        let returned = rows.len();
        if self.layout == RowLayout::Compact {
            let mut value = json!({
                "tableName": table.table_name,
                "primaryKeys": primary_keys,
                "returnedRowCount": returned,
                "nextOffset": next_offset,
                "hasMore": has_more,
                "columns": columns,
                "rows": compact_rows(&columns, &rows, &null_cells),
            });
            if let Some(total) = total_rows {
                value["totalRows"] = json!(total);
            }
            if let Some(warning) = warning {
                value["consistencyWarning"] = json!(warning);
            }
            return value;
        }
        if self.projection.is_some() {
            let kept = columns.iter().collect::<HashSet<_>>();
            for row in &mut rows {
                row.retain(|name, _| kept.contains(name));
            }
            for names in &mut null_cells {
                names.retain(|name| kept.contains(name));
            }
        }
        json!({
            "tableName": table.table_name,
            "tableComment": table.table_comment,
            "columns": columns,
            "primaryKeys": primary_keys,
            "offset": self.offset,
            "limit": self.limit,
            "returnedRowCount": returned,
            "nextOffset": next_offset,
            "hasMore": has_more,
            "totalRows": total_rows,
            "references": super::db_bridge::row_references(database, table, &rows, None),
            "rows": rows,
            "nullCells": null_cells,
            "consistencyWarning": warning,
        })
    }

    pub fn session_page_value(
        &self,
        database: &str,
        table: &TableMeta,
        page: TableSessionPage,
    ) -> Value {
        let total_rows = page.total_rows_exact.then_some(page.total_rows);
        self.page_value(
            database,
            table,
            page.rows,
            page.null_cells,
            page.has_more,
            total_rows,
        )
    }
}

fn column_names(table: &TableMeta) -> Vec<String> {
    table
        .columns
        .iter()
        .map(|column| column.column_name.clone())
        .collect()
}

fn known_column(table: &TableMeta, name: &str) -> Result<String, String> {
    table
        .columns
        .iter()
        .find(|column| column.column_name.eq_ignore_ascii_case(name.trim()))
        .map(|column| column.column_name.clone())
        .ok_or_else(|| {
            format!(
                "表 {} 没有字段「{name}」，可用字段：{}",
                table.table_name,
                column_names(table).join("、")
            )
        })
}

/// Primary keys always come along: without them a row cannot be located again.
fn project(table: &TableMeta, names: &[String]) -> Result<Vec<String>, String> {
    let mut wanted = crate::db::primary_keys(table);
    for name in names {
        let name = known_column(table, name)?;
        if !wanted.contains(&name) {
            wanted.push(name);
        }
    }
    if names.is_empty() {
        return Err("columns 不能为空；读取全部字段时请省略".into());
    }
    Ok(wanted)
}

fn column_filter(table: &TableMeta, filter: FilterArg) -> Result<ColumnFilter, String> {
    let column = known_column(table, &filter.column)?;
    let op = filter.op.as_str();
    let mut out = ColumnFilter {
        column: column.clone(),
        ..ColumnFilter::default()
    };
    match op {
        "isEmpty" | "isNotEmpty" => out.operator = op.into(),
        "isNull" => out.include_null = true,
        // As a value list, so an empty string is a value rather than "no filter".
        "eq" | "in" => {
            let values = if op == "eq" {
                vec![filter.value]
            } else {
                filter.values
            };
            if values.is_empty() {
                return Err(format!("字段「{column}」的 in 条件需要非空 values"));
            }
            for value in values {
                if op == "in" && value.is_null() {
                    out.include_null = true;
                } else {
                    out.values.push(scalar(&column, op, &value)?);
                }
            }
        }
        "neq" | "contains" | "notContains" | "startsWith" | "gt" | "gte" | "lt" | "lte" => {
            out.operator = op.into();
            out.value = scalar(&column, op, &filter.value)?;
            if out.value.is_empty() {
                return Err(format!(
                    "字段「{column}」的 {op} 条件需要非空 value；判断空值请用 isEmpty / isNotEmpty / isNull"
                ));
            }
        }
        _ => return Err(format!("不支持的筛选方式：{op}")),
    }
    Ok(out)
}

fn scalar(column: &str, op: &str, value: &Value) -> Result<String, String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(flag) => Ok(u8::from(*flag).to_string()),
        _ => Err(format!("字段「{column}」的 {op} 条件需要文字或数字 value")),
    }
}

pub fn compact_rows(
    columns: &[String],
    rows: &[HashMap<String, String>],
    null_cells: &[Vec<String>],
) -> Vec<Value> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let nulls = null_cells
                .get(index)
                .map(|names| names.iter().collect::<HashSet<_>>())
                .unwrap_or_default();
            columns
                .iter()
                .map(|column| match row.get(column) {
                    Some(value) if !nulls.contains(column) => Value::String(value.clone()),
                    _ => Value::Null,
                })
                .collect()
        })
        .collect()
}

pub fn sample_value(
    layout: RowLayout,
    database: &str,
    table: &TableMeta,
    rows: Vec<HashMap<String, String>>,
    null_cells: &[Vec<String>],
) -> Value {
    if layout == RowLayout::Compact {
        let columns = column_names(table);
        return json!({
            "tableName": table.table_name,
            "primaryKeys": crate::db::primary_keys(table),
            "rows": compact_rows(&columns, &rows, null_cells),
            "columns": columns,
        });
    }
    json!({
        "tableName": table.table_name,
        "references": super::db_bridge::row_references(database, table, &rows, None),
        "rows": rows,
    })
}

pub fn tables_value(
    layout: RowLayout,
    tables: impl Iterator<Item = (String, String)>,
) -> Value {
    if layout == RowLayout::Compact {
        return json!({
            "columns": ["tableName", "tableComment"],
            "rows": tables.map(|(name, comment)| json!([name, comment])).collect::<Vec<_>>(),
        });
    }
    tables
        .map(|(name, comment)| json!({ "tableName": name, "tableComment": comment }))
        .collect()
}

/// `reference` only repeats a match's own fields for the assistant's links.
pub fn matches_value(layout: RowLayout, mut matches: Vec<Value>) -> Value {
    if layout == RowLayout::Compact {
        for item in matches.iter_mut().filter_map(Value::as_object_mut) {
            item.remove("reference");
        }
    }
    Value::Array(matches)
}

/// Repeated result names (`SELECT a.id, b.id`) get `#2`, `#3`, so that neither
/// value hides the other.
pub fn unique_names(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut counts = HashMap::<String, usize>::new();
    names
        .map(|name| {
            let count = counts.entry(name.clone()).or_default();
            *count += 1;
            if *count == 1 {
                name
            } else {
                format!("{name}#{count}")
            }
        })
        .collect()
}

/// A model cannot use a large blob; its length says enough.
fn without_large_binary(mut value: Value) -> Value {
    if value["kind"] == "binary" && value["length"].as_u64() > Some(256) {
        if let Some(cell) = value.as_object_mut() {
            cell.remove("base64");
        }
    }
    value
}

/// `rows` may hold one row past `limit`, which only proves there was more.
pub fn query_value(
    layout: RowLayout,
    columns: Vec<String>,
    mut rows: Vec<Vec<Value>>,
    limit: u32,
) -> Value {
    let truncated = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let returned = rows.len();
    let rows = match layout {
        RowLayout::Compact => rows
            .into_iter()
            .map(|row| row.into_iter().map(without_large_binary).collect())
            .collect::<Vec<_>>(),
        RowLayout::Records => rows
            .into_iter()
            .map(|row| Value::Object(columns.iter().cloned().zip(row).collect::<Map<_, _>>()))
            .collect(),
    };
    json!({
        "columns": columns,
        "rows": rows,
        "returnedRowCount": returned,
        "truncated": truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player() -> TableMeta {
        TableMeta {
            primary_key_order: Vec::new(),
            table_name: "player".into(),
            table_comment: "玩家表".into(),
            columns: vec![
                ColumnMeta::with_basic("id", "bigint", "玩家ID", true, false),
                ColumnMeta::with_basic("name", "varchar(64)", "名称", false, false),
                ColumnMeta::with_basic("level", "int", "等级", false, true),
            ],
        }
    }

    fn row(id: &str, name: &str) -> HashMap<String, String> {
        HashMap::from([
            ("id".into(), id.into()),
            ("name".into(), name.into()),
            ("level".into(), String::new()),
        ])
    }

    fn parse(args: Value) -> Result<TableRead, String> {
        TableRead::parse(&args, &player())
    }

    #[test]
    fn arguments_allow_large_offsets_and_cap_each_response() {
        let read = parse(json!({ "offset": 4_500_000_000_u64, "limit": 9_999 })).unwrap();
        assert_eq!((read.offset, read.limit), (4_500_000_000, 1_000));
    }

    #[test]
    fn records_expose_the_next_offset_and_keep_the_original_fields() {
        let read = parse(json!({ "offset": 10, "limit": 2 })).unwrap();
        let rows = vec![row("11", "A"), row("12", "B"), row("13", "C")];
        let value = read.page_value("game_db", &player(), rows, Vec::new(), false, Some(13));
        assert_eq!(value["returnedRowCount"], 2);
        assert_eq!(value["nextOffset"], 12);
        assert_eq!(value["hasMore"], true);
        assert_eq!(value["totalRows"], 13);
        assert_eq!(value["primaryKeys"][0], "id");
        assert_eq!(value["rows"][0]["name"], "A");
        assert_eq!(value["references"][0]["rowKey"], "id=11");
        assert_eq!(value["nullCells"], json!([[], []]));
        assert!(value["consistencyWarning"].is_null());
    }

    #[test]
    fn compact_pages_tell_null_from_an_empty_string() {
        let read = parse(json!({ "layout": "compact" })).unwrap();
        let rows = vec![row("1", ""), row("2", "B")];
        let nulls = vec![vec!["level".into()], vec![]];
        let value = read.page_value("game_db", &player(), rows, nulls, false, None);
        assert_eq!(value["columns"], json!(["id", "name", "level"]));
        assert_eq!(value["rows"], json!([["1", "", null], ["2", "B", ""]]));
        assert!(value.get("references").is_none() && value.get("nullCells").is_none());
    }

    #[test]
    fn projection_keeps_keys_and_fetches_what_filters_need_without_returning_it() {
        let read = parse(json!({
            "layout": "compact", "columns": ["NAME"],
            "filters": [{ "column": "level", "op": "gte", "value": 10 }],
        }))
        .unwrap();
        let scoped = read.scope(&player());
        assert_eq!(column_names(&scoped), ["id", "name", "level"]);
        let value = read.page_value("game_db", &scoped, vec![row("1", "A")], vec![], false, None);
        assert_eq!(value["columns"], json!(["id", "name"]));
        assert_eq!(value["rows"], json!([["1", "A"]]));
    }

    #[test]
    fn conditions_that_would_be_skipped_are_errors() {
        for (args, message) in [
            (json!({ "filters": [{ "column": "lv", "op": "eq", "value": 1 }] }), "可用字段：id、name、level"),
            (json!({ "filters": [{ "column": "name", "op": "contains", "value": "" }] }), "非空 value"),
            (json!({ "filters": [{ "column": "name", "op": "in", "values": [] }] }), "非空 values"),
            (json!({ "filters": [{ "column": "name", "op": "like", "value": "a" }] }), "不支持的筛选方式"),
            (json!({ "filters": [{ "column": "name", "op": "eq" }] }), "文字或数字"),
            (json!({ "sort": { "column": "lv" } }), "没有字段"),
            (json!({ "columns": ["lv"] }), "没有字段"),
            (json!({ "columns": [] }), "不能为空"),
        ] {
            let error = parse(args.clone()).unwrap_err();
            assert!(error.contains(message), "{args}: {error}");
        }
    }

    #[test]
    fn repeated_query_columns_keep_both_values_and_a_cut_result_says_so() {
        let names = unique_names(["id", "id", "n"].into_iter().map(String::from));
        assert_eq!(names, ["id", "id#2", "n"]);
        let rows = vec![vec![json!(1), json!(2), json!(3)]; 2];
        let records = query_value(RowLayout::Records, names.clone(), rows.clone(), 2);
        assert_eq!(records["rows"][0], json!({ "id": 1, "id#2": 2, "n": 3 }));
        assert_eq!(records["truncated"], false);
        let cut = query_value(RowLayout::Compact, names, rows, 1);
        assert_eq!(cut["rows"], json!([[1, 2, 3]]));
        assert_eq!(cut["truncated"], true);
        let blob = |length| json!({ "kind": "binary", "length": length, "base64": "AA==" });
        let blobs = query_value(
            RowLayout::Compact,
            vec!["a".into(), "b".into()],
            vec![vec![blob(16), blob(9_000)]],
            1,
        );
        assert_eq!(blobs["rows"][0][0], blob(16));
        assert_eq!(blobs["rows"][0][1], json!({ "kind": "binary", "length": 9_000 }));
    }

    #[test]
    fn a_stable_sort_ends_with_the_primary_key_in_the_same_direction() {
        let read = parse(json!({ "sort": { "column": "level", "descending": true } })).unwrap();
        let sql = crate::clickhouse::build_read_page_sql("game_db", &player(), &read.request());
        assert!(sql.contains("\"level\" DESC, \"id\" DESC"), "{sql}");
    }

    /// The whole path against a real server: filters, stable paging over ties,
    /// projection and NULLs.
    #[tokio::test]
    #[ignore = "requires DBSCOUT_TEST_MYSQL_URL pointing at an isolated MySQL fixture"]
    async fn filtered_and_sorted_pages_cover_every_mysql_row_once() {
        let url = std::env::var("DBSCOUT_TEST_MYSQL_URL").unwrap();
        let pool = sqlx::MySqlPool::connect(&url).await.unwrap();
        let database = format!("table_read_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE `{database}`")).execute(&pool).await.unwrap();
        sqlx::query(&format!(
            "CREATE TABLE `{database}`.player (id bigint PRIMARY KEY, name varchar(64) NOT NULL, level int NULL)"
        ))
        .execute(&pool)
        .await
        .unwrap();
        let values = (1..=500)
            .map(|id| {
                let level = if id % 10 == 0 { "NULL".into() } else { (id % 3).to_string() };
                let name = if id % 7 == 0 { String::new() } else { format!("英雄{id}") };
                format!("({id},'{name}',{level})")
            })
            .collect::<Vec<_>>()
            .join(",");
        sqlx::query(&format!("INSERT INTO `{database}`.player VALUES {values}"))
            .execute(&pool)
            .await
            .unwrap();
        let table = crate::db::read_schema(&pool, &database, "player").await.unwrap();
        let fetch = |args: Value| {
            let (pool, database, table) = (&pool, &database, &table);
            async move {
                let read = TableRead::parse(&args, table).unwrap();
                let scoped = read.scope(table);
                let page = crate::db::read_db_page_in_database(
                    pool, database, &scoped, "test", &read.request(),
                )
                .await
                .unwrap();
                read.session_page_value(database, &scoped, page)
            }
        };

        let mut seen = Vec::new();
        let mut offset = 0;
        loop {
            let page = fetch(json!({
                "layout": "compact", "offset": offset, "limit": 37, "columns": ["name"],
                "filters": [{ "column": "level", "op": "in", "values": [1, 2, null] }],
                "sort": { "column": "level", "descending": true },
            }))
            .await;
            assert_eq!(page["columns"], json!(["id", "name"]));
            for row in page["rows"].as_array().unwrap() {
                seen.push(row[0].as_str().unwrap().parse::<u32>().unwrap());
            }
            offset = page["nextOffset"].as_u64().unwrap();
            if page["hasMore"] == false {
                break;
            }
        }
        let count = seen.len();
        seen.sort_unstable();
        seen.dedup();
        let expected = (1..=500).filter(|id| id % 10 == 0 || id % 3 != 0).collect::<Vec<u32>>();
        assert_eq!((count, seen), (expected.len(), expected));

        for (filter, total) in [
            (json!({ "column": "name", "op": "eq", "value": "" }), 71),
            (json!({ "column": "level", "op": "isNull" }), 50),
            (json!({ "column": "level", "op": "gte", "value": 2 }), 150),
            (json!({ "column": "name", "op": "eq", "value": "英雄12" }), 1),
        ] {
            let page = fetch(json!({ "layout": "compact", "filters": [filter.clone()] })).await;
            assert_eq!(page["returnedRowCount"], total, "{filter}");
        }
        sqlx::query(&format!("DROP DATABASE `{database}`")).execute(&pool).await.unwrap();
    }
}
