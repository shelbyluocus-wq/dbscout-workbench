//! One decoder from a MySQL result cell to JSON, shared by the SQL console and
//! the queries AI tools run.
//!
//! SQLx only decodes a cell when its declared type matches the requested Rust
//! type, so asking for one catch-all type loses every other column. This module
//! reads the raw payload by the column's own type instead. A value it cannot
//! interpret is reported as binary; only SQL NULL ever becomes JSON null.

use base64::Engine;
use serde_json::{json, Value};
use sqlx::{mysql::MySqlRow, MySql, Row, Type, TypeInfo, ValueRef};

/// Largest integer JavaScript represents exactly. Larger ones travel as text.
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// How the server encoded the row: `sqlx::raw_sql` answers in text, prepared
/// statements (`sqlx::query`) in the binary protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    Text,
    Binary,
}

pub fn json(row: &MySqlRow, index: usize, wire: Wire) -> Value {
    // SQLx reports zero dates as NULL, so NULL is read off the payload itself.
    let Ok(bytes) = row.try_get_unchecked::<&[u8], _>(index) else {
        return Value::Null;
    };
    let Ok(raw) = row.try_get_raw(index) else {
        return Value::Null;
    };
    let info = raw.type_info();
    let unsigned = <u64 as Type<MySql>>::compatible(&info);
    decode(bytes, info.name(), unsigned, wire)
}

fn decode(bytes: &[u8], type_name: &str, unsigned: bool, wire: Wire) -> Value {
    let kind = type_name.split(' ').next().unwrap_or(type_name);
    let decoded = match kind {
        "BOOLEAN" | "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "BIGINT" | "YEAR" => {
            integer(bytes, unsigned, wire)
        }
        "FLOAT" | "DOUBLE" => float(bytes, wire),
        // A bit field is a big-endian integer in both encodings.
        "BIT" if bytes.len() <= 8 => Some(safe_unsigned(
            bytes
                .iter()
                .fold(0, |total, byte| (total << 8) | u64::from(*byte)),
        )),
        "DATE" | "DATETIME" | "TIMESTAMP" if wire == Wire::Binary => {
            date_time(bytes, kind == "DATE").map(Value::String)
        }
        "TIME" if wire == Wire::Binary => time(bytes).map(Value::String),
        "JSON" => serde_json::from_slice(bytes).ok(),
        "BINARY" | "VARBINARY" | "TINYBLOB" | "BLOB" | "MEDIUMBLOB" | "LONGBLOB" | "GEOMETRY" => {
            Some(binary(bytes))
        }
        _ => None,
    };
    decoded.unwrap_or_else(|| match std::str::from_utf8(bytes) {
        Ok(text) => Value::String(text.to_string()),
        Err(_) => binary(bytes),
    })
}

fn binary(bytes: &[u8]) -> Value {
    json!({
        "kind": "binary",
        "length": bytes.len(),
        "base64": base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

fn safe_unsigned(value: u64) -> Value {
    if value > MAX_SAFE_INTEGER {
        Value::String(value.to_string())
    } else {
        Value::from(value)
    }
}

fn safe_signed(value: i64) -> Value {
    if value.unsigned_abs() > MAX_SAFE_INTEGER {
        Value::String(value.to_string())
    } else {
        Value::from(value)
    }
}

fn integer(bytes: &[u8], unsigned: bool, wire: Wire) -> Option<Value> {
    if wire == Wire::Text {
        let text = std::str::from_utf8(bytes).ok()?;
        // ZEROFILL columns arrive padded ("007"); the number is the value.
        return text
            .parse::<i64>()
            .map(safe_signed)
            .or_else(|_| text.parse::<u64>().map(safe_unsigned))
            .ok();
    }
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let negative = !unsigned && bytes[bytes.len() - 1] & 0x80 != 0;
    let mut wide = [if negative { 0xff } else { 0 }; 8];
    wide[..bytes.len()].copy_from_slice(bytes);
    Some(if unsigned {
        safe_unsigned(u64::from_le_bytes(wide))
    } else {
        safe_signed(i64::from_le_bytes(wide))
    })
}

fn float(bytes: &[u8], wire: Wire) -> Option<Value> {
    let value = match wire {
        Wire::Text => std::str::from_utf8(bytes).ok()?.parse::<f64>().ok()?,
        // Through its shortest text, so 0.1 stays 0.1 rather than its f64 widening.
        Wire::Binary if bytes.len() == 4 => f32::from_le_bytes(bytes.try_into().ok()?)
            .to_string()
            .parse()
            .ok()?,
        Wire::Binary => f64::from_le_bytes(bytes.try_into().ok()?),
    };
    serde_json::Number::from_f64(value).map(Value::Number)
}

fn micros(bytes: &[u8]) -> Option<u32> {
    match bytes {
        [] => Some(0),
        _ => Some(u32::from_le_bytes(bytes.try_into().ok()?)),
    }
}

fn with_micros(text: String, micros: u32) -> String {
    if micros == 0 {
        text
    } else {
        format!("{text}.{micros:06}")
    }
}

/// `[length][year u16][month][day]([hour][minute][second]([micros u32]))`;
/// trailing zero parts are left out, down to a bare zero length.
fn date_time(bytes: &[u8], date_only: bool) -> Option<String> {
    let body = bytes.get(1..)?;
    let (date, clock) = body.split_at_checked(4).unwrap_or((&[0; 4], &[]));
    let year = u16::from_le_bytes([date[0], date[1]]);
    let day = format!("{year:04}-{:02}-{:02}", date[2], date[3]);
    if date_only {
        return Some(day);
    }
    let (clock, fraction) = clock.split_at_checked(3).unwrap_or((&[0; 3], &[]));
    Some(with_micros(
        format!("{day} {:02}:{:02}:{:02}", clock[0], clock[1], clock[2]),
        micros(fraction)?,
    ))
}

/// `[length][negative][days u32][hour][minute][second]([micros u32])`.
fn time(bytes: &[u8]) -> Option<String> {
    let body = bytes.get(1..)?;
    if body.is_empty() {
        return Some("00:00:00".into());
    }
    let (head, fraction) = body.split_at_checked(8)?;
    let days = u32::from_le_bytes(head[1..5].try_into().ok()?);
    let hours = u64::from(days) * 24 + u64::from(head[5]);
    let sign = if head[0] == 0 { "" } else { "-" };
    Some(with_micros(
        format!("{sign}{hours:02}:{:02}:{:02}", head[6], head[7]),
        micros(fraction)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_binary_numbers_by_width_and_sign() {
        let bin = |bytes: &[u8], name, unsigned| decode(bytes, name, unsigned, Wire::Binary);
        assert_eq!(bin(&(-5_i32).to_le_bytes(), "INT", false), json!(-5));
        assert_eq!(bin(&[200], "TINYINT UNSIGNED", true), json!(200));
        assert_eq!(bin(&[1], "BOOLEAN", false), json!(1));
        assert_eq!(bin(&0.1_f32.to_le_bytes(), "FLOAT", false), json!(0.1));
        assert_eq!(bin(&[0b101], "BIT", true), json!(5));
        assert_eq!(bin(b"12.50", "DECIMAL", false), json!("12.50"));
    }

    #[test]
    fn integers_javascript_would_round_travel_as_text() {
        let id = 9_007_199_254_740_993_i64;
        for value in [id, -id] {
            assert_eq!(
                decode(&value.to_le_bytes(), "BIGINT", false, Wire::Binary),
                json!(value.to_string())
            );
        }
        assert_eq!(
            decode(b"18446744073709551615", "BIGINT UNSIGNED", true, Wire::Text),
            json!("18446744073709551615")
        );
    }

    #[test]
    fn decodes_binary_dates_including_zero_and_fractions() {
        let date = |bytes: &[u8], name| decode(bytes, name, false, Wire::Binary);
        assert_eq!(date(&[4, 0xea, 7, 12, 23], "DATE"), json!("2026-12-23"));
        assert_eq!(date(&[0], "DATE"), json!("0000-00-00"));
        assert_eq!(date(&[0], "DATETIME"), json!("0000-00-00 00:00:00"));
        assert_eq!(
            date(&[7, 0xea, 7, 12, 23, 8, 5, 9], "TIMESTAMP"),
            json!("2026-12-23 08:05:09")
        );
        assert_eq!(
            date(&[11, 0xea, 7, 12, 23, 8, 5, 9, 1, 0, 0, 0], "DATETIME"),
            json!("2026-12-23 08:05:09.000001")
        );
        assert_eq!(date(&[8, 1, 1, 0, 0, 0, 2, 3, 4], "TIME"), json!("-26:03:04"));
    }

    #[test]
    fn unreadable_text_is_reported_as_binary_and_never_as_null() {
        assert_eq!(decode(&[0xff], "VARCHAR", false, Wire::Text)["kind"], "binary");
        assert_eq!(decode(b"", "VARCHAR", false, Wire::Binary), json!(""));
        assert_eq!(decode("抽卡".as_bytes(), "TEXT", false, Wire::Binary), json!("抽卡"));
    }

    /// Both encodings of the same table must agree, against a real server.
    #[tokio::test]
    #[ignore = "requires DBSCOUT_TEST_MYSQL_URL pointing at an isolated MySQL fixture"]
    async fn text_and_binary_rows_from_mysql_decode_alike() {
        let url = std::env::var("DBSCOUT_TEST_MYSQL_URL").unwrap();
        let pool = sqlx::MySqlPool::connect(&url).await.unwrap();
        let database = format!("mysql_value_{}", uuid::Uuid::new_v4().simple());
        let mut conn = pool.acquire().await.unwrap();
        for sql in [
            "CREATE DATABASE scratch",
            "SET SESSION sql_mode = ''",
            "CREATE TABLE scratch.cells (id bigint unsigned, flag tinyint(1), small tinyint unsigned, big bigint, \
             price decimal(10,2), rate float, ratio double, name varchar(20), body text, kind enum('a','b'), tags set('x','y'), \
             day date, zero_day datetime, at datetime(3), clock time, yr year, bits bit(9), js json, raw varbinary(8), nothing int)",
            "INSERT INTO scratch.cells VALUES (18446744073709551615, 1, 200, -7, 12.50, 0.1, 2.5, '抽卡', '1001,5|1002,3', 'b', 'x,y', \
             '2026-12-23', 0, '2026-12-23 08:05:09.120', '-26:03:04', 2026, b'100000001', '{\"a\":[1]}', x'ff00', NULL)",
        ] {
            sqlx::query(&sql.replace("scratch", &database))
                .execute(&mut *conn)
                .await
                .unwrap();
        }
        let sql = format!(
            "SELECT *, COUNT(*) OVER () AS n, SUM(small) OVER () AS total, '' AS blank FROM {database}.cells"
        );
        let text = sqlx::Executor::fetch_one(&mut *conn, sqlx::raw_sql(&sql)).await.unwrap();
        let binary = sqlx::query(&sql).fetch_one(&mut *conn).await.unwrap();
        sqlx::query(&format!("DROP DATABASE {database}")).execute(&mut *conn).await.unwrap();
        let values = |row: &MySqlRow, wire| {
            (0..row.len()).map(|index| json(row, index, wire)).collect::<Vec<_>>()
        };
        let expected = json!([
            "18446744073709551615", 1, 200, -7, "12.50", 0.1, 2.5, "抽卡", "1001,5|1002,3", "b", "x,y",
            "2026-12-23", "0000-00-00 00:00:00", "2026-12-23 08:05:09.120", "-26:03:04", 2026, 257,
            {"a": [1]}, {"kind": "binary", "length": 2, "base64": "/wA="}, null, 1, "200", ""
        ]);
        let mut from_binary = values(&binary, Wire::Binary);
        // The binary protocol does not say how many fraction digits to print.
        assert_eq!(from_binary[13], json!("2026-12-23 08:05:09.120000"));
        from_binary[13] = json!("2026-12-23 08:05:09.120");
        assert_eq!(Value::Array(values(&text, Wire::Text)), expected);
        assert_eq!(Value::Array(from_binary), expected);
    }
}
