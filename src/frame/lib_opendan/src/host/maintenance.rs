//! The agent's built-in Goal on the host, `self_improve` (Jarvis default Goal
//! TODO §2): seeded once per Agent with a deterministic key. Whether a run
//! opportunity of it becomes an inference is decided like any Goal's
//! (architecture §12.1.1): its check script comes with the agent package
//! (`goal_checks/self_improve.ts` of the AgentRoot) and is only where it
//! starts — the Goal may rewrite its own, a package upgrade replaces it only
//! while the Goal still runs the package's.
//!
//! The HomeStation Goal (`homestation`, notepads/spider-garden-split-todo.md
//! K16, and its `topics` duty, notepads/ai-topic-goal-pictorial-todo.md TG3)
//! is built in the same way, only in the owner's main Agent: its check
//! (`goal_checks/homestation.ts`) and its jobs (`goal_jobs/hs_scan/`,
//! `goal_jobs/topic_scan/`) come with the package and are synced like the
//! check above.
//!
//! The script asks Memory through [`memory_status`] (the check's
//! `memory.status` call); purely mechanical work of the consolidation
//! (unfinished receipts, the sweep, cleanup retries) is driven by the host at
//! every scheduled slot without a model.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;

use crate::error::{OpenDanError, Result};
use crate::goal_jobs::{read_program_dir, GoalJob, JobFiles, JobPut};
use crate::memory::{Memory, MemoryConfig, MemoryError, PendingWork};
use crate::protocol::*;
use crate::skills::SkillFile;
use crate::state::{
    GoalCaller, GoalCheckChange, GoalCreate, GoalReopen, GoalRestart, GoalRevise, GoalStatusChange, GoalStore,
};

/// Check timetable of the self improvement Goal (30 minutes).
pub const SELF_IMPROVE_SLOT_SECS: u64 = 1800;
/// Its package check script (relative to the AgentRoot).
pub const SELF_IMPROVE_CHECK: &str = "goal_checks/self_improve.ts";
/// What was built in before it (`extensions.opendan.builtin`): the Goal that
/// consolidated Memory becomes the self improvement Goal, one for the manuals
/// is merged into it.
const FORMER: [&str; 2] = ["memory_maintenance", "skill_crystallize"];

/// Goal skills the self improvement Goal starts with: one per duty, and how it keeps itself cheap.
pub const SELF_IMPROVE_SKILLS: [&str; 4] = ["self_improve_memory", "self_improve_manuals", "self_improve_tools", "goal_upkeep"];

/// The seeded definition of the self improvement Goal: this agent first able to do its work, then cheaper at it.
pub fn self_improve_create(owner: &str) -> GoalCreate {
    GoalCreate {
        key: Some(BUILTIN_SELF_IMPROVE_KEY.to_string()),
        title: Some("Self improvement".to_string()),
        objective: "Make this agent better at its work by its own record: first that it can do what it is asked, then that it needs fewer rounds and tokens for it. Duties, each with a goal skill of its own that is read before the duty is worked on: `memory` (skill self_improve_memory: consolidate what the agent perceived into cognitions it can rely on; schedule, to-dos and lasting duties found there become questions for the owner), `manuals` (self_improve_manuals: keep the manuals in step with what work really had to do), `tools` (self_improve_tools: make the commands work keeps lacking or keeps composing again). The reason of an activation names the duty that has material: work on that one only, the check looked at the others.".to_string(),
        scope: GoalScope::default(),
        lifecycle: GoalLifecycle::Maintain,
        achieved_when: None,
        healthy_state: Some("Perceptions that reached their processing condition are reliably disposed of; cognitions are traceable (source, scope, basis, evidence time) and reviewed when due; what they reveal for the owner to do or decide was asked once. Manuals say what the recent work that used them actually had to do; work that recurs has a manual or a tool, or a draft waiting for the owner; no command is missing that two pieces of work needed.".to_string()),
        distance_evaluation: "Memory: new material, due deferrals, failed cleanups, cognitions due for review, the age of the oldest backlog, finds not yet answered. Manuals and tools: work frozen with each manual since it was last looked at, work created without any, commands work did not find, manuals unused for 60 days, drafts waiting for the owner, whether the last tool or revision was used and helped.".to_string(),
        constraints: vec![
            "The owner switches duties on and off (`.meta/skills_state.json` `self_improve`; a duty that is not there is on). The check names no duty that is off; one that is off is not yours.".to_string(),
            "Memory: a cognition's subject is the agent itself, its owner, or a workspace; anything else is a world observation with an expiry or review date, never a stable fact. Only material read in the current batch is disposed of; nothing is invented when a batch supports no cognition. The goal records no perceptions of its own.".to_string(),
            "A judgement about a manual or a missing tool rests on work sessions actually read, at least two of them; one is an incident, not a pattern.".to_string(),
            "Only the text of manuals of the agent's own (origin local or imported) is rewritten, with `agent-session skill revise`; a new manual of its own (scope work) comes with a tool it describes, with `agent-session skill add`. A package's manual, every change of scope / commands / baseline / platforms and everything for conversations (scope ui) is a draft under skills_drafts/ for the owner.".to_string(),
            "Nothing is installed, removed, enabled or disabled; which manuals conversations get is never changed. No secrets, tokens, personal data or one task's parameters go into a manual or a tool.".to_string(),
        ],
        initial_skills: SELF_IMPROVE_SKILLS
            .iter()
            .map(|name| GoalSkill { name: name.to_string(), reference: Some(SkillKind::Goal.manual(name)), version: None, note: None })
            .collect(),
        beneficiaries: Vec::new(),
        budget: GoalBudget {
            activation: ActivationBudget { max_total_tokens: Some(500_000), max_runs: Some(6), max_wall_secs: None },
            period: PeriodBudget { window_secs: Some(86_400), max_total_tokens: Some(1_800_000), max_activations: Some(48), max_works: None },
        },
        schedule: GoalScheduleSpec { every_secs: Some(SELF_IMPROVE_SLOT_SECS), ..Default::default() },
        behavior: None,
        owner: Some(owner.to_string()),
        extensions: [(OPENDAN_EXTENSION.to_string(), OpendanGoalExtension::self_improve().to_value())].into_iter().collect(),
        check_script: None,
        check_package: None,
    }
}

/// The package's check script of a built-in Goal, with what to record
/// about it (`None`: the AgentRoot has none).
fn package_check(agent_root: Option<&Path>, rel: &str) -> Option<String> {
    std::fs::read_to_string(agent_root?.join(rel)).ok().filter(|s| !s.trim().is_empty())
}

/// Give a built-in Goal its package check script: when it has none, or still
/// runs an older package version (one it changed itself is kept, unless it
/// `became` this Goal: the script of another duty would never name these),
/// with the timetable `every_secs`.
pub async fn sync_package_check(
    goals: &dyn GoalStore,
    goal: GoalDefinition,
    agent_root: Option<&Path>,
    rel: &str,
    became: Option<u64>,
    caller: &GoalCaller,
) -> Result<GoalDefinition> {
    let Some(script) = package_check(agent_root, rel) else {
        return Ok(goal);
    };
    let digest = crate::state::goals::script_digest(&script);
    let current = goal.schedule.check.as_ref();
    let replace = match current {
        None => true,
        Some(c) => (became.is_some() || c.source.starts_with("package:")) && c.sha256 != digest,
    };
    if !replace {
        return Ok(goal);
    }
    goals
        .set_check(
            &goal.goal_id,
            &GoalCheckChange {
                script: Some(script),
                package: Some(rel.to_string()),
                every_secs: became,
                reason: Some(format!("check script of the agent package ({rel})")),
                ..Default::default()
            },
            caller,
        )
        .await
}

/// Seed the self improvement Goal (switched on in `agent.toml`) once per Agent: the deterministic key makes a repeat
/// return the same Goal. An agent that had the built-in Goals before it keeps the one that consolidated Memory (with
/// its receipts), rewritten to this policy with a fresh context — its behavior is gone — and the package's check, and
/// the other is archived. What the owner set stays: status, token budgets, intervals.
pub async fn seed_self_improve(goals: &dyn GoalStore, agent_did: &str, agent_root: Option<&Path>) -> Result<GoalDefinition> {
    let caller = GoalCaller::owner(agent_did);
    let policy = self_improve_create(agent_did);
    let all = goals.list().await?;
    let kept = std::iter::once(BUILTIN_SELF_IMPROVE)
        .chain(FORMER)
        .find_map(|name| all.iter().find(|g| g.is_builtin(name) && (name == BUILTIN_SELF_IMPROVE || g.status.is_live())));
    let mut goal = match kept {
        Some(g) => g.clone(),
        None => goals.create(&policy, &caller).await?,
    };
    let before = goal.opendan().unwrap_or_default();
    let became = (!before.is_builtin(BUILTIN_SELF_IMPROVE)).then_some(SELF_IMPROVE_SLOT_SECS);
    // Before the marker changes: what is not finished is done again.
    goal = sync_package_check(goals, goal, agent_root, SELF_IMPROVE_CHECK, became, &caller).await?;
    if !before.is_builtin(BUILTIN_SELF_IMPROVE) || before.policy_version < SELF_IMPROVE_POLICY_VERSION {
        let mut ext = goal.extensions.clone();
        ext.extend(policy.extensions.clone());
        let mut budget = goal.budget.clone();
        budget.period.max_works = policy.budget.period.max_works;
        goal = goals
            .revise(
                &goal.goal_id,
                &GoalRevise {
                    expected_revision: goal.revision,
                    reason: Some(format!("self improvement policy {SELF_IMPROVE_POLICY_VERSION}")),
                    title: policy.title.clone(),
                    objective: Some(policy.objective.clone()),
                    healthy_state: policy.healthy_state.clone(),
                    distance_evaluation: Some(policy.distance_evaluation.clone()),
                    constraints: Some(policy.constraints.clone()),
                    initial_skills: Some(policy.initial_skills.clone()),
                    budget: Some(budget),
                    behavior: Some(crate::goal::GOAL_CLASS.to_string()),
                    extensions: Some(ext),
                    ..Default::default()
                },
                &caller,
            )
            .await?;
        if goal.status.is_live() {
            let restart = GoalRestart { reason: "self improvement takes over".into(), carry_state: false };
            goal = goals.restart(&goal.goal_id, &restart, &caller).await?;
        }
    }
    for g in all.iter().filter(|g| g.goal_id != goal.goal_id && g.status.is_live() && FORMER.iter().any(|n| g.is_builtin(n))) {
        let merged = GoalStatusChange {
            status: GoalStatus::Archived,
            reason: Some(format!("merged into self improvement ({})", goal.goal_id)),
            evidence: None,
        };
        goals.set_status(&g.goal_id, &merged, &caller).await?;
    }
    Ok(goal)
}

/// Check timetable of the HomeStation Goal (30 minutes; its jobs run on their own).
pub const HOMESTATION_SLOT_SECS: u64 = 1800;
/// Its package check script (relative to the AgentRoot).
pub const HOMESTATION_CHECK: &str = "goal_checks/homestation.ts";
/// Its package jobs (`goal_jobs/<name>/job.json` and the program beside it).
pub const HOMESTATION_JOBS: [&str; 2] = ["goal_jobs/hs_scan", "goal_jobs/topic_scan"];
/// Goal skills it starts with: one per duty, and how it keeps itself cheap.
pub const HOMESTATION_SKILLS: [&str; 3] = ["inbox_scan", "topic_desk", "goal_upkeep"];
/// How the HomeStation Goal of an agent that is not its owner's main Agent is archived.
pub const NOT_MAIN_AGENT: &str = "this agent is not its owner's main agent";

/// The seeded definition of the HomeStation Goal: the owner's Inbox scanned into reading lists, the Topics the owner
/// handed over followed up in pictorials.
pub fn homestation_create(owner: &str) -> GoalCreate {
    GoalCreate {
        key: Some(BUILTIN_HOMESTATION_KEY.to_string()),
        title: Some("HomeStation".to_string()),
        objective: "Keep the owner's HomeStation working for them: its Inbox sorted into the reading lists the owner's rules ask for, and the Topics they handed to this Agent followed up in pictorials. Duties, each with a goal skill of its own that is read before the duty is worked on: `scan` (skill inbox_scan: the job hs-scan has the model judge, in batches, the objects a rule wants judged and relate new objects to each other and to events; you tune that scan), `topics` (skill topic_desk: an AI Thread whose `follow` is set is a Topic; the job topic-scan tells when its issue is due, when it has news, when someone wrote on its paper; you gather the material, put the issue or the update on its AI Workspace canvas and tell the owner). The reason of an activation names the duty that needs you, and for `topics` the Topic: work on that one only.".to_string(),
        scope: GoalScope::default(),
        lifecycle: GoalLifecycle::Maintain,
        achieved_when: None,
        healthy_state: Some("Every object a scanning rule's conditions match has that rule's verdict within a day; the scan's backlog stays below what one day of its limit clears; verdicts, relations and events are seldom wrong (the owner rarely removes an item from a list, few objects are related to the wrong event); no rule's conditions match far more than it admits. Every issue of a followed Topic comes out at its time, or is skipped for a reason its log states, and never twice; a Topic kept on one canvas shows its news within a day; what people write on a paper is answered in the next issue or update.".to_string()),
        distance_evaluation: "From the runs of hs-scan: pending, scanned, hits, relations, events, tokens, failures in a row; per rule, how many matched its conditions against how many it admitted; items the owner removed from a Thread since the last look. From the runs of topic-scan and the Topics' log.jsonl: per Topic, the issue due and whether it was made or skipped, new and unread items, notes not answered yet, issues missed.".to_string(),
        constraints: vec![
            "Goal reasoning is used for two things only: tuning the scan (the rules' conditions and criteria, HomeStation `rules.*`; the scan job's prompt and limits; this Goal's check) and making a Topic's issues and updates (goal skill topic_desk). Objects are judged by the job hs-scan, never one by one in an activation.".to_string(),
            "The scan job batches model calls (at most 30 objects a request) within its daily limit and this Goal's budget; a backlog waits for the next day rather than spending more.".to_string(),
            "A Topic is followed only while its Thread's `follow` is set; its papers are written only with `buckyos aiws`, in the owner's paper workspaces. One update gathers at most 3 searches and 3 captured pages, the Goal adds at most one source a week and never one the owner removed, and an issue is told in one notification (a Topic on one canvas: one a day at most). Material behind a sign-in never goes onto a paper.".to_string(),
            "Gardens are never touched: their code, versions, source grants and access belong to the owner, who changes them through a Work. A suggestion about a garden goes to the owner as a notification.".to_string(),
        ],
        initial_skills: HOMESTATION_SKILLS
            .iter()
            .map(|name| GoalSkill { name: name.to_string(), reference: Some(SkillKind::Goal.manual(name)), version: None, note: None })
            .collect(),
        beneficiaries: Vec::new(),
        budget: GoalBudget {
            activation: ActivationBudget { max_total_tokens: Some(300_000), max_runs: Some(6), max_wall_secs: None },
            period: PeriodBudget { window_secs: Some(86_400), max_total_tokens: Some(2_000_000), max_activations: Some(24), max_works: None },
        },
        schedule: GoalScheduleSpec { every_secs: Some(HOMESTATION_SLOT_SECS), ..Default::default() },
        behavior: None,
        owner: Some(owner.to_string()),
        extensions: [(OPENDAN_EXTENSION.to_string(), OpendanGoalExtension::homestation().to_value())].into_iter().collect(),
        check_script: None,
        check_package: None,
    }
}

/// `goal_jobs/<name>/job.json` of the agent package: the job it installs; `command` as in `goal job put` (`{dir}` is
/// the installed version). The whole directory, `job.json` included, is the program.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageJob {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    pub command: Vec<String>,
    #[serde(default)]
    pub every_secs: Option<u64>,
    #[serde(default)]
    pub cron: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// `sha256` of a program directory (its paths, contents and executable bits).
pub fn program_digest(files: &BTreeMap<String, SkillFile>, executable: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for (path, file) in files {
        let exec = if executable.contains(path) { "x" } else { "-" };
        h.update(format!("{path}\0{exec}\0{}\n", file.content).as_bytes());
    }
    hex::encode(h.finalize())
}

/// Install the package job at `rel` (a directory of the AgentRoot) into a built-in Goal: when the Goal has no such
/// job, or the host installed the one it runs and the package's differs from it. One the agent or a conversation
/// changed (`updated_by` is not the host's `owner`) is kept. `None`: nothing installed (no package job, or kept).
pub async fn sync_package_job(
    goals: &dyn GoalStore,
    goal: &GoalDefinition,
    agent_root: Option<&Path>,
    rel: &str,
    caller: &GoalCaller,
) -> Result<Option<GoalJob>> {
    let Some(root) = agent_root else {
        return Ok(None);
    };
    let dir = root.join(rel);
    let spec_path = dir.join("job.json");
    let text = match std::fs::read_to_string(&spec_path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(OpenDanError::io(&spec_path, e)),
    };
    let spec: PackageJob = serde_json::from_str(&text)
        .map_err(|e| OpenDanError::InvalidArgument(format!("{rel}/job.json: {e}")))?;
    let (files, executable) = read_program_dir(&dir)?;
    let digest = program_digest(&files, &executable);
    if let Some(current) = goals.jobs(&goal.goal_id).await?.into_iter().find(|v| v.job.job_id == spec.id) {
        if current.job.updated_by != "owner" {
            return Ok(None);
        }
        let installed = JobFiles::of(root, &goal.goal_id).version_dir(&spec.id, current.job.version);
        if read_program_dir(&installed).is_ok_and(|(f, x)| program_digest(&f, &x) == digest) {
            return Ok(None);
        }
    }
    let put = JobPut {
        job_id: spec.id,
        title: spec.title,
        command: spec.command,
        every_secs: spec.every_secs,
        cron: spec.cron,
        timezone: spec.timezone,
        timeout_secs: spec.timeout_secs,
        files,
        executable,
    };
    goals.job_put(&goal.goal_id, &put, caller).await.map(Some)
}

/// Seed the HomeStation Goal in the owner's main Agent: the deterministic key makes a repeat return the same Goal; one
/// this host archived because the agent was not the main Agent is reopened, one the owner archived or paused stays.
/// It gets the package's check script and jobs; a package without them leaves it without (logged).
pub async fn seed_homestation(goals: &dyn GoalStore, agent_did: &str, agent_root: Option<&Path>) -> Result<GoalDefinition> {
    let caller = GoalCaller::owner(agent_did);
    let policy = homestation_create(agent_did);
    let existing = goals.list().await?.into_iter().find(|g| g.is_builtin(BUILTIN_HOMESTATION));
    let mut goal = match existing {
        Some(g) => g,
        None => goals.create(&policy, &caller).await?,
    };
    if retired_by_host(&goal, agent_did) {
        let reopen = GoalReopen { reason: "this agent is its owner's main agent again".into(), fresh_state: false };
        goal = goals.reopen(&goal.goal_id, &reopen, &caller).await?;
    }
    if !goal.status.is_live() {
        return Ok(goal);
    }
    goal = sync_package_check(goals, goal, agent_root, HOMESTATION_CHECK, None, &caller).await?;
    if goal.opendan().unwrap_or_default().policy_version < HOMESTATION_POLICY_VERSION {
        let mut ext = goal.extensions.clone();
        ext.extend(policy.extensions.clone());
        goal = goals
            .revise(
                &goal.goal_id,
                &GoalRevise {
                    expected_revision: goal.revision,
                    reason: Some(format!("HomeStation policy {HOMESTATION_POLICY_VERSION}")),
                    title: policy.title.clone(),
                    objective: Some(policy.objective.clone()),
                    healthy_state: policy.healthy_state.clone(),
                    distance_evaluation: Some(policy.distance_evaluation.clone()),
                    constraints: Some(policy.constraints.clone()),
                    initial_skills: Some(policy.initial_skills.clone()),
                    extensions: Some(ext),
                    ..Default::default()
                },
                &caller,
            )
            .await?;
    }
    for rel in HOMESTATION_JOBS {
        match sync_package_job(goals, &goal, agent_root, rel, &caller).await {
            Ok(Some(job)) => log::info!("goals: {}: package job {} version {}", goal.goal_id, job.job_id, job.version),
            Ok(None) => {}
            Err(e) => log::warn!("goals: {}: package job {rel} not installed: {e}", goal.goal_id),
        }
    }
    Ok(goal)
}

fn retired_by_host(goal: &GoalDefinition, agent_did: &str) -> bool {
    goal.status == GoalStatus::Archived
        && goal.status_by.as_deref() == Some(agent_did)
        && goal.status_reason.as_deref().is_some_and(|r| r.starts_with(NOT_MAIN_AGENT))
}

/// An agent that is not its owner's main Agent archives its live HomeStation Goal, saying which one is (`main`).
pub async fn retire_homestation(goals: &dyn GoalStore, agent_did: &str, main: Option<&str>) -> Result<Option<GoalDefinition>> {
    let Some(goal) = goals.list().await?.into_iter().find(|g| g.is_builtin(BUILTIN_HOMESTATION) && g.status.is_live()) else {
        return Ok(None);
    };
    let reason = match main {
        Some(m) => format!("{NOT_MAIN_AGENT}: the main agent is {m}"),
        None => format!("{NOT_MAIN_AGENT}: the owner has none"),
    };
    let change = GoalStatusChange { status: GoalStatus::Archived, reason: Some(reason), evidence: None };
    goals.set_status(&goal.goal_id, &change, &GoalCaller::owner(agent_did)).await.map(Some)
}

/// Who the owner's main Agent is (control-panel `user.main_agent.get`).
#[async_trait]
pub trait MainAgentSource: Send + Sync {
    async fn main_agent(&self) -> std::result::Result<buckyos_api::MainAgentView, String>;
}

/// The Zone's answer, asked as the agent's own service (it reads its owner's).
pub struct ZoneMainAgent;

#[async_trait]
impl MainAgentSource for ZoneMainAgent {
    async fn main_agent(&self) -> std::result::Result<buckyos_api::MainAgentView, String> {
        let ask = async {
            let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())?;
            let client = runtime
                .get_zone_service_krpc_client(buckyos_api::CONTROL_PANEL_SERVICE_NAME)
                .await
                .map_err(|e| e.to_string())?;
            client.call(buckyos_api::USER_MAIN_AGENT_GET, serde_json::json!({})).await.map_err(|e| e.to_string())
        };
        // The Goal tick waits for it.
        let answer = tokio::time::timeout(std::time::Duration::from_secs(20), ask)
            .await
            .map_err(|_| "control-panel did not answer in 20 s".to_string())??;
        serde_json::from_value(answer).map_err(|e| format!("{}: {e}", buckyos_api::USER_MAIN_AGENT_GET))
    }
}

async fn probe<T: Send + 'static>(
    f: impl FnOnce() -> std::result::Result<T, MemoryError> + Send + 'static,
) -> std::result::Result<T, MemoryError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| MemoryError::Unavailable(e.to_string()))?
}

fn pending_of(p: &PendingWork) -> MaintenancePending {
    MaintenancePending {
        new: p.new,
        due: p.due,
        waiting: p.waiting,
        retry_cleanup: p.retry_cleanup,
        next_deadline: p.next_deadline.clone(),
        oldest_at_ms: p.oldest_at_ms,
    }
}

/// What Memory holds for the consolidation: the version vector always (no
/// Graph replay, no lock), the full check (`pending_work`, due reviews) with
/// `full`.
pub async fn memory_status(agent_root: &Path, full: bool) -> std::result::Result<MemoryStatus, MemoryError> {
    let memory = memory_of(agent_root);
    let digest = probe({
        let memory = memory.clone();
        move || memory.snapshot()
    })
    .await?
    .token();
    if !full {
        return Ok(MemoryStatus { digest, ..Default::default() });
    }
    let (pending, (reviews, next_review)) = probe(move || Ok((memory.pending_work()?, memory.due_reviews()?))).await?;
    Ok(MemoryStatus {
        digest,
        pending: Some(pending_of(&pending)),
        due_reviews: reviews.len(),
        next_review_at: next_review,
    })
}

/// The Memory component of the agent at `agent_root`.
pub fn memory_of(agent_root: &std::path::Path) -> Arc<Memory> {
    Arc::new(Memory::open(agent_root, MemoryConfig::default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_homestation_goal_is_built_in_and_scans_and_follows_topics() {
        let g = homestation_create("did:bns:jarvis.alice");
        assert_eq!(g.key.as_deref(), Some(BUILTIN_HOMESTATION_KEY));
        let ext: OpendanGoalExtension = serde_json::from_value(g.extensions[OPENDAN_EXTENSION].clone()).unwrap();
        assert!(ext.is_builtin(BUILTIN_HOMESTATION) && ext.policy_version == HOMESTATION_POLICY_VERSION);
        assert!(ext.capabilities.is_empty() && !ext.records_perception);
        let skills: Vec<&str> = g.initial_skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(skills, vec!["inbox_scan", "topic_desk", "goal_upkeep"]);
        assert!(g.objective.contains("`scan`") && g.objective.contains("`topics`") && g.objective.contains("topic-scan"));
        assert!(g.healthy_state.as_deref().is_some_and(|h| h.contains("followed Topic")));
        let rules = g.constraints.join("\n");
        for must in ["two things only", "batches model calls", "only with `buckyos aiws`", "at most one source a week", "Gardens are never touched"] {
            assert!(rules.contains(must), "{must}");
        }
        assert_eq!(g.budget.period.max_total_tokens, Some(2_000_000));
        assert_eq!(HOMESTATION_JOBS, ["goal_jobs/hs_scan", "goal_jobs/topic_scan"]);
    }

    /// What the HomeStation Goal is seeded with is in the package: the jobs (their `job.json` parse) and the goal skills.
    #[test]
    fn the_package_has_what_the_homestation_goal_is_seeded_with() {
        let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/jarvis_agent/agent");
        for rel in HOMESTATION_JOBS {
            let job: PackageJob = serde_json::from_str(&std::fs::read_to_string(package.join(rel).join("job.json")).unwrap()).unwrap();
            assert!(job.every_secs.is_some_and(|s| s >= 300) && job.timeout_secs.is_some_and(|t| t <= 600), "{rel}");
        }
        for name in HOMESTATION_SKILLS {
            assert!(package.join("goal_skills").join(name).join("SKILL.md").is_file(), "{name}");
        }
        assert!(package.join(HOMESTATION_CHECK).is_file());
    }

    #[test]
    fn a_package_job_names_what_a_job_has() {
        let job: PackageJob = serde_json::from_str(
            r#"{ "id": "hs-scan", "title": "Inbox scan", "command": ["deno", "run", "{dir}/main.ts"], "every_secs": 600, "timeout_secs": 300 }"#,
        )
        .unwrap();
        assert_eq!((job.id.as_str(), job.every_secs, job.timeout_secs), ("hs-scan", Some(600), Some(300)));
        assert!(serde_json::from_str::<PackageJob>(r#"{ "id": "x", "command": ["x"], "every": 600 }"#).is_err());
    }

    #[test]
    fn the_program_digest_sees_contents_paths_and_executable_bits() {
        let files = |body: &str| -> BTreeMap<String, SkillFile> {
            [("job.json".to_string(), SkillFile::of(b"{}")), ("run.sh".to_string(), SkillFile::of(body.as_bytes()))].into_iter().collect()
        };
        let base = program_digest(&files("a"), &[]);
        assert_eq!(base, program_digest(&files("a"), &[]));
        assert_ne!(base, program_digest(&files("b"), &[]));
        assert_ne!(base, program_digest(&files("a"), &["run.sh".to_string()]));
    }
}
