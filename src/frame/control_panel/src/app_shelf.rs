//! L2 (Q16): the administrator's own shelf. Publishing stores a staged `.pikg` byte for byte in the
//! Zone's Repo (`store`, origin `local`, the publisher recorded as `published_by`); unpublishing is
//! the Repo's `unpin`. Installed copies are not affected either way. Every package type is accepted.
//!
//! Publishing also publishes the App DID when it is a child name of this Zone (`app_did_publication`):
//! other Zones then resolve it to this AppDoc and can check who published a package they were handed.
//! A package already on the shelf is published again the same way (a DID that did not go out is
//! retried). Unpublishing leaves the App DID as it is. Offering the content to other Zones
//! (`announce`, `serve`) is not part of this round.

use crate::app_install_frontdoor::{require_package_actor, PackageActor, PackageChange};
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use buckyos_api::{
    get_buckyos_api_runtime, AppDidPublication, AppId, AppShelfEntry, AppType, PikgStagingPurpose, RepoClient,
    RepoListFilter, RepoRecord, REPO_META_PUBLISHED_BY, REPO_ORIGIN_LOCAL, REPO_STATUS_PINNED,
    SHELF_META_APP_ID, SHELF_META_PIKG_DIGEST, SHELF_META_RISK_LEVEL, SHELF_META_SHOW_NAME,
    SHELF_META_SIGNER,
};
use ndn_lib::{load_named_obj_and_verify, FileObject, NamedObject};
use serde_json::{json, Value};

fn reason(error: impl std::fmt::Display) -> RPCErrors {
    RPCErrors::ReasonError(error.to_string())
}

/// Putting a package on the shelf or taking it off is a package change (rule A): a Zone administrator in a
/// Control Panel session through sudo, the CLI, or an administrator's Agent when the package is not high risk;
/// listing is open to the same actors without sudo.
fn require_shelf_actor(principal: &RpcAuthPrincipal, change: PackageChange) -> Result<PackageActor, RPCErrors> {
    require_package_actor(principal, change)
}

fn meta_str<'a>(meta: &'a Value, key: &str) -> Option<&'a str> {
    meta.get(key).and_then(Value::as_str)
}

fn shelf_digest(digest: &str) -> String {
    crate::ext_tools_mgr::normalize_digest(digest)
}

/// The shelf's view of a Repo record: a pinned local PIKG (its meta names an AppDoc).
pub(crate) fn shelf_entry(record: &RepoRecord) -> Option<AppShelfEntry> {
    if record.status != REPO_STATUS_PINNED || record.origin != REPO_ORIGIN_LOCAL {
        return None;
    }
    let meta = &record.meta;
    let app_doc_object_id = meta_str(meta, "app_doc_id")?.to_string();
    let app_type = meta_str(meta, "app_type")?.to_string();
    let content_name = record.content_name.clone().unwrap_or_default();
    let app_id = meta_str(meta, SHELF_META_APP_ID)
        .map(str::to_string)
        .unwrap_or_else(|| content_name.trim_end_matches(".pikg").to_string());
    Some(AppShelfEntry {
        name: meta_str(meta, SHELF_META_SHOW_NAME)
            .map(str::to_string)
            .unwrap_or_else(|| app_id.clone()),
        app_id,
        version: meta_str(meta, "version").unwrap_or_default().to_string(),
        app_type,
        size: record.content_size.unwrap_or_default(),
        published_at: record.pinned_at.unwrap_or_default(),
        published_by: meta_str(meta, REPO_META_PUBLISHED_BY).map(str::to_string),
        app_doc_object_id,
        content_id: record.content_id.clone(),
        pikg_digest: meta_str(meta, SHELF_META_PIKG_DIGEST).map(shelf_digest),
        signer_did: meta_str(meta, SHELF_META_SIGNER).map(str::to_string),
        risk_level: meta
            .get(SHELF_META_RISK_LEVEL)
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        did_current: false,
    })
}

/// Mark the entries whose AppDoc the App DID published by this Zone names (`did_current`). Names outside
/// this Zone are never published by it; a registration that cannot be read marks nothing.
async fn mark_did_current(entries: &mut [AppShelfEntry]) {
    let Ok(runtime) = get_buckyos_api_runtime() else {
        return;
    };
    let Ok(client) = runtime.get_system_config_client().await else {
        return;
    };
    let mut current: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
    for entry in entries.iter_mut() {
        let Ok(app_id) = AppId::parse(&entry.app_id) else {
            continue;
        };
        let app_did = app_id.app_did();
        if app_did.upper_did().as_ref() != Some(&runtime.zone_id) {
            continue;
        }
        if !current.contains_key(&entry.app_id) {
            let named = crate::app_did_publication::current_app_did(client.as_ref(), &app_did)
                .await
                .map_err(|error| log::warn!("read the App DID registration of {}: {error}", entry.app_id))
                .ok()
                .flatten()
                .map(|current| current.app_doc_object_id.to_string());
            current.insert(entry.app_id.clone(), named);
        }
        entry.did_current = current[&entry.app_id].as_deref() == Some(entry.app_doc_object_id.as_str());
    }
}

/// Rule 4 on the shelf: the same AppId and version is on it already. The same PIKG again is
/// satisfied; other content under that version is refused (publish a new version or unpublish).
pub(crate) fn shelf_conflict<'a>(
    entries: &'a [AppShelfEntry],
    app_id: &str,
    version: &str,
    pikg_digest: &str,
) -> Result<Option<&'a AppShelfEntry>, RPCErrors> {
    let Some(existing) = entries
        .iter()
        .find(|entry| entry.app_id == app_id && entry.version == version)
    else {
        return Ok(None);
    };
    if existing.pikg_digest.as_deref() == Some(shelf_digest(pikg_digest).as_str()) {
        return Ok(Some(existing));
    }
    Err(RPCErrors::ReasonError(format!(
        "same_version_different_content: {app_id} {version} is on the shelf with other content; publish a new version or unpublish it first"
    )))
}

async fn shelf_entries(
    repo: &RepoClient,
    publisher: Option<&str>,
) -> Result<Vec<AppShelfEntry>, RPCErrors> {
    let records = repo
        .list(Some(RepoListFilter {
            status: Some(REPO_STATUS_PINNED.to_string()),
            origin: Some(REPO_ORIGIN_LOCAL.to_string()),
            publisher: publisher.map(str::to_string),
            ..Default::default()
        }))
        .await?;
    let mut entries: Vec<AppShelfEntry> = records.iter().filter_map(shelf_entry).collect();
    entries.sort_by(|left, right| {
        right
            .published_at
            .cmp(&left.published_at)
            .then_with(|| left.app_id.cmp(&right.app_id))
    });
    Ok(entries)
}

impl ControlPanelServer {
    /// `apps.shelf.publish { staging_handle }` → `{ ok, already_published, entry, did }`; `did` is the
    /// [`AppDidPublication`]. A DID that could not be published does not undo the shelving.
    pub(crate) async fn handle_apps_shelf_publish(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let actor = require_shelf_actor(principal, PackageChange::COMMIT)?;
        let handle = Self::param_str(&req, "staging_handle")
            .or_else(|| Self::param_str(&req, "handle"))
            .ok_or_else(|| RPCErrors::ParseRequestError("staging_handle is required".to_string()))?;
        let runtime = get_buckyos_api_runtime()?;
        let (metadata, staged_id) = self
            .staging_store
            .resolve(
                &handle,
                principal.username.as_str(),
                principal.authenticated_app_id.as_str(),
                &runtime.zone_id,
                PikgStagingPurpose::Inspect,
                None,
            )
            .await?;
        let reader = self
            .staging_store
            .reader(&staged_id, &metadata.pikg_digest)
            .await?;
        let inspection = reader.inspection();
        let app_doc = inspection.app_doc.clone();
        let app_id = AppId::from_app_did(app_doc.app_did()).map_err(RPCErrors::ReasonError)?;
        let trust = buckyos_api::pikg_trust::assess_reader(&reader, metadata.source.kind, &actor.owner_user_id, actor.kind)
            .await
            .map_err(reason)?;
        require_shelf_actor(principal, PackageChange::commit(trust.risk_level))
            .map_err(|error| crate::app_install_frontdoor::with_signing_hint(error, &trust))?;
        let repo = runtime.get_repo_client().await.map_err(reason)?;
        let entries = shelf_entries(&repo, None).await?;
        if let Some(existing) = shelf_conflict(
            &entries,
            app_id.as_str(),
            &app_doc.version,
            reader.pikg_digest(),
        )? {
            let did = Self::publish_shelved_app_did(&inspection).await;
            let mut existing = existing.clone();
            existing.did_current = did.published;
            return Ok(RPCResponse::new(
                RPCResult::Success(json!({"ok": true, "already_published": true, "entry": existing, "did": did})),
                req.seq,
            ));
        }

        let store = self.staging_store.named_store().await?;
        let object = store.get_object(&staged_id).await.map_err(reason)?;
        let mut file: FileObject = load_named_obj_and_verify(&staged_id, &object).map_err(reason)?;
        file.name = format!("{app_id}.pikg");
        crate::app_installer::AppInstaller::published_pikg_meta(
            &mut file,
            &app_doc,
            &inspection.app_doc_object_id,
        );
        file.meta
            .insert(SHELF_META_APP_ID.to_string(), json!(app_id.to_string()));
        file.meta
            .insert(SHELF_META_SHOW_NAME.to_string(), json!(app_doc.show_name));
        file.meta.insert(
            SHELF_META_PIKG_DIGEST.to_string(),
            json!(shelf_digest(reader.pikg_digest())),
        );
        if let Some(signature) = &inspection.signature {
            file.meta
                .insert(SHELF_META_SIGNER.to_string(), json!(signature.signer_did));
        }
        file.meta
            .insert(SHELF_META_RISK_LEVEL.to_string(), json!(trust.risk_level));
        if app_doc.get_app_type() == AppType::ExtTools {
            let manifest = crate::ext_tools_mgr::ext_manifest_of_pikg(&reader).await?;
            crate::ext_tools_mgr::ext_tools_file_meta(&mut file, &manifest, reader.pikg_digest());
        }
        let (file_id, file_body) = file.gen_obj_id();
        store
            .put_object(&file_id, &file_body)
            .await
            .map_err(reason)?;
        let stored = repo
            .store_by(&file_id.to_string(), Some(actor.owner_user_id.as_str()))
            .await?;
        let mut entry = shelf_entries(&repo, Some(actor.owner_user_id.as_str()))
            .await?
            .into_iter()
            .find(|entry| entry.content_id == stored.to_string())
            .ok_or_else(|| reason(format!("{stored} is not on the shelf after store")))?;
        let did = Self::publish_shelved_app_did(&inspection).await;
        entry.did_current = did.published;
        log::info!(
            "{} published {} {} ({}) to the shelf as {stored}{}",
            actor.owner_user_id,
            entry.app_id,
            entry.version,
            entry.app_type,
            actor.acting_agent.as_deref().map(|agent| format!(" (by its Agent {agent})")).unwrap_or_default()
        );
        Ok(RPCResponse::new(
            RPCResult::Success(json!({"ok": true, "already_published": false, "entry": entry, "did": did})),
            req.seq,
        ))
    }

    async fn publish_shelved_app_did(inspection: &buckyos_api::pikg::PikgInspection) -> AppDidPublication {
        crate::app_did_publication::publish_app_did(
            &inspection.app_doc,
            &inspection.app_doc_value,
            &inspection.app_doc_object_id,
        )
        .await
    }

    /// `apps.shelf.list { mine?: bool = true }` → `{ entries: [AppShelfEntry] }`, newest first.
    pub(crate) async fn handle_apps_shelf_list(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let actor = require_shelf_actor(principal, PackageChange::PLAN)?;
        let mine = Self::param_bool(&req, "mine").unwrap_or(true);
        let repo = get_buckyos_api_runtime()?
            .get_repo_client()
            .await
            .map_err(reason)?;
        let mut entries = shelf_entries(&repo, mine.then_some(actor.owner_user_id.as_str())).await?;
        mark_did_current(&mut entries).await;
        Ok(RPCResponse::new(
            RPCResult::Success(json!({"mine": mine, "entries": entries})),
            req.seq,
        ))
    }

    /// `apps.shelf.unpublish { content_id } | { app_id, version }` → `{ ok, entry }`. The Repo keeps
    /// the record (collected, no content) and its proofs; installed copies keep running. The App DID
    /// is not touched: copies installed in other Zones can still check it.
    pub(crate) async fn handle_apps_shelf_unpublish(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let actor = require_shelf_actor(principal, PackageChange::COMMIT)?;
        let content_id = Self::param_str(&req, "content_id");
        let app_id = Self::param_str(&req, "app_id");
        let version = Self::param_str(&req, "version");
        if content_id.is_none() && (app_id.is_none() || version.is_none()) {
            return Err(RPCErrors::ParseRequestError(
                "content_id, or app_id and version, is required".to_string(),
            ));
        }
        let repo = get_buckyos_api_runtime()?
            .get_repo_client()
            .await
            .map_err(reason)?;
        let entry = shelf_entries(&repo, None)
            .await?
            .into_iter()
            .find(|entry| match &content_id {
                Some(content_id) => entry.content_id == *content_id,
                None => {
                    Some(&entry.app_id) == app_id.as_ref() && Some(&entry.version) == version.as_ref()
                }
            })
            .ok_or_else(|| reason("the package is not on the shelf"))?;
        require_shelf_actor(
            principal,
            PackageChange::commit(entry.risk_level.unwrap_or(buckyos_api::pikg_trust::PikgRiskLevel::High)),
        )?;
        repo.unpin(&entry.content_id, true).await?;
        log::info!(
            "{} unpublished {} {} ({}) from the shelf",
            actor.owner_user_id,
            entry.app_id,
            entry.version,
            entry.content_id
        );
        Ok(RPCResponse::new(
            RPCResult::Success(json!({"ok": true, "entry": entry})),
            req.seq,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(status: &str, meta: Value) -> RepoRecord {
        RepoRecord::new(
            "file:1".to_string(),
            Some("notes.alice.bns.did.pikg".to_string()),
            status.to_string(),
            REPO_ORIGIN_LOCAL.to_string(),
            meta,
            None,
            None,
            "free".to_string(),
            None,
            Some(4096),
            Some(10),
            Some(20),
            Some(20),
        )
    }

    #[test]
    fn a_pinned_local_pikg_is_a_shelf_entry() {
        let meta = json!({
            "name": "notes.alice.bns.did.pikg",
            "version": "0.2.0",
            "app_type": "dapp",
            "app_doc_id": "appdoc:1",
            "app_id": "notes.alice.bns.did",
            "show_name": "Notes",
            "pikg_digest": "ab",
            "published_by": "alice",
        });
        let entry = shelf_entry(&record(REPO_STATUS_PINNED, meta.clone())).unwrap();
        assert_eq!(
            serde_json::to_value(&entry).unwrap(),
            json!({
                "app_id": "notes.alice.bns.did",
                "name": "Notes",
                "version": "0.2.0",
                "app_type": "dapp",
                "size": 4096,
                "published_at": 20,
                "published_by": "alice",
                "app_doc_object_id": "appdoc:1",
                "content_id": "file:1",
                "pikg_digest": "sha256:ab",
            })
        );
        assert!(shelf_entry(&record("collected", meta)).is_none(), "unpublished");
        assert!(
            shelf_entry(&record(REPO_STATUS_PINNED, json!({"name": "x"}))).is_none(),
            "not a pikg"
        );
        let imported = json!({"version": "1.0.0", "app_type": "ext_tools", "app_doc_id": "appdoc:2"});
        let entry = shelf_entry(&record(REPO_STATUS_PINNED, imported)).unwrap();
        assert_eq!(entry.app_id, "notes.alice.bns.did");
        assert_eq!(entry.published_by, None, "imported before publishers were recorded");
    }

    #[test]
    fn the_same_version_is_satisfied_by_the_same_pikg_only() {
        let entry = shelf_entry(&record(
            REPO_STATUS_PINNED,
            json!({"version": "0.2.0", "app_type": "web", "app_doc_id": "appdoc:1", "app_id": "notes.alice.bns.did", "pikg_digest": "sha256:ab"}),
        ))
        .unwrap();
        let entries = vec![entry];
        assert!(shelf_conflict(&entries, "notes.alice.bns.did", "0.3.0", "ab")
            .unwrap()
            .is_none());
        assert!(shelf_conflict(&entries, "notes.alice.bns.did", "0.2.0", "ab")
            .unwrap()
            .is_some());
        let refused = shelf_conflict(&entries, "notes.alice.bns.did", "0.2.0", "cd").unwrap_err();
        assert!(refused.to_string().contains("same_version_different_content"));
    }
}
