use super::*;
use buckyos_kit::buckyos_get_unix_timestamp as now;

fn task(config: &AppServiceInstanceConfig, plan: &AppUpgradePlan) -> Task {
    let status = AppUpgradeStatus {
        task_id: config.deployment.task_id.clone(),
        phase: "preparing".into(),
        mode: plan
            .declaration
            .as_ref()
            .map_or(AppUpgradeMode::Offline, |d| d.mode),
        reason: plan.reason.clone(),
        previous_deployment: plan.previous_deployment.clone(),
        inherited_task: plan.inherited_task.clone(),
        target_deployment: config.deployment.clone(),
        active_deployment: plan.previous_deployment.clone(),
        target_version: plan.target_version.clone(),
        active_version: plan.previous_version.clone(),
        sources: vec![],
        targets: vec![],
        reused: vec![],
        progress: Value::Null,
        error: None,
        retained_bytes: 0,
    };
    Task {
        plan: plan.clone(),
        status,
    }
}

fn activate(cat: &mut Catalog, root: &Path) -> Checked<()> {
    let mut t = cat.pending.take().ok_or(STALE)?;
    if t.status.phase != "preparing" {
        return Err(STALE);
    }
    if t.status.mode == AppUpgradeMode::Offline && !t.status.sources.is_empty() {
        return Err("sources_still_required");
    }
    for c in t.status.targets.iter().chain(&t.status.sources) {
        require(&cat.entry(c)?.path(root, &cat.id)?, c.version)?;
        cat.copies.get_mut(&c.copy_id).ok_or(INVALID)?.initialized = true;
    }
    t.status.phase = "serving".into();
    t.status.active_deployment = Some(t.status.target_deployment.clone());
    t.status.active_version = Some(t.status.target_version.clone());
    cat.active = Some(t);
    cat.mark_retired(now());
    Ok(())
}

fn fail(cat: &mut Catalog, deployment: &DeploymentIdentity, error: &str) -> Checked<()> {
    let t = cat
        .pending
        .as_mut()
        .filter(|t| &t.status.target_deployment == deployment)
        .ok_or(STALE)?;
    if t.status.phase == "failed" {
        return if t.status.error.as_deref() == Some(error) {
            Ok(())
        } else {
            Err(STALE)
        };
    }
    t.status.phase = "failed".into();
    t.status.error = Some(error.to_string());
    cat.mark_retired(now());
    Ok(())
}

pub fn cancel_app_upgrade(root: &Path, deployment: &DeploymentIdentity) -> Result<(), String> {
    Ok(change(root, &deployment.app_instance_id, false, |cat| {
        fail(cat, deployment, "canceled")
    })?)
}

fn allocate(
    cat: &mut Catalog,
    root: &Path,
    config: &AppServiceInstanceConfig,
    mut next: Task,
) -> Checked<()> {
    let configs = &config.node_execution_spec.service_spec_config.rdb_instances;
    let id = &cat.id;
    let mut required = 0u64;
    if next.plan.schema_version != 1
        || next
            .plan
            .previous_deployment
            .as_ref()
            .is_some_and(|d| d.app_instance_id != *id)
        || cat.active.as_ref().is_some_and(|t| {
            Some(&t.status.target_deployment) != next.plan.previous_deployment.as_ref()
        })
    {
        return Err(STALE);
    }
    if let Some(decl) = &next.plan.declaration {
        decl.validate_configs(configs).map_err(|_| STALE)?;
    }
    let mut resources = HashSet::new();
    let inherited = cat.active.as_ref().map(|t| &t.status);
    if let Some(previous) = inherited.filter(|s| !s.sources.is_empty()) {
        let handover = next.status.inherited_task.as_mut().ok_or(STALE)?;
        if handover.task_id != previous.task_id {
            return Err(STALE);
        }
        handover.progress = previous.progress.clone();
    } else if next.status.inherited_task.is_some() {
        return Err(STALE);
    }
    for r in &next.plan.resources {
        if !resources.insert(&r.name) || r.partition != U {
            return Err(STALE);
        }
        let declared = resolve_app_rdb(
            root,
            id.app_id().as_str(),
            id.owner_user_id(),
            configs,
            &r.name,
            Some(U),
        )?;
        if declared.version != r.target {
            return Err(STALE);
        }
        let prior = inherited.and_then(|s| s.targets.iter().find(|c| c.name == r.name));
        if prior.is_some() && prior != r.current.as_ref() {
            return Err(STALE);
        }
        if prior.is_none() {
            if let Some(c) = &r.current {
                let entry = Entry::new(c.clone(), Some(r.legacy_connection.clone().ok_or(STALE)?));
                let path = entry.path(root, id)?;
                if path != declared.path && probe(&declared.path)?.is_some() {
                    return Err("instance_path_conflict");
                }
                cat.copies.insert(c.copy_id.clone(), entry);
            } else {
                let template = r.legacy_connection.clone().ok_or(STALE)?;
                let expected = legacy_copy(id, &r.name, r.target, &template);
                let original = Entry::new(expected, Some(template)).path(root, id)?;
                if probe(&original)?.is_some()
                    || original != declared.path && probe(&declared.path)?.is_some()
                {
                    return Err(STALE);
                }
            }
        }
        let reuse = r.current.as_ref().filter(|c| c.version == r.target);
        let mut expected = vec![];
        if let Some(c) = &r.current {
            if c.name != r.name {
                return Err(STALE);
            }
            let path = cat.copies.get(&c.copy_id).ok_or(MISSING)?.path(root, id)?;
            require(&path, c.version)?;
            if reuse.is_none() {
                expected.push(c.clone());
            }
        }
        if let Some(s) = inherited {
            expected.extend(s.sources.iter().filter(|c| c.name == r.name).cloned());
        }
        if expected != r.sources {
            return Err(STALE);
        }
        let mut steps = vec![];
        let mut seen_steps = HashSet::new();
        let mut bytes = 0u64;
        for c in &r.sources {
            let rule = next
                .plan
                .declaration
                .as_ref()
                .and_then(|d| d.resources.iter().find(|item| item.name == r.name))
                .ok_or(STALE)?;
            for step in rule.route(c.version)? {
                if seen_steps.insert(step.from) {
                    steps.push(step);
                }
            }
            let path = cat.copies.get(&c.copy_id).ok_or(MISSING)?.path(root, id)?;
            require(&path, c.version)?;
            bytes = bytes.saturating_add(footprint(&path)?);
        }
        if steps != r.steps {
            return Err(STALE);
        }
        next.status.sources.extend(r.sources.clone());
        let target = if let Some(c) = reuse {
            next.status.reused.push(c.copy_id.clone());
            c.clone()
        } else {
            required = required.saturating_add(estimate(bytes));
            let c = AppRdbCopy {
                name: r.name.clone(),
                version: r.target,
                partition: U,
                copy_id: hex::encode(rand::random::<[u8; 32]>()),
            };
            let entry = Entry::new(c.clone(), None);
            if entry.path(root, id)?.try_exists().map_err(|_| INVALID)?
                || cat.copies.contains_key(&c.copy_id)
            {
                return Err("instance_path_conflict");
            }
            cat.copies.insert(c.copy_id.clone(), entry);
            c
        };
        next.status.targets.push(target);
    }
    if inherited.is_some_and(|s| s.targets.iter().any(|c| !resources.contains(&c.name)))
        || configs
            .iter()
            .any(|(n, c)| c.partitions.contains(&U) && !resources.contains(n))
    {
        return Err(STALE);
    }
    check_space(root, id, required)?;
    let immediate = next.plan.declaration.is_none();
    cat.pending = Some(next);
    cat.mark_retired(now());
    if immediate {
        activate(cat, root)?;
    }
    Ok(())
}

pub fn begin_app_upgrade(root: &Path, config: &AppServiceInstanceConfig) -> Checked<()> {
    let spec = &config.node_execution_spec;
    let id = &spec.app_instance_id;
    if id != &config.deployment.app_instance_id {
        return Err(DENIED);
    }
    let Some(plan) = &spec.service_spec_config.rdb_upgrade else {
        if let Some(cat) = read(root, id)? {
            authorized(&cat, config)?;
            cat.verify_dependencies(root)?;
        }
        return Ok(());
    };
    change(root, id, true, |cat| {
        cat.collect(root, now())?;
        cat.verify_dependencies(root)?;
        if let Some(t) = cat.pending.as_mut() {
            if t.status.target_deployment == config.deployment {
                if t.status.phase == "failed" || t.plan != *plan {
                    return Err(STALE);
                }
                t.status.reason = "resume".into();
                return Ok(());
            }
            if t.status.phase == "preparing" {
                return Err(STALE);
            }
        }
        if let Some(t) = cat
            .active
            .as_mut()
            .filter(|t| t.status.target_deployment == config.deployment)
        {
            if t.plan != *plan {
                return Err(STALE);
            }
            t.status.reason = if t.status.sources.is_empty() {
                "start"
            } else {
                "resume"
            }
            .into();
            return Ok(());
        }
        allocate(cat, root, config, task(config, plan))
    })
}

fn authorized<'a>(
    cat: &'a Catalog,
    config: &AppServiceInstanceConfig,
) -> Checked<Option<&'a Task>> {
    let candidate = cat
        .pending
        .as_ref()
        .filter(|t| t.status.phase == "preparing");
    if let Some(t) = candidate.or(cat.active.as_ref()) {
        if t.status.target_deployment != config.deployment
            || config
                .node_execution_spec
                .service_spec_config
                .rdb_upgrade
                .as_ref()
                != Some(&t.plan)
        {
            return Err(STALE);
        }
        return Ok(Some(t));
    }
    if cat.pending.as_ref().is_some_and(|t| {
        t.status.phase == "failed"
            && t.status.previous_deployment.as_ref() == Some(&config.deployment)
    }) {
        return Ok(None);
    }
    Err(STALE)
}

pub fn app_upgrade_rdb(
    root: &Path,
    config: &AppServiceInstanceConfig,
    name: &str,
    partition: Option<RdbPartition>,
    copy_id: Option<&str>,
    task_id: Option<&str>,
) -> Checked<(AppRdbInstance, bool)> {
    app_upgrade_grant(root, config, name, partition, copy_id, task_id, true)
}

pub fn app_upgrade_grant(
    root: &Path,
    config: &AppServiceInstanceConfig,
    name: &str,
    partition: Option<RdbPartition>,
    copy_id: Option<&str>,
    task_id: Option<&str>,
    opening: bool,
) -> Checked<(AppRdbInstance, bool)> {
    let spec = &config.node_execution_spec;
    let id = &spec.app_instance_id;
    let mut instance = resolve_app_rdb(
        root,
        id.app_id().as_str(),
        id.owner_user_id(),
        &spec.service_spec_config.rdb_instances,
        name,
        partition,
    )?;
    let cat = read(root, id)?;
    let task = cat
        .as_ref()
        .map(|c| authorized(c, config))
        .transpose()?
        .flatten();
    let Some(t) = task else {
        if task_id.is_some() || copy_id.is_some() || spec.service_spec_config.rdb_upgrade.is_some()
        {
            return Err(DENIED);
        }
        return Ok((instance, false));
    };
    let s = &t.status;
    let preparing = s.phase == "preparing";
    let (copy, readonly) = match (copy_id, task_id) {
        (None, None) if !preparing => {
            if instance.partition != U {
                return Ok((instance, false));
            }
            (
                s.targets.iter().find(|c| c.name == name).ok_or(DENIED)?,
                false,
            )
        }
        (Some(key), Some(task)) if task == s.task_id && t.plan.declaration.is_some() => {
            if let Some(c) = s.targets.iter().find(|c| c.copy_id == key) {
                (c, preparing && s.reused.contains(&c.copy_id))
            } else {
                (
                    s.sources.iter().find(|c| c.copy_id == key).ok_or(DENIED)?,
                    true,
                )
            }
        }
        _ => return Err(DENIED),
    };
    if copy.name != name || copy.partition != instance.partition {
        return Err(DENIED);
    }
    instance.path = cat.as_ref().ok_or(STALE)?.entry(copy)?.path(root, id)?;
    instance.version = copy.version;
    if !preparing || readonly || cat.as_ref().ok_or(STALE)?.entry(copy)?.initialized {
        if opening {
            require(&instance.path, copy.version)?;
        }
        instance.schema = None;
    }
    Ok((instance, readonly))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Mutation {
    task_id: String,
    copy_ids: Option<Vec<String>>,
    progress: Option<Value>,
    error: Option<String>,
}

pub fn app_upgrade_call(
    root: &Path,
    config: &AppServiceInstanceConfig,
    method: &str,
    params: Value,
) -> Checked<Value> {
    let id = &config.node_execution_spec.app_instance_id;
    let Some(plan) = config
        .node_execution_spec
        .service_spec_config
        .rdb_upgrade
        .as_ref()
        .filter(|p| p.declaration.is_some())
    else {
        return if method == "upgrade.status" {
            Ok(Value::Null)
        } else {
            Err(DENIED)
        };
    };
    if method == "upgrade.status" {
        let cat = read(root, id)?.ok_or(STALE)?;
        let t = authorized(&cat, config)?.ok_or(STALE)?;
        let mut s = t.status.clone();
        s.retained_bytes = cat.status(root)?.retained_bytes;
        return Ok(json!(s));
    }
    let args: Mutation = serde_json::from_value(params).map_err(|_| "invalid_request")?;
    if args.task_id != config.deployment.task_id {
        return Err(STALE);
    }
    change(root, id, false, |cat| {
        let t = authorized(cat, config)?.ok_or(STALE)?;
        if &t.plan != plan {
            return Err(STALE);
        }
        let preparing = t.status.phase == "preparing";
        let t = if preparing {
            cat.pending.as_mut()
        } else {
            cat.active.as_mut()
        }
        .ok_or(STALE)?;
        match method {
            "upgrade.ready" => {
                if preparing {
                    activate(cat, root)?;
                }
            }
            "upgrade.fail" => {
                let msg = args
                    .error
                    .filter(|s| !s.trim().is_empty() && s.len() <= 1024)
                    .ok_or("invalid_request")?;
                fail(
                    cat,
                    &config.deployment,
                    if msg == "canceled" {
                        "app: canceled"
                    } else {
                        &msg
                    },
                )?;
                return Ok(json!(cat.pending.as_ref().unwrap().status));
            }
            "upgrade.progress" => {
                let v = args.progress.ok_or("invalid_request")?;
                if v.to_string().len() > 8192 {
                    return Err("resource_limit");
                }
                t.status.progress = v;
            }
            "upgrade.release" => {
                let ids = args.copy_ids.ok_or("invalid_request")?;
                if ids.iter().any(|key| {
                    !plan
                        .resources
                        .iter()
                        .flat_map(|r| &r.sources)
                        .any(|c| &c.copy_id == key)
                }) {
                    return Err(DENIED);
                }
                t.status.sources.retain(|c| !ids.contains(&c.copy_id));
                cat.mark_retired(now());
            }
            _ => return Err("invalid_request"),
        }
        let mut s = authorized(cat, config)?.ok_or(STALE)?.status.clone();
        s.retained_bytes = cat.status(root)?.retained_bytes;
        Ok(json!(s))
    })
}

pub fn fail_app_upgrade(
    root: &Path,
    config: &AppServiceInstanceConfig,
    error: &str,
) -> Checked<()> {
    let Some(plan) = &config.node_execution_spec.service_spec_config.rdb_upgrade else {
        return Ok(());
    };
    let id = &config.node_execution_spec.app_instance_id;
    change(root, id, true, |cat| {
        if let Some(active) = &cat.active {
            if active.status.target_deployment == config.deployment {
                return Ok(());
            }
            if Some(&active.status.target_deployment) != plan.previous_deployment.as_ref() {
                return Err(STALE);
            }
        }
        if let Some(t) = &cat.pending {
            if t.status.target_deployment == config.deployment {
                if t.status.phase == "failed" {
                    return Ok(());
                }
                return fail(cat, &config.deployment, error);
            }
            if t.status.phase == "preparing" {
                return Err(STALE);
            }
        }
        let mut failed = task(config, plan);
        failed.status.phase = "failed".into();
        failed.status.error = Some(error.chars().take(1024).collect());
        for r in &plan.resources {
            if let (Some(c), Some(template)) = (&r.current, &r.legacy_connection) {
                cat.copies
                    .entry(c.copy_id.clone())
                    .or_insert_with(|| Entry::new(c.clone(), Some(template.clone())));
            }
        }
        cat.pending = Some(failed);
        cat.mark_retired(now());
        Ok(())
    })
}

pub fn record_app_upgrade_open(
    root: &Path,
    config: &AppServiceInstanceConfig,
    copy_id: &str,
) -> Checked<()> {
    let id = &config.node_execution_spec.app_instance_id;
    let mark = |cat: &Catalog| -> Checked<bool> {
        let task = authorized(cat, config)?.ok_or(STALE)?;
        let copy = task
            .status
            .targets
            .iter()
            .find(|c| c.copy_id == copy_id)
            .ok_or(DENIED)?;
        Ok(!cat.entry(copy)?.initialized)
    };
    if !mark(&read(root, id)?.ok_or(STALE)?)? {
        return Ok(());
    }
    change(root, id, false, |cat| {
        if mark(cat)? {
            let entry = cat.copies.get_mut(copy_id).ok_or(INVALID)?;
            require(&entry.path(root, id)?, entry.copy.version)?;
            entry.initialized = true;
        }
        Ok(())
    })
}

pub fn collect_app_upgrade_copies(root: &Path, config: &AppServiceInstanceConfig) -> Checked<()> {
    let id = &config.node_execution_spec.app_instance_id;
    let Some(cat) = read(root, id)? else {
        return Ok(());
    };
    let time = now();
    if !cat
        .copies
        .values()
        .any(|e| e.retain_until.is_some_and(|t| t <= time))
    {
        return Ok(());
    }
    change(root, id, false, |cat| {
        authorized(cat, config)?;
        cat.collect(root, time)
    })
}
