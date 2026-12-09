//! 使用实例账号的 MySQL 目录和库级授权生成当前调用者可申请的连接。

use std::{collections::HashMap, str::FromStr, time::Duration};

use serde::Deserialize;
use serde_json::json;
use sqlx::{
    mysql::{MySqlConnectOptions, MySqlPoolOptions},
    Row,
};

use super::{access_requests, mcp_mysql::Connection, Client, Config, Request};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Instance {
    pub(super) id: String,
    name: String,
    url: String,
}

impl Instance {
    pub(super) fn accepts_data_url(&self, url: &str) -> bool {
        let Ok(data) = MySqlConnectOptions::from_str(url) else {
            return false;
        };
        !data.get_username().is_empty() && !data.get_username().eq_ignore_ascii_case("root")
    }

    pub(super) fn valid(&self) -> bool {
        if self.id.is_empty() || self.id.len() > 64 || self.name.trim().is_empty() {
            return false;
        }
        if !self
            .id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return false;
        }
        MySqlConnectOptions::from_str(&self.url).is_ok_and(|o| {
            !o.get_username().is_empty() && !o.get_username().eq_ignore_ascii_case("root")
        })
    }
}

pub(super) fn needed(config: &Config, client: &Client, req: &Request) -> bool {
    let Some(instance) = &config.instance else {
        return false;
    };
    if req.method != "tools/call"
        || !(client.self_service_read.contains(&instance.id)
            || client.self_service_write.contains(&instance.id))
    {
        return false;
    }
    let name = req.params["name"].as_str();
    matches!(name, Some("list_connections" | "request_database_access"))
        || req.params["arguments"]["connectionId"]
            .as_str()
            .is_some_and(|id| id.starts_with("instance/"))
}

const MAX_DATABASES: usize = 4096;

pub(super) async fn expand(config: &mut Config, client: &mut Client) -> Result<(), String> {
    let instance = config.instance.as_ref().ok_or("实例未配置")?;
    let databases = match client.instance_data_url.as_deref() {
        Some(data_url) => {
            let ((catalog_id, names), (data_id, grants)) = tokio::try_join!(
                catalog_names(&instance.url),
                database_grants(data_url, true)
            )?;
            verify_instance(&catalog_id, data_id.as_deref())?;
            catalog_grants(names, grants)
        }
        None => database_grants(&instance.url, false).await?.1,
    };
    for (db, read, write, schema) in databases {
        add_database(config, client, db, read, write, schema);
    }
    Ok(())
}

fn catalog_grants(
    names: Vec<String>,
    grants: Vec<(String, bool, bool, bool)>,
) -> Vec<(String, bool, bool, bool)> {
    let by_name: HashMap<_, _> = grants
        .into_iter()
        .map(|(database, read, write, schema)| (database, (read, write, schema)))
        .collect();
    names
        .into_iter()
        .map(|database| {
            let (read, write, schema) = by_name.get(&database).copied().unwrap_or_default();
            (database, read, write, schema)
        })
        .collect()
}

fn verify_instance(catalog_id: &str, data_id: Option<&str>) -> Result<(), String> {
    if uuid::Uuid::parse_str(catalog_id).is_err() || Some(catalog_id) != data_id {
        return Err("业务连接与目录连接的 MySQL server_uuid 不一致".into());
    }
    Ok(())
}

async fn server_uuid(pool: &sqlx::MySqlPool) -> Result<String, sqlx::Error> {
    sqlx::query_scalar("SELECT CAST(@@server_uuid AS CHAR CHARACTER SET utf8mb4)")
        .fetch_one(pool)
        .await
}

async fn catalog_names(url: &str) -> Result<(String, Vec<String>), String> {
    let options = MySqlConnectOptions::from_str(url).map_err(|_| "实例地址无效")?;
    let (id,names) = tokio::time::timeout(Duration::from_secs(6),async {
        let pool = MySqlPoolOptions::new().max_connections(1).connect_with(options).await?;
        let id=server_uuid(&pool).await?;
        let names=sqlx::query_scalar::<_,String>("SELECT CAST(SCHEMA_NAME AS CHAR CHARACTER SET utf8mb4)
            FROM information_schema.SCHEMATA WHERE LOWER(SCHEMA_NAME) NOT IN ('mysql','sys','information_schema','performance_schema','ndbinfo')
            ORDER BY SCHEMA_NAME LIMIT 4097").fetch_all(&pool).await?;
        Ok::<_,sqlx::Error>((id,names))
    }).await.map_err(|_| "读取实例目录超时")?.map_err(|_| "读取实例目录失败")?;
    if names.len() > MAX_DATABASES {
        return Err("数据库目录超过 4096 个业务库".into());
    }
    Ok((id, names))
}

async fn database_grants(
    url: &str,
    check_server: bool,
) -> Result<(Option<String>, Vec<(String, bool, bool, bool)>), String> {
    let options = MySqlConnectOptions::from_str(url).map_err(|_| "业务连接地址无效")?;
    let (id,rows) = tokio::time::timeout(Duration::from_secs(6), async {
        let pool = MySqlPoolOptions::new().max_connections(1).connect_with(options).await?;
        let id=if check_server { Some(server_uuid(&pool).await?) } else { None };
        // GRANTEE 使用 MySQL 实际匹配的 user@host。只投影业务库的明确库级权限。
        let rows=sqlx::query(
            r#"SELECT CAST(s.SCHEMA_NAME AS CHAR CHARACTER SET utf8mb4) AS db_name,
                      CAST(COUNT(CASE WHEN p.PRIVILEGE_TYPE='SELECT' THEN 1 END) AS SIGNED) AS select_count,
                      CAST(COUNT(CASE WHEN p.PRIVILEGE_TYPE='UPDATE' THEN 1 END) AS SIGNED) AS update_count,
                      CAST(COUNT(CASE WHEN p.PRIVILEGE_TYPE='CREATE' THEN 1 END) AS SIGNED) AS create_count,
                      CAST(COUNT(CASE WHEN p.PRIVILEGE_TYPE='ALTER' THEN 1 END) AS SIGNED) AS alter_count
               FROM information_schema.SCHEMATA s
               LEFT JOIN information_schema.SCHEMA_PRIVILEGES p
                 ON (BINARY s.SCHEMA_NAME=BINARY p.TABLE_SCHEMA
                     OR BINARY s.SCHEMA_NAME=BINARY REPLACE(p.TABLE_SCHEMA, CONCAT(CHAR(92),'_'),'_'))
                AND p.GRANTEE=CONCAT(QUOTE(SUBSTRING_INDEX(CURRENT_USER(),'@',1)),'@',QUOTE(SUBSTRING_INDEX(CURRENT_USER(),'@',-1)))
               WHERE LOWER(s.SCHEMA_NAME) NOT IN ('mysql','sys','information_schema','performance_schema','ndbinfo')
               GROUP BY s.SCHEMA_NAME ORDER BY s.SCHEMA_NAME LIMIT 4097"#,
        ).fetch_all(&pool).await?;
        Ok::<_,sqlx::Error>((id,rows))
    }).await.map_err(|_| "读取业务账号的库级权限超时")?.map_err(|_| "读取业务账号的库级权限失败，请核对连接和网络")?;
    if rows.len() > MAX_DATABASES {
        return Err("数据库目录超过 4096 个业务库".into());
    }
    let mut grants = Vec::with_capacity(rows.len());
    for row in rows {
        let database: String = row.try_get("db_name").map_err(|_| "库名无效")?;
        let read = row
            .try_get::<i64, _>("select_count")
            .map_err(|_| "SELECT 权限无效")?
            > 0;
        let write = row
            .try_get::<i64, _>("update_count")
            .map_err(|_| "UPDATE 权限无效")?
            > 0;
        let schema = row
            .try_get::<i64, _>("create_count")
            .map_err(|_| "CREATE 权限无效")?
            > 0
            && row
                .try_get::<i64, _>("alter_count")
                .map_err(|_| "ALTER 权限无效")?
                > 0;
        grants.push((database, read, write, schema));
    }
    Ok((id, grants))
}

fn add_database(
    config: &mut Config,
    client: &mut Client,
    database: String,
    read: bool,
    write: bool,
    schema: bool,
) {
    let instance = config.instance.as_ref().expect("已配置实例");
    // 显式连接继续使用自身表白名单，即使实例账号的 SQL 权限更大。
    let existing: Vec<_> = config
        .connections
        .iter()
        .take_while(|c| !c.discovered)
        .filter(|c| c.database.eq_ignore_ascii_case(&database))
        .collect();
    let dynamic = existing.is_empty();
    let (can_read, can_write, can_schema) = if dynamic {
        let can_write = read && write && client.self_service_write.contains(&instance.id);
        let can_read = read && (client.self_service_read.contains(&instance.id) || can_write);
        let can_schema = can_write && schema && client.svn_user().is_some();
        if can_read {
            let id = format!("instance/{}/{}", instance.id, database);
            client.self_service_read.insert(id.clone());
            if can_write {
                client.self_service_write.insert(id.clone());
            }
            let name = format!("{} / {}", instance.name, database);
            config.connections.push(Connection::discovered(
                id,
                name,
                client
                    .instance_data_url
                    .as_ref()
                    .unwrap_or(&instance.url)
                    .clone(),
                database.clone(),
                can_write,
                can_schema,
            ));
        }
        (can_read, can_write, can_schema)
    } else {
        (
            existing
                .iter()
                .any(|c| access_requests::eligible(client, c, "read")),
            existing
                .iter()
                .any(|c| access_requests::eligible(client, c, "write")),
            existing
                .iter()
                .any(|c| access_requests::eligible(client, c, "schema")),
        )
    };
    let mut entry = json!({
        "database":database,
        "canRequestRead":can_read,
        "canRequestWrite":can_write,
        "canRequestSchema":can_schema
    });
    if dynamic && !can_write {
        entry["writeBlockedBy"] = json!(if !client.self_service_write.contains(&instance.id) {
            "clientPolicy"
        } else if !read {
            "mysqlSelect"
        } else {
            "mysqlUpdate"
        });
    }
    config.catalog.push(entry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_connection_projects_only_matching_database_grants() {
        let names = vec!["catalog_only".into(), "target".into()];
        let grants = vec![("other".into(), true, true, true), ("target".into(), true, true, true)];
        assert_eq!(
            catalog_grants(names, grants),
            vec![
                ("catalog_only".into(), false, false, false),
                ("target".into(), true, true, true)
            ]
        );
    }

    #[test]
    fn delegated_data_url_must_match_instance() {
        let instance = Instance {
            id: "db".into(),
            name: "fixture".into(),
            url: "mysql://catalog@localhost:8306".into(),
        };
        assert!(instance.accepts_data_url("mysql://operator@localhost:8306"));
        assert!(!instance.accepts_data_url("mysql://root@localhost:8306"));
        let id = "d3af9c67-65f9-4dc0-8e90-abc72ae4dd5b";
        assert!(verify_instance(id, Some(id)).is_ok());
        assert!(verify_instance(id, Some("85ae73b7-a9aa-4bc3-b6bb-2063daa57011")).is_err());
        assert!(verify_instance("", None).is_err());
    }

    #[test]
    fn metadata_visibility_and_data_grants_are_independent() {
        let mut config: Config = serde_json::from_value(json!({"clients":[], "connections":[{
            "id":"legacy","database":"existing","name":"existing","tables":["allowed"],"url":"mysql://fixture@localhost"
        }],"instance":{"id":"mysql243","name":"实例","url":"mysql://fixture@localhost"}})).unwrap();
        let mut client: Client = serde_json::from_value(json!({"id":"tester","token":"fixture","svnUsername":"u",
            "username":"u","connections":[],"selfServiceRead":["mysql243"],"selfServiceWrite":["mysql243"]})).unwrap();
        for (name, r, w, s) in [
            ("existing", true, true, true),
            ("catalog_only", false, false, false),
            ("readable", true, false, false),
            ("editable", true, true, true),
        ] {
            add_database(&mut config, &mut client, name.into(), r, w, s);
        }
        assert_eq!(config.connections.len(), 3);
        assert_eq!(config.catalog.len(), 4);
        assert_eq!(config.catalog[0]["canRequestRead"], false);
        assert_eq!(config.catalog[1]["canRequestRead"], false);
        assert_eq!(config.catalog[1]["writeBlockedBy"], "mysqlSelect");
        assert_eq!(config.catalog[2]["canRequestWrite"], false);
        assert_eq!(config.catalog[2]["writeBlockedBy"], "mysqlUpdate");
        assert_eq!(config.catalog[3]["canRequestWrite"], true);
        assert_eq!(config.catalog[3]["canRequestSchema"], true);
        assert!(!config.connections[0].schema_writable);
        assert!(!config.connections[1].schema_writable);
        assert!(config.connections[2].schema_writable);
        assert!(!super::super::can_access_connection(
            &client,
            &config.connections[2]
        ));
    }
}
