//! An in-memory system-config served over kRPC, for tests that hand a `SystemConfigClient` to the code under test.

use buckyos_api::SystemConfigClient;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Default)]
pub(crate) struct Kv {
    pub values: BTreeMap<String, (String, u64)>,
}

impl Kv {
    pub fn put(&mut self, key: &str, value: String) {
        let revision = self.values.get(key).map(|(_, revision)| revision + 1).unwrap_or(1);
        self.values.insert(key.to_string(), (value, revision));
    }

    fn handle(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        let key = params["key"].as_str().unwrap_or_default();
        match method {
            "sys_config_get" => Ok(self
                .values
                .get(key)
                .map(|(value, revision)| json!({"value": value, "version": revision}))
                .unwrap_or(Value::Null)),
            "sys_config_list" => {
                let prefix = format!("{}/", key.trim_end_matches('/'));
                let children: BTreeSet<&str> = self
                    .values
                    .keys()
                    .filter_map(|key| key.strip_prefix(&prefix).map(|rest| rest.split('/').next().unwrap()))
                    .collect();
                Ok(json!(children))
            }
            "sys_config_set" | "sys_config_create" => {
                self.put(key, params["value"].as_str().unwrap_or_default().to_string());
                Ok(json!(0))
            }
            "sys_config_delete" => {
                self.values.remove(key);
                Ok(json!(0))
            }
            "sys_config_exec_tx" => {
                for (key, action) in params["actions"].as_object().cloned().unwrap_or_default() {
                    match action["action"].as_str().unwrap_or_default() {
                        "create" | "update" => self.put(&key, action["value"].as_str().unwrap_or_default().to_string()),
                        "remove" => {
                            self.values.remove(&key);
                        }
                        other => return Err(format!("unexpected transaction action {other}")),
                    }
                }
                Ok(json!(0))
            }
            other => Err(format!("unexpected RPC {other}")),
        }
    }
}

pub(crate) struct TestSystemConfig {
    pub kv: Arc<Mutex<Kv>>,
    url: String,
    listener: tokio::task::JoinHandle<()>,
}

impl Drop for TestSystemConfig {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl TestSystemConfig {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/kapi/system_config", listener.local_addr().unwrap());
        let kv = Arc::new(Mutex::new(Kv::default()));
        let served = kv.clone();
        let listener = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let kv = served.clone();
                tokio::spawn(async move {
                    let mut stream = BufReader::new(stream);
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        if line == "\r\n" {
                            break;
                        }
                        if let Some((name, value)) = line.split_once(':') {
                            if name.eq_ignore_ascii_case("content-length") {
                                length = value.trim().parse::<usize>().unwrap_or(0);
                            }
                        }
                    }
                    let mut body = vec![0; length];
                    if stream.read_exact(&mut body).await.is_err() {
                        return;
                    }
                    let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let result = kv.lock().unwrap().handle(request["method"].as_str().unwrap_or_default(), &request["params"]);
                    let response = match result {
                        Ok(result) => json!({"sys": [request["sys"][0]], "result": result}),
                        Err(error) => json!({"sys": [request["sys"][0]], "error": error}),
                    }
                    .to_string();
                    let _ = stream
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                response.len(),
                                response
                            )
                            .as_bytes(),
                        )
                        .await;
                });
            }
        });
        Self { kv, url, listener }
    }

    pub fn client(&self) -> SystemConfigClient {
        SystemConfigClient::new(Some(&self.url), None)
    }

    pub fn put<T: serde::Serialize>(&self, key: &str, value: &T) {
        self.kv.lock().unwrap().put(key, serde_json::to_string(value).unwrap());
    }

    pub fn read<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.kv.lock().unwrap().values.get(key).map(|(value, _)| serde_json::from_str(value).unwrap())
    }
}
