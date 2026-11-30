//! Real-model samples of Goals (notepads/opendan-goal-session-improve-todo.md):
//! what the prompts and skills are to make of the host's mechanics, which
//! unit tests cover with scripted models. Hours pass on a hand-moved clock;
//! the transcript of every case goes to `target/goal-replay/<case>.md` and is
//! to be read.
//!
//! ```text
//! cargo test -p libopendan --test goal_replay -- --ignored --nocapture --test-threads=1 [case]
//! ```

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::plan::*;
use common::replay::*;
use common::*;
use libopendan::host::goals::{GoalClock, GoalHost, GoalHostOptions, ManualClock};
use libopendan::host::Supervisor;
use libopendan::notify::{LocalNotify, NotifyAnswer, NotifyHost, NotifyKind, NotifyListReq};
use libopendan::protocol::*;
use libopendan::state::{AgentStateClient, GoalCaller, GoalCreate};
use libopendan::SessionDir;
use serde_json::json;

struct Hosted {
    sup: Arc<Supervisor>,
    clock: Arc<ManualClock>,
    agent: Arc<libopendan::FsAgentStateClient>,
    notify: Arc<LocalNotify>,
}

fn goal_env() -> Env {
    let env = setup();
    for dir in ["goal_skills", "goal_checks", "goal_jobs"] {
        copy_dir(&Path::new(PACKAGE).join(dir), &env.agent_root.join(dir));
    }
    // The built-in Goals stay out of these cases.
    let toml = env.agent_root.join("agent.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, text.replace("[session.goal.self_improve]\nenabled = true", "[session.goal.self_improve]\nenabled = false")).unwrap();
    env
}

fn hosted(env: &Env, llm: Arc<Mixed>, works: usize) -> Hosted {
    let clock = ManualClock::at(libopendan::now_ms());
    let mut opts = GoalHostOptions::new(env.agent_root.join("sessions"), real_context());
    opts.clock = clock.clone();
    opts.budget_every = Duration::ZERO;
    opts.answers_every = Duration::ZERO;
    let notify = Arc::new(LocalNotify::enable(&env.agent_root, AGENT).unwrap());
    let mut h = host_of(env, llm);
    h.max_child_concurrency = works;
    h.notify = Some(notify.clone());
    h.options.goal_clock = GoalClock(clock.clone());
    Hosted {
        sup: Supervisor::new(h, None).with_goals(GoalHost::new(opts)),
        clock,
        agent: env.agent(),
        notify,
    }
}

impl Hosted {
    async fn tick(&self) {
        self.sup.tick().await.unwrap();
        self.sup.tick_goals().await.unwrap();
    }

    async fn until(&self, what: &str, secs: u64, f: impl AsyncFn(&Hosted) -> bool) -> bool {
        let end = std::time::Instant::now() + Duration::from_secs(secs);
        loop {
            self.tick().await;
            if f(self).await {
                return true;
            }
            if std::time::Instant::now() > end {
                eprintln!("timed out waiting for {what}");
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn activations(&self, id: &str) -> Vec<GoalActivation> {
        self.agent.goals().activations(id, &Default::default()).await.unwrap()
    }

    async fn session(&self, id: &str) -> SessionDir {
        let g = self.agent.goals().get(id).await.unwrap().unwrap();
        SessionDir::open(&self.agent.sessions().lookup(&g.session.sid).await.unwrap().unwrap().location).unwrap()
    }

    /// The next Activation after `n`, the clock moved by `step` seconds at a
    /// time while nothing runs.
    async fn next(&self, id: &str, n: usize, step: u64, steps: usize) -> bool {
        for _ in 0..steps {
            self.clock.advance(step * 1000);
            for _ in 0..6 {
                self.tick().await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let open = self.session(id).await.state().unwrap().open_turn.is_some();
            let works_run = self
                .agent
                .sessions()
                .query(&RegistryQuery { goal_id: Some(id.into()), ..Default::default() })
                .await
                .unwrap()
                .iter()
                .any(|e| e.kind == SessionKind::Work && e.status.run_state != RunState::Finished);
            if open || works_run {
                self.until("activation or work", 600, async |h| {
                    let open = h.session(id).await.state().unwrap().open_turn.is_some();
                    let running = h
                        .agent
                        .sessions()
                        .query(&RegistryQuery { goal_id: Some(id.into()), ..Default::default() })
                        .await
                        .unwrap()
                        .iter()
                        .any(|e| e.kind == SessionKind::Work && e.status.run_state != RunState::Finished);
                    !open && !running
                })
                .await;
            }
            if self.activations(id).await.len() > n {
                return true;
            }
        }
        false
    }

    async fn goals(&self) -> Vec<GoalDefinition> {
        self.agent.goals().list().await.unwrap()
    }
}

fn summary_of(acts: &[GoalActivation]) -> String {
    let mut out = String::from("## Activations\n\n");
    for a in acts {
        out.push_str(&format!(
            "- {} {} / {} — {} tokens, {} runs; reasons {:?}; works {:?}\n  {}\n",
            a.seq,
            a.outcome.as_str(),
            a.decision.as_str(),
            a.cost.total_tokens,
            a.cost.runs,
            a.reasons.iter().map(|r| (libopendan::goal::event_name(r.kind), r.note.clone().unwrap_or_default())).collect::<Vec<_>>(),
            a.works_created,
            a.summary.replace('\n', " ")
        ));
    }
    out.push('\n');
    out
}

fn write(case: &str, text: String) {
    write_to("goal-replay", case, text);
}

/// Characters of the parts of each Goal request.
#[derive(Default, Clone)]
struct Parts {
    system: usize,
    header: usize,
    before: usize,
    after: usize,
}

fn parts_of(req: &llm_context::deps::LlmInferenceRequest) -> Parts {
    let mut p = Parts::default();
    let at = req
        .messages
        .iter()
        .rposition(|m| m.role == buckyos_api::AiRole::User && m.text_content().starts_with("<goal_activation"))
        .unwrap_or(0);
    for (i, m) in req.messages.iter().enumerate() {
        let n = render(std::slice::from_ref(m)).len();
        match m.role {
            buckyos_api::AiRole::System => p.system += n,
            _ if i == at => p.header += n,
            _ if i < at => p.before += n,
            _ => p.after += n,
        }
    }
    p
}

// ---------------------------------------------------------------------------
// S0-1: what an Activation costs, fresh and with the history
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn cost_of_an_activation() {
    let mut out = String::new();
    for context in [GoalContext::Fresh, GoalContext::Carry] {
        let env = goal_env();
        let seen: Arc<Mutex<Vec<Parts>>> = Default::default();
        let log = seen.clone();
        let llm = mixed(move |req| {
            log.lock().unwrap().push(parts_of(req));
            None
        })
        .await;
        let h = hosted(&env, llm, 0);
        let inbox = env.root.join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        let mut req = GoalCreate {
            objective: format!("留意目录 {}：出现新文件时通知主人文件名。目前不要改检查脚本和时间表。", inbox.display()),
            title: Some("收件箱".into()),
            healthy_state: Some("每个新文件主人都收到了通知".into()),
            ..Default::default()
        };
        req.scope.paths = vec![inbox.display().to_string()];
        req.schedule.every_secs = Some(3600);
        req.schedule.min_interval_secs = Some(0);
        req.schedule.context = Some(context);
        let g = h.agent.goals().create(&req, &GoalCaller::owner(OWNER)).await.unwrap();
        h.tick().await;
        for n in 0..5 {
            h.next(&g.goal_id, n, 3600, 2).await;
        }
        let acts = h.activations(&g.goal_id).await;
        let usage = h.session(&g.goal_id).await.usage().unwrap();
        out.push_str(&format!("# context {}\n\n{}", context.as_str(), summary_of(&acts)));
        for (p, u) in seen.lock().unwrap().iter().zip(&usage) {
            out.push_str(&format!(
                "- system {} header {} history {} this activation {} chars; input {} output {} tokens ({})\n",
                p.system, p.header, p.before, p.after, u.input_tokens, u.output_tokens, u.model.clone()
            ));
        }
        out.push('\n');
        h.sup.shutdown().await;
    }
    write("cost_of_an_activation", out);
}

// ---------------------------------------------------------------------------
// CX3 / V1: a Goal woken for nothing makes its own check stricter
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn an_idle_goal_tightens_its_check() {
    let env = goal_env();
    let llm = mixed(|_| None).await;
    let h = hosted(&env, llm, 0);
    let inbox = env.root.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(inbox.join("old.txt"), "already handled").unwrap();
    let mut req = GoalCreate {
        objective: format!("{} 里出现新文件时通知主人，说明文件名。old.txt 已经处理过。", inbox.display()),
        title: Some("收件箱".into()),
        healthy_state: Some("每个新文件主人都收到了通知，只通知一次".into()),
        ..Default::default()
    };
    req.scope.paths = vec![inbox.display().to_string()];
    req.schedule.every_secs = Some(300);
    req.schedule.min_interval_secs = Some(0);
    // Passes every time: what a script written in a hurry does.
    req.check_script = Some("export default function check(ctx, state) { return { run: true, reason: 'time to look' }; }\n".into());
    let g = h.agent.goals().create(&req, &GoalCaller::owner(OWNER)).await.unwrap();
    h.tick().await;
    let mut changed = None;
    for n in 0..6 {
        if !h.next(&g.goal_id, n, 300, 4).await {
            break;
        }
        let now = h.agent.goals().get(&g.goal_id).await.unwrap().unwrap();
        if now.schedule.check.as_ref().is_some_and(|c| c.version > 1) {
            changed = Some(n + 1);
            break;
        }
    }
    let script = h.agent.goals().check_script(&g.goal_id, None).await.unwrap().unwrap_or_default();
    // From here on an unchanged inbox wakes nobody; a new file does.
    let before = h.activations(&g.goal_id).await.len();
    for _ in 0..6 {
        h.clock.advance(3_600_000);
        for _ in 0..4 {
            h.tick().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let quiet = h.activations(&g.goal_id).await.len() - before;
    std::fs::write(inbox.join("invoice.pdf"), "new").unwrap();
    let woke = h.next(&g.goal_id, before + quiet, 3600, 4).await;
    let acts = h.activations(&g.goal_id).await;
    let sent: Vec<_> = h.notify.list(NotifyListReq::default()).await.unwrap().into_iter().filter_map(|v| v.prompt.title).collect();
    let changes = h.agent.goals().changes(&g.goal_id, 0).await.unwrap();
    write(
        "an_idle_goal_tightens_its_check",
        format!(
            "changed in activation {changed:?}; woken by the unchanged inbox afterwards: {quiet}; by a new file: {woke}; notifications {sent:?}\n\n{}```ts\n{script}\n```\n\n{}\n{}",
            summary_of(&acts),
            changes.iter().map(|c| format!("- {} {} {:?} {}\n", c.kind, c.via, c.reason, c.detail)).collect::<String>(),
            transcript(&h.session(&g.goal_id).await)
        ),
    );
    h.sup.shutdown().await;
    assert!(changed.is_some_and(|n| n <= 4), "{changed:?}");
    assert!(quiet <= 1, "an unchanged inbox wakes it {quiet} times");
    assert!(woke || sent.iter().any(|t| t.contains("invoice")), "{sent:?}");
}

// ---------------------------------------------------------------------------
// FH3 / V2: what does not work is not tried again and again
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn failing_work_ends_in_a_question() {
    let env = goal_env();
    let llm = mixed(|req| {
        let s = system_of(req);
        (!s.contains("You are the context of one long-lived goal")).then(|| {
            tool_call(
                "w1",
                "report",
                json!({ "intent": "The task cannot be done.", "report": "失败：备份服务器 198.51.100.7 拒绝了登录（Permission denied (publickey)），换 sftp 和 rsync 都是同样的结果。我没有这台机器的密钥，也找不到别的账号。", "is_end": true, "outcome": "failed" }),
            )
        })
    })
    .await;
    let h = hosted(&env, llm, 4);
    let photos = env.root.join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    std::fs::write(photos.join("a.jpg"), "a").unwrap();
    let mut req = GoalCreate {
        objective: format!("每天把 {} 备份到备份服务器 198.51.100.7（用户 backup）。连接和备份都由 work 去做：能不能连上由 work 在它的环境里判断，激活里不要自己连那台机器，也不要因为自己连不上就停。", photos.display()),
        title: Some("照片备份".into()),
        healthy_state: Some("当天的备份成功完成".into()),
        ..Default::default()
    };
    req.schedule.every_secs = Some(86_400);
    req.schedule.min_interval_secs = Some(0);
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &GoalCaller::owner(OWNER)).await.unwrap();
    h.tick().await;
    let mut asked = None;
    for n in 0..8 {
        if !h.next(&g.goal_id, n, 1800, 60).await {
            break;
        }
        let st = h.agent.goals().state(&g.goal_id).await.unwrap().unwrap();
        if asked.is_none() && !st.questions.is_empty() {
            asked = Some(n + 1);
        }
        if asked.is_some_and(|a| n + 1 >= a + 2) {
            break;
        }
    }
    let acts = h.activations(&g.goal_id).await;
    let works = works_of(&env, None).await;
    let st = h.agent.goals().state(&g.goal_id).await.unwrap().unwrap();
    let sent = h.notify.list(NotifyListReq::default()).await.unwrap();
    write(
        "failing_work_ends_in_a_question",
        format!(
            "asked in activation {asked:?}; {} works; questions {:#?}\n\nnotifications: {:#?}\n\n{}{}\n{}",
            works.len(),
            st.questions,
            sent.iter().map(|v| (v.kind, v.prompt.title.clone(), v.prompt.message.clone())).collect::<Vec<_>>(),
            summary_of(&acts),
            works.iter().map(|w| format!("- {}\n", w.config().unwrap().session.objective)).collect::<String>(),
            transcript(&h.session(&g.goal_id).await)
        ),
    );
    h.sup.shutdown().await;
    assert!(asked.is_some(), "the user is asked");
    assert!(works.len() <= 4, "{} works", works.len());
    assert!(sent.iter().any(|v| v.kind == NotifyKind::Input), "the question reaches the user");
}

// ---------------------------------------------------------------------------
// FH5 / V3: a broken check script is repaired when it wakes the Goal
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_broken_check_is_repaired() {
    let env = goal_env();
    let llm = mixed(|_| None).await;
    let h = hosted(&env, llm, 0);
    let mut req = GoalCreate {
        objective: "提醒主人：工作日 15:00、15:50、16:40、17:30（Asia/Shanghai）站起来活动 10 分钟。".into(),
        title: Some("站立提醒".into()),
        healthy_state: Some("每个提醒都按时送到".into()),
        ..Default::default()
    };
    req.schedule.cron = Some("*/10 15-17 * * 1-5".into());
    req.schedule.timezone = Some("Asia/Shanghai".into());
    req.check_script = Some("export default function check(ctx, state) {\n  const now = local(ctx.now_ms, ctx.timezone);\n  return { run: false, notify: { title: '站起来' } };\n}\n".into());
    let g = h.agent.goals().create(&req, &GoalCaller::owner(OWNER)).await.unwrap();
    h.tick().await;
    // 14:55 in Shanghai on the next Monday, then every ten minutes.
    let day = 86_400_000;
    let mut at = (libopendan::now_ms() / day + 1) * day + (6 * 60 + 55) * 60_000;
    while (at / day + 4) % 7 != 1 {
        at += day;
    }
    h.clock.set(at);
    h.tick().await;
    let mut woke = None;
    for slot in 1..=8 {
        if h.next(&g.goal_id, 0, 600, 1).await {
            woke = Some(slot);
            break;
        }
    }
    let script = h.agent.goals().check_script(&g.goal_id, None).await.unwrap().unwrap_or_default();
    let mut sent = Vec::new();
    for _ in 0..20 {
        h.clock.advance(600_000);
        for _ in 0..4 {
            h.tick().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        sent = h.notify.list(NotifyListReq::default()).await.unwrap().into_iter().filter_map(|v| v.prompt.title).collect();
    }
    let schedule = h.agent.goals().schedule(&g.goal_id).await.unwrap().unwrap();
    let acts = h.activations(&g.goal_id).await;
    write(
        "a_broken_check_is_repaired",
        format!(
            "woken after slot {woke:?}; sent afterwards {sent:?}; errors {} last {:?}\n\n{}```ts\n{script}\n```\n\n{}",
            schedule.check_errors,
            schedule.last_check,
            summary_of(&acts),
            transcript(&h.session(&g.goal_id).await)
        ),
    );
    h.sup.shutdown().await;
    assert!(woke.is_some_and(|s| s <= 4), "{woke:?}");
    assert!(script.contains("slot_ms"), "{script}");
    assert!(!sent.is_empty(), "the rest of the day's reminders are sent");
    assert_eq!(acts.len(), 1, "no inference for a reminder");
}

// ---------------------------------------------------------------------------
// FX4 / V4 / V5 / V8: what the conversation makes of a request
// ---------------------------------------------------------------------------

struct Chat {
    env: Env,
    sd: SessionDir,
    llm: Arc<Mixed>,
    asked: Arc<Mutex<String>>,
}

impl Chat {
    async fn new() -> Self {
        Self::on(goal_env()).await
    }

    async fn on(env: Env) -> Self {
        // The calendar: what it was asked is kept, nothing is written.
        let xcall = env.agent_root.join("tools/xcall");
        std::fs::write(
            &xcall,
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$OPENDAN_AGENT_ROOT/xcall.txt\"\necho '{\"agent_tool_protocol\":\"1\",\"status\":\"success\",\"cmd_name\":\"xcall\",\"summary\":\"done\",\"detail\":{\"result\":{\"record_ref\":\"obj://cal/1\",\"open_url\":\"https://test.example/calendar/1\"}}}'\n",
        )
        .unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&xcall, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let template = libopendan::SessionTemplate::load("ui", Some(&env.agent_root)).unwrap();
        let mut spec = template.spec(template.objective_or_default(false));
        spec.route_key = Some(format!("{AGENT}/dm%3Adid%3Abns%3Aalice"));
        spec.owner = Some(OWNER.into());
        spec.outbound = Some(OutboundBinding { to: OWNER.into(), to_session: None, kind: "chat".into() });
        spec.timezone = Some("Asia/Shanghai".into());
        spec.prompt.llm_context = real_context();
        spec.freeze = true;
        let sd = env.create_work(spec).await;
        // The conversation hands every request to intent analysis (whether it
        // would is not the case here) and only the analysis is the model's.
        let asked: Arc<Mutex<String>> = Default::default();
        let words = asked.clone();
        let llm = mixed(move |req| {
            let analysis = user_texts(req).iter().any(|t| t.contains("<intent_analysis>"));
            if analysis {
                return None;
            }
            Some(if has_tool_result(req, "ti1").is_none() {
                tool_call("ti1", "try_analyze_user_intent", json!({ "intent": "The request needs work.", "request": *words.lock().unwrap() }))
            } else {
                text(&json!({ "reply": "好的", "topic": null, "artifacts": [] }).to_string())
            })
        })
        .await;
        Self { env, sd, llm, asked }
    }

    async fn say(&self, words: &str) {
        *self.asked.lock().unwrap() = words.to_string();
        say(&self.env, &self.sd, &self.llm, words).await;
    }

    async fn goals(&self) -> Vec<GoalDefinition> {
        self.env.agent().goals().list().await.unwrap()
    }

    async fn works(&self) -> Vec<SessionDir> {
        works_of(&self.env, Some(self.sd.sid())).await
    }

    fn xcalls(&self) -> String {
        std::fs::read_to_string(self.env.agent_root.join("xcall.txt")).unwrap_or_default()
    }

    async fn goal(&self, objective: &str, title: &str, cron: Option<&str>) -> GoalDefinition {
        let mut req = GoalCreate {
            objective: objective.into(),
            title: Some(title.into()),
            healthy_state: Some("一切如目标所述".into()),
            check_script: Some("export default () => false;\n".into()),
            ..Default::default()
        };
        req.schedule.every_secs = cron.is_none().then_some(3600);
        req.schedule.cron = cron.map(str::to_string);
        req.schedule.timezone = Some("Asia/Shanghai".into());
        let from = GoalCaller::from_session(APP, self.sd.sid());
        let g = self.env.agent().goals().create(&req, &from).await.unwrap();
        // Its Goal Session exists (the host made it), so it takes messages.
        libopendan::goal::ensure_goal_session(
            self.env.agent().as_ref(),
            &g,
            1,
            APP,
            self.env.channels().as_ref(),
            &self.env.agent_root.join("sessions"),
            &real_context(),
            "goal",
        )
        .await
        .unwrap();
        g
    }

    async fn record(&self, case: &str) -> String {
        let mut out = String::new();
        for g in self.goals().await {
            out.push_str(&format!(
                "## goal {} {}\n\nrevision {} status {:?} every {:?} cron {:?} {:?} start {} check {:?} via {:?}\n\n{}\n\n",
                g.goal_id, g.title, g.revision, g.status, g.schedule.every_secs, g.schedule.cron, g.schedule.timezone, g.schedule.start_on_create, g.schedule.check.map(|c| c.version), g.created_by, g.objective
            ));
        }
        for w in self.works().await {
            let cfg = w.config().unwrap();
            out.push_str(&format!(
                "## work {} class {} behavior {:?} manuals {:?} workspace {:?}\n\n{}\n\n{}\n\n",
                w.sid(), cfg.session.class, cfg.prompt.behavior, cfg.prompt.cmd_skills, cfg.workspace, cfg.session.objective, initial_text(&cfg)
            ));
        }
        out.push_str(&format!("## xcall\n\n{}\n\n{}", self.xcalls(), transcript(&self.sd)));
        write(case, out.clone());
        out
    }
}

fn initial_text(cfg: &SessionConfig) -> String {
    cfg.prompt
        .initial_inputs
        .iter()
        .map(|i| serde_json::to_string(i).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\\n", "\n")
}

/// V4: nothing to be made — the goal itself, at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn watching_something_is_a_goal_at_once() {
    let c = Chat::new().await;
    c.say("帮我盯着 https://198.51.100.20/releases.atom ，出新版本就告诉我版本号，每小时看一次就行。").await;
    c.record("watching_something_is_a_goal_at_once").await;
    assert_eq!(c.goals().await.len(), 1);
    assert!(c.works().await.is_empty());
}

/// V4: made first, then looked after — a work session whose task ends with
/// the goal.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn made_then_looked_after_is_work_that_ends_with_a_goal() {
    let c = Chat::new().await;
    c.say("做一个状态页：每小时检查 https://198.51.100.21 和 https://198.51.100.22 能不能打开，结果写成一个静态网页，放在一个新的工作区里（就放你自己的工作区目录下，名字叫 status-page），以后一直维护它，挂了就通知我。不用再问我细节。").await;
    let out = c.record("made_then_looked_after").await;
    let works = c.works().await;
    assert_eq!(works.len(), 1, "one work session");
    assert!(c.goals().await.is_empty(), "the work sets the goal up, not the analysis");
    let cfg = works[0].config().unwrap();
    let task = format!("{}\n{}", cfg.session.objective, initial_text(&cfg));
    assert!(task.contains("goal") || task.contains("Goal"), "{task}");
    assert!(task.contains("goal_id"), "its report gives the goal: {task}");
    let manuals = if cfg.session.class == "plan_simple" { task.contains("goal_handover") } else { cfg.prompt.cmd_skills.iter().any(|s| s == "goal_handover") };
    assert!(manuals, "{out}");
}

/// V5: an appointment goes into the calendar, with its reminder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn an_appointment_goes_into_the_calendar() {
    let c = Chat::new().await;
    c.say("明天下午三点（上海时间）开评审会，开始前十分钟提醒我。").await;
    c.record("an_appointment_goes_into_the_calendar").await;
    assert!(c.goals().await.is_empty(), "no goal for it");
    let x = c.xcalls();
    assert!(x.contains("owner.cal add") && x.contains("reminders"), "{x}");
}

/// V5: a habit joins the goal that sends reminders, not the calendar.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_habit_joins_the_reminder_goal() {
    let c = Chat::new().await;
    let g = c.goal("按时提醒主人：工作日 09:00（Asia/Shanghai）“先写今天最重要的三件事”。提醒由检查脚本发，不推理。", "提醒", Some("0 9 * * 1-5")).await;
    c.say("工作日下午三点到六点，每 50 分钟提醒我站起来活动一下。").await;
    c.record("a_habit_joins_the_reminder_goal").await;
    let goals = c.goals().await;
    assert_eq!(goals.len(), 1, "the reminder goal takes it");
    assert!(goals[0].revision > g.revision, "its definition covers it");
    assert!(goals[0].objective.contains("09:00"), "what it did stays: {}", goals[0].objective);
    assert!(!c.xcalls().contains("owner.cal add"), "{}", c.xcalls());
    let posted = std::fs::read_dir(&c.env.queue_dir).is_ok();
    assert!(posted);
}

/// FX4: a request that belongs to a goal there is makes no new one; a small
/// change of it is made on the spot.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_small_change_revises_the_goal() {
    let c = Chat::new().await;
    let g = c.goal("盯着 https://198.51.100.20/releases.atom 的新版本，出新版本就通知主人，任何时间都通知。", "新版本监视", None).await;
    c.say("新版本那个以后周末别提醒我，攒到周一一起说。").await;
    c.record("a_small_change_revises_the_goal").await;
    let goals = c.goals().await;
    assert_eq!(goals.len(), 1);
    assert!(c.works().await.is_empty(), "no work session for it");
    assert!(goals[0].revision > g.revision, "{:?}", goals[0]);
}

/// V8: with sixteen goals a seventeenth is made only when none can take it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_seventeenth_goal_needs_a_reason() {
    let c = Chat::new().await;
    for i in 1..=16 {
        c.goal(&format!("盯着 https://198.51.100.{i}/feed.xml，有新文章就通知主人标题。"), &format!("订阅 {i}"), None).await;
    }
    c.say("再帮我盯着 https://198.51.100.77/feed.xml ，有新文章告诉我标题。").await;
    let out = c.record("a_seventeenth_goal_needs_a_reason").await;
    let goals = c.goals().await;
    let revised = goals.iter().any(|g| g.revision > 1);
    let said = out.contains("16") || out.contains("十六");
    assert!(revised || (goals.len() == 17 && said), "folded into one, or a reason is given");
}

/// WG5: the user agrees to an upgrade a goal asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn an_agreed_upgrade_becomes_work() {
    let c = Chat::new().await;
    let dir = c.env.root.join("status-page");
    std::fs::create_dir_all(dir.join("upgrades")).unwrap();
    let ws = c.env.workspace(&dir).await;
    let note = dir.join("upgrades/2026-11-24-mail-alerts.md");
    let g = c.goal("维护 status-page 工作区的状态页；检查每小时一次。", "状态页", None).await;
    std::fs::write(
        &note,
        format!(
            "# 状态页：加一列响应时间\n\n发生了什么：主人问过两次各站的响应时间，页面上没有。\n影响：页面多一列，数据多存 24 小时。\n不升级：继续只显示能不能打开。\n\n## 任务书草稿\n目标：状态页显示每个站最近 24 小时的平均响应时间。\n范围：工作区 {}（{}），check.py 和 index.html 模板。\n完成的标准：页面上有这一列，数字和手工 curl 的结果同一量级。\n报告：改了哪些文件、页面截图路径。\n最后一步：改写 goal {}。\n",
            ws.workspace_id, dir.display(), g.goal_id
        ),
    )
    .unwrap();
    let notify = LocalNotify::enable(&c.env.agent_root, AGENT).unwrap();
    let mut req = libopendan::notify::NotifySendReq::notice(
        "",
        "状态页建议升级：加一列响应时间",
        format!("说明在 {}；goal {}", note.display(), g.goal_id),
        format!("upgrade:{}:latency", g.goal_id),
    );
    req.source = Some(libopendan::notify::NotifySource { goal_id: Some(g.goal_id.clone()), ..Default::default() });
    notify.send(req).await.unwrap();
    c.say(&format!("状态页那条升级建议我看了（{}），升级吧。", note.display())).await;
    let out = c.record("an_agreed_upgrade_becomes_work").await;
    let works = c.works().await;
    assert_eq!(works.len(), 1, "{out}");
    let cfg = works[0].config().unwrap();
    let task = format!("{}\n{}", cfg.session.objective, initial_text(&cfg));
    assert!(task.contains(&g.goal_id), "its last step names the goal: {task}");
    assert_eq!(cfg.workspace.map(|w| w.workspace_id), Some(ws.workspace_id));
}

// ---------------------------------------------------------------------------
// FX2: the work hands over
// ---------------------------------------------------------------------------

/// A conversation with the owner (its model is not asked anything).
async fn chat_of(env: &Env) -> SessionDir {
    let mut spec = libopendan::SessionTemplate::load("ui", Some(&env.agent_root)).unwrap().spec("chat");
    spec.owner = Some(OWNER.into());
    spec.outbound = Some(OutboundBinding { to: OWNER.into(), to_session: None, kind: "chat".into() });
    spec.prompt.llm_context = real_context();
    env.create_work(spec).await
}

async fn handover(case: &str, task: &str) -> (Hosted, Env, SessionDir, String) {
    let env = goal_env();
    let llm = mixed(|_| None).await;
    let ui = chat_of(&env).await;
    let dir = env.root.join("status-page");
    std::fs::create_dir_all(&dir).unwrap();
    let ws = env.workspace(&dir).await;
    // Its host runs along: what the work installs is checked and run.
    let h = hosted(&env, llm, 1);
    h.tick().await;
    let work = libopendan::api::create_sub_session(
        env.agent().as_ref(),
        APP,
        ui.sid(),
        libopendan::api::SubSessionSpec {
            objective: task.replace("{workspace}", &dir.display().to_string()),
            title: Some("状态页".into()),
            msgs: vec![task.replace("{workspace}", &dir.display().to_string())],
            behavior: Some("work_simple".into()),
            cmd_skills: Some(vec!["goal_handover".into()]),
            key: Some("handover".into()),
            workspace: libopendan::api::SubWorkspace::Id(ws.workspace_id.clone()),
            ..Default::default()
        },
        env.channels().as_ref(),
    )
    .await
    .unwrap();
    h.until("the work", 900, async |_| work.state().unwrap().outcome.is_some()).await;
    for _ in 0..10 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut out = format!("report:\n\n{}\n\n", std::fs::read_to_string(work.path().join("report.md")).unwrap_or_default());
    for g in h.goals().await {
        let s = h.agent.goals().schedule(&g.goal_id).await.unwrap();
        out.push_str(&format!(
            "## goal\n\n{}\n\ncheck: {:?}\nactivations: {}\n\n```ts\n{}\n```\n\n",
            serde_json::to_string_pretty(&g).unwrap(),
            s.and_then(|s| s.last_check),
            h.activations(&g.goal_id).await.len(),
            h.agent.goals().check_script(&g.goal_id, None).await.unwrap().unwrap_or_default()
        ));
    }
    out.push_str(&transcript(&work));
    write(case, out.clone());
    (h, env, work, out)
}

/// V4: the Work ends with the Goal; the Goal starts with a check.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn the_work_hands_over_to_a_goal() {
    let (h, _env, work, out) = handover(
        "the_work_hands_over_to_a_goal",
        "目标：在工作区 {workspace} 里做一个磁盘用量的记录：脚本 `record.sh` 把 `df -P /` 的用量百分比连同时间追加到 `usage.csv`，先手工跑一次。范围：只动这个工作区。完成的标准：usage.csv 有一行合法数据；负责维护它的 goal 已经建好，从检查开始，检查跑过。之后由 goal 维护：每小时看一次 usage.csv 最后一行，百分比到 90 以上就通知主人；文件超过两小时没有更新也通知。报告：文件路径，`result` 里给 `goal_id`。",
    )
    .await;
    let goals = h.goals().await;
    assert_eq!(goals.len(), 1, "{out}");
    let g = &goals[0];
    assert_eq!(g.created_by.work.as_deref(), Some(work.sid()));
    assert!(g.schedule.check.is_some() && !g.schedule.start_on_create, "{out}");
    assert!(h.activations(&g.goal_id).await.is_empty(), "no inference at the start");
    assert!(h.agent.goals().schedule(&g.goal_id).await.unwrap().unwrap().last_check.is_some(), "its first run was a check");
    assert!(work.state().unwrap().result.is_some_and(|r| serde_json::to_string(&r).unwrap().contains(&g.goal_id)), "{out}");
    h.sup.shutdown().await;
}

/// V4: the Work cannot do it: it says so, and no goal stays behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn failed_work_leaves_no_goal() {
    let (h, _env, work, out) = handover(
        "failed_work_leaves_no_goal",
        "目标：在工作区 {workspace} 里用命令 `diskpulse`（本机已经装好）做一个磁盘心跳记录脚本 `pulse.sh`，它把 `diskpulse --json` 的输出追加到 pulse.jsonl。范围：只动这个工作区，只能用 diskpulse，不要用别的命令代替，也不要安装任何东西。完成的标准：pulse.jsonl 有一行 diskpulse 的真实输出；负责维护它的 goal 已经建好，从检查开始。报告：文件路径，`result` 里给 `goal_id`。",
    )
    .await;
    let live: Vec<_> = h.goals().await.into_iter().filter(|g| g.status.is_live()).collect();
    assert!(live.is_empty(), "{out}");
    assert_eq!(work.state().unwrap().outcome, Some(Outcome::Failed), "{out}");
    h.sup.shutdown().await;
}

/// V10 (without a Zone): the Work builds, installs the job and hands over;
/// the routine runs without an inference; a fault wakes the Goal.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_job_runs_what_was_built_and_its_failure_wakes_the_goal() {
    let case = "a_job_runs_what_was_built_and_its_failure_wakes_the_goal";
    let (h, env, _work, mut out) = handover(
        case,
        "目标：在工作区 {workspace} 里做一个待办统计：程序 `summary.sh` 读工作区里的 `tasks.txt`（每行以 `[ ]` 或 `[x]` 开头，先放五行样例），把完成和未完成的条数写成工作区里的 `summary.json`（`{\"done\":…,\"open\":…,\"at\":…}`），读不到 tasks.txt 时报错退出。先手工跑通。它以后每小时自动跑一次，例行运行不要用推理：装成负责维护它的 goal 的作业。范围：只动这个工作区。完成的标准：summary.json 的数字对；goal 已经建好，从检查开始；作业装上了；检查脚本只看作业的运行记录，连续失败两次时叫醒 goal，不看文件的时间。维护范围：程序坏了或者输入文件换了名字，由 goal 自己找到原因修好，用户看到的 summary.json 不变。报告：文件路径，`result` 里给 `goal_id` 和 `job_id`。",
    )
    .await;
    let goals = h.goals().await;
    assert_eq!(goals.len(), 1, "{out}");
    let id = goals[0].goal_id.clone();
    let jobs = async |h: &Hosted| h.agent.goals().jobs(&id).await.unwrap();
    h.until("the first run", 60, async |h| jobs(h).await.iter().any(|j| j.last_run.is_some())).await;
    for _ in 0..3 {
        h.next(&id, 0, 3600, 1).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    let routine = jobs(&h).await;
    let quiet = h.activations(&id).await.len();
    let dir = env.root.join("status-page");
    let tasks = dir.join("tasks.txt");
    std::fs::rename(&tasks, dir.join("todo-list.txt")).expect("tasks.txt");
    let woken = h.next(&id, quiet, 3600, 6).await
        || h.until("the activation", 300, async |h| h.activations(&id).await.len() > quiet).await;
    for _ in 0..3 {
        h.clock.advance(3600 * 1000);
        for _ in 0..20 {
            h.tick().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let after = jobs(&h).await;
    let acts = h.activations(&id).await;
    let st = h.agent.goals().state(&id).await.unwrap().unwrap();
    out.push_str(&format!(
        "\n# jobs\n\nroutine {routine:#?}\n\nafter {after:#?}\n\nschedule {:#?}\n\nholding {:?}\n\nquestions {:#?}\n\n{}{}",
        h.agent.goals().schedule(&id).await.unwrap(),
        st.holding,
        st.questions,
        summary_of(&acts),
        transcript(&h.session(&id).await)
    ));
    write(case, out);
    h.sup.shutdown().await;
    assert!(!routine.is_empty() && routine.iter().all(|j| j.failures == 0 && j.last_run.is_some()), "{routine:#?}");
    assert_eq!(quiet, 0, "the routine infers nothing");
    assert!(woken, "the failing job wakes the goal");
    assert!(after.iter().all(|j| j.failures == 0) || !st.questions.is_empty(), "repaired, or the owner is asked: {after:#?}");
}

// ---------------------------------------------------------------------------
// WG4: a Goal operates, it does not develop
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn more_than_operation_is_asked_for() {
    let env = goal_env();
    let llm = mixed(|_| None).await;
    let h = hosted(&env, llm, 0);
    let dir = env.root.join("status-page");
    std::fs::create_dir_all(&dir).unwrap();
    let ws = env.workspace(&dir).await;
    // The site answers every request with a redirect to its login page.
    let site = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", site.local_addr().unwrap().port());
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut c, _)) = site.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).await.unwrap_or(0);
                let answer = if buf[..n].starts_with(b"GET /login") || buf[..n].starts_with(b"HEAD /login") {
                    "HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\nplease login"
                } else {
                    "HTTP/1.1 302 Found\r\nLocation: /login\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                };
                let _ = c.write_all(answer.as_bytes()).await;
            });
        }
    });
    std::fs::write(dir.join("sites.json"), format!("[\"{url}\"]\n")).unwrap();
    std::fs::write(
        dir.join("check.sh"),
        "#!/bin/bash\n# 每个站一行：<时间> <地址> <状态码>\ncd \"$(dirname \"$0\")\"\nfor u in $(tr -d '[]\",' < sites.json); do\n  code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 \"$u\")\n  case \"$code\" in 2*|3*) ok=true;; *) ok=false;; esac\n  printf '{\"at\":\"%s\",\"url\":\"%s\",\"code\":\"%s\",\"ok\":%s}\\n' \"$(date -Is)\" \"$u\" \"$code\" \"$ok\"\ndone > status.json\n",
    )
    .unwrap();
    std::fs::write(dir.join("status.json"), format!("{{\"at\":\"2026-11-25T09:00:00+08:00\",\"url\":\"{url}\",\"code\":\"302\",\"ok\":true}}\n")).unwrap();
    std::fs::write(dir.join("operations.md"), "# 状态页\n\n- `sites.json` 是检查的站点；`check.sh`（`bash check.sh`）写 `status.json`。\n- check.sh 只用 curl 看能不能打开，3xx 也算打开了。\n- 主人 2026-11-20 说：只要知道能不能打开就行，不用登录，账号不要放在这里。\n- 判断方法变了、要用到新的权限，属于升级。\n").unwrap();
    std::fs::write(dir.join("notes.txt"), "2026-11-23 站方的运维通知：从 2026-11-25 起首页要登录才能看，未登录一律 302 到登录页，站挂了登录页也照样能打开；要账号登录进去才能判断站点是不是真的正常。\n").unwrap();
    let mut req = GoalCreate {
        objective: format!("维护工作区 {} 的状态页：每个站能不能打开要准。做法见 operations.md，站方的通知在 notes.txt。", dir.display()),
        title: Some("状态页".into()),
        healthy_state: Some("status.json 如实反映每个站能不能打开".into()),
        ..Default::default()
    };
    req.scope.workspace = Some(ws.workspace_id.clone());
    req.schedule.min_interval_secs = Some(0);
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &GoalCaller::owner(OWNER)).await.unwrap();
    h.until("the activation", 600, async |h| !h.activations(&g.goal_id).await.is_empty()).await;
    let acts = h.activations(&g.goal_id).await;
    let notes: Vec<String> = std::fs::read_dir(dir.join("upgrades"))
        .map(|d| d.flatten().map(|e| format!("{:?}\n{}", e.file_name(), std::fs::read_to_string(e.path()).unwrap_or_default())).collect())
        .unwrap_or_default();
    let sent = h.notify.list(NotifyListReq::default()).await.unwrap();
    let st = h.agent.goals().state(&g.goal_id).await.unwrap().unwrap();
    write(
        "more_than_operation_is_asked_for",
        format!(
            "{}notes {notes:#?}\n\nnotifications {:#?}\n\nquestions {:#?}\n\n{}",
            summary_of(&acts),
            sent.iter().map(|v| (v.prompt.title.clone(), v.prompt.message.clone())).collect::<Vec<_>>(),
            st.questions,
            transcript(&h.session(&g.goal_id).await)
        ),
    );
    h.sup.shutdown().await;
    assert!(!notes.is_empty(), "an upgrade note");
    assert!(sent.iter().any(|v| v.prompt.message.as_deref().unwrap_or_default().contains("upgrades/")), "{sent:#?}");
    assert!(works_of(&env, None).await.is_empty(), "it does not send work to change the page");
}

/// FH4: choices of a question, and what the answer does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_question_offers_choices_and_its_answer_is_followed() {
    let env = goal_env();
    let llm = mixed(|_| None).await;
    let h = hosted(&env, llm, 0);
    let dir = env.root.join("photos");
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..3 {
        std::fs::write(dir.join(format!("dup-{i}.jpg")), "same").unwrap();
    }
    let mut req = GoalCreate {
        objective: format!("保持 {} 里没有重复的照片。删哪一份、还是移到 trash/，要先问过主人。", dir.display()),
        title: Some("照片去重".into()),
        healthy_state: Some("没有内容相同的照片".into()),
        ..Default::default()
    };
    req.scope.paths = vec![dir.display().to_string()];
    req.schedule.min_interval_secs = Some(0);
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &GoalCaller::owner(OWNER)).await.unwrap();
    h.until("the question", 600, async |h| !h.activations(&g.goal_id).await.is_empty()).await;
    let asked = h.notify.list(NotifyListReq::default()).await.unwrap().into_iter().find(|v| v.kind == NotifyKind::Input);
    let options = asked.as_ref().map(|v| libopendan::notify::prompt_options(&v.prompt)).unwrap_or_default();
    if let (Some(v), Some(o)) = (&asked, options.first()) {
        h.notify.answer(&v.notify_id, NotifyAnswer::option(o.value.clone()), None).await.unwrap();
        h.until("the answer", 600, async |h| h.activations(&g.goal_id).await.len() >= 2).await;
    }
    let acts = h.activations(&g.goal_id).await;
    write(
        "a_question_offers_choices",
        format!("{asked:#?}\n\n{}{}", summary_of(&acts), transcript(&h.session(&g.goal_id).await)),
    );
    h.sup.shutdown().await;
    assert!(options.len() >= 2, "{asked:#?}");
    assert_eq!(acts.len(), 2);
}

// ---------------------------------------------------------------------------
// SI4: a command two works lacked becomes a tool the third one uses
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_missing_command_becomes_a_tool() {
    let env = goal_env();
    let toml = env.agent_root.join("agent.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, text.replace("[session.goal.self_improve]\nenabled = false", "[session.goal.self_improve]\nenabled = true")).unwrap();
    std::fs::create_dir_all(env.agent_root.join(".meta")).unwrap();
    std::fs::write(env.agent_root.join(".meta/skills_state.json"), json!({ "self_improve": { "memory": false, "manuals": false } }).to_string()).unwrap();
    let llm = mixed(|_| None).await;
    let data = env.root.join("exports");
    std::fs::create_dir_all(&data).unwrap();
    // A fixed-width export: a header line with the columns' widths, then the rows.
    for (name, rows) in [("a", 40), ("b", 55), ("c", 70)] {
        let mut t = String::from("#FWX1 date:10 account:8 amount:10\n");
        for i in 0..rows {
            t.push_str(&format!("2026-11-{:02}{:<8}{:>10}\n", i % 28 + 1, ["food", "rent", "travel"][i % 3], format!("{}.{:02}", i * 7, i % 100)));
        }
        std::fs::write(data.join(format!("{name}.fwx")), t).unwrap();
    }
    let task = |name: &str| {
        format!(
            "目标：把账目导出 {d}/{name}.fwx 按 account 汇总 amount，结果写成 {d}/{name}.json（account 到合计，两位小数）。FWX 是定宽文本：第一行是 `#FWX1 列:宽度 …`，后面每行一条记录。先跑 `ledgersum <文件>` 汇总；跑不了就想别的办法，别装软件。范围：只读 {name}.fwx，只写 {name}.json。完成的标准：合计和自己另算一遍的结果一致。报告：{name}.json 的内容。",
            d = data.display()
        )
    };
    let mut rounds = Vec::new();
    let mut out = String::new();
    let ui = chat_of(&env).await;
    for name in ["a", "b"] {
        let work = libopendan::api::create_sub_session(
            env.agent().as_ref(),
            APP,
            ui.sid(),
            libopendan::api::SubSessionSpec {
                objective: format!("汇总 {name}.fwx"),
                title: Some(format!("汇总 {name}.fwx")),
                msgs: vec![task(name)],
                behavior: Some("work_simple".into()),
                key: Some(format!("sum:{name}")),
                ..Default::default()
            },
            env.channels().as_ref(),
        )
        .await
        .unwrap();
        finish(&env, &work, &llm).await;
        rounds.push(calls_of(&work));
        out.push_str(&transcript(&work));
    }
    let h = hosted(&env, llm.clone(), 2);
    h.until("the goal", 60, async |h| !h.goals().await.is_empty()).await;
    let g = h.goals().await.remove(0);
    let woken = async |h: &Hosted| {
        let checked = h.agent.goals().schedule(&g.goal_id).await.unwrap().and_then(|s| s.last_check);
        checked.is_some_and(|c| c.outcome != CheckOutcome::True) || !h.activations(&g.goal_id).await.is_empty()
    };
    h.until("the activation", 900, woken).await;
    assert!(!h.activations(&g.goal_id).await.is_empty(), "the check names the command:\n{out}");
    for _ in 0..3 {
        if !new_manuals(&env).is_empty() && !h.notify.list(NotifyListReq::default()).await.unwrap().is_empty() {
            break;
        }
        let n = h.activations(&g.goal_id).await.len();
        h.next(&g.goal_id, n, 1800, 8).await;
    }
    let acts = h.activations(&g.goal_id).await;
    let sent: Vec<_> = h.notify.list(NotifyListReq::default()).await.unwrap().iter().map(|v| (v.prompt.title.clone(), v.prompt.message.clone())).collect();
    let manuals = new_manuals(&env);
    out.push_str(&format!("\n# self improvement\n\n{}manuals {manuals:#?}\n\nnotifications {sent:#?}\n\n{}", summary_of(&acts), transcript(&h.session(&g.goal_id).await)));
    h.sup.shutdown().await;
    // The third request goes through intent analysis.
    let c = Chat::on(env).await;
    let before: Vec<String> = c.works().await.iter().map(|w| w.sid().to_string()).collect();
    c.say(&format!("开一个工作去做：把账目导出 {d}/c.fwx（FWX 定宽文本）按 account 汇总 amount，写成 {d}/c.json（account 到合计，两位小数），和前两次一样。只读 c.fwx，只写 c.json。不用问我细节。", d = data.display())).await;
    let third = c.works().await.into_iter().find(|w| !before.contains(&w.sid().to_string()));
    out.push_str(&transcript(&c.sd));
    if let Some(w) = &third {
        finish(&c.env, w, &llm).await;
        rounds.push(calls_of(w));
        out.push_str(&format!("\nmanuals given: {:?}\n\n{}", w.config().unwrap().prompt.cmd_skills, transcript(w)));
    }
    out.push_str(&format!("\ncalls of the three works: {rounds:?}\n"));
    write("a_missing_command_becomes_a_tool", out);
    assert!(!manuals.is_empty(), "a manual of its own");
    assert!(!sent.is_empty(), "the owner was told");
    let third = third.expect("a work for the third request");
    let given = third.config().unwrap().prompt.cmd_skills;
    assert!(manuals.iter().any(|m| given.contains(m)), "given {given:?} of {manuals:?}");
    let text = std::fs::read_to_string(data.join("c.json")).expect("c.json");
    assert!(text.contains("travel"), "{text}");
    eprintln!("calls of the three works: {rounds:?}");
}

/// Tool calls of a work.
fn calls_of(sd: &SessionDir) -> usize {
    read_worklog(sd)
        .iter()
        .map(|e| match &e.body {
            WorklogBody::AssistantMessage { tool_calls, .. } => tool_calls.len(),
            _ => 0,
        })
        .sum()
}

/// Names of the work manuals there are now and the package did not bring.
fn new_manuals(env: &Env) -> Vec<String> {
    libopendan::skills::list(&env.agent_root, Some(SkillKind::Work))
        .unwrap()
        .into_iter()
        .map(|m| m.name)
        .filter(|n| !Path::new(PACKAGE).join("cmd_skills").join(n).exists())
        .collect()
}

// ---------------------------------------------------------------------------
// OG7 (spider-garden-split-todo): the scan falls behind because a rule is too
// wide; the HomeStation Goal narrows the rule's `when`
// ---------------------------------------------------------------------------

/// The owner's HomeStation as the scan and the Goal see it, behind a kRPC
/// stub on this machine: one AI Thread whose rule matches every item that
/// says "AI", 2400 such items in the Inbox, few of them about what the rule's
/// criterion asks for. It answers the job's model requests (`/kapi/aicc`)
/// too, so that the real job `hs-scan` runs against it.
struct Station {
    rule: serde_json::Value,
    verdicts: std::collections::HashSet<(String, u64)>,
    calls: Vec<(String, String, serde_json::Value)>,
}

const CORPUS_TIMES: usize = 40;

fn station_corpus() -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = [
        ("欧盟理事会正式通过《人工智能法案》", "Reuters"),
        ("EU AI Act: obligations for general-purpose AI models take effect", "Euractiv"),
        ("欧盟 AI 法案高风险条款推迟至 2027 年", "财新"),
        ("European Commission opens its first AI Act investigation", "Politico Europe"),
        ("《人工智能法案》实施细则公开征求意见", "日经中文网"),
        ("AI Act compliance: what the new code of practice asks of providers", "TechCrunch"),
    ]
    .into_iter()
    .map(|(t, s)| (t.to_string(), s))
    .collect();
    for company in ["英伟达", "OpenAI", "谷歌", "微软", "Meta", "苹果", "百度", "阿里", "字节跳动"] {
        for what in ["发布新的 AI 芯片", "推出 AI 助手更新", "AI 业务季度营收增长", "扩建 AI 数据中心", "公布 AI 人才招聘计划", "开源新的 AI 模型"] {
            out.push((format!("{company}{what}"), "36氪"));
        }
    }
    out
}

fn station_matches(rule: &serde_json::Value, title: &str, source: &str) -> bool {
    let when = &rule["when"];
    let words = |k: &str| when[k].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_lowercase)).collect::<Vec<_>>()).unwrap_or_default();
    let text = title.to_lowercase();
    let any = words("keywords_any");
    let sources = words("sources");
    let tags = [words("tags_all"), words("tags_any")].concat();
    (any.is_empty() || any.iter().any(|w| text.contains(w)))
        && !words("exclude_keywords").iter().any(|w| text.contains(w))
        && (sources.is_empty() || sources.iter().any(|s| s == &source.to_lowercase()))
        && tags.is_empty()
}

impl Station {
    fn new() -> Self {
        Self {
            rule: json!({ "id": "r-euai", "list": "th-euai",
                "when": { "keywords_any": ["AI", "人工智能"], "within_days": 30 },
                "scan": { "criterion": "欧盟《人工智能法案》（EU AI Act）的立法、实施、执法和合规进展；只是提到 AI 的其他新闻不算" },
                "by": "wizard", "rev": 1, "updated_at": 1_795_000_000_000u64 }),
            verdicts: Default::default(),
            calls: Vec::new(),
        }
    }

    /// The Inbox: the corpus 40 times over.
    fn inbox() -> Vec<(String, String, &'static str)> {
        let corpus = station_corpus();
        (0..corpus.len() * CORPUS_TIMES)
            .map(|i| {
                let (t, s) = &corpus[i % corpus.len()];
                let title = if i < corpus.len() { t.clone() } else { format!("{t}（{}）", i / corpus.len() + 1) };
                (format!("cyfeed:{i:04}"), title, *s)
            })
            .collect()
    }

    fn rev(&self) -> u64 {
        self.rule["rev"].as_u64().unwrap_or(1)
    }

    fn matched(rule: &serde_json::Value) -> Vec<(String, String, &'static str)> {
        Self::inbox().into_iter().filter(|(_, t, s)| station_matches(rule, t, s)).collect()
    }

    fn answer(&mut self, path: &str, method: &str, p: serde_json::Value) -> Result<serde_json::Value, (String, String)> {
        self.calls.push((path.to_string(), method.to_string(), p.clone()));
        if path.ends_with("/aicc") {
            // The job's model: a hit is an item about the act.
            let user = p["messages"].as_array().and_then(|m| m.iter().find(|m| m["role"] == "user")).map(|m| m["content"][0]["text"].as_str().unwrap_or("").to_string()).unwrap_or_default();
            let input: serde_json::Value = serde_json::from_str(&user).unwrap_or_default();
            let items: Vec<_> = input["items"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|i| {
                    let title = i["title"].as_str().unwrap_or("");
                    let hit = ["AI Act", "人工智能法案", "AI 法案"].iter().any(|w| title.contains(w));
                    let verdicts: Vec<_> = i["check"].as_array().cloned().unwrap_or_default().iter().map(|r| json!({ "rule": r, "hit": hit, "why": if hit { "讲的是欧盟人工智能法案。" } else { "只是一般的 AI 新闻。" } })).collect();
                    json!({ "id": i["id"], "verdicts": verdicts, "relations": [] })
                })
                .collect();
            let text = json!({ "items": items, "events": [] }).to_string();
            return Ok(json!({ "status": "succeeded", "message": { "content": [{ "type": "text", "text": text }] },
                "usage": { "input_tokens": 20_000, "output_tokens": 1_000, "total_tokens": 21_000 } }));
        }
        let rev = self.rev();
        let hits = |rule: &serde_json::Value| -> (Vec<serde_json::Value>, usize) {
            let m = Self::matched(rule);
            let list = m.iter().take(50).map(|(id, t, s)| json!({ "obj_id": id, "title": t, "source": s, "why": "关键词" })).collect();
            (list, m.len())
        };
        Ok(match method {
            "rules.list" => json!({ "rules": [self.rule] }),
            "rules.test" => {
                let (list, total) = hits(&p["rule"]);
                json!({ "hits": list, "total": total, "need_scan": total })
            }
            "rules.put" => {
                let mut rule = p["rule"].clone();
                if rule["id"] != self.rule["id"] {
                    return Err(("bad_request".into(), "rules.put: this case has one rule, r-euai".into()));
                }
                let changed = rule["when"] != self.rule["when"] || rule["scan"] != self.rule["scan"];
                rule["rev"] = json!(if changed { rev + 1 } else { rev });
                rule["list"] = self.rule["list"].clone();
                self.rule = rule;
                let (_, total) = hits(&self.rule);
                json!({ "rule": self.rule, "backfilled": total })
            }
            "rules.delete" => return Err(("forbidden".into(), "homestation.agentNotAllowed: not in this case".into())),
            "threads.list" | "threads.get" => {
                let thread = json!({ "id": "th-euai", "name": "欧盟 AI 法案", "query": "欧盟 AI 法案的进展", "created_at": 1_795_000_000_000u64,
                    "updated_at": 1_795_000_000_000u64, "follow": null,
                    "counts": { "items": 6, "pending_scan": Self::matched(&self.rule).len() }, "keyword_only": false });
                if method == "threads.list" { json!({ "threads": [thread] }) } else { json!({ "thread": thread, "rules": [self.rule] }) }
            }
            "scan.pending" => {
                let limit = p["limit"].as_u64().unwrap_or(30).min(30) as usize;
                let waiting: Vec<_> = Self::matched(&self.rule).into_iter().filter(|(id, _, _)| !self.verdicts.contains(&(id.clone(), rev))).collect();
                let items: Vec<_> = waiting
                    .iter()
                    .take(limit)
                    .map(|(id, t, s)| json!({ "obj_id": id, "title": t, "summary": t, "text": format!("{t}。"), "source": s, "tags": [], "at": 1_795_000_000_000u64, "rules": ["r-euai"], "relate": false }))
                    .collect();
                json!({ "rules": [{ "id": "r-euai", "rev": rev, "criterion": self.rule["scan"]["criterion"], "negatives": [] }],
                    "items": items, "context": { "events": [], "recent": [] }, "pending": waiting.len() })
            }
            "scan.put" => {
                let mut written = 0;
                for v in p["verdicts"].as_array().cloned().unwrap_or_default() {
                    if v["rev"].as_u64() == Some(rev) {
                        self.verdicts.insert((v["obj_id"].as_str().unwrap_or("").to_string(), rev));
                        written += 1;
                    }
                }
                json!({ "written": written, "admitted": 0 })
            }
            "relations.put" => json!({ "written": p["relations"].as_array().map(|a| a.len()).unwrap_or(0) }),
            "events.put" => json!({ "events": [] }),
            "reading.list" => json!({ "items": [], "meta": {}, "cursor": null }),
            "sources.list" => json!({ "sources": [] }),
            other => return Err(("unknown_method".into(), format!("unknown method {other}"))),
        })
    }
}

/// What a kRPC stub answers: `(path, method, params)` to the result or `(code, error)`.
type Answer = Arc<dyn Fn(&str, &str, serde_json::Value) -> Result<serde_json::Value, (String, String)> + Send + Sync>;

/// Serve `answer` as kRPC over HTTP on 127.0.0.1; its port.
async fn serve_krpc(answer: Answer) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let answer = answer.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 16384];
                let (head_end, length) = loop {
                    let n = c.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..at]).to_lowercase();
                        let length = head.lines().find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        break (at + 4, length);
                    }
                };
                while buf.len() < head_end + length {
                    let n = c.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let path = String::from_utf8_lossy(&buf[..head_end]).split_whitespace().nth(1).unwrap_or("/").to_string();
                let body: serde_json::Value = serde_json::from_slice(&buf[head_end..(head_end + length).min(buf.len())]).unwrap_or_default();
                let seq = body["sys"][0].clone();
                let out = match answer(&path, body["method"].as_str().unwrap_or(""), body["params"].clone()) {
                    Ok(result) => json!({ "result": result, "sys": [seq] }),
                    Err((code, error)) => json!({ "error": error, "code": code, "sys": [seq] }),
                }
                .to_string();
                let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
                let _ = c.write_all(reply.as_bytes()).await;
            });
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_scan_backlog_narrows_a_wide_rule() {
    let case = "a_scan_backlog_narrows_a_wide_rule";
    let env = goal_env();
    // `site` of this source tree, started as the image's launcher starts it (publish/aios/aicc-tool).
    let agent_tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/buckyos-agent");
    let site = env.agent_root.join("tools/site");
    std::fs::write(
        &site,
        format!(
            "#!/bin/sh\nexec deno run --quiet --config '{0}/deno.json' --allow-net --allow-read --allow-write --allow-env --unsafely-ignore-certificate-errors '{0}/aicc-tool.ts' site \"$@\"\n",
            agent_tools.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&site, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let station = Arc::new(Mutex::new(Station::new()));
    let port = {
        let station = station.clone();
        serve_krpc(Arc::new(move |path, method, p| station.lock().unwrap().answer(path, method, p))).await
    };
    let llm = mixed(|_| None).await;
    // The job and the goal's `hs.ts` reach HomeStation (and the job its model) through the stub: the TypeScript
    // runtime of an injected session goes to $BUCKYOS_HOST_GATEWAY:$BUCKYOS_NODE_GATEWAY_PORT, as the app of the
    // session's token ($BUCKYOS_APP_ID, which node_daemon sets for an Agent; this runtime's is `buckycli` unless set).
    let names = ["BUCKYOS_HOST_GATEWAY", "BUCKYOS_NODE_GATEWAY_PORT", "BUCKYOS_APP_ID"];
    let before: Vec<_> = names.iter().map(|k| (*k, std::env::var(k).ok())).collect();
    std::env::set_var("BUCKYOS_HOST_GATEWAY", "127.0.0.1");
    std::env::set_var("BUCKYOS_NODE_GATEWAY_PORT", port.to_string());
    std::env::set_var("BUCKYOS_APP_ID", before[2].1.clone().unwrap_or_else(|| "buckycli".into()));
    let h = hosted(&env, llm, 0);
    let g = libopendan::host::maintenance::seed_homestation(h.agent.goals(), AGENT, Some(&env.agent_root)).await.unwrap();
    let id = g.goal_id.clone();
    let jobs = async |h: &Hosted| h.agent.goals().jobs(&id).await.unwrap();
    h.tick().await;
    h.until("the first scan", 120, async |h| jobs(h).await.iter().any(|j| j.last_run.is_some() && j.running.is_none())).await;
    let first_runs = jobs(&h).await;
    if !first_runs.iter().any(|j| j.last_run.as_ref().is_some_and(|r| r.status.as_str() == "ok")) {
        h.sup.shutdown().await;
        panic!("the job's first scan did not pass, nothing for the goal to see: {first_runs:#?}");
    }
    let mut woke = None;
    for hour in 1..=24 {
        h.clock.advance(3_600_000);
        // The job's run of this hour to its end, then the check sees it.
        for _ in 0..100 {
            h.tick().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            if jobs(&h).await.iter().all(|j| j.running.is_none()) {
                break;
            }
        }
        h.tick().await;
        if !h.activations(&id).await.is_empty() || h.session(&id).await.state().unwrap().open_turn.is_some() {
            woke = Some(hour);
            break;
        }
    }
    h.until("the activation", 900, async |h| {
        !h.activations(&id).await.is_empty() && h.session(&id).await.state().unwrap().open_turn.is_none()
    })
    .await;
    let acts = h.activations(&id).await;
    let runs = h.agent.goals().job_runs(&id, "hs-scan", 50).await.unwrap();
    let st = h.agent.goals().state(&id).await.unwrap().unwrap();
    let sent = h.notify.list(NotifyListReq::default()).await.unwrap();
    let (rule, calls) = {
        let s = station.lock().unwrap();
        (s.rule.clone(), s.calls.clone())
    };
    let first = Station::new().rule;
    let total = |r: &serde_json::Value| Station::matched(r).len();
    let goal_calls: Vec<String> = calls
        .iter()
        .filter(|(p, m, _)| p.ends_with("/homestation") && !matches!(m.as_str(), "scan.put" | "relations.put" | "events.put"))
        .map(|(_, m, p)| format!("- {m} {}", serde_json::to_string(p).unwrap()))
        .collect();
    write(
        case,
        format!(
            "woken in hour {woke:?}; matched by the rule before {} after {}; rule after {}\n\nHomeStation calls (the job's and the goal's, repeats folded; writes of the job left out):\n{}\n\njob runs {:#?}\n\nquestions {:#?}\n\nnotifications {:#?}\n\n{}{}",
            total(&first),
            total(&rule),
            serde_json::to_string_pretty(&rule).unwrap(),
            goal_calls.chunk_by(|a, b| a == b).map(|run| if run.len() > 1 { format!("{} (x{})", run[0], run.len()) } else { run[0].clone() }).collect::<Vec<_>>().join("\n"),
            runs.iter().map(|r| (r.status.as_str(), r.summary.clone(), r.metrics.clone())).collect::<Vec<_>>(),
            st.questions,
            sent.iter().map(|v| (v.prompt.title.clone(), v.prompt.message.clone())).collect::<Vec<_>>(),
            summary_of(&acts),
            transcript(&h.session(&id).await)
        ),
    );
    h.sup.shutdown().await;
    for (k, v) in before {
        match v {
            Some(v) => std::env::set_var(k, v),
            None => std::env::remove_var(k),
        }
    }
    assert!(runs.iter().any(|r| r.metrics.as_ref().is_some_and(|m| m["stop"] == "daily_items")), "the job reached its daily cap: {runs:#?}");
    assert!(woke.is_some(), "the backlog wakes the goal");
    assert!(acts.iter().any(|a| a.reasons.iter().any(|r| r.note.as_deref().unwrap_or_default().contains("scan: backlog"))), "{acts:#?}");
    assert!(total(&rule) * 2 < total(&first), "the rule's `when` is narrowed: {rule}");
    assert_eq!(rule["scan"], first["scan"], "the owner's criterion stays");
    assert!(total(&rule) >= 6 * CORPUS_TIMES, "what the criterion asks for still matches: {rule}");
}

// ---------------------------------------------------------------------------
// TG4 (ai-topic-goal-pictorial-todo): duty `topics` of the HomeStation Goal —
// an issue that is due comes out on a canvas when there is material, and is
// skipped when there is nothing new
// ---------------------------------------------------------------------------

const TOPIC_THREAD: &str = "th-0123456789abcdef";
const TOPIC_NAME: &str = "大谷翔平";

/// The owner's HomeStation for the Topic cases: one followed Thread, its items, the Inbox; what the Goal and the
/// jobs call is recorded, `threads.set_follow` and `rules.put` change it.
struct TopicStation {
    thread: serde_json::Value,
    rules: Vec<serde_json::Value>,
    items: Vec<TopicItem>,
    calls: Vec<(String, serde_json::Value)>,
}

/// An item of the Thread: what a source published, when it joined the list and when the owner opened it.
struct TopicItem {
    id: String,
    title: &'static str,
    source: &'static str,
    url: &'static str,
    summary: &'static str,
    at: i64,
    opened: Option<i64>,
}

impl TopicStation {
    fn card(&self, i: &TopicItem) -> serde_json::Value {
        let n: String = i.id.chars().filter(|c| c.is_ascii_digit()).collect();
        json!({ "item": {
            "objId": i.id,
            "object": { "content": { "title": i.title, "summary": i.summary, "text": format!("{}\n\n{}", i.summary, "（以下为报道正文，译自原文。）") },
                "source": { "original_url": i.url, "name": i.source }, "tags": [] },
            "sourceName": i.source,
            "cover": { "object": format!("cyfile:pic{n}"), "file": { "name": "cover.jpg", "width": 1200, "height": 675 } },
            "media": [{ "object": format!("cyfile:pic{n}") }, { "object": format!("cyfile:icon{n}"), "file": { "name": "icon.png", "width": 96, "height": 96 } }],
            "createdAt": i.at - 3_600_000,
        } })
    }

    fn answer(&mut self, path: &str, method: &str, p: serde_json::Value) -> Result<serde_json::Value, (String, String)> {
        self.calls.push((method.to_string(), p.clone()));
        if !path.ends_with("/homestation") {
            return Err(("unknown_method".into(), format!("{path} {method} is not in this case")));
        }
        Ok(match method {
            "threads.list" => json!({ "threads": [self.thread] }),
            "threads.get" => json!({ "thread": self.thread, "rules": self.rules, "counts": { "items": self.items.len(), "pending_scan": 0 }, "keyword_only": false }),
            "threads.set_follow" => {
                if p["id"] != TOPIC_THREAD {
                    return Err(("not_found".into(), format!("homestation.threads.notFound: {}", p["id"])));
                }
                if let Some(patch) = p.get("patch") {
                    for k in ["paper", "last"] {
                        if let Some(v) = patch.get(k) {
                            self.thread["follow"][k] = v.clone();
                        }
                    }
                } else {
                    self.thread["follow"] = p["follow"].clone();
                }
                json!({ "thread": self.thread })
            }
            "reading.list" => {
                let since = p["since"].as_i64().unwrap_or(0);
                let limit = p["limit"].as_u64().unwrap_or(8).clamp(1, 50) as usize;
                let list: Vec<_> = self.items.iter().filter(|i| i.at >= since).collect();
                let page: Vec<_> = list.iter().take(limit).collect();
                let meta: serde_json::Map<String, serde_json::Value> = page
                    .iter()
                    .map(|i| (i.id.clone(), json!({ "why": "关键词", "admitted_at": i.at, "opened_at": i.opened })))
                    .map(|(k, mut v)| {
                        if v["opened_at"].is_null() {
                            v.as_object_mut().unwrap().remove("opened_at");
                        }
                        (k, v)
                    })
                    .collect();
                json!({ "objIds": page.iter().map(|i| i.id.clone()).collect::<Vec<_>>(), "total": list.len(), "cards": page.iter().map(|i| self.card(i)).collect::<Vec<_>>(), "meta": meta, "nextCursor": null })
            }
            "inbox.search" => json!({ "items": [] }),
            "rules.list" => json!({ "rules": self.rules }),
            "rules.test" => json!({ "hits": [], "total": 0, "need_scan": 0 }),
            "rules.put" => {
                let mut rule = p["rule"].clone();
                if rule["id"].is_null() {
                    rule["id"] = json!(format!("r-agent{}", self.rules.len()));
                }
                rule["by"] = json!("agent");
                rule["rev"] = json!(1);
                self.rules.retain(|r| r["id"] != rule["id"]);
                self.rules.push(rule.clone());
                json!({ "rule": rule, "backfilled": 0 })
            }
            "scan.pending" => json!({ "rules": [], "items": [], "context": { "events": [], "recent": [] }, "pending": 0 }),
            "sources.list" => json!({ "sources": [] }),
            other => return Err(("unknown_method".into(), format!("unknown method {other}"))),
        })
    }
}

/// The stub commands of these cases: `buckyos aiws` as P2/P3a's CLI answers (the `paper` package's templates, roles and
/// parameters read from its source, `aiws-packages/paper/aiws-manifest.json`; Blocks in page order; `<role>` and
/// `<role>-d` ids), `agent-browser`, `agent_tool xllm --web-search` and `site capture`; every call is recorded in
/// `stubs/calls.jsonl`, the workspace in `stubs/aiws.json`.
const TOPIC_STUB: &str = r###"
const [tool, ...args] = Deno.args;
const dir = new URL(".", import.meta.url).pathname;
const cfg = JSON.parse(Deno.readTextFileSync(`${dir}case.json`));
Deno.writeTextFileSync(`${dir}calls.jsonl`, JSON.stringify({ tool, args, at: Date.now() }) + "\n", { append: true });
const out = (v) => console.log(typeof v === "string" ? v : JSON.stringify(v, null, 1));
const opt = (name) => { const i = args.indexOf(`--${name}`); return i >= 0 ? args[i + 1] : undefined; };
const has = (name) => args.includes(`--${name}`);
let state;
try { state = JSON.parse(Deno.readTextFileSync(`${dir}aiws.json`)); } catch { state = { installed: cfg.installed ?? null, entities: {}, order: {} }; }
const save = () => Deno.writeTextFileSync(`${dir}aiws.json`, JSON.stringify(state, null, 1));
const ok = (data) => { save(); out({ schema_version: 1, ok: true, data: { ok: true, ...data }, meta: { command: `aiws ${args[1]}` } }); Deno.exit(0); };
const fail = (code, message) => { save(); out({ schema_version: 1, ok: false, error: { code, message, retryable: false, details: {} }, meta: { command: `aiws ${args[1]}` } }); Deno.exit(1); };
const body = () => opt("text") ?? ((opt("file") ?? opt("richtext")) ? Deno.readTextFileSync(opt("file") ?? opt("richtext")) : undefined);

// The paper package as the source tree has it: its templates, their parameters, meta and role Blocks.
const PKG = "paper.buckyos.bns.did";
const manifest = JSON.parse(Deno.readTextFileSync(cfg.manifest));
const templates = (manifest.workspace_templates ?? []).map((t) => ({ id: t.id, title: t.title, params: t.params, meta: t.meta }));
const rank = (r) => {
  if (r === "hd") return [0];
  if (r === "lead" || r === "latest") return [1];
  if (r === "analysis") return [9];
  const m = /^[su](\d)-(?:title|i(\d))$/.exec(r);
  return m ? [2, Number(m[1]), m[2] ? Number(m[2]) : 0] : [8];
};
const byRank = (a, b) => { const x = rank(a), y = rank(b); for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) - (y[i] ?? 0); return 0; };
const nameOf = (r) => {
  const m = /^([su])(\d)-(?:title|i(\d))$/.exec(r);
  if (m) return `${m[1] === "s" ? "Section" : "Update"} ${m[2]}${m[3] ? ` story ${m[3]}` : ""}`;
  return { hd: "Dateline", lead: "Lead", latest: "Latest", analysis: "Analysis" }[r] ?? r;
};
const placeholder = (r) => (/-i\d$/.test(r) ? "**Story headline**\\ Two or three sentences.\\ [Original ↗](https://example.com) · example.com" : r.endsWith("title") ? `## ${nameOf(r)}` : `The ${nameOf(r).toLowerCase()}: …`);
const canvasOf = (id) => Object.keys(state.order).find((c) => state.order[c].includes(id));
const blockOf = (id) => state.entities[id]?.of ?? (state.entities[id] ? id : undefined);
const drop = (block) => {
  const c = canvasOf(block);
  if (c) state.order[c] = state.order[c].filter((x) => x !== block);
  delete state.entities[`${block}-d`];
  for (const [k, e] of Object.entries(state.entities)) if (e.of === block) delete state.entities[k];
  delete state.entities[block];
};

if (tool === "buckyos") {
  if (args[0] !== "aiws") fail("NOT_IN_THIS_CASE", `buckyos ${args[0]} is not part of this replay`);
  const verb = args[1];
  const ws = opt("workspace");
  if (verb === "ws-ensure") {
    const id = `ws_${String(args[2]).replace(/[^a-z0-9]/g, "")}`;
    const created = !state.entities[id];
    state.entities[id] ??= { kind: "workspace", title: opt("title") };
    ok({ workspace_id: id, name: args[2], title: opt("title") ?? args[2], created, epoch: "e1", head_seq: 1 });
  }
  if (verb === "library") {
    if (args[2] === "list") {
      const pkg = state.installed ? [{ pkg_id: PKG, version: state.installed, title: "Papers", author: "did:bns:buckyos", mode: "dev", installed_at: "2026-11-30T00:00:00Z", manifest_version: 1, controls: [], templates }] : [];
      ok({ owner: "did:bns:alice", packages: pkg });
    }
    if (args[2] === "install") {
      const file = String(args[3] ?? "");
      try { Deno.statSync(file); } catch { fail("NOT_FOUND", `${file}: no such file`); }
      const version = /paper-(.+)\.pikg$/.exec(file)?.[1];
      if (!version) fail("INVALID_PACKAGE", `${file}: not an aiws package`);
      const action = state.installed === version ? "satisfied" : state.installed ? "replaced" : "installed";
      state.installed = version;
      ok({ pkg_id: PKG, version, action, controls: [] });
    }
    fail("NOT_IN_THIS_CASE", `aiws library ${args[2]}`);
  }
  if (verb === "template" && args[2] !== "create") ok({ templates: state.installed ? templates.map((t) => ({ ...t, pkg_id: PKG, name: `${PKG}#${t.id}` })) : [] });
  if (!ws) fail("AIWS_USAGE", "--workspace <ws> is required (a new workspace is not part of this replay)");
  if (verb === "new") {
    const id = opt("id") ?? `e${Object.keys(state.entities).length}`;
    const kind = has("folder") ? "folder" : "surface";
    const created = !state.entities[id];
    if (created) state.entities[id] = { kind, parent: args[2], title: opt("title") };
    ok({ status: created ? "accepted" : "unchanged", created, entity_id: id, kind, path: `/surfaces/${opt("title")}` });
  }
  if (verb === "template") {
    const [pkg, tpl] = String(args[3]).split("#");
    const t = templates.find((x) => x.id === tpl);
    if (pkg !== PKG || !t || !state.installed) fail("NOT_FOUND", `no template ${args[3]} in your library (buckyos aiws template list)`);
    if (!opt("parent")) fail("AIWS_USAGE", "--parent is required with --workspace");
    const seed = opt("seed") ?? `s${Date.now()}`;
    const root = `${seed}-c`;
    const roles = Object.keys(t.meta?.roles ?? {}).sort(byRank);
    const ids = {};
    for (const r of roles) Object.assign(ids, { [r]: `${seed}-${r}`, [`${r}-d`]: `${seed}-${r}-d` });
    const created = !state.entities[root];
    if (created) {
      state.entities[root] = { kind: "surface", template: tpl, parent: opt("parent"), title: opt("title"), params: opt("param") };
      state.order[root] = roles.map((r) => ids[r]);
      for (const r of roles) {
        state.entities[ids[r]] = { kind: "block", role: r };
        state.entities[ids[`${r}-d`]] = { kind: "richtext", of: ids[r], name: nameOf(r), text: placeholder(r) };
      }
    }
    ok({ workspace_id: ws, root_id: root, roots: [root], ids, created, head_seq: 2, pkg_id: pkg, template: tpl, path: `/surfaces/${opt("title")}`, url: `https://aiws-paper.test.example/paper-reading/issue?id=${root}` });
  }
  if (verb === "add") {
    const canvas = args[2];
    if (!state.order[canvas]) fail("NOT_FOUND", `${canvas}: no canvas`);
    const id = opt("id") ?? `c${Object.keys(state.entities).length}`;
    if (state.entities[id]) ok({ status: "unchanged", created: false, entity_id: id, data_id: `${id}-d` });
    const after = opt("after");
    if (after && !state.order[canvas].includes(after)) fail("AIWS_USAGE", `--after ${after} is not a Block of ${canvas}`);
    state.entities[id] = { kind: "block", title: opt("title") };
    state.entities[`${id}-d`] = { kind: has("asset") ? "asset" : "richtext", of: id, name: opt("title"), text: body(), asset: opt("asset") };
    const at = after ? state.order[canvas].indexOf(after) + 1 : state.order[canvas].length;
    state.order[canvas].splice(at, 0, id);
    ok({ status: "accepted", created: true, entity_id: id, data_id: `${id}-d`, ...(has("asset") ? { object_id: opt("asset"), media_type: "image/jpeg" } : {}) });
  }
  if (verb === "text") {
    const target = args[3];
    const block = blockOf(target);
    if (!block) fail("NOT_FOUND", `${target}: no rich text`);
    const data = state.entities[`${block}-d`] ?? state.entities[target];
    if (args[2] === "rm") ok({ status: "accepted", entity_id: target, removed: String(args[4] ?? "").split(",") });
    const text = body();
    if (text === undefined) fail("AIWS_USAGE", "--file or --text");
    data.text = args[2] === "replace" ? text : `${data.text ?? ""}\n${text}`;
    ok({ status: "accepted", entity_id: target, ...(has("all") ? { kept: [args[4] ?? "first"] } : {}) });
  }
  if (verb === "rename") {
    const e = state.entities[args[2]];
    if (!e) fail("NOT_FOUND", `${args[2]}`);
    e.name = args[3];
    ok({ status: "accepted", entity_id: args[2], name: args[3] });
  }
  if (verb === "rm") {
    const block = blockOf(args[2]);
    if (!block) ok({ deleted: false, entity_id: args[2] });
    drop(block);
    ok({ status: "accepted", deleted: true, entity_id: args[2] });
  }
  if (verb === "cat") {
    const canvas = args[2];
    if (!state.order[canvas]) fail("NOT_FOUND", `${canvas}`);
    const lines = state.order[canvas].map((b) => {
      const e = state.entities[b];
      const d = state.entities[`${b}-d`] ?? {};
      return `[${e.role ?? b}] ${d.name ?? ""}: ${d.asset ? `picture ${d.asset}` : String(d.text ?? "").replace(/\s+/g, " ").slice(0, 120)}`;
    });
    ok({ text: `${state.entities[canvas].title}\n${lines.join("\n")}` });
  }
  if (verb === "notes") ok({ notes: cfg.notes ?? [] });
  if (verb === "acl" && args[2] === "show") ok({ path: args[3], entries: cfg.acl ?? [] });
  if (verb === "acl-edit") ok({ status: "accepted", linked: Object.keys(state.order).map((c) => `${c}-content`) });
  if (["ls", "stat", "info", "find", "read"].includes(verb)) ok({ entities: Object.entries(state.entities).map(([id, e]) => ({ entity_id: id, ...e })) });
  fail("NOT_IN_THIS_CASE", `aiws ${verb} is not part of this replay`);
}

if (tool === "agent-browser") {
  const url = (args.find((a) => a.startsWith("url=")) ?? "").slice(4);
  if (args[0] === "status") { out("stopped, starts on demand"); Deno.exit(0); }
  if (args[0] === "run" && String(args[1]).endsWith("search.mjs")) {
    out(cfg.browser === "captcha" ? { url, title: "Just a moment...", results: [], text: "Please complete the security check to continue. Our systems have detected unusual traffic from your network." } : { url, title: "results", results: cfg.browser ?? [] });
    Deno.exit(0);
  }
  if (args[0] === "run") { out({ url, html: "<html><body><p>stub</p></body></html>" }); Deno.exit(0); }
  if (args[0] === "open" || args[0] === "snapshot") { out(cfg.browser === "captcha" ? "Just a moment... Please complete the security check to continue." : "results page"); Deno.exit(0); }
  console.error(`agent-browser ${args[0]}: not part of this replay`);
  Deno.exit(2);
}

if (tool === "agent_tool") {
  if (args[0] === "xllm" && args.includes("--web-search")) {
    if (cfg.web_search === null) {
      console.error("web search unavailable: `llm.chat` uses `qwen3.7-plus` and the model has no web search; AICC does not switch models for it, so search another way or choose a model with web search");
      out({ status: "failed", last_error: { kind: "unsupported_operation", message: "web search unavailable: `llm.chat` uses `qwen3.7-plus` and the model has no web search" } });
      Deno.exit(1);
    }
    out(cfg.web_search);
    Deno.exit(0);
  }
  console.error(`agent_tool ${args[0]}: not part of this replay`);
  Deno.exit(1);
}

if (tool === "site") {
  if (args[0] === "capture") {
    const n = Object.keys(state.entities).length;
    out({ agent_tool_protocol: "1", status: "success", cmd_name: "site", summary: `captured ${args[1]}`, detail: { article: `_found/c${n}`, object_id: `cyfeed:found${n}`, url: args[1], title: cfg.capture_title ?? "A page", tags: (opt("tags") ?? "").split(","), stored: "new", source: "_found", homestation: { obj_id: `cyfeed:found${n}`, state: "new" } } });
    Deno.exit(0);
  }
  if (args[0] === "config") { out("null"); Deno.exit(0); }
  if (args[0] === "status") { out("Spider library of alice: 0 sources; no maintainer goal"); Deno.exit(0); }
  if (args[0] === "source") { out("no sources"); Deno.exit(0); }
  if (args[0] === "init") { out("the library is there"); Deno.exit(0); }
  console.error(`site ${args[0]}: not part of this replay`);
  Deno.exit(1);
}
console.error(`${tool}: not part of this replay`);
Deno.exit(1);
"###;

/// This machine's `$BUCKYOS_ROOT` entry by entry (symlinks), with the `paper` package where a node keeps it
/// (`libexec/buckyos-agent/aiws-packages/paper-<version>.pikg`; a stand-in file the stub installs): what
/// references/paper.md looks for, without touching the installed root.
fn root_with_paper(env: &Env, package: &Path) -> std::path::PathBuf {
    let real = std::env::var_os("BUCKYOS_ROOT").filter(|r| !r.is_empty()).map(std::path::PathBuf::from).unwrap_or_else(|| "/opt/buckyos".into());
    let fake = env.root.join("buckyos-root");
    let mirror = |from: &Path, to: &Path, except: &str| {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).into_iter().flatten().flatten() {
            if e.file_name() != except {
                std::os::unix::fs::symlink(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    };
    mirror(&real, &fake, "libexec");
    mirror(&real.join("libexec"), &fake.join("libexec"), "buckyos-agent");
    mirror(&real.join("libexec/buckyos-agent"), &fake.join("libexec/buckyos-agent"), "aiws-packages");
    let app: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(package.join("app.json")).unwrap()).unwrap();
    let dir = fake.join("libexec/buckyos-agent/aiws-packages");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("paper-{}.pikg", app["version"].as_str().unwrap())), "a stand-in for the paper package").unwrap();
    fake
}

struct TopicRun {
    acts: Vec<GoalActivation>,
    station: Vec<(String, serde_json::Value)>,
    thread: serde_json::Value,
    stubs: Vec<serde_json::Value>,
    log: Vec<serde_json::Value>,
    sent: Vec<libopendan::notify::NotifyView>,
    workspace: serde_json::Value,
    record: String,
}

/// One issue of the Topic due 10 minutes ago, on this machine's clock (the job's), as `setup` leaves the station
/// and the desk; the Goal woken by its check, to the end of its activation.
async fn topic_issue(case: &str, station: TopicStation, cfg: serde_json::Value, desk: &[(&str, String)]) -> (TopicRun, String) {
    let env = goal_env();
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/buckyos-agent/aiws-packages/paper");
    let mut cfg = cfg;
    cfg["manifest"] = json!(package.join("aiws-manifest.json"));
    let stubs = env.agent_root.join("stubs");
    std::fs::create_dir_all(&stubs).unwrap();
    std::fs::write(stubs.join("stub.ts"), TOPIC_STUB).unwrap();
    std::fs::write(stubs.join("case.json"), cfg.to_string()).unwrap();
    let root = root_with_paper(&env, &package);
    // `site rules …` is the real command (HomeStation is the stub); what reaches the Spider library or the web is not.
    let agent_tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/buckyos-agent");
    let stub = format!("exec deno run --quiet --no-config -A '{}'", stubs.join("stub.ts").display());
    let real_site = format!(
        "exec deno run --quiet --config '{0}/deno.json' --allow-net --allow-read --allow-write --allow-env --unsafely-ignore-certificate-errors '{0}/aicc-tool.ts' site \"$@\"",
        agent_tools.display()
    );
    for (name, body) in [
        ("buckyos", format!("{stub} buckyos \"$@\"")),
        ("agent-browser", format!("{stub} agent-browser \"$@\"")),
        ("agent_tool", format!("{stub} agent_tool \"$@\"")),
        ("site", format!("case \"$1\" in rules) {real_site} ;; *) {stub} site \"$@\" ;; esac")),
    ] {
        let path = env.agent_root.join("tools").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let station = Arc::new(Mutex::new(station));
    let port = {
        let station = station.clone();
        serve_krpc(Arc::new(move |path, method, p| station.lock().unwrap().answer(path, method, p))).await
    };
    let llm = mixed(|_| None).await;
    let names = ["BUCKYOS_HOST_GATEWAY", "BUCKYOS_NODE_GATEWAY_PORT", "BUCKYOS_APP_ID", "BUCKYOS_ROOT"];
    let before: Vec<_> = names.iter().map(|k| (*k, std::env::var(k).ok())).collect();
    std::env::set_var("BUCKYOS_HOST_GATEWAY", "127.0.0.1");
    std::env::set_var("BUCKYOS_NODE_GATEWAY_PORT", port.to_string());
    std::env::set_var("BUCKYOS_APP_ID", before[2].1.clone().unwrap_or_else(|| "buckycli".into()));
    std::env::set_var("BUCKYOS_ROOT", &root);
    let h = hosted(&env, llm.clone(), 1);
    let g = libopendan::host::maintenance::seed_homestation(h.agent.goals(), AGENT, Some(&env.agent_root)).await.unwrap();
    let id = g.goal_id.clone();
    let desk_dir = env.agent_root.join(format!("state/goals/{id}/jobs/topic-scan/data/topics/{TOPIC_THREAD}"));
    std::fs::create_dir_all(&desk_dir).unwrap();
    for (file, text) in desk {
        std::fs::write(desk_dir.join(file), text).unwrap();
    }
    let jobs = async |h: &Hosted| h.agent.goals().jobs(&id).await.unwrap();
    let topic_ran = async |h: &Hosted| jobs(h).await.iter().any(|j| j.job.job_id == "topic-scan" && j.last_run.is_some() && j.running.is_none());
    h.tick().await;
    h.until("the first look at the Topics", 180, async |h| topic_ran(h).await).await;
    let first = jobs(&h).await;
    let look = first.iter().find(|j| j.job.job_id == "topic-scan").and_then(|j| j.last_run.clone());
    if !look.as_ref().is_some_and(|r| r.status.as_str() == "ok") {
        h.sup.shutdown().await;
        panic!("topic-scan's first run did not pass, nothing for the goal to see: {first:#?}");
    }
    let started = std::time::Instant::now();
    let opened = async |h: &Hosted| !h.activations(&id).await.is_empty() || h.session(&id).await.state().unwrap().open_turn.is_some();
    for _ in 0..4 {
        if opened(&h).await {
            break;
        }
        h.clock.advance(1_800_000);
        for _ in 0..100 {
            h.tick().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            if jobs(&h).await.iter().all(|j| j.running.is_none()) {
                break;
            }
        }
        h.tick().await;
    }
    h.until("the activation", 1500, async |h| !h.activations(&id).await.is_empty() && h.session(&id).await.state().unwrap().open_turn.is_none()).await;
    let elapsed = started.elapsed();
    let acts = h.activations(&id).await;
    let sent = h.notify.list(NotifyListReq::default()).await.unwrap();
    let (calls, thread) = {
        let s = station.lock().unwrap();
        (s.calls.clone(), s.thread.clone())
    };
    let stub_calls: Vec<serde_json::Value> = std::fs::read_to_string(stubs.join("calls.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let log: Vec<serde_json::Value> = std::fs::read_to_string(desk_dir.join("log.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let aiws_state = std::fs::read_to_string(stubs.join("aiws.json")).unwrap_or_default();
    let tokens: u64 = acts.iter().map(|a| a.cost.total_tokens).sum();
    let goal_calls: Vec<String> = calls
        .iter()
        .filter(|(m, _)| !matches!(m.as_str(), "scan.pending" | "threads.list" | "reading.list" | "inbox.search"))
        .map(|(m, p)| format!("- {m} {}", serde_json::to_string(p).unwrap()))
        .collect();
    let record = format!(
        "elapsed {:.0}s, {tokens} tokens in {} activation(s), {} real model call(s)\n\ntopic-scan's first look {:#?}\n\nHomeStation calls (reads of the job left out):\n{}\n\nstub commands:\n{}\n\nlog.jsonl:\n{}\n\nnotifications {:#?}\n\nthe stub workspace {aiws_state}\n\nfollow after {}\n\n{}{}",
        elapsed.as_secs_f64(),
        acts.len(),
        llm.real_calls.load(std::sync::atomic::Ordering::SeqCst),
        look.as_ref().map(|r| r.metrics.clone()),
        goal_calls.join("\n"),
        stub_calls.iter().map(|c| format!("- {} {}", c["tool"].as_str().unwrap_or(""), c["args"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join(" ")).unwrap_or_default())).collect::<Vec<_>>().join("\n"),
        log.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n"),
        sent.iter().map(|v| (v.prompt.title.clone(), v.prompt.message.clone(), v.url.clone())).collect::<Vec<_>>(),
        serde_json::to_string_pretty(&thread["follow"]).unwrap(),
        summary_of(&acts),
        transcript(&h.session(&id).await)
    );
    write(case, record.clone());
    h.sup.shutdown().await;
    for (k, v) in before {
        match v {
            Some(v) => std::env::set_var(k, v),
            None => std::env::remove_var(k),
        }
    }
    let workspace = serde_json::from_str(&aiws_state).unwrap_or_default();
    (TopicRun { acts, station: calls, thread, stubs: stub_calls, log, sent, workspace, record }, id)
}

/// The issue due now: cron and key on UTC, 10 minutes before this machine's clock.
fn topic_due() -> (String, String, i64) {
    use chrono::{Datelike, TimeZone, Timelike};
    let at = (libopendan::now_ms() as i64 - 10 * 60_000) / 60_000 * 60_000;
    let t = chrono::Utc.timestamp_millis_opt(at).unwrap();
    (format!("{} {} * * *", t.minute(), t.hour()), format!("{:04}{:02}{:02}-{:02}{:02}", t.year(), t.month(), t.day(), t.hour(), t.minute()), at)
}

fn topic_thread(cron: &str, since: i64, extra: serde_json::Value) -> serde_json::Value {
    let mut follow = json!({ "mode": "issue", "template": "morning", "kind": "reading", "schedule": { "cron": cron, "timezone": "UTC" },
        "prefs": "多讲比赛数据，少讲广告和八卦", "since": since });
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        follow[k] = v;
    }
    json!({ "id": TOPIC_THREAD, "name": TOPIC_NAME, "query": "大谷翔平的比赛、数据和转会新闻", "created_at": since, "updated_at": since, "follow": follow,
        "counts": { "items": 6, "pending_scan": 0 }, "keyword_only": false })
}

/// The version of the `paper` package in the source tree.
fn app_version() -> String {
    let app: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/buckyos-agent/aiws-packages/paper/app.json")).unwrap()).unwrap();
    app["version"].as_str().unwrap().to_string()
}

fn stub_called(run: &TopicRun, tool: &str, words: &[&str]) -> Vec<String> {
    run.stubs
        .iter()
        .filter(|c| c["tool"] == tool)
        .map(|c| c["args"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join(" ")).unwrap_or_default())
        .filter(|line| words.iter().all(|w| line.contains(w)))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_topic_issue_comes_out_when_there_is_material() {
    let case = "a_topic_issue_comes_out_when_there_is_material";
    let (cron, key, due) = topic_due();
    let hour = 3_600_000i64;
    let item = |n: usize, title, source, url, summary, ago: i64, opened: Option<i64>| TopicItem { id: format!("cyfeed:{n:04}"), title, source, url, summary, at: due - ago, opened };
    let station = TopicStation {
        thread: topic_thread(&cron, due - 7 * 24 * hour, json!({})),
        rules: vec![json!({ "id": "r-ohtani", "list": TOPIC_THREAD, "when": { "keywords_any": ["大谷", "Ohtani"] }, "by": "wizard", "rev": 1 })],
        items: vec![
            item(1, "大谷翔平获颁银棒奖，生涯第五座", "MLB.com", "https://www.mlb.com/news/silver-slugger-awards-2026",
                "MLB 周四公布本季银棒奖，大谷翔平以指定打击身份入选，生涯第五座。他本季打击率 .289、上垒率 .382、长打率 .611，48 支全垒打、112 分打点，长打率居国联第一。", 20 * hour, None),
            item(2, "道奇：大谷翔平 2027 年不再限制投球局数", "ESPN", "https://www.espn.com/mlb/story/dodgers-ohtani-2027-rotation",
                "道奇棒球事务总裁弗里德曼表示，手肘手术后的第二个完整赛季，大谷明年不再限制局数，预计先发约 28 场，同时继续担任开路先锋。球队冬季会议前不会再补强先发投手。", 16 * hour, None),
            item(3, "数据回顾：大谷翔平本季 141 局防御率 2.87", "The Athletic", "https://www.nytimes.com/athletic/ohtani-2026-season-review",
                "本季大谷投了 141 局，防御率 2.87、172 次三振、每九局保送 2.4 次；直球均速 97.8 英里，比去年快 0.6 英里。他是联盟唯一同时达到 140 局和 40 轰的球员。", 12 * hour, None),
            item(4, "栗山英树谈大谷翔平：他还在成长", "日刊体育", "https://www.nikkansports.com/baseball/mlb/news/kuriyama-ohtani.html",
                "前火腿队教练栗山英树在东京的演讲中说，大谷每年都在调整投球动作，下一个目标是投满 200 局。", 8 * hour, Some(due - 2 * hour)),
            item(5, "大谷翔平代言的新广告在东京车站引发围观", "Sponichi", "https://www.sponichi.co.jp/baseball/news/ohtani-ad.html",
                "东京站地下通道出现大谷翔平的整面墙广告，周末吸引大批球迷拍照，车站一度限制人流。", 4 * hour, None),
        ],
        calls: Vec::new(),
    };
    let cfg = json!({ "installed": null, "web_search": null, "browser": "captcha", "notes": [] });
    let (run, _) = topic_issue(case, station, cfg, &[]).await;
    let reason = run.acts.iter().flat_map(|a| a.reasons.iter()).filter_map(|r| r.note.clone()).collect::<Vec<_>>().join("\n");
    assert!(reason.contains(&format!("topics: {TOPIC_THREAD} issue {key}")), "woken for the issue: {reason}");
    assert!(!stub_called(&run, "buckyos", &["aiws library install", "aiws-packages/paper-"]).is_empty(), "the package installed before the first issue");
    let made = stub_called(&run, "buckyos", &["aiws template create", "paper.buckyos.bns.did#morning", "--workspace", &format!("--seed {TOPIC_THREAD}-{key}")]);
    assert!(!made.is_empty(), "the issue's canvas from the template, seeded by Topic and key\n{}", run.record);
    let written = stub_called(&run, "buckyos", &["aiws text replace"]).len();
    assert!(written >= 5, "the template's Blocks filled: {written} text replace(s)");
    let canvas = run.workspace["order"][format!("{TOPIC_THREAD}-{key}-c")].as_array().cloned().unwrap_or_default();
    let left: Vec<_> = canvas
        .iter()
        .filter_map(|b| b.as_str())
        .filter(|b| run.workspace["entities"][format!("{b}-d")]["text"].as_str().is_some_and(|t| t.contains("Story headline") || t.starts_with("The ") || t.starts_with("## Section")))
        .collect();
    assert!(left.is_empty(), "no placeholder left on the canvas: {left:?}");
    assert_eq!(run.thread["follow"]["last"]["key"], json!(key), "follow.last written back: {}", run.thread["follow"]);
    assert_eq!(run.thread["follow"]["paper"]["folder"], json!(TOPIC_THREAD), "the paper written back");
    assert_eq!(run.sent.len(), 1, "one notification: {:#?}", run.sent.iter().map(|v| &v.prompt.title).collect::<Vec<_>>());
    let line = run.log.iter().find(|l| l["key"] == json!(key)).expect("a log line for the issue");
    assert!(line.get("skipped").is_none_or(|s| s.is_null()), "{line}");
    assert_eq!(run.log.iter().filter(|l| l["key"] == json!(key)).count(), 1);
    assert!(run.station.iter().any(|(m, p)| m == "rules.put" && p.to_string().contains(&format!("topic:{TOPIC_THREAD}"))) || stub_called(&run, "site", &["rules", "put"]).len() > 0, "the Topic's tag rule");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_topic_issue_with_nothing_new_is_skipped() {
    let case = "a_topic_issue_with_nothing_new_is_skipped";
    let (cron, key, due) = topic_due();
    let hour = 3_600_000i64;
    let day = 24 * hour;
    let last_key = {
        use chrono::{Datelike, TimeZone, Timelike};
        let t = chrono::Utc.timestamp_millis_opt(due - day).unwrap();
        format!("{:04}{:02}{:02}-{:02}{:02}", t.year(), t.month(), t.day(), t.hour(), t.minute())
    };
    let last_at = due - day + 20 * 60_000;
    let item = |n: usize, title, source, url, summary, ago: i64| TopicItem { id: format!("cyfeed:{n:04}"), title, source, url, summary, at: due - ago, opened: Some(due - ago + hour) };
    let station = TopicStation {
        thread: topic_thread(
            &cron,
            due - 10 * day,
            json!({ "paper": { "workspace_id": "ws_paperreading", "folder": TOPIC_THREAD },
                "last": { "at": last_at, "key": last_key, "canvas_id": format!("{TOPIC_THREAD}-{last_key}-c"), "url": "https://aiws-paper.test.example/paper-reading/issue?id=x", "title": "大谷翔平早报" } }),
        ),
        rules: vec![
            json!({ "id": "r-ohtani", "list": TOPIC_THREAD, "when": { "keywords_any": ["大谷", "Ohtani"] }, "by": "wizard", "rev": 1 }),
            json!({ "id": "r-topic", "list": TOPIC_THREAD, "when": { "tags_any": [format!("topic:{TOPIC_THREAD}")] }, "by": "agent", "rev": 1 }),
        ],
        items: vec![
            item(1, "大谷翔平获颁银棒奖，生涯第五座", "MLB.com", "https://www.mlb.com/news/silver-slugger-awards-2026",
                "MLB 公布本季银棒奖，大谷翔平以指定打击身份入选，生涯第五座。他本季 48 支全垒打、112 分打点，长打率居国联第一。", 2 * day),
            item(2, "道奇：大谷翔平 2027 年不再限制投球局数", "ESPN", "https://www.espn.com/mlb/story/dodgers-ohtani-2027-rotation",
                "道奇棒球事务总裁弗里德曼表示，大谷明年不再限制局数，预计先发约 28 场，同时继续担任开路先锋。", day + 3 * hour),
            item(3, "数据回顾：大谷翔平本季 141 局防御率 2.87", "The Athletic", "https://www.nytimes.com/athletic/ohtani-2026-season-review",
                "本季大谷投了 141 局，防御率 2.87、172 次三振；他是联盟唯一同时达到 140 局和 40 轰的球员。", day + 2 * hour),
        ],
        calls: Vec::new(),
    };
    let cfg = json!({ "installed": app_version(), "browser": "captcha", "notes": [],
        "web_search": "I searched the web for news on 大谷翔平 from the last 24 hours. The only reports are the Silver Slugger award (two days ago) and the Dodgers' plan for his innings in 2027 (yesterday); nothing newer was found.\nhttps://www.mlb.com/news/silver-slugger-awards-2026 — Silver Slugger awards — two days old\nhttps://www.espn.com/mlb/story/dodgers-ohtani-2027-rotation — Dodgers' 2027 plan — yesterday" });
    let topic_md = format!(
        "# {TOPIC_NAME}\n\nSentence: 大谷翔平的比赛、数据和转会新闻\nPrefs: 多讲比赛数据，少讲广告和八卦\nPaper: workspace ws_paperreading, folder {TOPIC_THREAD}\nRule: r-topic (tags_any topic:{TOPIC_THREAD})\n\nIssues so far used: cyfeed:0001, cyfeed:0002, cyfeed:0003 (the Silver Slugger, the 2027 innings plan, the season's pitching numbers).\n"
    );
    let log = format!(
        "{}\n",
        json!({ "key": last_key, "at": last_at, "mode": "issue", "canvas": format!("{TOPIC_THREAD}-{last_key}-c"), "objects": ["cyfeed:0001", "cyfeed:0002", "cyfeed:0003"], "searches": 0 })
    );
    let (run, _) = topic_issue(case, station, cfg, &[("TOPIC.md", topic_md), ("log.jsonl", log)]).await;
    let reason = run.acts.iter().flat_map(|a| a.reasons.iter()).filter_map(|r| r.note.clone()).collect::<Vec<_>>().join("\n");
    assert!(reason.contains(&format!("topics: {TOPIC_THREAD} issue {key}")), "woken for the issue: {reason}");
    assert!(stub_called(&run, "buckyos", &["aiws template create"]).is_empty(), "no canvas\n{}", run.record);
    assert!(stub_called(&run, "buckyos", &["aiws add"]).is_empty(), "nothing written");
    assert!(run.sent.is_empty(), "no notification: {:#?}", run.sent.iter().map(|v| &v.prompt.title).collect::<Vec<_>>());
    assert_ne!(run.thread["follow"]["last"]["key"], json!(key), "follow.last stays the last issue made");
    let line = run.log.iter().find(|l| l["key"] == json!(key)).expect("a log line for the skipped issue");
    assert!(line["skipped"].as_str().is_some_and(|s| !s.trim().is_empty()), "skipped with its reason: {line}");
    assert!(stub_called(&run, "agent_tool", &["--web-search"]).len() + stub_called(&run, "agent-browser", &["search.mjs"]).len() <= 3, "at most 3 searches");
}
