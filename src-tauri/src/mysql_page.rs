//! Foreground MySQL table pages only. Retry acquisition before sending SQL.
use std::time::Duration;

use sqlx::MySqlPool;
use tokio::time::{timeout, timeout_at, Instant};

use crate::commands::FOREGROUND_DB_TIMEOUT;
use crate::db::{read_db_page_inner, PageAnchor};
use crate::perf::PerfContext;
use crate::runtime_resources::{PoolKey, DISCONNECTED};
use crate::types::{AppState, TableMeta, TablePageRequest, TableSessionPage};
use crate::work_scheduler::{WorkCancellation, WorkClass, WorkScheduleError};

const RECONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const BUSY: &str = "暂时没有空闲连接，请稍后重试。若持续出现，请检查网络或正在运行的任务";
const RECONNECT_TIMED_OUT: &str = "自动重连超时（5 秒），请检查网络、VPN 或数据库服务";

// A snapshot of available capacity cannot establish server reachability.
fn pool_is_saturated(size: u32, idle: usize, max: u32) -> bool {
    (size as usize).saturating_sub(idle) >= max as usize
}

fn busy(pool: &MySqlPool) -> bool {
    pool_is_saturated(
        pool.size(),
        pool.num_idle(),
        pool.options().get_max_connections(),
    )
}

fn failure(stage: &str, error: sqlx::Error) -> String {
    match error {
        sqlx::Error::PoolClosed => DISCONNECTED.into(),
        sqlx::Error::Io(_) => format!("{stage}时网络连接异常，请检查网络或数据库服务（{error}）"),
        _ => format!("{stage}失败：{error}"),
    }
}

async fn reconnect(pool: MySqlPool) -> Result<MySqlPool, String> {
    if busy(&pool) {
        return Err(BUSY.into());
    }
    // Preserve the original database, TLS settings and normal acquisition timeout.
    let connect = pool
        .options()
        .clone()
        .connect_with((*pool.connect_options()).clone());
    let result = tokio::select! {
        biased;
        _ = pool.close_event() => return Err(DISCONNECTED.into()),
        result = timeout(RECONNECT_TIMEOUT, connect) => result,
    };
    match result {
        Err(_) | Ok(Err(sqlx::Error::PoolTimedOut)) => Err(RECONNECT_TIMED_OUT.into()),
        Ok(result) => result.map_err(|error| failure("自动重连", error)),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn read_mysql_page(
    pool: &MySqlPool,
    key: &PoolKey,
    table: &TableMeta,
    session_id: &str,
    request: &TablePageRequest,
    anchor: Option<&PageAnchor>,
    context: &PerfContext,
    state: &AppState,
) -> Result<TableSessionPage, String> {
    // Queue, acquisition, reconnect and the second attempt share one deadline.
    let started = Instant::now();
    let deadline = started + FOREGROUND_DB_TIMEOUT;
    let mut pool = pool.clone();
    let mut retry = false;
    loop {
        let stage = if retry { "重新读表" } else { "读表" };
        let permit = state
            .work_scheduler
            .acquire(
                key,
                WorkClass::Foreground,
                &WorkCancellation::new(),
                deadline.saturating_duration_since(Instant::now()),
            )
            .await
            .map_err(|error| match error {
                WorkScheduleError::Cancelled => "读表已取消".to_string(),
                WorkScheduleError::TimedOut => format!("{stage}排队超时，请稍后重试"),
            })?;
        // A detached connection ID can be reused while an old page is queued.
        // Its session cannot be reused, even if an earlier reconnect replaced
        // the original pool and that retired pool is still held by readers.
        if retry {
            let mut runtime = timeout_at(deadline, state.runtime.lock())
                .await
                .map_err(|_| "重新读表排队超时，请稍后重试")?;
            if runtime.sessions.acquire(session_id).is_none() {
                return Err(DISCONNECTED.into());
            }
        }
        let connection = match timeout_at(deadline, pool.acquire()).await {
            Err(_) => {
                return Err(format!(
                    "{stage}等待连接超时（读表总等待已达 30 秒），请稍后重试"
                ))
            }
            Ok(Ok(connection)) => connection,
            Ok(Err(sqlx::Error::PoolTimedOut)) if !retry => {
                drop(permit);
                pool = timeout_at(
                    deadline,
                    state.resources.reconnect_database(
                        key,
                        &pool,
                        started,
                        reconnect(pool.clone()),
                    ),
                )
                .await
                .map_err(|_| "自动重连时已达到读表的 30 秒上限，请稍后重试")??;
                retry = true;
                continue;
            }
            Ok(Err(sqlx::Error::PoolTimedOut)) if busy(&pool) => return Err(BUSY.into()),
            Ok(Err(sqlx::Error::PoolTimedOut)) => {
                return Err("已重连，但再次等待连接超时，请检查网络或数据库服务".into())
            }
            Ok(Err(error)) => return Err(failure(&format!("{stage}获取连接"), error)),
        };
        return timeout_at(
            deadline,
            read_db_page_inner(
                connection,
                table,
                session_id,
                request,
                Some(key.database()),
                anchor,
                Some((&state.perf, context)),
            ),
        )
        .await
        .map_err(|_| format!("{stage}查询超时（含排队共 30 秒），请缩小读取范围或稍后重试"))?
        .map_err(|error| failure(stage, error));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_resources::is_same_pool;
    use crate::types::{ColumnMeta, DatabaseKind, RuntimeOptions, TableSession};
    use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
    use tokio::net::TcpListener;

    fn state() -> AppState {
        AppState::with_runtime_options(None, RuntimeOptions::for_environment(false, None))
    }

    fn table(name: &str, column: &str) -> TableMeta {
        TableMeta {
            table_name: name.into(),
            table_comment: String::new(),
            primary_key_order: Vec::new(),
            columns: vec![ColumnMeta::with_basic(
                column,
                "varchar(64)",
                "",
                false,
                false,
            )],
        }
    }

    async fn read(
        state: &AppState,
        key: &PoolKey,
        pool: &MySqlPool,
        table: &TableMeta,
    ) -> Result<TableSessionPage, String> {
        let session = state
            .runtime
            .lock()
            .await
            .sessions
            .open(TableSession {
                connection_id: key.connection_id().into(),
                database: key.database().into(),
                table_name: table.table_name.clone(),
                kind: DatabaseKind::MySql,
                clickhouse_url: None,
                mongodb_url: None,
                pool_key: Some(key.clone()),
            })
            .unwrap();
        read_mysql_page(
            pool,
            key,
            table,
            &session,
            &TablePageRequest::default(),
            None,
            &PerfContext::default(),
            state,
        )
        .await
    }

    // A private listener accepts TCP but never sends a MySQL greeting.
    async fn silent_server(state: &AppState, key: &PoolKey) -> (TcpListener, MySqlPool) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let options = MySqlConnectOptions::new()
            .host("127.0.0.1")
            .port(listener.local_addr().unwrap().port());
        let pool = MySqlPoolOptions::new()
            .acquire_timeout(Duration::from_secs(10))
            .connect_lazy_with(options);
        let pool = state
            .resources
            .get_or_connect_database(key.clone(), || async { Ok(pool) })
            .await
            .unwrap();
        (listener, pool)
    }

    #[test]
    fn only_a_pool_timeout_with_free_places_leads_to_a_reconnect() {
        assert!(pool_is_saturated(5, 0, 5));
        assert!(!pool_is_saturated(5, 1, 5));
        assert!(!pool_is_saturated(0, 0, 5));
        assert!(!pool_is_saturated(1, 2, 5));
        assert_eq!(failure("读表", sqlx::Error::PoolClosed), DISCONNECTED);
        assert!(failure(
            "读表",
            sqlx::Error::Io(std::io::ErrorKind::ConnectionReset.into())
        )
        .contains("网络"));
    }

    #[tokio::test(start_paused = true)]
    async fn acquisition_then_shared_reconnect_take_ten_plus_five_seconds() {
        let state = state();
        let key = PoolKey::new("mysql-1", "fixture");
        let (_listener, pool) = silent_server(&state, &key).await;
        let a = table("a", "id");
        let b = table("b", "id");
        let started = Instant::now();
        let (one, two) = tokio::join!(read(&state, &key, &pool, &a), read(&state, &key, &pool, &b));
        assert_eq!(one.unwrap_err(), RECONNECT_TIMED_OUT);
        assert_eq!(two.unwrap_err(), RECONNECT_TIMED_OUT);
        assert_eq!(started.elapsed(), Duration::from_secs(15));
        assert!(is_same_pool(
            &pool,
            &state.resources.database_pool(&key).await.unwrap()
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn disconnect_during_reconnect_stops_both_pages_immediately() {
        let state = state();
        let key = PoolKey::new("mysql-1", "fixture");
        let (_listener, pool) = silent_server(&state, &key).await;
        let a = table("a", "id");
        let b = table("b", "id");
        let started = Instant::now();
        let (one, two, detached) = tokio::join!(
            read(&state, &key, &pool, &a),
            read(&state, &key, &pool, &b),
            async {
                tokio::time::sleep(Duration::from_secs(11)).await;
                state.resources.detach_connection(key.connection_id()).await
            }
        );
        assert_eq!(one.unwrap_err(), DISCONNECTED);
        assert_eq!(two.unwrap_err(), DISCONNECTED);
        assert_eq!(started.elapsed(), Duration::from_secs(11));
        assert_eq!(detached.len(), 1);
        assert!(detached[0].is_closed());
        assert!(!state.resources.contains_database(&key).await);
    }

    #[tokio::test(start_paused = true)]
    async fn old_session_cannot_retry_against_a_reused_connection_id() {
        let state = state();
        let key = PoolKey::new("mysql-1", "fixture");
        let (_listener, old) = silent_server(&state, &key).await;
        let a = table("a", "id");
        let (result, _new) = tokio::join!(read(&state, &key, &old, &a), async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let next = old
                .options()
                .clone()
                .connect_lazy_with((*old.connect_options()).clone());
            state
                .resources
                .reconnect_database(&key, &old, Instant::now(), async move { Ok(next) })
                .await
                .unwrap();
            state
                .runtime
                .lock()
                .await
                .sessions
                .invalidate_connection(key.connection_id());
            state.resources.close_connection(key.connection_id()).await;
            silent_server(&state, &key).await
        });
        assert_eq!(result.unwrap_err(), DISCONNECTED);
    }

    #[tokio::test(start_paused = true)]
    async fn queue_deadline_and_shortened_reconnect_are_distinct() {
        let state = state();
        let key = PoolKey::new("mysql-1", "fixture");
        let (_listener, pool) = silent_server(&state, &key).await;
        let mut permits = Vec::new();
        for _ in 0..state.work_scheduler.config().pool_capacity() {
            permits.push(
                state
                    .work_scheduler
                    .acquire_default(&key, WorkClass::Foreground, &WorkCancellation::new())
                    .await
                    .unwrap(),
            );
        }
        let a = table("a", "id");
        let started = Instant::now();
        let error = read(&state, &key, &pool, &a).await.unwrap_err();
        assert!(error.contains("排队超时"));
        assert_eq!(started.elapsed(), Duration::from_secs(30));
        let started = Instant::now();
        let (result, ()) = tokio::join!(read(&state, &key, &pool, &a), async {
            tokio::time::sleep(Duration::from_secs(18)).await;
            drop(permits);
        });
        assert!(result.unwrap_err().contains("自动重连时已达到"));
        assert_eq!(started.elapsed(), Duration::from_secs(30));
    }

    #[tokio::test(start_paused = true)]
    async fn retry_gets_only_remaining_time_and_never_reconnects_again() {
        for delay in [0, 15] {
            let state = state();
            let key = PoolKey::new("mysql-1", "fixture");
            let (_listener, stalled) = silent_server(&state, &key).await;
            let fresh = stalled
                .options()
                .clone()
                .connect_lazy_with((*stalled.connect_options()).clone());
            let replacement = fresh.clone();
            let mut permits = Vec::new();
            for _ in 0..state.work_scheduler.config().pool_capacity() {
                permits.push(
                    state
                        .work_scheduler
                        .acquire_default(&key, WorkClass::Foreground, &WorkCancellation::new())
                        .await
                        .unwrap(),
                );
            }
            let a = table("a", "id");
            let started = Instant::now();
            let (result, ()) = tokio::join!(read(&state, &key, &stalled, &a), async {
                tokio::time::sleep(Duration::from_secs(delay)).await;
                drop(permits);
                tokio::time::sleep(Duration::from_secs(1)).await;
                state
                    .resources
                    .reconnect_database(&key, &stalled, started, async move { Ok(replacement) })
                    .await
                    .unwrap();
            });
            let error = result.unwrap_err();
            if delay == 0 {
                assert!(error.contains("再次等待连接超时"), "{error}");
                assert_eq!(started.elapsed(), Duration::from_secs(20));
            } else {
                assert!(error.contains("重新读表等待连接超时"), "{error}");
                assert_eq!(started.elapsed(), Duration::from_secs(30));
            }
            assert!(is_same_pool(
                &fresh,
                &state.resources.database_pool(&key).await.unwrap()
            ));
        }
    }

    #[tokio::test]
    #[ignore = "requires DBSCOUT_TEST_MYSQL_URL pointing at an isolated MySQL fixture"]
    async fn mysql_two_tables_recover_then_a_full_pool_stays_in_place() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let url = std::env::var("DBSCOUT_TEST_MYSQL_URL").unwrap();
        let state = state();
        let key = PoolKey::new("fixture", "information_schema");
        let connected = Arc::new(AtomicUsize::new(0));
        let counter = connected.clone();
        // Stall only the two original SQLx acquisitions after the real handshake.
        let pool = MySqlPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(1))
            .after_connect(move |_, _| {
                let attempt = counter.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    if attempt < 2 {
                        std::future::pending::<()>().await;
                    }
                    Ok(())
                })
            })
            .connect_lazy_with(
                crate::db::mysql_connect_options(&url, Some(key.database())).unwrap(),
            );
        let old = state
            .resources
            .get_or_connect_database(key.clone(), || async { Ok(pool) })
            .await
            .unwrap();
        let a = table("SCHEMATA", "SCHEMA_NAME");
        let b = table("COLLATIONS", "COLLATION_NAME");
        let (one, two) = tokio::join!(read(&state, &key, &old, &a), read(&state, &key, &old, &b));
        assert!(one
            .unwrap()
            .rows
            .iter()
            .any(|row| row["SCHEMA_NAME"] == "information_schema"));
        assert!(!two.unwrap().rows.is_empty());
        let fresh = state.resources.database_pool(&key).await.unwrap();
        assert!(!is_same_pool(&old, &fresh));
        assert!(!old.is_closed());
        let first = fresh.acquire().await.unwrap();
        let second = fresh.acquire().await.unwrap();
        // Two old connections and two in the new pool, no discarded third pool.
        assert_eq!(connected.load(Ordering::SeqCst), 4);
        assert_eq!(read(&state, &key, &fresh, &a).await.unwrap_err(), BUSY);
        assert_eq!(connected.load(Ordering::SeqCst), 4);
        drop((first, second));
        assert!(!read(&state, &key, &fresh, &b)
            .await
            .unwrap()
            .rows
            .is_empty());
        let bad = table("SCHEMATA", "missing_pool timed out");
        assert!(read(&state, &key, &fresh, &bad)
            .await
            .unwrap_err()
            .contains("missing_pool timed out"));
        assert!(is_same_pool(
            &fresh,
            &state.resources.database_pool(&key).await.unwrap()
        ));
        assert_eq!(connected.load(Ordering::SeqCst), 4);
        state.resources.close_connection(key.connection_id()).await;
    }
}
