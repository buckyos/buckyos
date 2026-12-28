use super::*;
use buckyos_api::ext_tools_install::{
    read_version_sidecar, ExtToolsInstall, ExtToolsOnlineRecord, EXT_TOOLS_INSTALL_SCHEMA,
    EXT_TOOLS_JOURNAL_FILE, EXT_TOOLS_ONLINE_SCHEMA,
};

pub(super) fn component(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0', ':'])
}

/// The `<id><suffix>` records of a directory with their ids. Writers stage a
/// record as `.<name>…` or `<name>.tmp` beside it; those are not records.
fn records(ctx: &Context, dir: &Path, suffix: &str) -> Result<Vec<(String, PathBuf)>, Failure> {
    let mut out = Vec::new();
    for path in ctx.entries(dir)? {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(id) = name
            .strip_suffix(suffix)
            .filter(|id| !id.is_empty() && !id.starts_with('.'))
        {
            out.push((id.to_string(), path.clone()));
        }
    }
    Ok(out)
}

pub(super) fn zones(ctx: &mut Context) -> Result<(), Failure> {
    let etc = ctx.root.join("etc");
    for path in ctx.entries(&etc)? {
        if path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.ends_with(".zone_lkgs.json"))
        {
            let v = ctx.json(&path)?;
            if v["schema"] != "buckyos.zone_lkgs.v1"
                || !v["accepted_at"].is_u64()
                || serde_json::from_value::<name_lib::ZoneDocument>(v["zone_document"].clone())
                    .is_err()
            {
                return Err(ctx.unsupported(
                    path.display(),
                    "unknown last-known-zone-state layout (target buckyos.zone_lkgs.v1)",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn account(ctx: &mut Context) -> Result<(), Failure> {
    use buckyos_api::host_account::{HostAccountFile, HOST_ACCOUNT_FILE};
    let account = ctx.root.join("etc").join(HOST_ACCOUNT_FILE);
    if ctx.exists(&account)? {
        let bytes = fs::read(&account).map_err(|e| ctx.error(account.display(), e))?;
        serde_json::from_slice::<HostAccountFile>(&bytes)
            .map_err(|e| ctx.unsupported(account.display(), e))?;
    }
    Ok(())
}

pub(super) fn receipts(ctx: &mut Context) -> Result<(), Failure> {
    let tools = ctx.root.join("tools");
    // node_daemon finishes or undoes an interrupted activation (ToolsRoot::recover)
    // the next time it manages the tools; until then installs/ and versions/ disagree.
    let journal = tools.join(EXT_TOOLS_JOURNAL_FILE);
    if ctx.exists(&journal)? {
        return Err(ctx.error(
            journal.display(),
            "an extension tool activation was interrupted; start BuckyOS once so it can finish, then update again",
        ));
    }
    for package in ctx.entries(&tools.join("versions"))? {
        if !package.is_dir() {
            continue;
        }
        for (_, path) in records(ctx, &package, ".json")? {
            ctx.exists(&path)?;
            read_version_sidecar(&path).map_err(|e| ctx.unsupported(path.display(), e))?;
        }
    }
    for (id, path) in records(ctx, &tools.join("online"), ".json")? {
        let record: ExtToolsOnlineRecord = serde_json::from_value(ctx.json(&path)?)
            .map_err(|e| ctx.unsupported(path.display(), e))?;
        if record.schema != EXT_TOOLS_ONLINE_SCHEMA {
            return Err(ctx.unsupported(
                path.display(),
                format!("actual {}, target {EXT_TOOLS_ONLINE_SCHEMA}", record.schema),
            ));
        }
        if record.id != id {
            return Err(ctx.unsupported(path.display(), "record of another online item"));
        }
    }
    for path in ctx.entries(&tools.join("installs"))? {
        if path.extension().and_then(|s| s.to_str()) == Some("json") {
            let receipt: ExtToolsInstall = serde_json::from_value(ctx.json(&path)?)
                .map_err(|e| ctx.unsupported(path.display(), e))?;
            if receipt.schema != EXT_TOOLS_INSTALL_SCHEMA {
                return Err(ctx.unsupported(
                    path.display(),
                    format!(
                        "actual {}, target {EXT_TOOLS_INSTALL_SCHEMA}",
                        receipt.schema
                    ),
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn startup(ctx: &mut Context) -> Result<(), Failure> {
    let config = ctx.security.join("start_config.json");
    if ctx.exists(&config)? {
        buckyos_api::validate_start_config_schema(&ctx.json(&config)?)
            .map_err(|e| ctx.unsupported(config.display(), e))?;
    }
    // Builds before ver0 kept this file under etc/.
    let pre_release = ctx.root.join("etc/start_config.json");
    if pre_release != config && ctx.exists(&pre_release)? {
        return Err(ctx.unsupported(
            pre_release.display(),
            "start configuration at its pre-release location",
        ));
    }
    identity(ctx)?;
    certificates(ctx)
}

/// What activation wrote: `node_identity.json`, the Device and Zone documents
/// its owner key signed, and the device key in the security directory, which
/// is found through the identity rather than claimed as an area.
fn identity(ctx: &Context) -> Result<(), Failure> {
    use buckyos_api::{
        device_identity_paths_for_roots, load_local_device_config_for_roots,
        load_local_device_private_key_for_roots, load_local_node_identity_config,
        load_zone_document_override, zone_document_override_path, ZONE_DOCUMENT_JWT_FILE_NAME,
    };
    let etc = ctx.root.join("etc");
    let path = etc.join("node_identity.json");
    if !ctx.exists(&path)? {
        return Ok(());
    }
    let id = load_local_node_identity_config(&path).map_err(|e| ctx.unsupported(path.display(), e))?;
    let roots = name_client::IdentityRoots::new(
        ctx.root.join("local/identity"),
        ctx.security.to_path_buf(),
    );
    let device = device_identity_paths_for_roots(&roots, &id.device_did)
        .map_err(|e| ctx.unsupported(path.display(), e))?;
    if ctx.exists(&device.device_doc_jwt)? {
        load_local_device_config_for_roots(&roots, &id, true)
            .map_err(|e| ctx.unsupported(device.device_doc_jwt.display(), e))?;
    }
    if ctx.exists(&device.authentication_private_key)? {
        load_local_device_private_key_for_roots(&roots, &id.device_did)
            .map_err(|e| ctx.unsupported(device.authentication_private_key.display(), e))?;
    }
    for zone in [
        etc.join(ZONE_DOCUMENT_JWT_FILE_NAME),
        zone_document_override_path(&etc, &id.zone_did),
    ] {
        if ctx.exists(&zone)? {
            load_zone_document_override(&zone, &id)
                .map_err(|e| ctx.unsupported(zone.display(), e))?;
        }
    }
    Ok(())
}

/// TLS certificates of the node's hosts: `local/identity/<host>/<usage>.meta.json`
/// and the key references beside their keys in `security/<host>/`.
fn certificates(ctx: &Context) -> Result<(), Failure> {
    use name_client::{decode_filename, IdentityRoots, IdentityUsage};
    let public = ctx.root.join("local/identity");
    let roots = IdentityRoots::new(public.clone(), ctx.security.to_path_buf());
    for dir in ctx.entries(&public)? {
        let Some(name) = dir.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !dir.is_dir() {
            continue;
        }
        for (usage, meta) in records(ctx, &dir, ".meta.json")? {
            ctx.exists(&meta)?;
            let host = decode_filename(name).map_err(|e| ctx.unsupported(dir.display(), e))?;
            let usage: IdentityUsage = usage
                .parse()
                .map_err(|e| ctx.unsupported(meta.display(), e))?;
            roots
                .parse_x509_metadata(&host, usage)
                .map_err(|e| ctx.unsupported(meta.display(), e))?;
        }
    }
    for dir in ctx.entries(ctx.security)? {
        if !dir.is_dir() {
            continue;
        }
        for (_, keyref) in records(ctx, &dir, ".keyref.json")? {
            ctx.exists(&keyref)?;
            roots
                .load_keyref(&keyref)
                .map_err(|e| ctx.unsupported(keyref.display(), e))?;
        }
    }
    Ok(())
}

/// The token `system/domain_hosting` refers to. Its owner can enter a lost one
/// again, so only an existing file has to be readable.
pub(super) fn dns_credential(ctx: &mut Context) -> Result<(), Failure> {
    use buckyos_api::{DomainHosting, DOMAIN_HOSTING_KEY};
    let Some(raw) = ctx.snapshot.get(DOMAIN_HOSTING_KEY.as_bytes()) else {
        return Ok(());
    };
    let hosting: DomainHosting = config::decode(ctx, DOMAIN_HOSTING_KEY, raw)?;
    let Some(id) = hosting.credential_id else {
        return Ok(());
    };
    let path = cyfs_dns_provider::credential_path(ctx.security, &id)
        .map_err(|e| ctx.unsupported(DOMAIN_HOSTING_KEY, e))?;
    if ctx.exists(&path)? {
        cyfs_dns_provider::load_credential(&path)
            .map_err(|e| ctx.unsupported(path.display(), e))?;
    }
    Ok(())
}

pub(super) fn executor(ctx: &mut Context) -> Result<(), Failure> {
    let dir = ctx.root.join("local/node_daemon/executor");
    if !ctx.exists(&dir)? {
        return Ok(());
    }
    let record = |path: &Path, kind: &str| -> Result<(), Failure> {
        if !ctx.exists(path)? {
            return Err(ctx.unsupported(path.display(), "required executor record missing"));
        }
        let bytes = fs::read(path).map_err(|e| ctx.error(path.display(), e))?;
        node_executor::validate_offline_record(kind, &bytes)
            .map_err(|e| ctx.unsupported(path.display(), e))
    };
    record(&dir.join("meta.json"), "meta")?;
    for op in ctx.entries(&dir.join("operations"))? {
        record(&op.join("request.json"), "request")?;
        record(&op.join("state.json"), "state")?;
        if ctx.exists(&op.join("result.json"))? {
            record(&op.join("result.json"), "result")?;
        }
    }
    for p in ctx.entries(&dir.join("tombstones"))? {
        record(&p, "tombstone")?;
    }
    Ok(())
}

pub(super) fn kmsg(ctx: &mut Context) -> Result<(), Failure> {
    let path = ctx.root.join("local/kmsg");
    if !ctx.exists(&path)? {
        return Ok(());
    }
    for required in ["conf", "db"] {
        if !ctx.exists(&path.join(required))? {
            return Err(ctx.unsupported(path.display(), "incomplete sled store"));
        }
    }
    let staged = ctx.copy_path();
    copy_tree(&path, &staged).map_err(|e| ctx.error(path.display(), e))?;
    let db = sled::open(&staged).map_err(|e| ctx.error(path.display(), e))?;
    kmsg::sled_msg_queue::validate_offline_copy(&db).map_err(|e| ctx.unsupported(path.display(), e))
}

fn validate_goal_file<T: serde::de::DeserializeOwned>(
    ctx: &Context,
    path: &Path,
    schema: &str,
) -> Result<(), Failure> {
    let json = ctx.json(path)?;
    if json["schema"].as_str() != Some(schema) {
        return Err(ctx.unsupported(
            path.display(),
            format!("unsupported goal record, expected {schema}"),
        ));
    }
    serde_json::from_value::<T>(json).map_err(|e| ctx.unsupported(path.display(), e))?;
    Ok(())
}

fn validate_goals(ctx: &Context, agent: &Path) -> Result<(), Failure> {
    use libopendan::protocol::*;
    use std::io::BufRead;
    let settings = agent.join(libopendan::goal::GOAL_SETTINGS_FILE);
    if ctx.exists(&settings)? {
        validate_goal_file::<GoalSettings>(ctx, &settings, GOAL_SETTINGS_SCHEMA)?;
    }
    for goal in ctx.entries(&agent.join("state/goals"))? {
        if !goal.is_dir() {
            continue;
        }
        validate_goal_file::<GoalDefinition>(ctx, &goal.join("goal.json"), GOAL_SCHEMA)?;
        for p in ctx.entries(&goal.join("revisions"))? {
            if p.extension().is_some_and(|s| s == "json") {
                validate_goal_file::<GoalDefinition>(ctx, &p, GOAL_SCHEMA)?;
            }
        }
        let state = goal.join("state.json");
        if ctx.exists(&state)? {
            validate_goal_file::<GoalState>(ctx, &state, GOAL_STATE_SCHEMA)?;
        }
        for epoch in ctx.entries(&goal.join("epochs"))? {
            let state = epoch.join("state.json");
            if ctx.exists(&state)? {
                validate_goal_file::<GoalState>(ctx, &state, GOAL_STATE_SCHEMA)?;
            }
        }
        let schedule = goal.join("schedule.json");
        if ctx.exists(&schedule)? {
            validate_goal_file::<GoalSchedule>(ctx, &schedule, GOAL_SCHEDULE_SCHEMA)?;
        }
        // The jobs the Goal runs. Their schedules, runs and logs are rebuilt; a
        // job's data/ is in the format of its program (the site CLI for Spider).
        let goal_id = goal.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        if ctx.exists(&goal.join("jobs"))? {
            let jobs = libopendan::goal_jobs::JobFiles::new(&goal, goal_id);
            for id in jobs.ids() {
                let path = goal.join("jobs").join(&id).join("job.json");
                ctx.exists(&path)?;
                let job = jobs
                    .get(&id)
                    .map_err(|e| ctx.unsupported(path.display(), e))?;
                if job.is_some_and(|j| j.job_id != id || j.goal_id != goal_id) {
                    return Err(ctx.unsupported(path.display(), "job record of another job or goal"));
                }
            }
        }
        for name in ["changes.jsonl", "activations.jsonl"] {
            let path = goal.join(name);
            if !ctx.exists(&path)? {
                continue;
            }
            let file = fs::File::open(&path).map_err(|e| ctx.error(path.display(), e))?;
            for line in io::BufReader::new(file).lines() {
                let line = line.map_err(|e| ctx.error(path.display(), e))?;
                if name == "changes.jsonl" {
                    serde_json::from_str::<GoalChange>(&line)
                        .map_err(|e| ctx.unsupported(path.display(), e))?;
                } else {
                    let a: GoalActivation = serde_json::from_str(&line)
                        .map_err(|e| ctx.unsupported(path.display(), e))?;
                    if a.schema != GOAL_ACTIVATION_SCHEMA {
                        return Err(
                            ctx.unsupported(path.display(), "unknown goal activation schema")
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

/// The AgentRoot's own records: whose it is, what the template sync placed,
/// the runtimes and workspaces registered with the Agent and its perception.
fn agent_root(ctx: &Context, agent: &Path) -> Result<(), Failure> {
    use libopendan::agent_root::{read_root_identity, read_sync_manifest, IDENTITY_FILE, SYNC_MANIFEST};
    use libopendan::fsutil::{read_marked_json_opt, FormatMark};
    use libopendan::protocol::*;
    use libopendan::OpenDanError;

    let identity = agent.join(IDENTITY_FILE);
    if ctx.exists(&identity)? {
        // A record naming another Agent is valid: the Loader archives that root when it claims it.
        read_root_identity(agent).map_err(|e| ctx.unsupported(identity.display(), e))?;
    }
    let sync = agent.join(SYNC_MANIFEST);
    if ctx.exists(&sync)? {
        read_sync_manifest(&sync).map_err(|e| ctx.unsupported(sync.display(), e))?;
    }
    let layout = libopendan::state::AgentLayout::new(agent);
    for (id, path) in records(ctx, &layout.runtimes_dir(), ".json")? {
        ctx.exists(&path)?;
        let record = read_marked_json_opt::<RuntimeRecord>(
            &path,
            FormatMark::Version(RUNTIME_RECORD_VERSION.into()),
            OpenDanError::Other,
        )
        .map_err(|e| ctx.unsupported(path.display(), e))?;
        if record.is_some_and(|r| r.runtime_id != id) {
            return Err(ctx.unsupported(path.display(), "record of another runtime"));
        }
    }
    for (id, path) in records(ctx, &layout.workspaces_dir(), ".json")? {
        ctx.exists(&path)?;
        let record = read_marked_json_opt::<WorkspaceRecord>(
            &path,
            FormatMark::Version(WORKSPACE_RECORD_VERSION.into()),
            OpenDanError::Other,
        )
        .map_err(|e| ctx.unsupported(path.display(), e))?;
        if record.is_some_and(|r| r.workspace_id != id) {
            return Err(ctx.unsupported(path.display(), "record of another workspace"));
        }
    }
    // Like its owner, a damaged line is skipped; a record of another kind is not.
    for (_, path) in records(ctx, &layout.perception_dir(), ".jsonl")? {
        ctx.exists(&path)?;
        libopendan::state::perception::read_records(&path)
            .map_err(|e| ctx.unsupported(path.display(), e))?;
    }
    Ok(())
}

/// Only fixed protocol files reached through an Agent's persisted session
/// registry may be read outside the installation. No transaction target is added.
fn session_record_exists(ctx: &Context, path: &Path) -> Result<bool, Failure> {
    crate::transaction::validate_path(path).map_err(|e| ctx.error(path.display(), e))?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !linked(&meta) => Ok(true),
        Ok(_) => Err(ctx.unsupported(path.display(), "expected a regular session record")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(ctx.error(path.display(), e)),
    }
}

/// The runs a session goes on with whose record names the installed programs by
/// their stamps (ver0 on Windows), which end with that installation. A run that
/// is over is not resumed and stays as it is, as does a session outside the
/// installation; a record that cannot be read is left to its session.
fn stamped_runs(
    ctx: &Context,
    session: &libopendan::session::SessionDir,
    state: &libopendan::protocol::SessionState,
) -> Result<Vec<(PathBuf, serde_json::Value)>, Failure> {
    let open: BTreeSet<&str> = state
        .live_run
        .iter()
        .map(|run| run.run_id.as_str())
        .chain(state.process_stack.iter().map(|frame| frame.run_id.as_str()))
        .collect();
    let mut out = Vec::new();
    for id in open {
        let path = session.runs().dir().join(id).join("run.json");
        if !component(id) || !session_record_exists(ctx, &path)? {
            continue;
        }
        let path = path.canonicalize().map_err(|e| ctx.error(path.display(), e))?;
        if !path.starts_with(ctx.root) {
            continue;
        }
        let bytes = fs::read(&path).map_err(|e| ctx.error(path.display(), e))?;
        let Ok(mut record) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let Some(manifest) = record
            .pointer_mut("/host/env_check/bin_manifest")
            .filter(|manifest| manifest["programs"].is_object())
        else {
            continue;
        };
        *manifest = agent_tool::xllm::recorded_session_bin(manifest.take());
        out.push((path, record));
    }
    Ok(out)
}

pub(super) fn agents(ctx: &mut Context) -> Result<(), Failure> {
    use agent_tool::agent_memory::{AgentMemory, AgentMemoryConfig};
    use libopendan::protocol::*;
    let mut runs = Vec::new();
    for agent in &ctx.agents {
        use libopendan::skills;
        if ctx.exists(&agent.join(skills::SKILLS_RECORD))? {
            let record =
                skills::load_record(agent).map_err(|e| ctx.unsupported(agent.display(), e))?;
            if record.schema != skills::SKILLS_RECORD_SCHEMA {
                return Err(
                    ctx.unsupported(agent.display(), "unsupported installed skill manifest")
                );
            }
        }
        if ctx.exists(&agent.join(skills::SKILLS_STATE))? {
            let state =
                skills::load_state(agent).map_err(|e| ctx.unsupported(agent.display(), e))?;
            if state.schema != skills::SKILLS_STATE_SCHEMA {
                return Err(ctx.unsupported(agent.display(), "unsupported installed skill state"));
            }
        }
        validate_goals(ctx, agent)?;
        agent_root(ctx, agent)?;

        let memory = agent.join("memory");
        if ctx.exists(&memory)? {
            let meta = memory.join(".meta/meta.json");
            if ctx.exists(&meta)?
                && ctx.json(&meta)?["schema_version"] != agent_tool::agent_memory::SCHEMA_VERSION
            {
                return Err(ctx.unsupported(meta.display(), "unsupported Agent Memory schema"));
            }
            ctx.exists(&memory.join(".meta/occasions.jsonl"))?;
            AgentMemory::open_read(AgentMemoryConfig::new(&memory))
                .map_err(|e| ctx.unsupported(memory.display(), e))?;
        }
        let layout = libopendan::state::AgentLayout::new(agent);
        for entry in ctx.entries(&layout.sessions_dir())? {
            let Some(id) = entry.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if id.starts_with('.') || entry.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if !component(id) || !session_record_exists(ctx, &entry)? {
                return Err(ctx.unsupported(entry.display(), "invalid session registry entry"));
            }
            let reg: RegistryEntry = serde_json::from_value(ctx.json(&entry)?)
                .map_err(|e| ctx.unsupported(entry.display(), e))?;
            if id != reg.session_id {
                return Err(ctx.unsupported(entry.display(), "session identity mismatch"));
            }
            let dir = &ctx.persisted(&reg.location);
            #[cfg(windows)]
            {
                use std::path::Prefix;
                if !matches!(dir.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
                {
                    return Err(
                        ctx.unsupported(dir.display(), "expected a local session directory")
                    );
                }
            }
            crate::transaction::validate_path(dir).map_err(|e| ctx.error(dir.display(), e))?;
            let area = dir.join(STATE_DIR);
            let config_exists = session_record_exists(ctx, &area.join(SESSION_CONFIG_FILE))?;
            let mut other_records = false;
            for name in [STATE_FILE, SUMMARY_FILE, WORKLOG_FILE, BINDING_FILE] {
                other_records |= session_record_exists(ctx, &area.join(name))?;
            }
            // FsRegistry persists an unreachable marker separately. Its read path
            // ignores the value of 'unreachable' in the JSON registry entry.
            let mark = layout.unreachable_mark(id);
            let marked = session_record_exists(ctx, &mark)?;
            if !config_exists && marked && !other_records {
                continue;
            }
            if !config_exists {
                return Err(
                    ctx.unsupported(area.display(), "registered session configuration missing")
                );
            }
            // SessionDir::open / config / state / summary_opt / binding_opt and
            // Worklog::len / reverse perform only metadata, reads and seeks.
            let sd = libopendan::session::SessionDir::open(dir)
                .map_err(|e| ctx.unsupported(dir.display(), e))?;
            let cfg = sd.config().map_err(|e| ctx.unsupported(dir.display(), e))?;
            if cfg.session_id() != id {
                return Err(ctx.unsupported(
                    dir.display(),
                    "session configuration differs from its registry identity",
                ));
            }
            let state = sd.state().map_err(|e| ctx.unsupported(dir.display(), e))?;
            let summary = sd
                .summary_opt()
                .map_err(|e| ctx.unsupported(dir.display(), e))?;
            if cfg.schema != SESSION_CONFIG_SCHEMA
                || state.schema != SESSION_STATE_SCHEMA
                || summary.is_some_and(|s| s.schema != SESSION_SUMMARY_SCHEMA)
            {
                return Err(ctx.unsupported(dir.display(),format!("expected {SESSION_CONFIG_SCHEMA}, {SESSION_STATE_SCHEMA}, {SESSION_SUMMARY_SCHEMA}")));
            }
            sd.binding_opt()
                .map_err(|e| ctx.unsupported(dir.display(), e))?;
            let todos = area.join(agent_tool::todo_tools::TODO_LIST_FILE);
            if session_record_exists(ctx, &todos)? {
                agent_tool::todo_tools::TodoStore::in_dir(&area)
                    .load()
                    .map_err(|e| ctx.unsupported(todos.display(), e))?;
            }
            let len = sd
                .worklog()
                .len()
                .map_err(|e| ctx.error(area.display(), e))?;
            if state.worklog.committed_bytes > 0 && len >= state.worklog.committed_bytes {
                let mut rows = sd
                    .worklog()
                    .reverse(state.worklog.committed_bytes, 0)
                    .map_err(|e| ctx.error(area.display(), e))?;
                let mut seq = state.worklog.committed_seq;
                while let Some((_, entry)) = rows
                    .next_json::<WorklogEntry>()
                    .map_err(|e| ctx.unsupported(area.display(), e))?
                {
                    if seq != entry.seq || seq == 0 {
                        return Err(ctx.unsupported(area.display(), "worklog sequence mismatch"));
                    }
                    seq -= 1;
                }
                if seq != 0 {
                    return Err(
                        ctx.unsupported(area.display(), "committed worklog entries missing")
                    );
                }
            }
            if len < state.worklog.committed_bytes {
                return Err(ctx.error(
                    area.display(),
                    "worklog truncated before committed boundary",
                ));
            }
            runs.extend(stamped_runs(ctx, &sd, &state)?);
        }
    }
    for (target, record) in runs {
        let staged = ctx.copy_path();
        let bytes = serde_json::to_vec_pretty(&record).map_err(|e| ctx.error(target.display(), e))?;
        fs::write(&staged, bytes).map_err(|e| ctx.error(staged.display(), e))?;
        ctx.changes.push(Change { target, staged: Some(staged), permissions_from: None });
    }
    Ok(())
}
