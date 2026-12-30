use klog::auth::{KLogAccess, KLogSigner};
use klog::providers::KLogRequestClient;
use klog::recovery::{KLogRecoveryReport, RECOVERY_PATH};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const USAGE: &str = "klog_daemon admin --config FILE status\n\
klog_daemon admin --config FILE resume-membership [--apply --expected-membership V]\n\
klog_daemon admin --config FILE promote --node-id N [--apply --expected-membership V]\n\
klog_daemon admin --config FILE replace --old-node-id N --new-node-id N [--apply --expected-membership V]\n\
klog_daemon admin --config FILE remove-learner --node-id N [--apply --expected-membership V]\n\
Without --apply, membership commands only print a plan. Use status after an uncertain result.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdminConfig {
    endpoint: String,
    node_id: u64,
    cluster_id: String,
    bootstrap_node_id: u64,
    local_did: String,
    private_key_file: PathBuf,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "operation", rename_all = "snake_case")]
enum Operation {
    Status,
    ResumeMembership,
    Promote { node_id: u64 },
    Replace { old_node_id: u64, new_node_id: u64 },
    RemoveLearner { node_id: u64 },
}

struct Arguments {
    config: PathBuf,
    operation: Operation,
    apply: bool,
    expected: Option<u64>,
}

impl Arguments {
    fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut values = BTreeMap::new();
        let mut apply = false;
        let mut command = None;
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--apply" {
                if apply {
                    return Err("Duplicate --apply".into());
                }
                apply = true;
            } else if arg.starts_with("--") {
                let value = args
                    .next()
                    .ok_or_else(|| format!("Missing value for {arg}"))?;
                if value.starts_with("--") || values.insert(arg.clone(), value).is_some() {
                    return Err(format!("Invalid or duplicate option {arg}"));
                }
            } else if command.replace(arg).is_some() {
                return Err(USAGE.into());
            }
        }
        let config = values
            .remove("--config")
            .ok_or("--config is required")?
            .into();
        let number = |values: &mut BTreeMap<String, String>, key: &str| -> Result<u64, String> {
            values
                .remove(key)
                .ok_or_else(|| format!("{key} is required"))?
                .parse()
                .map_err(|_| format!("Invalid {key}"))
        };
        let expected = if values.contains_key("--expected-membership") {
            Some(number(&mut values, "--expected-membership")?)
        } else {
            None
        };
        let operation = match command.as_deref() {
            Some("status") => Operation::Status,
            Some("resume-membership") => Operation::ResumeMembership,
            Some("promote") => Operation::Promote {
                node_id: number(&mut values, "--node-id")?,
            },
            Some("replace") => Operation::Replace {
                old_node_id: number(&mut values, "--old-node-id")?,
                new_node_id: number(&mut values, "--new-node-id")?,
            },
            Some("remove-learner") => Operation::RemoveLearner {
                node_id: number(&mut values, "--node-id")?,
            },
            _ => return Err(USAGE.into()),
        };
        if !values.is_empty() {
            return Err(format!(
                "Unexpected options: {:?}",
                values.keys().collect::<Vec<_>>()
            ));
        }
        if (operation == Operation::Status && (apply || expected.is_some()))
            || (apply && expected.is_none())
        {
            return Err("--apply requires --expected-membership; status accepts neither".into());
        }
        Ok(Self {
            config,
            operation,
            apply,
            expected,
        })
    }
}

#[derive(Debug, Serialize)]
struct MembershipPlan {
    cluster_id: String,
    recipient_node_id: u64,
    expected_membership: u64,
    operation: Operation,
    voter_groups_before: Vec<BTreeSet<u64>>,
    required_quorums_before: Vec<usize>,
    voters_before: BTreeSet<u64>,
    voters_after: BTreeSet<u64>,
    quorum_before: usize,
    quorum_after: usize,
    retained_as_learner: Option<u64>,
    retained_as_learners: BTreeSet<u64>,
    replication: Option<BTreeMap<u64, Option<u64>>>,
    required_applied_index: Option<u64>,
}

fn plan(
    report: &KLogRecoveryReport,
    operation: Operation,
    expected: Option<u64>,
) -> Result<MembershipPlan, String> {
    let resume = operation == Operation::ResumeMembership;
    let applied = report
        .health
        .last_applied
        .map(|id| id.index)
        .zip(report.membership_version)
        .is_some_and(|(applied, member)| applied >= member);
    if !report.leader_quorum_confirmed
        || !applied
        || (resume && (report.membership_stable || report.voter_groups.len() != 2))
        || (!resume && (!report.membership_stable || report.voter_groups.len() != 1))
    {
        return Err("Membership operation requires confirmed quorum on the current leader and an applied configuration; resume-membership requires joint groups, other operations require stable membership".into());
    }
    let version = report
        .membership_version
        .ok_or("Missing membership version")?;
    if expected.is_some_and(|expected| expected != version) {
        return Err(format!(
            "Stale membership version: expected={expected:?}, current={version}; review a new plan"
        ));
    }
    let before = report.voter_groups[0].clone();
    let mut after = before.clone();
    let mut retained = None;
    let require_learner = |id| {
        if !report.learners.contains(&id) || !report.nodes.contains_key(&id) {
            Err(format!(
                "Node {id} must already be a learner; run status to reconcile a previous operation"
            ))
        } else {
            Ok(())
        }
    };
    match operation {
        Operation::ResumeMembership => {
            after = report.voter_groups[1].clone();
        }
        Operation::Promote { node_id } => {
            require_learner(node_id)?;
            after.insert(node_id);
        }
        Operation::Replace {
            old_node_id,
            new_node_id,
        } => {
            require_learner(new_node_id)?;
            if !after.remove(&old_node_id) {
                return Err(format!("Old node {old_node_id} is not a voter"));
            }
            after.insert(new_node_id);
            retained = Some(old_node_id);
        }
        Operation::RemoveLearner { node_id } => require_learner(node_id)?,
        Operation::Status => return Err("Status does not change membership".into()),
    }
    Ok(MembershipPlan {
        cluster_id: report.cluster_id.clone(),
        recipient_node_id: report.health.node_id,
        expected_membership: version,
        operation,
        quorum_before: before.len() / 2 + 1,
        quorum_after: after.len() / 2 + 1,
        voter_groups_before: report.voter_groups.clone(),
        required_quorums_before: report.required_quorums.clone(),
        retained_as_learners: before.difference(&after).copied().collect(),
        voters_before: before,
        voters_after: after,
        retained_as_learner: retained,
        replication: report.health.replication.clone(),
        required_applied_index: report.health.last_applied.map(|id| id.index),
    })
}

fn endpoint(config: &AdminConfig) -> Result<reqwest::Url, String> {
    let url =
        reqwest::Url::parse(&config.endpoint).map_err(|e| format!("Invalid endpoint: {e}"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err(
            "Endpoint must be an HTTP(S) origin without credentials, path, query or fragment"
                .into(),
        );
    }
    Ok(url)
}

async fn response_text(
    mut response: reqwest::Response,
) -> Result<(reqwest::StatusCode, String), String> {
    let status = response.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len().saturating_add(chunk.len()) > 1024 * 1024 {
            return Err("Admin response exceeds 1 MiB".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((status, String::from_utf8(bytes).map_err(|e| e.to_string())?))
}

pub async fn run(args: Vec<String>) -> Result<serde_json::Value, String> {
    let args = Arguments::parse(args)?;
    let config: AdminConfig = toml::from_str(
        &std::fs::read_to_string(&args.config).map_err(|e| format!("Read admin config: {e}"))?,
    )
    .map_err(|e| format!("Parse admin config: {e}"))?;
    let base = endpoint(&config)?;
    let key_path = if config.private_key_file.is_absolute() {
        config.private_key_file.clone()
    } else {
        args.config
            .parent()
            .unwrap_or(Path::new("."))
            .join(&config.private_key_file)
    };
    let pem = std::fs::read(key_path).map_err(|e| format!("Read operator key: {e}"))?;
    let signer = KLogSigner::from_pem(
        config.local_did,
        &pem,
        &config.cluster_id,
        config.bootstrap_node_id,
    )?;
    let client = KLogRequestClient::default()
        .with_signer(signer.clone())
        .with_timeout(Duration::from_secs(8));
    let response = client
        .send(
            client.get(base.join(RECOVERY_PATH).map_err(|e| e.to_string())?),
            Some(config.node_id),
            KLogAccess::Admin,
        )
        .await
        .map_err(|e| e.to_string())?;
    let (status, body) = response_text(response).await?;
    if !status.is_success() {
        return Err(format!("Recovery diagnosis failed: HTTP {status}: {body}"));
    }
    let report: KLogRecoveryReport =
        serde_json::from_str(&body).map_err(|e| format!("Invalid recovery report: {e}"))?;
    if report.cluster_id != config.cluster_id
        || report.bootstrap_node_id != config.bootstrap_node_id
        || report.health.node_id != config.node_id
    {
        return Err("Recovery response identity mismatch".into());
    }
    if args.operation == Operation::Status {
        return serde_json::to_value(report).map_err(|e| e.to_string());
    }
    let plan = plan(&report, args.operation, args.expected)?;
    if !args.apply {
        return Ok(
            serde_json::json!({"outcome": "plan_only", "actor": signer.did(), "endpoint": base.as_str(), "plan": plan}),
        );
    }
    let (path, mut query) = match plan.operation {
        Operation::RemoveLearner { node_id } => (
            "/klog/admin/remove-learner",
            vec![("node_id", node_id.to_string())],
        ),
        _ => (
            "/klog/admin/change-membership",
            vec![
                (
                    "voters",
                    plan.voters_after
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                ("retain", "true".into()),
            ],
        ),
    };
    query.push(("expected_membership", plan.expected_membership.to_string()));
    let response = client
        .send(
            client
                .post(base.join(path).map_err(|e| e.to_string())?)
                .query(&query),
            Some(config.node_id),
            KLogAccess::Admin,
        )
        .await
        .map_err(|e| {
            format!("Membership outcome unknown; run status before another command: {e}")
        })?;
    let (status, reply) = response_text(response).await.map_err(|e| {
        format!("Membership outcome unknown; run status before another command: {e}")
    })?;
    if !status.is_success() {
        return Err(format!(
            "Membership change not confirmed; run status and review a new plan: HTTP {status}: {reply}"
        ));
    }
    Ok(
        serde_json::json!({"outcome": "committed", "actor": signer.did(), "endpoint": base.as_str(), "plan": plan, "reply": reply}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutations_require_explicit_version_and_reject_ambiguous_arguments() {
        let parse = |s: &str| Arguments::parse(s.split_whitespace().map(str::to_owned).collect());
        assert!(parse("--config x replace --old-node-id 1 --new-node-id 4").is_ok());
        assert!(parse("--config x resume-membership").is_ok());
        assert!(parse("--config x resume-membership --apply --expected-membership 10").is_ok());
        assert!(parse("--config x resume-membership --apply").is_err());
        assert!(parse("--config x resume-membership --node-id 2").is_err());
        assert!(parse("--config x replace --old-node-id 1 --new-node-id 4 --apply").is_err());
        assert!(parse("--config x promote --node-id 2 --apply --expected-membership 0").is_ok());
        for invalid in [
            "--config x status --apply",
            "--config x status --force yes",
            "--config x promote --node-id 2 --node-id 3",
            "--config x status --config y",
            "--config x status --expected-membership 1",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }
}
