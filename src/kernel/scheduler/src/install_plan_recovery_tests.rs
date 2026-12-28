use super::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[path = "../../../test/install_plan_fixture.rs"]
mod fixture;

#[derive(Clone, Copy, PartialEq)]
enum TxTimeout {
    BeforeCommit,
    AfterCommit,
}

#[derive(Default)]
struct Database {
    values: HashMap<String, (String, u64)>,
    tx_timeout: Option<TxTimeout>,
    scheduler_reads: usize,
    before_tx: Vec<(String, String)>,
    after_get: Option<(String, usize, Vec<(String, String)>)>,
}

impl Database {
    fn put(&mut self, key: String, value: String) {
        let revision = self
            .values
            .get(&key)
            .map(|(_, revision)| revision + 1)
            .unwrap_or(1);
        self.values.insert(key, (value, revision));
    }
    fn handle(&mut self, method: &str, params: &Value) -> std::result::Result<Value, String> {
        let key = params["key"].as_str().unwrap_or_default();
        match method {
            "dump_configs_for_scheduler" => {
                self.scheduler_reads += 1;
                let input: HashMap<_, _> = self.values.iter().map(|(k, (v, _))| (k, v)).collect();
                Ok(json!(input))
            }
            "sys_config_get" => {
                let result = self
                    .values
                    .get(key)
                    .map(|(value, revision)| json!({"value": value, "version": revision}))
                    .unwrap_or(Value::Null);
                if let Some((target, remaining, _)) = self.after_get.as_mut() {
                    if target == key {
                        *remaining -= 1;
                    }
                    if *remaining == 0 {
                        let (_, _, updates) = self.after_get.take().unwrap();
                        for (key, value) in updates {
                            self.put(key, value);
                        }
                    }
                }
                Ok(result)
            }
            "sys_config_create" => {
                if self.values.contains_key(key) {
                    return Err("key exists".into());
                }
                self.put(key.into(), params["value"].as_str().unwrap().into());
                Ok(json!(0))
            }
            "sys_config_list" => {
                let prefix = format!("{}/", key.trim_end_matches('/'));
                let children: BTreeSet<_> = self
                    .values
                    .keys()
                    .filter_map(|key| {
                        key.strip_prefix(&prefix)
                            .map(|suffix| suffix.split('/').next().unwrap())
                    })
                    .collect();
                Ok(json!(children))
            }
            "sys_config_exec_tx" => {
                for (key, value) in std::mem::take(&mut self.before_tx) {
                    self.put(key, value);
                }
                let main = &params["main_key"];
                if let Some(key) = main["key"].as_str() {
                    if self
                        .values
                        .get(key)
                        .map(|(_, version)| *version)
                        .unwrap_or(0)
                        != main["revision"].as_u64().unwrap()
                    {
                        return Err("revision mismatch".into());
                    }
                }
                let actions = params["actions"].as_object().unwrap();
                for (key, action) in actions {
                    if action["action"] == "create" && self.values.contains_key(key) {
                        return Err("key exists".into());
                    }
                }
                for (key, action) in actions {
                    match action["action"].as_str().unwrap() {
                        "create" | "update" => {
                            self.put(key.clone(), action["value"].as_str().unwrap().into())
                        }
                        "remove" => {
                            self.values.remove(key);
                        }
                        "set_by_path" => {
                            let mut value: Value = serde_json::from_str(&self.values[key].0).unwrap();
                            for (path, field) in action["all_set"].as_object().unwrap() {
                                buckyos_kit::set_json_by_path(&mut value, path, (!field.is_null()).then_some(field));
                            }
                            self.put(key.clone(), value.to_string());
                        }
                        other => panic!("unexpected transaction action: {other}"),
                    }
                }
                if let Some(key) = main["key"]
                    .as_str()
                    .filter(|key| !actions.contains_key(*key))
                {
                    self.values.get_mut(key).unwrap().1 += 1;
                }
                Ok(json!(0))
            }
            other => panic!("unexpected RPC: {other}"),
        }
    }
}

struct TestConfig {
    db: Arc<Mutex<Database>>,
    server: SchedulerServer,
    listener: tokio::task::JoinHandle<()>,
}

impl Drop for TestConfig {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl TestConfig {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/kapi/system_config",
            listener.local_addr().unwrap()
        );
        let db = Arc::new(Mutex::new(Database::default()));
        let server_db = db.clone();
        let listener = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let db = server_db.clone();
                tokio::spawn(async move {
                    let mut stream = BufReader::new(stream);
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        if stream.read_line(&mut line).await.unwrap() == 0 {
                            return;
                        }
                        if line == "\r\n" {
                            break;
                        }
                        if let Some((name, value)) = line.split_once(':') {
                            if name.eq_ignore_ascii_case("content-length") {
                                length = value.trim().parse::<usize>().unwrap();
                            }
                        }
                    }
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    let request: Value = serde_json::from_slice(&body).unwrap();
                    let method = request["method"].as_str().unwrap();
                    let params = &request["params"];
                    let fault = if method == "sys_config_exec_tx" {
                        db.lock().unwrap().tx_timeout.take()
                    } else {
                        None
                    };
                    if let Some(fault) = fault {
                        assert!(params["actions"]["system/scheduler/snapshot"].is_object());
                        assert!(params["actions"]["nodes/ood1/config"].is_object());
                        if fault == TxTimeout::AfterCommit {
                            db.lock().unwrap().handle(method, params).unwrap();
                        }
                        tokio::time::pause();
                        tokio::time::advance(std::time::Duration::from_secs(60)).await;
                        tokio::time::resume();
                        let _ = stream.read(&mut [0]).await;
                        return;
                    }
                    let result = db.lock().unwrap().handle(method, params);
                    let response = match result {
                        Ok(result) => json!({"sys": [request["sys"][0]], "result": result}),
                        Err(error) => json!({"sys": [request["sys"][0]], "error": error}),
                    }
                    .to_string();
                    stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", response.len(), response).as_bytes()).await.unwrap();
                });
            }
        });
        let server = SchedulerServer::new(Arc::new(SystemConfigClient::new(Some(&url), None)));
        Self {
            db,
            server,
            listener,
        }
    }
    fn put<T: serde::Serialize>(&self, key: &str, value: &T) {
        self.db
            .lock()
            .unwrap()
            .put(key.into(), serde_json::to_string(value).unwrap());
    }
    fn read<T: serde::de::DeserializeOwned>(&self, key: &str) -> T {
        serde_json::from_str(&self.db.lock().unwrap().values[key].0).unwrap()
    }
    fn seed(&self) -> (InstallPlanExecutionRecord, AppServiceSpec, InstallRecord) {
        let plan = fixture::plan();
        let (spec, installed) = fixture::installation(&plan, 1);
        let mut execution = InstallPlanExecutionRecord::new(plan);
        execution.state = InstallPlanExecutionState::Failed;
        execution.commit_point = InstallPlanCommitPoint::DesiredStateCommitted;
        execution.error = Some(install_error(
            InstallErrorCode::ActivationFailed,
            true,
            "schedule failed",
        ));
        self.put(&execution.key.storage_key(), &execution);
        self.put(&user_app_spec_key("alice", spec.app_id()), &spec);
        self.put(&install_record_key("alice", spec.app_id()), &installed);
        self.put(APP_REGISTRY_KEY, &AppRegistry::default());
        (execution, spec, installed)
    }
}

#[tokio::test]
async fn schedule_reloads_after_timeout_without_replaying_committed_placement() {
    use crate::model_pass_test::{kernel_service, zone_input};
    use crate::system_config_agent::execute_schedule_round;

    for (boot, fault) in [
        (false, TxTimeout::BeforeCommit),
        (false, TxTimeout::AfterCommit),
        (true, TxTimeout::BeforeCommit),
        (true, TxTimeout::AfterCommit),
    ] {
        let test = TestConfig::new().await;
        let client = &test.server.system_config_client;
        let mut seed = zone_input(&[("ood1", "ood", true)]);
        seed.insert(APP_REGISTRY_KEY.into(), serde_json::to_string(&AppRegistry::default()).unwrap());
        let service = kernel_service(generate_verify_hub_service_doc(), "verify-hub", 3300);
        seed.insert("services/verify-hub/spec".into(), serde_json::to_string(&service).unwrap());
        {
            let mut db = test.db.lock().unwrap();
            let device = "devices/ood1/info";
            db.put(device.into(), seed.remove(device).unwrap());
            if !boot {
                for (key, value) in seed.drain() {
                    db.put(key, value);
                }
            }
            db.tx_timeout = Some(fault);
        }
        let initial = boot.then_some(seed);
        let err = execute_schedule_round(client, initial.clone(), 1).await.unwrap_err();
        assert!(
            matches!(err.downcast_ref::<SystemConfigError>(), Some(SystemConfigError::Timeout(_))),
            "{err:#}"
        );
        let applied = fault == TxTimeout::AfterCommit;
        {
            let db = test.db.lock().unwrap();
            assert_eq!(db.scheduler_reads, 1);
            assert_eq!(db.values.contains_key("boot/config"), !boot || applied);
            assert_eq!(db.values.contains_key("system/scheduler/snapshot"), applied);
            assert_eq!(db.values.contains_key("services/verify-hub/info"), applied);
            if boot && !applied {
                assert_eq!(db.values.len(), 1);
            }
        }
        let retry = if applied { None } else { initial };
        execute_schedule_round(client, retry, 2).await.unwrap();
        let db = test.db.lock().unwrap();
        assert_eq!(db.scheduler_reads, 2);
        assert_eq!(db.values["boot/config"].1, 1);
        assert_eq!(db.values["nodes/ood1/config"].1, if boot { 1 } else { 2 });
        assert_eq!(db.values["services/verify-hub/info"].1, 1);
        let snapshot: crate::scheduler::NodeScheduler =
            serde_json::from_str(&db.values["system/scheduler/snapshot"].0).unwrap();
        assert_eq!(snapshot.replica_instances.len(), 1);
    }
}

#[tokio::test]
async fn cancellation_before_submit_blocks_delayed_submission_and_retry() {
    let test = TestConfig::new().await;
    let plan = fixture::plan();
    let canceled = test
        .server
        .handle_cancel_install_plan(plan.clone(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(canceled.state, InstallPlanExecutionState::Canceled);
    let replay = test
        .server
        .handle_cancel_install_plan(plan.clone(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(replay, canceled);
    let delayed = test
        .server
        .handle_submit_install_plan(plan.clone(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(delayed.state, InstallPlanExecutionState::Canceled);
    let retried = test
        .server
        .handle_retry_install_plan(canceled.key, RPCContext::default())
        .await
        .unwrap();
    assert_eq!(retried.state, InstallPlanExecutionState::Canceled);
    assert_eq!(test.db.lock().unwrap().values.len(), 1);
}

#[tokio::test]
async fn claimed_cancel_invalidates_in_flight_registry_commit() {
    let test = TestConfig::new().await;
    let mut record = InstallPlanExecutionRecord::new(fixture::plan());
    record.state = InstallPlanExecutionState::Claimed;
    record.commit_point = InstallPlanCommitPoint::Claimed;
    test.put(&record.key.storage_key(), &record);
    test.put(APP_REGISTRY_KEY, &AppRegistry::default());
    let registry = test
        .server
        .system_config_client
        .get(APP_REGISTRY_KEY)
        .await
        .unwrap();
    let canceled = test
        .server
        .handle_cancel_install_plan(record.plan.clone(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(canceled.state, InstallPlanExecutionState::Canceled);
    let (spec, installed) = fixture::installation(&record.plan, 1);
    let spec_key = user_app_spec_key("alice", spec.app_id());
    let actions = HashMap::from([
        (
            spec_key.clone(),
            KVAction::Create(serialize(&spec).unwrap()),
        ),
        (
            install_record_key("alice", spec.app_id()),
            KVAction::Create(serialize(&installed).unwrap()),
        ),
        (
            record.key.storage_key(),
            KVAction::Update(serialize(&record).unwrap()),
        ),
    ]);
    assert!(test
        .server
        .system_config_client
        .exec_tx(actions, Some((APP_REGISTRY_KEY.into(), registry.version)))
        .await
        .is_err());
    assert!(!test.db.lock().unwrap().values.contains_key(&spec_key));
    assert_eq!(
        test.read::<InstallPlanExecutionRecord>(&record.key.storage_key())
            .state,
        InstallPlanExecutionState::Canceled
    );
}

#[tokio::test]
async fn recovery_after_uninstall_or_reinstall_leaves_current_installation_untouched() {
    for reinstall in [false, true] {
        let test = TestConfig::new().await;
        let (execution, mut spec, mut installed) = test.seed();
        if reinstall {
            let mut plan = execution.plan.clone();
            plan.task_id = "install-2".into();
            plan.plan_fingerprint = plan.expected_fingerprint();
            (spec, installed) = fixture::installation(&plan, 2);
        } else {
            spec.state = ServiceState::Deleted;
        }
        let spec_key = user_app_spec_key("alice", spec.app_id());
        let record_key = install_record_key("alice", spec.app_id());
        test.put(&spec_key, &spec);
        test.put(&record_key, &installed);
        test.server.recover_install_plan_executions().await.unwrap();
        assert_eq!(test.read::<AppServiceSpec>(&spec_key), spec);
        assert_eq!(test.read::<InstallRecord>(&record_key), installed);
        let failed = test.read::<InstallPlanExecutionRecord>(&execution.key.storage_key());
        assert!(!failed.error.unwrap().retryable);
        test.server.recover_install_plan_executions().await.unwrap();
        assert_eq!(test.read::<InstallRecord>(&record_key), installed);
    }
}

#[tokio::test]
async fn recovery_stops_at_an_unreadable_execution_record() {
    let test = TestConfig::new().await;
    let (execution, _, _) = test.seed();
    let path = execution.key.storage_key();
    let mut old = serde_json::to_value(&execution).unwrap();
    old["schema_version"] = json!(0);
    for raw in [old.to_string(), "{\"state\":\"pending\"}".to_string()] {
        test.db.lock().unwrap().put(path.clone(), raw.clone());
        let error = test
            .server
            .recover_install_plan_executions()
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(completed_install::PRE_RELEASE_DATA_HINT), "{error}");
        assert_eq!(test.db.lock().unwrap().values[&path].0, raw);
    }

    let mut moved = execution.clone();
    moved.key.task_id = "install-2".into();
    test.put(&path, &moved);
    let error = test.server.recover_install_plan_executions().await.unwrap_err();
    assert!(error.to_string().contains("corrupt scheduler InstallPlan execution record"));
}

#[tokio::test]
async fn committed_failure_and_success_update_matching_install_status() {
    let test = TestConfig::new().await;
    let (execution, spec, _) = test.seed();
    let (record, revision) = test.server.load_execution(&execution.key).await.unwrap();
    let error = install_error(
        InstallErrorCode::ActivationFailed,
        true,
        "node config unavailable",
    );
    test.server
        .fail_execution(
            &execution.key.storage_key(),
            record,
            revision,
            error.clone(),
        )
        .await
        .unwrap();
    let record_key = install_record_key("alice", spec.app_id());
    let failed: InstallRecord = test.read(&record_key);
    assert_eq!(
        failed.state,
        InstallRecordState::DeployedButActivationFailed
    );
    assert_eq!(failed.last_error, Some(error));
    test.server
        .complete_install_execution(&execution.key)
        .await
        .unwrap();
    let installed: InstallRecord = test.read(&record_key);
    assert_eq!(installed.state, InstallRecordState::Installed);
    assert!(installed.last_error.is_none());
    assert!(test
        .read::<InstallPlanExecutionRecord>(&execution.key.storage_key())
        .error
        .is_none());
}

#[tokio::test]
async fn reinstall_between_completion_read_and_write_fails_cas() {
    let test = TestConfig::new().await;
    let (execution, _, _) = test.seed();
    let mut new_plan = execution.plan.clone();
    new_plan.task_id = "install-2".into();
    new_plan.plan_fingerprint = new_plan.expected_fingerprint();
    let (spec, installed) = fixture::installation(&new_plan, 2);
    let spec_key = user_app_spec_key("alice", spec.app_id());
    let record_key = install_record_key("alice", spec.app_id());
    test.db.lock().unwrap().before_tx = vec![
        (spec_key.clone(), serialize(&spec).unwrap()),
        (record_key.clone(), serialize(&installed).unwrap()),
    ];
    let superseded = test
        .server
        .complete_install_execution(&execution.key)
        .await
        .unwrap();
    assert_eq!(superseded.state, InstallPlanExecutionState::Failed);
    assert!(!superseded.error.unwrap().retryable);
    assert_eq!(test.read::<AppServiceSpec>(&spec_key), spec);
    assert_eq!(test.read::<InstallRecord>(&record_key), installed);
}

#[tokio::test]
async fn cancel_after_commit_is_rejected_without_mutating_metadata() {
    let test = TestConfig::new().await;
    let (execution, spec, installed) = test.seed();
    assert!(test
        .server
        .handle_cancel_install_plan(execution.plan.clone(), RPCContext::default())
        .await
        .is_err());
    assert_eq!(
        test.read::<AppServiceSpec>(&user_app_spec_key("alice", spec.app_id())),
        spec
    );
    assert_eq!(
        test.read::<InstallRecord>(&install_record_key("alice", spec.app_id())),
        installed
    );
    assert_eq!(
        test.read::<InstallPlanExecutionRecord>(&execution.key.storage_key()),
        execution
    );
}

#[tokio::test]
async fn late_failure_does_not_downgrade_completed_execution() {
    let test = TestConfig::new().await;
    let (execution, spec, _) = test.seed();
    let (stale, revision) = test.server.load_execution(&execution.key).await.unwrap();
    test.server
        .complete_install_execution(&execution.key)
        .await
        .unwrap();
    let result = test
        .server
        .fail_execution(
            &execution.key.storage_key(),
            stale,
            revision,
            install_error(
                InstallErrorCode::ActivationFailed,
                true,
                "late scheduling error",
            ),
        )
        .await
        .unwrap();
    assert_eq!(result.state, InstallPlanExecutionState::Completed);
    let installed: InstallRecord = test.read(&install_record_key("alice", spec.app_id()));
    assert_eq!(installed.state, InstallRecordState::Installed);
    assert!(installed.last_error.is_none());
}

#[tokio::test]
async fn cancel_between_execution_snapshot_and_commit_prevents_spec_creation() {
    let test = TestConfig::new().await;
    let plan = fixture::plan();
    let mut record = InstallPlanExecutionRecord::new(plan.clone());
    record.state = InstallPlanExecutionState::Claimed;
    record.commit_point = InstallPlanCommitPoint::Claimed;
    let path = record.key.storage_key();
    test.put(&path, &record);
    test.put(APP_REGISTRY_KEY, &AppRegistry::default());
    test.put(ZONE_OWNER_USER_ID_KEY, &"alice");
    test.put(ZONE_GATEWAY_SETTINGS_KEY, &ZoneGatewaySettings::default());
    let mut canceled = record.clone();
    canceled.state = InstallPlanExecutionState::Canceled;
    test.db.lock().unwrap().after_get = Some((
        path.clone(),
        3,
        vec![
            (path, serialize(&canceled).unwrap()),
            (
                APP_REGISTRY_KEY.into(),
                serialize(&AppRegistry::default()).unwrap(),
            ),
        ],
    ));
    let result = test
        .server
        .execute_install_plan(&record.key, true)
        .await
        .unwrap();
    assert_eq!(result.state, InstallPlanExecutionState::Canceled);
    let db = test.db.lock().unwrap();
    assert!(!db
        .values
        .contains_key(&user_app_spec_key("alice", plan.app_instance_id.app_id())));
    assert!(!db
        .values
        .contains_key(&install_record_key("alice", plan.app_instance_id.app_id())));
}

fn model_plan(task_id: &str, version: &str, plan_use: InstallPlanUse) -> InstallPlan {
    let mut plan = fixture::plan();
    plan.app_doc = AppDoc::builder(
        AppType::Model,
        "qwen",
        version,
        "alice",
        &name_lib::DID::new("bns", "alice"),
    )
    .other_pkg(
        MODEL_SUB_PKG_KEY,
        SubPkgDesc::new(format!("model.qwen.alice.bns.did#{version}"))
            .package_meta_object_id(ndn_lib::ObjId::new_by_raw("pkg".into(), vec![2; 32])),
    )
    .build()
    .unwrap();
    plan.app.did = plan.app_doc.app_did().clone();
    plan.app.object_id = plan.app_doc.gen_obj_id().0;
    plan.app.version = version.into();
    plan.resolution = serde_json::from_value(json!({
        "app_did": plan.app.did, "doc_type": "app", "app_doc_object_id": plan.app.object_id,
        "document_status": "Active",
    }))
    .unwrap();
    plan.source_identity = InstallSourceIdentity::Catalog {
        app_doc_object_id: plan.app.object_id.clone(),
    };
    plan.app_instance_id = AppInstanceId::from_app_did(&plan.app.did, "alice").unwrap();
    plan.task_id = task_id.into();
    plan.plan_use = plan_use;
    plan.plan_fingerprint = plan.expected_fingerprint();
    plan
}

fn admin_model_section() -> ModelSpecSection {
    ModelSpecSection {
        content: "cydir:qwen-1".into(),
        format: "gguf".into(),
        mode: Default::default(),
        files: vec![ModelFile {
            role: "model".into(),
            name: "qwen.gguf".into(),
        }],
        catalog: Default::default(),
        variant: "q4_k_m".into(),
        engine: "llama.cpp".into(),
        device: "gpu".into(),
        served_name: "qwen-admin".into(),
        need_mb: 6000,
        need_host_mb: 0,
        ctx_size: 16384,
        parallel: 2,
        api_key: "admin-key".into(),
        requested_at: 1_700_000_000,
    }
}

#[test]
fn only_model_apps_carry_a_model_section() {
    let (mut spec, _) = fixture::installation(&fixture::plan(), 1);
    spec.model = Some(admin_model_section());
    assert_eq!(carried_model_section(Some(&spec), &fixture::plan().app_doc), None);
    let model_doc = model_plan("t", "1.0.0", InstallPlanUse::Upgrade).app_doc;
    assert_eq!(
        carried_model_section(Some(&spec), &model_doc),
        Some(admin_model_section())
    );
    assert_eq!(carried_model_section(None, &model_doc), None);
}

#[tokio::test]
async fn upgrade_and_reinstall_keep_the_admins_model_section() {
    for reinstall in [false, true] {
        let test = TestConfig::new().await;
        let (mut current, _) =
            fixture::installation(&model_plan("install-1", "1.0.0", InstallPlanUse::FreshInstall), 1);
        current.model = Some(admin_model_section());
        current.state = if reinstall {
            ServiceState::Deleted
        } else {
            ServiceState::Stopped
        };
        let plan_use = if reinstall {
            InstallPlanUse::FreshInstall
        } else {
            InstallPlanUse::Upgrade
        };
        let plan = model_plan("install-2", "1.1.0", plan_use);
        let spec_key = user_app_spec_key("alice", plan.app_instance_id.app_id());
        test.put(&spec_key, &current);
        test.put(APP_REGISTRY_KEY, &AppRegistry::default());
        test.put(ZONE_OWNER_USER_ID_KEY, &"alice");
        test.put(ZONE_GATEWAY_SETTINGS_KEY, &ZoneGatewaySettings::default());
        let mut record = InstallPlanExecutionRecord::new(plan);
        record.state = InstallPlanExecutionState::Claimed;
        record.commit_point = InstallPlanCommitPoint::Claimed;
        let path = record.key.storage_key();
        test.put(&path, &record);

        let committed = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                let committed = test
                    .db
                    .lock()
                    .unwrap()
                    .values
                    .get(&path)
                    .map(|(value, _)| {
                        serde_json::from_str::<InstallPlanExecutionRecord>(value)
                            .unwrap()
                            .commit_point
                            == InstallPlanCommitPoint::DesiredStateCommitted
                    })
                    .unwrap_or(false);
                if committed {
                    break;
                }
            }
        };
        // Past the commit the executor waits on a real schedule round; stop there.
        tokio::select! {
            result = Box::pin(test.server.execute_install_plan(&record.key, true)) => {
                panic!("executor stopped before the commit: {:?}", result.map(|r| r.error));
            }
            _ = committed => {}
        }
        let spec: AppServiceSpec = test.read(&spec_key);
        assert_eq!(spec.deployment.task_id, "install-2");
        assert_eq!(spec.deployment.spec_generation, 2);
        assert_eq!(spec.model, Some(admin_model_section()), "reinstall={reinstall}");
    }
}

/// A committed model App install, its spec as the executor wrote it.
fn committed_model_install(test: &TestConfig) -> (InstallPlanExecutionRecord, AppServiceSpec) {
    let plan = model_plan("install-1", "1.0.0", InstallPlanUse::FreshInstall);
    let (mut spec, installed) = fixture::installation(&plan, 1);
    spec.state = ServiceState::Stopped;
    let mut execution = InstallPlanExecutionRecord::new(plan);
    execution.state = InstallPlanExecutionState::Committed;
    execution.commit_point = InstallPlanCommitPoint::DesiredStateCommitted;
    test.put(&execution.key.storage_key(), &execution);
    test.put(&user_app_spec_key("alice", spec.app_id()), &spec);
    test.put(&install_record_key("alice", spec.app_id()), &installed);
    test.put(APP_REGISTRY_KEY, &AppRegistry::default());
    (execution, spec)
}

/// local-models fills the `model` section of a just-installed model App between the completion's
/// read of the spec and its write: the deployment is still this one, so the install completes
/// (it is not left `Committed` until the scheduler restarts) and the fill stays.
#[tokio::test]
async fn a_model_section_filled_during_completion_does_not_strand_the_install() {
    let test = TestConfig::new().await;
    let (execution, mut spec) = committed_model_install(&test);
    let spec_key = user_app_spec_key("alice", spec.app_id());
    spec.model = Some(admin_model_section());
    test.db.lock().unwrap().before_tx = vec![(spec_key.clone(), serialize(&spec).unwrap())];
    let completed = test
        .server
        .complete_install_execution(&execution.key)
        .await
        .unwrap();
    assert_eq!(completed.state, InstallPlanExecutionState::Completed);
    assert_eq!(
        test.read::<InstallRecord>(&install_record_key("alice", spec.app_id())).state,
        InstallRecordState::Installed
    );
    assert_eq!(test.read::<AppServiceSpec>(&spec_key), spec);
}

/// The same write during an activation failure: the failure is recorded, not lost.
#[tokio::test]
async fn a_model_section_filled_during_an_activation_failure_does_not_lose_the_failure() {
    let test = TestConfig::new().await;
    let (execution, mut spec) = committed_model_install(&test);
    let spec_key = user_app_spec_key("alice", spec.app_id());
    spec.model = Some(admin_model_section());
    test.db.lock().unwrap().before_tx = vec![(spec_key.clone(), serialize(&spec).unwrap())];
    let (record, revision) = test.server.load_execution(&execution.key).await.unwrap();
    let error = install_error(InstallErrorCode::ActivationFailed, true, "schedule failed");
    let failed = test
        .server
        .fail_execution(&execution.key.storage_key(), record, revision, error.clone())
        .await
        .unwrap();
    assert_eq!(failed.state, InstallPlanExecutionState::Failed);
    let installed: InstallRecord = test.read(&install_record_key("alice", spec.app_id()));
    assert_eq!(installed.state, InstallRecordState::DeployedButActivationFailed);
    assert_eq!(installed.last_error, Some(error));
    assert_eq!(test.read::<AppServiceSpec>(&spec_key), spec);
}

/// An upgrade reads the spec, then commits with a CAS on the registry only: the `model` section
/// local-models writes in between stays.
#[tokio::test]
async fn an_upgrade_keeps_a_model_section_written_while_it_runs() {
    let test = TestConfig::new().await;
    let (mut current, _) =
        fixture::installation(&model_plan("install-1", "1.0.0", InstallPlanUse::FreshInstall), 1);
    current.model = Some(admin_model_section());
    current.state = ServiceState::Stopped;
    let plan = model_plan("install-2", "1.1.0", InstallPlanUse::Upgrade);
    let spec_key = user_app_spec_key("alice", plan.app_instance_id.app_id());
    test.put(&spec_key, &current);
    test.put(APP_REGISTRY_KEY, &AppRegistry::default());
    test.put(ZONE_OWNER_USER_ID_KEY, &"alice");
    test.put(ZONE_GATEWAY_SETTINGS_KEY, &ZoneGatewaySettings::default());
    let mut record = InstallPlanExecutionRecord::new(plan);
    record.state = InstallPlanExecutionState::Claimed;
    record.commit_point = InstallPlanCommitPoint::Claimed;
    let path = record.key.storage_key();
    test.put(&path, &record);
    let mut written = current.clone();
    written.model.as_mut().unwrap().need_mb = 7000;
    test.db.lock().unwrap().after_get =
        Some((spec_key.clone(), 1, vec![(spec_key.clone(), serialize(&written).unwrap())]));

    let committed = async {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            let committed = test
                .db
                .lock()
                .unwrap()
                .values
                .get(&path)
                .map(|(value, _)| {
                    serde_json::from_str::<InstallPlanExecutionRecord>(value)
                        .unwrap()
                        .commit_point
                        == InstallPlanCommitPoint::DesiredStateCommitted
                })
                .unwrap_or(false);
            if committed {
                break;
            }
        }
    };
    tokio::select! {
        result = Box::pin(test.server.execute_install_plan(&record.key, true)) => {
            panic!("executor stopped before the commit: {:?}", result.map(|r| r.error));
        }
        _ = committed => {}
    }
    let spec: AppServiceSpec = test.read(&spec_key);
    assert_eq!(spec.deployment.task_id, "install-2");
    assert_eq!(spec.model, written.model);
}

#[tokio::test]
async fn rdb_candidate_requires_an_active_record_and_rollback_is_fenced_by_the_spec_revision() {
    let test = TestConfig::new().await;
    let (mut execution, desired, installed) = test.seed();
    let mut previous_plan = execution.plan.clone();
    previous_plan.task_id = "previous".into();
    previous_plan.plan_fingerprint = previous_plan.expected_fingerprint();
    let (old_spec, old_record) = fixture::installation(&previous_plan, 1);
    let spec_path = user_app_spec_key("alice", desired.app_id());
    let record_path = install_record_key("alice", desired.app_id());
    let prior = AppUpgradeSnapshot {
        schema_version: APP_UPGRADE_SNAPSHOT_SCHEMA_VERSION,
        key: execution.key.clone(),
        target_deployment: desired.deployment.clone(),
        prior_spec: Some(old_spec.clone()),
        prior_install_record: Some(old_record.clone()),
    };
    test.put(&execution.key.upgrade_snapshot_key(), &prior);
    execution.state = InstallPlanExecutionState::Committed;
    execution.error = None;
    test.put(&execution.key.storage_key(), &execution);
    let scheduled = test
        .server
        .apply_upgrade_status(&execution, &spec_path, 1, &installed, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(scheduled.state, InstallPlanExecutionState::Scheduled);
    assert_eq!(
        scheduled.commit_point,
        InstallPlanCommitPoint::NodeConfigPublished
    );
    assert_eq!(test.read::<InstallRecord>(&record_path), installed);

    let mut status = AppUpgradeStatus {
        task_id: desired.deployment.task_id.clone(),
        phase: "preparing".into(),
        mode: AppUpgradeMode::Progressive,
        reason: "upgrade".into(),
        previous_deployment: Some(old_spec.deployment.clone()),
        target_deployment: desired.deployment.clone(),
        active_deployment: Some(old_spec.deployment.clone()),
        target_version: "2".into(),
        inherited_task: None,
        active_version: Some("1".into()),
        sources: vec![],
        targets: vec![],
        reused: vec![],
        progress: Value::Null,
        error: None,
        retained_bytes: 0,
    };
    let result = test
        .server
        .apply_upgrade_status(&scheduled, &spec_path, 2, &installed, Some(&status))
        .await
        .unwrap();
    assert_eq!(result, Some(scheduled.clone()));

    status.active_deployment = Some(desired.deployment.clone());
    status.phase = "failed".into();
    status.error = Some("lost activation response".into());
    assert!(test
        .server
        .apply_upgrade_status(&scheduled, &spec_path, 2, &installed, Some(&status),)
        .await
        .unwrap()
        .is_none());
    assert_eq!(test.read::<AppServiceSpec>(&spec_path), desired);

    status.active_deployment = Some(old_spec.deployment.clone());
    status.error = Some("schema validation failed".into());
    assert!(test
        .server
        .apply_upgrade_status(&scheduled, &spec_path, 1, &installed, Some(&status),)
        .await
        .is_err());
    assert_eq!(test.read::<AppServiceSpec>(&spec_path), desired);
    assert_eq!(test.read::<InstallRecord>(&record_path), installed);
    let failed = test
        .server
        .apply_upgrade_status(&scheduled, &spec_path, 2, &installed, Some(&status))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.state, InstallPlanExecutionState::Failed);
    assert!(!failed.error.unwrap().retryable);
    assert_eq!(test.read::<AppServiceSpec>(&spec_path), old_spec);
    assert_eq!(test.read::<InstallRecord>(&record_path), old_record);
    assert!(!test
        .db
        .lock()
        .unwrap()
        .values
        .contains_key(&execution.key.upgrade_snapshot_key()));
}
