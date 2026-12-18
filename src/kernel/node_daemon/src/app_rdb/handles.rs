use super::worker::{Op, Worker};
use super::{nonce, Reply};
use buckyos_api::{resolve_app_rdb, AppServiceInstanceConfig, RdbBackend, RdbPartition};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;

const TX_LIMIT: Duration = Duration::from_secs(30);
const MAX_HANDLES: usize = 8;
const IDLE_LIMIT: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    sqlite: Option<String>,
    postgres: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    name: String,
    partition: Option<RdbPartition>,
    create: Option<Create>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Statement {
    sql: String,
    #[serde(default)]
    params: Vec<Value>,
    tx_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct End {
    tx_id: String,
}

#[derive(Default)]
pub(super) struct Handles(Mutex<HashMap<String, Arc<AsyncMutex<Handle>>>>);

struct Handle {
    name: String,
    partition: RdbPartition,
    last_used: Instant,
    connection: Connection,
    transaction: Option<(String, Instant)>,
    aborted: Option<String>,
}

enum Connection {
    Active(Worker),
    Idle,
    Closed,
}

fn parse<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, String> {
    serde_json::from_value(params).map_err(|_| "invalid_request".into())
}

impl Handles {
    async fn open(&self, root: &Path, config: &AppServiceInstanceConfig, args: Open) -> Reply {
        let spec = &config.node_execution_spec;
        let id = &spec.app_instance_id;
        let instance = resolve_app_rdb(
            root,
            id.app_id().as_str(),
            id.owner_user_id(),
            &spec.service_spec_config.rdb_instances,
            &args.name,
            args.partition,
        )?;
        if instance.backend != RdbBackend::Sqlite {
            return Err("unsupported_backend".into());
        }
        let mut ddl = instance.schema;
        if let Some(create) = args.create {
            if [&create.sqlite, &create.postgres]
                .into_iter()
                .flatten()
                .any(|s| s.trim().is_empty())
            {
                return Err("invalid_options".into());
            }
            ddl = ddl.or(create.sqlite);
        }
        let key = nonce();
        let handle = Arc::new(AsyncMutex::new(Handle {
            name: args.name,
            partition: instance.partition,
            last_used: Instant::now(),
            connection: Connection::Closed,
            transaction: None,
            aborted: None,
        }));
        let mut slot = handle.lock().await;
        {
            let mut handles = self.0.lock().unwrap();
            if handles.len() >= MAX_HANDLES {
                let oldest = handles
                    .iter()
                    .filter_map(|(key, slot)| {
                        let item = slot.try_lock().ok()?;
                        (Arc::strong_count(slot) == 1
                            && matches!(item.connection, Connection::Idle))
                        .then(|| (item.last_used, key.clone()))
                    })
                    .min()
                    .ok_or("connection_limit")?;
                handles.remove(&oldest.1);
            }
            handles.insert(key.clone(), handle.clone());
        }
        match Worker::open(&instance.path, instance.version, ddl).await {
            Ok(worker) => slot.connection = Connection::Active(worker),
            Err(error) => {
                self.0.lock().unwrap().remove(&key);
                return Err(error);
            }
        }
        Ok(
            json!({"handle":key, "backend":instance.backend, "partition":instance.partition,
            "version":instance.version}),
        )
    }

    pub(super) async fn dispatch(
        &self,
        root: &Path,
        config: &AppServiceInstanceConfig,
        method: &str,
        mut params: Value,
    ) -> Reply {
        if method == "rdb.open" {
            return self.open(root, config, parse(params)?).await;
        }
        let object = params.as_object_mut().ok_or("invalid_request")?;
        let Some(Value::String(key)) = object.remove("handle") else {
            return Err("invalid_request".into());
        };
        if method == "rdb.close" && object.is_empty() {
            let handle = self.0.lock().unwrap().remove(&key);
            if let Some(handle) = handle {
                handle.lock().await.close().await;
            }
            return Ok(Value::Null);
        }
        let handle = self
            .0
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or("handle_closed")?;
        let mut slot = handle.lock().await;
        if matches!(slot.connection, Connection::Idle) {
            let spec = &config.node_execution_spec;
            let id = &spec.app_instance_id;
            let instance = resolve_app_rdb(
                root,
                id.app_id().as_str(),
                id.owner_user_id(),
                &spec.service_spec_config.rdb_instances,
                &slot.name,
                Some(slot.partition),
            )?;
            slot.connection =
                Connection::Active(Worker::open(&instance.path, instance.version, None).await?);
        }
        slot.last_used = Instant::now();
        slot.expire().await;
        let result = slot.dispatch(method, params).await;
        if result.is_err() {
            slot.abort().await;
        }
        result
    }

    pub(super) async fn expire(&self) {
        let entries: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (key, slot) in entries {
            if let Ok(mut handle) = slot.try_lock() {
                handle.expire().await;
                if matches!(handle.connection, Connection::Closed) {
                    self.0.lock().unwrap().remove(&key);
                }
            }
        }
    }

    pub(super) async fn close(&self) {
        let handles = std::mem::take(&mut *self.0.lock().unwrap());
        futures::future::join_all(handles.into_values().map(|h| async move {
            h.lock().await.close().await;
        }))
        .await;
    }
}

impl Handle {
    async fn call(&mut self, op: Op) -> Reply {
        let writing = matches!(op, Op::Commit)
            || (self.transaction.is_none() && matches!(op, Op::Statement { query: false, .. }));
        let Connection::Active(mut worker) =
            std::mem::replace(&mut self.connection, Connection::Closed)
        else {
            return Err("handle_closed".into());
        };
        match worker.call(op).await {
            Ok(reply) => {
                self.connection = Connection::Active(worker);
                reply
            }
            Err(_) if writing => Err("outcome_unknown".into()),
            Err(_) => Err("handle_closed".into()),
        }
    }

    async fn dispatch(&mut self, method: &str, params: Value) -> Reply {
        if !matches!(self.connection, Connection::Active(_)) {
            return Err("handle_closed".into());
        }
        let current = self.transaction.as_ref().map(|(id, _)| id.as_str());
        match method {
            "rdb.begin" if params == json!({}) => {
                if current.is_some() {
                    return Err("transaction_active".into());
                }
                self.call(Op::Begin).await?;
                let id = nonce();
                self.transaction = Some((id.clone(), Instant::now()));
                self.aborted = None;
                Ok(json!({"txId":id}))
            }
            "rdb.commit" | "rdb.rollback" => {
                let End { tx_id } = parse(params)?;
                let rollback = method == "rdb.rollback";
                if current != Some(&tx_id) {
                    if rollback && current.is_none() && self.aborted.as_ref() == Some(&tx_id) {
                        return Ok(Value::Null);
                    }
                    return Err("transaction_closed".into());
                }
                self.call(if rollback { Op::Rollback } else { Op::Commit })
                    .await?;
                self.transaction = None;
                Ok(Value::Null)
            }
            "rdb.query" | "rdb.execute" => {
                let Statement { tx_id, sql, params } = parse(params)?;
                if current != tx_id.as_deref() {
                    return Err("transaction_closed".into());
                }
                self.call(Op::Statement {
                    query: method == "rdb.query",
                    sql,
                    params,
                })
                .await
            }
            _ => Err("invalid_request".into()),
        }
    }

    async fn expire(&mut self) {
        if self
            .transaction
            .as_ref()
            .is_some_and(|(_, start)| start.elapsed() >= TX_LIMIT)
        {
            self.abort().await;
        }
        if self.last_used.elapsed() >= IDLE_LIMIT
            && matches!(self.connection, Connection::Active(_))
        {
            self.close().await;
            self.connection = Connection::Idle;
        }
    }

    async fn abort(&mut self) {
        if let Some((id, _)) = self.transaction.take() {
            if self.call(Op::Rollback).await.is_err() {
                self.close().await;
            }
            self.aborted = Some(id);
        }
    }

    async fn close(&mut self) {
        if let Connection::Active(worker) =
            std::mem::replace(&mut self.connection, Connection::Closed)
        {
            worker.close().await;
        }
    }
}

#[cfg(test)]
impl Handles {
    pub(super) async fn simulate_abandoned_transaction(&self, id: &str) {
        let entry = self.0.lock().unwrap()[id].clone();
        {
            let mut handle = entry.lock().await;
            handle.transaction.as_mut().unwrap().1 -= TX_LIMIT;
            handle.last_used -= IDLE_LIMIT;
        }
        self.expire().await;
        assert!(matches!(entry.lock().await.connection, Connection::Idle));
    }
}
