//! The Agent records control-panel keeps in system-config beside each Agent's spec.
use super::config::{decode, rewrite, text, without_baseline};
use super::{files, Context, Failure};
use buckyos_api::pikg::{sign_app_doc_jwt, verify_app_doc_jwt};
use buckyos_api::{
    agent_install_record_key, AgentExecutorRecord, AgentId, AgentNameReservation, AgentProfile,
    AgentSettings, AgentSlot, AgentSpec, AgentTemplateRecord, AppId, MainAgentChoice,
};

pub(super) fn agents(ctx: &mut Context) -> Result<(), Failure> {
    let mut rewrites = Vec::new();
    for (k, v) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(k) else {
            continue;
        };
        let parts: Vec<_> = key.split('/').collect();
        match parts.as_slice() {
            ["users", owner, "agents", agent, leaf @ ("settings" | "profile" | "key")] => {
                let agent_id = AgentId::parse(agent)
                    .ok()
                    .filter(|_| files::component(owner))
                    .ok_or_else(|| ctx.unsupported(key, "invalid agent identity in registered path"))?;
                match *leaf {
                    "settings" => AgentSettings::decode(text(ctx, key, v)?)
                        .and_then(|settings| settings.validate_runtimes())
                        .map_err(|e| ctx.unsupported(key, e))?,
                    "profile" => drop(decode::<AgentProfile>(ctx, key, v)?),
                    _ => {
                        let spec_key = format!("users/{owner}/agents/{agent}/spec");
                        let spec = ctx
                            .snapshot
                            .get(spec_key.as_bytes())
                            .map(|spec| decode::<AgentSpec>(ctx, &spec_key, spec))
                            .transpose()?;
                        agent_key(ctx, key, &agent_id, spec.as_ref(), text(ctx, key, v)?)?;
                    }
                }
            }
            ["users", owner, "main_agent"] => {
                let choice: MainAgentChoice = decode(ctx, key, v)?;
                if !files::component(owner) || AgentId::parse(&choice.agent_id).is_err() {
                    return Err(ctx.unsupported(key, "invalid main Agent"));
                }
            }
            ["users", owner, "agent_templates", app] => {
                let record: AgentTemplateRecord = decode(ctx, key, v)?;
                if !files::component(owner)
                    || AppId::from_app_did(&record.app_did).map_or(true, |id| id.as_str() != *app)
                {
                    return Err(ctx.unsupported(key, "template record of another App"));
                }
            }
            ["services", "control_panel", "agent_names", agent] => {
                let reservation: AgentNameReservation = decode(ctx, key, v)?;
                held(ctx, key, &reservation.owner_user_id, agent)?;
            }
            ["services", "control_panel", "agent_executors", id] => {
                let (record, rewritten) =
                    without_baseline::<AgentExecutorRecord>(ctx, key, v, &["/device/profiles/*"])?;
                rewrites.extend(rewritten.map(|value| (key.to_owned(), value)));
                if id.len() != 36
                    || uuid::Uuid::parse_str(id).is_err()
                    || record.device.executor_id != *id
                    || !files::component(&record.device.owner_user_id)
                {
                    return Err(ctx.unsupported(key, "record of another executor"));
                }
            }
            ["system", "agent_slot"] => {
                let slot: AgentSlot = decode(ctx, key, v)?;
                held(ctx, key, &slot.owner_user_id, &slot.agent_id)?;
            }
            _ => continue,
        }
    }
    for (key, value) in rewrites {
        rewrite(ctx, &key, value)?;
    }
    Ok(())
}

/// A name reservation or the run slot names an Agent whose install record is there: control-panel
/// writes and removes them with the install record in one transaction (the spec comes later and
/// goes earlier).
fn held(ctx: &Context, key: &str, owner: &str, agent: &str) -> Result<(), Failure> {
    let agent_id = AgentId::parse(agent)
        .ok()
        .filter(|_| files::component(owner))
        .ok_or_else(|| ctx.unsupported(key, "invalid agent identity"))?;
    if !ctx
        .snapshot
        .contains_key(agent_install_record_key(owner, &agent_id).as_bytes())
    {
        return Err(ctx.unsupported(key, format!("held for {agent_id}, which {owner} does not have")));
    }
    Ok(())
}

/// The Agent's private key, read the way control-panel signs with it: an Ed25519 PKCS#8 PEM whose
/// public key is the one the AgentDocument names.
fn agent_key(
    ctx: &Context,
    key: &str,
    agent_id: &AgentId,
    spec: Option<&AgentSpec>,
    pem: &str,
) -> Result<(), Failure> {
    let signer = agent_id.agent_did().to_string();
    let public_key = sign_app_doc_jwt(&serde_json::json!({}), &signer, pem)
        .and_then(|jwt| verify_app_doc_jwt(&jwt))
        .map_err(|_| ctx.unsupported(key, "not an Ed25519 PKCS#8 private key"))?
        .1
        .public_key;
    if let Some(spec) = spec {
        let named = spec
            .agent_doc
            .get_default_key()
            .and_then(|jwk| name_lib::get_x_from_jwk(&jwk).ok());
        if named.as_deref() != Some(public_key.as_str()) {
            return Err(ctx.unsupported(key, "not the key the AgentDocument names"));
        }
    }
    Ok(())
}
