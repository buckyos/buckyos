use super::*;
use crate::app_install_engine::*;
use async_trait::async_trait;
use buckyos_api::*;
use kRPC::{RPCContext, RPCErrors};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[path = "../../../test/install_plan_fixture.rs"]
mod fixture;

#[derive(Default)]
struct SchedulerState {
    record: Mutex<Option<InstallPlanExecutionRecord>>,
    unavailable: AtomicBool,
    lose_response: AtomicBool,
    retries: AtomicUsize,
    cancels: AtomicUsize,
}

struct TestScheduler(Arc<SchedulerState>);

fn transport_error() -> RPCErrors {
    RPCErrors::ReasonError("connection lost".into())
}

#[async_trait]
impl SchedulerHandler for TestScheduler {
    async fn handle_submit_install_plan(
        &self,
        plan: InstallPlan,
        _: RPCContext,
    ) -> kRPC::Result<InstallPlanExecutionRecord> {
        if self.0.unavailable.load(Ordering::SeqCst) {
            return Err(transport_error());
        }
        let mut current = self.0.record.lock().unwrap();
        let record = current
            .get_or_insert_with(|| {
                let mut record = InstallPlanExecutionRecord::new(plan);
                record.state = InstallPlanExecutionState::Completed;
                record.commit_point = InstallPlanCommitPoint::NodeConfigPublished;
                record
            })
            .clone();
        if self.0.lose_response.load(Ordering::SeqCst) {
            return Err(transport_error());
        }
        Ok(record)
    }
    async fn handle_get_install_plan_status(
        &self,
        _: InstallPlanExecutionKey,
        _: RPCContext,
    ) -> kRPC::Result<InstallPlanExecutionRecord> {
        if self.0.unavailable.load(Ordering::SeqCst) {
            return Err(transport_error());
        }
        self.0
            .record
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(transport_error)
    }
    async fn handle_retry_install_plan(
        &self,
        _: InstallPlanExecutionKey,
        _: RPCContext,
    ) -> kRPC::Result<InstallPlanExecutionRecord> {
        self.0.retries.fetch_add(1, Ordering::SeqCst);
        let mut current = self.0.record.lock().unwrap();
        let record = current.as_mut().unwrap();
        record.state = InstallPlanExecutionState::Completed;
        record.commit_point = InstallPlanCommitPoint::NodeConfigPublished;
        record.error = None;
        Ok(record.clone())
    }
    async fn handle_cancel_install_plan(
        &self,
        plan: InstallPlan,
        _: RPCContext,
    ) -> kRPC::Result<InstallPlanExecutionRecord> {
        self.0.cancels.fetch_add(1, Ordering::SeqCst);
        let mut current = self.0.record.lock().unwrap();
        if current
            .as_ref()
            .is_some_and(|record| record.commit_point.is_committed())
        {
            return Err(RPCErrors::ReasonError(
                "InstallPlan cannot be canceled after desired-state commit".into(),
            ));
        }
        let record = current.get_or_insert_with(|| InstallPlanExecutionRecord::new(plan));
        record.state = InstallPlanExecutionState::Canceled;
        Ok(record.clone())
    }
    async fn handle_run_thunk(
        &self,
        _: SchedulerRunThunkRequest,
        _: RPCContext,
    ) -> kRPC::Result<SchedulerRunThunkResponse> {
        unreachable!()
    }
    async fn handle_refresh_rbac(
        &self,
        _: RPCContext,
    ) -> kRPC::Result<SchedulerRefreshRbacResponse> {
        unreachable!()
    }
    async fn handle_mutate_shortcut(
        &self,
        _: SchedulerShortcutMutationPlan,
        _: RPCContext,
    ) -> kRPC::Result<SchedulerShortcutMutationRecord> {
        unreachable!()
    }
}

fn client(state: &Arc<SchedulerState>) -> SchedulerClient {
    SchedulerClient::new_in_process(Box::new(TestScheduler(state.clone())))
}

#[tokio::test]
async fn lost_submit_response_recovers_the_committed_execution() {
    let state = Arc::new(SchedulerState::default());
    state.lose_response.store(true, Ordering::SeqCst);
    let plan = fixture::plan();
    let record = reconcile_execution(&client(&state), &plan, InstallStage::Prepare, true)
        .await
        .unwrap();
    assert_eq!(record.state, InstallPlanExecutionState::Completed);
    assert_eq!(record.key, InstallPlanExecutionKey::from_plan(&plan));
    assert_eq!(state.retries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn retry_preserves_the_original_plan_before_and_after_commit() {
    for commit_point in [
        InstallPlanCommitPoint::Claimed,
        InstallPlanCommitPoint::DesiredStateCommitted,
    ] {
        let state = Arc::new(SchedulerState::default());
        let plan = fixture::plan();
        let mut record = InstallPlanExecutionRecord::new(plan.clone());
        record.state = InstallPlanExecutionState::Failed;
        record.commit_point = commit_point;
        record.error = Some(stage_error(
            InstallStage::Deploy,
            InstallErrorCode::ActivationFailed,
            true,
            "schedule failed",
        ));
        *state.record.lock().unwrap() = Some(record);
        let completed = reconcile_execution(&client(&state), &plan, InstallStage::Prepare, false)
            .await
            .unwrap();
        assert_eq!(completed.plan, plan);
        assert_eq!(completed.state, InstallPlanExecutionState::Completed);
        assert_eq!(state.retries.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn superseded_or_mismatched_execution_is_not_retried() {
    let plan = fixture::plan();
    for mismatched in [false, true] {
        let state = Arc::new(SchedulerState::default());
        let mut record = InstallPlanExecutionRecord::new(plan.clone());
        record.state = InstallPlanExecutionState::Failed;
        record.commit_point = InstallPlanCommitPoint::DesiredStateCommitted;
        record.error = Some(stage_error(
            InstallStage::Deploy,
            InstallErrorCode::PlanNotApplicable,
            false,
            "uninstalled",
        ));
        if mismatched {
            record.key.task_id = "other-task".into();
        }
        *state.record.lock().unwrap() = Some(record);
        let error = reconcile_execution(&client(&state), &plan, InstallStage::Prepare, false)
            .await
            .unwrap_err();
        assert!(!error.retryable);
        assert_eq!(state.retries.load(Ordering::SeqCst), 0);
    }
}

struct MemoryStore(Mutex<InstallTaskView>, AtomicBool);

impl MemoryStore {
    fn new() -> Arc<Self> {
        let plan = fixture::plan();
        let data = AppInstallTaskData {
            schema_version: APP_INSTALL_SCHEMA_VERSION,
            request: AppInstallTaskRequest {
                source: InstallSource::identifier(plan.app.did.to_string(), None),
                creator_user_id: "alice".into(),
                creator_app_id: "control-panel".into(),
                owner_user_id: "alice".into(),
                idempotency_key: "request-1".into(),
                submitted_plan: None,
                approved_plan_fingerprint: None,
                policy: InstallPolicy::Normal,
                options: None,
            },
            state: InstallTransactionState {
                stage: Some(InstallStage::Prepare),
                plan: Some(plan),
                completed_stages: vec![
                    InstallStage::Resolve,
                    InstallStage::Inspect,
                    InstallStage::Acquire,
                    InstallStage::Verify,
                ],
                ..Default::default()
            },
        };
        Arc::new(Self(
            Mutex::new(InstallTaskView {
                id: "install-1".into(),
                planning_task_id: "install-1".into(),
                parent_id: None,
                root_id: "install-1".into(),
                task_type: TASK_DATA_TYPE_APP_INSTALL.into(),
                status: InstallTaskStatus::Running,
                user_id: "alice".into(),
                app_id: "control-panel".into(),
                data: serde_json::to_value(data).unwrap(),
                phase: TaskPhase::Running,
                outcome: None,
                wait_reason: None,
                pending_control: None,
                display: None,
                updated_at: 1,
                retry_of: None,
            }),
            AtomicBool::new(false),
        ))
    }
}

#[async_trait]
impl InstallTaskStore for MemoryStore {
    async fn load(&self, _: &str) -> Result<InstallTaskView, InstallError> {
        Ok(self.0.lock().unwrap().clone())
    }
    async fn write_data(&self, _: &str, data: Value) -> Result<(), InstallError> {
        let mut view = self.0.lock().unwrap();
        assert!(!view.status.is_terminal());
        view.data = data;
        Ok(())
    }
    async fn set_status(
        &self,
        _: &str,
        status: InstallTaskStatus,
        _: Option<f32>,
        _: Option<String>,
    ) -> Result<(), InstallError> {
        let mut task = self.0.lock().unwrap();
        task.status = status;
        if status.is_terminal() {
            task.phase = TaskPhase::Terminal;
            task.outcome = Some(match status {
                InstallTaskStatus::Canceled => buckyos_api::TaskOutcome::Canceled,
                InstallTaskStatus::Completed => buckyos_api::TaskOutcome::Succeeded,
                _ => buckyos_api::TaskOutcome::Failed,
            });
            task.pending_control = None;
        }
        Ok(())
    }
    async fn request_cancel(&self, _: &str, user: &str, app: &str) -> Result<(), InstallError> {
        let mut view = self.0.lock().unwrap();
        if self.1.swap(false, Ordering::SeqCst) {
            view.status = InstallTaskStatus::Completed;
            view.phase = TaskPhase::Terminal;
            view.outcome = Some(buckyos_api::TaskOutcome::Succeeded);
            view.pending_control = None;
            return Ok(());
        }
        if view
            .pending_control
            .as_ref()
            .is_none_or(|request| request.action != buckyos_api::TaskControlAction::Cancel)
        {
            view.pending_control = Some(buckyos_api::TaskControlRequest {
                request_id: "cancel-1".into(),
                action: buckyos_api::TaskControlAction::Cancel,
                requested_by: buckyos_api::ActorRef::new(user, app),
                requested_at: 1,
            });
        }
        Ok(())
    }
    async fn reject_cancel(&self, _: &str, _: &str) -> Result<(), InstallError> {
        self.0.lock().unwrap().pending_control = None;
        Ok(())
    }
    async fn list_active(&self) -> Result<Vec<InstallTaskView>, InstallError> {
        Ok(vec![self.0.lock().unwrap().clone()])
    }
    async fn create_install_task(
        &self,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: Value,
        _: &str,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Result<String, InstallError> {
        unreachable!()
    }
}

struct RecoveryDriver {
    scheduler: Arc<SchedulerState>,
    released: AtomicUsize,
    mutations_released: AtomicUsize,
    cleanup_fails: AtomicBool,
    observe_store: Option<Arc<MemoryStore>>,
    prepare_gate: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    aborted: Mutex<Vec<String>>,
}

#[async_trait]
impl InstallStageDriver for RecoveryDriver {
    async fn resolve(
        &self,
        _: &InstallTaskView,
        _: &AppInstallTaskData,
    ) -> Result<ResolveOutcome, InstallError> {
        panic!("must preserve completed stages")
    }
    async fn inspect(
        &self,
        _: &InstallTaskView,
        _: &AppInstallTaskData,
    ) -> Result<Option<InstallInspection>, InstallError> {
        unreachable!()
    }
    async fn acquire(
        &self,
        _: &InstallTaskView,
        _: &AppInstallTaskData,
    ) -> Result<InstallPlanStatus, InstallError> {
        unreachable!()
    }
    async fn verify(
        &self,
        _: &InstallTaskView,
        _: &AppInstallTaskData,
    ) -> Result<VerificationReport, InstallError> {
        unreachable!()
    }
    async fn prepare(
        &self,
        _: &InstallTaskView,
        data: &AppInstallTaskData,
    ) -> Result<PreparedDeployment, InstallError> {
        if let Some((entered, resume)) = &self.prepare_gate {
            entered.notify_one();
            resume.notified().await;
        }
        let plan = data.state.plan.as_ref().unwrap();
        reconcile_execution(&client(&self.scheduler), plan, InstallStage::Prepare, true).await?;
        Ok(PreparedDeployment {
            app_instance_id: plan.app_instance_id.clone(),
            task_id: plan.task_id.clone(),
            plan_fingerprint: plan.plan_fingerprint.clone(),
            submitted_at: 1,
        })
    }
    async fn deploy(
        &self,
        _: &InstallTaskView,
        _: &AppInstallTaskData,
    ) -> Result<(), InstallError> {
        Ok(())
    }
    async fn activate(
        &self,
        _: &InstallTaskView,
        _: &AppInstallTaskData,
    ) -> Result<InstallTaskResult, InstallError> {
        Ok(InstallTaskResult {
            install_record_key: None,
            proof_id: None,
            instance_node_id: None,
            completed_at: Some(2),
            ..Default::default()
        })
    }
    async fn rollback_deploy(
        &self,
        _: &InstallTaskView,
        data: &AppInstallTaskData,
    ) -> Result<(), InstallError> {
        client(&self.scheduler)
            .cancel_install_plan(data.state.plan.clone().unwrap())
            .await
            .map_err(|error| {
                stage_error(
                    InstallStage::Prepare,
                    InstallErrorCode::Conflict,
                    !error
                        .to_string()
                        .contains("cannot be canceled after desired-state commit"),
                    error.to_string(),
                )
            })?;
        Ok(())
    }
    async fn release_staging(
        &self,
        _: &InstallTaskView,
        _: &AppInstallTaskData,
    ) -> Result<(), InstallError> {
        self.released.fetch_add(1, Ordering::SeqCst);
        if self.cleanup_fails.load(Ordering::SeqCst) {
            return Err(stage_error(
                InstallStage::Resolve,
                InstallErrorCode::Internal,
                true,
                "staging unavailable",
            ));
        }
        Ok(())
    }
    fn abort_running(&self, task_id: &str) {
        self.aborted.lock().unwrap().push(task_id.to_string());
    }
    async fn release_mutation(
        &self,
        _: &InstallTaskView,
        _: &AppInstallTaskData,
    ) -> Result<(), InstallError> {
        if let Some(store) = &self.observe_store {
            assert!(
                store.0.lock().unwrap().status.is_terminal(),
                "release must follow terminal acknowledgement"
            );
        }
        self.mutations_released.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn waiting_fixture(
    status: InstallTaskStatus,
    inspected: bool,
) -> (Arc<MemoryStore>, Arc<RecoveryDriver>) {
    let store = MemoryStore::new();
    {
        let mut view = store.0.lock().unwrap();
        let mut data: AppInstallTaskData = serde_json::from_value(view.data.clone()).unwrap();
        data.request.submitted_plan = data.state.plan.clone();
        data.state.stage = Some(if inspected {
            InstallStage::Acquire
        } else {
            InstallStage::Inspect
        });
        data.state.completed_stages = vec![InstallStage::Resolve];
        if !inspected {
            data.state.plan = None;
        }
        view.data = serde_json::to_value(data).unwrap();
        view.status = status;
        view.phase = TaskPhase::Waiting;
    }
    let driver = Arc::new(RecoveryDriver {
        scheduler: Arc::new(SchedulerState::default()),
        released: AtomicUsize::new(0),
        mutations_released: AtomicUsize::new(0),
        cleanup_fails: AtomicBool::new(false),
        observe_store: Some(store.clone()),
        prepare_gate: None,
        aborted: Mutex::new(Vec::new()),
    });
    (store, driver)
}

#[tokio::test]
async fn cancellation_cannot_report_a_completed_task_as_canceled() {
    for force in [false, true] {
        let (store, driver) = waiting_fixture(InstallTaskStatus::Paused, false);
        store.1.store(true, Ordering::SeqCst);
        let engine = InstallEngine::new(store.clone(), driver.clone());
        let error = engine
            .cancel("install-1", "alice", "desktop", false, force)
            .await
            .unwrap_err();
        assert_eq!(error.code, InstallErrorCode::Conflict);
        assert!(!error.retryable);
        assert_eq!(store.0.lock().unwrap().status, InstallTaskStatus::Completed);
        assert_eq!(driver.released.load(Ordering::SeqCst), 0);
        assert_eq!(driver.mutations_released.load(Ordering::SeqCst), 0);
    }
}

/// A cancellation stops what a stage still runs (a model App's weight download) before it settles the task.
#[tokio::test]
async fn cancellation_aborts_the_running_stage_work() {
    let (store, driver) = waiting_fixture(InstallTaskStatus::Paused, true);
    let engine = InstallEngine::new(store.clone(), driver.clone());
    engine.cancel("install-1", "alice", "desktop", false, false).await.unwrap();
    assert_eq!(store.0.lock().unwrap().status, InstallTaskStatus::Canceled);
    assert_eq!(*driver.aborted.lock().unwrap(), vec!["install-1".to_string()]);
}

#[tokio::test]
async fn persisted_cancel_is_consumed_after_waiting_runner_restart() {
    for status in [
        InstallTaskStatus::Paused,
        InstallTaskStatus::WaitingForApproval,
    ] {
        for inspected in [false, true] {
            let (store, driver) = waiting_fixture(status, inspected);
            store
                .request_cancel("install-1", "admin", "desktop")
                .await
                .unwrap();
            let restarted = Arc::new(InstallEngine::new(store.clone(), driver.clone()));
            crate::app_install_runner::InstallRunner::new(restarted).start();
            tokio::task::yield_now().await;
            let view = store.load("install-1").await.unwrap();
            assert_eq!(view.status, InstallTaskStatus::Canceled);
            assert!(view.pending_control.is_none());
            assert_eq!(driver.mutations_released.load(Ordering::SeqCst), 1);
            assert_eq!(driver.scheduler.cancels.load(Ordering::SeqCst), 0);
        }
    }
}

#[tokio::test]
async fn parked_tasks_without_cancel_are_not_executed() {
    for action in [
        None,
        Some(TaskControlAction::Pause),
        Some(TaskControlAction::Resume),
    ] {
        let (store, driver) = waiting_fixture(InstallTaskStatus::WaitingForApproval, true);
        if let Some(action) = action {
            store
                .request_cancel("install-1", "alice", "desktop")
                .await
                .unwrap();
            store
                .0
                .lock()
                .unwrap()
                .pending_control
                .as_mut()
                .unwrap()
                .action = action;
        }
        let engine = InstallEngine::new(store.clone(), driver.clone());
        assert_eq!(
            engine.run_task("install-1").await.unwrap(),
            RunOutcome::NotRun
        );
        assert_eq!(
            store.load("install-1").await.unwrap().status,
            InstallTaskStatus::WaitingForApproval
        );
        assert_eq!(driver.mutations_released.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn force_cancel_releases_mutation_when_staging_cleanup_fails() {
    let (store, driver) = waiting_fixture(InstallTaskStatus::Paused, false);
    driver.cleanup_fails.store(true, Ordering::SeqCst);
    let engine = InstallEngine::new(store.clone(), driver.clone());
    let outcome = engine
        .cancel("install-1", "alice", "desktop", false, true)
        .await
        .unwrap();
    assert!(outcome.cleanup_pending);
    let view = store.load("install-1").await.unwrap();
    assert_eq!(view.status, InstallTaskStatus::Canceled);
    let data: AppInstallTaskData = serde_json::from_value(view.data).unwrap();
    assert_eq!(
        crate::app_mutation::installation_target(&data),
        data.request
            .submitted_plan
            .as_ref()
            .map(|plan| &plan.app_instance_id)
    );
    assert_eq!(driver.mutations_released.load(Ordering::SeqCst), 1);
    driver.cleanup_fails.store(false, Ordering::SeqCst);
    assert!(
        !engine
            .cancel("install-1", "alice", "desktop", false, true)
            .await
            .unwrap()
            .cleanup_pending
    );
}

#[tokio::test]
async fn normal_cancel_cleanup_failure_reports_failed_and_unlocks() {
    let (store, driver) = waiting_fixture(InstallTaskStatus::Paused, false);
    driver.cleanup_fails.store(true, Ordering::SeqCst);
    let engine = InstallEngine::new(store.clone(), driver.clone());
    assert!(engine
        .cancel("install-1", "alice", "desktop", false, false)
        .await
        .is_err());
    assert_eq!(
        store.load("install-1").await.unwrap().status,
        InstallTaskStatus::Failed
    );
    assert_eq!(driver.mutations_released.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn confirm_and_retry_do_not_resume_a_task_with_pending_cancel() {
    let (store, driver) = waiting_fixture(InstallTaskStatus::WaitingForApproval, true);
    store
        .request_cancel("install-1", "alice", "desktop")
        .await
        .unwrap();
    let engine = InstallEngine::new(store.clone(), driver.clone());
    assert!(engine
        .confirm("install-1", "alice", false, "fingerprint", None)
        .await
        .is_err());
    store.0.lock().unwrap().status = InstallTaskStatus::Paused;
    assert!(engine
        .retry("install-1", "alice", false, "desktop", "retry-1")
        .await
        .is_err());
    engine.run_task("install-1").await.unwrap();
    assert_eq!(
        store.load("install-1").await.unwrap().status,
        InstallTaskStatus::Canceled
    );
}

#[tokio::test]
async fn force_cancel_requires_task_owner_or_admin() {
    let (store, driver) = waiting_fixture(InstallTaskStatus::Paused, false);
    let engine = InstallEngine::new(store.clone(), driver.clone());
    assert!(engine
        .cancel("install-1", "mallory", "desktop", false, true)
        .await
        .is_err());
    assert!(store
        .load("install-1")
        .await
        .unwrap()
        .pending_control
        .is_none());
    assert_eq!(driver.mutations_released.load(Ordering::SeqCst), 0);
    engine
        .cancel("install-1", "admin", "desktop", true, true)
        .await
        .unwrap();
    assert_eq!(
        store.load("install-1").await.unwrap().status,
        InstallTaskStatus::Canceled
    );
}

#[tokio::test]
async fn force_cancel_does_not_cross_scheduler_commit_boundary() {
    let store = MemoryStore::new();
    let mut record = InstallPlanExecutionRecord::new(fixture::plan());
    record.commit_point = InstallPlanCommitPoint::DesiredStateCommitted;
    let driver = Arc::new(RecoveryDriver {
        scheduler: Arc::new(SchedulerState {
            record: Mutex::new(Some(record)),
            ..Default::default()
        }),
        released: AtomicUsize::new(0),
        mutations_released: AtomicUsize::new(0),
        cleanup_fails: AtomicBool::new(false),
        observe_store: Some(store.clone()),
        prepare_gate: None,
        aborted: Mutex::new(Vec::new()),
    });
    let engine = InstallEngine::new(store.clone(), driver.clone());
    let error = engine
        .cancel("install-1", "alice", "desktop", false, true)
        .await
        .unwrap_err();
    assert!(!error.retryable);
    assert_eq!(
        store.load("install-1").await.unwrap().status,
        InstallTaskStatus::Running
    );
    assert!(store
        .load("install-1")
        .await
        .unwrap()
        .pending_control
        .is_none());
    assert_eq!(driver.mutations_released.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unavailable_scheduler_keeps_task_recoverable_across_runner_restart() {
    let scheduler = Arc::new(SchedulerState::default());
    scheduler.unavailable.store(true, Ordering::SeqCst);
    let driver = Arc::new(RecoveryDriver {
        scheduler: scheduler.clone(),
        released: AtomicUsize::new(0),
        mutations_released: AtomicUsize::new(0),
        cleanup_fails: AtomicBool::new(false),
        observe_store: None,
        prepare_gate: None,
        aborted: Mutex::new(Vec::new()),
    });
    let store = MemoryStore::new();
    let engine = InstallEngine::new(store.clone(), driver.clone());
    assert!(engine.run_task("install-1").await.unwrap_err().retryable);
    let failed = store.load("install-1").await.unwrap();
    assert_eq!(failed.status, InstallTaskStatus::Running);
    let data: AppInstallTaskData = serde_json::from_value(failed.data).unwrap();
    assert_eq!(data.state.stage, Some(InstallStage::Prepare));
    assert!(data.state.last_error.is_some());
    assert_eq!(driver.released.load(Ordering::SeqCst), 0);
    assert_eq!(
        engine
            .retry("install-1", "alice", false, "control-panel", "retry-1")
            .await
            .unwrap(),
        "install-1"
    );
    scheduler.unavailable.store(false, Ordering::SeqCst);
    let restarted = InstallEngine::new(store.clone(), driver.clone());
    assert_eq!(
        restarted.run_task("install-1").await.unwrap(),
        RunOutcome::Completed
    );
    assert_eq!(
        store.load("install-1").await.unwrap().status,
        InstallTaskStatus::Completed
    );
    assert_eq!(driver.released.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn prepare_cancellation_uses_scheduler_commit_point() {
    for committed in [false, true] {
        let scheduler = Arc::new(SchedulerState::default());
        let mut record = InstallPlanExecutionRecord::new(fixture::plan());
        record.commit_point = if committed {
            InstallPlanCommitPoint::DesiredStateCommitted
        } else {
            InstallPlanCommitPoint::Claimed
        };
        *scheduler.record.lock().unwrap() = Some(record);
        let driver = Arc::new(RecoveryDriver {
            scheduler: scheduler.clone(),
            released: AtomicUsize::new(0),
            mutations_released: AtomicUsize::new(0),
            cleanup_fails: AtomicBool::new(false),
            observe_store: None,
            prepare_gate: None,
            aborted: Mutex::new(Vec::new()),
        });
        let store = MemoryStore::new();
        let engine = InstallEngine::new(store.clone(), driver);
        let result = engine
            .cancel("install-1", "alice", "control-panel", false, false)
            .await;
        assert_eq!(result.is_err(), committed);
        assert_eq!(scheduler.cancels.load(Ordering::SeqCst), 1);
        assert_eq!(
            store.load("install-1").await.unwrap().status,
            if committed {
                InstallTaskStatus::Running
            } else {
                InstallTaskStatus::Canceled
            }
        );
    }
}

#[tokio::test]
async fn cancel_during_prepare_cannot_be_overwritten_by_late_runner() {
    let scheduler = Arc::new(SchedulerState::default());
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Notify::new());
    let driver = Arc::new(RecoveryDriver {
        scheduler: scheduler.clone(),
        released: AtomicUsize::new(0),
        mutations_released: AtomicUsize::new(0),
        cleanup_fails: AtomicBool::new(false),
        observe_store: None,
        prepare_gate: Some((entered.clone(), resume.clone())),
        aborted: Mutex::new(Vec::new()),
    });
    let store = MemoryStore::new();
    let engine = Arc::new(InstallEngine::new(store.clone(), driver));
    let runner = engine.clone();
    let running = tokio::spawn(async move { runner.run_task("install-1").await });
    entered.notified().await;
    engine
        .cancel("install-1", "alice", "control-panel", false, false)
        .await
        .unwrap();
    resume.notify_one();
    assert_eq!(
        running.await.unwrap().unwrap_err().code,
        InstallErrorCode::Canceled
    );
    assert_eq!(
        store.load("install-1").await.unwrap().status,
        InstallTaskStatus::Canceled
    );
    assert_eq!(
        scheduler.record.lock().unwrap().as_ref().unwrap().state,
        InstallPlanExecutionState::Canceled
    );
}

#[test]
fn confirmed_commit_stops_offering_cancellation() {
    let store = MemoryStore::new();
    let view = store.0.lock().unwrap().clone();
    let mut data: AppInstallTaskData = serde_json::from_value(view.data).unwrap();
    for committed in [false, true] {
        if committed {
            data.state.mark_stage_completed(InstallStage::Prepare);
        }
        let snapshot = build_install_status_snapshot(
            "install-1".into(),
            TaskPhase::Running,
            None,
            None,
            "alice",
            &data.request.source,
            data.request.policy,
            &data.state,
            None,
            1,
            Default::default(),
        );
        assert_eq!(
            snapshot
                .available_actions
                .contains(&InstallUserAction::Cancel),
            !committed
        );
        assert_eq!(
            snapshot.commit_point,
            committed.then_some(buckyos_api::InstallPlanCommitPoint::DesiredStateCommitted)
        );
        assert!(!snapshot.available_actions.contains(&InstallUserAction::Retry));
    }
}

fn migration_plan() -> InstallPlan {
    let mut plan = fixture::plan();
    let source = AppRdbCopy {
        name: "library".into(),
        partition: RdbPartition::UserData,
        version: 1,
        copy_id: "a".repeat(64),
    };
    plan.service_spec_config.rdb_upgrade = Some(AppUpgradePlan {
        schema_version: 1,
        declaration: None,
        previous_deployment: None,
        previous_version: Some("1.0.0".into()),
        inherited_task: Some(AppUpgradeHandover {
            task_id: "old-task".into(),
            progress: serde_json::json!({"done": 400}),
            steps: vec![],
        }),
        target_version: "2.0.0".into(),
        reason: "upgrade".into(),
        resources: vec![AppUpgradeResourcePlan {
            name: source.name.clone(),
            partition: source.partition,
            target: 2,
            current: Some(source.clone()),
            sources: vec![source],
            steps: vec![AppRdbStep {
                id: "split".into(),
                from: 1,
                to: 2,
                digest: format!("sha256:{}", "b".repeat(64)),
            }],
            legacy_connection: None,
        }],
        required_bytes: 100,
        available_bytes: 200,
    });
    plan.plan_fingerprint = plan.expected_fingerprint();
    plan
}

#[test]
fn rdb_preflight_checks_the_selected_script_and_the_previous_worker() {
    let root = std::env::temp_dir().join(format!("rdb-inspect-{}", std::process::id()));
    let mut plan = fixture::plan();
    let script = plan.app_doc.pkg_list.web.clone().unwrap();
    let selected = SelectedPackage {
        sub_pkg_name: "script".into(),
        pkg_id: script.get_pkg_id_with_objid().unwrap(),
        package_meta_id: script.pkg_objid.clone(),
        docker_image_name: None,
        docker_image_digest: None,
        required: true,
    };
    plan.app_doc.schema_version = 2;
    plan.app_doc.app_type = AppType::AppService;
    plan.app_doc.selector_type = SelectorType::Single;
    plan.app_doc.pkg_list.script = Some(script.clone());
    plan.app_doc.pkg_list.amd64_docker_image = Some(script);
    let instance = RdbInstanceDecl {
        backend: RdbBackend::Sqlite,
        version: None,
        schema: None,
        connection: None,
        partitions: None,
    };
    plan.service_spec_config
        .rdb_instances
        .insert("library".into(), instance.to_config());
    plan.app_doc
        .service_config_tips
        .rdb_instances
        .insert("library".into(), instance);
    plan.app_doc.service_config_tips.rdb_upgrade = Some(AppRdbUpgrade {
        mode: AppUpgradeMode::Offline,
        resources: vec![AppRdbUpgradeResource {
            name: "library".into(),
            partition: RdbPartition::UserData,
            target: 1,
            readable: vec![1],
            steps: vec![],
        }],
    });
    assert!(plan.inspect_rdb_upgrade(&root, None).is_err());
    plan.selected_packages.push(selected.clone());
    for extra in ["script", "agent", "amd64_docker_image"] {
        plan.selected_packages.push(SelectedPackage {
            sub_pkg_name: extra.into(),
            ..selected.clone()
        });
        assert!(plan.inspect_rdb_upgrade(&root, None).is_err());
        plan.selected_packages.pop();
    }
    plan.selected_packages.push(SelectedPackage {
        sub_pkg_name: "web".into(),
        ..selected.clone()
    });
    plan.selected_packages[1].docker_image_name = Some("other".into());
    assert!(plan.inspect_rdb_upgrade(&root, None).is_err());
    plan.selected_packages[1].docker_image_name = None;
    assert!(plan.inspect_rdb_upgrade(&root, None).unwrap().is_some());
    let (old, _) = fixture::installation(&fixture::plan(), 1);
    let error = plan.inspect_rdb_upgrade(&root, Some(&old)).unwrap_err();
    assert!(error.contains("Previous application data"), "{error}");
    assert!(!root.exists());
}

#[test]
fn rdb_approval_binds_physical_copies_and_steps_while_writes_change_the_estimate() {
    let approved = migration_plan();
    let mut growing = approved.clone();
    let upgrade = growing.service_spec_config.rdb_upgrade.as_mut().unwrap();
    upgrade.available_bytes -= 10;
    upgrade.required_bytes += 10;
    upgrade.inherited_task.as_mut().unwrap().progress = serde_json::json!({"done": 401});
    approved.verify_rdb_upgrade(Some(upgrade)).unwrap();
    assert!(growing.fingerprint_is_valid());
    assert!(approved.same_execution(&growing));
    growing.install_params.auto_start = !growing.install_params.auto_start;
    assert_eq!(approved.plan_fingerprint, growing.plan_fingerprint);
    assert!(!approved.same_execution(&growing));
    assert!(approved.verify_rdb_upgrade(None).is_err());
    for change_copy in [true, false] {
        let mut changed = approved.clone();
        let current = changed.service_spec_config.rdb_upgrade.as_mut().unwrap();
        if change_copy {
            current.resources[0].sources[0].copy_id = "c".repeat(64);
        } else {
            current.resources[0].steps[0].digest = format!("sha256:{}", "d".repeat(64));
        }
        assert!(approved.verify_rdb_upgrade(Some(current)).is_err());
        assert!(!changed.fingerprint_is_valid());
        assert!(!approved.same_execution(&changed));
    }
}

#[tokio::test]
async fn rdb_node_config_publication_waits_for_activation_without_resubmitting() {
    let scheduler = Arc::new(SchedulerState::default());
    let plan = migration_plan();
    let mut record = InstallPlanExecutionRecord::new(plan.clone());
    record.state = InstallPlanExecutionState::Scheduled;
    record.commit_point = InstallPlanCommitPoint::NodeConfigPublished;
    *scheduler.record.lock().unwrap() = Some(record.clone());
    for stage in [
        InstallStage::Prepare,
        InstallStage::Deploy,
        InstallStage::Activate,
    ] {
        assert_eq!(
            reconcile_execution(&client(&scheduler), &plan, stage, false)
                .await
                .unwrap(),
            record
        );
    }
    assert_eq!(scheduler.retries.load(Ordering::SeqCst), 0);
    record.state = InstallPlanExecutionState::Failed;
    record.error = Some(stage_error(
        InstallStage::Deploy,
        InstallErrorCode::ActivationFailed,
        false,
        "migration verification failed",
    ));
    *scheduler.record.lock().unwrap() = Some(record);
    let error = reconcile_execution(&client(&scheduler), &plan, InstallStage::Activate, false)
        .await
        .unwrap_err();
    assert!(!error.retryable);
    assert_eq!(error.code, InstallErrorCode::ActivationFailed);
    assert_eq!(scheduler.retries.load(Ordering::SeqCst), 0);
}
