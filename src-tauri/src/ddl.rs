use std::collections::{HashMap, HashSet};

use crate::db::escape_ident;
use crate::mysql_column_types::{normalize_data_type, supports_table_design};
use crate::types::*;

fn design_source(current: &TableDesignMeta) -> &TableDesignSource {
    &current.source
}

fn source_matches(
    current: &TableDesignMeta,
    connection_id: &str,
    database: &str,
    table_name: &str,
) -> bool {
    current.source.connection_id == connection_id
        && current.source.database == database
        && current.source.table_name == table_name
}

fn validate_identifier(value: &str) -> Result<(), String> {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return Err("identifier must not be empty".into());
    };
    if !(first == '_' || first.is_ascii_alphabetic()) {
        return Err(format!("invalid identifier: {value}"));
    }
    if chars.any(|ch| !(ch == '_' || ch.is_ascii_alphanumeric())) {
        return Err(format!("invalid identifier: {value}"));
    }
    Ok(())
}

fn format_expression_default(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("default expression must not be empty".into());
    }
    let upper = trimmed.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CURRENT_TIMESTAMP"
            | "CURRENT_TIMESTAMP()"
            | "CURRENT_DATE"
            | "CURRENT_DATE()"
            | "CURRENT_TIME"
            | "CURRENT_TIME()"
    ) {
        return Ok(trimmed.to_string());
    }
    let unwrapped = trimmed
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .map(str::trim)
        .unwrap_or(trimmed);
    let unwrapped_upper = unwrapped.to_ascii_uppercase();
    if matches!(
        unwrapped_upper.as_str(),
        "CURRENT_TIMESTAMP"
            | "CURRENT_TIMESTAMP()"
            | "CURRENT_DATE"
            | "CURRENT_DATE()"
            | "CURRENT_TIME"
            | "CURRENT_TIME()"
            | "JSON_ARRAY()"
            | "JSON_OBJECT()"
            | "UUID()"
    ) {
        return Ok(format!("({unwrapped})"));
    }
    Err("default expression is not allowed".into())
}

pub(crate) fn sql_string(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

fn needs_length(data_type: &str) -> bool {
    matches!(
        normalize_data_type(data_type).as_str(),
        "char" | "varchar" | "binary" | "varbinary" | "bit"
    )
}

fn supports_scale(data_type: &str) -> bool {
    matches!(
        normalize_data_type(data_type).as_str(),
        "decimal" | "numeric" | "dec" | "fixed"
    )
}

fn has_type_modifier(column_type: &str, modifier: &str) -> bool {
    let suffix = column_type.rsplit_once(')').map_or(column_type, |(_, rest)| rest);
    suffix.split_whitespace().any(|part| part.eq_ignore_ascii_case(modifier))
}

fn supports_unsigned_modifier(data_type: &str) -> bool {
    matches!(
        normalize_data_type(data_type).as_str(),
        "tinyint"
            | "smallint"
            | "mediumint"
            | "int"
            | "integer"
            | "bigint"
            | "decimal"
            | "numeric"
            | "dec"
            | "fixed"
            | "float"
            | "double"
            | "real"
    )
}

fn supports_auto_increment(data_type: &str) -> bool {
    matches!(
        normalize_data_type(data_type).as_str(),
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint"
    )
}

fn has_auto_increment_extra(extra: &str) -> bool {
    extra
        .replace(',', " ")
        .split_whitespace()
        .any(|part| part.eq_ignore_ascii_case("auto_increment"))
}

fn requested_unsigned(draft: &ColumnDesignDraft) -> Result<Option<bool>, String> {
    let inline_unsigned = has_type_modifier(&draft.data_type, "unsigned");
    let inline_signed = has_type_modifier(&draft.data_type, "signed");
    if (inline_unsigned && inline_signed)
        || (inline_unsigned && draft.unsigned == Some(false))
        || (inline_signed && draft.unsigned == Some(true))
    {
        return Err(format!("conflicting signed/unsigned settings for column: {}", draft.name));
    }
    Ok(draft.unsigned.or(if inline_unsigned {
        Some(true)
    } else if inline_signed {
        Some(false)
    } else {
        None
    }))
}

pub fn column_type_sql(draft: &ColumnDesignDraft) -> Result<String, String> {
    let unsigned = requested_unsigned(draft)?.unwrap_or(false);
    if unsigned && !supports_unsigned_modifier(&draft.data_type) {
        return Err(format!("type {} does not support unsigned", draft.data_type));
    }
    let base = column_base_type_sql(draft)?;
    Ok(if unsigned { format!("{base} unsigned") } else { base })
}

fn column_base_type_sql(draft: &ColumnDesignDraft) -> Result<String, String> {
    validate_identifier(&draft.name)?;
    let data_type = normalize_data_type(&draft.data_type);
    if !supports_table_design(&data_type) {
        return Err(format!("unsupported type: {}", draft.data_type));
    }
    if needs_length(&data_type) {
        let length = draft
            .length
            .ok_or_else(|| format!("type {data_type} requires length"))?;
        if length == 0 {
            return Err(format!("type {data_type} requires positive length"));
        }
        return Ok(format!("{data_type}({length})"));
    }
    if supports_scale(&data_type) {
        if let Some(length) = draft.length {
            if length == 0 {
                return Err(format!("type {data_type} requires positive precision"));
            }
            if let Some(scale) = draft.scale {
                return Ok(format!("{data_type}({length},{scale})"));
            }
            return Ok(format!("{data_type}({length})"));
        }
    }
    Ok(data_type)
}

pub(crate) fn column_type_definition_sql(
    draft: &ColumnDesignDraft,
    current: &ColumnDesignMeta,
) -> Result<String, String> {
    let generated_type = column_type_sql(&effective_draft(current, draft))?;
    let current_draft = current_as_draft(current);
    if !current.column_type.trim().is_empty() && column_type_sql(&current_draft)? == generated_type
    {
        return Ok(current.column_type.trim().to_string());
    }
    Ok(generated_type)
}

fn default_sql(draft: &ColumnDesignDraft) -> Result<String, String> {
    let data_type = normalize_data_type(&draft.data_type);
    if draft.default_mode.trim().eq_ignore_ascii_case("value")
        && matches!(
            data_type.as_str(),
            "tinytext" | "text" | "mediumtext" | "longtext"
                | "tinyblob" | "blob" | "mediumblob" | "longblob" | "json"
        )
    {
        return Err(format!(
            "字段「{}」的 {} 不支持当前固定默认值写法，请将默认值模式改为「无」（清空默认值输入框无效）",
            draft.name, data_type.to_ascii_uppercase()
        ));
    }
    match draft.default_mode.trim().to_ascii_lowercase().as_str() {
        "" | "none" => Ok(String::new()),
        "null" => {
            if draft.primary_key || !draft.nullable {
                Err("NULL default requires a nullable non-primary-key column".into())
            } else {
                Ok(" DEFAULT NULL".into())
            }
        }
        "value" => Ok(format!(
            " DEFAULT {}",
            sql_string(draft.default_value.as_deref().unwrap_or_default())
        )),
        "expression" => {
            let value = draft.default_value.as_deref().unwrap_or_default().trim();
            let formatted = format_expression_default(value)?;
            Ok(format!(" DEFAULT {formatted}"))
        }
        other => Err(format!("unsupported default mode: {other}")),
    }
}

fn effective_auto_increment(current: &ColumnDesignMeta, draft: &ColumnDesignDraft) -> bool {
    draft
        .auto_increment
        .unwrap_or_else(|| has_auto_increment_extra(&current.extra))
}

fn safe_column_extra_sql(draft: &ColumnDesignDraft, current: &ColumnDesignMeta) -> String {
    if effective_auto_increment(current, draft) {
        " AUTO_INCREMENT".into()
    } else {
        String::new()
    }
}

pub fn validate_engine(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "innodb" => Ok("InnoDB".into()),
        "myisam" => Ok("MyISAM".into()),
        "memory" => Ok("MEMORY".into()),
        "archive" => Ok("ARCHIVE".into()),
        "csv" => Ok("CSV".into()),
        _ => Err(format!("不支持的存储引擎: {trimmed}")),
    }
}

pub fn validate_charset_token(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 {
        return Err(format!("{label}格式无效: {trimmed}"));
    }
    if !trimmed.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return Err(format!("{label}格式无效: {trimmed}"));
    }
    Ok(trimmed.to_string())
}

pub fn normalize_index_type(raw: &str) -> Result<&'static str, String> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "" | "INDEX" | "NORMAL" => Ok("INDEX"),
        "UNIQUE" => Ok("UNIQUE"),
        "FULLTEXT" => Ok("FULLTEXT"),
        other => Err(format!("不支持的索引类型: {other}")),
    }
}

fn resolve_index_columns(
    index: &TableIndexDraft,
    draft: &TableDesignDraft,
) -> Result<Vec<String>, String> {
    if index.columns.is_empty() {
        return Err(format!("索引「{}」至少需要选择一个字段", index.name));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(index.columns.len());
    for col in &index.columns {
        let trimmed = col.trim();
        let Some(matched) = draft
            .columns
            .iter()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(trimmed))
        else {
            return Err(format!(
                "索引「{}」引用了不存在的字段: {}",
                index.name, col
            ));
        };
        let key = matched.name.to_ascii_lowercase();
        if !seen.insert(key) {
            return Err(format!(
                "索引「{}」包含重复字段: {}",
                index.name, matched.name
            ));
        }
        out.push(matched.name.clone());
    }
    Ok(out)
}

pub fn create_index_definition_sql(
    index: &TableIndexDraft,
    draft: &TableDesignDraft,
) -> Result<String, String> {
    validate_identifier(&index.name)?;
    if index.name.eq_ignore_ascii_case("PRIMARY") {
        return Err("索引名不能为 PRIMARY".into());
    }
    let index_type = normalize_index_type(&index.index_type)?;
    let columns = resolve_index_columns(index, draft)?;
    let cols_sql = columns
        .iter()
        .map(|col| format!("`{}`", escape_ident(col)))
        .collect::<Vec<_>>()
        .join(", ");
    let prefix = match index_type {
        "UNIQUE" => "UNIQUE KEY",
        "FULLTEXT" => "FULLTEXT KEY",
        _ => "KEY",
    };
    let comment_sql = if index.comment.is_empty() {
        String::new()
    } else {
        format!(" COMMENT {}", sql_string(&index.comment))
    };
    Ok(format!(
        "{prefix} `{}` ({cols_sql}){comment_sql}",
        escape_ident(index.name.trim())
    ))
}

pub fn column_definition_sql(
    draft: &ColumnDesignDraft,
    current: &ColumnDesignMeta,
) -> Result<String, String> {
    if let Some(definition) = current.live_definition.as_deref() {
        if !column_attributes_changed(current, draft)? {
            return crate::schema_comment::replace_comment(definition, &draft.comment);
        }
    }
    let column_type = column_type_definition_sql(draft, current)?;
    let nullable_sql = if draft.primary_key || !draft.nullable {
        "NOT NULL"
    } else {
        "NULL"
    };
    let default_sql = default_sql(draft)?;
    let extra_sql = safe_column_extra_sql(draft, current);
    let comment_sql = if draft.comment.is_empty() {
        String::new()
    } else {
        format!(" COMMENT {}", sql_string(&draft.comment))
    };
    Ok(format!(
        "{column_type} {nullable_sql}{default_sql}{extra_sql}{comment_sql}"
    ))
}

fn canonical_source(source: &TableDesignSource) -> String {
    format!(
        "{}|{}|{}",
        source.connection_id, source.database, source.table_name
    )
}

fn canonical_meta(current: &TableDesignMeta) -> String {
    let columns = current
        .columns
        .iter()
        .map(|column| {
            format!(
                "{}:{}:{}:{:?}:{:?}:{}:{}:{:?}:{}:{:?}:{}:{}:{}:{:?}",
                column.ordinal,
                column.column_name,
                column.column_type,
                column.length,
                column.scale,
                column.is_nullable,
                column.is_primary_key,
                column.primary_key_ordinal,
                column.default_mode,
                column.default_value,
                column.column_comment,
                column.extra,
                column.is_generated,
                column.generation_expression,
            )
        })
        .collect::<Vec<_>>()
        .join(";");
    let indexes = current
        .indexes
        .iter()
        .map(|idx| {
            format!(
                "{}:{}:{}:{}",
                idx.name,
                idx.index_type,
                idx.columns.join(","),
                idx.comment
            )
        })
        .collect::<Vec<_>>()
        .join(";");
    format!(
        "source={}|comment={}|engine={}|charset={}|collation={}|columns={columns}|indexes={indexes}",
        canonical_source(design_source(current)),
        current.table_comment,
        current.engine,
        current.charset,
        current.collation
    )
}

fn canonical_draft(draft: &TableDesignDraft) -> String {
    let columns = draft
        .columns
        .iter()
        .map(|column| {
            format!(
                "{}>{}:{}:{:?}:{:?}:{}:{}:{:?}:{}:{:?}:{}:{:?}:{:?}:{}:{}",
                column.original_name,
                column.name,
                normalize_data_type(&column.data_type),
                column.length,
                column.scale,
                column.nullable,
                column.primary_key,
                column.primary_key_ordinal,
                column.default_mode,
                column.default_value,
                column.comment,
                column.unsigned,
                column.auto_increment,
                has_type_modifier(&column.data_type, "unsigned"),
                has_type_modifier(&column.data_type, "signed"),
            )
        })
        .collect::<Vec<_>>()
        .join(";");
    let indexes = draft
        .indexes
        .as_ref()
        .map(|list| {
            list.iter()
                .map(|idx| {
                    format!(
                        "{}>{}:{}:{}:{}",
                        idx.original_name,
                        idx.name,
                        idx.index_type,
                        idx.columns.join(","),
                        idx.comment
                    )
                })
                .collect::<Vec<_>>()
                .join(";")
        })
        .unwrap_or_default();
    format!(
        "comment={}|engine={:?}|charset={:?}|collation={:?}|columns={columns}|indexes={indexes}",
        draft.table_comment, draft.engine, draft.charset, draft.collation
    )
}

pub fn schema_signature(current: &TableDesignMeta) -> String {
    format!("schema:{}", canonical_meta(current))
}

pub fn preview_signature(
    current: &TableDesignMeta,
    draft: &TableDesignDraft,
    statements: &[String],
) -> String {
    format!(
        "preview:{}|{}|sql={}",
        schema_signature(current),
        canonical_draft(draft),
        statements.join(";")
    )
}

fn parse_type_parts(column_type: &str) -> (String, Option<u64>, Option<u64>) {
    let raw = column_type.trim();
    if let Some(open) = raw.find('(') {
        if let Some(close) = raw[open + 1..].find(')').map(|offset| open + 1 + offset) {
            let data_type = raw[..open].trim().to_ascii_lowercase();
            let inner = &raw[open + 1..close];
            let mut parts = inner.split(',').map(|part| part.trim().parse::<u64>().ok());
            return (data_type, parts.next().flatten(), parts.next().flatten());
        }
    }
    (raw.to_ascii_lowercase(), None, None)
}

fn type_display_name(t: &str) -> &'static str {
    match t {
        "char" => "定长字符串(CHAR)",
        "varchar" => "变长字符串(VARCHAR)",
        "binary" => "定长二进制(BINARY)",
        "varbinary" => "变长二进制(VARBINARY)",
        "tinyint" => "极小整数(TINYINT)",
        "smallint" => "小整数(SMALLINT)",
        "mediumint" => "中等整数(MEDIUMINT)",
        "int" | "integer" => "整数(INT)",
        "bigint" => "大整数(BIGINT)",
        "float" => "单精度浮点数(FLOAT)",
        "double" => "双精度浮点数(DOUBLE)",
        "decimal" | "numeric" | "dec" | "fixed" => "定点数(DECIMAL)",
        "tinytext" => "极短文本(TINYTEXT)",
        "text" => "文本(TEXT)",
        "mediumtext" => "中等文本(MEDIUMTEXT)",
        "longtext" => "长文本(LONGTEXT)",
        "tinyblob" => "极短二进制(TINYBLOB)",
        "blob" => "二进制(BLOB)",
        "mediumblob" => "中等二进制(MEDIUMBLOB)",
        "longblob" => "长二进制(LONGBLOB)",
        "date" => "日期(DATE)",
        "datetime" => "日期时间(DATETIME)",
        "timestamp" => "时间戳(TIMESTAMP)",
        "time" => "时间(TIME)",
        "year" => "年份(YEAR)",
        "json" => "JSON",
        "bool" | "boolean" => "布尔(BOOL)",
        "enum" => "枚举(ENUM)",
        "set" => "集合(SET)",
        "bit" => "位字段(BIT)",
        _ => "未知类型",
    }
}

/* ---------- 中文差异描述生成 ---------- */

fn column_type_display(data_type: &str, length: Option<u64>, scale: Option<u64>) -> String {
    let t = normalize_data_type(data_type);
    if length.is_some() && scale.is_some() {
        format!(
            "{}({}.{})",
            type_display_name(&t),
            length.unwrap(),
            scale.unwrap()
        )
    } else if let Some(len) = length {
        format!("{}({})", type_display_name(&t), len)
    } else {
        type_display_name(&t).into()
    }
}

fn column_type_display_from_sql(column_type: &str) -> String {
    let (data_type, length, scale) = parse_type_parts(column_type);
    let display = column_type_display(&data_type, length, scale);
    if has_type_modifier(column_type, "unsigned") {
        format!("{display} UNSIGNED")
    } else {
        display
    }
}

fn build_human_descriptions(
    current: &TableDesignMeta,
    draft: &TableDesignDraft,
) -> Result<Vec<String>, String> {
    let mut descriptions = Vec::new();
    let draft_lookup: std::collections::HashMap<String, &ColumnDesignDraft> = draft
        .columns
        .iter()
        .map(|c| (c.original_name.to_ascii_lowercase(), c))
        .collect();
    let mut pk_changes = Vec::new();
    let mut pk_added = Vec::new();
    let mut pk_removed = Vec::new();

    // 1. 表备注
    if current.table_comment != draft.table_comment {
        if draft.table_comment.is_empty() {
            descriptions.push("✏️ 清除表备注".into());
        } else if current.table_comment.is_empty() {
            descriptions.push(format!("✏️ 设置表备注：{}", draft.table_comment));
        } else {
            descriptions.push(format!(
                "✏️ 修改表备注：{} → {}",
                current.table_comment, draft.table_comment
            ));
        }
    }

    for current_column in &current.columns {
        if !draft_lookup.contains_key(&current_column.column_name.to_ascii_lowercase()) {
            descriptions.push(format!(
                "🗑️ 删除字段「{}」（字段数据将被永久删除）",
                current_column.column_name
            ));
        }
    }

    // 2. 逐字段比较
    for (_idx, current_column) in current.columns.iter().enumerate() {
        let Some(draft_column) = draft_lookup.get(&current_column.column_name.to_ascii_lowercase())
        else {
            continue;
        };
        if current_column.is_generated || !current_column.is_supported {
            continue;
        }
        let col_name = &draft_column.name;
        let mut col_changes = Vec::new();

        // 字段名
        if current_column.column_name != draft_column.name {
            col_changes.push(format!(
                "字段名 {} → {}",
                current_column.column_name, draft_column.name
            ));
        }

        // 类型
        let current_type_sql = column_type_sql(&current_as_draft(current_column))?;
        let effective_type_sql = column_type_sql(&effective_draft(current_column, draft_column))?;
        if current_type_sql != effective_type_sql {
            let old_type_display = column_type_display_from_sql(&current_column.column_type);
            let new_type_display = column_type_display_from_sql(&effective_type_sql);
            col_changes.push(format!("类型 {} → {}", old_type_display, new_type_display));
        }

        // 允许 NULL
        if current_column.is_nullable != draft_column.nullable {
            if draft_column.nullable {
                col_changes.push("改为允许 NULL（空值）".into());
            } else {
                col_changes.push("改为不允许 NULL（必填）".into());
            }
        }

        // 自增
        let old_auto_inc = has_auto_increment_extra(&current_column.extra);
        let new_auto_inc = effective_auto_increment(current_column, draft_column);
        if old_auto_inc != new_auto_inc {
            col_changes.push(if new_auto_inc {
                "开启自增 (AUTO_INCREMENT)".into()
            } else {
                "关闭自增 (AUTO_INCREMENT)".into()
            });
        }

        // 主键
        if current_column.is_primary_key != draft_column.primary_key {
            if draft_column.primary_key {
                pk_added.push(col_name.as_str());
            } else {
                pk_removed.push(col_name.as_str());
            }
        }

        // 默认值
        let old_default = default_display(current_column);
        let new_default = draft_default_display(draft_column);
        if old_default != new_default {
            if new_default == "无默认值" {
                col_changes.push(format!("清除默认值（原：{}）", old_default));
            } else if old_default == "无默认值" {
                col_changes.push(format!("设置默认值：{}", new_default));
            } else {
                col_changes.push(format!("默认值 {} → {}", old_default, new_default));
            }
        }

        // 备注
        if current_column.column_comment != draft_column.comment {
            if draft_column.comment.is_empty() {
                col_changes.push("清除字段备注".into());
            } else if current_column.column_comment.is_empty() {
                col_changes.push(format!("设置字段备注：{}", draft_column.comment));
            } else {
                col_changes.push(format!("修改字段备注"));
            }
        }

        if !col_changes.is_empty() {
            let display_name = if current_column.column_name != draft_column.name {
                format!(
                    "{}（原名：{}）",
                    draft_column.name, current_column.column_name
                )
            } else {
                col_name.clone()
            };
            descriptions.push(format!(
                "🔧 修改字段「{}」：{}",
                display_name,
                col_changes.join("；")
            ));
        }
    }

    // Newly-added columns (empty original_name) → "新增字段" descriptions (#6).
    for draft_column in &draft.columns {
        if !draft_column.original_name.trim().is_empty() {
            continue;
        }
        let effective = effective_draft(&empty_column_meta(), draft_column);
        let type_display = column_type_display_from_sql(&column_type_sql(&effective)?);
        let mut parts = vec![format!("类型 {}", type_display)];
        if effective.nullable {
            parts.push("允许 NULL".into());
        } else {
            parts.push("NOT NULL".into());
        }
        if effective.primary_key {
            parts.push("主键".into());
        }
        if effective.auto_increment.unwrap_or(false) {
            parts.push("自增".into());
        }
        descriptions.push(format!(
            "➕ 新增字段「{}」：{}",
            effective.name,
            parts.join("；")
        ));
    }

    // 3. 主键变更汇总
    if !pk_added.is_empty() {
        pk_changes.push(format!("新增主键：{}", pk_added.join("、")));
    }
    if !pk_removed.is_empty() {
        pk_changes.push(format!("取消主键：{}", pk_removed.join("、")));
    }
    if !pk_changes.is_empty() {
        descriptions.push(format!("🔑 {}", pk_changes.join("；")));
    }

    // 4. 索引变更
    if let Some(draft_indexes) = &draft.indexes {
        let (dropped_indexes, added_indexes) = diff_indexes(current, draft, draft_indexes)?;
        for name in dropped_indexes {
            descriptions.push(format!("🗑️ 删除索引「{}」", name));
        }
        for idx in added_indexes {
            let kind = normalize_index_type(&idx.index_type)?;
            let cols = resolve_index_columns(idx, draft)?;
            descriptions.push(format!(
                "📇 新增索引「{}」：{} ({})",
                idx.name.trim(),
                kind,
                cols.join(", ")
            ));
        }
    }

    // 5. 表选项变更
    if let Some(engine) = draft.engine.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !engine.eq_ignore_ascii_case(&current.engine) {
            descriptions.push(format!(
                "⚙️ 存储引擎：{} → {}",
                if current.engine.is_empty() { "(默认)" } else { &current.engine },
                validate_engine(engine)?
            ));
        }
    }
    let next_charset = draft.charset.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let next_collation = draft.collation.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if next_charset.is_some_and(|cs| !cs.eq_ignore_ascii_case(&current.charset))
        || next_collation.is_some_and(|col| !col.eq_ignore_ascii_case(&current.collation))
    {
        descriptions.push(format!(
            "⚙️ 字符集/排序规则：{} / {}",
            next_charset.unwrap_or(&current.charset),
            next_collation.unwrap_or(&current.collation)
        ));
    }

    Ok(descriptions)
}

fn default_display(column: &ColumnDesignMeta) -> String {
    match column.default_mode.to_ascii_lowercase().as_str() {
        "null" => "NULL".into(),
        "value" => column.default_value.as_deref().unwrap_or("(空)").into(),
        "expression" => column.default_value.as_deref().unwrap_or("(表达式)").into(),
        _ => "无默认值".into(),
    }
}

fn draft_default_display(column: &ColumnDesignDraft) -> String {
    match column.default_mode.to_ascii_lowercase().as_str() {
        "null" => "NULL".into(),
        "value" => column.default_value.as_deref().unwrap_or("(空)").into(),
        "expression" => column.default_value.as_deref().unwrap_or("(表达式)").into(),
        _ => "无默认值".into(),
    }
}

/* ---------- 原有辅助函数 ---------- */

fn effective_draft(current: &ColumnDesignMeta, draft: &ColumnDesignDraft) -> ColumnDesignDraft {
    let mut out = draft.clone();
    let (parsed_data_type, parsed_length, parsed_scale) = parse_type_parts(&current.column_type);
    if out.data_type.trim().is_empty() {
        out.data_type = if current.data_type.trim().is_empty() {
            parsed_data_type
        } else {
            current.data_type.clone()
        };
    }
    if out.length.is_none() {
        out.length = current.length.or(parsed_length);
    }
    if out.scale.is_none() {
        out.scale = current.scale.or(parsed_scale);
    }
    if out.unsigned.is_none()
        && !has_type_modifier(&out.data_type, "unsigned")
        && !has_type_modifier(&out.data_type, "signed")
        && supports_unsigned_modifier(&out.data_type)
    {
        out.unsigned = Some(has_type_modifier(&current.column_type, "unsigned"));
    }
    out
}

pub(crate) fn validate_draft_shape(current: &TableDesignMeta, draft: &TableDesignDraft) -> Result<(), String> {
    validate_identifier(&current.table_name)?;
    if draft.columns.is_empty() {
        return Err("table must keep at least one column".into());
    }
    let mut seen_names = HashSet::new();
    let mut seen_originals = HashSet::new();
    let resolved_primary_key_ordinals = resolved_primary_key_ordinals(draft);
    let primary_key_count = draft.columns.iter().filter(|column| column.primary_key).count();
    let seen_primary_key_ordinals = resolved_primary_key_ordinals
        .values()
        .copied()
        .collect::<HashSet<_>>();
    if seen_primary_key_ordinals.len() != primary_key_count
        || (1..=primary_key_count as u32)
            .any(|ordinal| !seen_primary_key_ordinals.contains(&ordinal))
    {
        return Err("primary key ordinals must be consecutive starting at 1".into());
    }
    let current_names = current
        .columns
        .iter()
        .map(|column| column.column_name.to_ascii_lowercase())
        .collect::<HashSet<_>>();
    let current_lookup = current
        .columns
        .iter()
        .map(|column| (column.column_name.to_ascii_lowercase(), column))
        .collect::<HashMap<_, _>>();

    for column in &draft.columns {
        // An empty original_name marks a newly-added column (ADD COLUMN). The
        // name itself must still be a valid, non-empty identifier (#6).
        if column.original_name.trim().is_empty() {
            validate_identifier(&column.name)?;
        } else {
            validate_identifier(&column.original_name)?;
            validate_identifier(&column.name)?;
        }
        let name_key = column.name.to_ascii_lowercase();
        if !seen_names.insert(name_key) {
            return Err(format!("duplicate column name: {}", column.name));
        }
        let original_key = column.original_name.to_ascii_lowercase();
        // Only track non-empty original names for the drop-column check; new
        // columns share the empty-string key and must not collide with each
        // other, which the name-key check above already prevents.
        if !original_key.is_empty() && !seen_originals.insert(original_key.clone()) {
            return Err(format!(
                "duplicate original column name: {}",
                column.original_name
            ));
        }
        if !original_key.is_empty() && !current_names.contains(&original_key) {
            return Err(format!("unknown original column: {}", column.original_name));
        }
    }

    if let Some(engine) = draft.engine.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        validate_engine(engine)?;
    }
    if let Some(charset) = draft.charset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        validate_charset_token(charset, "字符集")?;
    }
    if let Some(collation) = draft.collation.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        validate_charset_token(collation, "排序规则")?;
    }

    let mut leading_index_cols: HashSet<String> = HashSet::new();
    if let Some(indexes) = &draft.indexes {
        let mut seen_index_names = HashSet::new();
        for index in indexes {
            validate_identifier(&index.name)?;
            if index.name.eq_ignore_ascii_case("PRIMARY") {
                return Err("索引名不能为 PRIMARY".into());
            }
            if !seen_index_names.insert(index.name.trim().to_ascii_lowercase()) {
                return Err(format!("索引名重复: {}", index.name));
            }
            normalize_index_type(&index.index_type)?;
            let cols = resolve_index_columns(index, draft)?;
            if let Some(first) = cols.first() {
                leading_index_cols.insert(first.to_ascii_lowercase());
            }
        }
    }

    let (existing_order_changed, current_predecessors, draft_predecessors) =
        existing_order_diff(current, draft);

    let mut auto_increment_count = 0usize;
    for column in &draft.columns {
        let current_column = if column.original_name.trim().is_empty() {
            None
        } else {
            Some(
                current_lookup
                    .get(&column.original_name.to_ascii_lowercase())
                    .copied()
                    .ok_or_else(|| format!("unknown original column: {}", column.name))?,
            )
        };
        let needs_position = current_column.is_some_and(|_| {
            let original_key = column.original_name.to_ascii_lowercase();
            existing_order_changed
                && current_predecessors.get(&original_key) != draft_predecessors.get(&original_key)
        });
        if let Some(cur) = current_column {
            if cur.is_generated || !cur.is_supported {
                if unsupported_column_changed(cur, column) || needs_position {
                    return Err(format!(
                        "unsupported column cannot be edited: {}",
                        cur.column_name
                    ));
                }
                continue;
            }
        }

        let effective = match current_column {
            // New column: no current metadata to inherit from.
            None => effective_draft(&empty_column_meta(), column),
            Some(cur) => effective_draft(cur, column),
        };
        column_type_sql(&effective)?;
        if effective.primary_key && effective.nullable {
            return Err(format!(
                "primary key column must be NOT NULL: {}",
                effective.name
            ));
        }
        let effective_type = normalize_data_type(&effective.data_type);
        if matches!(effective_type.as_str(), "enum" | "set")
            && current_column
                .map(|current| normalize_data_type(&current.data_type) != effective_type)
                .unwrap_or(true)
        {
            return Err(format!(
                "{effective_type} columns require a value list and cannot be newly created in table design V1: {}",
                effective.name
            ));
        }
        let is_auto_inc = current_column
            .map(|current| effective_auto_increment(current, &effective))
            .unwrap_or_else(|| effective.auto_increment.unwrap_or(false));
        if is_auto_inc {
            auto_increment_count += 1;
            if auto_increment_count > 1 {
                return Err("一张表最多只能有一个自增(AUTO_INCREMENT)字段".into());
            }
            if !supports_auto_increment(&effective.data_type) {
                return Err(format!(
                    "auto_increment column must remain an integer type: {}",
                    effective.name
                ));
            }
            if effective.nullable {
                return Err(format!(
                    "auto_increment 字段必须为非空(NOT NULL): {}",
                    effective.name
                ));
            }
            let default_mode = effective.default_mode.trim().to_ascii_lowercase();
            if !default_mode.is_empty() && default_mode != "none" {
                return Err(format!(
                    "auto_increment 字段不能同时设置默认值: {}",
                    effective.name
                ));
            }
            let has_key = effective.primary_key
                || (draft.indexes.is_some()
                    && leading_index_cols.contains(&effective.name.to_ascii_lowercase()));
            if !has_key {
                return Err(format!(
                    "auto_increment column must remain a primary key: {}",
                    effective.name
                ));
            }
        }
        let should_validate_default = match current_column {
            None => true,
            Some(cur) => column_changed(cur, column)? || needs_position,
        };
        let preserving_definition = match current_column {
            Some(cur) if cur.live_definition.is_some() => !column_attributes_changed(cur, column)?,
            _ => false,
        };
        if should_validate_default && !preserving_definition {
            default_sql(&effective)?;
        }
    }
    Ok(())
}

/// A blank `ColumnDesignMeta` used as the "current" state for newly-added
/// columns so the shared definition helpers have something to diff against.
pub(crate) fn empty_column_meta() -> ColumnDesignMeta {
    ColumnDesignMeta {
        ordinal: 0,
        column_name: String::new(),
        column_type: String::new(),
        data_type: String::new(),
        length: None,
        scale: None,
        is_nullable: true,
        is_primary_key: false,
        primary_key_ordinal: None,
        default_mode: String::new(),
        default_value: None,
        column_comment: String::new(),
        extra: String::new(),
        generation_expression: None,
        live_definition: None,
        is_generated: false,
        is_supported: true,
        unsupported_reason: None,
    }
}

pub(crate) fn current_as_draft(column: &ColumnDesignMeta) -> ColumnDesignDraft {
    let (parsed_data_type, parsed_length, parsed_scale) = parse_type_parts(&column.column_type);
    ColumnDesignDraft {
        original_name: column.column_name.clone(),
        name: column.column_name.clone(),
        data_type: if column.data_type.trim().is_empty() {
            parsed_data_type
        } else {
            column.data_type.clone()
        },
        length: column.length.or(parsed_length),
        unsigned: Some(has_type_modifier(&column.column_type, "unsigned")),
        auto_increment: Some(has_auto_increment_extra(&column.extra)),
        scale: column.scale.or(parsed_scale),
        nullable: column.is_nullable,
        primary_key: column.is_primary_key,
        primary_key_ordinal: column.primary_key_ordinal,
        default_mode: column.default_mode.clone(),
        default_value: column.default_value.clone(),
        comment: column.column_comment.clone(),
    }
}

#[derive(Debug, Clone)]
pub struct TableDesignTypeChange {
    pub source_column_name: String,
    pub target_original_type: String,
    pub target_column: ColumnMeta,
}

/// Returns only existing columns whose SQL type definition changes. Whether
/// the current values actually fit the target type is deliberately checked by
/// `table_design_validation`; DDL generation must not guess from type names.
pub fn table_design_type_changes(
    current: &TableDesignMeta,
    draft: &TableDesignDraft,
) -> Result<Vec<TableDesignTypeChange>, String> {
    validate_draft_shape(current, draft)?;
    let current_lookup = current
        .columns
        .iter()
        .map(|column| (column.column_name.to_ascii_lowercase(), column))
        .collect::<HashMap<_, _>>();
    let mut changes = Vec::new();

    for draft_column in &draft.columns {
        if draft_column.original_name.trim().is_empty() {
            continue;
        }
        let current_column = current_lookup
            .get(&draft_column.original_name.to_ascii_lowercase())
            .ok_or_else(|| format!("unknown original column: {}", draft_column.original_name))?;
        if current_column.is_generated || !current_column.is_supported {
            continue;
        }
        let current_draft = current_as_draft(current_column);
        let effective = effective_draft(current_column, draft_column);
        if column_type_sql(&current_draft)? == column_type_sql(&effective)? {
            continue;
        }

        let target_type = column_type_definition_sql(&effective, current_column)?;
        let mut target_column = ColumnMeta::with_basic(
            effective.name.clone(),
            target_type,
            effective.comment.clone(),
            effective.primary_key,
            if effective.primary_key {
                false
            } else {
                effective.nullable
            },
        );
        // Defaults and AUTO_INCREMENT apply to newly written values, not to
        // the existing source values being converted. Leave them unset so a
        // SQL NULL cannot be mistaken for an omitted insert value.
        target_column.default_mode = None;
        target_column.default_value = None;
        target_column.is_auto_increment = false;
        changes.push(TableDesignTypeChange {
            source_column_name: current_column.column_name.clone(),
            target_original_type: current_column.column_type.clone(),
            target_column,
        });
    }

    Ok(changes)
}

fn normalized_default_mode(mode: &str) -> String {
    let lower = mode.trim().to_ascii_lowercase();
    if lower.is_empty() {
        "none".into()
    } else {
        lower
    }
}

fn normalized_default_value<'a>(mode: &str, value: Option<&'a str>) -> Option<&'a str> {
    match normalized_default_mode(mode).as_str() {
        "none" | "null" => None,
        _ => value,
    }
}

fn unsupported_column_changed(current: &ColumnDesignMeta, draft: &ColumnDesignDraft) -> bool {
    let current_draft = current_as_draft(current);
    let effective = effective_draft(current, draft);
    let type_changed = if supports_table_design(&current_draft.data_type)
        && supports_table_design(&effective.data_type)
    {
        column_type_sql(&current_draft).ok() != column_type_sql(&effective).ok()
    } else {
        (!effective
            .data_type
            .trim()
            .eq_ignore_ascii_case(current_draft.data_type.trim())
            && !effective
                .data_type
                .trim()
                .eq_ignore_ascii_case(current.column_type.trim()))
            || effective.length != current_draft.length
            || effective.scale != current_draft.scale
            || effective.unsigned.unwrap_or(false) != current_draft.unsigned.unwrap_or(false)
    };
    effective.name != current.column_name
        || type_changed
        || current.is_nullable != effective.nullable
        || current.is_primary_key != effective.primary_key
        || has_auto_increment_extra(&current.extra) != effective_auto_increment(current, &effective)
        || normalized_default_mode(&current.default_mode)
            != normalized_default_mode(&effective.default_mode)
        || normalized_default_value(&current.default_mode, current.default_value.as_deref())
            != normalized_default_value(&effective.default_mode, effective.default_value.as_deref())
        || current.column_comment != effective.comment
}

fn column_changed(current: &ColumnDesignMeta, draft: &ColumnDesignDraft) -> Result<bool, String> {
    Ok(current.column_comment != draft.comment || column_attributes_changed(current, draft)?)
}

pub(crate) fn column_attributes_changed(current: &ColumnDesignMeta, draft: &ColumnDesignDraft) -> Result<bool, String> {
    let current_draft = current_as_draft(current);
    let effective = effective_draft(current, draft);
    Ok(effective.name != current.column_name
        || column_type_sql(&current_draft)? != column_type_sql(&effective)?
        || current.is_nullable != effective.nullable
        || current.is_primary_key != effective.primary_key
        || has_auto_increment_extra(&current.extra) != effective_auto_increment(current, &effective)
        || normalized_default_mode(&current.default_mode)
            != normalized_default_mode(&effective.default_mode)
        || normalized_default_value(&current.default_mode, current.default_value.as_deref())
            != normalized_default_value(&effective.default_mode, effective.default_value.as_deref()))
}

fn diff_indexes<'a>(
    current: &TableDesignMeta,
    draft: &TableDesignDraft,
    draft_indexes: &'a [TableIndexDraft],
) -> Result<(Vec<String>, Vec<&'a TableIndexDraft>), String> {
    let current_lookup: HashMap<String, &TableIndexMeta> = current
        .indexes
        .iter()
        .map(|idx| (idx.name.to_ascii_lowercase(), idx))
        .collect();
    let mut kept_originals: HashSet<String> = HashSet::new();
    let mut added_or_modified: Vec<&'a TableIndexDraft> = Vec::new();

    for draft_idx in draft_indexes {
        let orig = draft_idx.original_name.trim();
        let norm_type = normalize_index_type(&draft_idx.index_type)?;
        let resolved_cols = resolve_index_columns(draft_idx, draft)?;
        let unchanged = if orig.is_empty() {
            false
        } else if let Some(cur) = current_lookup.get(&orig.to_ascii_lowercase()) {
            let cur_cols: Vec<String> = cur
                .columns
                .iter()
                .map(|c| c.to_ascii_lowercase())
                .collect();
            let next_cols: Vec<String> = resolved_cols
                .iter()
                .map(|c| c.to_ascii_lowercase())
                .collect();
            cur.name == draft_idx.name.trim()
                && cur.index_type.eq_ignore_ascii_case(norm_type)
                && cur_cols == next_cols
                && cur.comment == draft_idx.comment
        } else {
            false
        };
        if unchanged {
            kept_originals.insert(orig.to_ascii_lowercase());
        } else {
            added_or_modified.push(draft_idx);
        }
    }

    let dropped: Vec<String> = current
        .indexes
        .iter()
        .filter(|cur| !kept_originals.contains(&cur.name.to_ascii_lowercase()))
        .map(|cur| cur.name.clone())
        .collect();
    Ok((dropped, added_or_modified))
}

fn primary_key_original_names_from_meta(current: &TableDesignMeta) -> Vec<String> {
    let mut primary_keys = current
        .columns
        .iter()
        .filter(|column| column.is_primary_key)
        .collect::<Vec<_>>();
    primary_keys.sort_by_key(|column| column.primary_key_ordinal.unwrap_or(column.ordinal));
    primary_keys
        .into_iter()
        .map(|column| column.column_name.to_ascii_lowercase())
        .collect()
}

fn primary_key_original_names_from_draft(draft: &TableDesignDraft) -> Vec<String> {
    let ordinals = resolved_primary_key_ordinals(draft);
    let mut primary_keys = draft
        .columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column.primary_key)
        .collect::<Vec<_>>();
    primary_keys.sort_by_key(|(index, _)| ordinals.get(index).copied().unwrap_or(u32::MAX));
    primary_keys
        .into_iter()
        .map(|(_, column)| column.original_name.to_ascii_lowercase())
        .collect()
}

fn resolved_primary_key_ordinals(draft: &TableDesignDraft) -> HashMap<usize, u32> {
    let mut explicit = draft
        .columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column.primary_key)
        .filter_map(|(index, column)| column.primary_key_ordinal.map(|ordinal| (index, ordinal)))
        .collect::<HashMap<_, _>>();
    let mut next_ordinal = explicit.values().copied().max().unwrap_or(0) + 1;
    for (index, column) in draft.columns.iter().enumerate() {
        if column.primary_key && !explicit.contains_key(&index) {
            explicit.insert(index, next_ordinal);
            next_ordinal += 1;
        }
    }
    explicit
}

pub(crate) fn primary_key_final_names_from_draft(draft: &TableDesignDraft) -> Vec<String> {
    let ordinals = resolved_primary_key_ordinals(draft);
    let mut primary_keys = draft
        .columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column.primary_key)
        .collect::<Vec<_>>();
    primary_keys.sort_by_key(|(index, _)| ordinals.get(index).copied().unwrap_or(u32::MAX));
    primary_keys
        .into_iter()
        .map(|(_, column)| column.name.clone())
        .collect()
}

fn current_existing_order(current: &TableDesignMeta) -> Vec<String> {
    current
        .columns
        .iter()
        .map(|column| column.column_name.to_ascii_lowercase())
        .collect()
}

fn draft_existing_order(draft: &TableDesignDraft) -> Vec<String> {
    draft
        .columns
        .iter()
        .filter_map(|column| {
            let original = column.original_name.trim();
            if original.is_empty() {
                None
            } else {
                Some(original.to_ascii_lowercase())
            }
        })
        .collect()
}

fn predecessor_by_identity(order: &[String]) -> HashMap<String, Option<String>> {
    let mut previous: Option<String> = None;
    let mut out = HashMap::new();
    for name in order {
        out.insert(name.clone(), previous.clone());
        previous = Some(name.clone());
    }
    out
}

fn position_clause(previous_final_name: Option<&str>) -> String {
    match previous_final_name {
        Some(name) => format!(" AFTER `{}`", escape_ident(name)),
        None => " FIRST".into(),
    }
}

fn existing_order_diff(
    current: &TableDesignMeta,
    draft: &TableDesignDraft,
) -> (
    bool,
    HashMap<String, Option<String>>,
    HashMap<String, Option<String>>,
) {
    let retained_originals = draft
        .columns
        .iter()
        .filter_map(|column| {
            let original = column.original_name.trim();
            (!original.is_empty()).then(|| original.to_ascii_lowercase())
        })
        .collect::<HashSet<_>>();
    let current_order = current_existing_order(current)
        .into_iter()
        .filter(|name| retained_originals.contains(name))
        .collect::<Vec<_>>();
    let draft_order = draft_existing_order(draft);
    let current_predecessors = predecessor_by_identity(&current_order);
    let draft_predecessors = predecessor_by_identity(&draft_order);
    let existing_order_changed = current_order != draft_order;
    (existing_order_changed, current_predecessors, draft_predecessors)
}

pub fn build_table_design_statements(
    current: &TableDesignMeta,
    draft: &TableDesignDraft,
) -> Result<Vec<String>, String> {
    validate_draft_shape(current, draft)?;
    validate_identifier(&current.source.database)?;
    let table_name = format!(
        "`{}`.`{}`",
        escape_ident(&current.source.database),
        escape_ident(&current.table_name),
    );
    let mut clauses = Vec::new();

    if let Some(draft_indexes) = &draft.indexes {
        let (dropped_indexes, _) = diff_indexes(current, draft, draft_indexes)?;
        for index_name in dropped_indexes {
            clauses.push(format!("DROP INDEX `{}`", escape_ident(&index_name)));
        }
    }

    let current_lookup = current
        .columns
        .iter()
        .map(|column| (column.column_name.to_ascii_lowercase(), column))
        .collect::<HashMap<_, _>>();
    let retained_originals = draft
        .columns
        .iter()
        .filter_map(|column| {
            let original = column.original_name.trim();
            (!original.is_empty()).then(|| original.to_ascii_lowercase())
        })
        .collect::<HashSet<_>>();
    let (existing_order_changed, current_predecessors, draft_predecessors) =
        existing_order_diff(current, draft);

    let old_pk_identity = primary_key_original_names_from_meta(current);
    let new_pk_identity = primary_key_original_names_from_draft(draft);
    let primary_key_changed = old_pk_identity != new_pk_identity;

    let mut pre_drop_pk_columns: HashSet<String> = HashSet::new();
    if primary_key_changed && !old_pk_identity.is_empty() {
        let mut temp_prev: Option<String> = None;
        for draft_column in &draft.columns {
            if draft_column.original_name.trim().is_empty() {
                temp_prev = Some(draft_column.name.clone());
                continue;
            }
            let original_key = draft_column.original_name.to_ascii_lowercase();
            if let Some(current_column) = current_lookup.get(&original_key) {
                if current_column.is_generated || !current_column.is_supported {
                    temp_prev = Some(current_column.column_name.clone());
                    continue;
                }
                let effective = effective_draft(current_column, draft_column);
                if has_auto_increment_extra(&current_column.extra)
                    && !effective_auto_increment(current_column, &effective)
                {
                    let definition = column_definition_sql(&effective, current_column)?;
                    let needs_position = existing_order_changed
                        && current_predecessors.get(&original_key)
                            != draft_predecessors.get(&original_key);
                    let position_sql = if needs_position {
                        position_clause(temp_prev.as_deref())
                    } else {
                        String::new()
                    };
                    if effective.name != current_column.column_name {
                        clauses.push(format!(
                            "CHANGE COLUMN `{}` `{}` {}{}",
                            escape_ident(&current_column.column_name),
                            escape_ident(&effective.name),
                            definition,
                            position_sql,
                        ));
                    } else {
                        clauses.push(format!(
                            "MODIFY COLUMN `{}` {}{}",
                            escape_ident(&effective.name),
                            definition,
                            position_sql,
                        ));
                    }
                    pre_drop_pk_columns.insert(original_key);
                }
                temp_prev = Some(effective.name);
            }
        }
        clauses.push("DROP PRIMARY KEY".to_string());
    }

    for current_column in &current.columns {
        if !retained_originals.contains(&current_column.column_name.to_ascii_lowercase()) {
            clauses.push(format!(
                "DROP COLUMN `{}`",
                escape_ident(&current_column.column_name)
            ));
        }
    }

    let mut previous_final_name: Option<String> = None;
    for draft_column in &draft.columns {
        if draft_column.original_name.trim().is_empty() {
            let effective = effective_draft(&empty_column_meta(), draft_column);
            let definition = column_definition_sql(&effective, &empty_column_meta())?;
            clauses.push(format!(
                "ADD COLUMN `{}` {}{}",
                escape_ident(&effective.name),
                definition,
                position_clause(previous_final_name.as_deref()),
            ));
            previous_final_name = Some(effective.name);
            continue;
        }

        let original_key = draft_column.original_name.to_ascii_lowercase();
        let current_column = current_lookup
            .get(&original_key)
            .ok_or_else(|| format!("unknown original column: {}", draft_column.original_name))?;
        if current_column.is_generated || !current_column.is_supported {
            previous_final_name = Some(current_column.column_name.clone());
            continue;
        }
        let effective = effective_draft(current_column, draft_column);
        if pre_drop_pk_columns.contains(&original_key) {
            previous_final_name = Some(effective.name);
            continue;
        }
        let needs_position = existing_order_changed
            && current_predecessors.get(&original_key) != draft_predecessors.get(&original_key);
        let position_sql = if needs_position {
            position_clause(previous_final_name.as_deref())
        } else {
            String::new()
        };
        if column_changed(current_column, draft_column)? || needs_position {
            let definition = column_definition_sql(&effective, current_column)?;
            if effective.name != current_column.column_name {
                clauses.push(format!(
                    "CHANGE COLUMN `{}` `{}` {}{}",
                    escape_ident(&current_column.column_name),
                    escape_ident(&effective.name),
                    definition,
                    position_sql,
                ));
            } else {
                clauses.push(format!(
                    "MODIFY COLUMN `{}` {}{}",
                    escape_ident(&effective.name),
                    definition,
                    position_sql,
                ));
            }
        }
        previous_final_name = Some(effective.name);
    }

    let new_pk = primary_key_final_names_from_draft(draft);
    if primary_key_changed && !new_pk.is_empty() {
        clauses.push(format!(
            "ADD PRIMARY KEY ({})",
            new_pk
                .iter()
                .map(|name| format!("`{}`", escape_ident(name)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    if let Some(draft_indexes) = &draft.indexes {
        let (_, added_indexes) = diff_indexes(current, draft, draft_indexes)?;
        for idx in added_indexes {
            let kind = normalize_index_type(&idx.index_type)?;
            let cols = resolve_index_columns(idx, draft)?;
            let cols_sql = cols
                .iter()
                .map(|col| format!("`{}`", escape_ident(col)))
                .collect::<Vec<_>>()
                .join(", ");
            let prefix = match kind {
                "UNIQUE" => "ADD UNIQUE INDEX",
                "FULLTEXT" => "ADD FULLTEXT INDEX",
                _ => "ADD INDEX",
            };
            let comment_sql = if idx.comment.is_empty() {
                String::new()
            } else {
                format!(" COMMENT {}", sql_string(&idx.comment))
            };
            clauses.push(format!(
                "{prefix} `{}` ({cols_sql}){comment_sql}",
                escape_ident(idx.name.trim())
            ));
        }
    }

    if let Some(engine) = draft.engine.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let normalized_engine = validate_engine(engine)?;
        if !normalized_engine.eq_ignore_ascii_case(&current.engine) {
            clauses.push(format!("ENGINE = {normalized_engine}"));
        }
    }

    let next_charset = draft.charset.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let next_collation = draft.collation.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let charset_changed = next_charset.is_some_and(|cs| !cs.eq_ignore_ascii_case(&current.charset));
    let collation_changed = next_collation.is_some_and(|col| !col.eq_ignore_ascii_case(&current.collation));
    if charset_changed || collation_changed {
        let effective_charset = next_charset
            .or_else(|| (!current.charset.is_empty()).then_some(current.charset.as_str()));
        if let Some(cs) = effective_charset {
            let cs = validate_charset_token(cs, "字符集")?;
            if let Some(col) = next_collation {
                let col = validate_charset_token(col, "排序规则")?;
                clauses.push(format!("DEFAULT CHARACTER SET = {cs} COLLATE = {col}"));
            } else {
                clauses.push(format!("DEFAULT CHARACTER SET = {cs}"));
            }
        }
    }

    if current.table_comment != draft.table_comment {
        clauses.push(format!("COMMENT = {}", sql_string(&draft.table_comment)));
    }

    if clauses.is_empty() {
        Ok(Vec::new())
    } else {
        Ok(vec![format!(
            "ALTER TABLE {table_name} {}",
            clauses.join(", ")
        )])
    }
}

pub fn preview_table_design_change(
    current: &TableDesignMeta,
    draft: &TableDesignDraft,
) -> Result<TableDesignPreview, String> {
    let statements = build_table_design_statements(current, draft)?;
    let schema_signature = schema_signature(current);
    let preview_signature = preview_signature(current, draft, &statements);
    let human_descriptions = build_human_descriptions(current, draft)?;

    Ok(TableDesignPreview {
        signature: preview_signature.clone(),
        preview_signature: preview_signature.clone(),
        source_signature: schema_signature.clone(),
        schema_signature,
        has_changes: !statements.is_empty() || !human_descriptions.is_empty(),
        statements,
        warnings: Vec::new(),
        conflicts: Vec::new(),
        human_descriptions,
    })
}

pub(crate) fn preview_edit(current: &TableDesignMeta, edit: &TableDesignEdit) -> Result<TableDesignPreview, String> {
    match edit {
        TableDesignEdit::Design(draft) => preview_table_design_change(current, draft),
        TableDesignEdit::Comment(edit) => crate::schema_comment::preview(current, edit),
    }
}

pub fn verify_table_design_apply(
    current: &TableDesignMeta,
    request: &ApplyTableDesignRequest,
) -> Result<TableDesignPreview, String> {
    if !source_matches(
        current,
        &request.connection_id,
        &request.database,
        &request.table_name,
    ) {
        return Err("source mismatch for table design apply".into());
    }
    let Some(provided_preview_signature) = request
        .preview_signature
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    else {
        return Err("preview signature is required before applying table design".into());
    };
    let preview = preview_edit(current, &request.draft)?;
    let provided_schema_signature = request
        .schema_signature
        .as_deref()
        .or(request.source_signature.as_deref());
    let Some(provided_schema_signature) =
        provided_schema_signature.filter(|value| !value.trim().is_empty())
    else {
        return Err("schema signature is required before applying table design".into());
    };
    if provided_schema_signature != preview.schema_signature {
        return Err("schema signature mismatch; refresh the table design preview".into());
    }
    if provided_preview_signature != preview.preview_signature {
        return Err("preview signature mismatch; refresh the table design preview".into());
    }
    Ok(preview)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> TableDesignSource {
        TableDesignSource {
            connection_id: "mysql-1".into(),
            database: "game_db".into(),
            table_name: "player".into(),
        }
    }

    fn col(
        name: &str,
        column_type: &str,
        nullable: bool,
        primary_key: bool,
        comment: &str,
    ) -> ColumnDesignMeta {
        ColumnDesignMeta {
            ordinal: 1,
            column_name: name.into(),
            column_type: column_type.into(),
            data_type: column_type.split('(').next().unwrap_or(column_type).into(),
            length: None,
            scale: None,
            is_nullable: nullable,
            is_primary_key: primary_key,
            primary_key_ordinal: None,
            default_mode: "none".into(),
            default_value: None,
            column_comment: comment.into(),
            extra: String::new(),
            generation_expression: None,
            live_definition: None,
            is_generated: false,
            is_supported: true,
            unsupported_reason: None,
        }
    }

    fn meta() -> TableDesignMeta {
        TableDesignMeta {
            source: source(),
            table_name: "player".into(),
            table_comment: "玩家账号表".into(),
            engine: "InnoDB".into(),
            charset: "utf8mb4".into(),
            collation: "utf8mb4_general_ci".into(),
            schema_signature: None,
            columns: vec![
                col("id", "int", false, true, "玩家ID"),
                col("username", "varchar(32)", false, false, "用户名"),
                col("nickname", "varchar(64)", true, false, "昵称"),
            ],
            indexes: Vec::new(),
        }
    }

    fn unsigned_tinyint_meta() -> TableDesignMeta {
        let mut current = meta();
        current.columns[1].column_type = "tinyint(3) unsigned".into();
        current.columns[1].data_type = "tinyint".into();
        current.columns[1].length = Some(3);
        current.columns[1].column_comment = "领取类型".into();
        current
    }

    fn draft_from(meta: &TableDesignMeta) -> TableDesignDraft {
        TableDesignDraft {
            table_comment: meta.table_comment.clone(),
            engine: None,
            charset: None,
            collation: None,
            columns: meta
                .columns
                .iter()
                .map(|column| ColumnDesignDraft {
                    original_name: column.column_name.clone(),
                    name: column.column_name.clone(),
                    data_type: column.data_type.clone(),
                    unsigned: None,
                    auto_increment: None,
                    length: column.length,
                    scale: column.scale,
                    nullable: column.is_nullable,
                    primary_key: column.is_primary_key,
                    primary_key_ordinal: column.primary_key_ordinal,
                    default_mode: column.default_mode.clone(),
                    default_value: column.default_value.clone(),
                    comment: column.column_comment.clone(),
                })
                .collect(),
            indexes: None,
        }
    }

    fn preview(current: &TableDesignMeta, draft: &TableDesignDraft) -> TableDesignPreview {
        preview_table_design_change(current, draft).expect("preview should be generated")
    }

    #[test]
    fn comment_and_type_change_generates_modify_column() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns[1].data_type = "varchar".into();
        draft.columns[1].length = Some(48);
        draft.columns[1].nullable = true;
        draft.columns[1].default_mode = "value".into();
        draft.columns[1].default_value = Some("guest's name".into());
        draft.columns[1].comment = "登录名".into();

        let result = preview(&current, &draft);

        assert!(result.has_changes);
        assert!(result.statements.iter().any(|sql| sql.contains("MODIFY COLUMN `username` varchar(48) NULL DEFAULT 'guest''s name' COMMENT '登录名'")), "statements were {:?}", result.statements);
    }

    #[test]
    fn mysql_integer_type_with_unsigned_modifier_is_not_reported_as_changed() {
        let current = unsigned_tinyint_meta();
        let draft = draft_from(&current);

        let result = preview(&current, &draft);

        assert!(!result.has_changes);
        assert!(
            result.statements.is_empty(),
            "statements were {:?}",
            result.statements
        );
        assert!(
            result.human_descriptions.is_empty(),
            "descriptions were {:?}",
            result.human_descriptions
        );
    }

    #[test]
    fn modifying_unsigned_integer_column_preserves_unsigned_modifier() {
        let current = unsigned_tinyint_meta();
        let mut draft = draft_from(&current);
        draft.columns[1].comment = "条件领取类型".into();

        let result = preview(&current, &draft);
        let sql = result.statements.join("\n");

        assert!(
            sql.contains(
                "MODIFY COLUMN `username` tinyint(3) unsigned NOT NULL COMMENT '条件领取类型'"
            ),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn comment_only_preview_ignores_information_schema_capacity_metadata() {
        let mut current = meta();
        current.columns = vec![
            col("MaxHeroStar", "tinyint(3)", false, false, "旧备注"),
            col("RebornCost", "text", true, false, "重生消耗"),
        ];
        current.columns[0].data_type = "tinyint".into();
        current.columns[0].length = Some(3);
        current.columns[0].scale = Some(0);
        current.columns[1].data_type = "text".into();
        current.columns[1].length = Some(65_535);

        let mut draft = draft_from(&current);
        draft.columns[0].scale = None;
        draft.columns[1].length = None;
        draft.columns[0].comment = "新备注".into();

        let result = preview(&current, &draft);

        assert_eq!(
            result.human_descriptions.len(),
            1,
            "descriptions were {:?}",
            result.human_descriptions
        );
        assert!(
            result.human_descriptions[0].contains("修改字段备注")
                && !result.human_descriptions[0].contains("类型"),
            "descriptions were {:?}",
            result.human_descriptions
        );
        assert_eq!(result.statements.len(), 1);
        assert!(
            result.statements[0].contains("MODIFY COLUMN `MaxHeroStar` tinyint(3)")
                && !result.statements[0].contains("RebornCost"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn rename_generates_change_column() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns[1].name = "login_name".into();

        let result = preview(&current, &draft);

        assert!(
            result.statements.iter().any(|sql| sql.contains(
                "CHANGE COLUMN `username` `login_name` varchar(32) NOT NULL COMMENT '用户名'"
            )),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn reordering_existing_columns_emits_position_clauses() {
        let current = meta();
        let mut draft = draft_from(&current);
        let nickname = draft.columns.remove(2);
        draft.columns.insert(0, nickname);

        let result = preview(&current, &draft);
        let sql = result.statements.join("\n");

        assert!(
            sql.contains("MODIFY COLUMN `nickname` varchar(64) NULL COMMENT '昵称' FIRST"),
            "statements were {:?}",
            result.statements
        );
        assert!(
            sql.contains("MODIFY COLUMN `id` int NOT NULL COMMENT '玩家ID' AFTER `nickname`"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn added_columns_emit_position_clauses() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns.insert(
            1,
            ColumnDesignDraft {
                original_name: String::new(),
                name: "score".into(),
                data_type: "int".into(),
                unsigned: None,
                auto_increment: None,
                length: None,
                scale: None,
                nullable: false,
                primary_key: false,
                primary_key_ordinal: None,
                default_mode: "none".into(),
                default_value: None,
                comment: "评分".into(),
            },
        );

        let result = preview(&current, &draft);
        let sql = result.statements.join("\n");

        assert!(
            sql.contains("ADD COLUMN `score` int NOT NULL COMMENT '评分' AFTER `id`"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn unsigned_new_columns_support_flag_and_inline_type() {
        let current = meta();
        for (data_type, unsigned) in [("int", Some(true)), ("int unsigned", None)] {
            let mut draft = draft_from(&current);
            let mut added = draft.columns[0].clone();
            added.original_name.clear();
            added.name = "score".into();
            added.primary_key = false;
            added.primary_key_ordinal = None;
            added.data_type = data_type.into();
            added.unsigned = unsigned;
            draft.columns.push(added);
            let result = preview(&current, &draft);
            assert!(result.statements.join(" ").contains("ADD COLUMN `score` int unsigned"));
            assert!(result.human_descriptions.join(" ").contains("UNSIGNED"));
            let request = ApplyTableDesignRequest {
                connection_id: current.source.connection_id.clone(),
                database: current.source.database.clone(),
                table_name: current.table_name.clone(),
                draft: draft.into(),
                schema_signature: Some(result.schema_signature),
                source_signature: Some(result.source_signature),
                preview_signature: Some(result.preview_signature),
            };
            assert_eq!(verify_table_design_apply(&current, &request).unwrap().statements, result.statements);
        }
    }

    #[test]
    fn unsigned_changes_are_detected_validated_and_bound_to_preview() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns[0].unsigned = Some(true);
        let result = preview(&current, &draft);
        assert!(result.statements.join(" ").contains("MODIFY COLUMN `id` int unsigned"));
        let changes = table_design_type_changes(&current, &draft).unwrap();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].target_column.is_unsigned);
        let mut request = ApplyTableDesignRequest {
            connection_id: current.source.connection_id.clone(),
            database: current.source.database.clone(),
            table_name: current.table_name.clone(),
            draft: draft.into(),
            schema_signature: Some(result.schema_signature),
            source_signature: Some(result.source_signature),
            preview_signature: Some(result.preview_signature),
        };
        let TableDesignEdit::Design(draft) = &mut request.draft else { unreachable!() };
        draft.columns[0].unsigned = Some(false);
        assert!(verify_table_design_apply(&current, &request).unwrap_err().contains("preview signature mismatch"));
    }

    #[test]
    fn unsigned_can_be_removed_and_omission_preserves_existing_columns() {
        let current = unsigned_tinyint_meta();
        let mut draft = draft_from(&current);
        assert!(!preview(&current, &draft).has_changes);
        draft.columns[1].unsigned = Some(false);
        let result = preview(&current, &draft);
        assert!(result.statements.join(" ").contains("MODIFY COLUMN `username` tinyint NOT NULL"));
        assert!(!result.statements.join(" ").contains("unsigned"));
        assert_eq!(table_design_type_changes(&current, &draft).unwrap().len(), 1);
        draft.columns[1].unsigned = None;
        draft.columns[1].data_type = "tinyint signed".into();
        assert_eq!(preview(&current, &draft).statements, result.statements);
    }

    #[test]
    fn unsigned_rejects_conflicting_and_non_numeric_types() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns[1].unsigned = Some(true);
        assert!(preview_table_design_change(&current, &draft).unwrap_err().contains("does not support unsigned"));
        for (data_type, unsigned) in [
            ("int unsigned", Some(false)), ("int signed", Some(true)),
            ("int signed unsigned", None),
        ] {
            draft = draft_from(&current);
            draft.columns[0].data_type = data_type.into();
            draft.columns[0].unsigned = unsigned;
            assert!(preview_table_design_change(&current, &draft).unwrap_err().contains("conflicting"));
        }
        draft = draft_from(&current);
        draft.columns[0].data_type = "decimal".into();
        draft.columns[0].length = Some(10);
        draft.columns[0].scale = Some(2);
        draft.columns[0].unsigned = Some(true);
        assert!(preview(&current, &draft).statements.join(" ").contains("decimal(10,2) unsigned"));
    }

    #[test]
    fn legacy_drafts_deserialize_without_unsigned() {
        let draft: ColumnDesignDraft = serde_json::from_value(serde_json::json!({
            "originalName": "", "name": "score", "type": "int",
            "nullable": false, "primaryKey": false, "defaultMode": "none", "comment": ""
        })).unwrap();
        assert_eq!(draft.unsigned, None);
        assert_eq!(column_type_sql(&draft).unwrap(), "int");
    }

    #[test]
    fn existing_enum_columns_preserve_value_lists_when_metadata_changes() {
        let current = TableDesignMeta {
            columns: vec![
                col("id", "int", false, true, "玩家ID"),
                col("status", "enum('new','done')", false, false, "状态"),
            ],
            ..meta()
        };
        let mut draft = draft_from(&current);
        draft.columns[1].comment = "状态备注".into();

        let result = preview(&current, &draft);
        let sql = result.statements.join("\n");

        assert!(
            sql.contains("MODIFY COLUMN `status` enum('new','done') NOT NULL COMMENT '状态备注'"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn new_enum_and_set_columns_are_rejected_until_value_lists_are_supported() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns.push(ColumnDesignDraft {
            original_name: String::new(),
            name: "status".into(),
            data_type: "enum".into(),
            unsigned: None,
            auto_increment: None,
            length: None,
            scale: None,
            nullable: true,
            primary_key: false,
            primary_key_ordinal: None,
            default_mode: "none".into(),
            default_value: None,
            comment: "状态".into(),
        });

        let err = preview_table_design_change(&current, &draft)
            .expect_err("new enum columns should not generate bare enum SQL");

        assert!(
            err.to_lowercase().contains("enum") || err.to_lowercase().contains("value list"),
            "error was {err}"
        );
    }

    #[test]
    fn auto_increment_columns_must_remain_primary_integer_columns() {
        let mut current = meta();
        current.columns[0].extra = "auto_increment".into();

        let mut removed_pk = draft_from(&current);
        removed_pk.columns[0].primary_key = false;
        let err = preview_table_design_change(&current, &removed_pk)
            .expect_err("auto_increment column should not be removed from the primary key");
        assert!(
            err.to_lowercase().contains("auto_increment"),
            "error was {err}"
        );

        let mut non_integer = draft_from(&current);
        non_integer.columns[0].data_type = "varchar".into();
        non_integer.columns[0].length = Some(32);
        let err = preview_table_design_change(&current, &non_integer)
            .expect_err("auto_increment column should stay integer typed");
        assert!(
            err.to_lowercase().contains("auto_increment"),
            "error was {err}"
        );
    }

    #[test]
    fn table_comment_generates_database_qualified_comment_clause() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.table_comment = "玩家配置 'live'".into();

        let result = preview(&current, &draft);

        assert_eq!(
            result.statements,
            vec!["ALTER TABLE `game_db`.`player` COMMENT = '玩家配置 ''live'''"],
        );
    }

    #[test]
    fn auto_increment_extra_is_preserved_in_modify_and_change_definitions() {
        let mut current = meta();
        current.columns[0].column_type = "bigint".into();
        current.columns[0].data_type = "bigint".into();
        current.columns[0].extra = "auto_increment".into();

        let mut modify_draft = draft_from(&current);
        modify_draft.columns[0].comment = "玩家编号".into();
        let modify_result = preview(&current, &modify_draft);
        let modify_sql = modify_result.statements.join("\n");
        assert!(
            modify_sql
                .contains("MODIFY COLUMN `id` bigint NOT NULL AUTO_INCREMENT COMMENT '玩家编号'"),
            "statements were {:?}",
            modify_result.statements
        );

        let mut change_draft = draft_from(&current);
        change_draft.columns[0].name = "player_id".into();
        change_draft.columns[0].comment = "玩家编号".into();
        let change_result = preview(&current, &change_draft);
        let change_sql = change_result.statements.join("\n");
        assert!(
            change_sql.contains(
                "CHANGE COLUMN `id` `player_id` bigint NOT NULL AUTO_INCREMENT COMMENT '玩家编号'"
            ),
            "statements were {:?}",
            change_result.statements
        );
    }

    #[test]
    fn renaming_auto_increment_primary_key_does_not_rebuild_primary_key() {
        let mut current = meta();
        current.columns[0].column_name = "ID".into();
        current.columns[0].extra = "auto_increment".into();

        let mut draft = draft_from(&current);
        draft.columns[0].name = "ID2".into();

        let result = preview(&current, &draft);
        let sql = result.statements.join("\n");

        assert!(
            sql.contains("CHANGE COLUMN `ID` `ID2` int NOT NULL AUTO_INCREMENT COMMENT '玩家ID'"),
            "statements were {:?}",
            result.statements
        );
        assert!(
            !sql.contains("DROP PRIMARY KEY"),
            "statements were {:?}",
            result.statements
        );
        assert!(
            !sql.contains("ADD PRIMARY KEY"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn unrecognized_extra_is_not_emitted_in_column_definitions() {
        let mut current = meta();
        current.columns[0].extra = "auto_increment, made_up_extra".into();
        let mut draft = draft_from(&current);
        draft.columns[0].comment = "玩家编号".into();

        let result = preview(&current, &draft);
        let sql = result.statements.join("\n");

        assert!(
            sql.contains("AUTO_INCREMENT"),
            "statements were {:?}",
            result.statements
        );
        assert!(
            !sql.contains("made_up_extra"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn expression_default_allowlist_accepts_current_timestamp_and_rejects_on_update() {
        let current = TableDesignMeta {
            columns: vec![
                col("id", "int", false, true, "玩家ID"),
                col("created_at", "timestamp", false, false, "创建时间"),
            ],
            ..meta()
        };
        let mut accepted = draft_from(&current);
        accepted.columns[1].default_mode = "expression".into();
        accepted.columns[1].default_value = Some("CURRENT_TIMESTAMP".into());

        let result = preview(&current, &accepted);
        assert!(
            result
                .statements
                .join("\n")
                .contains("DEFAULT CURRENT_TIMESTAMP"),
            "statements were {:?}",
            result.statements
        );

        let mut rejected = draft_from(&current);
        rejected.columns[1].default_mode = "expression".into();
        rejected.columns[1].default_value =
            Some("CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP".into());

        let err = preview_table_design_change(&current, &rejected)
            .expect_err("unsafe expression default should be rejected");
        assert!(
            err.to_lowercase().contains("default expression"),
            "error was {err}"
        );
    }

    #[test]
    fn removing_primary_key_before_making_column_nullable_orders_clauses_safely() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns[0].primary_key = false;
        draft.columns[0].nullable = true;

        let result = preview(&current, &draft);
        let joined = result.statements.join(";\n");
        let drop_index = joined
            .find("DROP PRIMARY KEY")
            .expect("drop primary key clause should be present");
        let modify_index = joined
            .find("MODIFY COLUMN `id`")
            .expect("id modification should be present");

        assert!(
            drop_index < modify_index,
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn table_comment_and_column_change_are_combined_into_one_statement() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.table_comment = "玩家配置 live".into();
        draft.columns[1].data_type = "varchar".into();
        draft.columns[1].length = Some(48);

        let result = preview(&current, &draft);

        assert_eq!(
            result.statements.len(),
            1,
            "statements were {:?}",
            result.statements
        );
        assert!(
            result.statements[0]
                .contains("MODIFY COLUMN `username` varchar(48) NOT NULL COMMENT '用户名'"),
            "statements were {:?}",
            result.statements
        );
        assert!(
            result.statements[0].contains("COMMENT = '玩家配置 live'"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn primary_key_change_generates_drop_column_modify_and_add_primary_key() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns[2].primary_key = true;
        draft.columns[2].nullable = false;

        let result = preview(&current, &draft);
        let joined = result.statements.join(";\n");
        let drop_index = joined
            .find("DROP PRIMARY KEY")
            .expect("drop primary key clause should be present");
        let modify_index = joined
            .find("MODIFY COLUMN `nickname`")
            .expect("nickname modification should be present");
        let add_index = joined
            .find("ADD PRIMARY KEY (`id`, `nickname`)")
            .expect("add primary key clause should be present");

        assert!(
            drop_index < modify_index,
            "statements were {:?}",
            result.statements
        );
        assert!(
            modify_index < add_index,
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn composite_primary_key_order_is_independent_from_column_order() {
        let mut current = meta();
        current.columns[0].primary_key_ordinal = Some(2);
        current.columns[1].is_primary_key = true;
        current.columns[1].is_nullable = false;
        current.columns[1].primary_key_ordinal = Some(1);
        let mut draft = draft_from(&current);
        draft.columns.swap(0, 1);

        let result = preview(&current, &draft);
        let joined = result.statements.join(";\n");

        assert!(!joined.contains("DROP PRIMARY KEY"), "statements were {:?}", result.statements);
        assert!(!joined.contains("ADD PRIMARY KEY"), "statements were {:?}", result.statements);
    }

    #[test]
    fn changing_composite_primary_key_order_rebuilds_it_in_numbered_order() {
        let mut current = meta();
        current.columns[1].is_primary_key = true;
        current.columns[1].is_nullable = false;
        current.columns[1].primary_key_ordinal = Some(2);
        let mut draft = draft_from(&current);
        draft.columns[0].primary_key_ordinal = Some(2);
        draft.columns[1].primary_key_ordinal = Some(1);

        let result = preview(&current, &draft);
        let joined = result.statements.join(";\n");

        assert!(joined.contains("DROP PRIMARY KEY"), "statements were {:?}", result.statements);
        assert!(
            joined.contains("ADD PRIMARY KEY (`username`, `id`)"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn duplicate_invalid_names_and_unsupported_types_are_rejected() {
        let current = meta();
        let mut duplicate = draft_from(&current);
        duplicate.columns[1].name = "nickname".into();
        assert!(preview_table_design_change(&current, &duplicate)
            .unwrap_err()
            .to_lowercase()
            .contains("duplicate"));

        let mut invalid = draft_from(&current);
        invalid.columns[1].name = "bad-name".into();
        assert!(preview_table_design_change(&current, &invalid)
            .unwrap_err()
            .to_lowercase()
            .contains("identifier"));

        let mut unsupported = draft_from(&current);
        unsupported.columns[1].data_type = "geometry".into();
        assert!(preview_table_design_change(&current, &unsupported)
            .unwrap_err()
            .to_lowercase()
            .contains("unsupported"));
    }

    #[test]
    fn omitted_existing_column_emits_drop_and_new_column_is_supported() {
        let current = meta();
        let mut omitted = draft_from(&current);
        let removed_name = omitted.columns[1].original_name.clone();
        omitted.columns.remove(1);
        let dropped = preview_table_design_change(&current, &omitted)
            .expect("dropping an existing column should be supported");
        assert!(dropped.statements.iter().any(|stmt| {
            stmt.to_ascii_uppercase().contains(&format!(
                "DROP COLUMN `{}`",
                removed_name.to_ascii_uppercase()
            ))
        }));
        assert!(dropped
            .human_descriptions
            .iter()
            .any(|description| description.contains("删除字段")
                && description.contains(&removed_name)));

        // A draft column with a non-empty original_name that doesn't match any
        // current column is rejected as an unknown original column.
        let mut bogus = draft_from(&current);
        bogus.columns.push(ColumnDesignDraft {
            original_name: "new_column".into(),
            name: "new_column".into(),
            data_type: "int".into(),
            unsigned: None,
            auto_increment: None,
            length: None,
            scale: None,
            nullable: true,
            primary_key: false,
            primary_key_ordinal: None,
            default_mode: "none".into(),
            default_value: None,
            comment: String::new(),
        });
        assert!(preview_table_design_change(&current, &bogus)
            .unwrap_err()
            .to_lowercase()
            .contains("unknown original column"));

        // A genuinely new column (empty original_name) is supported and emits
        // ADD COLUMN (#6).
        let mut added = draft_from(&current);
        added.columns.push(ColumnDesignDraft {
            original_name: String::new(),
            name: "score".into(),
            data_type: "int".into(),
            unsigned: None,
            auto_increment: None,
            length: None,
            scale: None,
            nullable: false,
            primary_key: false,
            primary_key_ordinal: None,
            default_mode: "none".into(),
            default_value: None,
            comment: String::new(),
        });
        let result =
            preview_table_design_change(&current, &added).expect("add column is supported");
        assert!(result
            .statements
            .iter()
            .any(|stmt| stmt.to_ascii_uppercase().contains("ADD COLUMN `SCORE`")));
    }

    #[test]
    fn no_changes_returns_has_changes_false() {
        let current = meta();
        let draft = draft_from(&current);

        let result = preview(&current, &draft);

        assert!(!result.has_changes);
        assert!(result.statements.is_empty());
    }

    #[test]
    fn signatures_include_source_and_apply_rejects_mismatch() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.table_comment = "签名测试".into();
        let result = preview(&current, &draft);

        assert!(result.schema_signature.contains("mysql-1"));
        assert!(result.schema_signature.contains("game_db"));
        assert!(result.schema_signature.contains("player"));
        assert!(result.preview_signature.contains("mysql-1"));

        let mut stale_request = ApplyTableDesignRequest {
            connection_id: "mysql-1".into(),
            database: "game_db".into(),
            table_name: "player".into(),
            draft: draft.into(),
            schema_signature: Some(result.schema_signature),
            source_signature: None,
            preview_signature: Some("wrong-preview".into()),
        };
        assert!(verify_table_design_apply(&current, &stale_request)
            .unwrap_err()
            .to_lowercase()
            .contains("signature"));

        stale_request.preview_signature = None;
        assert!(verify_table_design_apply(&current, &stale_request)
            .unwrap_err()
            .to_lowercase()
            .contains("preview"));
    }

    #[test]
    fn type_conversion_preview_does_not_guess_conflicts_without_row_data() {
        let current = meta();
        let mut draft = draft_from(&current);
        draft.columns[1].data_type = "int".into();
        draft.columns[1].length = Some(11);
        let result = preview(&current, &draft);
        assert!(result.conflicts.is_empty());

        let changes = table_design_type_changes(&current, &draft)
            .expect("type changes should be exposed for row validation");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].source_column_name, "username");
        assert_eq!(changes[0].target_column.column_type, "int");

        let request = ApplyTableDesignRequest {
            connection_id: "mysql-1".into(),
            database: "game_db".into(),
            table_name: "player".into(),
            draft: draft.into(),
            schema_signature: Some(result.schema_signature),
            source_signature: None,
            preview_signature: Some(result.preview_signature),
        };

        verify_table_design_apply(&current, &request)
            .expect("row-data validation happens outside the pure DDL verifier");
    }

    #[test]
    fn expression_defaults_are_unquoted_and_literal_defaults_are_quoted() {
        let current = TableDesignMeta {
            columns: vec![
                col("id", "int", false, true, "玩家ID"),
                col("created_at", "datetime", false, false, "创建时间"),
                col("nickname", "varchar(64)", true, false, "昵称"),
            ],
            ..meta()
        };
        let mut draft = draft_from(&current);
        draft.columns[1].default_mode = "expression".into();
        draft.columns[1].default_value = Some("CURRENT_TIMESTAMP".into());
        draft.columns[2].default_mode = "value".into();
        draft.columns[2].default_value = Some("guest's alias".into());

        let result = preview(&current, &draft);
        let joined = result.statements.join("\n");

        assert!(
            joined.contains(
                "`created_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '创建时间'"
            ),
            "statements were {:?}",
            result.statements
        );
        assert!(!joined.contains("DEFAULT 'CURRENT_TIMESTAMP'"));
        assert!(
            joined.contains("`nickname` varchar(64) NULL DEFAULT 'guest''s alias' COMMENT '昵称'"),
            "statements were {:?}",
            result.statements
        );
    }

    #[test]
    fn text_blob_json_reject_literal_defaults_before_generating_ddl() {
        let current = col("CustomGroupID", "int", false, false, "");
        let mut draft = current_as_draft(&current);
        for data_type in ["tinytext", "text", "mediumtext", "longtext", "tinyblob", "blob", "mediumblob", "longblob", "json"] {
            draft.data_type = data_type.into();
            draft.default_mode = "value".into();
            for value in ["0", ""] {
                draft.default_value = Some(value.into());
                let error = column_definition_sql(&draft, &current).unwrap_err();
                assert!(error.contains("CustomGroupID") && error.contains("默认值模式"));
            }
            draft.default_mode = "none".into();
            assert!(!column_definition_sql(&draft, &current).unwrap().contains("DEFAULT"));
            draft.nullable = true;
            draft.default_mode = "null".into();
            assert!(column_definition_sql(&draft, &current).unwrap().contains("DEFAULT NULL"));
            draft.nullable = false;
        }
    }

    #[test]
    fn toggling_auto_increment_and_dropping_pk_orders_modify_before_drop_primary_key() {
        let mut current = meta();
        current.columns[0].extra = "auto_increment".into();

        // Turn auto_increment on for a non-AI table first
        let plain = meta();
        let mut add_ai = draft_from(&plain);
        add_ai.columns[0].auto_increment = Some(true);
        add_ai.columns[0].unsigned = Some(true);
        let add_res = preview(&plain, &add_ai);
        assert!(add_res.statements[0].contains("MODIFY COLUMN `id` int unsigned NOT NULL AUTO_INCREMENT"));

        // Turn auto_increment off while dropping PK: MODIFY must appear before DROP PRIMARY KEY
        let mut drop_pk = draft_from(&current);
        drop_pk.columns[0].auto_increment = Some(false);
        drop_pk.columns[0].primary_key = false;
        drop_pk.columns[1].primary_key = true;
        drop_pk.columns[1].primary_key_ordinal = Some(1);
        let drop_res = preview(&current, &drop_pk);
        let sql = &drop_res.statements[0];
        let modify_pos = sql.find("MODIFY COLUMN `id`").unwrap();
        let drop_pk_pos = sql.find("DROP PRIMARY KEY").unwrap();
        assert!(modify_pos < drop_pk_pos, "sql was: {sql}");
        assert!(!sql[modify_pos..drop_pk_pos].contains("AUTO_INCREMENT"));
    }

    #[test]
    fn secondary_indexes_and_table_options_diff_cleanly() {
        let mut current = meta();
        current.indexes = vec![
            TableIndexMeta {
                name: "idx_username".into(),
                index_type: "UNIQUE".into(),
                columns: vec!["username".into()],
                comment: String::new(),
            },
            TableIndexMeta {
                name: "idx_nick".into(),
                index_type: "INDEX".into(),
                columns: vec!["nickname".into()],
                comment: String::new(),
            },
        ];
        let mut draft = draft_from(&current);
        draft.engine = Some("MyISAM".into());
        draft.charset = Some("utf8mb4".into());
        draft.collation = Some("utf8mb4_unicode_ci".into());
        draft.indexes = Some(vec![
            TableIndexDraft {
                original_name: "idx_username".into(),
                name: "idx_username".into(),
                index_type: "UNIQUE".into(),
                columns: vec!["username".into()],
                comment: String::new(),
            },
            TableIndexDraft {
                original_name: String::new(),
                name: "idx_user_nick".into(),
                index_type: "INDEX".into(),
                columns: vec!["username".into(), "nickname".into()],
                comment: "composite".into(),
            },
        ]);

        let result = preview(&current, &draft);
        let sql = &result.statements[0];
        assert!(sql.contains("DROP INDEX `idx_nick`"), "sql: {sql}");
        assert!(!sql.contains("DROP INDEX `idx_username`"), "sql: {sql}");
        assert!(sql.contains("ADD INDEX `idx_user_nick` (`username`, `nickname`) COMMENT 'composite'"), "sql: {sql}");
        assert!(sql.contains("ENGINE = MyISAM"), "sql: {sql}");
        assert!(sql.contains("DEFAULT CHARACTER SET = utf8mb4 COLLATE = utf8mb4_unicode_ci"), "sql: {sql}");
    }

    #[test]
    fn json_expression_defaults_emit_parenthesized_ddl_and_do_not_block_column_drop() {
        let mut current = meta();
        let mut grid_col = col("AcceptGridID", "json", false, false, "接取格子");
        grid_col.default_mode = "expression".into();
        grid_col.default_value = Some("json_array()".into());
        grid_col.extra = "DEFAULT_GENERATED".into();
        current.columns.push(grid_col);

        let mut drop_draft = draft_from(&current);
        drop_draft.columns.remove(2); // drop nickname
        let dropped = preview(&current, &drop_draft);
        assert_eq!(dropped.statements.len(), 1);
        assert!(dropped.statements[0].contains("DROP COLUMN `nickname`"));
        assert!(!dropped.statements[0].contains("AcceptGridID"));

        let mut edit_json = draft_from(&current);
        edit_json.columns[3].comment = "新备注".into();
        let edited_array = preview(&current, &edit_json);
        assert!(
            edited_array.statements[0].contains("`AcceptGridID` json NOT NULL DEFAULT (json_array()) COMMENT '新备注'"),
            "statements were {:?}",
            edited_array.statements
        );

        edit_json.columns[3].default_value = Some("(json_array())".into());
        assert!(preview(&current, &edit_json).statements[0].contains("DEFAULT (json_array())"));

        edit_json.columns[3].default_value = Some("json_object()".into());
        assert!(preview(&current, &edit_json).statements[0].contains("DEFAULT (json_object())"));

        edit_json.columns[3].default_value = Some("uuid()".into());
        assert!(preview(&current, &edit_json).statements[0].contains("DEFAULT (uuid())"));
    }

    #[test]
    fn untouched_generated_and_unsupported_columns_do_not_block_other_changes() {
        let mut current = meta();
        let mut gen_col = col("computed", "int", false, false, "计算列");
        gen_col.extra = "VIRTUAL GENERATED".into();
        gen_col.generation_expression = Some("id + 1".into());
        gen_col.is_generated = true;
        gen_col.is_supported = false;
        current.columns.push(gen_col);

        let mut geo_col = col("pos", "geometry", true, false, "位置");
        geo_col.is_supported = false;
        current.columns.push(geo_col);

        // Drop another column while keeping untouched generated & unsupported columns
        let mut drop_other = draft_from(&current);
        drop_other.columns.remove(2); // drop nickname
        let res = preview(&current, &drop_other);
        assert!(res.statements[0].contains("DROP COLUMN `nickname`"));
        assert!(!res.statements[0].contains("computed"));
        assert!(!res.statements[0].contains("pos"));

        // Drop the generated and unsupported columns themselves
        let mut drop_special = draft_from(&current);
        drop_special.columns.retain(|c| c.original_name != "computed" && c.original_name != "pos");
        let res_special = preview(&current, &drop_special);
        assert!(res_special.statements[0].contains("DROP COLUMN `computed`"));
        assert!(res_special.statements[0].contains("DROP COLUMN `pos`"));

        // Edit and add other columns while keeping generated & unsupported columns
        let mut edit_and_add = draft_from(&current);
        edit_and_add.columns[1].comment = "新用户名".into();
        edit_and_add.columns.push(ColumnDesignDraft {
            original_name: String::new(),
            name: "score".into(),
            data_type: "int".into(),
            unsigned: None,
            auto_increment: None,
            length: None,
            scale: None,
            nullable: false,
            primary_key: false,
            primary_key_ordinal: None,
            default_mode: "none".into(),
            default_value: None,
            comment: String::new(),
        });
        let res_add = preview(&current, &edit_and_add);
        assert!(res_add.statements[0].contains("MODIFY COLUMN `username`"));
        assert!(res_add.statements[0].contains("ADD COLUMN `score`"));

        // Editing or reordering generated/unsupported columns still fails
        let mut edit_gen = draft_from(&current);
        edit_gen.columns[3].comment = "改计算列".into();
        assert!(preview_table_design_change(&current, &edit_gen)
            .unwrap_err()
            .contains("unsupported column cannot be edited: computed"));

        let mut edit_geo = draft_from(&current);
        edit_geo.columns[4].nullable = false;
        assert!(preview_table_design_change(&current, &edit_geo)
            .unwrap_err()
            .contains("unsupported column cannot be edited: pos"));

        let mut reorder_geo = draft_from(&current);
        reorder_geo.columns.swap(2, 4);
        assert!(preview_table_design_change(&current, &reorder_geo)
            .unwrap_err()
            .contains("unsupported column cannot be edited: pos"));
    }

    #[test]
    fn untouched_custom_expression_default_does_not_block_other_column_changes() {
        let mut current = meta();
        let mut expr_col = col("slug", "varchar(64)", false, false, "别名");
        expr_col.length = Some(64);
        expr_col.default_mode = "expression".into();
        expr_col.default_value = Some("concat('a','b')".into());
        current.columns.push(expr_col);

        let mut drop_other = draft_from(&current);
        drop_other.columns.remove(2); // drop nickname
        let res = preview(&current, &drop_other);
        assert!(res.statements[0].contains("DROP COLUMN `nickname`"));

        let mut edit_expr = draft_from(&current);
        edit_expr.columns[3].comment = "修改".into();
        let err = preview_table_design_change(&current, &edit_expr).unwrap_err();
        assert!(err.contains("default expression is not allowed"), "err: {err}");

        current.columns[3].live_definition = Some("varchar(64) NOT NULL DEFAULT (concat('a','b')) COMMENT '别名'".into());
        assert!(preview(&current, &edit_expr).statements[0].contains("DEFAULT (concat('a','b')) COMMENT '修改'"));
        edit_expr.columns[3].default_value = Some("concat('a','c')".into());
        assert!(preview_table_design_change(&current, &edit_expr).unwrap_err().contains("default expression is not allowed"));
    }
}
