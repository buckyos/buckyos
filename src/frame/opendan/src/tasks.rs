//! Turns in TaskMgr: every Turn of a hosted session is a task the agent
//! runs itself (`opendan.agent_turn/v1`), sub sessions hang under the Turn
//! that created them, and a cancel requested in TaskMgr becomes a `stop` of
//! the session.
//!
//! The session is the only writer of a task's state; TaskMgr is never asked
//! what a session does. The stop itself always goes through the session
//! control protocol: the task tree only says which sessions it reaches.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use buckyos_api::{
    AckControlReq, ControlAvailability, CreateTaskExecutor, CreateTaskReq, GrantTaskAccessReq,
    RequestControlReq, RunnerWriteEnvelope, Task, TaskAclGrantSpec, TaskAction, TaskControlAction,
    TaskControlProfile, TaskDataScope, UpdateControlProfileReq,
    TaskExecutor, TaskGrantScope, TaskGrantSubject, TaskManagerClient, TaskOutcome, TaskPhase,
    TaskWaitReason, TaskWaitReasonKind, OPENDAN_AGENT_TURN_TASK_SCHEMA_ID,
};
use agent_tool::xllm::XllmDeps;
use agent_tool::{ZoneTaskMgrBackend, ZoneTaskResolver};
use libopendan::host::Supervisor;
use libopendan::protocol::*;
use libopendan::runner::{TurnTaskEnd, TurnTaskOpen, TurnTaskSink, TurnTaskStatus};
use libopendan::state::AgentStateClient;
use libopendan::{OpenDanError, SessionDir};
use serde_json::{json, Value};

/// A task as far as the Loader looks at it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskView {
    pub task_id: String,
    pub terminal: bool,
    pub canceled: bool,
    /// A cancel was requested and waits for the runner.
    pub cancel_requested: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewTask {
    pub name: String,
    pub input: Value,
    pub parent_id: Option<String>,
    pub idempotency_key: String,
    /// User granted read and control on the task and its subtree (the
    /// agent's owner).
    pub grant_user: Option<String>,
}

/// What the Loader needs from TaskMgr.
#[async_trait]
pub trait TaskService: Send + Sync {
    /// Idempotent for the same `idempotency_key`.
    async fn create(&self, task: NewTask) -> Result<TaskView, String>;
    async fn get(&self, task_id: &str) -> Result<TaskView, String>;
    /// Running, with `message` / `progress` as the display snapshot.
    async fn running(&self, task_id: &str, message: &str, progress: Value) -> Result<(), String>;
    async fn waiting(&self, task_id: &str, reason: TaskWaitReason) -> Result<(), String>;
    async fn complete(&self, task_id: &str, result: Value) -> Result<(), String>;
    async fn fail(&self, task_id: &str, code: &str, message: &str, detail: Option<Value>)
        -> Result<(), String>;
    /// Close as canceled: acknowledge the pending cancel, or request one
    /// first when the stop did not come from TaskMgr.
    async fn canceled(&self, task_id: &str) -> Result<(), String>;
    /// The session is paused: the task is `Paused`, `message` says why.
    async fn paused(&self, _task_id: &str, _message: &str) -> Result<(), String> {
        Ok(())
    }
    /// The session is not paused (any more): a `Paused` task runs again.
    async fn resumed(&self, _task_id: &str) -> Result<(), String> {
        Ok(())
    }
}

/// TaskMgr of the zone this process runs in. The client is taken from the
/// runtime for every call: the process's session token is renewed.
pub struct ZoneTaskService;

impl ZoneTaskService {
    /// The session did what `action` asks: the pending request for it is
    /// acknowledged, or one is recorded first when the session moved by
    /// itself.
    async fn applied(client: &TaskManagerClient, task_id: &str, action: TaskControlAction) -> Result<(), String> {
        let mut task = client.get_task(task_id).await.map_err(|e| e.to_string())?;
        if task.pending_control.is_none() {
            client
                .request_control(RequestControlReq {
                    task_id: task_id.to_string(),
                    action,
                    request_id: format!("session-{}:{task_id}:{}", action.to_string().to_lowercase(), libopendan::now_ms()),
                    recursive: false,
                    expected_revision: None,
                })
                .await
                .map_err(|e| e.to_string())?;
            task = client.get_task(task_id).await.map_err(|e| e.to_string())?;
        }
        let Some(pending) = task.pending_control.clone() else {
            return Err(format!("task {task_id} has no pending {action} to acknowledge"));
        };
        if pending.action != action {
            return Err(format!("task {task_id} waits for {} while its session did {action}", pending.action));
        }
        client
            .ack_control(AckControlReq {
                envelope: envelope(&task),
                request_id: pending.request_id,
                applied: true,
                reject_reason: None,
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn client() -> Result<TaskManagerClient, String> {
        buckyos_api::get_buckyos_api_runtime()
            .map_err(|e| e.to_string())?
            .get_task_mgr_client()
            .await
            .map_err(|e| e.to_string())
    }
}

/// The display message a task ends with: the activity reported last
/// ("running shell") says nothing about a finished task.
async fn last_message(client: &TaskManagerClient, task_id: &str, message: &str) {
    if let Err(e) = client
        .runner_progress(task_id, None, Some(message.to_string()))
        .await
    {
        log::debug!("task {task_id}: closing message not written: {e}");
    }
}

fn view(task: &Task) -> TaskView {
    TaskView {
        task_id: task.task_id.clone(),
        terminal: task.phase.is_terminal(),
        canceled: task.outcome == Some(TaskOutcome::Canceled),
        cancel_requested: task
            .pending_control
            .as_ref()
            .is_some_and(|c| c.action == TaskControlAction::Cancel),
    }
}

fn envelope(task: &Task) -> RunnerWriteEnvelope {
    RunnerWriteEnvelope {
        task_id: task.task_id.clone(),
        app_instance_id: match &task.executor {
            TaskExecutor::App {
                app_instance_id, ..
            } => app_instance_id.clone(),
            _ => None,
        },
        runner_epoch: task.runner_epoch,
        expected_revision: task.revision,
    }
}

#[async_trait]
impl TaskService for ZoneTaskService {
    async fn create(&self, new: NewTask) -> Result<TaskView, String> {
        let client = Self::client().await?;
        let task = client
            .create_task(CreateTaskReq {
                name: new.name,
                schema_id: OPENDAN_AGENT_TURN_TASK_SCHEMA_ID.to_string(),
                schema_version: None,
                input: new.input,
                executor: CreateTaskExecutor::SelfApp {
                    app_instance_id: None,
                },
                parent_id: new.parent_id.clone(),
                child_control_policy: None,
                policy_preset: None,
                permission_boundary: false,
                storage_domain: None,
                idempotency_key: new.idempotency_key,
                retry_of: None,
                supersedes: None,
                message: None,
            })
            .await
            .map_err(|e| e.to_string())?;
        // The owner reads and controls the whole tree through the grant on
        // its root. A task found again (already started) has it.
        if let (Some(user_id), None, TaskPhase::Accepted) =
            (new.grant_user, &new.parent_id, task.phase)
        {
            let granted = client
                .grant_task_access(GrantTaskAccessReq {
                    task_id: task.task_id.clone(),
                    grant: TaskAclGrantSpec {
                        subject: TaskGrantSubject::User { user_id },
                        actions: vec![
                            TaskAction::ReadMeta,
                            TaskAction::ReadInput,
                            TaskAction::ReadResult,
                            TaskAction::Control,
                        ],
                        scope: TaskGrantScope::Subtree,
                        data_scope: TaskDataScope::Full,
                    },
                    expected_revision: task.revision,
                })
                .await;
            if let Err(e) = granted {
                log::warn!("task {}: owner grant failed: {e}", task.task_id);
            }
        }
        Ok(view(&task))
    }

    async fn get(&self, task_id: &str) -> Result<TaskView, String> {
        let task = Self::client()
            .await?
            .get_task(task_id)
            .await
            .map_err(|e| e.to_string())?;
        Ok(view(&task))
    }

    async fn running(&self, task_id: &str, message: &str, progress: Value) -> Result<(), String> {
        let client = Self::client().await?;
        client.runner_start(task_id).await.map_err(|e| e.to_string())?;
        client
            .runner_progress(task_id, Some(progress), Some(message.to_string()))
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn waiting(&self, task_id: &str, reason: TaskWaitReason) -> Result<(), String> {
        let client = Self::client().await?;
        if let Some(message) = reason.message.clone() {
            client
                .runner_progress(task_id, None, Some(message))
                .await
                .map_err(|e| e.to_string())?;
        }
        client
            .runner_wait(task_id, reason)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn complete(&self, task_id: &str, result: Value) -> Result<(), String> {
        let client = Self::client().await?;
        client.runner_start(task_id).await.map_err(|e| e.to_string())?;
        last_message(&client, task_id, "").await;
        client
            .runner_complete(task_id, result)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn fail(
        &self,
        task_id: &str,
        code: &str,
        message: &str,
        detail: Option<Value>,
    ) -> Result<(), String> {
        let client = Self::client().await?;
        last_message(&client, task_id, message).await;
        let task = client.runner_fail(task_id, code, message, detail).await.map_err(|e| e.to_string())?;
        if let Some(req) = buckyos_api::turn_notice(&task, &task.creator.user_id) {
            buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())?
                .get_msg_center_client().await.map_err(|e| e.to_string())?
                .notify_send(req).await.map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    async fn canceled(&self, task_id: &str) -> Result<(), String> {
        let client = Self::client().await?;
        let mut task = client.get_task(task_id).await.map_err(|e| e.to_string())?;
        if task.phase.is_terminal() {
            return Ok(());
        }
        last_message(&client, task_id, "").await;
        task = client.get_task(task_id).await.map_err(|e| e.to_string())?;
        if task.pending_control.is_none() {
            client
                .request_control(RequestControlReq {
                    task_id: task_id.to_string(),
                    action: TaskControlAction::Cancel,
                    request_id: format!("session-stop:{task_id}"),
                    recursive: false,
                    expected_revision: None,
                })
                .await
                .map_err(|e| e.to_string())?;
            task = client.get_task(task_id).await.map_err(|e| e.to_string())?;
        }
        let Some(pending) = task.pending_control.clone() else {
            return Err(format!("task {task_id} has no pending cancel to acknowledge"));
        };
        if pending.action != TaskControlAction::Cancel {
            return Err(format!(
                "task {task_id} waits for {} while its session stopped",
                pending.action
            ));
        }
        client
            .ack_control(AckControlReq {
                envelope: envelope(&task),
                request_id: pending.request_id,
                applied: true,
                reject_reason: None,
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn paused(&self, task_id: &str, message: &str) -> Result<(), String> {
        Self::pause(task_id, message).await
    }

    async fn resumed(&self, task_id: &str) -> Result<(), String> {
        Self::resume(task_id).await
    }
}

impl ZoneTaskService {
    async fn pause(task_id: &str, message: &str) -> Result<(), String> {
        let client = Self::client().await?;
        let task = client.get_task(task_id).await.map_err(|e| e.to_string())?;
        if task.phase.is_terminal() {
            return Ok(());
        }
        client
            .runner_progress(task_id, None, Some(message.to_string()))
            .await
            .map_err(|e| e.to_string())?;
        if task.phase == TaskPhase::Paused {
            return Ok(());
        }
        if task.control_profile.pause != ControlAvailability::Available {
            let task = client.get_task(task_id).await.map_err(|e| e.to_string())?;
            client
                .update_control_profile(UpdateControlProfileReq {
                    envelope: envelope(&task),
                    profile: TaskControlProfile {
                        pause: ControlAvailability::Available,
                        resume: ControlAvailability::Available,
                        cancel: task.control_profile.cancel.clone(),
                        updated_at: 0,
                    },
                })
                .await
                .map_err(|e| e.to_string())?;
        }
        Self::applied(&client, task_id, TaskControlAction::Pause).await
    }

    async fn resume(task_id: &str) -> Result<(), String> {
        let client = Self::client().await?;
        let task = client.get_task(task_id).await.map_err(|e| e.to_string())?;
        if task.phase != TaskPhase::Paused {
            return Ok(());
        }
        Self::applied(&client, task_id, TaskControlAction::Resume).await
    }
}

/// xllm deps of a zone host: `shell` commands that outlive their wait stay
/// tasks of this process (`local:`, handed to the OS when the Loader
/// ends); tasks a krpc tool started in the zone's TaskMgr (`t-`, e.g.
/// `ask_user`) are read from TaskMgr. `read` reads object URLs through the
/// Zone's Providers with the agent's session.
pub fn zone_xllm_deps() -> XllmDeps {
    let mut deps = XllmDeps::default();
    deps.buckyos_tasks = Some(ZoneTaskResolver::new(Arc::new(ZoneTaskMgrBackend)));
    deps.node_executor = agent_tool::runtime::node::SocksNodeConnector::from_buckyos_runtime()
        .map(|c| c as Arc<dyn agent_tool::runtime::node::NodeExecutorConnector>);
    deps.url_reader = Some(Arc::new(agent_did_object_lib::ObjectUrlReader::builtin()));
    deps
}

/// User part of an app principal (`app:<app>@<user>`).
pub fn owner_of(who: &str) -> Option<String> {
    who.rsplit_once('@')
        .map(|(_, user)| user.to_string())
        .filter(|u| !u.is_empty())
}

/// Turns of hosted sessions → TaskMgr.
pub struct TurnTasks {
    pub tasks: Arc<dyn TaskService>,
    /// Granted read and control on every root task.
    pub owner: Option<String>,
}

/// Why a waiting Turn waits, in TaskMgr's terms, from what the session
/// follows.
fn wait_reason(status: &TurnTaskStatus) -> TaskWaitReason {
    let (kind, code) = if !status.children.is_empty() {
        (TaskWaitReasonKind::ChildTask, "sub_sessions")
    } else if !status.tasks.is_empty() {
        (TaskWaitReasonKind::Dependency, "tool")
    } else if status.needs_input {
        (TaskWaitReasonKind::Other, "input")
    } else {
        (TaskWaitReasonKind::External, "event")
    };
    TaskWaitReason {
        kind,
        code: Some(code.to_string()),
        // The task the Turn waits for (a question's human task included).
        related_task_id: status
            .tasks
            .first()
            .filter(|_| status.children.is_empty())
            .cloned(),
        message: Some(status.message.clone()),
    }
}

#[async_trait]
impl TurnTaskSink for TurnTasks {
    async fn open(&self, turn: &TurnTaskOpen) -> Result<String, String> {
        let task = self
            .tasks
            .create(NewTask {
                name: turn.title.clone(),
                // Nothing here may change between two calls for the same
                // Turn: a replay must match the frozen input.
                input: json!({
                    "agent_did": turn.agent_did,
                    "session_id": turn.session_id,
                    "session_kind": turn.kind,
                    "turn": turn.turn,
                    "inputs": turn.inputs,
                    "input_keys": turn.input_keys,
                }),
                parent_id: turn.parent_task.clone(),
                idempotency_key: format!(
                    "agent_turn:{}:{}:{}",
                    turn.agent_did, turn.session_id, turn.turn
                ),
                grant_user: self.owner.clone(),
            })
            .await?;
        Ok(task.task_id)
    }

    async fn update(&self, task_id: &str, status: &TurnTaskStatus) -> Result<(), String> {
        if status.paused.is_some() {
            return self.tasks.paused(task_id, &status.message).await;
        }
        self.tasks.resumed(task_id).await?;
        match status.run_state {
            RunState::Waiting => self.tasks.waiting(task_id, wait_reason(status)).await,
            _ => {
                self.tasks
                    .running(
                        task_id,
                        &status.message,
                        json!({ "behavior": status.behavior, "tool": status.tool }),
                    )
                    .await
            }
        }
    }

    async fn close(&self, task_id: &str, end: &TurnTaskEnd) -> Result<(), String> {
        match end.status {
            TurnStatus::Completed => {
                self.tasks
                    .complete(task_id, json!({ "summary": end.summary }))
                    .await
            }
            TurnStatus::Stopped => self.tasks.canceled(task_id).await,
            TurnStatus::Failed | TurnStatus::BudgetExhausted => {
                let quota = end
                    .error
                    .as_ref()
                    .and_then(|e| e.get("kind"))
                    .and_then(Value::as_str)
                    == Some(libopendan::runner::AI_QUOTA_ERROR_KIND);
                let code = match end.status {
                    TurnStatus::Failed if quota => libopendan::runner::AI_QUOTA_ERROR_KIND,
                    TurnStatus::Failed => "turn_failed",
                    _ => "budget_exhausted",
                };
                let message = end
                    .error
                    .as_ref()
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .or(end.summary.as_deref())
                    .unwrap_or(code);
                self.tasks
                    .fail(task_id, code, message, end.error.clone())
                    .await
            }
        }
    }
}

/// A cancel requested in TaskMgr for the task of an open Turn stops the
/// session that runs it. Polling carries the work; the sessions' own stop
/// propagation reaches their sub sessions.
pub struct CancelBridge {
    pub tasks: Arc<dyn TaskService>,
    pub agent: Arc<dyn AgentStateClient>,
    pub supervisor: Arc<Supervisor>,
    pub who: String,
}

impl CancelBridge {
    /// One look at every unfinished session this process drives.
    pub async fn scan(&self) -> Result<(), String> {
        let entries = self
            .agent
            .sessions()
            .query(&RegistryQuery {
                driver: Some(self.who.clone()),
                not_finished_or_pending: Some(true),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        for e in entries {
            if e.status.run_state == RunState::Finished {
                continue;
            }
            let Some(task_id) = SessionDir::open(&e.location)
                .and_then(|sd| sd.state())
                .ok()
                .filter(|s| !s.stop_requested)
                .and_then(|s| s.open_turn_task().map(|t| t.task_id.clone()))
            else {
                continue;
            };
            let task = match self.tasks.get(&task_id).await {
                Ok(t) => t,
                Err(err) => {
                    log::debug!("task bridge: task {task_id} of {}: {err}", e.session_id);
                    continue;
                }
            };
            if !(task.cancel_requested || task.canceled) {
                continue;
            }
            let input = PostedInput::control(
                &self.who,
                format!("stop:task:{task_id}"),
                ControlCommand::Stop {
                    reason: Some(format!("task {task_id} was canceled")),
                    // The task is one Turn. In a conversation or a Goal
                    // Session canceling it stops that message / Activation;
                    // a Work's task is the work itself.
                    scope: if e.kind == SessionKind::Work {
                        StopScope::Session
                    } else {
                        StopScope::Turn
                    },
                },
            );
            match self.agent.sessions().post_input(&e.session_id, &input).await {
                Ok(_) => {
                    log::info!("task bridge: task {task_id} canceled, stopping {}", e.session_id);
                    let _ = self.supervisor.ensure_task(&e.session_id, "task canceled").await;
                }
                // Recreated by its driver; the next scan posts again.
                Err(err @ OpenDanError::QueueMissing { .. }) => {
                    log::warn!("task bridge: cannot stop {} yet: {err}", e.session_id);
                    let _ = self.supervisor.ensure_task(&e.session_id, "input queue missing").await;
                }
                // A session without a queue is stopped with its parent.
                Err(err) => log::warn!("task bridge: cannot stop {}: {err}", e.session_id),
            }
        }
        Ok(())
    }

    pub async fn run(self: Arc<Self>, poll: Duration) {
        loop {
            if let Err(e) = self.scan().await {
                log::warn!("task bridge: {e}");
            }
            tokio::time::sleep(poll).await;
        }
    }
}
