//! xagent — drive an Agent Session for one Turn (or keep driving it).
//!
//! The layer above xllm: xllm advances one LLMContext run to an outcome,
//! xagent loads (or creates) an Agent Session and advances it until a Turn
//! closes, or serves it. Design: `design/opendan/xAgent.md`.
//!
//! The same executable is wrapped as `agent-session` in every session's
//! `.runtime/bin`: commands run by `shell` use it to reach their session
//! and the Agent State.
//!
//! [`main`] is the entry point of the `xagent` binary and of the multi-call
//! `opendan` executable when it is invoked as `xagent` (aios image).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent_tool::xllm::XllmDeps;
use buckyos_api::msg_queue::MsgQueueClient;
use crate::api::{create_session, create_sub_session, SubSessionSpec, SubWorkspace};
use crate::bridge::{EventBridge, KEventBridge, TimerBridge};
use crate::channel::{InputChannelFactory, InputSource, KEventWaker, KmsgChannels, PollWaker, Waker};
use crate::host::goals::{GoalHost, GoalHostOptions};
use crate::host::{run_session, serve, HostDeps, Supervisor};
use crate::protocol::*;
use crate::runner::{
    BehaviorAssembler, DriveResult, RunnerOptions, StopSignal, StopWhen,
};
use crate::state::{
    connect, ActivationQuery, AgentStateClient, ConnectOptions, GoalCaller, GoalCreate,
    GoalReopen, GoalRestart, GoalRevise, GoalStatusChange, StateLocator,
};
use crate::{InputChannel, OpenDanError, SessionDir, SessionTemplate};
use serde_json::{json, Value};

const USAGE: &str = "\
xagent — drive an Agent Session for one Turn (or keep driving it)

  xagent new    --agent <did> --objective <text> [--class work|ui] [--parent <dir>]
                [--behavior <name>] [--cmd-skill <name>]... [--llm-context <json|@file>] [--runtime <id>] [--workspace <id>]
                [--subscribe <spec>]... [--msg <text>] [--key <idem>]
                [--until turn|finished|idle|outcomes:<n>] [--no-run]
  xagent run    <session_dir|sid> [--msg <text> | --msg-file <path> | --event <json|@file>]
                [--until turn|finished|idle|outcomes:<n>] [--runtime <id>] [--max-wait <secs>]
                [--no-bridge] [--detach-children]
  xagent serve  <session_dir|sid>... [--idle-unload <secs>] [--no-bridge]
  xagent post   <sid> (--msg <text> [--from <did>] [--attach <obj_id>[=<name>]]... [--reply-to <obj_id>] | --json <file | ->)
  xagent ctl    <sid> (stop [--scope session|turn|archive] | pause | resume [--reason <t>] | decide accept|discard [--note <t>] | subscribe <spec> | unsubscribe <id>
                       | activity [--summary <t>] [--touch <ref>]... [--clear] | perceive <text>)
  xagent status <sid> [--worklog <n>] [--report] [--run] [--events]
  xagent list   --agent <did> [--active]
  xagent behaviors --agent <did> [--frozen <sid>]
  xagent xllm   <sid> [--run <id>]
  xagent workspace list|get|create|import|discover|check|archive|restore|unregister|set-url|runtime-impact|set-runtime ...
        (list: [--active] [--runtime <id>] [--text <text>] [--json])
        (create/import: --runtime <id> --directory <abs path on that runtime> [--url <https://project>])
  xagent runtime list [--available] [--json] | get <id> | check <id> [--commands <a,b>] [--full] | baseline [--level standard|extended] [--json] [--check [--overlay]]
                 | register <id> --connector ssh --host <h> [--user <u>] [--port <p>] [--identity-file <f>] --name <n> [--desc <t>]
                   --root <dir>... [--baseline standard|extended] [--expires-at-ms <t>]   (development; owners add runtimes in the directory)
                 | update <id> --expected-revision <n> [--name <n>] [--desc <t>] [--root <dir>]... | unregister <id> --expected-revision <n>
                 | op <op_id>   (the record of an earlier `run`)
                 | update <id> --expected-revision <n> [--name <n>] [--description <t>] [--root <dir>]...
                 | unregister <id> --expected-revision <n>
  xagent goal   create --objective <text> [--title <t>] [--lifecycle achieve|maintain] [--achieved-when <t>]
                       [--healthy-state <t>] [--distance <t>] [--constraint <t>]... [--skill <name>[=<ref>]]...
                       [--workspace <id>] [--path <p>]... [--object <o>]... [--every <secs> | --cron <expr> [--timezone <iana>]]
                       [--check <script.ts>] [--min-interval <secs>] [--guarantee <secs ≥ 3600, 0 = off>]
                       [--start] [--behavior <b>] [--budget <json|@file>] [--key <idem>] [--json <request|@file>]
  xagent goal   list | show [<id>] [--state] [--activations <n>] [--changes <n>] [--revisions] [--epochs] [--schedule]
  xagent goal   revise <id> --expected-revision <n> [--objective ..] [--title ..] [--lifecycle ..] [--achieved-when ..]
                       [--healthy-state ..] [--distance ..] [--constraint <t>]... (the new list) [--skill <name>[=<ref>]]... (added)
                       [--workspace <id>|none] [--path <p>]... [--object <o>]... [--every ..|--cron ..] [--timezone ..]
                       [--min-interval <secs>] [--guarantee <secs>] [--budget <json>] [--json <patch|@file>] [--reason <t>]
  xagent goal   check show [<id>] [--version <n>] | run [<id>] [--script <file.ts>]
                | run --script <file.ts> [--every <secs> | --cron <expr>] [--timezone <iana>] [--workspace <id>] [--path <p>]...
                       (a script tried out before its goal exists)
                | set [<id>] [--script <file.ts> | --restore | --clear] [--every <secs> | --cron <expr>] [--timezone <iana>]
                       [--context fresh|carry] [--reason <t>]   (the check script, its timetable, what an activation reads of
                       the earlier ones; a goal session changes its own)
  xagent goal   stats [<id>] [--periods <n, default 7>]   (what it did and spent, period by period)
  xagent goal   job put <job_id> --dir <program dir> --command '<program> <args>' (--every <secs ≥ 300> | --cron <expr> [--timezone <iana>])
                       [--timeout <secs ≤ 600, default 300>] [--title <t>]
                | list | show <job_id> [--runs <n>] | run <job_id> [--wait [<secs>]] | log <job_id> [--run <run_id>]
                | enable <job_id> | disable <job_id> | rollback <job_id> [--to <version>] | rm <job_id>      [--goal <id>]
                       (programs the host runs on a timetable for the goal, as the agent, without an inference)
  xagent goal   pause|resume|archive [<id>] [--reason <t>] | achieved [<id>] --evidence <t>
  xagent goal   reopen <id> --reason <t> [--fresh-state] | restart <id> --reason <t> [--carry-state]
  xagent goal   activate <id> [--reason <t>] | post <id> --msg <t>
  xagent goal   skills add <name>[=<ref>] [--note <t>] | skills remove <name>     (inside a goal session; a name without
                       a ref takes the installed goal skill of that name, `skill list --kind goal`)
  xagent goal   serve [--llm-context <json|@file>] [--idle-unload <secs>]      (host the agent's goals and sessions)
  xagent schema <dir>

  <spec> = active|semi:object:<id>[#<event>] | semi:session:<sid>[:watch=f1,f2] | active|semi:timer:<name>

  inside a session's shell (as `agent-session`; the session comes from the environment):
  ctl activity ... | ctl perceive <text> | sessions [--active | --finished <n>] [--children] [--json]
  recall <word|tag>... [--object <path>]... [--alias <name>]... [--limit <n>] [--json] | recall --read <ref> [--json]
  read-session <sid> [--report] [--worklog <n>] | read-session <sid> [--turn <n>] [--after|--before <cursor>] [--limit <n>] | artifact head <aid> | artifact list
  create-worksession --title <t> --objective <t|@file> [--msg <t|@file>]... [--attach <obj_id>[=<name>]]... [--context recent:<n>|none]
        [--class <c>] [--behavior <b>] [--cmd-skill <name>]... [--workspace inherit|none|<id>] [--runtime inherit|<id>]
        [--model <llm usecase>] [--report final|progress|none] [--interactive]
        (--title: a short name of the work, at most 60 chars, shown where the work is listed;
         --cmd-skill: up to 8 manuals from `skill list`, fixed for the session's life; none given: a work
         session inherits its parent work's, a conversation's or a goal's are not inherited;
         --model: the LLM usecase it runs on (llm.code, llm.write, …; `buckyos ai routing`), never inherited;
         none given: its behavior's; a plan keeps llm.plan and chooses its Todos'; its end comes back as input)
  skill list [--kind work|plan|goal] [--scope ui|work] [--all] [--stats] [--json]   (a skill package the owner asks for: `buckyos skill install|uninstall`; disabling, drafts, a high-risk package: the owner's — Skills page or `buckyos skill`)
  skill revise <name> --file <new SKILL.md> --reason <why> [--kind work|plan|goal]   rewrite the text of a manual that is not a package's; the old text is kept
  skill add <name> --file <SKILL.md> --reason <why>   a new work manual of the agent's own (the self improvement goal and the work it sends)
  skill status [--runtime <id>] [--json]   the commands each manual relies on, on that runtime, and the extension package that would bring what is missing
  sync list | get <task_id> | enable|disable|delete <task_id>
  sync put <task_id> --title <t> --program <file.ts> --every <secs ≥ 900> [--hosts <h1,h2>] [--inputs <json|@file>] [--secret <NAME>]...
  sync try <task_id> [--program <file.ts>] [--hosts <h1,h2>] [--inputs <json|@file>] [--secret <NAME>]...
  sync run <task_id> [--wait <secs ≤ 120, default 120>]
        the agent's sync tasks, the programs behind AI Workspace data sources (manual aiworkspace_sync): `put` installs or
        changes one (a changed program raises its version; it then runs every --every seconds); `try` runs the task, or
        the draft given, once and writes nothing; `run` syncs now. Credentials are entered by the owner, never here.
        (run / try exit 0 succeeded, 1 failed, 3 still running)
  post <sid> --msg <t>
  todo add <title> (--content <t> | --content - | --content-file <path>) [--accept <criterion>]... [--scope <t>] [--evidence <t>]... [--skill <cmd_skill>]...
           [--after <todo_id>|none]... [--batch <b>] [--runtime <id>] [--workspace inherit|none|<id>] [--model <llm usecase>] [--behavior <b>]
           (work in a work session of its own, default behavior work_simple; without --after it runs after the latest
            Todo that is not cancelled; it starts by itself as soon as every Todo it runs after completed)
  todo explore <title> --content <t> [same options]  (a read-only investigation, behavior explore; no prerequisite unless --after)
  todo update <todo_id> --reason <t> [--title <t>] [--content <t> | --content -] [--accept <c>]... [--clear-accept] [--scope <t>]
           [--evidence <t>]... [--after <todo_id>|none]... [--runtime <id>] [--workspace inherit|none|<id>] [--model <usecase>|default] [--skill <s>]...
           (a running Todo's work session gets the update as its next input; --after / --runtime / --workspace / --model /
            --skill only while no attempt runs)
  todo pause|resume|stop <todo_id> --reason <t>   (its work session: no more inference / on from its checkpoint / stopped)
  todo list [--json] | todo show <todo_id> [--report]
  todo cancel <todo_id> --reason <t> | todo clean --reason <t> | todo retry <todo_id> --reason <t>
  copy --from <end> --to <end> [--replace] | copy status|cancel <transfer_id> | copy list
        <end> = session:<path> | workspace:<path> | <runtime_id>:<absolute path>; one regular file between the session's
        runtimes, verified by hash and committed by rename; an existing target only with --replace
        (exit 0 committed, 1 failed, 4 cancelled)
  run --runtime <runtime_id|workspace> [--cwd <abs dir on it>] [--timeout <secs>] -- <command...>
        one command on another runtime of this agent (only from a session whose working runtime is the private one);
        `workspace` runs in the session's workspace directory, a runtime id needs --cwd inside its granted roots;
        several words are a command and its arguments (-- sh -c 'a; b'), one word is a line for that shell (-- 'a | b');
        the target's own PATH and shell; output and exit code come back as they are (exit 124: timed out)
  task state|cancel <task_id>   (a task of the run this command runs in, e.g. a shell command that continued as a task;
        its end comes back to the session as input on its own — nothing waits for it; exit 0 running/finished, 1 failed, 2 unknown)
  runtime list [--available] [--json] | get <id> | check <id> | baseline [--level standard|extended] [--json] | workspace ...
        (workspace list, runtime list and sessions: readable text by default; --json for structured output)
  goal ... (ui sessions, and the work a ui session started itself: create / revise / check set / show / post / pause / resume /
            archive / reopen / restart / activate; the owner's own conversations revise any goal that is not built in;
            goal sessions: show / stats / skills add|remove / check show|run|set / achieved --evidence / archive --reason)
  goal job put <job_id> --dir <dir> --command '<program> <args>' (--every <secs ≥ 300> | --cron <expr> [--timezone <iana>])
        [--timeout <secs ≤ 600>] [--title <t>] [--goal <id>]   install a program the host runs for a goal, with no inference: the
        directory is copied, every put is a new version, a new version runs at once. In the command `{dir}` is the installed
        directory (a program in it goes by its name); the working directory is the job's own `data`, which upgrades leave alone.
        Exit 0 is ok; the last line of stdout may be JSON {summary, kind: transient|auth|program|budget, metrics}.
  goal job list | show <job_id> | run <job_id> [--wait [<secs>]] | log <job_id> [--run <run_id>] | enable | disable <job_id>
        | rollback <job_id> [--to <n>] | rm <job_id>   [--goal <id>; default: the calling goal session's]
  goal stats [--periods <n>]   per statistics period: activations and their decisions, tokens (yours, your work's, per
        activation), checks true / false / error, what the gate skipped
  goal check run [--script <file.ts>]   run the check script (or a draft) the way the host does: same Deno, read and
        network only, same ctx and state; nothing is recorded. Test a script with it before `goal check set`.
        Without a goal (a work that will create one): --script with --every | --cron, --timezone, --workspace, --path.
  goal check set [--script <file.ts> | --restore | --clear] [--every <secs ≥ 60> | --cron <expr>] [--timezone <iana>]
        [--context fresh|carry] --reason <t>
        the script each scheduled check runs (`export default async function check(ctx, state)` returning
        {run, reason?, state?, notify?: {title, message?, url?, level?}}; the host sends `notify` without an
        inference) and how often; `--restore` goes back to the package's script of a built-in goal;
        `--context`: whether your next activations start with their header alone (fresh) or with the history of the earlier ones (carry)
  notify send --title <t> [--message <text>] [--url <link>] [--level quiet|normal|timely|urgent] [--expires-in <dur>] [--key <k>]
         (tell the user something; the system picks the channel. --url: where opening it lands, e.g. a page or
          app made for this; something the user must answer goes in a goal's `questions`, not here)
  notify list [--open] [--any-source] [--session <sid>] [--goal <id>] | show <notify_id>
  notify answer <notify_id> (--option <value> | --text <t>) | ack <notify_id> | cancel <notify_id> [--reason <r>]
         (answer / ack: on the user's behalf, for a notification the user answered in this conversation;
          never one this session sent; exit 5 when it is closed already, 6 when it is not yours to answer)

  xagent todo   list <sid> [--json] | show <todo_id> --session <sid> [--report]   (a session's TodoList, read only)
  xagent notify list [--open] [--session <sid>] [--goal <id>] | show <id> | answer <id> (--option <v> | --text <t> | --dismiss)
              | ack <id> | dismiss <id> | cancel <id> [--reason <r>]     (the owner's side; --dev and tests)

identity and location (flags or environment):
  --session-context <path>  a session's .opendan/session.json (default: found above the current directory when
                       there is no $OPENDAN_SESSION_ID; on a node runtime, commands then go to AgentService)
  --agent <did>        [$OPENDAN_AGENT_DID]     --who <principal>  [$LIBOPENDAN_WHO]
  --agent-root <dir>   [$OPENDAN_AGENT_ROOT]    --state-url <url>  [$OPENDAN_AGENT_STATE_URL]
  --queue-dir <dir>    [$LIBOPENDAN_QUEUE_DIR]  development file queue; without it the zone's kmsg

exit codes: 0 completed | 1 failed | 2 bad arguments / configuration | 3 not finished (idle, open Turn, input_full, queue_missing)
            4 stopped | 5 busy | 6 blocked (not driver, unregistered, bind, runtime mismatch, recovery, readonly)
";

/// A failure with its exit code.
struct Fail {
    code: i32,
    msg: String,
}

type R<T> = Result<T, Fail>;

fn bad(msg: impl Into<String>) -> Fail {
    Fail {
        code: 2,
        msg: msg.into(),
    }
}

impl From<OpenDanError> for Fail {
    fn from(e: OpenDanError) -> Self {
        let code = match &e {
            OpenDanError::InvalidArgument(_)
            | OpenDanError::NotFound(_)
            | OpenDanError::Json { .. }
            | OpenDanError::SessionIdConflict(_)
            | OpenDanError::Channel(_) => 2,
            OpenDanError::InputFull { .. } | OpenDanError::QueueMissing { .. } => 3,
            OpenDanError::Busy { .. }
            | OpenDanError::RunBusy { .. }
            | OpenDanError::LeaseLost(_)
            | OpenDanError::GoalConflict(_)
            | OpenDanError::NotifyConflict(_) => 5,
            OpenDanError::GoalBudgetExhausted(_) => 3,
            OpenDanError::Forbidden(_) => 6,
            OpenDanError::NotDriver { .. }
            | OpenDanError::Unregistered(_)
            | OpenDanError::Bind(_)
            | OpenDanError::RuntimeMismatch { .. }
            | OpenDanError::RecoveryBlocked(_)
            | OpenDanError::SessionReadonly { .. } => 6,
            _ => 1,
        };
        Fail {
            code,
            msg: e.to_string(),
        }
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        bad(e.to_string())
    }
}

impl From<serde_json::Error> for Fail {
    fn from(e: serde_json::Error) -> Self {
        bad(e.to_string())
    }
}

/// Flags (options without a value) of every command.
const FLAGS: &[&str] = &[
    "no-run",
    "no-bridge",
    "detach-children",
    "report",
    "events",
    "active",
    "children",
    "interactive",
    "wait",
    "clear",
    "help",
    "start",
    "state",
    "revisions",
    "epochs",
    "schedule",
    "fresh-state",
    "carry-state",
    "allow-text",
    "available",
    "open",
    "any-source",
    "dismiss",
];

struct Args {
    pos: VecDeque<String>,
    opts: Vec<(String, Option<String>)>,
}

impl Args {
    /// `flags`: additional value-less options of the command being parsed.
    fn parse(argv: Vec<String>, flags: &[&str]) -> Self {
        let mut pos = VecDeque::new();
        let mut opts = Vec::new();
        let mut it = argv.into_iter();
        while let Some(a) = it.next() {
            match a.strip_prefix("--") {
                Some(name) if !name.is_empty() => {
                    let flag = FLAGS.contains(&name) || flags.contains(&name);
                    let val = if flag { None } else { it.next() };
                    opts.push((name.to_string(), val));
                }
                _ => pos.push_back(a),
            }
        }
        Self { pos, opts }
    }

    fn get(&self, name: &str) -> Option<String> {
        self.opts
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .and_then(|(_, v)| v.clone())
    }

    fn all(&self, name: &str) -> Vec<String> {
        self.opts
            .iter()
            .filter(|(n, _)| n == name)
            .filter_map(|(_, v)| v.clone())
            .collect()
    }

    fn has(&self, name: &str) -> bool {
        self.opts.iter().any(|(n, _)| n == name)
    }

    fn env_or(&self, name: &str, env: &str) -> Option<String> {
        self.get(name)
            .or_else(|| std::env::var(env).ok())
            .filter(|v| !v.is_empty())
    }

    fn next(&mut self, what: &str) -> R<String> {
        self.pos
            .pop_front()
            .ok_or_else(|| bad(format!("missing {what}")))
    }

    fn num<T: std::str::FromStr>(&self, name: &str) -> R<Option<T>> {
        self.get(name)
            .map(|v| v.parse().map_err(|_| bad(format!("bad --{name} {v}"))))
            .transpose()
    }
}

fn print(v: &impl serde::Serialize) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn list_label(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.replace('_', " ")))
        .unwrap_or_default()
}

fn inline_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn list_heading(name: &str, count: usize) {
    println!("{name} ({count}):");
    if count == 0 {
        println!("(none)");
    }
}

fn who(a: &Args) -> String {
    a.env_or("who", "LIBOPENDAN_WHO")
        .unwrap_or_else(|| "app:xagent@local".to_string())
}

fn file_or_inline(s: &str) -> R<String> {
    Ok(match s.strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path)?,
        None => s.to_string(),
    })
}

/// No queue client: sessions without an input queue can still be created
/// and driven; a session that has one needs `--queue-dir` or the zone's kmsg.
struct NoQueue;

#[async_trait::async_trait]
impl InputChannelFactory for NoQueue {
    async fn open(&self, cfg: &SessionConfig) -> crate::Result<Vec<Arc<dyn InputSource>>> {
        if cfg.channels.inputs.is_empty() {
            return Ok(Vec::new());
        }
        Err(OpenDanError::Channel(format!(
            "session {} has an input queue but this host has no queue client (--queue-dir, or run inside a BuckyOS zone)",
            cfg.session.session_id
        )))
    }

    fn queue_client(&self) -> Option<Arc<MsgQueueClient>> {
        None
    }
}

/// The process's connection to an agent: state, channels, identity.
struct Ctx {
    who: String,
    agent: Arc<dyn AgentStateClient>,
    channels: Arc<dyn InputChannelFactory>,
    waker: Arc<dyn Waker>,
    kevent: Option<Arc<buckyos_api::KEventClient>>,
}

/// `queue`: the command may need a queue client (posting, driving).
async fn ctx(a: &Args, agent_did: Option<String>, queue: bool) -> R<Ctx> {
    let who = who(a);
    let did = agent_did
        .or_else(|| a.env_or("agent", "OPENDAN_AGENT_DID"))
        .ok_or_else(|| bad("missing --agent (or $OPENDAN_AGENT_DID)"))?;
    let mut waker: Arc<dyn Waker> = Arc::new(PollWaker);
    let mut kevent = None;
    let (channels, client): (Arc<dyn InputChannelFactory>, Option<Arc<MsgQueueClient>>) =
        match a.env_or("queue-dir", "LIBOPENDAN_QUEUE_DIR") {
            Some(dir) => {
                let ch = Arc::new(KmsgChannels::dir(&dir)?);
                let client = ch.client();
                (ch, Some(client))
            }
            None if queue => match zone_clients().await {
                Some((client, kev)) => {
                    waker = Arc::new(KEventWaker::new(kev.clone()));
                    kevent = Some(kev);
                    (Arc::new(KmsgChannels::new(client.clone())), Some(client))
                }
                None => (Arc::new(NoQueue), None),
            },
            None => (Arc::new(NoQueue), None),
        };
    let hint = match (
        a.env_or("agent-root", crate::state::ENV_AGENT_ROOT),
        a.env_or("state-url", crate::state::ENV_AGENT_STATE_URL),
    ) {
        (Some(root), _) => Some(StateLocator::AgentRoot(PathBuf::from(root))),
        (None, Some(endpoint)) => Some(StateLocator::Krpc { endpoint }),
        (None, None) => None,
    };
    let agent = connect(
        &did,
        &who,
        ConnectOptions {
            hint,
            queue: client,
            waker: Some(waker.clone()),
        },
    )
    .await?;
    Ok(Ctx {
        who,
        agent,
        channels,
        waker,
        kevent,
    })
}

/// kmsg and kevent of the zone this process runs in, when there is one.
async fn zone_clients() -> Option<(Arc<MsgQueueClient>, Arc<buckyos_api::KEventClient>)> {
    if let Err(e) = agent_tool::xllm::ensure_buckyos_runtime().await {
        log::info!("no BuckyOS runtime ({e}); sessions with an input queue need --queue-dir");
        return None;
    }
    let rt = buckyos_api::get_buckyos_api_runtime().ok()?;
    let queue = rt.get_msg_queue_client().await.ok()?;
    let kevent = rt.get_kevent_client().await.ok()?;
    Some((Arc::new(queue), Arc::new(kevent)))
}

/// A session named by its directory or its id.
async fn locate(a: &Args, target: &str, queue: bool) -> R<(Ctx, SessionDir)> {
    if Path::new(target).join(STATE_DIR).is_dir() {
        let sd = SessionDir::open(target)?;
        let did = sd.config()?.session.agent_did;
        return Ok((ctx(a, Some(did), queue).await?, sd));
    }
    let c = ctx(a, None, queue).await?;
    let entry = c
        .agent
        .sessions()
        .lookup(target)
        .await?
        .ok_or_else(|| bad(format!("session {target} is not registered (and is not a session directory)")))?;
    let sd = SessionDir::open(&entry.location)?;
    Ok((c, sd))
}

fn parse_until(a: &Args) -> R<StopWhen> {
    Ok(match a.get("until").as_deref() {
        None | Some("turn") => StopWhen::TurnClosed,
        Some("finished") => StopWhen::Finished,
        Some("idle") => StopWhen::Idle,
        Some(s) if s.starts_with("outcomes:") => StopWhen::MaxOutcomes {
            n: s[9..].parse().map_err(|_| bad(format!("bad --until {s}")))?,
        },
        Some(s) => return Err(bad(format!("bad --until {s} (turn | finished | idle | outcomes:<n>)"))),
    })
}

fn parse_subscription(spec: &str) -> R<Subscription> {
    let err = || bad(format!("bad subscription `{spec}` (active|semi:object:<id>[#<event>] | semi:session:<sid>[:watch=f1,f2] | active|semi:timer:<name>)"));
    let (mode, rest) = spec.split_once(':').ok_or_else(err)?;
    let mode = match mode {
        "active" => SubscriptionMode::Active,
        "semi" => SubscriptionMode::Semi,
        _ => return Err(err()),
    };
    let (kind, rest) = rest.split_once(':').ok_or_else(err)?;
    let mut watch = Vec::new();
    let mut id_spec = spec.to_string();
    let source = match kind {
        "session" => {
            // Pulled session state is always observed; an Input needs a
            // persistent candidate, which only sub sessions have.
            if mode == SubscriptionMode::Active {
                return Err(bad(format!(
                    "`{spec}`: a session subscription is pulled from the registry and can only be semi; sub sessions report to their parent by themselves"
                )));
            }
            let (sid, w) = match rest.split_once(":watch=") {
                Some((sid, w)) => (sid, Some(w)),
                None => (rest, None),
            };
            watch = w
                .map(|w| w.split(',').map(str::to_string).collect())
                .unwrap_or_default();
            SubscriptionSource::Session {
                session_ref: sid.to_string(),
            }
        }
        "object" => {
            let (object, event) = rest.split_once('#').unwrap_or((rest, ""));
            // Events of an object are its kevents in this Zone (design/key url.md §7): an `obj://` URL, kept in its
            // canonical form; another Zone's objects have no event channel here yet.
            let object = buckyos_api::parse_object_url(object)
                .map_err(|e| bad(format!("`{spec}`: {e}")))?
                .to_string();
            crate::bridge::kevent::kevent_pattern(&object, event)
                .map_err(|e| bad(format!("`{spec}`: {object} has no events this Zone delivers ({e})")))?;
            id_spec = format!("{}:object:{object}#{event}", spec.split(':').next().unwrap_or_default());
            SubscriptionSource::ObjectEvent {
                object,
                event: event.to_string(),
            }
        }
        "timer" => SubscriptionSource::Timer {
            name: rest.to_string(),
        },
        _ => return Err(err()),
    };
    if rest.is_empty() {
        return Err(err());
    }
    Ok(Subscription {
        id: format!("sub-{}", crate::ids::h(&[id_spec.as_str()])),
        mode,
        source,
        watch,
    })
}

/// A message built by the construction helpers (`--msg` and its options).
fn msg_input(c: &Ctx, a: &Args, text: String) -> R<PostedInput> {
    let from = match a.get("from") {
        Some(d) => parse_did(&d)?,
        None => did_of_principal(&c.who)?,
    };
    let agent = parse_did(c.agent.agent_did())?;
    let mut msg = text_msg(&from, &agent, text);
    for att in a.all("attach") {
        let (id, name) = match att.split_once('=') {
            Some((id, name)) => (id.to_string(), Some(name.to_string())),
            None => (att.clone(), None),
        };
        let obj_id = ndn_lib::ObjId::new(&id).map_err(|e| {
            bad(format!("--attach takes the ObjId of a data object (register local files in the NamedStore first): {e}"))
        })?;
        msg = attach(msg, obj_id, name);
    }
    if let Some(r) = a.get("reply-to") {
        msg = reply_to(
            msg,
            ndn_lib::ObjId::new(&r).map_err(|e| bad(format!("--reply-to: {e}")))?,
        );
    }
    Ok(PostedInput::msg(&c.who, msg, MsgDelivery::default())?)
}

/// The Agent input a command line carries (`--msg`, `--msg-file`,
/// `--event`, `--json`): msg / event only — control goes through `ctl`.
fn agent_input(c: &Ctx, a: &Args) -> R<Option<PostedInput>> {
    let input = if let Some(src) = a.get("json") {
        let text = if src == "-" {
            std::io::read_to_string(std::io::stdin())?
        } else {
            std::fs::read_to_string(&src)?
        };
        PostedInput::from_json(serde_json::from_str(&text)?, &c.who)?
    } else if let Some(src) = a.get("event") {
        let mut v: Value = serde_json::from_str(&file_or_inline(&src)?)?;
        if v.get("type").is_none() {
            v = json!({ "type": "event", "key": v.get("key").cloned().unwrap_or(Value::Null), "payload": v });
        }
        PostedInput::from_json(v, &c.who)?
    } else if let Some(path) = a.get("msg-file") {
        msg_input(c, a, std::fs::read_to_string(path)?)?
    } else if let Some(t) = a.get("msg") {
        msg_input(c, a, t)?
    } else {
        return Ok(None);
    };
    if matches!(input.input, SessionInput::Control(_)) {
        return Err(bad(
            "control records are not Agent input: use `xagent ctl <sid> ...`",
        ));
    }
    Ok(Some(input))
}

fn host(c: &Ctx, a: &Args) -> R<HostDeps> {
    let mut options = RunnerOptions::default();
    if let Some(secs) = a.num::<u64>("max-wait")? {
        options.max_wait = Duration::from_secs(secs);
    }
    if let Some(ms) = a.num::<u64>("poll-ms")? {
        options.poll_interval = Duration::from_millis(ms.max(10));
    }
    let mut bridges: Vec<Arc<dyn EventBridge>> = Vec::new();
    if !a.has("no-bridge") {
        bridges.push(Arc::new(TimerBridge {
            agent: c.agent.clone(),
            who: c.who.clone(),
        }));
        if let Some(client) = &c.kevent {
            bridges.push(Arc::new(KEventBridge {
                client: client.clone(),
                agent: c.agent.clone(),
                who: c.who.clone(),
            }));
        }
    }
    // Commands run by `shell` reach the same queue and identity.
    if let Some(dir) = a.env_or("queue-dir", "LIBOPENDAN_QUEUE_DIR") {
        std::env::set_var("LIBOPENDAN_QUEUE_DIR", dir);
    }
    std::env::set_var("LIBOPENDAN_WHO", &c.who);
    let max_children = a.num::<usize>("max-children")?.unwrap_or(4);
    // A dispatch beyond what this host drives at once is refused, not queued.
    std::env::set_var(crate::todos::ENV_MAX_CHILDREN, max_children.to_string());
    Ok(HostDeps {
        who: c.who.clone(),
        agent: c.agent.clone(),
        inputs: c.channels.clone(),
        waker: c.waker.clone(),
        xllm: XllmDeps::default(),
        assembler: Arc::new(BehaviorAssembler::default()),
        session_cli: session_cli(),
        session_helpers: crate::runtime::bin_overlay::standard_helpers(
            std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent),
        ),
        app_tools: Vec::new(),
        context_windows: None,
        options,
        max_child_concurrency: max_children,
        bridges,
        outbound: None,
        objects: None,
        turn_tasks: None,
        notify: crate::notify::StateNotify::of(c.agent.clone()),
        share: None,
        runtime_id: a.get("runtime"),
        notifier: None,
    })
}

/// Exit code of a drive result (§8).
fn exit_code(r: &DriveResult) -> i32 {
    match r {
        DriveResult::TurnClosed { status, .. } => match status {
            TurnStatus::Completed => 0,
            TurnStatus::Failed | TurnStatus::BudgetExhausted => 1,
            TurnStatus::Stopped => 4,
        },
        DriveResult::Finished { outcome, .. } => match outcome {
            Some(Outcome::Failed) => 1,
            Some(Outcome::Stopped) => 4,
            _ => 0,
        },
        DriveResult::Idle { .. }
        | DriveResult::TurnOpen { .. }
        | DriveResult::OutcomesHandled { .. } => 3,
        DriveResult::Busy { .. } | DriveResult::RunBusy { .. } | DriveResult::LeaseLost => 5,
        DriveResult::NotDriver { .. }
        | DriveResult::Unregistered
        | DriveResult::BindFailed { .. }
        | DriveResult::RecoveryBlocked(_) => 6,
        DriveResult::Error { error, .. } => {
            match error.get("kind").and_then(Value::as_str).unwrap_or_default() {
                "invalid_argument" | "channel" | "json" => 2,
                "session_readonly" | "runtime_mismatch" | "bind_failed" | "recovery_blocked" => 6,
                "input_full" | "queue_missing" => 3,
                _ => 1,
            }
        }
    }
}

/// SIGINT of a driving command is a stop of the session it drives: the run
/// is interrupted and the Turn closes as stopped, through the same path as
/// a queued `stop`.
fn stop_on_sigint() -> StopSignal {
    let stop = StopSignal::default();
    let signal = stop.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            eprintln!("xagent: interrupted, stopping the session");
            signal.request();
        }
    });
    stop
}

async fn drive_and_report(c: &Ctx, a: &Args, sd: &SessionDir, created: bool) -> R<i32> {
    let until = parse_until(a)?;
    let h = host(c, a)?;
    let out = run_session(&h, sd, until, stop_on_sigint(), a.has("detach-children")).await;
    let mut v = serde_json::to_value(&out.result)?;
    if created {
        v["session_id"] = json!(sd.sid());
        v["path"] = json!(sd.path());
    }
    if !out.children.is_empty() {
        // Registered and committed; a resident host takes them over.
        v["children"] = json!(out.children);
    }
    if let DriveResult::RecoveryBlocked(b) = &out.result {
        eprintln!("xagent: recovery blocked: {b}");
    }
    print(&v);
    Ok(exit_code(&out.result))
}

async fn cmd_new(mut a: Args) -> R<i32> {
    let c = ctx(&a, None, true).await?;
    let class = a.get("class").unwrap_or_else(|| "work".to_string());
    let template = SessionTemplate::load(&class, c.agent.agent_root())?;
    if template.kind == SessionKind::Goal {
        return Err(bad(
            "a goal session belongs to a goal: create the goal with `xagent goal create`; its host creates the session",
        ));
    }
    let mut spec = template.spec(
        a.get("objective")
            .ok_or_else(|| bad("missing --objective"))?,
    );
    spec.idempotency_key = a.get("key");
    spec.prompt.llm_context = match a.get("llm-context") {
        None => json!({ "tools": { "enabled": true } }),
        Some(s) => serde_json::from_str(&file_or_inline(&s)?)?,
    };
    if let Some(b) = a.get("behavior") {
        spec.prompt.behavior = Some(b);
    }
    if let Some(names) = cmd_skills_arg(&a, "cmd-skill") {
        spec.prompt.cmd_skills = names;
    }
    spec.runtime.requirement.runtime_id = a.get("runtime");
    if let Some(ws) = a.get("workspace") {
        spec.workspace = Some(WorkspaceRef { workspace_id: ws, access: WorkspaceAccess::ReadWrite });
    }
    for s in a.all("subscribe") {
        spec.subscriptions.push(parse_subscription(&s)?);
    }
    template.settle_input(&mut spec);
    spec.freeze = true;
    let queued = spec.input_channel == Some(InputChannel::Queue);
    let first = agent_input(&c, &a)?;
    if !queued {
        // No queue: the first input is persisted with the configuration.
        spec.prompt.initial_inputs = first.iter().cloned().collect();
    }
    let parent = match (a.get("parent"), c.agent.agent_root()) {
        (Some(p), _) => PathBuf::from(p),
        (None, Some(root)) => root.join("sessions"),
        (None, None) => std::env::current_dir()?,
    };
    let sd = create_session(&parent, spec, c.agent.as_ref(), &c.who, c.channels.as_ref()).await?;
    if queued {
        if let Some(input) = &first {
            c.agent.sessions().post_input(sd.sid(), input).await?;
        }
    }
    if a.has("no-run") {
        print(&json!({ "session_id": sd.sid(), "path": sd.path(), "input_queue": queued }));
        return Ok(0);
    }
    // Not a session delivery any more: the input is in the session.
    a.opts.retain(|(n, _)| !matches!(n.as_str(), "msg" | "msg-file" | "event" | "json" | "runtime"));
    drive_and_report(&c, &a, &sd, true).await
}

async fn cmd_run(mut a: Args) -> R<i32> {
    let target = a.next("<session_dir|sid>")?;
    let (c, sd) = locate(&a, &target, true).await?;
    if let Some(input) = agent_input(&c, &a)? {
        if sd.config()?.channels.kmsg().is_none() {
            return Err(bad(format!(
                "session {} has no input queue: its inputs are given when it is created (`xagent new --msg`), or use a class with a queue",
                sd.sid()
            )));
        }
        c.agent.sessions().post_input(sd.sid(), &input).await?;
    }
    drive_and_report(&c, &a, &sd, false).await
}

async fn cmd_serve(mut a: Args) -> R<i32> {
    if a.pos.is_empty() {
        return Err(bad("missing <session_dir|sid>..."));
    }
    let first = a.pos.front().cloned().unwrap_or_default();
    let (c, sd) = locate(&a, &first, true).await?;
    let mut targets = vec![sd];
    a.pos.pop_front();
    while let Some(t) = a.pos.pop_front() {
        let sd = if Path::new(&t).join(STATE_DIR).is_dir() {
            SessionDir::open(&t)?
        } else {
            let e = c
                .agent
                .sessions()
                .lookup(&t)
                .await?
                .ok_or_else(|| bad(format!("session {t} is not registered")))?;
            SessionDir::open(&e.location)?
        };
        targets.push(sd);
    }
    let h = host(&c, &a)?;
    let idle = a.num::<u64>("idle-unload")?.map(Duration::from_secs);
    // SIGINT ends the hosting, not the sessions: their committed state
    // stays and another host takes them over.
    let served = tokio::select! {
        r = serve(&h, targets, StopSignal::default(), idle) => r,
        _ = tokio::signal::ctrl_c() => {
            eprintln!("xagent: interrupted, hosting ends (sessions keep their committed state)");
            print(&json!({ "kind": "interrupted" }));
            return Ok(4);
        }
    };
    let code = served.iter().map(|(_, r)| exit_code(r)).max().unwrap_or(0);
    print(&served
        .iter()
        .map(|(sid, r)| {
            let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
            v["session_id"] = json!(sid);
            v
        })
        .collect::<Vec<_>>());
    Ok(code)
}

/// `agent-session task state|cancel <task_id>`: the task tools of the run
/// this shell command belongs to, through its task bridge. There is no
/// `wait`: the session follows the task and brings its end back as input
/// (simple Work Session TODO §3.10).
fn task_op(word: &str) -> R<agent_tool::task_bridge::TaskOp> {
    use agent_tool::task_bridge::TaskOp;
    match word {
        "state" => Ok(TaskOp::State),
        "cancel" => Ok(TaskOp::Cancel),
        "wait" => Err(bad(
            "there is no `task wait`: the task's end comes back to you as input with its full result; reply or go on with other work meanwhile (`task state <task_id>` checks it now)",
        )),
        other => Err(bad(format!("task takes state | cancel, not `{other}`"))),
    }
}

async fn cmd_task(mut a: Args) -> R<i32> {
    use agent_tool::task_bridge::{call, TaskBridgeRequest, ENV_TASK_ENDPOINT};
    let op = task_op(&a.next("state | cancel")?)?;
    let task_id = a.next("<task_id>")?;
    let wait_ms = None;
    let endpoint = std::env::var(ENV_TASK_ENDPOINT)
        .ok()
        .filter(|e| !e.is_empty())
        .ok_or_else(|| {
            bad(format!(
                "no task bridge here (${ENV_TASK_ENDPOINT}): run it through the shell tool of the run whose task it is"
            ))
        })?;
    let resp = call(&endpoint, &TaskBridgeRequest { op, task_id, wait_ms })
        .await
        .map_err(|msg| Fail { code: 1, msg })?;
    println!("{}", resp.text);
    Ok(resp.exit_code())
}

fn env_sid() -> Option<String> {
    std::env::var("OPENDAN_SESSION_ID").ok().filter(|s| !s.is_empty())
}

/// The tool call this command runs for: xllm's variable on the agent's own
/// machine, the Node Executor's operation call id on a node.
fn env_call_id() -> Option<String> {
    [agent_tool::llm_bash::ENV_CALL_ID, buckyos_api::ENV_EXECUTOR_CALL_ID]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|c| !c.is_empty()))
}

async fn cmd_post(mut a: Args) -> R<i32> {
    let sid = a.next("<sid>")?;
    let c = ctx(&a, None, true).await?;
    let input = agent_input(&c, &a)?.ok_or_else(|| bad("post needs --msg or --json"))?;
    let idx = c.agent.sessions().post_input(&sid, &input).await.map_err(|e| match e {
        OpenDanError::Channel(m) if m.contains("no input queue") => bad(format!(
            "{m}: its inputs are given when it is created, or use a class with a queue"
        )),
        e => e.into(),
    })?;
    print(&json!({ "posted": idx, "key": input.key }));
    Ok(0)
}

const CTL_COMMANDS: &[&str] = &[
    "stop", "pause", "resume", "decide", "subscribe", "unsubscribe", "activity", "perceive",
    "reply-mode",
];

async fn cmd_ctl(mut a: Args) -> R<i32> {
    let first = a.next("<sid> | <command>")?;
    let (sid, cmd) = if CTL_COMMANDS.contains(&first.as_str()) {
        (
            env_sid().ok_or_else(|| bad("missing <sid> (or $OPENDAN_SESSION_ID)"))?,
            first,
        )
    } else {
        (first, a.next("stop | pause | resume | decide | subscribe | unsubscribe | activity | perceive | reply-mode")?)
    };
    let c = ctx(&a, None, true).await?;
    let given_key = a.get("key");
    let key = |prefix: &str| {
        given_key
            .clone()
            .unwrap_or_else(|| format!("{prefix}-{}", uuid::Uuid::new_v4().simple()))
    };
    let (key, command) = match cmd.as_str() {
        "stop" => {
            let scope = match a.get("scope").as_deref() {
                None | Some("session") => StopScope::Session,
                Some("turn") => StopScope::Turn,
                Some("archive") => StopScope::Archive,
                Some(s) => return Err(bad(format!("bad --scope {s} (session | turn | archive)"))),
            };
            (key("stop"), ControlCommand::Stop { reason: a.get("reason"), scope })
        }
        "pause" => (key("pause"), ControlCommand::Pause { reason: a.get("reason") }),
        "resume" => (key("resume"), ControlCommand::Resume { reason: a.get("reason") }),
        "decide" => {
            let decision = a.next("accept|discard")?;
            if !matches!(decision.as_str(), "accept" | "discard") {
                return Err(bad(format!("decide takes accept | discard, not `{decision}`")));
            }
            let entry = c
                .agent
                .sessions()
                .lookup(&sid)
                .await?
                .ok_or_else(|| bad(format!("session {sid} is not registered")))?;
            if entry.input_queue.is_none() {
                // No queue, no drive that would apply it: decided directly,
                // under the session's lock, by its driver.
                let acceptance = crate::api::decide_unqueued(
                    c.agent.as_ref(),
                    &c.who,
                    &sid,
                    &decision,
                    a.get("note").as_deref(),
                )
                .await?;
                print(&json!({ "session_id": sid, "acceptance": acceptance }));
                return Ok(0);
            }
            (
                key("decide"),
                ControlCommand::Decide {
                    decision,
                    by: c.who.clone(),
                    note: a.get("note"),
                },
            )
        }
        "subscribe" => (
            key("subscribe"),
            ControlCommand::Subscribe {
                subscription: parse_subscription(&a.next("<spec>")?)?,
            },
        ),
        "unsubscribe" => (
            key("unsubscribe"),
            ControlCommand::Unsubscribe { id: a.next("<id>")? },
        ),
        "activity" => {
            let touch = a
                .all("touch")
                .into_iter()
                .map(|t| Touching {
                    kind: if t.starts_with("artifact:") { "artifact" } else { "path" }.into(),
                    target: t,
                    mode: "write".into(),
                    since_ms: crate::now_ms(),
                })
                .collect();
            (
                key("activity"),
                ControlCommand::Activity {
                    summary: a.get("summary"),
                    touch,
                    clear: a.has("clear"),
                },
            )
        }
        "perceive" => (
            key("perc"),
            ControlCommand::Perceive {
                kind: a.get("kind").unwrap_or_else(|| "observation".into()),
                summary: a.next("<text>")?,
                tags: a.all("tag"),
                objects: a.all("object"),
                subjects: a.all("subject"),
                cites: a.all("cite"),
                source: a.get("source"),
                occurred_at: a.get("occurred-at"),
                suggested_kind: a.get("suggest"),
                memory_intent: if a.has("explicit") { Some("explicit".into()) } else { a.get("intent") },
                mentions: a.all("mention"),
            },
        ),
        "reply-mode" => {
            let mode = match a.next("compat | schema")?.as_str() {
                "compat" => ReplyMode::Compat,
                "schema" => ReplyMode::Schema,
                other => return Err(bad(format!("reply-mode takes compat | schema, not `{other}`"))),
            };
            (key("reply-mode"), ControlCommand::ReplyMode { mode })
        }
        other => return Err(bad(format!("unknown control `{other}`"))),
    };
    let input = PostedInput::control(&c.who, key, command);
    let idx = c.agent.sessions().post_input(&sid, &input).await.map_err(|e| match e {
        OpenDanError::Channel(m) if m.contains("no input queue") => bad(format!(
            "{m}: without a queue only `decide` is available (stop = interrupt the process that drives it)"
        )),
        e => e.into(),
    })?;
    print(&json!({ "posted": idx, "key": input.key }));
    Ok(0)
}

async fn cmd_status(mut a: Args) -> R<i32> {
    let target = a.next("<sid>")?;
    let (c, sd) = locate(&a, &target, false).await?;
    let n: usize = a.num("worklog")?.unwrap_or(0);
    let view = crate::read_session(c.agent.as_ref(), sd.sid(), false, a.has("report"), n).await?;
    let mut v = serde_json::to_value(&view)?;
    let state = sd.state()?;
    v["turn"] = json!({ "seq": state.turn_seq, "completed": state.turns_completed, "open": state.open_turn });
    v["holder"] = serde_json::to_value(sd.holder())?;
    if a.has("run") {
        let run_id = state.live_run.as_ref().map(|l| l.run_id.clone()).or(state.last_run.clone());
        v["run"] = match run_id {
            Some(id) => sd
                .runs()
                .record(&id)
                .ok()
                .map(|r| json!({
                    "run_id": r.run_id, "status": r.status, "handover": r.handover,
                    "host_commit_pending": r.host_commit_pending, "usage": r.usage,
                    "in_flight": sd.runs().in_flight(&id).ok().flatten().map(|c| c.call_id),
                    "live": state.live_run.is_some(),
                }))
                .unwrap_or(Value::Null),
            None => Value::Null,
        };
    }
    if a.has("events") {
        let injected: Vec<Value> = sd
            .worklog()
            .recent(state.worklog.committed_bytes, 200)?
            .into_iter()
            .filter_map(|(_, e)| match e.body {
                WorklogBody::TurnStarted { events, input_seq, turn, .. }
                | WorklogBody::InputBatch { events, input_seq, turn, .. }
                    if !events.is_empty() =>
                {
                    Some(json!({ "turn": turn, "input_seq": input_seq, "events": events }))
                }
                _ => None,
            })
            .take(8)
            .collect();
        v["events"] = json!({ "pending": state.pending_events, "watched_tasks": state.watched_tasks, "recently_injected": injected });
    }
    print(&v);
    Ok(0)
}

async fn cmd_list(a: Args) -> R<i32> {
    let c = ctx(&a, None, false).await?;
    if a.has("active") {
        print(&c.agent.activity().active(None, 50).await?);
    } else {
        print(&c.agent.sessions().query(&RegistryQuery::default()).await?);
    }
    Ok(0)
}

async fn cmd_behaviors(a: Args) -> R<i32> {
    if let Some(target) = a.get("frozen") {
        let (_, sd) = locate(&a, &target, false).await?;
        let cfg = sd.config()?;
        print(&json!({
            "session_id": sd.sid(),
            "entry": cfg.prompt.behavior,
            "frozen": cfg.prompt.frozen,
            "entries": cfg.extensions.get("opendan").and_then(|o| o.get("behaviors")),
        }));
        return Ok(0);
    }
    let c = ctx(&a, None, false).await?;
    let catalog = c.agent.behaviors();
    print(&json!({ "revision": catalog.revision().await?, "behaviors": catalog.list().await? }));
    Ok(0)
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

async fn cmd_xllm(mut a: Args) -> R<i32> {
    let target = a.next("<sid>")?;
    let (_, sd) = locate(&a, &target, false).await?;
    if sd.config()?.workspace_binding.is_some() {
        return Err(bad("managed workspace runs require `xagent run` for binding verification and writer coordination"));
    }
    let state = sd.state()?;
    let run_id = a
        .get("run")
        .or_else(|| state.live_run.as_ref().map(|l| l.run_id.clone()))
        .ok_or_else(|| bad(format!("session {} has no live run to hand to xllm", sd.sid())))?;
    let record = sd.runs().record(&run_id)?;
    let command = format!(
        "xllm --resume --run {} --runs-dir {} --dir {}",
        shell_quote(&run_id),
        shell_quote(&sd.runs_dir().display().to_string()),
        shell_quote(&record.workdir),
    );
    // Why xllm would refuse it, as far as it can be told from the record.
    let mut blockers = Vec::new();
    if record.host_commit_pending.is_some() {
        blockers.push("an input batch is not committed to the session yet (host_commit_pending)");
    }
    if record.handover.is_some() {
        blockers.push("the run stopped at a behavior hand-over; only the session commits the transfer");
    }
    if record.status.is_terminal() {
        blockers.push("the run is finished");
    }
    print(&json!({ "run_id": run_id, "status": record.status, "command": command, "blockers": blockers }));
    Ok(0)
}

fn cmd_schema(mut a: Args) -> R<i32> {
    let out = PathBuf::from(a.next("<dir>")?);
    std::fs::create_dir_all(&out)?;
    for (name, schema) in crate::protocol::json_schemas() {
        let p = out.join(format!("{name}.schema.json"));
        std::fs::write(&p, serde_json::to_vec_pretty(&schema)?)?;
        println!("{}", p.display());
    }
    Ok(0)
}

// ---- commands of a session's own shell (layer ② session tools) ----

/// `recall <words>... [--object <path>]... [--alias <name>]... [--limit <n>]
/// [--json]` and `recall --read <ref> [--json]`: the session's active Memory
/// query (§6.3). Who asks is the session the shell belongs to (its host
/// binds it), never an argument: what it may see is that session's.
async fn cmd_recall(a: Args) -> R<i32> {
    let sid = env_sid().ok_or_else(|| {
        bad("recall runs in a session's shell ($OPENDAN_SESSION_ID): what it may see is that session's")
    })?;
    let c = ctx(&a, None, false).await?;
    if let Some(reference) = a.get("read") {
        let v = c.agent.cognition().read(&sid, &reference).await?;
        if a.has("json") {
            print(&v);
        } else {
            print!("{}", render_memory_read(&v));
        }
        return Ok(0);
    }
    let words: Vec<String> = a.pos.iter().map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
    // Every word is a tag too; one a tag cannot be is only text.
    let tags: Vec<String> = words
        .iter()
        .filter(|w| agent_tool::agent_memory::normalize_tags(std::slice::from_ref(*w)).is_ok())
        .cloned()
        .collect();
    let q = crate::memory::MemoryQuery {
        text: Some(words.join(" ")).filter(|t| !t.is_empty()),
        tags,
        objects: a.all("object"),
        aliases: a.all("alias"),
        // Notes not yet consolidated come back too, apart (§6.3.1).
        include_recent_perceptions: true,
        limit: a.num("limit")?.unwrap_or(10),
        ..Default::default()
    };
    let r = c.agent.cognition().query(&sid, &q).await?;
    if a.has("json") {
        print(&r);
    } else {
        print!("{}", render_query(&r));
    }
    Ok(0)
}

/// The answer of `recall`, in the lines a batch's background uses.
fn render_query(r: &crate::memory::QueryResult) -> String {
    use crate::memory::{Change, ChangeKind, RecallStatus};
    use crate::runner::memory_batch::line;
    if let Some(note) = &r.note {
        return format!("nothing found: {note}\n");
    }
    if r.status == RecallStatus::NotTriggered {
        return "nothing to look up by: give words, tags, --object or --alias\n".into();
    }
    let corrections: std::collections::BTreeMap<String, String> = r
        .corrections
        .iter()
        .map(|h| (h.reference.clone(), h.summary.clone()))
        .collect();
    let lines = |hints: &[crate::memory::Hint]| -> String {
        hints
            .iter()
            .map(|h| {
                let c = Change { kind: ChangeKind::Recalled, hint: h.clone() };
                format!("- {}\n", line(&c, &corrections).text)
            })
            .collect()
    };
    let mut out = String::new();
    out.push_str(&format!("cognitions ({}{}):\n", r.cognitions.len(), if r.next_cursor.is_some() { ", more with a larger --limit" } else { "" }));
    out.push_str(&lines(&r.cognitions));
    if r.cognitions.is_empty() {
        out.push_str("- none found (that is not \"never said\": try other words, or --object)\n");
    }
    out.push_str(&format!(
        "noted, not yet consolidated ({}; not conclusions, the consolidation may still change or drop them):\n",
        r.recent_perceptions.len()
    ));
    out.push_str(&lines(&r.recent_perceptions));
    let more = r.pending_in_scope.saturating_sub(r.recent_perceptions.len());
    if more > 0 {
        out.push_str(&format!("({more} more notes in range wait for consolidation and did not match)\n"));
    }
    for a in &r.ambiguous_aliases {
        out.push_str(&format!(
            "ambiguous: `{}` could be {} — ask, or pass --object\n",
            a.alias,
            a.candidates
                .iter()
                .map(|c| format!("{} ({})", c.canonical_name, c.object_id))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(t) = &r.last_consolidated_at {
        out.push_str(&format!("last consolidation: {t}\n"));
    }
    out.push_str("Read one in full (where it comes from, its revisions): recall --read <ref>\n");
    out
}

/// `recall --read <ref>`: a cognition with its evidence and revisions, or a
/// note with its state.
fn render_memory_read(v: &crate::memory::MemoryRead) -> String {
    use crate::memory::{Change, ChangeKind, MemoryRead};
    use crate::runner::memory_batch::line;
    let mut out = String::new();
    match v {
        MemoryRead::Cognition { cognition, provenance } => {
            let corrections: std::collections::BTreeMap<String, String> = cognition
                .corrections
                .iter()
                .map(|h| (h.reference.clone(), h.summary.clone()))
                .collect();
            let c = Change { kind: ChangeKind::Recalled, hint: cognition.hint.clone() };
            out.push_str(&format!("{}\n", line(&c, &corrections).text));
            out.push_str(&format!(
                "status: {} (current revision {}, {})\n",
                cognition.item.status, cognition.current_revision, cognition.current_status
            ));
            if !provenance.current_basis.is_empty() {
                out.push_str("evidence:\n");
                for b in &provenance.current_basis {
                    out.push_str(&format!(
                        "- {}{}{}\n",
                        b.content,
                        b.occurred_at.as_ref().map(|t| format!(" ({t})")).unwrap_or_default(),
                        b.event_ref.as_ref().map(|e| format!(" [source {e}]")).unwrap_or_default()
                    ));
                }
            }
            if provenance.revisions.len() > 1 {
                out.push_str("revisions:\n");
                for r in &provenance.revisions {
                    out.push_str(&format!("- @{} {} {}: {}\n", r.revision, r.status, r.noticed_at, r.statement));
                }
            }
            if !provenance.absorbed.is_empty() {
                out.push_str(&format!("consolidated from notes: {}\n", provenance.absorbed.join(", ")));
            }
        }
        MemoryRead::Perception { perception } => {
            let c = Change { kind: ChangeKind::Recalled, hint: perception.hint.clone() };
            out.push_str(&format!("{}\n", line(&c, &Default::default()).text));
        }
    }
    out
}

fn brief(e: &RegistryEntry) -> Value {
    let mut v = json!({
        "session_id": e.session_id, "class": e.class, "objective": e.objective,
        "run_state": e.status.run_state, "outcome": e.status.outcome,
        "acceptance": e.status.acceptance, "one_line_status": e.status.one_line_status,
        "needs_input": e.status.needs_input, "paused": e.status.paused,
        "pending_decision": e.status.pending_decision,
        "parent": e.origin.as_ref().and_then(|o| o.parent_session.clone()),
    });
    if let Some(w) = &e.workspace {
        v["workspace"] = json!(w.workspace_id);
    }
    if e.status.run_state == RunState::Finished {
        v["ended_at_ms"] = json!(e.status.updated_at_ms);
    }
    // A UI session's objective is its design intent: whose conversation it
    // is shows in its route key, what it is about in its topic.
    if let Some(route) = &e.route_key {
        v["route_key"] = json!(route);
    }
    if let Some(topic) = &e.status.topic {
        v["topic"] = json!(topic);
    }
    v
}

/// `sessions --finished <n>`: at most this many.
const MAX_FINISHED: usize = 20;

async fn cmd_sessions(a: Args) -> R<i32> {
    let c = ctx(&a, None, false).await?;
    let mut entries = if a.has("children") {
        let me = env_sid()
            .or_else(|| a.get("of"))
            .ok_or_else(|| bad("--children needs the calling session ($OPENDAN_SESSION_ID or --of <sid>)"))?;
        c.agent.sessions().children_of(&[me]).await?
    } else {
        c.agent.sessions().query(&RegistryQuery::default()).await?
    };
    let finished: Option<usize> = a.num("finished")?;
    if a.has("finished") {
        if a.has("active") {
            return Err(bad("--finished and --active exclude each other"));
        }
        let n = finished
            .filter(|n| (1..=MAX_FINISHED).contains(n))
            .ok_or_else(|| bad(format!("--finished takes how many (1-{MAX_FINISHED})")))?;
        entries.retain(|e| e.status.run_state == RunState::Finished);
        entries.sort_by_key(|e| std::cmp::Reverse(e.status.updated_at_ms));
        entries.truncate(n);
    }
    if a.has("active") {
        entries.retain(|e| e.status.run_state != RunState::Finished);
    }
    if a.has("json") {
        print(&entries.iter().map(brief).collect::<Vec<_>>());
    } else {
        list_heading("Sessions", entries.len());
        for e in &entries {
            let mut status = vec![inline_text(&e.class), e.status.run_state.as_str().to_string()];
            if let Some(outcome) = e.status.outcome {
                status.push(list_label(outcome));
            }
            println!("- {} [{}]: {}", e.session_id, status.join(", "), inline_text(&e.objective));
            if !e.status.one_line_status.trim().is_empty() {
                println!("  Status: {}", inline_text(&e.status.one_line_status));
            }
            if finished.is_some() {
                let (at, _) = crate::runner::background::local_time(e.status.updated_at_ms, None);
                println!("  Ended: {at}");
            }
            if let Some(topic) = &e.status.topic {
                println!("  Topic: {}", inline_text(&topic.title));
            }
            if e.status.needs_input {
                println!("  Needs input: agent-session post {} --msg <text>", e.session_id);
            }
            if let Some(source) = e.status.paused {
                println!("  Paused ({})", source.as_str());
            }
            if e.status.acceptance != Acceptance::NotApplicable {
                println!("  Acceptance: {}", list_label(e.status.acceptance));
            }
            if e.status.pending_decision.is_some() {
                println!("  Decision needed: agent-session read-session {}", e.session_id);
            }
            if let Some(workspace) = &e.workspace {
                println!("  Workspace: {}", workspace.workspace_id);
            }
            if let Some(parent) = e.origin.as_ref().and_then(|o| o.parent_session.as_deref()) {
                println!("  Parent: {parent}");
            }
        }
    }
    Ok(0)
}

async fn cmd_read_session(mut a: Args) -> R<i32> {
    let sid = a.next("<sid>")?;
    let c = ctx(&a, None, false).await?;
    if a.has("turn") || a.has("after") || a.has("before") {
        let range = crate::api::RecordRange {
            turn: a.num("turn")?,
            after: a.num("after")?,
            before: a.num("before")?,
            limit: a.num("limit")?.unwrap_or(20),
        };
        if range.turn == Some(0) || (range.after.is_some() && range.before.is_some()) {
            return Err(bad("read-session takes --turn <n ≥ 1> and one of --after / --before"));
        }
        print(&crate::api::read_session_records(c.agent.as_ref(), &sid, &range).await?);
        return Ok(0);
    }
    let n: usize = a.num("worklog")?.unwrap_or(0);
    // The agent's own side: `agent_access = status_only` is honoured.
    print(&crate::read_session(c.agent.as_ref(), &sid, true, a.has("report"), n).await?);
    Ok(0)
}

async fn cmd_artifact(mut a: Args) -> R<i32> {
    let sub = a.next("head <aid> | list")?;
    let c = ctx(&a, None, false).await?;
    match sub.as_str() {
        "head" => print(&c.agent.artifacts().head(&a.next("<aid>")?).await?),
        "list" => print(&c.agent.artifacts().list().await?),
        // Versions are registered by the session's driver when it finishes.
        other => return Err(bad(format!("artifact {other}: only `head <aid>` and `list` are available"))),
    }
    Ok(0)
}

/// A simple work a conversation starts takes the user's additions while it
/// runs.
async fn simple_of_a_conversation(c: &Ctx, a: &Args, parent: &str) -> R<bool> {
    if a.get("behavior").as_deref() != Some(crate::todos::WORK_BEHAVIOR)
        || c.channels.queue_client().is_none()
    {
        return Ok(false);
    }
    Ok(c.agent
        .sessions()
        .lookup(parent)
        .await?
        .is_some_and(|e| e.kind == SessionKind::Ui))
}

async fn cmd_create_worksession(a: Args) -> R<i32> {
    let parent = env_sid()
        .or_else(|| a.get("parent-session"))
        .ok_or_else(|| bad("create-worksession runs inside a session ($OPENDAN_SESSION_ID)"))?;
    let c = ctx(&a, None, true).await?;
    // The creating call: the idempotency key of the sub session.
    let call = match (env_call_id(), a.get("key")) {
        (Some(call_id), None) => {
            let run = c
                .agent
                .sessions()
                .lookup(&parent)
                .await?
                .and_then(|e| SessionDir::open(&e.location).ok())
                .and_then(|sd| sd.state().ok())
                .and_then(|s| s.live_run.map(|l| l.run_id))
                .unwrap_or_default();
            Some((run, call_id))
        }
        _ => None,
    };
    let context_recent = match a.get("context").as_deref() {
        None | Some("none") => 0,
        Some(s) => s
            .strip_prefix("recent:")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| bad(format!("bad --context {s} (recent:<n> | none)")))?,
    };
    let report = match a.get("report").as_deref() {
        None | Some("final") => ReportMode::Final,
        Some("progress") => ReportMode::Progress,
        Some("none") => ReportMode::None,
        Some(s) => return Err(bad(format!("bad --report {s} (final | progress | none)"))),
    };
    if a.has("wait") {
        return Err(bad(
            "there is no --wait: the sub session's end (or what it needs) comes back to you as input; reply without tool calls to end this Turn meanwhile",
        ));
    }
    let title = a
        .get("title")
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| bad("missing --title (a short name of the work)"))?;
    // A long text is written to a file first and passed as `@<path>` (prompt
    // review TODO P1-5): a shell argument invites telegram style.
    let text_arg = |flag: &str, v: &str| -> R<String> {
        match v.strip_prefix('@') {
            Some(path) => std::fs::read_to_string(path).map_err(|e| {
                bad(format!("--{flag} @{path}: cannot read {path}: {e} (a value starting with @ names a file)"))
            }),
            None => Ok(v.to_string()),
        }
    };
    let objective = text_arg("objective", &a.get("objective").ok_or_else(|| bad("missing --objective"))?)?;
    if objective.trim().is_empty() {
        return Err(bad("--objective is empty"));
    }
    let msgs = a.all("msg").iter().map(|m| text_arg("msg", m)).collect::<R<Vec<_>>>()?;
    let sub = SubSessionSpec {
        objective,
        title: Some(title),
        msgs,
        attachments: a
            .all("attach")
            .into_iter()
            .map(|att| match att.split_once('=') {
                Some((id, name)) => (id.to_string(), Some(name.to_string())),
                None => (att, None),
            })
            .collect(),
        context_recent,
        class: a.get("class"),
        behavior: a.get("behavior"),
        cmd_skills: cmd_skills_arg(&a, "cmd-skill"),
        workspace: match a.get("workspace").as_deref() {
            None | Some("inherit") => SubWorkspace::Inherit,
            Some("none") => SubWorkspace::None,
            Some(id) => SubWorkspace::Id(id.to_string()),
        },
        runtime_id: a.get("runtime").filter(|r| r != "inherit"),
        model: a.get("model"),
        report,
        interactive: a.has("interactive"),
        queued: false,
        reads_messages: simple_of_a_conversation(&c, &a, &parent).await?,
        call,
        key: a.get("key"),
    };
    let sd = create_sub_session(c.agent.as_ref(), &c.who, &parent, sub, c.channels.as_ref()).await?;
    let model = sd.config()?.session.model;
    print(&json!({ "session_id": sd.sid(), "status": "created", "path": sd.path(), "model": model }));
    Ok(0)
}

/// `copy --from <end> --to <end> [--replace]` | `copy status|cancel <id>` |
/// `copy list`: one file between the session's runtimes (primary-runtime
/// TODO §4); `<end>` is `session:<path>`, `workspace:<path>` or
/// `<runtime_id>:<absolute path>`. Exit 0 committed, 1 failed, 4 cancelled.
async fn cmd_copy(mut a: Args) -> R<i32> {
    let sid = env_sid().ok_or_else(|| bad("copy runs inside a session ($OPENDAN_SESSION_ID)"))?;
    let c = ctx(&a, None, false).await?;
    let entry = c
        .agent
        .sessions()
        .lookup(&sid)
        .await?
        .ok_or_else(|| bad(format!("session {sid} is not registered")))?;
    let sd = SessionDir::open(&entry.location)?;
    let record = match a.pos.front().map(String::as_str) {
        Some("status") => {
            a.next("status")?;
            crate::transfer::status(&sd, &a.next("<transfer_id>")?)?
        }
        Some("cancel") => {
            a.next("cancel")?;
            crate::transfer::request_cancel(&sd, &a.next("<transfer_id>")?)?
        }
        Some("list") => {
            print(&crate::transfer::list(&sd)?);
            return Ok(0);
        }
        Some(other) => return Err(bad(format!("copy takes --from/--to, status, cancel or list, not `{other}`"))),
        None => {
            let end = |flag: &str| -> R<crate::transfer::Endpoint> {
                a.get(flag)
                    .ok_or_else(|| bad(format!("missing --{flag} <session|workspace|runtime_id>:<path>")))?
                    .parse()
                    .map_err(|e: OpenDanError| bad(e.to_string()))
            };
            let req = crate::transfer::CopyRequest {
                from: end("from")?,
                to: end("to")?,
                replace: a.has("replace"),
                call_id: env_call_id(),
            };
            crate::transfer::copy(c.agent.as_ref(), &sd, &req).await?
        }
    };
    print(&record);
    Ok(record.exit_code())
}

/// `--cmd-skill <name>` (repeatable, or `a,b`). `None`: not given.
fn cmd_skills_arg(a: &Args, flag: &str) -> Option<Vec<String>> {
    let names: Vec<String> = a
        .all(flag)
        .iter()
        .flat_map(|v| v.split(',').map(|x| x.trim().to_string()))
        .filter(|x| !x.is_empty())
        .collect();
    (!names.is_empty()).then_some(names)
}

// ---------------------------------------------------------------------------
// skill — the agent's skills (cmd_skills / goal_skills)
// ---------------------------------------------------------------------------

fn skill_kind(a: &Args) -> R<Option<SkillKind>> {
    match a.get("kind").as_deref() {
        None => Ok(None),
        Some(k) => SkillKind::parse(k).map(Some).ok_or_else(|| bad(format!("bad --kind {k} (work | plan | goal)"))),
    }
}

/// `skill list [--kind work|plan|goal] [--scope ui|work] [--all] [--stats] [--json]` / `skill status` /
/// `skill revise` / `skill add`: the agent's skills. Installing, removing, disabling and the UI set are the owner's (the Skills page,
/// `buckyos skill …`). A new session takes the manuals as they are when it is created; running sessions keep theirs.
async fn cmd_skill_status(c: &Ctx, a: &Args) -> R<i32> {
    let report = c.agent.behaviors().skills_status(a.get("runtime").as_deref()).await?;
    if a.has("json") {
        print(&report);
        return Ok(0);
    }
    println!("runtime {}", report["runtime_id"].as_str().unwrap_or(""));
    for skill in report["skills"].as_array().cloned().unwrap_or_default() {
        let status = &skill["commands"];
        let state = if let Some(unmet) = skill["unmet"].as_str() {
            format!("not available here: {unmet}")
        } else {
            match status["state"].as_str() {
                Some("ready") => "ready".to_string(),
                Some("ready_system") => "ready (system)".to_string(),
                _ => {
                    let missing: Vec<String> = status["commands"]
                        .as_object()
                        .map(|c| c.iter().filter(|(_, v)| v["present"] == false).map(|(k, _)| k.clone()).collect())
                        .unwrap_or_default();
                    let packages: Vec<&str> = status["recommended_packages"].as_array().map(|p| p.iter().filter_map(|x| x["id"].as_str()).collect()).unwrap_or_default();
                    let advice = if packages.is_empty() { String::new() } else { format!("; extension package: {}", packages.join(", ")) };
                    format!("partial (missing {}{advice})", missing.join(", "))
                }
            }
        };
        let off = skill["off"].as_str().map(|why| format!(" — OFF: {why}")).unwrap_or_default();
        println!("{:<24} {state}{off}", skill["name"].as_str().unwrap_or(""));
    }
    Ok(0)
}

async fn cmd_skill(mut a: Args) -> R<i32> {
    let sub = a.next("list | status | revise | add")?;
    let c = ctx(&a, None, false).await?;
    match sub.as_str() {
        "status" => return cmd_skill_status(&c, &a).await,
        "list" => {
            let scope = match a.get("scope").as_deref() {
                None => None,
                Some("ui") => Some(true),
                Some("work") => Some(false),
                Some(s) => return Err(bad(format!("bad --scope {s} (ui | work)"))),
            };
            let skills: Vec<SkillMeta> = c
                .agent
                .behaviors()
                .skills(skill_kind(&a)?)
                .await?
                .into_iter()
                .filter(|s| a.has("all") || s.enabled)
                .filter(|s| match scope {
                    None => true,
                    Some(ui) => s.kind == SkillKind::Work && if ui { s.scope.ui() } else { s.scope.work() },
                })
                .collect();
            if a.has("json") {
                print(&skills);
                return Ok(0);
            }
            if skills.is_empty() {
                println!("no skills");
            }
            for s in &skills {
                println!("{}", skill_line(s, a.has("stats")));
            }
            Ok(0)
        }
        "revise" => {
            let name = a.next("<name>")?;
            let kind = skill_kind(&a)?.unwrap_or(SkillKind::Work);
            let path = a.get("file").ok_or_else(|| bad("skill revise <name> --file <new SKILL.md> --reason <why>"))?;
            let reason = a.get("reason").filter(|r| !r.trim().is_empty()).ok_or_else(|| bad("--reason says what the sessions that used the manual showed"))?;
            let text = std::fs::read_to_string(&path).map_err(|e| bad(format!("{path}: {e}")))?;
            let who = env_sid().map(|sid| format!("session:{sid}")).unwrap_or_else(|| c.who.clone());
            let m = c.agent.behaviors().revise_skill(kind, &name, &text, &reason, &who).await?;
            print(&json!({ "revised": m }));
            Ok(0)
        }
        "add" => {
            let name = a.next("<name>")?;
            let path = a.get("file").ok_or_else(|| bad("skill add <name> --file <SKILL.md> --reason <why>"))?;
            let reason = a.get("reason").filter(|r| !r.trim().is_empty()).ok_or_else(|| bad("--reason says which work lacked it"))?;
            let sid = env_sid().ok_or_else(|| bad("skill add runs inside the self improvement goal's session, or work it sent"))?;
            if !crate::goal::session_of_builtin(c.agent.as_ref(), &sid, BUILTIN_SELF_IMPROVE).await? {
                return Err(OpenDanError::Forbidden(format!(
                    "session {sid} may not add a manual: only the self improvement goal does; write a draft under skills_drafts/ for the owner"
                ))
                .into());
            }
            let root = c.agent.agent_root().ok_or_else(|| bad("skill add needs the AgentRoot"))?;
            let text = std::fs::read_to_string(&path).map_err(|e| bad(format!("{path}: {e}")))?;
            let m = crate::skills::add_local(root, &name, &text, &reason, &format!("session:{sid}"))?;
            print(&json!({ "added": m }));
            Ok(0)
        }
        "install" | "remove" => Err(bad(format!(
            "skill {sub} is not an agent-session command: a skill package (.pikg) the owner asks for, run `buckyos --yes skill {} … --agent <agent id>` (it refuses what is the owner's: a high-risk package, a directory, a draft — tell the user to open the agent's Skills page, or to run that command themselves)",
            if sub == "remove" { "uninstall" } else { "install" }
        ))),
        "disable" | "enable" | "ui" | "ui-add" | "ui-remove" => Err(bad(format!(
            "skill {sub} is the owner's: tell the user to open the agent's Skills page, or to run `buckyos skill {} … --agent <agent id>`",
            if sub == "ui" { "ui-add" } else { sub.as_str() }
        ))),
        other => Err(bad(format!("unknown skill command `{other}` (list | status | revise | add)"))),
    }
}

// ----------------------------------------------------------------------
// sync — the agent's sync tasks (`sync.*` of its own service)
// ----------------------------------------------------------------------

/// The agent's own service: `--state-url` / `$OPENDAN_AGENT_STATE_URL` (a
/// development host), else the zone's route to it (`/kapi/<agent_id>`) as
/// the agent's app, with the session token its host hands the session.
async fn agent_service(a: &Args) -> R<::kRPC::kRPC> {
    let timeout = Duration::from_millis(crate::sync::WAIT_MAX_MS + 30_000);
    if let Some(url) = a.env_or("state-url", crate::state::ENV_AGENT_STATE_URL) {
        return Ok(::kRPC::kRPC::new_with_timeout(&url, None, timeout));
    }
    let unreachable = |why: String| Fail { code: 1, msg: format!("the agent's service is not reachable from here: {why}") };
    crate::notify::ZoneNotify::for_session_process().await.map_err(unreachable)?;
    let agent_id = std::env::var("BUCKYOS_APP_ID").map_err(|_| unreachable("the session token names no app".into()))?;
    let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| unreachable(e.to_string()))?;
    runtime
        .get_zone_service_krpc_client_with_default_timeout(&agent_id, Some(timeout.as_secs()))
        .await
        .map_err(|e| unreachable(e.to_string()))
}

/// `--program <file.ts>` (or `@file.ts`; a session on another runtime sends the text itself).
fn program_arg(a: &Args) -> R<Option<String>> {
    a.get("program")
        .map(|v| match v.strip_prefix('@') {
            Some(_) => file_or_inline(&v),
            None if Path::new(&v).is_file() => Ok(std::fs::read_to_string(&v)?),
            None => Ok(v),
        })
        .transpose()
}

/// `sync list | get | put | try | run | enable | disable | delete`: the
/// agent's sync tasks, through its own service (which runs them).
async fn cmd_sync(mut a: Args) -> R<i32> {
    let sub = a.next("sync command (list | get | put | try | run | enable | disable | delete)")?;
    let inputs = a.get("inputs").map(|v| json_arg::<Value>(&v)).transpose()?;
    let secrets = a.has("secret").then(|| a.all("secret"));
    let (method, params) = match sub.as_str() {
        "list" => ("sync.list", json!({})),
        "get" | "delete" => (if sub == "get" { "sync.get" } else { "sync.delete" }, json!({ "task_id": a.next("<task_id>")? })),
        "enable" | "disable" => ("sync.set_enabled", json!({ "task_id": a.next("<task_id>")?, "enabled": sub == "enable" })),
        "put" => {
            let task_id = a.next("<task_id>")?;
            let usage = "sync put <task_id> --title <t> --program <file.ts> --every <secs> [--hosts <h1,h2>] [--inputs <json>] [--secret <NAME>]...";
            ("sync.put", json!({
                "task_id": task_id,
                "title": a.get("title").ok_or_else(|| bad(usage))?,
                "program": program_arg(&a)?.ok_or_else(|| bad(usage))?,
                "hosts": comma_list(&a, "hosts"),
                "schedule": { "every_secs": a.num::<u64>("every")?.ok_or_else(|| bad(usage))? },
                "inputs": inputs,
                "secrets": secrets,
            }))
        }
        "try" => {
            let task_id = a.next("<task_id>")?;
            ("sync.try", json!({
                "task_id": task_id,
                "program": program_arg(&a)?,
                "hosts": a.has("hosts").then(|| comma_list(&a, "hosts")),
                "inputs": inputs,
                "secrets": secrets,
            }))
        }
        "run" => {
            let task_id = a.next("<task_id>")?;
            let wait = a.num::<u64>("wait")?.unwrap_or(120).saturating_mul(1000).min(crate::sync::WAIT_MAX_MS);
            ("sync.run", json!({ "task_id": task_id, "wait_ms": wait }))
        }
        other => return Err(bad(format!("unknown sync command `{other}` (list | get | put | try | run | enable | disable | delete)"))),
    };
    let client = agent_service(&a).await?;
    let v = client.call(method, params).await.map_err(|e| match e {
        ::kRPC::RPCErrors::ReasonError(text) => Fail::from(crate::state::krpc::error_from_wire(&text)),
        other => Fail { code: 1, msg: format!("{method}: {other}") },
    })?;
    print(&v);
    let status = match sub.as_str() {
        "run" => v["run"]["status"].as_str(),
        "try" => v["run"]["status"].as_str(),
        _ => None,
    };
    Ok(match status {
        Some("failed") => 1,
        Some("running") => 3,
        _ => 0,
    })
}

/// One skill as `skill list` prints it.
fn skill_line(s: &SkillMeta, stats: bool) -> String {
    let kind = match (s.kind, s.scope) {
        (SkillKind::Work, SkillScope::Ui) => "ui".to_string(),
        (SkillKind::Work, SkillScope::UiWork) => "ui,work".to_string(),
        (kind, _) => kind.as_str().to_string(),
    };
    let mut line = format!("{}  [{kind}] {}", s.name, s.description);
    if s.baseline != buckyos_api::RuntimeBaseline::Standard || !s.platforms.is_empty() {
        line.push_str(&format!(" — needs: {} environment", s.baseline.as_str()));
        if !s.platforms.is_empty() {
            line.push_str(&format!(" on {}", s.platforms.join(", ")));
        }
    }
    if !s.requires.is_empty() {
        line.push_str(&format!(" — requires: {}", s.requires));
    }
    if !s.references.is_empty() {
        line.push_str(&format!(" — references: {}/{}/{}/ ({})", s.kind.dir(), s.name, SKILL_REFERENCES, s.references.len()));
    }
    if s.kind != SkillKind::Work {
        line.push_str(&format!(" — read: $OPENDAN_AGENT_ROOT/{}", s.kind.manual(&s.name)));
    }
    if let Some(i) = &s.install {
        line.push_str(&format!(" — from {} {}", i.package, i.version));
    }
    line.push_str(&format!(" — {} bytes", s.size));
    if let Some(why) = s.why_off() {
        line.push_str(&format!(" — OFF: {why}"));
    }
    if stats {
        match &s.usage {
            Some(u) => line.push_str(&format!(" — frozen {} times, last {}", u.frozen, u.last_ms)),
            None => line.push_str(" — never frozen"),
        }
    }
    line
}

// ---------------------------------------------------------------------------
// todo — the session's TodoList (design/opendan/Agent TodoList.md)
// ---------------------------------------------------------------------------

fn todo_fail(e: agent_tool::AgentToolError) -> Fail {
    crate::todos::todo_error(e).into()
}

/// The Todo body: `--content <text>`, `--content -` (stdin: a quoted
/// heredoc keeps backticks and `$` as they are) or `--content-file <path>`.
fn todo_content(a: &Args) -> R<String> {
    match (a.get("content"), a.get("content-file")) {
        (Some(c), None) if c == "-" => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)?;
            Ok(text)
        }
        (Some(c), None) => Ok(c),
        (None, Some(path)) => Ok(std::fs::read_to_string(&path)
            .map_err(|e| bad(format!("--content-file {path}: {e}")))?),
        (Some(_), Some(_)) => Err(bad("use one of --content and --content-file")),
        (None, None) => Err(bad(
            "missing --content <what to do, in which scope, with what evidence> (or --content - with the body on stdin)",
        )),
    }
}

fn comma_list(a: &Args, name: &str) -> Vec<String> {
    a.all(name)
        .iter()
        .flat_map(|v| v.split(',').map(|x| x.trim().to_string()))
        .filter(|x| !x.is_empty())
        .collect()
}

/// `--after <id>...`: `None` when not given, `Some(vec![])` for `--after none`.
fn after_arg(a: &Args) -> R<Option<Vec<String>>> {
    let ids = comma_list(a, "after");
    if ids.is_empty() {
        return Ok(None);
    }
    if ids.iter().any(|i| i == "none") {
        if ids.len() > 1 {
            return Err(bad("--after none means no prerequisite; it is not combined with todo ids"));
        }
        return Ok(Some(Vec::new()));
    }
    Ok(Some(ids))
}

fn new_todo(a: &mut Args, mode: crate::todos::TodoMode) -> R<crate::todos::NewTodo> {
    let after = match (after_arg(a)?, mode) {
        // An exploration runs at once unless told otherwise.
        (None, crate::todos::TodoMode::Explore) => Some(Vec::new()),
        (after, _) => after,
    };
    Ok(crate::todos::NewTodo {
        title: a.next("<title>")?,
        content: todo_content(a)?,
        mode,
        accept: a.all("accept"),
        scope: a.get("scope"),
        evidence: a.all("evidence"),
        skills: comma_list(a, "skill"),
        after,
        batch: a.get("batch"),
        runtime_id: a.get("runtime"),
        workspace: a.get("workspace"),
        model: a.get("model"),
        behavior: a.get("behavior"),
    })
}

/// A Todo's `--skill` names are cmd_skills the agent has: the work session
/// that executes it takes them.
async fn check_todo_skills(c: &Ctx, names: &[String]) -> R<()> {
    if names.is_empty() {
        return Ok(());
    }
    crate::state::check_named_skills(c.agent.behaviors(), names).await.map_err(|e| bad(format!("--skill: {e}")))?;
    Ok(())
}

/// A Todo's `--model` is an LLM usecase the Zone has a model for (checked
/// again when its work session is created).
async fn check_todo_model(model: Option<&str>) -> R<()> {
    let model = crate::todos::work_model_arg(model.map(str::to_string)).map_err(|e| bad(e.to_string()))?;
    if let Some(m) = model {
        crate::api::check_zone_usecase(&m).await?;
    }
    Ok(())
}

/// A scheduling point of a command that changed the list: every Todo that
/// is ready now starts. What happened, for the command's output.
async fn todo_schedule(c: &Ctx, sd: &SessionDir) -> R<Value> {
    let mut opts = crate::todos::DispatchOptions::from_env();
    opts.class = None;
    let out = crate::todos::schedule(c.agent.as_ref(), &c.who, c.channels.as_ref(), sd, &opts).await?;
    Ok(json!(out))
}

/// The Todo as the command leaves it, with what this scheduling point did.
fn todo_brief(sd: &SessionDir, id: &str, scheduled: Value) -> R<Value> {
    let list = crate::todos::store_of(sd).load().map_err(todo_fail)?;
    let t = list.get(id).ok_or_else(|| bad(format!("todo {id}: no such todo")))?;
    let mut v = json!({
        "todo_id": id, "status": t.status.as_str(), "mode": t.mode.as_str(), "after": t.after,
        "rev": list.rev, "scheduled": scheduled,
    });
    if let Some(a) = t.running() {
        v["attempt"] = json!(a.attempt);
        v["child_sid"] = json!(a.child_sid);
    }
    if !t.blocked_by.is_empty() {
        v["blocked_by"] = json!(t.blocked_by);
    }
    if let Some(r) = &t.block_reason {
        v["block_reason"] = json!(r);
    }
    Ok(v)
}

fn todo_patch(a: &Args) -> R<crate::todos::TodoPatch> {
    let content = if a.get("content").is_some() || a.get("content-file").is_some() {
        Some(todo_content(a)?)
    } else {
        None
    };
    let skills = comma_list(a, "skill");
    Ok(crate::todos::TodoPatch {
        title: a.get("title"),
        content,
        accept: a.all("accept"),
        clear_accept: a.has("clear-accept"),
        scope: a.get("scope"),
        evidence: a.all("evidence"),
        after: after_arg(a)?,
        runtime_id: a.get("runtime"),
        workspace: a.get("workspace"),
        model: a.get("model"),
        skills: (!skills.is_empty()).then_some(skills),
    })
}

const TODO_COMMANDS: &str =
    "add | explore | update | list | show | retry | cancel | clean | pause | resume | stop";

/// `todo …`. Inside a session (`agent-session todo …`, $OPENDAN_SESSION_ID)
/// every command works on that session's list — the session's tool layer is
/// the list's writer, and every change is a scheduling point: what is ready
/// starts before the command returns. From outside only `list` and `show`
/// read a list.
async fn cmd_todo(mut a: Args) -> R<i32> {
    use crate::todos::{store_of, TodoMode};
    let sub = a.next(TODO_COMMANDS)?;
    let inside = env_sid();
    let target = match (sub.as_str(), a.get("session")) {
        (_, Some(sid)) => sid,
        ("list", None) if inside.is_none() => a.next("<sid>")?,
        (_, None) => inside
            .clone()
            .ok_or_else(|| bad("todo runs inside a session ($OPENDAN_SESSION_ID), or reads one with --session <sid>"))?,
    };
    let writes = !matches!(sub.as_str(), "list" | "show");
    if writes && inside.as_deref() != Some(target.as_str()) {
        return Err(bad(format!(
            "todo {sub} changes a session's list: only its own runs can (inside session {target})"
        )));
    }
    let (c, sd) = locate(&a, &target, writes).await?;
    let store = store_of(&sd);
    let now = crate::now_ms();
    match sub.as_str() {
        "add" | "explore" => {
            let mode = if sub == "add" { TodoMode::Serial } else { TodoMode::Explore };
            let new = new_todo(&mut a, mode)?;
            check_todo_skills(&c, &new.skills).await?;
            check_todo_model(new.model.as_deref()).await?;
            let unchecked = mode == TodoMode::Serial && new.accept.is_empty();
            let id = store.update(|l| l.add(new, now)).map_err(todo_fail)?;
            let scheduled = todo_schedule(&c, &sd).await?;
            let mut brief = todo_brief(&sd, &id, scheduled)?;
            if unchecked {
                brief["note"] = json!(format!(
                    "{id} has no acceptance criteria (--accept): fine when a later Todo checks its result; otherwise `todo update {id} --accept \"<criterion>\"` says what its work session must show"
                ));
            }
            print(&brief);
            Ok(0)
        }
        "dispatch" | "review" => Err(bad(format!(
            "there is no `todo {sub}`: a Todo starts by itself as soon as the Todos it runs after completed, and a result is judged by a Todo of its own (`todo explore \"verify …\" --after <id>`)"
        ))),
        "list" => {
            let list = store.load().map_err(todo_fail)?;
            if a.has("json") {
                print(&list);
            } else {
                println!("{}", list.render_view());
            }
            Ok(0)
        }
        "show" => {
            let id = a.next("<todo_id>")?;
            let list = store.load().map_err(todo_fail)?;
            let t = list.get(&id).ok_or_else(|| bad(format!("todo {id}: no such todo")))?;
            let mut v = json!({ "todo": t });
            if a.has("report") {
                v["report"] = match t.latest() {
                    Some(attempt) => serde_json::to_value(
                        crate::todos::read_report(c.agent.as_ref(), attempt).await?,
                    )?,
                    None => Value::Null,
                };
            }
            print(&v);
            Ok(0)
        }
        "update" => {
            let id = a.next("<todo_id>")?;
            let reason = a.get("reason").ok_or_else(|| bad("missing --reason <why the todo changes>"))?;
            let patch = todo_patch(&a)?;
            check_todo_model(patch.model.as_deref()).await?;
            let out = store
                .update(|l| l.update(&id, patch, &reason, Some(c.who.clone()), now))
                .map_err(todo_fail)?;
            let mut told = Value::Null;
            if let Some((attempt, child)) = &out.running {
                let list = store.load().map_err(todo_fail)?;
                if let Some(t) = list.get(&id) {
                    crate::todos::post_update(c.agent.as_ref(), &c.who, &sd, t, child, *attempt, &out, &reason)
                        .await?;
                    told = json!(child);
                }
            }
            let scheduled = todo_schedule(&c, &sd).await?;
            let mut v = todo_brief(&sd, &id, scheduled)?;
            v["changed"] = json!(out.changed);
            if !told.is_null() {
                v["told"] = told;
                v["note"] = json!("its work session takes the update in as its next input");
            }
            print(&v);
            Ok(0)
        }
        "cancel" => {
            let id = a.next("<todo_id>")?;
            let reason = a.get("reason").ok_or_else(|| bad("missing --reason"))?;
            store.update(|l| l.cancel(&id, &reason, now)).map_err(todo_fail)?;
            let scheduled = todo_schedule(&c, &sd).await?;
            print(&todo_brief(&sd, &id, scheduled)?);
            Ok(0)
        }
        "clean" => {
            let reason = a.get("reason").ok_or_else(|| bad("missing --reason"))?;
            let ids = store.update(|l| l.clean(&reason, now)).map_err(todo_fail)?;
            print(&json!({ "cancelled": ids }));
            Ok(0)
        }
        "retry" => {
            let id = a.next("<todo_id>")?;
            let reason = a.get("reason").ok_or_else(|| bad("missing --reason <what the new attempt must do differently>"))?;
            store.update(|l| l.retry(&id, &reason, now)).map_err(todo_fail)?;
            let scheduled = todo_schedule(&c, &sd).await?;
            print(&todo_brief(&sd, &id, scheduled)?);
            Ok(0)
        }
        "pause" | "resume" | "stop" => {
            let id = a.next("<todo_id>")?;
            let reason = a.get("reason").ok_or_else(|| bad(format!("missing --reason <why {sub}>")))?;
            let (attempt, child) = match sub.as_str() {
                "stop" => {
                    let list = store.load().map_err(todo_fail)?;
                    let t = list.get(&id).ok_or_else(|| bad(format!("todo {id}: no such todo")))?;
                    let a = t.running().filter(|a| a.child_sid.is_some()).ok_or_else(|| {
                        bad(format!("todo {id} is {}: only a running todo is stopped", t.status.as_str()))
                    })?;
                    (a.attempt, a.child_sid.clone().unwrap_or_default())
                }
                _ => match store
                    .update(|l| l.mark_paused(&id, sub == "pause", now))
                    .map_err(todo_fail)?
                {
                    Some(found) => found,
                    None => {
                        print(&json!({ "todo_id": id, "unchanged": format!("already {sub}d") }));
                        return Ok(0);
                    }
                },
            };
            let command = match sub.as_str() {
                "pause" => ControlCommand::Pause { reason: Some(reason.clone()) },
                "resume" => ControlCommand::Resume { reason: Some(reason.clone()) },
                _ => ControlCommand::stop(Some(reason.clone())),
            };
            let key = format!("todo-{sub}:{}:{id}:{attempt}:{now}", sd.sid());
            crate::todos::control_child(c.agent.as_ref(), &c.who, &child, key, command).await?;
            let note = match sub.as_str() {
                "pause" => "its work session infers no more after the call in flight; its tasks run on",
                "resume" => "its work session goes on where it stopped",
                _ => "its work session stops; the attempt ends as stopped (`todo retry` starts a new one)",
            };
            print(&json!({ "todo_id": id, "attempt": attempt, "child_sid": child, "sent": sub, "note": note }));
            Ok(0)
        }
        other => Err(bad(format!("unknown todo command `{other}` ({TODO_COMMANDS})"))),
    }
}

/// There is no waiting for a sub session: its end comes back as input.
async fn cmd_wait(_a: Args) -> R<i32> {
    Err(bad(
        "there is no `wait`: the end of a sub session (or what it needs) comes back to you as input; reply without tool calls to end this Turn meanwhile",
    ))
}

async fn cmd_workspace(mut a: Args) -> R<i32> {
    let command = a.next("workspace command")?;
    let c = ctx(&a, None, false).await?;
    let manager = c.agent.workspaces();
    let required = |name: &str| a.get(name).ok_or_else(|| bad(format!("missing --{name}")));
    let location = || -> R<WorkspaceLocation> {
        let directory = PathBuf::from(required("directory")?);
        if !directory.is_absolute() {
            return Err(bad("--directory must be absolute in the selected Runtime"));
        }
        Ok(WorkspaceLocation {
            runtime_id: a
                .get("runtime")
                .unwrap_or_else(|| PRIVATE_RUNTIME.into()),
            directory,
        })
    };
    let usage = || -> R<WorkspaceUsage> {
        match a.get("usage").as_deref() {
            None | Some("collaborative") => Ok(WorkspaceUsage::Collaborative),
            Some("private") => Ok(WorkspaceUsage::Private),
            _ => Err(bad("--usage takes collaborative | private")),
        }
    };
    match command.as_str() {
        "list" => {
            let entries = manager
                .query(&WorkspaceQuery {
                    runtime_id: a.get("runtime"),
                    lifecycle: a.has("active").then_some(WorkspaceLifecycle::Active),
                    text: a.get("text"),
                    ..Default::default()
                })
                .await?;
            if a.has("json") {
                print(&entries);
            } else {
                list_heading("Workspaces", entries.len());
                for w in &entries {
                    println!(
                        "- {}: {} — {}:{} [{}, {}, {}]",
                        w.workspace_id, inline_text(&w.name), w.location.runtime_id,
                        w.location.directory.display(), list_label(w.lifecycle),
                        list_label(w.availability), list_label(w.usage),
                    );
                    if let Some(url) = &w.url {
                        println!("  URL: {url}");
                    }
                    if let Some(error) = &w.last_error {
                        println!("  Error: {}", inline_text(error));
                    }
                }
            }
        }
        "create" => print(
            &manager
                .create(
                    &WorkspaceCreate {
                        operation_id: required("key")?,
                        name: required("name")?,
                        description: a.get("description").unwrap_or_default(),
                        url: a.get("url"),
                        location: location()?,
                        usage: usage()?,
                        source_session: env_sid(),
                        policy_ref: a.get("policy"),
                    },
                    &c.who,
                )
                .await?,
        ),
        "import" => print(
            &manager
                .import(
                    &WorkspaceImport {
                        operation_id: required("key")?,
                        location: location()?,
                        name: a.get("name"),
                        description: a.get("description").unwrap_or_default(),
                        url: a.get("url"),
                        usage: usage()?,
                        expected_revision: a.num("expected-revision")?,
                        source_session: env_sid(),
                        policy_ref: a.get("policy"),
                    },
                    &c.who,
                )
                .await?,
        ),
        "discover" => print(
            &manager
                .discover(
                    &WorkspaceDiscover {
                        expected_workspace_id: a.get("id"),
                        location: location()?,
                        expected_revision: a.num("expected-revision")?,
                    },
                    &c.who,
                )
                .await?,
        ),
        "set-url" => {
            let id = a.next("workspace id")?;
            let revision = a.num("expected-revision")?.ok_or_else(|| {
                bad("missing --expected-revision (read workspace get first)")
            })?;
            print(
                &manager
                    .update(
                        &id,
                        &WorkspaceUpdate {
                            expected_revision: revision,
                            lifecycle: None,
                            private_notes: None,
                            url: Some(a.get("url").unwrap_or_default()),
                        },
                        &c.who,
                    )
                    .await?,
            );
        }
        "get" | "check" | "archive" | "restore" | "unregister" => {
            let id = a.next("workspace id")?;
            match command.as_str() {
                "get" => print(
                    &manager
                        .lookup(&id)
                        .await?
                        .ok_or_else(|| bad(format!("workspace {id} is not registered")))?,
                ),
                "check" => print(&manager.check(&id).await?),
                _ => {
                    let revision = a.num("expected-revision")?.ok_or_else(|| {
                        bad("missing --expected-revision (read workspace get first)")
                    })?;
                    if command == "unregister" {
                        manager.unregister(&id, revision, &c.who).await?;
                        print(&json!({"workspace_id": id, "unregistered": true}));
                    } else {
                        print(
                            &manager
                                .update(
                                    &id,
                                    &WorkspaceUpdate {
                                        expected_revision: revision,
                                        lifecycle: Some(if command == "archive" {
                                            WorkspaceLifecycle::Archived
                                        } else {
                                            WorkspaceLifecycle::Active
                                        }),
                                        private_notes: None,
                                        url: None,
                                    },
                                    &c.who,
                                )
                                .await?,
                        );
                    }
                }
            }
        }
        "runtime-impact" => print(&manager.runtime_impact(&a.next("runtime id")?).await?),
        "set-runtime" => {
            let runtime = a.next("runtime id")?;
            let available = match a.next("available | unavailable")?.as_str() {
                "available" => true,
                "unavailable" => false,
                _ => return Err(bad("set-runtime takes available | unavailable")),
            };
            print(
                &manager
                    .set_runtime_available(&runtime, available, &c.who)
                    .await?,
            );
        }
        _ => return Err(bad(format!("unknown workspace command `{command}`"))),
    }
    Ok(0)
}

/// `runtime baseline [--level standard|extended] [--json] [--check
/// [--overlay]]`: the commands of a baseline (default `standard`); `--check`
/// looks for them on this machine's PATH and says where each is (`--overlay`:
/// session helpers come from a session bin overlay, so their providing
/// executables are looked for instead). Exit 1 when one is missing, or a
/// standard one is not from `$BUCKYOS_ROOT`.
fn cmd_runtime_baseline(a: &Args) -> R<i32> {
    use crate::baseline::{beside_current_exe, buckyos_root, checked_commands, evaluate, required_commands, resolve_locally, CommandOrigin, EXTENDED_TOOLS, STANDARD_TOOLS};
    let level = match a.get("level").as_deref() {
        None | Some("standard") => buckyos_api::RuntimeBaseline::Standard,
        Some("extended") => buckyos_api::RuntimeBaseline::Extended,
        Some(other) => return Err(bad(format!("--level takes standard | extended, not `{other}`"))),
    };
    let extended = level == buckyos_api::RuntimeBaseline::Extended;
    if a.has("check") {
        let overlay = a.has("overlay");
        let beside: Vec<PathBuf> = beside_current_exe().into_iter().collect();
        let origin = CommandOrigin {
            root: buckyos_root().map(|r| r.display().to_string()),
            agent_root: None,
            beside: beside.first().map(|d| d.display().to_string()),
            windows: cfg!(windows),
        };
        let resolved: std::collections::BTreeMap<String, ResolvedCommand> = resolve_locally(&checked_commands(overlay), &[], None, &beside)
            .into_iter()
            .map(|(name, path)| {
                let provided_by = origin.of(&path);
                (name, ResolvedCommand { path, version: None, provided_by, stub: false })
            })
            .collect();
        let findings = evaluate(level, overlay, &resolved);
        print(&json!({
            "baseline": level.as_str(),
            "checked": required_commands(level, overlay),
            "missing": findings.missing,
            "unmanaged": findings.unmanaged,
            "resolved": resolved,
            "ext": findings.ext,
            "ok": findings.ok(),
        }));
        return Ok(if findings.ok() { 0 } else { 1 });
    }
    if a.has("json") {
        if extended {
            print(&json!({ "standard": STANDARD_TOOLS, "extended": EXTENDED_TOOLS }));
        } else {
            print(&STANDARD_TOOLS);
        }
    } else {
        let label = |v: serde_json::Result<serde_json::Value>| v.ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        for t in STANDARD_TOOLS {
            println!("{:<22} {:<16} {}", t.name, label(serde_json::to_value(t.category)), t.source);
        }
        if extended {
            for t in EXTENDED_TOOLS {
                for c in t.commands {
                    println!("{:<22} {:<16} {} ({})", c.name, label(serde_json::to_value(t.category)), t.id, label(serde_json::to_value(t.tier)));
                }
            }
        }
    }
    Ok(0)
}

async fn cmd_runtime(mut a: Args) -> R<i32> {
    let command = a.next("runtime command")?;
    if command == "baseline" {
        return cmd_runtime_baseline(&a);
    }
    let c = ctx(&a, None, false).await?;
    let registry = c.agent.runtimes();
    match command.as_str() {
        "list" => {
            let mut all = registry.list().await?;
            if a.has("available") {
                all.retain(|r| r.usable());
            }
            if a.has("json") {
                print(&all);
            } else {
                list_heading("Runtimes", all.len());
                for r in &all {
                    println!("{}", crate::runtime::runtime_line(r));
                    match &r.caps.baseline_check {
                        Some(check) if check.error.is_some() => {
                            println!("  Tool check: failed");
                            println!("  Tool check error: {}", inline_text(check.error.as_deref().unwrap_or_default()));
                        }
                        Some(check) => {
                            println!("  Tool check: {}", check.problem().unwrap_or_else(|| "ok".to_string()));
                            let dev = check.dev_helpers();
                            if !dev.is_empty() {
                                println!("  Development helpers: {}", dev.join(", "));
                            }
                        }
                        None => println!("  Tool check: not checked"),
                    }
                    if let Some(tools) = &r.caps.tools_check {
                        println!("  Commands verified: {}{}", tools.present.join(", "), if tools.missing.is_empty() { String::new() } else { format!("; missing {}", tools.missing.join(", ")) });
                    }
                    if r.usage.sessions_total > 0 || r.usage.workspaces > 0 {
                        println!("  Used by {} sessions, {} workspaces{}", r.usage.sessions_total, r.usage.workspaces, r.usage.last_session_id.as_ref().map(|s| format!("; last {s}")).unwrap_or_default());
                    }
                    if let Some(error) = &r.last_error {
                        println!("  Error: {}", inline_text(error));
                    }
                }
            }
        }
        "get" => {
            let id = a.next("runtime id")?;
            print(
                &registry
                    .lookup(&id)
                    .await?
                    .ok_or_else(|| bad(format!("runtime {id} is not registered")))?,
            );
        }
        "check" => {
            let id = a.next("runtime id")?;
            let commands: Vec<String> = a
                .all("commands")
                .iter()
                .flat_map(|v| v.split(',').map(|x| x.trim().to_string()))
                .filter(|x| !x.is_empty())
                .collect();
            print(&registry.check(&id, &commands, a.has("full")).await?);
        }
        "ext-tools" => {
            let verb = a.next("ext-tools command")?;
            let id = a.next("runtime id")?;
            let smoke = match verb.as_str() {
                "status" => false,
                "check" => a.has("full"),
                other => return Err(bad(format!("ext-tools takes status | check, not `{other}`"))),
            };
            let record = if verb == "check" { Some(registry.check(&id, &[], smoke).await?) } else { None };
            let report = registry.ext_tools(&id, smoke).await?;
            if a.has("json") {
                print(&serde_json::json!({ "report": report, "baseline_check": record.and_then(|r| r.caps.baseline_check) }));
                return Ok(0);
            }
            println!("{} ({}, {})", report["runtime_id"].as_str().unwrap_or(&id), report["tools_root"].as_str().unwrap_or(""), report["managed_by"].as_str().unwrap_or(""));
            let packages = report["packages"].as_object().cloned().unwrap_or_default();
            if packages.is_empty() {
                println!("no extension packages installed");
            }
            for (package, install) in &packages {
                let commands = install["commands"].as_object().map(|c| c.len()).unwrap_or(0);
                println!("{package} {} ({}): {commands} commands, smoke {}", install["version"].as_str().unwrap_or(""), install["origin"].as_str().unwrap_or(""), install["smoke"].as_str().unwrap_or(""));
                if let Some(result) = report.get("smoke").and_then(|s| s.get(package)) {
                    println!("  now: {}", if result["ok"] == true { "passed".to_string() } else { format!("FAILED: {}", result["error"].as_str().unwrap_or("")) });
                }
            }
            if let Some(ext) = record.as_ref().and_then(|r| r.caps.baseline_check.as_ref()).and_then(|b| b.ext.as_ref()) {
                println!("ext: {}", ext.summary());
            }
        }
        "op" => {
            let id = a.next("op id")?;
            print(&crate::runtime::runtime_op(c.agent.as_ref(), &id)?.ok_or_else(|| bad(format!("no runtime operation {id}")))?);
        }
        "register" => {
            let connector = match a.get("connector").as_deref() {
                Some("ssh") => RuntimeConnector::Ssh {
                    host: a.get("host").ok_or_else(|| bad("missing --host"))?,
                    user: a.get("user"),
                    port: a.get("port").map(|p| p.parse::<u16>().map_err(|_| bad("--port takes a number"))).transpose()?,
                    identity_file: a.get("identity-file"),
                },
                Some("node_executor") => RuntimeConnector::NodeExecutor {
                    node_did: a.get("node-did"),
                    executor_id: a.get("executor-id"),
                    profile_id: a.get("profile").unwrap_or_default(),
                },
                _ => return Err(bad("--connector takes ssh | node_executor (the private runtime and the owner's nodes are projected from the settings)")),
            };
            print(
                &registry
                    .register(
                        &RuntimeRegister {
                            runtime_id: a.next("runtime id")?,
                            connector,
                            name: a.get("name").ok_or_else(|| bad("missing --name"))?,
                            desc: a.get("desc").unwrap_or_default(),
                            enabled: true,
                            default: false,
                            baseline: match a.get("baseline").as_deref() {
                                None | Some("standard") => buckyos_api::RuntimeBaseline::Standard,
                                Some("extended") => buckyos_api::RuntimeBaseline::Extended,
                                Some(b) => return Err(bad(format!("--baseline takes standard | extended, not `{b}`"))),
                            },
                            grant: RuntimeGrant {
                                ops: Vec::new(),
                                roots: a.all("root").into_iter().map(PathBuf::from).collect(),
                                computer: Default::default(),
                                expires_at_ms: a.num("expires-at-ms")?,
                            },
                        },
                        &format!("dev:{}", c.who),
                    )
                    .await?,
            );
        }
        "update" => {
            let id = a.next("runtime id")?;
            let roots = a.all("root");
            print(
                &registry
                    .update(
                        &id,
                        &RuntimeUpdate {
                            expected_revision: a.num("expected-revision")?.ok_or_else(|| {
                                bad("missing --expected-revision (read runtime get first)")
                            })?,
                            name: a.get("name"),
                            desc: a.get("desc"),
                            roots: (!roots.is_empty())
                                .then(|| roots.into_iter().map(PathBuf::from).collect()),
                        },
                        &c.who,
                    )
                    .await?,
            );
        }
        "unregister" => {
            let id = a.next("runtime id")?;
            let revision = a
                .num("expected-revision")?
                .ok_or_else(|| bad("missing --expected-revision (read runtime get first)"))?;
            print(&registry.unregister(&id, revision, &c.who).await?);
        }
        _ => return Err(bad(format!("unknown runtime command `{command}`"))),
    }
    Ok(0)
}

fn run_command_line(words: &[String], windows: bool) -> String {
    let quoted = |quote: fn(&str) -> String| words.iter().map(|word| quote(word)).collect::<Vec<_>>().join(" ");
    match words {
        [line] => line.clone(),
        _ if windows => format!("& {}", quoted(crate::baseline::powershell_quote)),
        _ => quoted(shell_quote),
    }
}

/// `run --runtime <id|workspace> [--cwd <dir>] [--timeout <secs>] -- <command...>`:
/// one command on another runtime of this agent, from a session whose
/// working runtime is the private one (R-W5). Several words after `--` are a
/// command and its arguments, which reach it as they are; one word is a line
/// for the target's shell.
async fn cmd_runtime_run(argv: Vec<String>) -> R<i32> {
    let split = argv.iter().position(|x| x == "--").ok_or_else(|| bad("run takes `-- <command...>` after its options"))?;
    let words = &argv[split + 1..];
    if words.iter().all(|word| word.trim().is_empty()) {
        return Err(bad("run: no command after `--`"));
    }
    let a = Args::parse(argv[..split].to_vec(), &[]);
    let sid = env_sid().ok_or_else(|| bad("run runs inside a session ($OPENDAN_SESSION_ID)"))?;
    let c = ctx(&a, None, false).await?;
    let entry = c
        .agent
        .sessions()
        .lookup(&sid)
        .await?
        .ok_or_else(|| bad(format!("session {sid} is not registered")))?;
    let sd = SessionDir::open(&entry.location)?;
    let cfg = sd.config()?;
    if !cfg.runtime.is_private() {
        return Err(bad(format!(
            "this session's working runtime is `{}`: a single-machine session has no `agent-session run`; its creator places the material and commands on that machine",
            cfg.runtime.runtime_id()
        )));
    }
    let target = a.get("runtime").ok_or_else(|| bad("missing --runtime <runtime_id|workspace>"))?;
    let (runtime_id, cwd) = if target == "workspace" {
        let b = cfg
            .workspace_binding
            .as_ref()
            .ok_or_else(|| bad("the session has no workspace; name a runtime id and --cwd"))?;
        (canonical_runtime(&b.location.runtime_id).to_string(), Some(b.location.directory.display().to_string()))
    } else {
        (canonical_runtime(&target).to_string(), a.get("cwd"))
    };
    if is_private_runtime(&runtime_id) && target != "workspace" {
        return Err(bad("the private runtime is where this session's `shell` already runs; use `shell`"));
    }
    let timeout_ms = a
        .num::<u64>("timeout")?
        .map(|s| s * 1000)
        .unwrap_or(crate::runtime::RUNTIME_EXEC_DEFAULT_TIMEOUT_MS);
    let windows = c.agent.runtimes().lookup(&runtime_id).await?.is_some_and(|r| r.caps.platform.os == "windows");
    let command = run_command_line(words, windows);
    let op = crate::runtime::runtime_exec(c.agent.as_ref(), &runtime_id, &command, cwd.as_deref(), timeout_ms, Some(&format!("session:{sid}"))).await?;
    let record = crate::runtime::session_run_record(&sd, &op, env_call_id())?;
    print(&record);
    Ok(if op.timed_out { 124 } else { op.exit_code })
}
/// The user's time zone of the calling session (a cron timetable without
/// `--timezone` takes it), if it has one.
async fn session_timezone(c: &Ctx) -> Option<String> {
    let sid = env_sid()?;
    let e = c.agent.sessions().lookup(&sid).await.ok()??;
    SessionDir::open(&e.location).ok()?.config().ok()?.session.timezone.filter(|t| !t.is_empty())
}

fn read_text_file(path: &str) -> R<String> {
    std::fs::read_to_string(path).map_err(|e| bad(format!("read {path}: {e}")))
}

/// The caller of a goal operation: inside a session its kind decides what it
/// may do (`$OPENDAN_SESSION_ID`), outside the owner side.
fn goal_caller(c: &Ctx) -> GoalCaller {
    GoalCaller {
        principal: c.who.clone(),
        session: env_sid(),
    }
}

/// `<id>`, or the goal of the calling goal session.
async fn goal_id_arg(c: &Ctx, a: &mut Args) -> R<String> {
    if let Some(id) = a.pos.pop_front() {
        return Ok(id);
    }
    if let Some(sid) = env_sid() {
        if let Some(e) = c.agent.sessions().lookup(&sid).await? {
            if e.kind == SessionKind::Goal {
                if let Some(g) = e.goal_id {
                    return Ok(g);
                }
            }
        }
    }
    Err(bad("missing <goal_id>"))
}

fn json_arg<T: serde::de::DeserializeOwned>(s: &str) -> R<T> {
    Ok(serde_json::from_str(&file_or_inline(s)?)?)
}

fn skills_arg(a: &Args) -> Vec<GoalSkill> {
    a.all("skill")
        .into_iter()
        .map(|s| match s.split_once('=') {
            Some((n, r)) => GoalSkill {
                name: n.to_string(),
                reference: Some(r.to_string()),
                version: None,
                note: None,
            },
            None => GoalSkill {
                name: s,
                reference: None,
                version: None,
                note: None,
            },
        })
        .collect()
}

fn lifecycle_arg(s: &str) -> R<GoalLifecycle> {
    match s {
        "achieve" => Ok(GoalLifecycle::Achieve),
        "maintain" => Ok(GoalLifecycle::Maintain),
        other => Err(bad(format!("bad --lifecycle {other} (achieve | maintain)"))),
    }
}

/// `goal check run` before there is a goal: what its check would be run
/// with, from the arguments.
async fn draft_goal(c: &Ctx, a: &Args) -> R<GoalDefinition> {
    let schedule = GoalScheduleSpec {
        every_secs: a.num::<u64>("every")?,
        cron: a.get("cron"),
        timezone: match a.get("timezone") {
            Some(t) => Some(t),
            None => session_timezone(c).await,
        },
        ..Default::default()
    };
    crate::goal_time::validate_timetable(schedule.every_secs, schedule.cron.as_deref(), schedule.timezone.as_deref()).map_err(bad)?;
    let now = crate::now_ms();
    Ok(serde_json::from_value(json!({
        "schema": GOAL_SCHEMA, "goal_id": "g-draft", "revision": 0,
        "title": a.get("title").unwrap_or_default(), "objective": a.get("objective").unwrap_or_default(),
        "scope": GoalScope { workspace: a.get("workspace"), paths: a.all("path"), objects: a.all("object") },
        "schedule": schedule, "owner": c.who, "created_by": { "principal": c.who, "via": "draft" },
        "status": GoalStatus::Active, "session": { "epoch": 0, "sid": "" }, "created_at_ms": now,
    }))?)
}

async fn goal_show(c: &Ctx, a: &Args, id: &str) -> R<Value> {
    let goals = c.agent.goals();
    let goal = goals
        .get(id)
        .await?
        .ok_or_else(|| bad(format!("goal {id} does not exist")))?;
    let mut v = json!({ "goal": goal });
    let session = c.agent.sessions().lookup(&goal.session.sid).await?;
    v["session"] = json!(session.map(|e| json!({
        "session_id": e.session_id, "run_state": e.status.run_state, "outcome": e.status.outcome,
        "needs_input": e.status.needs_input, "turn_open": e.status.turn_open,
        "one_line_status": e.status.one_line_status,
    })));
    if a.has("state") {
        v["state"] = json!(goals.state(id).await?);
    }
    if let Some(n) = a.num::<usize>("activations")? {
        v["activations"] = json!(goals.activations(id, &ActivationQuery { epoch: None, limit: n }).await?);
    }
    if let Some(n) = a.num::<usize>("changes")? {
        v["changes"] = json!(goals.changes(id, n).await?);
    }
    if a.has("revisions") {
        let mut revs = Vec::new();
        for r in 1..=goal.revision {
            revs.push(goals.revision(id, r).await?);
        }
        v["revisions"] = json!(revs);
    }
    if a.has("epochs") {
        let mut epochs = Vec::new();
        for e in &goal.epochs {
            epochs.push(json!({ "epoch": e, "state": goals.epoch_state(id, e.epoch).await? }));
        }
        v["epochs"] = json!(epochs);
    }
    if a.has("schedule") {
        v["schedule"] = json!(goals.schedule(id).await?);
    }
    let works = c
        .agent
        .sessions()
        .query(&RegistryQuery {
            goal_id: Some(id.to_string()),
            ..Default::default()
        })
        .await?;
    v["works"] = json!(works
        .iter()
        .filter(|e| e.kind != SessionKind::Goal)
        .map(brief)
        .collect::<Vec<_>>());
    Ok(v)
}

async fn cmd_goal(mut a: Args) -> R<i32> {
    let sub = a.next("goal command")?;
    if sub == "serve" {
        return cmd_goal_serve(a).await;
    }
    let c = ctx(&a, None, sub == "skills" || sub == "activate" || sub == "post").await?;
    let caller = goal_caller(&c);
    let goals = c.agent.goals();
    match sub.as_str() {
        "create" => {
            let mut req: GoalCreate = match a.get("json") {
                Some(j) => json_arg(&j)?,
                None => GoalCreate {
                    objective: a.get("objective").ok_or_else(|| bad("missing --objective"))?,
                    ..Default::default()
                },
            };
            if let Some(t) = a.get("objective") {
                req.objective = t;
            }
            if let Some(t) = a.get("title") {
                req.title = Some(t);
            }
            req.key = a.get("key").or(req.key);
            if let Some(l) = a.get("lifecycle") {
                req.lifecycle = lifecycle_arg(&l)?;
            }
            if let Some(t) = a.get("achieved-when") {
                req.achieved_when = Some(t);
            }
            if let Some(t) = a.get("healthy-state") {
                req.healthy_state = Some(t);
            }
            if let Some(t) = a.get("distance") {
                req.distance_evaluation = t;
            }
            req.constraints.extend(a.all("constraint"));
            for mut k in skills_arg(&a) {
                if k.reference.is_none() {
                    k.reference = crate::goal::goal_skill_ref(c.agent.as_ref(), &k.name).await;
                }
                req.initial_skills.push(k);
            }
            if let Some(w) = a.get("workspace") {
                req.scope.workspace = Some(w);
            }
            req.scope.paths.extend(a.all("path"));
            req.scope.objects.extend(a.all("object"));
            if let Some(n) = a.num::<u64>("every")? {
                req.schedule.every_secs = Some(n);
            }
            if let Some(expr) = a.get("cron") {
                req.schedule.cron = Some(expr);
                req.schedule.timezone = match a.get("timezone") {
                    Some(t) => Some(t),
                    None => session_timezone(&c).await,
                };
            } else if let Some(t) = a.get("timezone") {
                req.schedule.timezone = Some(t);
            }
            if let Some(n) = a.num::<u64>("min-interval")? {
                req.schedule.min_interval_secs = Some(n);
            }
            if let Some(n) = a.num::<u64>("guarantee")? {
                req.schedule.guarantee_secs = Some(n);
            }
            if let Some(f) = a.get("check") {
                req.check_script = Some(read_text_file(&f)?);
            }
            if a.has("start") {
                req.schedule.start_on_create = true;
            }
            if let Some(b) = a.get("behavior") {
                req.behavior = Some(b);
            }
            if let Some(b) = a.get("budget") {
                req.budget = json_arg(&b)?;
            }
            print(&goals.create(&req, &caller).await?);
        }
        "list" => {
            let list = goals.list().await?;
            print(
                &list
                    .iter()
                    .map(|g| json!({
                        "goal_id": g.goal_id, "title": g.title, "status": g.status,
                        "revision": g.revision, "epoch": g.session.epoch, "session_id": g.session.sid,
                        "every_secs": g.schedule.every_secs, "lifecycle": g.lifecycle,
                    }))
                    .collect::<Vec<_>>(),
            );
        }
        "show" => {
            let id = goal_id_arg(&c, &mut a).await?;
            print(&goal_show(&c, &a, &id).await?);
        }
        "revise" => {
            let id = a.next("<goal_id>")?;
            let mut req: GoalRevise = match a.get("json") {
                Some(j) => json_arg(&j)?,
                None => GoalRevise::default(),
            };
            match a.num::<u64>("expected-revision")? {
                Some(n) => req.expected_revision = n,
                None if a.get("json").is_some() => {}
                None => return Err(bad("missing --expected-revision (read `goal show` first)")),
            }
            if let Some(t) = a.get("objective") {
                req.objective = Some(t);
            }
            if let Some(t) = a.get("title") {
                req.title = Some(t);
            }
            if let Some(t) = a.get("distance") {
                req.distance_evaluation = Some(t);
            }
            if let Some(l) = a.get("lifecycle") {
                req.lifecycle = Some(lifecycle_arg(&l)?);
            }
            if let Some(t) = a.get("achieved-when") {
                req.achieved_when = Some(t);
            }
            if let Some(t) = a.get("healthy-state") {
                req.healthy_state = Some(t);
            }
            let constraints = a.all("constraint");
            if !constraints.is_empty() {
                req.constraints = Some(constraints);
            }
            let current = goals.get(&id).await?.ok_or_else(|| bad(format!("goal {id} does not exist")))?;
            let mut skills = current.initial_skills.clone();
            for mut k in skills_arg(&a) {
                if k.reference.is_none() {
                    k.reference = crate::goal::goal_skill_ref(c.agent.as_ref(), &k.name).await;
                }
                match skills.iter_mut().find(|x| x.name == k.name) {
                    Some(x) => *x = k,
                    None => skills.push(k),
                }
            }
            if skills != current.initial_skills {
                req.initial_skills = Some(skills);
            }
            let (paths, objects) = (a.all("path"), a.all("object"));
            if a.get("workspace").is_some() || !paths.is_empty() || !objects.is_empty() {
                let mut scope = current.scope.clone();
                if let Some(w) = a.get("workspace") {
                    scope.workspace = Some(w).filter(|w| w != "none");
                }
                if !paths.is_empty() {
                    scope.paths = paths;
                }
                if !objects.is_empty() {
                    scope.objects = objects;
                }
                req.scope = Some(scope);
            }
            let touches_schedule = ["every", "cron", "timezone", "min-interval", "guarantee"].iter().any(|k| a.get(k).is_some());
            if touches_schedule {
                let mut s = current.schedule.clone();
                if let Some(n) = a.num::<u64>("every")? {
                    s.every_secs = Some(n);
                    s.cron = None;
                }
                if let Some(c) = a.get("cron") {
                    s.cron = Some(c);
                    s.every_secs = None;
                }
                if let Some(t) = a.get("timezone") {
                    s.timezone = Some(t);
                }
                if let Some(n) = a.num::<u64>("min-interval")? {
                    s.min_interval_secs = Some(n);
                }
                if let Some(n) = a.num::<u64>("guarantee")? {
                    s.guarantee_secs = Some(n);
                }
                req.schedule = Some(s);
            }
            if let Some(b) = a.get("budget") {
                req.budget = Some(json_arg(&b)?);
            }
            if let Some(r) = a.get("reason") {
                req.reason = Some(r);
            }
            print(&goals.revise(&id, &req, &caller).await?);
        }
        "pause" | "resume" | "archive" | "achieved" => {
            let id = goal_id_arg(&c, &mut a).await?;
            let status = match sub.as_str() {
                "pause" => GoalStatus::Paused,
                "resume" => GoalStatus::Active,
                "archive" => GoalStatus::Archived,
                _ => GoalStatus::Achieved,
            };
            let req = GoalStatusChange {
                status,
                reason: a.get("reason"),
                evidence: a.get("evidence"),
            };
            print(&goals.set_status(&id, &req, &caller).await?);
        }
        "reopen" => {
            let id = a.next("<goal_id>")?;
            let req = GoalReopen {
                reason: a.get("reason").ok_or_else(|| bad("missing --reason"))?,
                fresh_state: a.has("fresh-state"),
            };
            print(&goals.reopen(&id, &req, &caller).await?);
        }
        "restart" => {
            let id = a.next("<goal_id>")?;
            let req = GoalRestart {
                reason: a.get("reason").ok_or_else(|| bad("missing --reason"))?,
                carry_state: a.has("carry-state"),
            };
            print(&goals.restart(&id, &req, &caller).await?);
        }
        "activate" | "post" => {
            let id = a.next("<goal_id>")?;
            let goal = goals
                .get(&id)
                .await?
                .ok_or_else(|| bad(format!("goal {id} does not exist")))?;
            if !goal.status.is_live() {
                return Err(OpenDanError::GoalConflict(format!("goal {id} is {}", goal.status.as_str())).into());
            }
            if c.agent.sessions().lookup(&goal.session.sid).await?.is_none() {
                return Err(bad(format!(
                    "the goal session of {id} does not exist yet: its host creates it (the agent's Loader, or `xagent goal serve`)"
                )));
            }
            let from = env_sid()
                .map(|s| format!("session:{s}"))
                .unwrap_or_else(|| c.who.clone());
            if sub == "activate" {
                let key = crate::goal::activate_key(&id, &uuid::Uuid::new_v4().simple().to_string());
                let note = a.get("reason").unwrap_or_else(|| format!("activated by {from}"));
                let index = crate::goal::post_activation(
                    c.agent.as_ref(),
                    &goal,
                    &c.who,
                    ActivationReasonKind::Manual,
                    &key,
                    &note,
                )
                .await?;
                print(&json!({ "posted": index, "key": key, "session_id": goal.session.sid }));
            } else {
                let text = a.get("msg").ok_or_else(|| bad("missing --msg"))?;
                let (index, key) =
                    crate::goal::post_feedback(c.agent.as_ref(), &goal, &c.who, &text, &from).await?;
                print(&json!({ "posted": index, "key": key, "session_id": goal.session.sid }));
            }
        }
        "stats" => {
            let id = goal_id_arg(&c, &mut a).await?;
            let periods = a.num::<usize>("periods")?.unwrap_or(crate::goal_stats::STATS_PERIODS);
            print(&goals.stats(&id, periods).await?);
        }
        "check" => {
            let op = a.next("show | run | set")?;
            let id = match goal_id_arg(&c, &mut a).await {
                Ok(id) => Some(id),
                // A script tried out before its goal exists.
                Err(_) if op == "run" && a.get("script").is_some() => None,
                Err(e) => return Err(e),
            };
            let goal = match &id {
                Some(id) => goals.get(id).await?.ok_or_else(|| bad(format!("goal {id} does not exist")))?,
                None => draft_goal(&c, &a).await?,
            };
            let id = goal.goal_id.clone();
            match op.as_str() {
                "show" => {
                    let version = a.num::<u64>("version")?;
                    let d = crate::goal::defaults(c.agent.agent_root(), crate::goal::GOAL_CLASS);
                    print(&json!({
                        "goal_id": id,
                        "timetable": crate::goal_time::Timetable::of(&goal, &d).map(|t| t.describe()),
                        "script": goal.schedule.check,
                        "source": goals.check_script(&id, version).await?,
                        "schedule": goals.schedule(&id).await?,
                        "context": crate::goal::context_of(&goal, &d),
                        "hard_interval_secs": crate::goal::min_interval_secs(&goal, &d),
                        "hard_guarantee_secs": crate::goal::guarantee_secs(&goal, &d),
                    }));
                }
                "run" => {
                    let draft = a.get("script").map(PathBuf::from);
                    if let Some(p) = &draft {
                        if !p.is_file() {
                            return Err(bad(format!("--script {}: no such file", p.display())));
                        }
                    }
                    let draft = match draft {
                        Some(p) => Some(crate::canonical_path(&p).unwrap_or(p)),
                        None => None,
                    };
                    let work = std::env::temp_dir().join("opendan-goal-checks");
                    let runner: Box<dyn crate::goal_check::CheckRunner> = match crate::goal_check::DenoCheckRunner::discover(work) {
                        Some(d) => Box::new(d),
                        None => Box::new(crate::goal_check::MissingRunner),
                    };
                    let run = crate::goal_check::run_for(
                        c.agent.as_ref(),
                        runner.as_ref(),
                        &goal,
                        draft.as_deref(),
                        &crate::goal_check::CheckWhen::new("test"),
                        crate::now_ms(),
                    )
                    .await?;
                    let code = if run.verdict.is_ok() { 0 } else { 1 };
                    print(&json!({
                        "outcome": run.outcome().as_str(),
                        "run": run.verdict.as_ref().ok().map(|v| v.run),
                        "reason": run.verdict.as_ref().ok().and_then(|v| v.reason.clone()),
                        "state": run.verdict.as_ref().ok().and_then(|v| v.state.clone()),
                        "notify": run.verdict.as_ref().ok().and_then(|v| v.notify.clone()),
                        "error": run.verdict.as_ref().err(),
                        "log": run.log,
                        "elapsed_ms": run.elapsed_ms,
                    }));
                    return Ok(code);
                }
                "set" => {
                    let mut req = crate::state::GoalCheckChange {
                        script: a.get("script").map(|f| read_text_file(&f)).transpose()?,
                        restore_package: a.has("restore"),
                        clear_script: a.has("clear"),
                        every_secs: a.num::<u64>("every")?,
                        cron: a.get("cron"),
                        timezone: a.get("timezone"),
                        context: a
                            .get("context")
                            .map(|c| GoalContext::parse(&c).ok_or_else(|| bad(format!("bad --context {c} (fresh | carry)"))))
                            .transpose()?,
                        reason: a.get("reason"),
                        ..Default::default()
                    };
                    if req.cron.is_some() && req.timezone.is_none() && goal.schedule.timezone.is_none() {
                        req.timezone = session_timezone(&c).await;
                    }
                    print(&goals.set_check(&id, &req, &caller).await?);
                }
                other => return Err(bad(format!("goal check {other}: show | run | set"))),
            }
        }
        "job" => return cmd_goal_job(&c, a, &caller).await,
        "skills" => {
            // A change of the Goal State: applied by the session's driver.
            let sid = env_sid().ok_or_else(|| bad("goal skills runs inside a goal session ($OPENDAN_SESSION_ID)"))?;
            let op = a.next("add | remove")?;
            let name = a.next("<name>")?;
            let cmd = match op.as_str() {
                "add" => {
                    let (n, r) = match name.split_once('=') {
                        Some((n, r)) => (n.to_string(), Some(r.to_string())),
                        None => (name.clone(), crate::goal::goal_skill_ref(c.agent.as_ref(), &name).await),
                    };
                    ControlCommand::GoalSkills {
                        add: vec![GoalSkill {
                            name: n,
                            reference: r,
                            version: a.get("version"),
                            note: a.get("note"),
                        }],
                        remove: Vec::new(),
                    }
                }
                "remove" => ControlCommand::GoalSkills {
                    add: Vec::new(),
                    remove: vec![name.clone()],
                },
                _ => return Err(bad("goal skills add | remove")),
            };
            let key = format!("goal_skills:{}", uuid::Uuid::new_v4().simple());
            let index = c
                .agent
                .sessions()
                .post_input(&sid, &PostedInput::control(&c.who, key, cmd))
                .await?;
            print(&json!({ "posted": index, "note": "applied by the session before its next step" }));
        }
        other => return Err(bad(format!("unknown goal command `{other}`"))),
    }
    Ok(0)
}

/// `goal job put | list | show | run | log | enable | disable | rollback |
/// rm`: the programs the host runs for a goal (`--goal <id>`, or the calling
/// goal session's).
async fn cmd_goal_job(c: &Ctx, mut a: Args, caller: &GoalCaller) -> R<i32> {
    use crate::goal_jobs::{read_program_dir, split_command, JobPut};
    let op = a.next("put | list | show | run | log | enable | disable | rollback | rm")?;
    let job_id = if op == "list" { String::new() } else { a.next("<job_id>")? };
    let goal_id = match a.get("goal") {
        Some(g) => g,
        None => goal_id_arg(c, &mut a).await.map_err(|_| bad("missing --goal <goal_id>"))?,
    };
    let goals = c.agent.goals();
    if goals.get(&goal_id).await?.is_none() {
        return Err(bad(format!("goal {goal_id} does not exist")));
    }
    let view = |jobs: Vec<crate::goal_jobs::JobView>| {
        jobs.into_iter()
            .find(|j| j.job.job_id == job_id)
            .ok_or_else(|| Fail::from(OpenDanError::NotFound(format!("job {job_id} of goal {goal_id}"))))
    };
    match op.as_str() {
        "list" => print(&goals.jobs(&goal_id).await?),
        "show" => {
            let v = view(goals.jobs(&goal_id).await?)?;
            let runs = goals.job_runs(&goal_id, &job_id, a.num::<usize>("runs")?.unwrap_or(10)).await?;
            print(&json!({ "job": v, "runs": runs }));
        }
        "put" => {
            let dir = PathBuf::from(a.get("dir").ok_or_else(|| bad("missing --dir <program directory>"))?);
            if !dir.is_dir() {
                return Err(bad(format!("--dir {}: no such directory", dir.display())));
            }
            let (files, executable) = read_program_dir(&dir)?;
            let command = split_command(&a.get("command").ok_or_else(|| bad("missing --command \"<program> <args>\" ({dir}: the installed directory)"))?)?;
            let cron = a.get("cron");
            let req = JobPut {
                job_id: job_id.clone(),
                title: a.get("title"),
                command,
                every_secs: a.num("every")?,
                timezone: match a.get("timezone") {
                    Some(t) => Some(t),
                    None if cron.is_some() => session_timezone(c).await,
                    None => None,
                },
                cron,
                timeout_secs: a.num("timeout")?,
                files,
                executable,
            };
            print(&goals.job_put(&goal_id, &req, caller).await?);
        }
        "run" => {
            let req = goals.job_run(&goal_id, &job_id, caller).await?;
            let Some(wait) = a.num::<u64>("wait")? else {
                if !a.has("wait") {
                    print(&json!({ "requested": req.request_id, "note": "the host starts it within a few seconds; `goal job show` has the run" }));
                    return Ok(0);
                }
                return wait_job(c, &goal_id, &job_id, &req.request_id, 600).await;
            };
            return wait_job(c, &goal_id, &job_id, &req.request_id, wait).await;
        }
        "log" => {
            let run = a.get("run");
            match goals.job_log(&goal_id, &job_id, run.as_deref()).await? {
                Some(text) => print!("{text}"),
                None => return Err(bad("no such run is kept")),
            }
        }
        "enable" | "disable" => print(&goals.job_set_enabled(&goal_id, &job_id, op == "enable", caller).await?),
        "rollback" => print(&goals.job_rollback(&goal_id, &job_id, a.num("to")?, caller).await?),
        "rm" => {
            goals.job_delete(&goal_id, &job_id, caller).await?;
            print(&json!({ "deleted": job_id }));
        }
        other => return Err(bad(format!("goal job {other}: put | list | show | run | log | enable | disable | rollback | rm"))),
    }
    Ok(0)
}

/// Wait for the run a request asked for (exit 0 ok, 1 not, 3 still running).
async fn wait_job(c: &Ctx, goal_id: &str, job_id: &str, request_id: &str, secs: u64) -> R<i32> {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let runs = c.agent.goals().job_runs(goal_id, job_id, 20).await?;
        if let Some(run) = runs.iter().find(|r| r.request_id.as_deref() == Some(request_id)) {
            print(run);
            return Ok(if run.status == crate::goal_jobs::JobRunStatus::Ok { 0 } else { 1 });
        }
        if std::time::Instant::now() >= end {
            print(&json!({ "requested": request_id, "note": "not finished yet" }));
            return Ok(3);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Host the agent's goals (and every session this identity drives) until
/// interrupted: the Loader's goals module without the Loader.
/// `30`, `30s`, `15m`, `3h`, `2d` → seconds.
fn duration_secs(text: &str) -> R<u64> {
    let t = text.trim();
    let (num, unit) = match t.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((i, _)) => (&t[..i], &t[i..]),
        None => (t, "s"),
    };
    let n: u64 = num.parse().map_err(|_| bad(format!("bad duration {text}")))?;
    let mul = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => return Err(bad(format!("bad duration {text} (<n>[s|m|h|d])"))),
    };
    Ok(n.saturating_mul(mul))
}

fn notify_brief(v: &crate::notify::NotifyView) -> Value {
    json!({
        "notify_id": v.notify_id,
        "url": v.url,
        "kind": v.kind,
        "status": v.status,
        "category": v.category,
        "level": v.level,
        "title": v.prompt.title,
        "source": v.source,
        "result": v.result,
        "closed_reason": v.closed_reason,
        "deliveries": v.deliveries,
    })
}

/// The open Turn and the input it is answering, of the session this
/// command runs in.
fn session_position() -> (Option<u64>, Option<String>) {
    let Some(state) = std::env::var("OPENDAN_SESSION_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .and_then(|d| SessionDir::open(&d).ok())
        .and_then(|sd| sd.state().ok())
    else {
        return (None, None);
    };
    let input = state
        .open_turn
        .as_ref()
        .and_then(|t| t.inputs.last().cloned());
    (Some(state.current_turn()), input)
}

async fn cmd_notify(mut a: Args) -> R<i32> {
    use crate::notify::*;
    let sub = a.next("notify command")?;
    let c = ctx(&a, None, false).await?;
    // The host's service as the Agent State carries it (files with --dev,
    // the host over kRPC); inside a session of a zone-hosted agent the
    // zone's msg-center, as the agent's app.
    let notify: Arc<dyn NotifyHost> = match StateNotify::of(c.agent.clone()) {
        Some(n) => n,
        None => match ZoneNotify::for_session_process().await {
            Ok(z) => Arc::new(z),
            Err(why) => {
                return Err(Fail {
                    code: 1,
                    msg: format!("notifications are not available here: {why}"),
                })
            }
        },
    };
    let inside = env_sid();
    let agent_did = c.agent.agent_did().to_string();
    // A request about a notification that is not open any more prints its
    // state and exits 5.
    let conflict = |e: OpenDanError| -> Fail {
        match &e {
            OpenDanError::NotifyConflict(state) => {
                println!("{state}");
                Fail { code: 5, msg: "the notification is closed".into() }
            }
            _ => e.into(),
        }
    };
    match sub.as_str() {
        "send" => {
            let sid = inside.ok_or_else(|| bad("notify send runs inside a session ($OPENDAN_SESSION_ID)"))?;
            let title = a.get("title").ok_or_else(|| bad("missing --title"))?;
            let level: Option<NotifyLevel> = a
                .get("level")
                .map(|l| serde_json::from_value(json!(l)).map_err(|_| bad(format!("bad --level {l}"))))
                .transpose()?;
            let expires_at_ms = a
                .get("expires-in")
                .map(|d| duration_secs(&d))
                .transpose()?
                .map(|s| crate::now_ms() + s * 1000);
            let call_id = std::env::var(agent_tool::llm_bash::ENV_CALL_ID).ok().filter(|c| !c.is_empty());
            let (turn, _) = session_position();
            let key = a.get("key").unwrap_or_else(|| {
                format!(
                    "{sid}:{}:notify:{}",
                    turn.unwrap_or(0),
                    call_id.clone().unwrap_or_else(|| uuid_like())
                )
            });
            let mut req = NotifySendReq::notice(String::new(), title, a.get("message").unwrap_or_default(), key);
            req.level = level;
            req.expires_at_ms = expires_at_ms;
            let mut source = NotifySource {
                session_id: Some(sid),
                turn,
                call_id,
                ..Default::default()
            };
            if c.agent.agent_root().is_some() {
                complete_notify_source(c.agent.as_ref(), &mut source).await;
            }
            if let Some(url) = a.get("url").map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) {
                if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with('/')) {
                    return Err(bad(format!("--url {url}: a link (https://…) or a path of this Zone (/…)")).into());
                }
                source.link = Some(url);
            }
            req.source = Some(source);
            let v = notify.send(req).await?;
            print(&json!({
                "notify_id": v.notify_id, "url": v.url, "status": v.status,
                "category": v.category, "deliveries": v.deliveries,
            }));
            Ok(0)
        }
        "list" => {
            let mut req = NotifyListReq {
                session_id: a.get("session"),
                goal_id: a.get("goal"),
                ..Default::default()
            };
            if a.has("open") || (inside.is_some() && !a.has("any-source")) {
                req.status = Some(vec![NotifyStatus::Open, NotifyStatus::Read]);
            }
            if inside.is_some() && !a.has("any-source") {
                req.agent_did = Some(agent_did);
            }
            let items = notify.list(req).await?;
            print(&items.iter().map(notify_brief).collect::<Vec<_>>());
            Ok(0)
        }
        "show" => {
            let id = a.next("<notify_id>")?;
            print(&notify.state(&id).await?);
            Ok(0)
        }
        "answer" | "ack" | "dismiss" => {
            let id = a.next("<notify_id>")?;
            let current = notify.state(&id).await?;
            let mut answer = NotifyAnswer {
                dismiss: sub == "dismiss" || a.has("dismiss"),
                option: a.get("option"),
                text: a.get("text"),
            };
            match (sub.as_str(), current.kind) {
                ("answer", NotifyKind::Notice) => {
                    return Err(bad(format!("{id} is a notice: acknowledge it with `notify ack {id}`")))
                }
                ("ack", NotifyKind::Input) => {
                    return Err(bad(format!("{id} asks a question: answer it with `notify answer {id} --option|--text`")))
                }
                ("ack", _) => answer = NotifyAnswer::default(),
                _ => {}
            }
            let via = match &inside {
                Some(sid) => {
                    if sub == "dismiss" || answer.dismiss {
                        return Err(bad("dismissing is the user's decision"));
                    }
                    if current.source.session_id.as_deref() == Some(sid.as_str()) {
                        print(&notify_brief(&current));
                        return Err(Fail { code: 6, msg: "this session sent the notification: it cannot answer it for the user".into() });
                    }
                    if current.status.is_closed() {
                        print(&notify_brief(&current));
                        return Err(Fail { code: 5, msg: "the notification is closed".into() });
                    }
                    let (_, input) = session_position();
                    Some(NotifyVia {
                        agent_did: agent_did.clone(),
                        session_id: Some(sid.clone()),
                        input,
                    })
                }
                None => None,
            };
            if current.kind == NotifyKind::Input && !answer.dismiss {
                if let Err(e) = answer.validate(&current.prompt) {
                    print(&notify_brief(&current));
                    return Err(bad(e));
                }
            }
            let v = notify.answer(&id, answer, via).await.map_err(conflict)?;
            print(&notify_brief(&v));
            Ok(0)
        }
        "cancel" => {
            let id = a.next("<notify_id>")?;
            if inside.is_some() {
                let current = notify.state(&id).await?;
                if current.source.agent_did.as_deref() != Some(agent_did.as_str()) {
                    print(&notify_brief(&current));
                    return Err(Fail { code: 6, msg: "only notifications of this agent can be canceled".into() });
                }
            }
            let reason = a.get("reason").unwrap_or_else(|| "canceled".into());
            print(&notify_brief(&notify.cancel(&id, &reason).await?));
            Ok(0)
        }
        other => Err(bad(format!("unknown notify command `{other}`"))),
    }
}

fn uuid_like() -> String {
    format!("{:x}", crate::now_ms())
}

async fn cmd_goal_serve(a: Args) -> R<i32> {
    let c = ctx(&a, None, true).await?;
    let root = c
        .agent
        .agent_root()
        .ok_or_else(|| bad("goal serve needs the AgentRoot (--agent-root / $OPENDAN_AGENT_ROOT)"))?
        .to_path_buf();
    let llm_context = match a.get("llm-context") {
        None => json!({ "tools": { "enabled": true } }),
        Some(s) => serde_json::from_str(&file_or_inline(&s)?)?,
    };
    let h = host(&c, &a)?;
    let idle = a.num::<u64>("idle-unload")?.map(Duration::from_secs);
    let sup = Supervisor::new(h, idle).with_goals(GoalHost::new(GoalHostOptions::new(
        root.join("sessions"),
        llm_context,
    )));
    let task = tokio::spawn(sup.clone().run());
    let _ = tokio::signal::ctrl_c().await;
    eprintln!("xagent: interrupted, hosting ends (sessions keep their committed state)");
    sup.shutdown().await;
    task.abort();
    let _ = task.await;
    print(&json!({ "kind": "interrupted", "goals": sup.goals().map(|g| g.status()) }));
    Ok(4)
}

// ---------------------------------------------------------------------------
// A Session process on a runtime without the agent's environment (a node
// session-runtime, primary-runtime TODO §6.1): its session is the context
// in its working directory; what needs the control side goes to
// AgentService over kRPC with the session's token.
// ---------------------------------------------------------------------------

/// The Session context of this process, when it has no agent environment:
/// `--session-context <path>` (taken out of `argv`), else the nearest
/// `.opendan/session.json` above the current directory.
fn remote_context(argv: &mut Vec<String>) -> Option<(PathBuf, crate::session_context::SessionContext)> {
    let explicit = argv.iter().position(|a| a == "--session-context").map(|i| {
        let path = argv.get(i + 1).cloned().unwrap_or_default();
        argv.drain(i..(i + 2).min(argv.len()));
        PathBuf::from(path)
    });
    let local = [
        "OPENDAN_SESSION_ID",
        crate::state::ENV_AGENT_ROOT,
        crate::state::ENV_AGENT_STATE_URL,
    ]
    .iter()
    .any(|v| std::env::var_os(v).is_some_and(|x| !x.is_empty()));
    if local && explicit.is_none() {
        return None;
    }
    let cwd = std::env::current_dir().ok()?;
    crate::session_context::discover(explicit.as_deref(), &cwd)
}

/// File arguments are read where the command runs: `--content-file <p>`
/// becomes `--content <text>`, `@<file>` values their text, and a `-` value
/// takes this process's stdin along.
fn inline_files(argv: Vec<String>) -> R<(Vec<String>, Option<String>)> {
    let mut out = Vec::with_capacity(argv.len());
    let mut stdin = None;
    let mut it = argv.into_iter();
    while let Some(arg) = it.next() {
        if arg == "--content-file" {
            let path = it.next().ok_or_else(|| bad("--content-file needs a path"))?;
            out.push("--content".to_string());
            out.push(std::fs::read_to_string(&path).map_err(|e| bad(format!("{path}: {e}")))?);
        } else if arg == "-" && stdin.is_none() {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)?;
            stdin = Some(text);
            out.push(arg);
        } else if let Some(file) = arg.strip_prefix('@').filter(|f| Path::new(f).is_file()) {
            out.push(std::fs::read_to_string(file)?);
        } else {
            out.push(arg);
        }
    }
    Ok((out, stdin))
}

async fn remote_main(remote: crate::session_context::SessionClient, cmd: String, argv: Vec<String>) -> R<i32> {
    let sid = remote.ctx.session_id.clone();
    if cmd == "task" {
        use agent_tool::task_bridge::{TaskBridgeRequest, TaskBridgeResponse};
        let mut a = Args::parse(argv, &[]);
        let op = task_op(&a.next("state | cancel")?)?;
        let request = TaskBridgeRequest {
            op,
            task_id: a.next("<task_id>")?,
            wait_ms: None,
        };
        let v = remote
            .call("session.task", json!({ "sid": sid, "request": request }))
            .await?;
        let resp: TaskBridgeResponse = serde_json::from_value(v)?;
        println!("{}", resp.text);
        return Ok(resp.exit_code());
    }
    let (argv, stdin) = inline_files(argv)?;
    let mut full = vec![cmd];
    full.extend(argv);
    let request = crate::session_context::HelperRequest {
        argv: full,
        stdin,
        call_id: env_call_id(),
    };
    let v = remote
        .call("session.helper", json!({ "sid": sid, "request": request }))
        .await?;
    let out: crate::session_context::HelperOutput = serde_json::from_value(v)?;
    print!("{}", out.stdout);
    eprint!("{}", out.stderr);
    Ok(out.exit_code)
}

async fn real_main() -> R<i32> {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() || matches!(argv[0].as_str(), "-h" | "--help" | "help") {
        println!("{USAGE}");
        return Ok(if argv.is_empty() { 2 } else { 0 });
    }
    let cmd = argv.remove(0);
    // `run -- <command>` is the session helper `agent-session run`; `xagent
    // run <sid>` drives a session.
    if cmd == "run" && argv.iter().any(|x| x == "--") && remote_context(&mut argv.clone()).is_none() {
        return cmd_runtime_run(argv).await;
    }
    if let Some((path, sc)) = remote_context(&mut argv) {
        // What only reads this machine runs here; the rest is the session's
        // business on the control side.
        match (cmd.as_str(), argv.first().map(String::as_str)) {
            ("runtime", Some("baseline")) => {}
            _ => {
                let client = crate::session_context::SessionClient { path, ctx: sc };
                return remote_main(client, cmd, argv).await;
            }
        }
    }
    // `--run` is a flag of `status` and takes a run id for `xllm`.
    let extra: &[&str] = match (cmd.as_str(), argv.first().map(String::as_str)) {
        ("status", _) => &["run"],
        ("todo", _) => &["json", "clear-accept"],
        ("skill", _) => &["json", "all", "stats"],
        ("runtime", Some("baseline")) => &["json", "check", "overlay"],
        ("runtime", Some("check")) => &["full"],
        ("workspace" | "runtime", Some("list")) | ("sessions", _) | ("recall", _) => &["json"],
        ("copy", _) => &["replace"],
        _ => &[],
    };
    let a = Args::parse(argv, extra);
    if a.has("help") {
        println!("{USAGE}");
        return Ok(0);
    }
    match cmd.as_str() {
        "new" => cmd_new(a).await,
        "run" => cmd_run(a).await,
        "serve" => cmd_serve(a).await,
        "post" => cmd_post(a).await,
        "ctl" => cmd_ctl(a).await,
        "status" => cmd_status(a).await,
        "list" => cmd_list(a).await,
        "behaviors" => cmd_behaviors(a).await,
        "xllm" => cmd_xllm(a).await,
        "schema" => cmd_schema(a),
        "workspace" => cmd_workspace(a).await,
        "runtime" => cmd_runtime(a).await,
        "recall" => cmd_recall(a).await,
        "sessions" => cmd_sessions(a).await,
        "read-session" => cmd_read_session(a).await,
        "artifact" => cmd_artifact(a).await,
        "create-worksession" => cmd_create_worksession(a).await,
        "wait" => cmd_wait(a).await,
        "goal" => cmd_goal(a).await,
        "notify" => cmd_notify(a).await,
        "todo" => cmd_todo(a).await,
        "task" => cmd_task(a).await,
        "skill" => cmd_skill(a).await,
        "sync" => cmd_sync(a).await,
        "copy" => cmd_copy(a).await,
        other => {
            eprintln!("xagent: unknown command `{other}`\n\n{USAGE}");
            Ok(2)
        }
    }
}

/// The command the `agent-session` wrapper runs. In the aios image `xagent`
/// is a symlink to the multi-call `opendan` executable and `current_exe()`
/// resolves symlinks, so prefer the `xagent` beside it.
fn session_cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let beside = exe
        .parent()?
        .join(format!("xagent{}", std::env::consts::EXE_SUFFIX));
    Some(if beside.exists() { beside } else { exe })
}

/// Run the `xagent` command line and exit with its status.
pub fn main() -> ! {
    let code = std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let rt = tokio::runtime::Runtime::new().expect("create tokio runtime");
            match rt.block_on(real_main()) {
                Ok(code) => code,
                Err(f) => {
                    eprintln!("xagent: {}", f.msg);
                    f.code
                }
            }
        })
        .expect("start xagent thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
    std::process::exit(code);
}

#[cfg(test)]
mod run_tests {
    use super::*;

    #[test]
    fn a_powershell_target_calls_the_command_with_its_words_quoted() {
        let words = |words: &[&str]| words.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        assert_eq!(run_command_line(&words(&["my prog", "it's", "$x"]), true), "& 'my prog' 'it''s' '$x'");
        assert_eq!(run_command_line(&words(&["Get-Process | Select -First 1"]), true), "Get-Process | Select -First 1");
    }
}

#[cfg(test)]
mod subscription_tests {
    use super::*;

    #[test]
    fn object_subscriptions_are_canonical_object_urls_of_this_zone() {
        let ok = |spec: &str| parse_subscription(spec).unwrap_or_else(|e| panic!("{spec}: {}", e.msg));
        let a = ok("active:object:OBJ://AIWorkspace/ws_1#head");
        let b = ok("active:object:obj://aiworkspace/ws_1#head");
        assert_eq!(a.id, b.id, "one object, one subscription");
        match &a.source {
            SubscriptionSource::ObjectEvent { object, event } => {
                assert_eq!((object.as_str(), event.as_str()), ("obj://aiworkspace/ws_1", "head"));
            }
            other => panic!("{other:?}"),
        }
        let Err(err) = parse_subscription("active:object:https://bob.example.org/home/bob/feed") else {
            panic!("another Zone's object has no events here");
        };
        assert!(err.msg.contains("no events this Zone delivers"), "{}", err.msg);
        assert!(parse_subscription("active:object:not a url").is_err());
    }
}
