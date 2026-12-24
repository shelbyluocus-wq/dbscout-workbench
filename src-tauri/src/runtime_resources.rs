use std::{collections::HashMap, future::Future, hash::Hash, sync::Arc};

use futures_util::{
    future::{BoxFuture, WeakShared},
    FutureExt,
};
use sqlx::MySqlPool;
use tokio::sync::{Mutex, OnceCell};
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PoolKey {
    connection_id: String,
    database: String,
}

impl PoolKey {
    pub fn new(connection_id: impl Into<String>, database: impl AsRef<str>) -> Self {
        Self {
            connection_id: connection_id.into(),
            database: database.as_ref().trim().to_string(),
        }
    }

    pub fn connection_id(&self) -> &str {
        &self.connection_id
    }

    pub fn database(&self) -> &str {
        &self.database
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ServerPoolKey(String);

impl ServerPoolKey {
    pub fn new(connection_id: impl Into<String>) -> Self {
        Self(connection_id.into())
    }

    pub fn connection_id(&self) -> &str {
        &self.0
    }
}

type Reconnect = BoxFuture<'static, Result<MySqlPool, String>>;

#[derive(Default)]
struct PoolEntry {
    pool: Arc<OnceCell<MySqlPool>>,
    // Only active readers keep the attempt alive. Cancelling the last reader
    // drops the connect future, and a later reader can start over.
    reconnect: Option<WeakShared<Reconnect>>,
    // Even a fast refusal must be shared by pages already in flight. A page
    // started after this failure can retry immediately, without a cooldown.
    last_failure: Option<(Instant, String)>,
}

struct SingleFlightPoolRegistry<K> {
    entries: Arc<Mutex<HashMap<K, PoolEntry>>>,
}

impl<K> Default for SingleFlightPoolRegistry<K> {
    fn default() -> Self {
        Self {
            entries: Arc::default(),
        }
    }
}

impl<K> SingleFlightPoolRegistry<K>
where
    K: Clone + Eq + Hash,
{
    async fn get_or_connect<F, Fut>(&self, key: K, connect: F) -> Result<MySqlPool, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<MySqlPool, String>>,
    {
        let lookup_key = key.clone();
        let cell = {
            let mut entries = self.entries.lock().await;
            let entry = entries.entry(key).or_default();
            if let Some(pool) = entry.pool.get() {
                return Ok(pool.clone());
            }
            entry.pool.clone()
        };
        let pool = cell.get_or_try_init(connect).await?.clone();
        let retained = self
            .entries
            .lock()
            .await
            .get(&lookup_key)
            .is_some_and(|registered| Arc::ptr_eq(&registered.pool, &cell));
        if !retained {
            pool.close().await;
            return Err("连接资源已关闭，请重新连接".into());
        }
        Ok(pool)
    }

    async fn contains(&self, key: &K) -> bool {
        self.get(key).await.is_some()
    }

    async fn get(&self, key: &K) -> Option<MySqlPool> {
        self.entries.lock().await.get(key)?.pool.get().cloned()
    }

    async fn remove_matching<F>(&self, mut matches: F) -> Vec<MySqlPool>
    where
        F: FnMut(&K) -> bool,
    {
        let mut entries = self.entries.lock().await;
        let keys = entries
            .keys()
            .filter(|key| matches(key))
            .cloned()
            .collect::<Vec<_>>();
        keys.into_iter()
            .filter_map(|key| entries.remove(&key))
            .filter_map(|entry| entry.pool.get().cloned())
            .collect()
    }
}

pub(crate) const DISCONNECTED: &str = "连接已断开，已停止读表";

/// Pool options live inside the shared pool, even if its connect options change.
pub(crate) fn is_same_pool(left: &MySqlPool, right: &MySqlPool) -> bool {
    std::ptr::eq(left.options(), right.options())
}

#[derive(Default)]
pub struct RuntimeResources {
    server_pools: SingleFlightPoolRegistry<ServerPoolKey>,
    database_pools: SingleFlightPoolRegistry<PoolKey>,
}

impl RuntimeResources {
    pub async fn get_or_connect_server<F, Fut>(
        &self,
        key: ServerPoolKey,
        connect: F,
    ) -> Result<MySqlPool, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<MySqlPool, String>>,
    {
        self.server_pools.get_or_connect(key, connect).await
    }

    pub async fn get_or_connect_database<F, Fut>(
        &self,
        key: PoolKey,
        connect: F,
    ) -> Result<MySqlPool, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<MySqlPool, String>>,
    {
        self.database_pools.get_or_connect(key, connect).await
    }

    pub async fn contains_server(&self, key: &ServerPoolKey) -> bool {
        self.server_pools.contains(key).await
    }

    pub async fn contains_database(&self, key: &PoolKey) -> bool {
        self.database_pools.contains(key).await
    }

    pub async fn server_pool(&self, key: &ServerPoolKey) -> Option<MySqlPool> {
        self.server_pools.get(key).await
    }

    pub async fn database_pool(&self, key: &PoolKey) -> Option<MySqlPool> {
        self.database_pools.get(key).await
    }

    /// Share both the connection attempt and its publication, including errors.
    /// Never hold the registry lock across network I/O or drain the old pool:
    /// other work may still be using it.
    pub(crate) async fn reconnect_database<F>(
        &self,
        key: &PoolKey,
        stalled: &MySqlPool,
        started: Instant,
        connect: F,
    ) -> Result<MySqlPool, String>
    where
        F: Future<Output = Result<MySqlPool, String>> + Send + 'static,
    {
        let registry = &self.database_pools.entries;
        let attempt = {
            let mut entries = registry.lock().await;
            let entry = entries.get_mut(key).ok_or(DISCONNECTED)?;
            let current = entry.pool.get().ok_or(DISCONNECTED)?;
            if stalled.is_closed() || current.is_closed() {
                return Err(DISCONNECTED.into());
            }
            if !is_same_pool(current, stalled) {
                return Ok(current.clone());
            }
            if let Some(pending) = entry.reconnect.as_ref().and_then(WeakShared::upgrade) {
                pending
            } else {
                if let Some((failed_at, error)) = &entry.last_failure {
                    if started < *failed_at {
                        return Err(error.clone());
                    }
                }
                let original = entry.pool.clone();
                let registry = registry.clone();
                let key = key.clone();
                let attempt = async move {
                    let result = connect.await;
                    {
                        let mut entries = registry.lock().await;
                        // A close followed by a reopen may reuse the same key.
                        if let Some(entry) = entries
                            .get_mut(&key)
                            .filter(|entry| Arc::ptr_eq(&entry.pool, &original))
                        {
                            entry.reconnect = None;
                            match &result {
                                Ok(pool) => {
                                    entry.pool = Arc::new(OnceCell::from(pool.clone()));
                                    entry.last_failure = None;
                                }
                                Err(error) => {
                                    entry.last_failure = Some((Instant::now(), error.clone()))
                                }
                            }
                            return result;
                        }
                    }
                    if let Ok(late) = result {
                        late.close().await;
                    }
                    Err(DISCONNECTED.into())
                }
                .boxed()
                .shared();
                entry.reconnect = attempt.downgrade();
                attempt
            }
        };
        attempt.await
    }

    pub async fn has_connection_pool(&self, connection_id: &str) -> bool {
        if self
            .contains_server(&ServerPoolKey::new(connection_id))
            .await
        {
            return true;
        }
        self.database_pools
            .entries
            .lock()
            .await
            .iter()
            .any(|(key, cell)| key.connection_id() == connection_id && cell.pool.get().is_some())
    }

    pub async fn close_database(&self, key: &PoolKey) -> usize {
        let pools = self
            .database_pools
            .remove_matching(|candidate| candidate == key)
            .await;
        let count = pools.len();
        for pool in pools {
            pool.close().await;
        }
        count
    }

    // Detach under the runtime lock before the ID can be reused. Only touch
    // registry state here. Draining checked-out connections can take time.
    pub(crate) async fn detach_connection(&self, connection_id: &str) -> Vec<MySqlPool> {
        let mut pools = self
            .database_pools
            .remove_matching(|key| key.connection_id() == connection_id)
            .await;
        pools.extend(
            self.server_pools
                .remove_matching(|key| key.connection_id() == connection_id)
                .await,
        );
        // SQLx marks the pool closed synchronously when close() is called.
        for pool in &pools {
            drop(pool.close());
        }
        pools
    }

    pub async fn close_connection(&self, connection_id: &str) -> usize {
        let pools = self.detach_connection(connection_id).await;
        let count = pools.len();
        for pool in pools {
            pool.close().await;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use std::{
        str::FromStr,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
        time::Duration,
    };

    use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
    use tokio::time::Instant;

    use super::{is_same_pool, PoolKey, RuntimeResources};

    fn lazy_pool(database: &str) -> sqlx::MySqlPool {
        let mut options =
            MySqlConnectOptions::from_str("mysql://root@127.0.0.1:9").expect("parse lazy test URL");
        options = options.database(database);
        MySqlPoolOptions::new().connect_lazy_with(options)
    }

    fn test_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build test runtime")
    }

    #[test]
    fn pool_key_distinguishes_databases_on_one_connection() {
        assert_ne!(
            PoolKey::new("mysql-1", "game_a"),
            PoolKey::new("mysql-1", "game_b"),
        );
    }

    #[test]
    fn pool_key_normalizes_only_outer_database_whitespace() {
        assert_eq!(
            PoolKey::new("mysql-1", " game_a "),
            PoolKey::new("mysql-1", "game_a"),
        );
        assert_ne!(
            PoolKey::new("mysql-1", "game_a"),
            PoolKey::new("MYSQL-1", "game_a"),
        );
    }

    #[test]
    fn database_pool_creation_is_single_flight() {
        test_runtime().block_on(async {
            let resources = Arc::new(RuntimeResources::default());
            let calls = Arc::new(AtomicUsize::new(0));
            let key = PoolKey::new("mysql-1", "game_a");

            let first_resources = resources.clone();
            let first_calls = calls.clone();
            let first_key = key.clone();
            let first = tokio::spawn(async move {
                first_resources
                    .get_or_connect_database(first_key, move || async move {
                        first_calls.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        Ok(lazy_pool("game_a"))
                    })
                    .await
            });

            let second_resources = resources.clone();
            let second_calls = calls.clone();
            let second = tokio::spawn(async move {
                second_resources
                    .get_or_connect_database(key, move || async move {
                        second_calls.fetch_add(1, Ordering::SeqCst);
                        Ok(lazy_pool("wrong_database"))
                    })
                    .await
            });

            first.await.expect("first task").expect("first pool");
            second.await.expect("second task").expect("second pool");
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn database_pool_registry_never_returns_database_b_for_database_a() {
        test_runtime().block_on(async {
            let resources = RuntimeResources::default();
            let b_calls = AtomicUsize::new(0);
            let a_calls = AtomicUsize::new(0);

            resources
                .get_or_connect_database(PoolKey::new("mysql-1", "game_b"), || async {
                    b_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(lazy_pool("game_b"))
                })
                .await
                .expect("database B pool");
            resources
                .get_or_connect_database(PoolKey::new("mysql-1", "game_a"), || async {
                    a_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(lazy_pool("game_a"))
                })
                .await
                .expect("database A pool");

            assert_eq!(b_calls.load(Ordering::SeqCst), 1);
            assert_eq!(a_calls.load(Ordering::SeqCst), 1);
        });
    }

    async fn register(resources: &RuntimeResources, key: &PoolKey) -> sqlx::MySqlPool {
        resources
            .get_or_connect_database(key.clone(), || async { Ok(lazy_pool(key.database())) })
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_stalled_pool_is_replaced_once_and_never_after_disconnect() {
        let resources = RuntimeResources::default();
        let key = PoolKey::new("mysql-1", "game_a");
        let stalled = register(&resources, &key).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let readers = (0..12).map(|_| {
            let calls = calls.clone();
            resources.reconnect_database(&key, &stalled, Instant::now(), async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::task::yield_now().await;
                Ok(lazy_pool("game_a"))
            })
        });
        let results = futures_util::future::join_all(readers).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let fresh = resources.database_pool(&key).await.unwrap();
        assert!(!is_same_pool(&fresh, &stalled));
        assert!(!stalled.is_closed());
        for result in results {
            assert!(is_same_pool(&result.unwrap(), &fresh));
        }
        let late = resources
            .reconnect_database(&key, &stalled, Instant::now(), async {
                panic!("already replaced")
            })
            .await
            .unwrap();
        assert!(is_same_pool(&late, &fresh));
        resources.close_connection("mysql-1").await;
        assert!(resources
            .reconnect_database(&key, &fresh, Instant::now(), async {
                panic!("already closed")
            })
            .await
            .is_err());
        assert!(!resources.contains_database(&key).await);
    }

    #[tokio::test]
    async fn concurrent_failure_is_shared_and_a_later_request_can_recover() {
        let resources = RuntimeResources::default();
        let key = PoolKey::new("mysql-1", "game_a");
        let stalled = register(&resources, &key).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let started = Instant::now();
        let readers = (0..8).map(|_| {
            let calls = calls.clone();
            resources.reconnect_database(&key, &stalled, started, async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::task::yield_now().await;
                Err("offline".into())
            })
        });
        for result in futures_util::future::join_all(readers).await {
            assert_eq!(result.unwrap_err(), "offline");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(is_same_pool(
            &resources.database_pool(&key).await.unwrap(),
            &stalled
        ));
        resources
            .reconnect_database(&key, &stalled, Instant::now(), async {
                Ok(lazy_pool("game_a"))
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn cancelling_one_reader_keeps_the_attempt_and_cancelling_all_releases_it() {
        let resources = RuntimeResources::default();
        let key = PoolKey::new("mysql-1", "game_a");
        let stalled = register(&resources, &key).await;
        let mut abandoned = Box::pin(resources.reconnect_database(
            &key,
            &stalled,
            Instant::now(),
            std::future::pending(),
        ));
        assert!(futures_util::poll!(&mut abandoned).is_pending());
        drop(abandoned);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let mut first =
            Box::pin(
                resources.reconnect_database(&key, &stalled, Instant::now(), async move {
                    rx.await.unwrap();
                    Ok(lazy_pool("game_a"))
                }),
            );
        assert!(futures_util::poll!(&mut first).is_pending());
        let mut second = Box::pin(resources.reconnect_database(
            &key,
            &stalled,
            Instant::now(),
            async { panic!("duplicate attempt") },
        ));
        assert!(futures_util::poll!(&mut second).is_pending());
        drop(first);
        tx.send(()).unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(1), second)
            .await
            .unwrap()
            .is_ok());
    }

    #[tokio::test]
    async fn blocked_database_does_not_delay_other_databases_or_connections() {
        let resources = RuntimeResources::default();
        let key = PoolKey::new("mysql-1", "game_a");
        let stalled = register(&resources, &key).await;
        let mut blocked = Box::pin(resources.reconnect_database(
            &key,
            &stalled,
            Instant::now(),
            std::future::pending(),
        ));
        assert!(futures_util::poll!(&mut blocked).is_pending());
        tokio::time::timeout(Duration::from_secs(1), async {
            for other in [
                PoolKey::new("mysql-1", "game_b"),
                PoolKey::new("mysql-2", "game_a"),
            ] {
                let pool = register(&resources, &other).await;
                let fresh = lazy_pool(other.database());
                resources
                    .reconnect_database(&other, &pool, Instant::now(), async move { Ok(fresh) })
                    .await
                    .unwrap();
            }
            assert!(is_same_pool(&register(&resources, &key).await, &stalled));
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn closing_or_reopening_the_same_key_rejects_late_reconnects() {
        for reopen in [false, true] {
            let resources = RuntimeResources::default();
            let key = PoolKey::new("mysql-1", "game_a");
            let stalled = register(&resources, &key).await;
            let (tx, rx) = tokio::sync::oneshot::channel();
            let late = lazy_pool("game_a");
            let pool = late.clone();
            let mut attempt = Box::pin(resources.reconnect_database(
                &key,
                &stalled,
                Instant::now(),
                async move {
                    rx.await.unwrap();
                    Ok(pool)
                },
            ));
            assert!(futures_util::poll!(&mut attempt).is_pending());
            let replacement = if reopen {
                resources.close_database(&key).await;
                Some(register(&resources, &key).await)
            } else {
                resources.close_connection(key.connection_id()).await;
                None
            };
            tx.send(()).unwrap();
            assert_eq!(attempt.await.unwrap_err(), super::DISCONNECTED);
            assert!(late.is_closed());
            if let Some(new) = replacement {
                assert!(is_same_pool(
                    &resources.database_pool(&key).await.unwrap(),
                    &new
                ));
                assert!(resources
                    .reconnect_database(&key, &stalled, Instant::now(), async { panic!() })
                    .await
                    .is_err());
            } else {
                assert!(!resources.contains_database(&key).await);
            }
        }
    }

    #[test]
    fn connection_removal_rejects_and_closes_a_pool_that_finishes_late() {
        test_runtime().block_on(async {
            let resources = Arc::new(RuntimeResources::default());
            let key = PoolKey::new("mysql-1", "game_a");
            let late_pool = lazy_pool("game_a");
            let pool_for_connect = late_pool.clone();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = tokio::sync::oneshot::channel();
            let task_resources = resources.clone();
            let task = tokio::spawn(async move {
                task_resources
                    .get_or_connect_database(key, move || async move {
                        started_tx.send(()).expect("signal pool creation");
                        release_rx.await.expect("release pool creation");
                        Ok(pool_for_connect)
                    })
                    .await
            });

            started_rx.await.expect("pool creation started");
            assert_eq!(resources.close_connection("mysql-1").await, 0);
            release_tx.send(()).expect("finish pool creation");

            assert!(task.await.expect("pool task").is_err());
            assert!(late_pool.is_closed());
            assert!(
                !resources
                    .contains_database(&PoolKey::new("mysql-1", "game_a"))
                    .await
            );
        });
    }
}
