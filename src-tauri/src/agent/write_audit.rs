//! Row-level audit capture and target-table parsing for MCP write queries.
//!
//! Translates single-statement `INSERT` / `UPDATE` / `DELETE` / `REPLACE`
//! statements into the exact `PendingAudit` row format used by manual grid
//! edits (`update_cells_impl`, `insert_row`, `delete_rows`), while falling back
//! safely to manual-rollback SQL audit when a table lacks a primary key,
//! contains binary/spatial columns, or exceeds bounded capture thresholds.

use std::collections::{BTreeMap, HashMap, HashSet};

use sqlx::{MySql, MySqlPool, Transaction};

use crate::types::{CellUpdateChange, RowIdentity, TableMeta};
use crate::{audit, db, mysql_text};

pub const MAX_TARGETED_AUDIT_ROWS: usize = 50_000;
pub const MAX_SNAPSHOT_AUDIT_ROWS: usize = 20_000;
pub const PK_FETCH_CHUNK_SIZE: usize = 200;
pub const AUDIT_WRITE_CHUNK_SIZE: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlTokenKind {
    Word(String),
    QuotedIdent(String),
    StringLit { value: String, has_backslash: bool },
    Number(String),
    Punct(char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlToken {
    pub kind: SqlTokenKind,
    pub start: usize,
    pub end: usize,
}

impl SqlToken {
    fn is_word(&self, expected: &str) -> bool {
        matches!(&self.kind, SqlTokenKind::Word(w) if w.eq_ignore_ascii_case(expected))
    }

    fn is_punct(&self, expected: char) -> bool {
        matches!(self.kind, SqlTokenKind::Punct(ch) if ch == expected)
    }

    fn ident_text(&self) -> Option<&str> {
        match &self.kind {
            SqlTokenKind::Word(s) | SqlTokenKind::QuotedIdent(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TokenizedSql {
    pub tokens: Vec<SqlToken>,
    pub has_conditional_comment: bool,
}

pub fn tokenize_mysql(sql: &str) -> Result<TokenizedSql, String> {
    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut has_conditional_comment = false;

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // `# ...` line comment
        if b == b'#' {
            i += 1;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // `-- ...` line comment (MySQL requires whitespace, control char, or EOF after `--`)
        if b == b'-'
            && bytes.get(i + 1) == Some(&b'-')
            && bytes
                .get(i + 2)
                .map_or(true, |next| next.is_ascii_whitespace() || next.is_ascii_control())
        {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // `/* ... */` block comment (flag `/*!` conditional comments)
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            if bytes.get(i + 2) == Some(&b'!') {
                has_conditional_comment = true;
            }
            i += 2;
            let mut closed = false;
            while i + 1 < len {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err("unterminated block comment".into());
            }
            continue;
        }
        // Backtick-quoted identifier `` `...` ``
        if b == b'`' {
            let start = i;
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < len {
                let ch = sql[i..].chars().next().unwrap();
                if ch == '`' {
                    i += 1;
                    if i < len && bytes[i] == b'`' {
                        value.push('`');
                        i += 1;
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    value.push(ch);
                    i += ch.len_utf8();
                }
            }
            if !closed {
                return Err("unterminated quoted identifier".into());
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::QuotedIdent(value),
                start,
                end: i,
            });
            continue;
        }
        // Single- or double-quoted string literal
        if b == b'\'' || b == b'"' {
            let quote = b as char;
            let start = i;
            i += 1;
            let mut value = String::new();
            let mut has_backslash = false;
            let mut closed = false;
            while i < len {
                let ch = sql[i..].chars().next().unwrap();
                if ch == '\\' {
                    has_backslash = true;
                    i += 1;
                    if i < len {
                        let next_ch = sql[i..].chars().next().unwrap();
                        value.push(next_ch);
                        i += next_ch.len_utf8();
                    }
                } else if ch == quote {
                    i += 1;
                    if i < len && bytes[i] == b {
                        value.push(quote);
                        i += 1;
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    value.push(ch);
                    i += ch.len_utf8();
                }
            }
            if !closed {
                return Err("unterminated string literal".into());
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::StringLit {
                    value,
                    has_backslash,
                },
                start,
                end: i,
            });
            continue;
        }
        // Numeric literal (strictly digits + optional single `.digits`, not glued to ident chars)
        if b.is_ascii_digit() {
            let start = i;
            let mut end = i;
            while end < len && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end < len && bytes[end] == b'.' && bytes.get(end + 1).is_some_and(u8::is_ascii_digit)
            {
                end += 1;
                while end < len && bytes[end].is_ascii_digit() {
                    end += 1;
                }
            }
            let glued_to_ident = end < len && is_word_continue(sql[end..].chars().next().unwrap());
            if !glued_to_ident {
                tokens.push(SqlToken {
                    kind: SqlTokenKind::Number(sql[start..end].to_string()),
                    start,
                    end,
                });
                i = end;
                continue;
            }
        }
        // Word (keyword or unquoted identifier)
        let ch = sql[i..].chars().next().unwrap();
        if is_word_start(ch) {
            let start = i;
            i += ch.len_utf8();
            while i < len {
                let next_ch = sql[i..].chars().next().unwrap();
                if is_word_continue(next_ch) {
                    i += next_ch.len_utf8();
                } else {
                    break;
                }
            }
            tokens.push(SqlToken {
                kind: SqlTokenKind::Word(sql[start..i].to_string()),
                start,
                end: i,
            });
            continue;
        }
        // Punctuation
        tokens.push(SqlToken {
            kind: SqlTokenKind::Punct(ch),
            start: i,
            end: i + ch.len_utf8(),
        });
        i += ch.len_utf8();
    }

    Ok(TokenizedSql {
        tokens,
        has_conditional_comment,
    })
}

fn is_word_start(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphabetic() || (!ch.is_ascii() && !ch.is_whitespace())
}

fn is_word_continue(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphanumeric() || (!ch.is_ascii() && !ch.is_whitespace())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmlKind {
    Insert,
    Update,
    Delete,
    Replace,
}

impl DmlKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Insert => "INSERT",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
            Self::Replace => "REPLACE",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ValidatedDml {
    pub kind: DmlKind,
    pub tokens: Vec<SqlToken>,
    pub stmt_end: usize,
    pub has_conditional_comment: bool,
}

pub fn validate_single_dml(sql: &str) -> Result<ValidatedDml, String> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err("SQL is empty".into());
    }
    let tokenized = tokenize_mysql(trimmed)?;
    let mut tokens = tokenized.tokens;
    if tokens.is_empty() {
        return Err("SQL is empty".into());
    }
    while tokens.last().is_some_and(|tok| tok.is_punct(';')) {
        tokens.pop();
    }
    if tokens.is_empty() {
        return Err("SQL is empty".into());
    }
    if tokens.iter().any(|tok| tok.is_punct(';')) {
        return Err("multiple SQL statements are not allowed".into());
    }
    let first_word = match &tokens[0].kind {
        SqlTokenKind::Word(w) => w.to_ascii_uppercase(),
        _ => String::new(),
    };
    let kind = match first_word.as_str() {
        "INSERT" => DmlKind::Insert,
        "UPDATE" => DmlKind::Update,
        "DELETE" => DmlKind::Delete,
        "REPLACE" => DmlKind::Replace,
        _ => {
            return Err(format!(
                "write queries must start with INSERT/UPDATE/DELETE/REPLACE, got: {}",
                first_word
            ))
        }
    };
    let stmt_end = tokens.last().map(|t| t.end).unwrap_or(trimmed.len());
    Ok(ValidatedDml {
        kind,
        tokens,
        stmt_end,
        has_conditional_comment: tokenized.has_conditional_comment,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedTableRef {
    database: String,
    table: String,
    alias: Option<String>,
    end_idx: usize,
}

fn qualify_db(default_database: &str, parsed_db: Option<&str>) -> String {
    match parsed_db {
        Some(db) if !db.trim().is_empty() => db.trim().to_string(),
        _ => default_database.trim().to_string(),
    }
}

fn read_qualified_ident(
    tokens: &[SqlToken],
    idx: usize,
    default_database: &str,
) -> Option<(String, String, usize)> {
    let first = tokens.get(idx)?.ident_text()?;
    if tokens.get(idx + 1).is_some_and(|t| t.is_punct('.')) {
        let second = tokens.get(idx + 2)?.ident_text()?;
        Some((
            qualify_db(default_database, Some(first)),
            second.to_string(),
            idx + 3,
        ))
    } else {
        Some((
            qualify_db(default_database, None),
            first.to_string(),
            idx + 1,
        ))
    }
}

fn skip_parens(tokens: &[SqlToken], idx: usize) -> usize {
    if !tokens.get(idx).is_some_and(|t| t.is_punct('(')) {
        return idx;
    }
    let mut depth = 0i32;
    let mut cur = idx;
    while cur < tokens.len() {
        if tokens[cur].is_punct('(') {
            depth += 1;
        } else if tokens[cur].is_punct(')') {
            depth -= 1;
            if depth == 0 {
                return cur + 1;
            }
        }
        cur += 1;
    }
    tokens.len()
}

fn is_table_ref_clause_boundary(tok: &SqlToken) -> bool {
    const STOP_WORDS: &[&str] = &[
        "SET",
        "WHERE",
        "ORDER",
        "LIMIT",
        "ON",
        "USING",
        "JOIN",
        "INNER",
        "LEFT",
        "RIGHT",
        "CROSS",
        "STRAIGHT_JOIN",
        "NATURAL",
        "OUTER",
        "PARTITION",
        "USE",
        "IGNORE",
        "FORCE",
        "FOR",
        "GROUP",
        "HAVING",
        "INTO",
        "VALUES",
        "VALUE",
    ];
    matches!(&tok.kind, SqlTokenKind::Word(w) if STOP_WORDS.iter().any(|s| w.eq_ignore_ascii_case(s)))
}

/// Parse one table reference `[db.]table [PARTITION (...)] [[AS] alias] [index_hint...]`
fn parse_single_table_ref(
    tokens: &[SqlToken],
    idx: usize,
    default_database: &str,
) -> Option<ParsedTableRef> {
    if tokens.get(idx).is_some_and(|t| t.is_punct('(')) {
        return None;
    }
    let (database, table, mut cur) = read_qualified_ident(tokens, idx, default_database)?;
    if tokens.get(cur).is_some_and(|t| t.is_word("PARTITION"))
        && tokens.get(cur + 1).is_some_and(|t| t.is_punct('('))
    {
        cur = skip_parens(tokens, cur + 1);
    }
    let mut alias = None;
    if tokens.get(cur).is_some_and(|t| t.is_word("AS")) {
        if let Some(a) = tokens.get(cur + 1).and_then(SqlToken::ident_text) {
            alias = Some(a.to_string());
            cur += 2;
        }
    } else if let Some(next_tok) = tokens.get(cur) {
        if !is_table_ref_clause_boundary(next_tok) && !next_tok.is_punct(',') && !next_tok.is_punct(')') {
            if let Some(a) = next_tok.ident_text() {
                alias = Some(a.to_string());
                cur += 1;
            }
        }
    }
    // Skip optional MySQL index hints: `USE|IGNORE|FORCE INDEX|KEY [FOR ...] (...)`
    while let Some(tok) = tokens.get(cur) {
        if (tok.is_word("USE") || tok.is_word("IGNORE") || tok.is_word("FORCE"))
            && tokens
                .get(cur + 1)
                .is_some_and(|n| n.is_word("INDEX") || n.is_word("KEY"))
        {
            cur += 2;
            if tokens.get(cur).is_some_and(|n| n.is_word("FOR")) {
                cur += 1;
                if tokens
                    .get(cur)
                    .is_some_and(|n| n.is_word("JOIN") || n.is_word("ORDER") || n.is_word("GROUP"))
                {
                    cur += 1;
                    if tokens.get(cur).is_some_and(|n| n.is_word("BY")) {
                        cur += 1;
                    }
                }
            }
            if tokens.get(cur).is_some_and(|n| n.is_punct('(')) {
                cur = skip_parens(tokens, cur);
            }
        } else {
            break;
        }
    }
    Some(ParsedTableRef {
        database,
        table,
        alias,
        end_idx: cur,
    })
}

/// Parse top-level `table_references` starting at `start_idx` until one of `stop_words` at depth 0.
/// Returns `(base_tables, has_multiple_or_join, end_idx)`.
fn parse_table_references(
    tokens: &[SqlToken],
    start_idx: usize,
    default_database: &str,
    stop_words: &[&str],
) -> (Vec<ParsedTableRef>, bool, usize) {
    let mut refs = Vec::new();
    let mut has_join_or_comma = false;
    let mut cur = start_idx;
    let mut depth = 0i32;

    while cur < tokens.len() {
        let tok = &tokens[cur];
        if tok.is_punct('(') {
            // Derived table or parenthesized join group: skip cleanly when not inside ON/USING
            depth += 1;
            cur += 1;
            continue;
        }
        if tok.is_punct(')') {
            if depth == 0 {
                break;
            }
            depth -= 1;
            cur += 1;
            // Skip derived table alias after `)`
            if depth == 0 {
                if tokens.get(cur).is_some_and(|t| t.is_word("AS")) {
                    if tokens.get(cur + 1).and_then(SqlToken::ident_text).is_some() {
                        cur += 2;
                    }
                } else if let Some(n) = tokens.get(cur) {
                    if !is_table_ref_clause_boundary(n) && !n.is_punct(',') && !n.is_punct(')') {
                        if n.ident_text().is_some() {
                            cur += 1;
                        }
                    }
                }
            }
            continue;
        }
        if depth > 0 {
            cur += 1;
            continue;
        }
        if stop_words
            .iter()
            .any(|stop| tok.is_word(stop))
        {
            break;
        }
        if tok.is_punct(',') {
            has_join_or_comma = true;
            cur += 1;
            continue;
        }
        if tok.is_word("JOIN")
            || tok.is_word("INNER")
            || tok.is_word("LEFT")
            || tok.is_word("RIGHT")
            || tok.is_word("CROSS")
            || tok.is_word("STRAIGHT_JOIN")
            || tok.is_word("NATURAL")
            || tok.is_word("OUTER")
        {
            has_join_or_comma = true;
            cur += 1;
            continue;
        }
        if tok.is_word("ON") {
            cur += 1;
            let mut on_depth = 0i32;
            while cur < tokens.len() {
                let t = &tokens[cur];
                if t.is_punct('(') {
                    on_depth += 1;
                } else if t.is_punct(')') {
                    if on_depth == 0 {
                        break;
                    }
                    on_depth -= 1;
                } else if on_depth == 0
                    && (t.is_punct(',')
                        || t.is_word("JOIN")
                        || t.is_word("INNER")
                        || t.is_word("LEFT")
                        || t.is_word("RIGHT")
                        || t.is_word("CROSS")
                        || t.is_word("STRAIGHT_JOIN")
                        || t.is_word("NATURAL")
                        || stop_words.iter().any(|s| t.is_word(s)))
                {
                    break;
                }
                cur += 1;
            }
            continue;
        }
        if tok.is_word("USING") && tokens.get(cur + 1).is_some_and(|n| n.is_punct('(')) {
            cur = skip_parens(tokens, cur + 1);
            continue;
        }
        if let Some(parsed) = parse_single_table_ref(tokens, cur, default_database) {
            cur = parsed.end_idx;
            refs.push(parsed);
        } else {
            cur += 1;
        }
    }

    let is_multi = has_join_or_comma || refs.len() > 1;
    (refs, is_multi, cur)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeleteTargetToken {
    qualifier: Option<String>,
    name: String,
}

fn parse_delete_target_list(tokens: &[SqlToken], start_idx: usize, stop_words: &[&str]) -> (Vec<DeleteTargetToken>, usize) {
    let mut targets = Vec::new();
    let mut cur = start_idx;
    while cur < tokens.len() {
        let tok = &tokens[cur];
        if stop_words.iter().any(|w| tok.is_word(w)) {
            break;
        }
        if tok.is_punct(',') {
            cur += 1;
            continue;
        }
        let Some(first) = tok.ident_text() else {
            break;
        };
        if tokens.get(cur + 1).is_some_and(|t| t.is_punct('.')) {
            if tokens.get(cur + 2).is_some_and(|t| t.is_punct('*')) {
                targets.push(DeleteTargetToken {
                    qualifier: None,
                    name: first.to_string(),
                });
                cur += 3;
                continue;
            }
            if let Some(second) = tokens.get(cur + 2).and_then(SqlToken::ident_text) {
                cur += 3;
                if tokens.get(cur).is_some_and(|t| t.is_punct('.'))
                    && tokens.get(cur + 1).is_some_and(|t| t.is_punct('*'))
                {
                    cur += 2;
                }
                targets.push(DeleteTargetToken {
                    qualifier: Some(first.to_string()),
                    name: second.to_string(),
                });
                continue;
            }
        }
        targets.push(DeleteTargetToken {
            qualifier: None,
            name: first.to_string(),
        });
        cur += 1;
    }
    (targets, cur)
}

fn resolve_target_against_refs(
    target: &DeleteTargetToken,
    refs: &[ParsedTableRef],
) -> Option<(String, String)> {
    let matches: Vec<&ParsedTableRef> = refs
        .iter()
        .filter(|r| {
            if let Some(db_qual) = &target.qualifier {
                r.database.eq_ignore_ascii_case(db_qual) && r.table.eq_ignore_ascii_case(&target.name)
            } else if let Some(alias) = &r.alias {
                alias.eq_ignore_ascii_case(&target.name)
            } else {
                r.table.eq_ignore_ascii_case(&target.name)
            }
        })
        .collect();
    if matches.len() == 1 {
        Some((matches[0].database.clone(), matches[0].table.clone()))
    } else {
        None
    }
}

fn find_top_level_word(tokens: &[SqlToken], start_idx: usize, word: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (idx, tok) in tokens.iter().enumerate().skip(start_idx) {
        if tok.is_punct('(') {
            depth += 1;
        } else if tok.is_punct(')') {
            depth -= 1;
        } else if depth == 0 && tok.is_word(word) {
            return Some(idx);
        }
    }
    None
}

fn collect_update_assigned_tables(
    tokens: &[SqlToken],
    set_idx: usize,
    refs: &[ParsedTableRef],
) -> Option<Vec<(String, String)>> {
    let mut cur = set_idx + 1;
    let mut depth = 0i32;
    let mut expect_lhs = true;
    let mut resolved = Vec::new();

    while cur < tokens.len() {
        let tok = &tokens[cur];
        if tok.is_punct('(') {
            depth += 1;
            cur += 1;
            continue;
        }
        if tok.is_punct(')') {
            depth -= 1;
            cur += 1;
            continue;
        }
        if depth > 0 {
            cur += 1;
            continue;
        }
        if tok.is_word("WHERE") || tok.is_word("ORDER") || tok.is_word("LIMIT") {
            break;
        }
        if tok.is_punct(',') {
            expect_lhs = true;
            cur += 1;
            continue;
        }
        if expect_lhs {
            expect_lhs = false;
            // Parse `a.col = ...` or `db.tbl.col = ...` or bare `col = ...`
            let mut parts = Vec::new();
            let mut p = cur;
            while let Some(name) = tokens.get(p).and_then(SqlToken::ident_text) {
                parts.push(name.to_string());
                p += 1;
                if tokens.get(p).is_some_and(|t| t.is_punct('.')) {
                    p += 1;
                } else {
                    break;
                }
            }
            if parts.len() == 2 {
                let target = DeleteTargetToken {
                    qualifier: None,
                    name: parts[0].clone(),
                };
                resolved.push(resolve_target_against_refs(&target, refs)?);
            } else if parts.len() == 3 {
                let target = DeleteTargetToken {
                    qualifier: Some(parts[0].clone()),
                    name: parts[1].clone(),
                };
                resolved.push(resolve_target_against_refs(&target, refs)?);
            } else {
                // Unqualified assignment in a multi-table UPDATE: cannot reliably restrict
                return None;
            }
            cur = p;
            continue;
        }
        cur += 1;
    }

    if resolved.is_empty() {
        None
    } else {
        Some(dedup_targets(resolved))
    }
}

fn dedup_targets(targets: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (db, tbl) in targets {
        let key = (db.to_ascii_lowercase(), tbl.to_ascii_lowercase());
        if seen.insert(key) {
            out.push((db, tbl));
        }
    }
    out
}

pub fn parse_dml_target_tables(default_database: &str, sql: &str) -> Vec<(String, String)> {
    let Ok(validated) = validate_single_dml(sql) else {
        return Vec::new();
    };
    parse_targets_from_validated(default_database, &validated)
}

fn parse_targets_from_validated(default_database: &str, validated: &ValidatedDml) -> Vec<(String, String)> {
    let tokens = &validated.tokens;
    let mut cur = 1usize;
    match validated.kind {
        DmlKind::Insert | DmlKind::Replace => {
            while cur < tokens.len()
                && (tokens[cur].is_word("LOW_PRIORITY")
                    || tokens[cur].is_word("DELAYED")
                    || tokens[cur].is_word("HIGH_PRIORITY")
                    || tokens[cur].is_word("IGNORE")
                    || tokens[cur].is_word("INTO"))
            {
                cur += 1;
            }
            if let Some((db, tbl, _)) = read_qualified_ident(tokens, cur, default_database) {
                vec![(db, tbl)]
            } else {
                Vec::new()
            }
        }
        DmlKind::Update => {
            while cur < tokens.len()
                && (tokens[cur].is_word("LOW_PRIORITY") || tokens[cur].is_word("IGNORE"))
            {
                cur += 1;
            }
            let (refs, has_multi, next_idx) =
                parse_table_references(tokens, cur, default_database, &["SET"]);
            if refs.is_empty() {
                return Vec::new();
            }
            if has_multi && tokens.get(next_idx).is_some_and(|t| t.is_word("SET")) {
                if let Some(assigned) = collect_update_assigned_tables(tokens, next_idx, &refs) {
                    return assigned;
                }
            }
            dedup_targets(refs.into_iter().map(|r| (r.database, r.table)).collect())
        }
        DmlKind::Delete => {
            while cur < tokens.len()
                && (tokens[cur].is_word("LOW_PRIORITY")
                    || tokens[cur].is_word("QUICK")
                    || tokens[cur].is_word("IGNORE"))
            {
                cur += 1;
            }
            if tokens.get(cur).is_some_and(|t| t.is_word("FROM")) {
                cur += 1;
                let (targets, after_targets) = parse_delete_target_list(
                    tokens,
                    cur,
                    &["USING", "PARTITION", "WHERE", "ORDER", "LIMIT", "AS", "SET"],
                );
                if tokens.get(after_targets).is_some_and(|t| t.is_word("USING")) {
                    let (refs, _, _) = parse_table_references(
                        tokens,
                        after_targets + 1,
                        default_database,
                        &["WHERE", "ORDER", "LIMIT"],
                    );
                    let mut resolved = Vec::new();
                    for target in &targets {
                        if let Some(pair) = resolve_target_against_refs(target, &refs) {
                            resolved.push(pair);
                        } else {
                            return dedup_targets(
                                refs.into_iter().map(|r| (r.database, r.table)).collect(),
                            );
                        }
                    }
                    return dedup_targets(resolved);
                }
                if let Some((db, tbl, _)) = read_qualified_ident(tokens, cur, default_database) {
                    return vec![(db, tbl)];
                }
                Vec::new()
            } else {
                let (targets, after_targets) = parse_delete_target_list(tokens, cur, &["FROM"]);
                if !tokens.get(after_targets).is_some_and(|t| t.is_word("FROM")) {
                    return Vec::new();
                }
                let (refs, _, _) = parse_table_references(
                    tokens,
                    after_targets + 1,
                    default_database,
                    &["WHERE", "ORDER", "LIMIT"],
                );
                if refs.is_empty() {
                    return Vec::new();
                }
                let mut resolved = Vec::new();
                for target in &targets {
                    if let Some(pair) = resolve_target_against_refs(target, &refs) {
                        resolved.push(pair);
                    } else {
                        return dedup_targets(
                            refs.into_iter().map(|r| (r.database, r.table)).collect(),
                        );
                    }
                }
                dedup_targets(resolved)
            }
        }
    }
}

/// Drop-in replacement for `sql_console::affected_object`, using full tokenizer
/// so backtick-quoted identifiers, modifiers, and tight `tbl(col)` parse cleanly.
pub(crate) fn affected_object_sql(sql: &str) -> String {
    let Ok(tokenized) = tokenize_mysql(sql) else {
        return "(sql_console)".into();
    };
    let tokens = &tokenized.tokens;
    if tokens.is_empty() {
        return "(sql_console)".into();
    }
    let first = match &tokens[0].kind {
        SqlTokenKind::Word(w) => w.to_ascii_uppercase(),
        _ => return "(sql_console)".into(),
    };
    if matches!(first.as_str(), "INSERT" | "UPDATE" | "DELETE" | "REPLACE") {
        let targets = parse_dml_target_tables("", sql);
        if let Some((db, tbl)) = targets.into_iter().next() {
            if db.is_empty() {
                return tbl;
            }
            return format!("{db}.{tbl}");
        }
        return "(sql_console)".into();
    }
    if matches!(
        first.as_str(),
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME"
    ) {
        let mut depth = 0i32;
        for (idx, tok) in tokens.iter().enumerate() {
            if tok.is_punct('(') {
                depth += 1;
            } else if tok.is_punct(')') {
                depth -= 1;
            } else if depth == 0
                && (tok.is_word("TABLE")
                    || tok.is_word("VIEW")
                    || tok.is_word("DATABASE")
                    || tok.is_word("INDEX"))
            {
                let mut cur = idx + 1;
                if tokens.get(cur).is_some_and(|t| t.is_word("IF")) {
                    cur += 1;
                    if tokens.get(cur).is_some_and(|t| t.is_word("NOT")) {
                        cur += 1;
                    }
                    if tokens.get(cur).is_some_and(|t| t.is_word("EXISTS")) {
                        cur += 1;
                    }
                }
                if let Some((db, tbl, _)) = read_qualified_ident(tokens, cur, "") {
                    if db.is_empty() {
                        return tbl;
                    }
                    return format!("{db}.{tbl}");
                }
                break;
            }
        }
    }
    "(sql_console)".into()
}

// ---- Table audit specification & row diffing --------------------------------

#[derive(Debug, Clone)]
pub struct TableAuditSpec {
    pub database: String,
    pub table_name: String,
    pub pk_cols: Vec<String>,
    pub insertable_cols: Vec<String>,
    pub json_cols: HashSet<String>,
    pub auto_increment_pk: Option<String>,
}

const UNSUPPORTED_AUDIT_BASE_TYPES: &[&str] = &[
    "binary",
    "varbinary",
    "tinyblob",
    "blob",
    "mediumblob",
    "longblob",
    "geometry",
    "point",
    "linestring",
    "polygon",
    "multipoint",
    "multilinestring",
    "multipolygon",
    "geomcollection",
    "geometrycollection",
    "bit",
];

fn column_base_type(col: &crate::types::ColumnMeta) -> String {
    let raw = col
        .data_type
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&col.column_type);
    raw.trim()
        .split(|c: char| c == '(' || c.is_ascii_whitespace())
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn build_table_audit_spec(database: &str, meta: &TableMeta) -> Result<TableAuditSpec, &'static str> {
    let col_by_lower: HashMap<String, &crate::types::ColumnMeta> = meta
        .columns
        .iter()
        .map(|c| (c.column_name.to_ascii_lowercase(), c))
        .collect();

    let mut pk_cols = Vec::new();
    let mut seen_pk = HashSet::new();
    for pk in &meta.primary_key_order {
        if let Some(col) = col_by_lower.get(&pk.to_ascii_lowercase()) {
            if seen_pk.insert(col.column_name.to_ascii_lowercase()) {
                pk_cols.push(col.column_name.clone());
            }
        }
    }
    for col in &meta.columns {
        if col.is_primary_key && seen_pk.insert(col.column_name.to_ascii_lowercase()) {
            pk_cols.push(col.column_name.clone());
        }
    }
    if pk_cols.is_empty() {
        return Err("目标表无主键，未记录字段级明细，需手动回滚");
    }

    let insertable_cols: Vec<String> = meta
        .columns
        .iter()
        .filter(|c| !c.is_generated)
        .map(|c| c.column_name.clone())
        .collect();
    if insertable_cols.is_empty() {
        return Err("目标表无可记录字段，未记录字段级明细，需手动回滚");
    }

    for col in &meta.columns {
        if col.is_generated && !col.is_primary_key {
            continue;
        }
        let base = column_base_type(col);
        if UNSUPPORTED_AUDIT_BASE_TYPES.contains(&base.as_str()) {
            return Err("目标表含二进制或空间字段，未记录字段级明细，需手动回滚");
        }
    }

    let json_cols = meta
        .columns
        .iter()
        .filter(|c| column_base_type(c) == "json")
        .map(|c| c.column_name.clone())
        .collect();

    let auto_increment_pk = if pk_cols.len() == 1 {
        col_by_lower
            .get(&pk_cols[0].to_ascii_lowercase())
            .filter(|c| c.is_auto_increment)
            .map(|c| c.column_name.clone())
    } else {
        None
    };

    Ok(TableAuditSpec {
        database: database.to_string(),
        table_name: meta.table_name.clone(),
        pk_cols,
        insertable_cols,
        json_cols,
        auto_increment_pk,
    })
}

pub type CapturedRow = BTreeMap<String, Option<String>>;
type PkKey = Vec<Option<String>>;

fn row_pk_key(spec: &TableAuditSpec, row: &CapturedRow) -> PkKey {
    spec.pk_cols
        .iter()
        .map(|pk| row.get(pk).cloned().unwrap_or(None))
        .collect()
}

fn row_identity_string_map(spec: &TableAuditSpec, row: &CapturedRow) -> BTreeMap<String, String> {
    spec.pk_cols
        .iter()
        .map(|pk| (pk.clone(), row.get(pk).and_then(|v| v.clone()).unwrap_or_default()))
        .collect()
}

fn row_identity_nullable_map(spec: &TableAuditSpec, row: &CapturedRow) -> RowIdentity {
    spec.pk_cols
        .iter()
        .map(|pk| (pk.clone(), row.get(pk).cloned().unwrap_or(None)))
        .collect()
}

fn row_identity_json(spec: &TableAuditSpec, row: &CapturedRow) -> serde_json::Value {
    serde_json::to_value(row_identity_nullable_map(spec, row)).unwrap_or_default()
}

fn ordered_row_json(cols: &[String], row: &CapturedRow) -> String {
    let map: BTreeMap<&str, &Option<String>> = cols
        .iter()
        .map(|c| (c.as_str(), row.get(c).unwrap_or(&None)))
        .collect();
    serde_json::to_string(&map).unwrap_or_default()
}

pub fn build_insert_pending(
    spec: &TableAuditSpec,
    after: &CapturedRow,
) -> Result<audit::PendingAudit, String> {
    let id_str_map: HashMap<String, String> = row_identity_string_map(spec, after)
        .into_iter()
        .collect();
    let (inverse_sql, inverse_binds, rollback_strategy) =
        audit::build_insert_inverse(&spec.database, &spec.table_name, &id_str_map)?;
    if rollback_strategy != audit::STRATEGY_AUTO || inverse_sql.is_none() {
        return Err("无法生成新增行回滚 SQL".into());
    }
    let ordered_vals = audit::preimage_vector(
        &spec.insertable_cols,
        &after.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
    );
    let (forward_sql, forward_binds) = audit::build_delete_inverse(
        &spec.database,
        &spec.table_name,
        &spec.insertable_cols,
        &ordered_vals,
    );
    Ok(audit::PendingAudit {
        operation: "INSERT",
        column_name: None,
        old_value: None,
        new_value: Some(ordered_row_json(&spec.insertable_cols, after)),
        row_identity: Some(row_identity_json(spec, after)),
        forward_sql,
        forward_binds,
        inverse_sql,
        inverse_binds,
        rollback_strategy,
        notes: None,
    })
}

pub fn build_delete_pending(
    spec: &TableAuditSpec,
    before: &CapturedRow,
) -> Result<audit::PendingAudit, String> {
    let id_nullable: RowIdentity = row_identity_nullable_map(spec, before);
    let (forward_sql, forward_binds) =
        audit::build_delete_forward_nullable(&spec.database, &spec.table_name, &id_nullable)?;
    let ordered_vals = audit::preimage_vector(
        &spec.insertable_cols,
        &before.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
    );
    let (inverse_sql, inverse_binds) = audit::build_delete_inverse(
        &spec.database,
        &spec.table_name,
        &spec.insertable_cols,
        &ordered_vals,
    );
    Ok(audit::PendingAudit {
        operation: "DELETE",
        column_name: None,
        old_value: Some(ordered_row_json(&spec.insertable_cols, before)),
        new_value: None,
        row_identity: Some(row_identity_json(spec, before)),
        forward_sql,
        forward_binds,
        inverse_sql: Some(inverse_sql),
        inverse_binds,
        rollback_strategy: audit::STRATEGY_AUTO,
        notes: None,
    })
}

pub fn build_update_pending(
    spec: &TableAuditSpec,
    before: &CapturedRow,
    after: &CapturedRow,
) -> Result<Option<audit::PendingAudit>, String> {
    let mut changes = Vec::new();
    for col in &spec.insertable_cols {
        let old_val = before.get(col).cloned().unwrap_or(None);
        let new_val = after.get(col).cloned().unwrap_or(None);
        if old_val != new_val {
            changes.push(CellUpdateChange {
                column_name: col.clone(),
                old_value: old_val,
                new_value: new_val,
            });
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let before_id: RowIdentity = row_identity_nullable_map(spec, before);
    let (forward_sql, forward_binds, inverse_sql, inverse_binds) = audit::build_row_update_inverse(
        &spec.database,
        &spec.table_name,
        &before_id,
        &changes,
        &spec.json_cols,
    )?;
    let grouped = changes.len() > 1;
    let old_value = if grouped {
        let map: BTreeMap<&str, &Option<String>> = changes
            .iter()
            .map(|c| (c.column_name.as_str(), &c.old_value))
            .collect();
        Some(serde_json::to_string(&map).unwrap_or_default())
    } else {
        changes[0].old_value.clone()
    };
    let new_value = if grouped {
        let map: BTreeMap<&str, &Option<String>> = changes
            .iter()
            .map(|c| (c.column_name.as_str(), &c.new_value))
            .collect();
        Some(serde_json::to_string(&map).unwrap_or_default())
    } else {
        changes[0].new_value.clone()
    };
    Ok(Some(audit::PendingAudit {
        operation: "UPDATE",
        column_name: (!grouped).then(|| changes[0].column_name.clone()),
        old_value,
        new_value,
        row_identity: Some(row_identity_json(spec, before)),
        forward_sql,
        forward_binds,
        inverse_sql: Some(inverse_sql),
        inverse_binds,
        rollback_strategy: audit::STRATEGY_AUTO,
        notes: None,
    }))
}

#[derive(Debug, Default)]
pub struct DiffOutcome {
    pub pendings: Vec<audit::PendingAudit>,
    pub inserted: usize,
    pub updated: usize,
    pub deleted: usize,
}

pub fn diff_table_rows(
    spec: &TableAuditSpec,
    before: &[CapturedRow],
    after: &[CapturedRow],
    is_update: bool,
) -> Result<DiffOutcome, String> {
    let mut before_map: HashMap<PkKey, &CapturedRow> = HashMap::with_capacity(before.len());
    let mut before_order: Vec<PkKey> = Vec::with_capacity(before.len());
    for row in before {
        let key = row_pk_key(spec, row);
        if before_map.insert(key.clone(), row).is_none() {
            before_order.push(key);
        }
    }
    let mut after_map: HashMap<PkKey, &CapturedRow> = HashMap::with_capacity(after.len());
    let mut after_order: Vec<PkKey> = Vec::with_capacity(after.len());
    for row in after {
        let key = row_pk_key(spec, row);
        if after_map.insert(key.clone(), row).is_none() {
            after_order.push(key);
        }
    }

    let mut deleted_keys = Vec::new();
    let mut updated_keys = Vec::new();
    for key in &before_order {
        if after_map.contains_key(key) {
            updated_keys.push(key);
        } else {
            deleted_keys.push(key);
        }
    }
    let mut inserted_keys = Vec::new();
    for key in &after_order {
        if !before_map.contains_key(key) {
            inserted_keys.push(key);
        }
    }

    // Single-row primary-key UPDATE: pair the removed old-PK image and the new-PK image into one UPDATE.
    if is_update && deleted_keys.len() == 1 && inserted_keys.len() == 1 && updated_keys.is_empty() {
        let old_row = before_map[deleted_keys[0]];
        let new_row = after_map[inserted_keys[0]];
        if let Some(pending) = build_update_pending(spec, old_row, new_row)? {
            return Ok(DiffOutcome {
                pendings: vec![pending],
                inserted: 0,
                updated: 1,
                deleted: 0,
            });
        }
        return Ok(DiffOutcome::default());
    }

    let mut out = DiffOutcome::default();
    for key in deleted_keys {
        out.pendings.push(build_delete_pending(spec, before_map[key])?);
        out.deleted += 1;
    }
    for key in updated_keys {
        if let Some(pending) = build_update_pending(spec, before_map[key], after_map[key])? {
            out.pendings.push(pending);
            out.updated += 1;
        }
    }
    for key in inserted_keys {
        out.pendings.push(build_insert_pending(spec, after_map[key])?);
        out.inserted += 1;
    }
    Ok(out)
}

// ---- SQL clause inspection for targeted Modes 1/2/3 -------------------------

fn has_nondeterministic_fn(tokens: &[SqlToken]) -> bool {
    tokens.windows(2).any(|w| {
        (w[0].is_word("RAND") || w[0].is_word("UUID") || w[0].is_word("UUID_SHORT"))
            && w[1].is_punct('(')
    })
}

fn has_top_level_limit_without_order(tokens: &[SqlToken], start_idx: usize) -> bool {
    let has_order = find_top_level_word(tokens, start_idx, "ORDER").is_some();
    let has_limit = find_top_level_word(tokens, start_idx, "LIMIT").is_some();
    has_limit && !has_order
}

fn parse_top_level_limit_count(tokens: &[SqlToken], start_idx: usize) -> Option<usize> {
    let limit_idx = find_top_level_word(tokens, start_idx, "LIMIT")?;
    let next = tokens.get(limit_idx + 1)?;
    match &next.kind {
        SqlTokenKind::Number(n) => {
            if tokens.get(limit_idx + 2).is_some_and(|t| t.is_punct(',')) {
                // `LIMIT offset, count`
                match &tokens.get(limit_idx + 3)?.kind {
                    SqlTokenKind::Number(c) => c.parse::<usize>().ok(),
                    _ => None,
                }
            } else {
                n.parse::<usize>().ok()
            }
        }
        _ => None,
    }
}

#[derive(Debug)]
struct TargetedDeletePlan<'a> {
    table_alias: Option<String>,
    from_tail_sql: &'a str,
    has_limit: bool,
    limit_count: Option<usize>,
}

fn analyze_targeted_delete<'a>(
    sql: &'a str,
    validated: &ValidatedDml,
    default_database: &str,
) -> Option<TargetedDeletePlan<'a>> {
    if validated.kind != DmlKind::Delete || validated.has_conditional_comment {
        return None;
    }
    let tokens = &validated.tokens;
    let mut cur = 1usize;
    while cur < tokens.len()
        && (tokens[cur].is_word("LOW_PRIORITY")
            || tokens[cur].is_word("QUICK")
            || tokens[cur].is_word("IGNORE"))
    {
        cur += 1;
    }
    if !tokens.get(cur).is_some_and(|t| t.is_word("FROM")) {
        return None;
    }
    let from_idx = cur;
    cur += 1;
    let parsed_ref = parse_single_table_ref(tokens, cur, default_database)?;
    let tail_start = parsed_ref.end_idx;
    if let Some(next) = tokens.get(tail_start) {
        if next.is_punct(',')
            || next.is_word("USING")
            || next.is_word("JOIN")
            || next.is_word("INNER")
            || next.is_word("LEFT")
            || next.is_word("RIGHT")
            || next.is_word("CROSS")
        {
            return None;
        }
    }
    if has_nondeterministic_fn(&tokens[tail_start..])
        || has_top_level_limit_without_order(tokens, tail_start)
    {
        return None;
    }
    let has_limit = find_top_level_word(tokens, tail_start, "LIMIT").is_some();
    let limit_count = parse_top_level_limit_count(tokens, tail_start);
    let from_target_start = tokens.get(from_idx + 1)?.start;
    Some(TargetedDeletePlan {
        table_alias: parsed_ref.alias,
        from_tail_sql: &sql[from_target_start..validated.stmt_end],
        has_limit,
        limit_count,
    })
}

#[derive(Debug)]
struct TargetedUpdatePlan<'a> {
    table_alias: Option<String>,
    table_ref_sql: &'a str,
    where_order_limit_sql: &'a str,
    has_limit: bool,
    limit_count: Option<usize>,
}

fn update_assigns_pk(
    tokens: &[SqlToken],
    set_idx: usize,
    pk_cols: &[String],
) -> bool {
    let pk_lower: HashSet<String> = pk_cols.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut cur = set_idx + 1;
    let mut depth = 0i32;
    let mut expect_lhs = true;

    while cur < tokens.len() {
        let tok = &tokens[cur];
        if tok.is_punct('(') {
            depth += 1;
            cur += 1;
            continue;
        }
        if tok.is_punct(')') {
            depth -= 1;
            cur += 1;
            continue;
        }
        if depth > 0 {
            cur += 1;
            continue;
        }
        if tok.is_word("WHERE") || tok.is_word("ORDER") || tok.is_word("LIMIT") {
            break;
        }
        if tok.is_punct(',') {
            expect_lhs = true;
            cur += 1;
            continue;
        }
        if expect_lhs {
            expect_lhs = false;
            let mut last_part = None;
            let mut p = cur;
            while let Some(name) = tokens.get(p).and_then(SqlToken::ident_text) {
                last_part = Some(name);
                p += 1;
                if tokens.get(p).is_some_and(|t| t.is_punct('.')) {
                    p += 1;
                } else {
                    break;
                }
            }
            if let Some(col_name) = last_part {
                if pk_lower.contains(&col_name.to_ascii_lowercase()) {
                    return true;
                }
            } else {
                // Unexpected LHS shape; treat conservatively as PK-modifying.
                return true;
            }
            cur = p;
            continue;
        }
        cur += 1;
    }
    false
}

fn analyze_targeted_update<'a>(
    sql: &'a str,
    validated: &ValidatedDml,
    default_database: &str,
    pk_cols: &[String],
) -> Option<TargetedUpdatePlan<'a>> {
    if validated.kind != DmlKind::Update || validated.has_conditional_comment {
        return None;
    }
    let tokens = &validated.tokens;
    let mut cur = 1usize;
    while cur < tokens.len()
        && (tokens[cur].is_word("LOW_PRIORITY") || tokens[cur].is_word("IGNORE"))
    {
        cur += 1;
    }
    let (refs, has_multi, set_idx) =
        parse_table_references(tokens, cur, default_database, &["SET"]);
    if has_multi || refs.len() != 1 || !tokens.get(set_idx).is_some_and(|t| t.is_word("SET")) {
        return None;
    }
    if update_assigns_pk(tokens, set_idx, pk_cols) {
        return None;
    }
    let tail_start = [
        find_top_level_word(tokens, set_idx + 1, "WHERE"),
        find_top_level_word(tokens, set_idx + 1, "ORDER"),
        find_top_level_word(tokens, set_idx + 1, "LIMIT"),
    ]
    .into_iter()
    .flatten()
    .min();
    if let Some(idx) = tail_start {
        if has_nondeterministic_fn(&tokens[idx..]) || has_top_level_limit_without_order(tokens, idx) {
            return None;
        }
    }
    let table_ref_start = tokens[cur].start;
    let table_ref_end = tokens[refs[0].end_idx - 1].end;
    let where_order_limit_sql = match tail_start {
        Some(idx) => &sql[tokens[idx].start..validated.stmt_end],
        None => "",
    };
    let has_limit = tail_start
        .and_then(|idx| find_top_level_word(tokens, idx, "LIMIT"))
        .is_some();
    let limit_count = tail_start.and_then(|idx| parse_top_level_limit_count(tokens, idx));

    Some(TargetedUpdatePlan {
        table_alias: refs[0].alias.clone(),
        table_ref_sql: &sql[table_ref_start..table_ref_end],
        where_order_limit_sql,
        has_limit,
        limit_count,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InsertAuditPlan {
    /// Plain single-row INSERT where the single auto_increment PK is omitted or NULL/DEFAULT/0.
    SingleAutoIncrement,
    /// Explicit literal PK values for every PK column across all inserted/replaced rows.
    ExplicitLiteralPks {
        pk_tuples: Vec<Vec<String>>,
        is_plain_insert: bool,
        may_update_existing: bool,
    },
}

fn is_literal_prefix_keyword(tok: &SqlToken) -> bool {
    matches!(
        &tok.kind,
        SqlTokenKind::Word(w) if matches!(
            w.to_ascii_uppercase().as_str(),
            "X" | "B" | "N" | "DATE" | "TIME" | "TIMESTAMP" | "BINARY" | "_UTF8" | "_UTF8MB4" | "_LATIN1"
        )
    ) || matches!(&tok.kind, SqlTokenKind::Word(w) if w.starts_with('_'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ExprKind {
    Literal(String),
    AutoPlaceholder,
    Complex,
}

fn eval_simple_value_expr(tokens: &[SqlToken]) -> ExprKind {
    if tokens.is_empty() {
        return ExprKind::Complex;
    }
    if tokens.len() == 1 {
        match &tokens[0].kind {
            SqlTokenKind::Word(w)
                if w.eq_ignore_ascii_case("NULL") || w.eq_ignore_ascii_case("DEFAULT") =>
            {
                return ExprKind::AutoPlaceholder;
            }
            SqlTokenKind::Number(n) => return ExprKind::Literal(n.clone()),
            SqlTokenKind::StringLit {
                value,
                has_backslash: false,
            } => return ExprKind::Literal(value.clone()),
            _ => return ExprKind::Complex,
        }
    }
    if tokens.len() == 2 {
        if tokens[0].is_punct('-') {
            if let SqlTokenKind::Number(n) = &tokens[1].kind {
                return ExprKind::Literal(format!("-{n}"));
            }
        } else if tokens[0].is_punct('+') {
            if let SqlTokenKind::Number(n) = &tokens[1].kind {
                return ExprKind::Literal(n.clone());
            }
        } else if is_literal_prefix_keyword(&tokens[0]) {
            return ExprKind::Complex;
        }
    }
    ExprKind::Complex
}

fn split_top_level_commas(tokens: &[SqlToken]) -> Vec<&[SqlToken]> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (idx, tok) in tokens.iter().enumerate() {
        if tok.is_punct('(') {
            depth += 1;
        } else if tok.is_punct(')') {
            depth -= 1;
        } else if depth == 0 && tok.is_punct(',') {
            parts.push(&tokens[start..idx]);
            start = idx + 1;
        }
    }
    if start <= tokens.len() {
        parts.push(&tokens[start..]);
    }
    parts
}

fn parse_insert_set_assignments(
    tokens: &[SqlToken],
    set_idx: usize,
) -> Option<(Vec<String>, Vec<Vec<SqlToken>>, usize)> {
    let mut cols = Vec::new();
    let mut vals = Vec::new();
    let mut cur = set_idx + 1;
    let mut depth = 0i32;

    while cur < tokens.len() {
        // Check end of SET clause (`AS alias` or `ON DUPLICATE KEY UPDATE`)
        if depth == 0
            && (tokens[cur].is_word("AS")
                || (tokens[cur].is_word("ON")
                    && tokens.get(cur + 1).is_some_and(|t| t.is_word("DUPLICATE"))))
        {
            break;
        }
        let col_tok = tokens.get(cur)?;
        let col_name = if tokens.get(cur + 1).is_some_and(|t| t.is_punct('.')) {
            let c = tokens.get(cur + 2)?.ident_text()?;
            cur += 3;
            c.to_string()
        } else {
            let c = col_tok.ident_text()?;
            cur += 1;
            c.to_string()
        };
        if !tokens.get(cur).is_some_and(|t| t.is_punct('=')) {
            return None;
        }
        cur += 1;
        let val_start = cur;
        while cur < tokens.len() {
            let t = &tokens[cur];
            if t.is_punct('(') {
                depth += 1;
            } else if t.is_punct(')') {
                depth -= 1;
            } else if depth == 0
                && (t.is_punct(',')
                    || t.is_word("AS")
                    || (t.is_word("ON")
                        && tokens.get(cur + 1).is_some_and(|n| n.is_word("DUPLICATE"))))
            {
                break;
            }
            cur += 1;
        }
        cols.push(col_name);
        vals.push(tokens[val_start..cur].to_vec());
        if tokens.get(cur).is_some_and(|t| t.is_punct(',')) {
            cur += 1;
        } else {
            break;
        }
    }
    Some((cols, vals, cur))
}

fn analyze_targeted_insert(
    validated: &ValidatedDml,
    default_database: &str,
    spec: &TableAuditSpec,
    has_secondary_unique_index: bool,
) -> Option<InsertAuditPlan> {
    if !matches!(validated.kind, DmlKind::Insert | DmlKind::Replace) || validated.has_conditional_comment {
        return None;
    }
    let tokens = &validated.tokens;
    let is_replace = validated.kind == DmlKind::Replace;
    let mut is_ignore = false;
    let mut cur = 1usize;
    while cur < tokens.len()
        && (tokens[cur].is_word("LOW_PRIORITY")
            || tokens[cur].is_word("DELAYED")
            || tokens[cur].is_word("HIGH_PRIORITY")
            || tokens[cur].is_word("IGNORE")
            || tokens[cur].is_word("INTO"))
    {
        if tokens[cur].is_word("IGNORE") {
            is_ignore = true;
        }
        cur += 1;
    }
    let (_, _, after_table) = read_qualified_ident(tokens, cur, default_database)?;
    cur = after_table;
    if tokens.get(cur).is_some_and(|t| t.is_word("PARTITION"))
        && tokens.get(cur + 1).is_some_and(|t| t.is_punct('('))
    {
        cur = skip_parens(tokens, cur + 1);
    }

    // Optional column list `(c1, c2, ...)` before VALUES/VALUE/SET/SELECT
    let explicit_cols: Option<Vec<String>> = if tokens.get(cur).is_some_and(|t| t.is_punct('(')) {
        let end_paren = skip_parens(tokens, cur);
        let inner = &tokens[cur + 1..end_paren.saturating_sub(1)];
        let mut cols = Vec::new();
        for part in split_top_level_commas(inner) {
            if part.len() == 1 {
                cols.push(part[0].ident_text()?.to_string());
            } else {
                return None;
            }
        }
        cur = end_paren;
        Some(cols)
    } else {
        None
    };

    let (cols, value_rows, tail_idx): (Vec<String>, Vec<Vec<Vec<SqlToken>>>, usize) =
        if tokens.get(cur).is_some_and(|t| t.is_word("VALUES") || t.is_word("VALUE")) {
            let cols = match explicit_cols {
                Some(c) => c,
                None => spec.insertable_cols.clone(),
            };
            cur += 1;
            let mut rows = Vec::new();
            while cur < tokens.len() {
                if !tokens[cur].is_punct('(') {
                    break;
                }
                let end_paren = skip_parens(tokens, cur);
                let inner = &tokens[cur + 1..end_paren.saturating_sub(1)];
                let fields: Vec<Vec<SqlToken>> = split_top_level_commas(inner)
                    .into_iter()
                    .map(|slice| slice.to_vec())
                    .collect();
                if fields.len() != cols.len() {
                    return None;
                }
                rows.push(fields);
                cur = end_paren;
                if tokens.get(cur).is_some_and(|t| t.is_punct(',')) {
                    cur += 1;
                } else {
                    break;
                }
            }
            if rows.is_empty() {
                return None;
            }
            (cols, rows, cur)
        } else if tokens.get(cur).is_some_and(|t| t.is_word("SET")) && explicit_cols.is_none() {
            let (cols, row, after_set) = parse_insert_set_assignments(tokens, cur)?;
            if cols.is_empty() {
                return None;
            }
            (cols, vec![row], after_set)
        } else {
            // `INSERT ... SELECT` / `INSERT ... TABLE` / `DEFAULT VALUES` -> Mode 4
            return None;
        };

    // Optional MySQL 8 `AS row_alias` before `ON DUPLICATE KEY UPDATE`
    let mut tail = tail_idx;
    if tokens.get(tail).is_some_and(|t| t.is_word("AS"))
        && tokens.get(tail + 1).and_then(SqlToken::ident_text).is_some()
    {
        tail += 2;
        if tokens.get(tail).is_some_and(|t| t.is_punct('(')) {
            tail = skip_parens(tokens, tail);
        }
    }

    let on_dup_idx = if tokens.get(tail).is_some_and(|t| t.is_word("ON"))
        && tokens.get(tail + 1).is_some_and(|t| t.is_word("DUPLICATE"))
        && tokens.get(tail + 2).is_some_and(|t| t.is_word("KEY"))
        && tokens.get(tail + 3).is_some_and(|t| t.is_word("UPDATE"))
    {
        Some(tail + 3)
    } else {
        None
    };

    let has_on_dup = on_dup_idx.is_some();
    if let Some(dup_set_idx) = on_dup_idx {
        if has_secondary_unique_index || update_assigns_pk(tokens, dup_set_idx, &spec.pk_cols) {
            return None;
        }
    }
    if is_replace && has_secondary_unique_index {
        return None;
    }

    // Map PK columns into `cols`
    let col_index: HashMap<String, usize> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| (c.to_ascii_lowercase(), i))
        .collect();
    let pk_positions: Vec<Option<usize>> = spec
        .pk_cols
        .iter()
        .map(|pk| col_index.get(&pk.to_ascii_lowercase()).copied())
        .collect();

    // Mode 3a: plain single-row auto_increment INSERT with omitted/NULL/DEFAULT/0 PK
    if !is_replace && !has_on_dup && value_rows.len() == 1 {
        if let Some(auto_pk) = &spec.auto_increment_pk {
            let pk_expr = pk_positions[0].and_then(|pos| value_rows[0].get(pos));
            let is_auto = match pk_expr {
                None => true,
                Some(slice) => match eval_simple_value_expr(slice) {
                    ExprKind::AutoPlaceholder => true,
                    ExprKind::Literal(v) if v == "0" => true,
                    _ => false,
                },
            };
            if is_auto && auto_pk == &spec.pk_cols[0] {
                return Some(InsertAuditPlan::SingleAutoIncrement);
            }
        }
    }

    // Mode 3b: every PK column present with an explicit literal value
    if pk_positions.iter().any(Option::is_none) {
        return None;
    }
    let mut pk_tuples = Vec::with_capacity(value_rows.len());
    let mut seen = HashSet::new();
    for row in &value_rows {
        let mut tuple = Vec::with_capacity(spec.pk_cols.len());
        for (pk_idx, pos_opt) in pk_positions.iter().enumerate() {
            let pos = (*pos_opt)?;
            match eval_simple_value_expr(&row[pos]) {
                ExprKind::Literal(val) => {
                    if spec.auto_increment_pk.as_deref() == Some(spec.pk_cols[pk_idx].as_str())
                        && val == "0"
                    {
                        return None;
                    }
                    tuple.push(val);
                }
                ExprKind::AutoPlaceholder | ExprKind::Complex => return None,
            }
        }
        if seen.insert(tuple.clone()) {
            pk_tuples.push(tuple);
        }
    }

    Some(InsertAuditPlan::ExplicitLiteralPks {
        pk_tuples,
        is_plain_insert: !is_replace && !is_ignore && !has_on_dup,
        may_update_existing: is_replace || has_on_dup,
    })
}

// ---- MySQL transaction query helpers ---------------------------------------

fn cast_projection(cols: &[String], alias: Option<&str>) -> String {
    cols.iter()
        .map(|c| {
            let esc = db::escape_ident(c);
            match alias {
                Some(a) => format!("CAST(`{}`.`{esc}` AS CHAR) AS `{esc}`", db::escape_ident(a)),
                None => format!("CAST(`{esc}` AS CHAR) AS `{esc}`"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn decode_captured_rows(
    rows: &[sqlx::mysql::MySqlRow],
    cols: &[String],
) -> Result<Vec<CapturedRow>, String> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let mut map = BTreeMap::new();
        for (i, col) in cols.iter().enumerate() {
            let val = mysql_text::optional_string(row, i)
                .map_err(|e| format!("读取审计字段 `{col}` 失败: {e}"))?;
            map.insert(col.clone(), val);
        }
        out.push(map);
    }
    Ok(out)
}

pub(super) async fn fetch_rows_by_pk_tuples(
    tx: &mut Transaction<'_, MySql>,
    spec: &TableAuditSpec,
    pk_tuples: &[Vec<String>],
    for_update: bool,
) -> Result<Vec<CapturedRow>, String> {
    if pk_tuples.is_empty() {
        return Ok(Vec::new());
    }
    let projection = cast_projection(&spec.insertable_cols, None);
    let table_sql = db::qualified_table(&spec.database, &spec.table_name);
    let lock_clause = if for_update { " FOR UPDATE" } else { "" };
    let mut collected = Vec::with_capacity(pk_tuples.len());

    for chunk in pk_tuples.chunks(PK_FETCH_CHUNK_SIZE) {
        let where_sql = if spec.pk_cols.len() == 1 {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            format!("`{}` IN ({placeholders})", db::escape_ident(&spec.pk_cols[0]))
        } else {
            let col_tuple = spec
                .pk_cols
                .iter()
                .map(|c| format!("`{}`", db::escape_ident(c)))
                .collect::<Vec<_>>()
                .join(", ");
            let row_placeholder = format!("({})", vec!["?"; spec.pk_cols.len()].join(", "));
            let tuple_list = vec![row_placeholder; chunk.len()].join(", ");
            format!("({col_tuple}) IN ({tuple_list})")
        };
        let sql = format!("SELECT {projection} FROM {table_sql} WHERE {where_sql}{lock_clause}");
        let mut query = sqlx::query(&sql);
        for tuple in chunk {
            for val in tuple {
                query = query.bind(val);
            }
        }
        let rows = query
            .fetch_all(&mut **tx)
            .await
            .map_err(|e| format!("按主键读取审计数据失败: {e}"))?;
        collected.extend(decode_captured_rows(&rows, &spec.insertable_cols)?);
    }
    Ok(collected)
}

async fn fetch_existing_pks_by_tuples(
    tx: &mut Transaction<'_, MySql>,
    spec: &TableAuditSpec,
    pk_tuples: &[Vec<String>],
) -> Result<HashSet<PkKey>, String> {
    if pk_tuples.is_empty() {
        return Ok(HashSet::new());
    }
    let projection = cast_projection(&spec.pk_cols, None);
    let table_sql = db::qualified_table(&spec.database, &spec.table_name);
    let mut surviving = HashSet::new();

    for chunk in pk_tuples.chunks(PK_FETCH_CHUNK_SIZE) {
        let where_sql = if spec.pk_cols.len() == 1 {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            format!("`{}` IN ({placeholders})", db::escape_ident(&spec.pk_cols[0]))
        } else {
            let col_tuple = spec
                .pk_cols
                .iter()
                .map(|c| format!("`{}`", db::escape_ident(c)))
                .collect::<Vec<_>>()
                .join(", ");
            let row_placeholder = format!("({})", vec!["?"; spec.pk_cols.len()].join(", "));
            let tuple_list = vec![row_placeholder; chunk.len()].join(", ");
            format!("({col_tuple}) IN ({tuple_list})")
        };
        let sql = format!("SELECT {projection} FROM {table_sql} WHERE {where_sql}");
        let mut query = sqlx::query(&sql);
        for tuple in chunk {
            for val in tuple {
                query = query.bind(val);
            }
        }
        let rows = query
            .fetch_all(&mut **tx)
            .await
            .map_err(|e| format!("复核剩余主键失败: {e}"))?;
        for decoded in decode_captured_rows(&rows, &spec.pk_cols)? {
            surviving.insert(row_pk_key(spec, &decoded));
        }
    }
    Ok(surviving)
}

async fn has_secondary_unique(
    pool: &MySqlPool,
    database: &str,
    table_name: &str,
) -> Result<bool, String> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? AND NON_UNIQUE = 0 AND INDEX_NAME <> 'PRIMARY'",
    )
    .bind(database)
    .bind(table_name)
    .fetch_one(pool)
    .await
    .map_err(|e| format!("检查唯一索引失败: {e}"))?;
    Ok(count > 0)
}

async fn probe_table_within_snapshot_limit(
    pool: &MySqlPool,
    spec: &TableAuditSpec,
) -> Result<bool, String> {
    let sql = format!(
        "SELECT COUNT(*) FROM (SELECT 1 FROM {} LIMIT {}) AS _bc_cnt",
        db::qualified_table(&spec.database, &spec.table_name),
        MAX_SNAPSHOT_AUDIT_ROWS + 1
    );
    let count: i64 = sqlx::query_scalar(&sql)
        .fetch_one(pool)
        .await
        .map_err(|e| format!("检查表行数上限失败: {e}"))?;
    Ok((count as usize) <= MAX_SNAPSHOT_AUDIT_ROWS)
}

async fn fetch_table_snapshot(
    tx: &mut Transaction<'_, MySql>,
    spec: &TableAuditSpec,
    for_update: bool,
) -> Result<Option<Vec<CapturedRow>>, String> {
    let projection = cast_projection(&spec.insertable_cols, None);
    let lock_clause = if for_update { " FOR UPDATE" } else { "" };
    let sql = format!(
        "SELECT {projection} FROM {} LIMIT {}{lock_clause}",
        db::qualified_table(&spec.database, &spec.table_name),
        MAX_SNAPSHOT_AUDIT_ROWS + 1
    );
    let rows = sqlx::query(&sql)
        .fetch_all(&mut **tx)
        .await
        .map_err(|e| format!("读取表快照失败: {e}"))?;
    if rows.len() > MAX_SNAPSHOT_AUDIT_ROWS {
        return Ok(None);
    }
    Ok(Some(decode_captured_rows(&rows, &spec.insertable_cols)?))
}

#[derive(Debug, Clone)]
pub struct TableAuditBatch {
    pub database: String,
    pub table_name: String,
    pub pendings: Vec<audit::PendingAudit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteAuditMode {
    Row,
    Manual,
    None,
}

impl WriteAuditMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Row => "row",
            Self::Manual => "manual",
            Self::None => "none",
        }
    }
}

#[derive(Debug)]
pub struct WriteExecutionOutcome {
    pub affected_rows: u64,
    pub last_insert_id: u64,
    pub mode: WriteAuditMode,
    pub note: Option<String>,
    pub table_batches: Vec<TableAuditBatch>,
    pub touched_targets: Vec<(String, String)>,
}

fn manual_fallback_outcome(
    validated: &ValidatedDml,
    trimmed_sql: &str,
    default_database: &str,
    parsed_targets: &[(String, String)],
    affected_rows: u64,
    last_insert_id: u64,
    reason: String,
) -> WriteExecutionOutcome {
    if affected_rows == 0 {
        return WriteExecutionOutcome {
            affected_rows,
            last_insert_id,
            mode: WriteAuditMode::None,
            note: None,
            table_batches: Vec::new(),
            touched_targets: Vec::new(),
        };
    }
    let targets: Vec<(String, String)> = if parsed_targets.is_empty() {
        vec![(default_database.to_string(), "(agent)".to_string())]
    } else {
        parsed_targets.to_vec()
    };
    let table_batches = targets
        .iter()
        .map(|(db_name, tbl_name)| TableAuditBatch {
            database: db_name.clone(),
            table_name: tbl_name.clone(),
            pendings: vec![audit::PendingAudit {
                operation: validated.kind.as_str(),
                column_name: None,
                old_value: None,
                new_value: None,
                row_identity: None,
                forward_sql: trimmed_sql.to_string(),
                forward_binds: Vec::new(),
                inverse_sql: None,
                inverse_binds: Vec::new(),
                rollback_strategy: audit::STRATEGY_MANUAL,
                notes: Some(reason.clone()),
            }],
        })
        .collect();
    let touched_targets = parsed_targets.to_vec();
    WriteExecutionOutcome {
        affected_rows,
        last_insert_id,
        mode: WriteAuditMode::Manual,
        note: Some(reason),
        table_batches,
        touched_targets,
    }
}

async fn try_mode_4_snapshot_and_exec(
    pool: &MySqlPool,
    tx: &mut Transaction<'_, MySql>,
    specs: &[TableAuditSpec],
    validated: &ValidatedDml,
    trimmed_sql: &str,
) -> Result<(u64, u64, Result<Vec<TableAuditBatch>, String>), String> {
    let mut sorted_specs = specs.to_vec();
    sorted_specs.sort_by(|a, b| {
        a.database
            .to_ascii_lowercase()
            .cmp(&b.database.to_ascii_lowercase())
            .then_with(|| a.table_name.to_ascii_lowercase().cmp(&b.table_name.to_ascii_lowercase()))
    });

    for spec in &sorted_specs {
        if !probe_table_within_snapshot_limit(pool, spec).await.unwrap_or(false) {
            let res = sqlx::query(trimmed_sql)
                .execute(&mut **tx)
                .await
                .map_err(|e| format!("write query failed: {e}"))?;
            return Ok((
                res.rows_affected(),
                res.last_insert_id(),
                Err("超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into()),
            ));
        }
    }

    let mut before_snapshots = Vec::with_capacity(sorted_specs.len());
    for spec in &sorted_specs {
        match fetch_table_snapshot(tx, spec, true).await {
            Ok(Some(rows)) => before_snapshots.push(rows),
            Ok(None) => {
                let res = sqlx::query(trimmed_sql)
                    .execute(&mut **tx)
                    .await
                    .map_err(|e| format!("write query failed: {e}"))?;
                return Ok((
                    res.rows_affected(),
                    res.last_insert_id(),
                    Err("超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into()),
                ));
            }
            Err(_) => {
                let res = sqlx::query(trimmed_sql)
                    .execute(&mut **tx)
                    .await
                    .map_err(|e| format!("write query failed: {e}"))?;
                return Ok((
                    res.rows_affected(),
                    res.last_insert_id(),
                    Err("前置快照读取失败，未记录字段级明细，需手动回滚".into()),
                ));
            }
        }
    }

    let exec_res = sqlx::query(trimmed_sql)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("write query failed: {e}"))?;
    let affected = exec_res.rows_affected();
    let last_id = exec_res.last_insert_id();

    let mut batches = Vec::new();
    let mut total_entries = 0usize;
    let is_update = validated.kind == DmlKind::Update;
    for (spec, before_rows) in sorted_specs.iter().zip(before_snapshots.iter()) {
        let after_rows = match fetch_table_snapshot(tx, spec, false).await {
            Ok(Some(rows)) => rows,
            _ => {
                return Ok((
                    affected,
                    last_id,
                    Err("超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into()),
                ));
            }
        };
        let diff = match diff_table_rows(spec, before_rows, &after_rows, is_update) {
            Ok(d) => d,
            Err(_) => {
                return Ok((
                    affected,
                    last_id,
                    Err("无法生成完整的逐行变更记录，需手动回滚".into()),
                ));
            }
        };
        if !diff.pendings.is_empty() {
            total_entries += diff.pendings.len();
            if total_entries > MAX_TARGETED_AUDIT_ROWS {
                return Ok((
                    affected,
                    last_id,
                    Err("超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into()),
                ));
            }
            batches.push(TableAuditBatch {
                database: spec.database.clone(),
                table_name: spec.table_name.clone(),
                pendings: diff.pendings,
            });
        }
    }

    Ok((affected, last_id, Ok(batches)))
}

/// Execute `trimmed_sql` inside `tx` while capturing row-level `PendingAudit`
/// batches whenever possible, falling back to manual audit on ineligible tables
/// or oversized batches. Does NOT commit `tx`.
pub async fn execute_and_capture_write(
    pool: &MySqlPool,
    tx: &mut Transaction<'_, MySql>,
    default_database: &str,
    trimmed_sql: &str,
    validated: &ValidatedDml,
) -> Result<WriteExecutionOutcome, String> {
    let raw_targets = parse_targets_from_validated(default_database, validated);
    if raw_targets.is_empty() {
        let res = sqlx::query(trimmed_sql)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("write query failed: {e}"))?;
        return Ok(manual_fallback_outcome(
            validated,
            trimmed_sql,
            default_database,
            &[],
            res.rows_affected(),
            res.last_insert_id(),
            "无法解析目标表，未记录字段级明细，需手动回滚".into(),
        ));
    }

    // Read schema metadata for each target table.
    let mut specs = Vec::with_capacity(raw_targets.len());
    let mut canonical_targets = Vec::with_capacity(raw_targets.len());
    let mut ineligible_reason: Option<&'static str> = None;

    for (db_name, tbl_name) in &raw_targets {
        let meta = match db::read_schema(pool, db_name, tbl_name).await {
            Ok(meta) => meta,
            Err(_) => {
                // Let MySQL run the actual DML and report the genuine error (or succeed cleanly).
                let res = sqlx::query(trimmed_sql)
                    .execute(&mut **tx)
                    .await
                    .map_err(|e| format!("write query failed: {e}"))?;
                return Ok(manual_fallback_outcome(
                    validated,
                    trimmed_sql,
                    default_database,
                    &raw_targets,
                    res.rows_affected(),
                    res.last_insert_id(),
                    "未能读取表结构，未记录字段级明细，需手动回滚".into(),
                ));
            }
        };
        let eff_db = if db_name.eq_ignore_ascii_case(default_database) {
            default_database.to_string()
        } else {
            db_name.clone()
        };
        canonical_targets.push((eff_db.clone(), meta.table_name.clone()));
        if ineligible_reason.is_none() {
            match build_table_audit_spec(&eff_db, &meta) {
                Ok(spec) => specs.push(spec),
                Err(reason) => ineligible_reason = Some(reason),
            }
        }
    }

    if let Some(reason) = ineligible_reason {
        let res = sqlx::query(trimmed_sql)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("write query failed: {e}"))?;
        return Ok(manual_fallback_outcome(
            validated,
            trimmed_sql,
            default_database,
            &canonical_targets,
            res.rows_affected(),
            res.last_insert_id(),
            reason.into(),
        ));
    }

    // Single-table targeted paths (Modes 1, 2, 3)
    if specs.len() == 1 {
        let spec = &specs[0];
        match validated.kind {
            DmlKind::Delete => {
                if let Some(plan) = analyze_targeted_delete(trimmed_sql, validated, default_database) {
                    if plan.limit_count.is_some_and(|n| n > MAX_TARGETED_AUDIT_ROWS) {
                        let res = sqlx::query(trimmed_sql)
                            .execute(&mut **tx)
                            .await
                            .map_err(|e| format!("write query failed: {e}"))?;
                        return Ok(manual_fallback_outcome(
                            validated,
                            trimmed_sql,
                            default_database,
                            &canonical_targets,
                            res.rows_affected(),
                            res.last_insert_id(),
                            "超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into(),
                        ));
                    }
                    let projection = cast_projection(&spec.insertable_cols, plan.table_alias.as_deref());
                    let limit_suffix = if plan.has_limit {
                        String::new()
                    } else {
                        format!(" LIMIT {}", MAX_TARGETED_AUDIT_ROWS + 1)
                    };
                    let pre_sql = format!(
                        "SELECT {projection} FROM {}{limit_suffix} FOR UPDATE",
                        plan.from_tail_sql
                    );
                    if let Ok(pre_raw) = sqlx::query(&pre_sql).fetch_all(&mut **tx).await {
                        if pre_raw.len() > MAX_TARGETED_AUDIT_ROWS {
                            let res = sqlx::query(trimmed_sql)
                                .execute(&mut **tx)
                                .await
                                .map_err(|e| format!("write query failed: {e}"))?;
                            return Ok(manual_fallback_outcome(
                                validated,
                                trimmed_sql,
                                default_database,
                                &canonical_targets,
                                res.rows_affected(),
                                res.last_insert_id(),
                                "超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into(),
                            ));
                        }
                        if let Ok(pre_rows) = decode_captured_rows(&pre_raw, &spec.insertable_cols) {
                            let exec_res = sqlx::query(trimmed_sql)
                                .execute(&mut **tx)
                                .await
                                .map_err(|e| format!("write query failed: {e}"))?;
                            let affected = exec_res.rows_affected();
                            let last_id = exec_res.last_insert_id();
                            if affected == 0 && pre_rows.is_empty() {
                                return Ok(WriteExecutionOutcome {
                                    affected_rows: 0,
                                    last_insert_id: last_id,
                                    mode: WriteAuditMode::None,
                                    note: None,
                                    table_batches: Vec::new(),
                                    touched_targets: Vec::new(),
                                });
                            }
                            let deleted_rows_opt = if affected == pre_rows.len() as u64 {
                                Some(pre_rows)
                            } else if affected < pre_rows.len() as u64 {
                                let pk_tuples: Vec<Vec<String>> = pre_rows
                                    .iter()
                                    .map(|r| {
                                        spec.pk_cols
                                            .iter()
                                            .map(|pk| r.get(pk).and_then(|v| v.clone()).unwrap_or_default())
                                            .collect()
                                    })
                                    .collect();
                                match fetch_existing_pks_by_tuples(tx, spec, &pk_tuples).await {
                                    Ok(surviving) => {
                                        let removed: Vec<CapturedRow> = pre_rows
                                            .into_iter()
                                            .filter(|r| !surviving.contains(&row_pk_key(spec, r)))
                                            .collect();
                                        if removed.len() as u64 == affected {
                                            Some(removed)
                                        } else {
                                            None
                                        }
                                    }
                                    Err(_) => None,
                                }
                            } else {
                                None
                            };
                            if let Some(deleted_rows) = deleted_rows_opt {
                                if deleted_rows.is_empty() {
                                    return Ok(WriteExecutionOutcome {
                                        affected_rows: affected,
                                        last_insert_id: last_id,
                                        mode: WriteAuditMode::None,
                                        note: None,
                                        table_batches: Vec::new(),
                                        touched_targets: Vec::new(),
                                    });
                                }
                                if let Ok(pendings) = deleted_rows
                                    .iter()
                                    .map(|r| build_delete_pending(spec, r))
                                    .collect::<Result<Vec<_>, _>>()
                                {
                                    return Ok(WriteExecutionOutcome {
                                        affected_rows: affected,
                                        last_insert_id: last_id,
                                        mode: WriteAuditMode::Row,
                                        note: None,
                                        table_batches: vec![TableAuditBatch {
                                            database: spec.database.clone(),
                                            table_name: spec.table_name.clone(),
                                            pendings,
                                        }],
                                        touched_targets: canonical_targets,
                                    });
                                }
                            }
                            return Ok(manual_fallback_outcome(
                                validated,
                                trimmed_sql,
                                default_database,
                                &canonical_targets,
                                affected,
                                last_id,
                                "删除影响行数与预读不一致，未记录字段级明细，需手动回滚".into(),
                            ));
                        }
                    }
                    // Pre-SELECT failed; fall through to Mode 4
                }
            }
            DmlKind::Update => {
                if let Some(plan) = analyze_targeted_update(
                    trimmed_sql,
                    validated,
                    default_database,
                    &spec.pk_cols,
                ) {
                    if plan.limit_count.is_some_and(|n| n > MAX_TARGETED_AUDIT_ROWS) {
                        let res = sqlx::query(trimmed_sql)
                            .execute(&mut **tx)
                            .await
                            .map_err(|e| format!("write query failed: {e}"))?;
                        return Ok(manual_fallback_outcome(
                            validated,
                            trimmed_sql,
                            default_database,
                            &canonical_targets,
                            res.rows_affected(),
                            res.last_insert_id(),
                            "超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into(),
                        ));
                    }
                    let projection = cast_projection(&spec.insertable_cols, plan.table_alias.as_deref());
                    let tail_space = if plan.where_order_limit_sql.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", plan.where_order_limit_sql)
                    };
                    let limit_suffix = if plan.has_limit {
                        String::new()
                    } else {
                        format!(" LIMIT {}", MAX_TARGETED_AUDIT_ROWS + 1)
                    };
                    let pre_sql = format!(
                        "SELECT {projection} FROM {}{tail_space}{limit_suffix} FOR UPDATE",
                        plan.table_ref_sql
                    );
                    if let Ok(pre_raw) = sqlx::query(&pre_sql).fetch_all(&mut **tx).await {
                        if pre_raw.len() > MAX_TARGETED_AUDIT_ROWS {
                            let res = sqlx::query(trimmed_sql)
                                .execute(&mut **tx)
                                .await
                                .map_err(|e| format!("write query failed: {e}"))?;
                            return Ok(manual_fallback_outcome(
                                validated,
                                trimmed_sql,
                                default_database,
                                &canonical_targets,
                                res.rows_affected(),
                                res.last_insert_id(),
                                "超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into(),
                            ));
                        }
                        if let Ok(pre_rows) = decode_captured_rows(&pre_raw, &spec.insertable_cols) {
                            let exec_res = sqlx::query(trimmed_sql)
                                .execute(&mut **tx)
                                .await
                                .map_err(|e| format!("write query failed: {e}"))?;
                            let affected = exec_res.rows_affected();
                            let last_id = exec_res.last_insert_id();
                            if pre_rows.is_empty() {
                                if affected == 0 {
                                    return Ok(WriteExecutionOutcome {
                                        affected_rows: 0,
                                        last_insert_id: last_id,
                                        mode: WriteAuditMode::None,
                                        note: None,
                                        table_batches: Vec::new(),
                                        touched_targets: Vec::new(),
                                    });
                                }
                                return Ok(manual_fallback_outcome(
                                    validated,
                                    trimmed_sql,
                                    default_database,
                                    &canonical_targets,
                                    affected,
                                    last_id,
                                    "更新影响行数与预读不一致，未记录字段级明细，需手动回滚".into(),
                                ));
                            }
                            let pk_tuples: Vec<Vec<String>> = pre_rows
                                .iter()
                                .map(|r| {
                                    spec.pk_cols
                                        .iter()
                                        .map(|pk| r.get(pk).and_then(|v| v.clone()).unwrap_or_default())
                                        .collect()
                                })
                                .collect();
                            if affected <= pre_rows.len() as u64 {
                                if let Ok(after_rows) =
                                    fetch_rows_by_pk_tuples(tx, spec, &pk_tuples, false).await
                                {
                                    if after_rows.len() == pre_rows.len() {
                                        if let Ok(diff) =
                                            diff_table_rows(spec, &pre_rows, &after_rows, true)
                                        {
                                            if diff.pendings.is_empty() {
                                                return Ok(WriteExecutionOutcome {
                                                    affected_rows: affected,
                                                    last_insert_id: last_id,
                                                    mode: WriteAuditMode::None,
                                                    note: None,
                                                    table_batches: Vec::new(),
                                                    touched_targets: Vec::new(),
                                                });
                                            }
                                            return Ok(WriteExecutionOutcome {
                                                affected_rows: affected,
                                                last_insert_id: last_id,
                                                mode: WriteAuditMode::Row,
                                                note: None,
                                                table_batches: vec![TableAuditBatch {
                                                    database: spec.database.clone(),
                                                    table_name: spec.table_name.clone(),
                                                    pendings: diff.pendings,
                                                }],
                                                touched_targets: canonical_targets,
                                            });
                                        }
                                    }
                                }
                            }
                            return Ok(manual_fallback_outcome(
                                validated,
                                trimmed_sql,
                                default_database,
                                &canonical_targets,
                                affected,
                                last_id,
                                "更新后回读不一致，未记录字段级明细，需手动回滚".into(),
                            ));
                        }
                    }
                }
            }
            DmlKind::Insert | DmlKind::Replace => {
                let has_sec_uniq =
                    has_secondary_unique(pool, &spec.database, &spec.table_name)
                        .await
                        .unwrap_or(true);
                if let Some(plan) =
                    analyze_targeted_insert(validated, default_database, spec, has_sec_uniq)
                {
                    match plan {
                        InsertAuditPlan::SingleAutoIncrement => {
                            let exec_res = sqlx::query(trimmed_sql)
                                .execute(&mut **tx)
                                .await
                                .map_err(|e| format!("write query failed: {e}"))?;
                            let affected = exec_res.rows_affected();
                            let last_id = exec_res.last_insert_id();
                            if affected == 0 {
                                return Ok(WriteExecutionOutcome {
                                    affected_rows: 0,
                                    last_insert_id: last_id,
                                    mode: WriteAuditMode::None,
                                    note: None,
                                    table_batches: Vec::new(),
                                    touched_targets: Vec::new(),
                                });
                            }
                            if affected == 1 && last_id > 0 {
                                if let Ok(after_rows) = fetch_rows_by_pk_tuples(
                                    tx,
                                    spec,
                                    &[vec![last_id.to_string()]],
                                    false,
                                )
                                .await
                                {
                                    if after_rows.len() == 1 {
                                        if let Ok(pending) =
                                            build_insert_pending(spec, &after_rows[0])
                                        {
                                            return Ok(WriteExecutionOutcome {
                                                affected_rows: affected,
                                                last_insert_id: last_id,
                                                mode: WriteAuditMode::Row,
                                                note: None,
                                                table_batches: vec![TableAuditBatch {
                                                    database: spec.database.clone(),
                                                    table_name: spec.table_name.clone(),
                                                    pendings: vec![pending],
                                                }],
                                                touched_targets: canonical_targets,
                                            });
                                        }
                                    }
                                }
                            }
                            return Ok(manual_fallback_outcome(
                                validated,
                                trimmed_sql,
                                default_database,
                                &canonical_targets,
                                affected,
                                last_id,
                                "新增行主键定位失败，未记录字段级明细，需手动回滚".into(),
                            ));
                        }
                        InsertAuditPlan::ExplicitLiteralPks {
                            pk_tuples,
                            is_plain_insert,
                            may_update_existing,
                        } => {
                            if pk_tuples.len() > MAX_TARGETED_AUDIT_ROWS {
                                let res = sqlx::query(trimmed_sql)
                                    .execute(&mut **tx)
                                    .await
                                    .map_err(|e| format!("write query failed: {e}"))?;
                                return Ok(manual_fallback_outcome(
                                    validated,
                                    trimmed_sql,
                                    default_database,
                                    &canonical_targets,
                                    res.rows_affected(),
                                    res.last_insert_id(),
                                    "超过单次明细记录行数上限，未记录字段级明细，需手动回滚".into(),
                                ));
                            }
                            let pre_rows_res = if may_update_existing {
                                fetch_rows_by_pk_tuples(tx, spec, &pk_tuples, true).await
                            } else {
                                Ok(Vec::new())
                            };
                            if let Ok(pre_rows) = pre_rows_res {
                                let exec_res = sqlx::query(trimmed_sql)
                                    .execute(&mut **tx)
                                    .await
                                    .map_err(|e| format!("write query failed: {e}"))?;
                                let affected = exec_res.rows_affected();
                                let last_id = exec_res.last_insert_id();
                                if affected == 0 && (!may_update_existing || pre_rows.is_empty()) {
                                    return Ok(WriteExecutionOutcome {
                                        affected_rows: 0,
                                        last_insert_id: last_id,
                                        mode: WriteAuditMode::None,
                                        note: None,
                                        table_batches: Vec::new(),
                                        touched_targets: Vec::new(),
                                    });
                                }
                                if let Ok(after_rows) =
                                    fetch_rows_by_pk_tuples(tx, spec, &pk_tuples, false).await
                                {
                                    if let Ok(diff) =
                                        diff_table_rows(spec, &pre_rows, &after_rows, false)
                                    {
                                        let sane = if is_plain_insert {
                                            diff.inserted as u64 == affected
                                                && diff.updated == 0
                                                && diff.deleted == 0
                                        } else {
                                            true
                                        };
                                        if sane {
                                            if diff.pendings.is_empty() {
                                                return Ok(WriteExecutionOutcome {
                                                    affected_rows: affected,
                                                    last_insert_id: last_id,
                                                    mode: WriteAuditMode::None,
                                                    note: None,
                                                    table_batches: Vec::new(),
                                                    touched_targets: Vec::new(),
                                                });
                                            }
                                            return Ok(WriteExecutionOutcome {
                                                affected_rows: affected,
                                                last_insert_id: last_id,
                                                mode: WriteAuditMode::Row,
                                                note: None,
                                                table_batches: vec![TableAuditBatch {
                                                    database: spec.database.clone(),
                                                    table_name: spec.table_name.clone(),
                                                    pendings: diff.pendings,
                                                }],
                                                touched_targets: canonical_targets,
                                            });
                                        }
                                    }
                                }
                                return Ok(manual_fallback_outcome(
                                    validated,
                                    trimmed_sql,
                                    default_database,
                                    &canonical_targets,
                                    affected,
                                    last_id,
                                    "新增后回读不一致，未记录字段级明细，需手动回滚".into(),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    // Mode 4: Bounded full-table snapshot diff
    let (affected, last_id, batches_res) =
        try_mode_4_snapshot_and_exec(pool, tx, &specs, validated, trimmed_sql).await?;
    match batches_res {
        Ok(batches) => {
            if batches.is_empty() {
                Ok(WriteExecutionOutcome {
                    affected_rows: affected,
                    last_insert_id: last_id,
                    mode: WriteAuditMode::None,
                    note: None,
                    table_batches: Vec::new(),
                    touched_targets: Vec::new(),
                })
            } else {
                let touched = batches
                    .iter()
                    .map(|b| (b.database.clone(), b.table_name.clone()))
                    .collect();
                Ok(WriteExecutionOutcome {
                    affected_rows: affected,
                    last_insert_id: last_id,
                    mode: WriteAuditMode::Row,
                    note: None,
                    table_batches: batches,
                    touched_targets: touched,
                })
            }
        }
        Err(reason) => Ok(manual_fallback_outcome(
            validated,
            trimmed_sql,
            default_database,
            &canonical_targets,
            affected,
            last_id,
            reason,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ColumnMeta;

    fn col(name: &str, data_type: &str, pk: bool, auto_inc: bool) -> ColumnMeta {
        let mut c = ColumnMeta::with_basic(name, data_type, "", pk, !pk);
        c.data_type = Some(data_type.to_string());
        c.is_auto_increment = auto_inc;
        c
    }

    fn goods_meta() -> TableMeta {
        TableMeta {
            table_name: "goodsprop".into(),
            table_comment: String::new(),
            columns: vec![
                col("id", "int", true, true),
                col("name", "varchar(64)", false, false),
                col("price", "int", false, false),
            ],
            primary_key_order: vec!["id".into()],
        }
    }

    fn composite_meta() -> TableMeta {
        TableMeta {
            table_name: "pairprop".into(),
            table_comment: String::new(),
            columns: vec![
                col("k1", "int", true, false),
                col("k2", "varchar(32)", true, false),
                col("val", "text", false, false),
            ],
            primary_key_order: vec!["k1".into(), "k2".into()],
        }
    }

    #[test]
    fn parses_backticked_and_qualified_dml_targets() {
        assert_eq!(
            parse_dml_target_tables("newsg_4cfg", "UPDATE `goodsprop` SET `name`='x' WHERE `id`=1"),
            vec![("newsg_4cfg".into(), "goodsprop".into())]
        );
        assert_eq!(
            parse_dml_target_tables("newsg_4cfg", "UPDATE `other_db` . `heroprop` SET `hp` = 10"),
            vec![("other_db".into(), "heroprop".into())]
        );
        assert_eq!(
            parse_dml_target_tables("newsg_4cfg", "UPDATE `my``tbl` SET `a`=1"),
            vec![("newsg_4cfg".into(), "my`tbl".into())]
        );
        assert_eq!(
            parse_dml_target_tables("newsg_4cfg", "INSERT INTO `goodsprop`(`id`,`name`) VALUES (1,'a')"),
            vec![("newsg_4cfg".into(), "goodsprop".into())]
        );
        assert_eq!(
            parse_dml_target_tables("newsg_4cfg", "INSERT goodsprop VALUES (1,'a',10)"),
            vec![("newsg_4cfg".into(), "goodsprop".into())]
        );
        assert_eq!(
            parse_dml_target_tables("newsg_4cfg", "INSERT IGNORE INTO `goodsprop` (`id`) VALUES (1)"),
            vec![("newsg_4cfg".into(), "goodsprop".into())]
        );
        assert_eq!(
            parse_dml_target_tables("newsg_4cfg", "REPLACE INTO `other_db`.`goodsprop` (`id`,`name`) VALUES (1,'a')"),
            vec![("other_db".into(), "goodsprop".into())]
        );
        assert_eq!(
            parse_dml_target_tables("newsg_4cfg", "UPDATE LOW_PRIORITY IGNORE `goodsprop` SET `name`='x'"),
            vec![("newsg_4cfg".into(), "goodsprop".into())]
        );
    }

    #[test]
    fn parses_multitable_update_and_delete_targets() {
        assert_eq!(
            parse_dml_target_tables(
                "newsg_4cfg",
                "UPDATE `t1` a JOIN `other_db`.`t2` b ON a.id = b.id SET a.val = b.val WHERE a.id = 1"
            ),
            vec![("newsg_4cfg".into(), "t1".into())]
        );
        assert_eq!(
            parse_dml_target_tables(
                "newsg_4cfg",
                "UPDATE `t1` a JOIN `t2` b ON a.id = b.id SET a.val = 1, b.val = 2"
            ),
            vec![
                ("newsg_4cfg".into(), "t1".into()),
                ("newsg_4cfg".into(), "t2".into())
            ]
        );
        assert_eq!(
            parse_dml_target_tables(
                "newsg_4cfg",
                "DELETE a FROM `t1` AS a JOIN `t2` b ON a.id = b.id WHERE b.flag = 1"
            ),
            vec![("newsg_4cfg".into(), "t1".into())]
        );
        assert_eq!(
            parse_dml_target_tables(
                "newsg_4cfg",
                "DELETE t1, t2 FROM `t1` JOIN `other_db`.`t2` ON t1.id = t2.id"
            ),
            vec![
                ("newsg_4cfg".into(), "t1".into()),
                ("other_db".into(), "t2".into())
            ]
        );
        assert_eq!(
            parse_dml_target_tables(
                "newsg_4cfg",
                "DELETE FROM a USING `t1` a JOIN `t2` b ON a.id = b.id"
            ),
            vec![("newsg_4cfg".into(), "t1".into())]
        );
    }

    #[test]
    fn validates_single_dml_and_allows_semicolons_in_strings_and_comments() {
        assert!(validate_single_dml("UPDATE t SET x = 'a;b' WHERE id = 1; -- comment; here").is_ok());
        assert!(validate_single_dml("UPDATE t SET x = 1; DROP TABLE t").is_err());
        assert!(validate_single_dml("SELECT * FROM t").is_err());
        assert!(validate_single_dml("  ;  ").is_err());
    }

    #[test]
    fn targeted_update_checks_subquery_depth_and_pk_assignment_and_nondeterminism() {
        let sql = "UPDATE `goodsprop` AS g SET g.name = (SELECT `n` FROM `other` WHERE `id`=1 LIMIT 1) WHERE g.id = 5;";
        let v = validate_single_dml(sql).unwrap();
        let plan = analyze_targeted_update(sql, &v, "newsg_4cfg", &["id".into()]).unwrap();
        assert_eq!(plan.table_alias.as_deref(), Some("g"));
        assert_eq!(plan.where_order_limit_sql, "WHERE g.id = 5");
        assert!(!plan.has_limit);

        let pk_sql = "UPDATE `goodsprop` SET `id` = 9 WHERE `id` = 5";
        let v_pk = validate_single_dml(pk_sql).unwrap();
        assert!(analyze_targeted_update(pk_sql, &v_pk, "newsg_4cfg", &["id".into()]).is_none());

        let rand_sql = "UPDATE `goodsprop` SET `price` = 1 ORDER BY RAND() LIMIT 5";
        let v_rand = validate_single_dml(rand_sql).unwrap();
        assert!(analyze_targeted_update(rand_sql, &v_rand, "newsg_4cfg", &["id".into()]).is_none());

        let limit_no_order = "DELETE FROM `goodsprop` WHERE `price` > 0 LIMIT 3";
        let v_limit = validate_single_dml(limit_no_order).unwrap();
        assert!(analyze_targeted_delete(limit_no_order, &v_limit, "newsg_4cfg").is_none());
    }

    #[test]
    fn targeted_insert_handles_auto_inc_and_literal_and_complex_pks() {
        let spec = build_table_audit_spec("newsg_4cfg", &goods_meta()).unwrap();

        let auto_sql = "INSERT INTO `goodsprop` (`name`, `price`) VALUES ('剑', 100)";
        assert_eq!(
            analyze_targeted_insert(&validate_single_dml(auto_sql).unwrap(), "newsg_4cfg", &spec, false),
            Some(InsertAuditPlan::SingleAutoIncrement)
        );

        let auto_zero_sql = "INSERT INTO `goodsprop` SET `id` = 0, `name` = '剑'";
        assert_eq!(
            analyze_targeted_insert(&validate_single_dml(auto_zero_sql).unwrap(), "newsg_4cfg", &spec, false),
            Some(InsertAuditPlan::SingleAutoIncrement)
        );

        let lit_sql = "INSERT INTO `goodsprop` (`id`, `name`, `price`) VALUE (-1, '盾', 50), (2, '甲', 80), (-1, '盾', 50)";
        assert_eq!(
            analyze_targeted_insert(&validate_single_dml(lit_sql).unwrap(), "newsg_4cfg", &spec, false),
            Some(InsertAuditPlan::ExplicitLiteralPks {
                pk_tuples: vec![vec!["-1".into()], vec!["2".into()]],
                is_plain_insert: true,
                may_update_existing: false,
            })
        );

        let upsert_sql = "INSERT INTO `goodsprop` (`id`, `name`) VALUES (10, '弓') AS new_row ON DUPLICATE KEY UPDATE `name` = new_row.`name`";
        assert_eq!(
            analyze_targeted_insert(&validate_single_dml(upsert_sql).unwrap(), "newsg_4cfg", &spec, false),
            Some(InsertAuditPlan::ExplicitLiteralPks {
                pk_tuples: vec![vec!["10".into()]],
                is_plain_insert: false,
                may_update_existing: true,
            })
        );
        // With secondary unique index, upsert must fall back to Mode 4 (None)
        assert_eq!(
            analyze_targeted_insert(&validate_single_dml(upsert_sql).unwrap(), "newsg_4cfg", &spec, true),
            None
        );

        // Backslash in PK string literal or expression falls back to Mode 4
        let slash_sql = "INSERT INTO `goodsprop` (`id`, `name`) VALUES ('1\\0', 'x')";
        assert_eq!(
            analyze_targeted_insert(&validate_single_dml(slash_sql).unwrap(), "newsg_4cfg", &spec, false),
            None
        );

        let comp_spec = build_table_audit_spec("newsg_4cfg", &composite_meta()).unwrap();
        let comp_sql = "REPLACE INTO `pairprop` VALUES (1, 'alpha', 'hi')";
        assert_eq!(
            analyze_targeted_insert(&validate_single_dml(comp_sql).unwrap(), "newsg_4cfg", &comp_spec, false),
            Some(InsertAuditPlan::ExplicitLiteralPks {
                pk_tuples: vec![vec!["1".into(), "alpha".into()]],
                is_plain_insert: false,
                may_update_existing: true,
            })
        );
    }

    #[test]
    fn diff_table_rows_produces_manual_equivalent_pending_audits() {
        let spec = build_table_audit_spec("newsg_4cfg", &goods_meta()).unwrap();
        let row = |id: &str, name: &str, price: &str| -> CapturedRow {
            BTreeMap::from([
                ("id".into(), Some(id.into())),
                ("name".into(), Some(name.into())),
                ("price".into(), Some(price.into())),
            ])
        };

        // 1) Single-column UPDATE -> column_name = Some, scalar old/new
        let d1 = diff_table_rows(&spec, &[row("1", "剑", "100")], &[row("1", "剑", "200")], true).unwrap();
        assert_eq!(d1.updated, 1);
        assert_eq!(d1.pendings[0].column_name.as_deref(), Some("price"));
        assert_eq!(d1.pendings[0].old_value.as_deref(), Some("100"));
        assert_eq!(d1.pendings[0].new_value.as_deref(), Some("200"));
        assert_eq!(d1.pendings[0].rollback_strategy, audit::STRATEGY_AUTO);

        // 2) Multi-column UPDATE -> column_name = None, JSON maps with identical key sets
        let d2 = diff_table_rows(&spec, &[row("1", "剑", "100")], &[row("1", "神剑", "200")], true).unwrap();
        assert_eq!(d2.pendings[0].column_name, None);
        assert_eq!(
            d2.pendings[0].old_value.as_deref(),
            Some("{\"name\":\"剑\",\"price\":\"100\"}")
        );
        assert_eq!(
            d2.pendings[0].new_value.as_deref(),
            Some("{\"name\":\"神剑\",\"price\":\"200\"}")
        );

        // 3) Unchanged row skipped
        let d3 = diff_table_rows(&spec, &[row("1", "剑", "100")], &[row("1", "剑", "100")], true).unwrap();
        assert!(d3.pendings.is_empty());

        // 4) Single-row PK update stores OLD PK in row_identity
        let d4 = diff_table_rows(&spec, &[row("1", "剑", "100")], &[row("9", "剑", "100")], true).unwrap();
        assert_eq!(d4.updated, 1);
        assert_eq!(d4.pendings[0].row_identity, Some(serde_json::json!({"id": "1"})));
        assert_eq!(d4.pendings[0].column_name.as_deref(), Some("id"));

        // 5) INSERT and DELETE carry full row JSON and STRATEGY_AUTO
        let d5 = diff_table_rows(&spec, &[row("1", "剑", "100")], &[row("2", "盾", "50")], false).unwrap();
        assert_eq!(d5.deleted, 1);
        assert_eq!(d5.inserted, 1);
        assert_eq!(d5.pendings[0].operation, "DELETE");
        assert_eq!(d5.pendings[0].rollback_strategy, audit::STRATEGY_AUTO);
        assert!(d5.pendings[0].inverse_sql.as_ref().unwrap().starts_with("INSERT INTO"));
        assert_eq!(d5.pendings[1].operation, "INSERT");
        assert_eq!(d5.pendings[1].rollback_strategy, audit::STRATEGY_AUTO);
        assert!(d5.pendings[1].inverse_sql.as_ref().unwrap().starts_with("DELETE FROM"));
    }

    #[test]
    fn build_table_audit_spec_rejects_keyless_and_binary_tables() {
        let mut no_pk = goods_meta();
        no_pk.primary_key_order.clear();
        no_pk.columns[0].is_primary_key = false;
        assert!(build_table_audit_spec("newsg_4cfg", &no_pk).is_err());

        let mut with_blob = goods_meta();
        with_blob.columns.push(col("icon", "blob", false, false));
        assert!(build_table_audit_spec("newsg_4cfg", &with_blob).is_err());

        let mut with_json = goods_meta();
        with_json.columns.push(col("extra", "json", false, false));
        let spec = build_table_audit_spec("newsg_4cfg", &with_json).unwrap();
        assert!(spec.json_cols.contains("extra"));
    }

    #[test]
    fn affected_object_sql_handles_ddl_and_dml_with_backticks() {
        assert_eq!(affected_object_sql("DROP TABLE IF EXISTS `goodsprop`"), "goodsprop");
        assert_eq!(affected_object_sql("ALTER TABLE `newsg_4cfg`.`heroprop` ADD COLUMN `x` INT"), "newsg_4cfg.heroprop");
        assert_eq!(affected_object_sql("UPDATE `goodsprop` SET `a`=1"), "goodsprop");
        assert_eq!(affected_object_sql("INSERT INTO `db`.`tbl`(`id`) VALUES (1)"), "db.tbl");
    }

    #[test]
    fn per_table_audit_batches_keep_operation_size_valid_for_history_and_restore() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let pool = sqlx::sqlite::SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect("sqlite::memory:")
                    .await
                    .unwrap();
                audit::ensure_schema(&pool).await.unwrap();

                let spec_a = build_table_audit_spec("newsg_4cfg", &goods_meta()).unwrap();
                let spec_b = build_table_audit_spec("newsg_4cfg", &composite_meta()).unwrap();
                let diff_a = diff_table_rows(
                    &spec_a,
                    &[BTreeMap::from([("id".into(), Some("1".into())), ("name".into(), Some("a".into())), ("price".into(), Some("1".into()))])],
                    &[BTreeMap::from([("id".into(), Some("1".into())), ("name".into(), Some("b".into())), ("price".into(), Some("1".into()))])],
                    true,
                ).unwrap();
                let diff_b = diff_table_rows(
                    &spec_b,
                    &[],
                    &[BTreeMap::from([("k1".into(), Some("1".into())), ("k2".into(), Some("x".into())), ("val".into(), Some("v".into()))])],
                    false,
                ).unwrap();

                for (tbl, pendings) in [("goodsprop", diff_a.pendings), ("pairprop", diff_b.pendings)] {
                    let (ts, op_id) = audit::new_operation_meta();
                    let ctx = audit::AuditContext {
                        connection_id: "conn-1".into(),
                        database: "newsg_4cfg".into(),
                        table_name: tbl.into(),
                        session_id: None,
                        source: audit::SOURCE_AGENT,
                        actor: Some("策划".into()),
                        client_id: uuid::Uuid::new_v4().to_string(),
                    };
                    let ids = audit::record_pending_batch_in_operation(
                        &pool,
                        &ctx,
                        &pendings,
                        &ts,
                        &op_id,
                        pendings.len() as i64,
                    ).await.unwrap();
                    audit::mark_committed_required_batch(&pool, &ids).await.unwrap();
                }

                for tbl in ["goodsprop", "pairprop"] {
                    let page = crate::audit_history::operations(
                        &pool,
                        &crate::audit_history::HistoryRequest {
                            connection_id: Some("conn-1".into()),
                            database: Some("newsg_4cfg".into()),
                            table_name: Some(tbl.into()),
                            search: None,
                            offset: None,
                            audit_id: None,
                            token: None,
                        },
                    ).await.unwrap();
                    assert_eq!(page.items.len(), 1);
                    assert!(!page.items[0].blocked, "{tbl} operation must not be blocked");
                    assert_eq!(page.items[0].source, audit::SOURCE_AGENT);
                }
            });
    }
}
