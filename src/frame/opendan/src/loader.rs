//! Start-up and shutdown of the Loader: AgentRoot identity → AgentRoot sync
//! from the deployed template package → the instance role (its name and the
//! owner's supplement, followed while running) →
//! `agent.toml` → Agent State (file implementation, registered for the
//! process) → HTTP (kRPC + WebUI) → Supervisor → modules → runtime info.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_tool::xllm::XllmDeps;
use anyhow::{anyhow, Context, Result};
use buckyos_api::{agent_short_name, AgentId, AgentRuntimeInfo, AgentSettings, KEventClient};
use buckyos_http_server::{DirHandlerOptions, Runner};
use libopendan::bridge::{EventBridge, KEventBridge, TimerBridge};
use libopendan::channel::{KmsgChannels, Waker};
use libopendan::host::goals::{GoalHost, GoalHostOptions};
use libopendan::host::{HostDeps, Supervisor};
use libopendan::protocol::{builtin_runtimes, private_layout_missing, PrivateRuntimeInfo};
use libopendan::runner::{BehaviorAssembler, DefaultAssembler, ObjectStore, OutboundSink, RunnerOptions};
use libopendan::state::{
    register_in_process, unregister_in_process, AgentStateClient, FsAgentStateClient, WithNotify,
};
use name_lib::DID;
use ndn_lib::ObjId;

use crate::browser::{BrowserDeps, BrowserModule};
use crate::config::AgentConfig;
use crate::home::Home;
use crate::records::{self, AgentRecords};
use crate::rootfs::{self, RootIdentity};
use crate::service::{Access, LoaderInfo, ModuleStatus, StateService, SERVICE_PATH, WEB_API_PATH};
use crate::tasks::{owner_of, CancelBridge, TaskService, TurnTasks};
use crate::ui::{MailService, MsgCenterSink, OutboundTexts, SpeechService, UiModule};

/// The AgentSpec this process hosts the agent of.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecRef {
    pub agent_doc_object_id: ObjId,
    pub generation: u64,
}

/// Everything the Loader takes from its surroundings.
pub struct LoaderEnv {
    /// Driving identity of every session this process hosts: the app
    /// principal of the agent's runtime app (not the agent DID).
    pub who: String,
    pub agent_did: String,
    /// Name of the agent in kevent / kmsg names (default: from the DID).
    pub agent_id: Option<String>,
    /// The agent's owner (`AgentSpec.agent_doc.owner`): the only sender
    /// whose messages reach a session. `None`: messages reach none.
    pub owner_did: Option<DID>,
    /// `None` outside a zone: no AgentDocument the AgentRoot is bound to
    /// and no runtime info to write.
    pub spec: Option<SpecRef>,
    /// Read once at start-up; the group settings are read again while running.
    pub settings: AgentSettings,
    /// `settings`, `profile` and `info` outside the AgentRoot.
    pub records: Arc<dyn AgentRecords>,
    pub agent_root: PathBuf,
    pub package_root: Option<PathBuf>,
    /// The template's `agent_skills` sub package (`cmd_skills/`,
    /// `goal_skills/`, `tools/`), synced like the package itself.
    pub skills_package_root: Option<PathBuf>,
    /// Version of the package at `package_root` (the agent's template).
    pub package_version: Option<String>,
    pub channels: Arc<KmsgChannels>,
    pub waker: Arc<dyn Waker>,
    pub kevent: Option<Arc<KEventClient>>,
    /// `None`: no msg-center (development host); ui rules stay idle.
    pub mail: Option<Arc<dyn MailService>>,
    /// `None`: no speech recognition; a voice note reaches its session as
    /// a recording, without what is said in it.
    pub speech: Option<Arc<dyn SpeechService>>,
    /// `None`: no TaskMgr (development host); Turns get no task.
    pub tasks: Option<Arc<dyn TaskService>>,
    /// `None`: no NamedStore (development host); report artifacts stay
    /// files and replies attach no local file.
    pub objects: Option<Arc<dyn ObjectStore>>,
    /// The owner's notification service (msg-center; files with `--dev`).
    /// `None`: a Work cannot ask, `agent-session notify` is not available.
    pub notify: Option<Arc<dyn libopendan::notify::NotifyHost>>,
    /// Where a finished user task is shared as the agent's own post (the
    /// agent's HomeStation; files with `--dev`). `None`: nothing is shared.
    pub share: Option<Arc<dyn libopendan::share::ShareHost>>,
    pub access: Access,
    pub port: u16,
    pub web_dir: Option<PathBuf>,
    pub xllm: XllmDeps,
    /// The `xagent` executable, wrapped as `agent-session` in every session.
    pub session_cli: Option<PathBuf>,
    /// Further commands every session gets (`llm_understand_media` →
    /// `agent_tool llm_understand_media`).
    pub session_helpers: Vec<libopendan::runtime::bin_overlay::SessionHelper>,
    /// Where the window of a run's model is looked up (the zone's AICC;
    /// `None` with `--dev`: the session's `context_window` or the default).
    pub context_windows: Option<Arc<dyn libopendan::runner::ContextWindowSource>>,
    pub options: RunnerOptions,
}

pub struct Loader {
    pub agent: Arc<dyn AgentStateClient>,
    pub supervisor: Arc<Supervisor>,
    pub info: Arc<LoaderInfo>,
    pub ui: Option<Arc<UiModule>>,
    pub browser: Arc<BrowserModule>,
    pub config: AgentConfig,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// `shell` commands of the sessions that outlived their wait.
    local_tasks: Arc<agent_tool::InProcessTaskManager>,
}

/// node_daemon runs this Agent Service natively on its node (the zone
/// owner's Agent on its host runtime, Desktop Lite): the private runtime is
/// that process's environment.
fn native_service() -> bool {
    std::env::var("OPENDAN_SERVICE_MODE").is_ok_and(|v| v == "native")
}

/// The private runtime as this process sees it. Its `$BUCKYOS_ROOT` must
/// have the standard layout (`bin/`, `data/home/<owner>/agents/<agent>`,
/// `instance/`, `tools/`): a missing directory is a deployment error and is
/// logged, never "unavailable".
fn private_runtime(agent_root: &std::path::Path) -> PrivateRuntimeInfo {
    let mut note = if native_service() {
        "The Agent Service runs natively on its host.".to_string()
    } else if std::path::Path::new("/.dockerenv").exists() {
        String::new()
    } else {
        "The agent currently runs as a process on its host (development), so this is the host's own environment.".to_string()
    };
    // `<root>/data/home/<owner>/agents/<agent_id>`
    let owner_and_agent = agent_root
        .file_name()
        .and_then(|a| a.to_str())
        .zip(agent_root.parent().and_then(|p| p.parent()).and_then(|o| o.file_name()).and_then(|o| o.to_str()));
    match (libopendan::baseline::buckyos_root(), owner_and_agent) {
        (Some(root), Some((agent_id, owner))) => {
            let missing = private_layout_missing(&root, owner, agent_id);
            if !missing.is_empty() {
                log::error!(
                    "loader: the private runtime's $BUCKYOS_ROOT {} lacks {} (deployment error; the directory convention needs bin/, data/home/<owner>/agents/<agent>, instance/, tools/)",
                    root.display(),
                    missing.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
                );
            } else {
                note.push_str(&format!(" $BUCKYOS_ROOT is {}.", root.display()));
            }
        }
        (None, _) => log::warn!("loader: $BUCKYOS_ROOT is not known to this process; the private runtime's layout was not verified"),
        (_, None) => log::debug!("loader: AgentRoot {} is not under <root>/data/home/<owner>/agents; layout not verified", agent_root.display()),
    }
    PrivateRuntimeInfo {
        native_service: native_service(),
        native_node_did: std::env::var("OPENDAN_NATIVE_NODE_DID").ok(),
        computer_endpoint: std::env::var("OPENDAN_COMPUTER_IPC").ok(),
        note: note.trim().to_string(),
    }
}

/// The agent's display name and account, from its profile.
async fn instance_name(records: &dyn AgentRecords, agent_did: &str) -> Option<(String, String)> {
    match records::profile(records).await {
        Ok(profile) => DID::from_str(agent_did)
            .ok()
            .and_then(|did| AgentId::from_agent_did(&did).ok())
            .map(|id| (profile.resolved_display_name(&id), agent_short_name(&id))),
        Err(e) => {
            log::warn!("loader: profile of {agent_did} not readable: {e}");
            None
        }
    }
}

/// Who the agent is and whose: its name, account and DID, its owner's
/// account and DID, then the owner's supplement to the role.
fn instance_role(agent_did: &str, owner_did: Option<&DID>, name: Option<(String, String)>, supplement: &str) -> String {
    let owner_line = owner_did.map(|owner| {
        let owner = owner.to_string();
        format!(
            "Your owner is `{}` (DID `{owner}`).",
            libopendan::runner::assembler::did_account(&owner)
        )
    });
    name.map(|(name, account)| {
        let mut line = format!("Your name is {name} (account `{account}`, DID `{agent_did}`).");
        if let Some(o) = &owner_line {
            line.push(' ');
            line.push_str(o);
        }
        line
    })
    .into_iter()
    .chain(Some(supplement.trim().to_string()))
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
}

impl Loader {
    pub async fn start(env: LoaderEnv) -> Result<Self> {
        rootfs::claim(
            &env.agent_root,
            &RootIdentity {
                agent_did: env.agent_did.clone(),
                agent_doc_object_id: env.spec.as_ref().map(|s| s.agent_doc_object_id.clone()),
            },
        )?;
        // The package is the template version the Agent is on: control-panel
        // rebuilds it with a newer template only when the Agent follows the
        // template or its owner asks for the update.
        let synced = match &env.package_root {
            Some(pkg) => {
                let packages = rootfs::Packages { agent: pkg, skills: env.skills_package_root.as_deref() };
                let plan = rootfs::sync(&env.agent_root, packages)
                    .with_context(|| format!("sync AgentRoot from {}", pkg.display()))?;
                rootfs::register_packages(&env.agent_root, packages);
                log::info!(
                    "loader: AgentRoot {} synced from {}{} ({}): {}",
                    env.agent_root.display(),
                    pkg.display(),
                    env.skills_package_root
                        .as_ref()
                        .map(|s| format!(" and {}", s.display()))
                        .unwrap_or_default(),
                    env.package_version.as_deref().unwrap_or("unknown version"),
                    plan.summary()
                );
                for item in &plan.kept {
                    log::warn!("loader: kept {} ({:?}{})", item.path, item.reason, if item.kept_keys.is_empty() { String::new() } else { format!(": {}", item.kept_keys.join(", ")) });
                }
                true
            }
            None => {
                log::warn!("loader: no agent package directory; AgentRoot is used as it is");
                false
            }
        };
        let name = instance_name(env.records.as_ref(), &env.agent_did).await;
        rootfs::write_role_supplement(
            &env.agent_root,
            &instance_role(&env.agent_did, env.owner_did.as_ref(), name, &env.settings.role_supplement),
        )?;
        let config = AgentConfig::load(&env.agent_root)?;

        let mut fs = FsAgentStateClient::open(
            &env.agent_root,
            &env.agent_did,
            Some(env.channels.client()),
            Some(env.waker.clone()),
        )
        .map_err(|e| anyhow!("open Agent State at {}: {e}", env.agent_root.display()))?;
        if let Some(id) = &env.agent_id {
            fs = fs.with_agent_id(id);
        }
        let agent: Arc<dyn AgentStateClient> = match &env.notify {
            Some(notify) => Arc::new(WithNotify::new(Arc::new(fs), notify.clone())),
            None => Arc::new(fs),
        };
        register_in_process(agent.clone());
        // The runtimes the system configures for this agent (its container,
        // the owner's host, further enabled nodes), before anything can
        // choose one; followed while running (`watch_runtime_settings`).
        project_runtimes(agent.as_ref(), &env.agent_root, &env.settings, &env.who).await;
        tokio::spawn(check_runtimes(agent.clone()));

        let info = Arc::new(LoaderInfo {
            agent_did: env.agent_did.clone(),
            agent_id: agent.agent_id().to_string(),
            who: env.who.clone(),
            agent_root: env.agent_root.display().to_string(),
            started_at_ms: libopendan::now_ms(),
            modules: Mutex::new(Vec::new()),
            errors: Mutex::new(Vec::new()),
        });
        let module = |name: &str, enabled: bool, running: bool, note: Option<&str>| {
            info.modules.lock().expect("modules").push(ModuleStatus {
                name: name.to_string(),
                enabled,
                running,
                note: note.map(str::to_string),
            });
        };

        let mut bridges: Vec<Arc<dyn EventBridge>> = vec![Arc::new(TimerBridge {
            agent: agent.clone(),
            who: env.who.clone(),
        })];
        if let Some(client) = &env.kevent {
            bridges.push(Arc::new(KEventBridge {
                client: client.clone(),
                agent: agent.clone(),
                who: env.who.clone(),
            }));
        }
        let outbound: Option<Arc<dyn OutboundSink>> = env.mail.clone().map(|mail| {
            Arc::new(MsgCenterSink {
                mail,
                texts: OutboundTexts::load(&env.agent_root, &config.language),
            }) as Arc<dyn OutboundSink>
        });
        if env.session_cli.is_none() {
            log::warn!("loader: no xagent executable next to opendan; sessions get no `agent-session` command");
        }
        let mut options = env.options.clone();
        if let Some(ms) = config.loader.placeholder_delay_ms {
            options.placeholder_delay = Duration::from_millis(ms);
        }
        // Commands run by a session's shell reach the Agent State as the
        // same identity.
        std::env::set_var("LIBOPENDAN_WHO", &env.who);
        // ... and know how many sub sessions this host drives at once (a
        // Todo dispatch beyond it is refused, not queued).
        let max_child_concurrency = 4;
        std::env::set_var(
            libopendan::todos::ENV_MAX_CHILDREN,
            max_child_concurrency.to_string(),
        );
        // ... and where `agent-browser` reaches the agent's browser: this
        // service, on the loopback interface. Sessions on other nodes do not
        // inherit it and have no browser.
        if config.loader.browser.enabled && config.loader.agent_state_service {
            std::env::set_var(
                crate::browser::ENV_BROWSER_RPC,
                format!("http://127.0.0.1:{}/kapi/{}", env.port, agent.agent_id()),
            );
        } else {
            std::env::remove_var(crate::browser::ENV_BROWSER_RPC);
        }
        let host = HostDeps {
            who: env.who.clone(),
            agent: agent.clone(),
            inputs: env.channels.clone(),
            waker: env.waker.clone(),
            xllm: {
                // `read` reaches other devices' files through the Agent's node runtimes.
                let mut xllm = env.xllm.clone();
                xllm.url_reader = Some(Arc::new(crate::urls::AgentUrlReader {
                    objects: agent_did_object_lib::ObjectUrlReader::builtin(),
                    agent: agent.clone(),
                    ops_dir: env.agent_root.join(".meta").join("node-reads"),
                }));
                xllm
            },
            assembler: Arc::new(BehaviorAssembler::new(DefaultAssembler {
                known_objects: true,
                ..Default::default()
            })),
            session_cli: env.session_cli.clone(),
            session_helpers: env.session_helpers.clone(),
            app_tools: Vec::new(),
            context_windows: env.context_windows.clone(),
            options,
            max_child_concurrency,
            bridges,
            outbound,
            objects: env.objects.clone(),
            notify: env.notify.clone(),
            share: env.share.clone(),
            turn_tasks: env.tasks.clone().map(|tasks| {
                Arc::new(TurnTasks {
                    tasks,
                    owner: owner_of(&env.who),
                }) as Arc<dyn libopendan::runner::TurnTaskSink>
            }),
            runtime_id: None,
            notifier: match (&env.kevent, DID::from_str(&env.agent_did)) {
                (Some(client), Ok(agent)) => Some(Arc::new(crate::obj_provider::SessionEvents::new(client.clone(), agent))
                    as Arc<dyn libopendan::channel::Notifier>),
                _ => None,
            },
        };
        let mut supervisor = Supervisor::new(
            host,
            Some(Duration::from_secs(config.loader.idle_unload_secs)),
        );
        for rule in &config.loader.ui {
            if let Some(secs) = rule.idle_unload_secs {
                supervisor =
                    supervisor.with_class_idle(&rule.session_class, Duration::from_secs(secs));
            }
        }
        // Goals: their Goal Sessions follow the Goal list, scheduled run
        // opportunities come from the local schedule (phase 1).
        if config.loader.goals.enabled {
            let mut goals = GoalHostOptions::new(env.agent_root.join("sessions"), config.llm_context.clone());
            // In a Zone the owner's main Agent hosts the HomeStation Goal.
            if matches!(env.access, Access::Zone { .. }) {
                goals.main_agent = Some(Arc::new(libopendan::host::maintenance::ZoneMainAgent));
            }
            supervisor = supervisor.with_goals(GoalHost::new(goals));
        }

        let mut tasks = Vec::new();
        // The agent's browser: started when someone needs it.
        let browser = BrowserModule::new(
            config.loader.browser.clone(),
            BrowserDeps {
                agent: agent.clone(),
                supervisor: Some(supervisor.clone()),
                owner_did: env.owner_did.as_ref().map(|d| d.to_string()),
                agent_root: env.agent_root.clone(),
            },
        );
        let ui = match (&env.mail, config.loader.ui.is_empty()) {
            (_, true) => {
                module("ui", false, false, Some("no [[loader.ui]] rule"));
                None
            }
            (None, false) => {
                module("ui", true, false, Some("msg-center is not available to this host"));
                None
            }
            (Some(_), false) if env.owner_did.is_none() => {
                module("ui", true, false, Some("the agent has no owner"));
                None
            }
            (Some(mail), false) => {
                module("ui", true, true, None);
                Some(UiModule::new(
                    config.clone(),
                    agent.clone(),
                    &env.who,
                    env.owner_did.clone().expect("checked"),
                    &env.settings,
                    env.records.clone(),
                    mail.clone(),
                    env.speech.clone(),
                    env.channels.clone(),
                    supervisor.clone(),
                    env.agent_root.join("sessions"),
                    browser.clone(),
                ))
            }
        };
        module(
            "goals",
            config.loader.goals.enabled,
            config.loader.goals.enabled,
            config.loader.goals.enabled.then_some("schedule backend: local"),
        );
        let (enabled, usable, note) = browser.module_status();
        module("browser", enabled, usable, note.as_deref());
        if enabled {
            tasks.push(tokio::spawn(browser.clone().run()));
        }
        let self_improve = libopendan::goal::defaults(Some(&env.agent_root), libopendan::goal::GOAL_CLASS).self_improve;
        module(
            "self_improve",
            self_improve.enabled,
            self_improve.enabled && config.loader.goals.enabled,
            Some(if self_improve.enabled {
                "built-in goal seeded by the goals module; its check script decides when it infers"
            } else {
                "[session.goal.self_improve] enabled = false"
            }),
        );

        // Sync tasks: the programs behind AI Workspace data sources, on
        // their own timetables.
        let sync = libopendan::sync::SyncHost::new(libopendan::sync::SyncHostOptions::new(
            env.agent_root.clone(),
            Arc::new(records::RecordsSecrets(env.records.clone())),
            env.notify.clone(),
        ));
        let deno = libopendan::sync::DenoSyncRunner::discover().is_some();
        module("sync", true, deno, (!deno).then_some("no Deno on this host: sync programs cannot run"));
        tasks.push(tokio::spawn(sync.clone().serve()));

        if config.loader.agent_state_service || config.loader.webui {
            let runner = Runner::new(env.port);
            if config.loader.agent_state_service {
                let service = Arc::new(StateService {
                    agent: agent.clone(),
                    supervisor: supervisor.clone(),
                    info: info.clone(),
                    ui: ui.clone(),
                    browser: browser.clone(),
                    sync: Some(sync.clone()),
                    access: env.access.clone(),
                    sessions: match libopendan::session_context::SessionService::new(
                        &env.agent_root,
                        env.session_cli.clone(),
                    ) {
                        Ok(s) => Some(Arc::new(s)),
                        Err(e) => {
                            log::warn!("loader: no session tokens ({e}); helpers on other runtimes cannot reach this agent");
                            None
                        }
                    },
                    objects: std::sync::OnceLock::new(),
                    work: Some(crate::service::WorkStarter {
                        sessions_dir: env.agent_root.join("sessions"),
                        channels: env.channels.clone(),
                        llm_context: config.llm_context.clone(),
                        driver: env.who.clone(),
                    }),
                    home: Home::new(
                        env.records.clone(),
                        env.owner_did.as_ref().map(|d| d.to_string()),
                        match &env.access {
                            Access::Zone { zone_host, .. } => zone_host.as_ref().map(|h| format!("https://{h}")),
                            Access::Open { .. } => None,
                        },
                    ),
                });
                if let Ok(agent_did) = name_lib::DID::from_str(&info.agent_did) {
                    let provider = crate::obj_provider::provider(Arc::downgrade(&service), agent.agent_id(), agent_did);
                    let _ = service.objects.set(provider.into_http_server());
                }
                for path in [SERVICE_PATH, WEB_API_PATH] {
                    runner
                        .add_http_server(path.to_string(), service.clone())
                        .map_err(|e| anyhow!("mount {path}: {e:?}"))?;
                }
                let agent_path = format!("/kapi/{}", agent.agent_id());
                if agent_path != SERVICE_PATH {
                    runner.add_http_server(agent_path.clone(), service)
                        .map_err(|e| anyhow!("mount {agent_path}: {e:?}"))?;
                }
            }
            module("agent_state_service", config.loader.agent_state_service, config.loader.agent_state_service, None);
            match (&env.web_dir, config.loader.webui) {
                (Some(dir), true) if dir.join("index.html").is_file() => {
                    runner
                        .add_dir_handler_with_options(
                            "/".to_string(),
                            dir.clone(),
                            DirHandlerOptions {
                                index_file: Some("index.html".to_string()),
                                fallback_file: Some("index.html".to_string()),
                            },
                        )
                        .await
                        .map_err(|e| anyhow!("mount WebUI {}: {e:?}", dir.display()))?;
                    module("webui", true, true, None);
                }
                (_, true) => module("webui", true, false, Some("no built WebUI (web/index.html) next to opendan")),
                (_, false) => module("webui", false, false, None),
            }
            let port = env.port;
            // Another process on the service port is another host of this
            // agent (the app container): stop before any session is driven.
            drop(
                std::net::TcpListener::bind(("0.0.0.0", port))
                    .with_context(|| format!("service port {port} is not available"))?,
            );
            let errors = info.clone();
            tasks.push(tokio::spawn(async move {
                if let Err(e) = runner.run().await {
                    log::error!("loader: http server on port {port} ended: {e:?}");
                    errors.error("http", format!("server on port {port} ended: {e:?}"));
                }
            }));
        } else {
            module("agent_state_service", false, false, None);
            module("webui", false, false, None);
        }

        // Recovery does not wait for something to touch a session: the
        // first registry scan hosts everything left unfinished. What was
        // working when the host stopped is not advanced: it is marked
        // interrupted and waits for the owner's resume.
        tasks.push(tokio::spawn(supervisor.clone().run()));
        tasks.push(tokio::spawn(tell_interrupted(
            agent.clone(),
            supervisor.clone(),
            env.who.clone(),
            env.notify.clone(),
        )));
        match &env.notify {
            Some(notify) => {
                module("notify", true, true, None);
                tasks.push(tokio::spawn(crate::notify::watch_answers(
                    notify.clone(),
                    env.kevent.clone(),
                    supervisor.clone(),
                    agent.clone(),
                    env.who.clone(),
                    env.options.poll_interval.saturating_mul(6),
                )));
            }
            None => module("notify", false, false, Some("no notification service")),
        }
        if let Some(ui) = &ui {
            tasks.push(tokio::spawn(
                ui.clone().run(
                    env.waker.clone(),
                    env.options.poll_interval.min(Duration::from_secs(5)),
                ),
            ));
        }
        libopendan::runtime::set_agent_env(media_env(&env.settings));
        tasks.push(tokio::spawn(watch_runtime_settings(
            env.records.clone(),
            agent.clone(),
            env.agent_root.clone(),
            env.settings.clone(),
            env.who.clone(),
            env.options.poll_interval.saturating_mul(6).max(Duration::from_secs(15)),
            env.notify.clone(),
            (env.agent_did.clone(), env.owner_did.clone()),
        )));
        match &env.tasks {
            Some(service) => {
                module("task_mgr", true, true, None);
                let bridge = Arc::new(CancelBridge {
                    tasks: service.clone(),
                    agent: agent.clone(),
                    supervisor: supervisor.clone(),
                    who: env.who.clone(),
                });
                tasks.push(tokio::spawn(
                    bridge.run(env.options.poll_interval.min(Duration::from_secs(3))),
                ));
            }
            None => module("task_mgr", false, false, Some("TaskMgr is not available to this host")),
        }
        if let Some(spec) = &env.spec {
            let template_version = if synced {
                env.package_version.clone()
            } else {
                match records::info(env.records.as_ref()).await {
                    Ok(previous) => previous.and_then(|i| i.template_version),
                    Err(e) => {
                        log::warn!("loader: the previous runtime info is not readable ({e}); its template version is lost");
                        None
                    }
                }
            };
            tasks.push(tokio::spawn(report_loaded(
                env.records.clone(),
                AgentRuntimeInfo {
                    agent_doc_object_id: spec.agent_doc_object_id.clone(),
                    generation: spec.generation,
                    loaded_at: buckyos_kit::buckyos_get_unix_timestamp(),
                    template_version,
                },
                info.clone(),
            )));
        }
        log::info!(
            "loader: agent {} hosted by {} (root {})",
            env.agent_did,
            env.who,
            env.agent_root.display()
        );
        Ok(Self {
            agent,
            supervisor,
            info,
            ui,
            browser,
            config,
            tasks,
            local_tasks: env.xllm.local_tasks.clone(),
        })
    }

    /// Stop taking new work, end the serving loops and wait for them (their
    /// leases are released). No session is stopped: each keeps its
    /// committed state and is recovered by the next start.
    pub async fn shutdown(self) {
        for t in &self.tasks {
            t.abort();
        }
        for t in self.tasks {
            let _ = t.await;
        }
        self.browser.shutdown().await;
        self.supervisor.shutdown().await;
        // Commands still running continue without this process: their
        // execution directories record their ends, which the next start
        // reads by call id.
        self.local_tasks.release_running().await;
        unregister_in_process(self.agent.agent_did());
    }
}

/// Register / refresh the agent's runtimes from its settings.
pub async fn project_runtimes(
    agent: &dyn AgentStateClient,
    agent_root: &std::path::Path,
    settings: &AgentSettings,
    who: &str,
) {
    let builtin = builtin_runtimes(settings, agent.agent_did(), &private_runtime(agent_root));
    match agent.runtimes().ensure_builtin(&builtin, who).await {
        Ok(r) => log::info!(
            "loader: runtimes {}",
            r.iter()
                .map(|r| format!(
                    "{}={:?}{}",
                    r.runtime_id,
                    r.availability,
                    if r.default { " (default)" } else { "" }
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Err(e) => log::warn!("loader: runtimes not registered: {e}"),
    }
}

/// Check every usable runtime once it is projected (start, upgrade,
/// settings change): whether it answers, and whether its standard tools are
/// there (`baseline_check`, a hint beside the declared baseline). In the
/// background: a node that does not answer never holds the loader up.
pub async fn check_runtimes(agent: Arc<dyn AgentStateClient>) {
    let runtimes = match agent.runtimes().list().await {
        Ok(r) => r,
        Err(e) => {
            log::warn!("loader: runtimes not checked: {e}");
            return;
        }
    };
    for r in runtimes.into_iter().filter(|r| r.usable()) {
        match agent.runtimes().check(&r.runtime_id, &[], false).await {
            Ok(c) => match &c.caps.baseline_check {
                Some(b) if !b.ok => log::warn!(
                    "loader: runtime {} ({:?} declared {}): {} (see `xagent runtime baseline --level {}`)",
                    c.runtime_id,
                    c.availability,
                    c.caps.baseline.as_str(),
                    b.problem().unwrap_or_default(),
                    c.caps.baseline.as_str(),
                ),
                _ => log::info!("loader: runtime {} {:?}, {} tools complete", c.runtime_id, c.availability, c.caps.baseline.as_str()),
            },
            Err(e) => log::warn!("loader: runtime {} not checked: {e}", r.runtime_id),
        }
    }
}

/// Why a runtime cannot be used now (`None`: it can).
fn runtime_unusable(r: &libopendan::protocol::RuntimeRecord, now_ms: u64) -> Option<String> {
    use libopendan::protocol::RuntimeLifecycle;
    if r.lifecycle == RuntimeLifecycle::Retired {
        Some(format!("runtime `{}` was removed from this agent", r.runtime_id))
    } else if r.is_private() {
        None
    } else if !r.enabled {
        Some(format!("runtime `{}` was switched off for this agent", r.runtime_id))
    } else if r.grant.expired_at(now_ms) {
        Some(format!("access to runtime `{}` expired; it works again once its daemon URL is renewed", r.runtime_id))
    } else if !r.usable() {
        Some(format!("runtime `{}` is not available: {}", r.runtime_id, r.last_error.clone().unwrap_or_else(|| "it does not answer".into())))
    } else {
        None
    }
}

/// Sessions that are not finished keep the runtime they froze: when it is
/// switched off, removed, expired or stops answering they are marked
/// (`runtime_unavailable` of their registry entry) and the owner is told
/// once. Nothing is moved to another runtime; the marks go when the runtime
/// is usable again.
pub async fn mark_runtime_sessions(agent: &dyn AgentStateClient, notify: Option<&dyn libopendan::notify::NotifyHost>) {
    let runtimes = match agent.runtimes().list().await {
        Ok(r) => r,
        Err(e) => {
            log::debug!("loader: runtimes not listed ({e}); session marks stay");
            return;
        }
    };
    let now = libopendan::now_ms();
    for mut r in runtimes {
        if let Ok(Some(checked)) = libopendan::runtime::lookup_rechecked(agent, &r.runtime_id).await {
            r = checked;
        }
        let reason = runtime_unusable(&r, now);
        let marked = match agent.sessions().mark_runtime(&r.runtime_id, reason.as_deref()).await {
            Ok(marked) => marked,
            Err(e) => {
                log::warn!("loader: sessions on runtime {} not marked: {e}", r.runtime_id);
                continue;
            }
        };
        let (Some(reason), false) = (reason, marked.is_empty()) else { continue };
        let names = marked.iter().map(|e| format!("{} ({})", e.title.clone().unwrap_or_else(|| e.objective.clone()), e.session_id)).collect::<Vec<_>>();
        log::warn!("loader: {reason}; {} session(s) in progress on it: {}", marked.len(), names.join(", "));
        let Some(notify) = notify else { continue };
        let request = libopendan::notify::NotifySendReq::notice(
            "",
            format!("Runtime `{}` is not usable", r.name),
            format!(
                "{reason}. {} session(s) were in progress on it and are not moved to another runtime: {}. Make the runtime usable again, or stop them.",
                marked.len(),
                names.join("; ")
            ),
            format!("runtime-unusable:{}:{}", r.runtime_id, marked.iter().map(|e| e.session_id.as_str()).collect::<Vec<_>>().join(",")),
        );
        if let Err(e) = notify.send(request).await {
            log::warn!("loader: owner not told that {reason}: {e}");
        }
    }
}

/// Once the first look at the registry is over: the owner is told, once,
/// which sessions the restart interrupted and where they are resumed.
async fn tell_interrupted(
    agent: Arc<dyn AgentStateClient>,
    supervisor: Arc<Supervisor>,
    who: String,
    notify: Option<Arc<dyn libopendan::notify::NotifyHost>>,
) {
    while !supervisor.recovered() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // Each session is marked by its own drive, under its own lease.
    tokio::time::sleep(Duration::from_secs(5)).await;
    let query = libopendan::protocol::RegistryQuery { driver: Some(who), not_finished_or_pending: Some(true), ..Default::default() };
    let interrupted: Vec<libopendan::protocol::RegistryEntry> = match agent.sessions().query(&query).await {
        Ok(entries) => entries
            .into_iter()
            .filter(|e| e.status.paused == Some(libopendan::protocol::PauseSource::Interrupted))
            .collect(),
        Err(e) => {
            log::warn!("loader: interrupted sessions not listed: {e}");
            return;
        }
    };
    if interrupted.is_empty() {
        return;
    }
    let names = interrupted
        .iter()
        .take(8)
        .map(|e| format!("{} ({})", e.title.clone().unwrap_or_else(|| e.objective.chars().take(60).collect()), e.session_id))
        .collect::<Vec<_>>();
    log::warn!("loader: {} session(s) were working when the host stopped; interrupted until resumed: {}", interrupted.len(), names.join(", "));
    let Some(notify) = notify else { return };
    let request = libopendan::notify::NotifySendReq::notice(
        "",
        "Work was interrupted by a restart".to_string(),
        format!(
            "{} session(s) were working when I restarted and are on hold until you resume them: {}. Resume them on my home page (\"Resume all\"), in the conversation that started them, or with /resume; or stop them.",
            interrupted.len(),
            names.join("; ")
        ),
        format!("interrupted:{}", interrupted.iter().map(|e| e.session_id.as_str()).collect::<Vec<_>>().join(",")),
    );
    if let Err(e) = notify.send(request).await {
        log::warn!("loader: owner not told about the interrupted sessions: {e}");
    }
}

/// The owner changes an agent's runtimes (assign one, switch one on or off,
/// pick a default) or its role supplement while the agent runs: the
/// projection and the instance role follow the settings. Existing sessions
/// keep what they froze; the ones whose runtime went away are marked.
#[allow(clippy::too_many_arguments)]
async fn watch_runtime_settings(
    records: Arc<dyn AgentRecords>,
    agent: Arc<dyn AgentStateClient>,
    agent_root: PathBuf,
    mut last: AgentSettings,
    who: String,
    every: Duration,
    notify: Option<Arc<dyn libopendan::notify::NotifyHost>>,
    (agent_did, owner_did): (String, Option<DID>),
) {
    loop {
        tokio::time::sleep(every).await;
        mark_runtime_sessions(agent.as_ref(), notify.as_deref()).await;
        let current = match records::settings(records.as_ref()).await {
            Ok(s) => s,
            Err(e) => {
                log::debug!("loader: agent settings not readable ({e}); runtimes stay as projected");
                continue;
            }
        };
        if current.role_supplement != last.role_supplement {
            let name = instance_name(records.as_ref(), &agent_did).await;
            let role = instance_role(&agent_did, owner_did.as_ref(), name, &current.role_supplement);
            match rootfs::write_role_supplement(&agent_root, &role) {
                Ok(()) => log::info!("loader: role supplement changed; new sessions take it"),
                Err(e) => log::warn!("loader: role supplement not written: {e:#}"),
            }
        }
        if current.media_understand != last.media_understand {
            log::info!("loader: media settings changed; sessions take them when they next bind their runtime");
            libopendan::runtime::set_agent_env(media_env(&current));
        }
        if current.runtimes != last.runtimes || current.default_runtime_id != last.default_runtime_id {
            log::info!("loader: runtime settings changed; re-projecting runtimes");
            project_runtimes(agent.as_ref(), &agent_root, &current, &who).await;
            tokio::spawn(check_runtimes(agent.clone()));
        }
        last = current;
    }
}

/// What `llm_understand_media` reads from the Agent's settings (U7 of
/// notepads/llm-understand-media-upgrade-todo.md): the definition to run and
/// whether every input goes through it.
fn media_env(settings: &AgentSettings) -> Vec<(String, String)> {
    use agent_tool::llm_understand_media::{ALWAYS_WORKFLOW_ENV, WORKFLOW_ENV};
    let media = &settings.media_understand;
    let mut env = Vec::new();
    if let Some(workflow) = media.workflow.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
        env.push((WORKFLOW_ENV.to_string(), workflow.to_string()));
    }
    if media.always_workflow {
        env.push((ALWAYS_WORKFLOW_ENV.to_string(), "1".to_string()));
    }
    env
}

/// The runtime info tells the zone the agent is loaded (and from which
/// template version); it is written until it is accepted.
async fn report_loaded(records: Arc<dyn AgentRecords>, info: AgentRuntimeInfo, status: Arc<LoaderInfo>) {
    let mut backoff = Duration::from_secs(1);
    loop {
        match records::set_info(records.as_ref(), &info).await {
            Ok(()) => {
                log::info!(
                    "loader: runtime info written (generation {}, template {})",
                    info.generation,
                    info.template_version.as_deref().unwrap_or("unknown")
                );
                return;
            }
            Err(e) => {
                log::warn!("loader: runtime info not written: {e}");
                status.error("info", e);
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
}

/// What stops an Agent package's Loader, found before it is deployed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageProblem {
    /// Package-relative path.
    pub file: String,
    pub message: String,
}

/// The Loader's start-up checks of `agent.toml` (its `[loader]` part and every `[session.<class>]`), and every
/// `behaviors/*.toml`, on an unpacked `agent` package: control-panel runs them when a template is registered,
/// `buckyos pikg doctor` through `opendan check-package`.
pub fn check_package(dir: &std::path::Path) -> Vec<PackageProblem> {
    let mut problems = Vec::new();
    let mut problem = |file: String, message: String| problems.push(PackageProblem { file, message });
    if let Err(e) = AgentConfig::load(dir) {
        problem("agent.toml".into(), format!("{e:#}"));
    } else if let Some(classes) = std::fs::read_to_string(dir.join("agent.toml"))
        .ok()
        .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
        .and_then(|t| t.get("session").and_then(|s| s.as_table()).map(|s| s.keys().cloned().collect::<Vec<_>>()))
    {
        for class in classes {
            if let Err(e) = libopendan::SessionTemplate::load(&class, Some(dir)) {
                problem("agent.toml".into(), format!("[session.{class}]: {e}"));
            }
        }
    }
    let mut behaviors: Vec<_> = std::fs::read_dir(dir.join("behaviors"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    behaviors.sort();
    for path in behaviors {
        let Some(name) = path.file_stem().and_then(|n| n.to_str()) else { continue };
        if let Err(e) = libopendan::state::parse_behavior(name, &path) {
            problem(format!("behaviors/{name}.toml"), e.to_string());
        }
    }
    problems
}

/// `opendan check-package <agent package dir>`: [`check_package`] as JSON `{"ok", "problems": [{"file", "message"}]}`;
/// exit status 0 when it passes, 1 when it does not, 2 on a usage error.
pub fn check_package_main(args: &[String]) -> i32 {
    let [dir] = args else {
        eprintln!("usage: opendan check-package <agent package dir>");
        return 2;
    };
    let dir = std::path::Path::new(dir);
    if !dir.is_dir() {
        eprintln!("opendan check-package: {} is not a directory", dir.display());
        return 2;
    }
    let problems = check_package(dir);
    println!("{}", serde_json::json!({ "ok": problems.is_empty(), "problems": problems }));
    if problems.is_empty() { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_private_runtime_layout_is_verified_against_the_directory_convention() {
        let root = tempfile::tempdir().unwrap();
        let agent_root = root.path().join("data/home/alice/agents/xiaobai.test.buckyos.io");
        std::fs::create_dir_all(&agent_root).unwrap();
        let missing = private_layout_missing(root.path(), "alice", "xiaobai.test.buckyos.io");
        assert_eq!(missing, vec![root.path().join("bin"), root.path().join("instance"), root.path().join("tools")]);
        for d in ["bin", "instance", "tools"] {
            std::fs::create_dir_all(root.path().join(d)).unwrap();
        }
        assert!(private_layout_missing(root.path(), "alice", "xiaobai.test.buckyos.io").is_empty());
        assert!(!private_runtime(&agent_root).native_service);
    }

    #[test]
    fn the_media_settings_become_the_commands_variables() {
        let mut settings = AgentSettings::default();
        assert!(media_env(&settings).is_empty(), "by default the system definition and the judgment");
        settings.media_understand.workflow = Some(" corp.media.audit ".into());
        settings.media_understand.always_workflow = true;
        assert_eq!(
            media_env(&settings),
            vec![
                ("LLM_UNDERSTAND_MEDIA_WORKFLOW".to_string(), "corp.media.audit".to_string()),
                ("LLM_UNDERSTAND_MEDIA_ALWAYS_WORKFLOW".to_string(), "1".to_string()),
            ]
        );
        let parsed: AgentSettings = serde_json::from_value(serde_json::json!({
            "media_understand": {"workflow": "corp.media.audit", "always_workflow": true}
        }))
        .unwrap();
        assert_eq!(parsed.media_understand.workflow.as_deref(), Some("corp.media.audit"));
        assert!(parsed.media_understand.always_workflow);
        assert!(!serde_json::to_string(&AgentSettings::default()).unwrap().contains("media_understand"));
    }

    #[test]
    fn a_package_is_checked_as_the_loader_would() {
        let jarvis = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/jarvis_agent/agent");
        assert_eq!(check_package(&jarvis), Vec::new());
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("behaviors")).unwrap();
        std::fs::write(dir.path().join("agent.toml"), "[[loader.ui]]\non = \"msg.mail\"\nsession_class = \"ui\"\n").unwrap();
        std::fs::write(dir.path().join("behaviors/chat.toml"), "[meta]\nname = \"other\"\n").unwrap();
        std::fs::write(dir.path().join("behaviors/broken.toml"), "[prompt\n").unwrap();
        let files: Vec<_> = check_package(dir.path()).into_iter().map(|p| p.file).collect();
        assert_eq!(files, vec!["agent.toml", "behaviors/broken.toml", "behaviors/chat.toml"]);
        std::fs::write(dir.path().join("agent.toml"), "[session.helper]\nbase = \"nothing\"\n").unwrap();
        let problems = check_package(dir.path());
        assert!(problems[0].message.contains("[session.helper]"), "{problems:?}");
    }
}
