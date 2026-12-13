//! `aicc check-feed`: whether this binary would accept a snapshot of its
//! namespace, checked the way the running service checks one, without a
//! Zone (design/arch/config_feed.md §8.7).

use super::metadata_feed::{
    catalog_from_merged, feed_compat_version, preinstalled_items, AiccFeedConsumer, FEED_NAMESPACE,
};
use crate::catalog::{supported_schema_version, CatalogKind};
use config_feed::{
    compose, decode_snapshot_unverified, parse_item, ComposeInput, FeedConsumer, FeedItem,
    RemoteEntry, RemoteInput, SnapshotClaims,
};
use std::path::Path;
use std::sync::Arc;

const CANDIDATE_PUBLISHER: &str = "did:web:candidate.invalid";
const CANDIDATE_TRUST: i32 = 100;

#[derive(Debug, Default)]
pub(crate) struct FeedCheckReport {
    pub items: usize,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// A signed `snapshot.jwt` (the signature is not checked here) or the
/// `snapshot.unsigned.json` that `config-feed build` writes.
fn read_snapshot(path: &Path) -> Result<SnapshotClaims, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if !text.trim_start().starts_with('{') {
        return decode_snapshot_unverified(&text)
            .map(|(claims, _)| claims)
            .map_err(|e| format!("{}: {e}", path.display()));
    }
    let mut value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let fields = value
        .as_object_mut()
        .ok_or_else(|| format!("{}: not a snapshot", path.display()))?;
    fields.insert("publisher".into(), CANDIDATE_PUBLISHER.into());
    fields.insert("iat".into(), 0.into());
    fields.insert("exp".into(), 0.into());
    let claims: SnapshotClaims =
        serde_json::from_value(value).map_err(|e| format!("{}: {e}", path.display()))?;
    claims
        .validate_shape()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(claims)
}

fn snapshot_compat_version(claims: &SnapshotClaims) -> u32 {
    claims.compat_version()
}

fn read_item(namespace_dir: &Path, entry: &config_feed::SnapshotEntry) -> Result<FeedItem, String> {
    let path = namespace_dir.join(&entry.path);
    let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let item = parse_item(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if item.obj_id != entry.obj_id {
        return Err(format!(
            "{} is {}, the snapshot lists {}",
            path.display(),
            item.obj_id,
            entry.obj_id
        ));
    }
    if item.header.namespace != FEED_NAMESPACE || !entry.matches_header(&item.header) {
        return Err(format!("{}: header does not match the snapshot", path.display()));
    }
    Ok(item)
}

pub(crate) fn check_feed(snapshot_file: &Path, namespace_dir: &Path) -> Result<FeedCheckReport, String> {
    let claims = read_snapshot(snapshot_file)?;
    let mut report = FeedCheckReport {
        items: claims.items.len(),
        ..Default::default()
    };
    if claims.namespace != FEED_NAMESPACE {
        report.errors.push(format!(
            "the snapshot is for namespace `{}`, this AICC reads `{FEED_NAMESPACE}`",
            claims.namespace
        ));
        return Ok(report);
    }
    let expected = feed_compat_version().map_err(|e| e.to_string())?;
    let found = snapshot_compat_version(&claims);
    if found != expected {
        report.errors.push(format!(
            "the snapshot is for compat version {found}, this AICC reads {expected}"
        ));
        return Ok(report);
    }

    let consumer = AiccFeedConsumer::default();
    let mut entries = Vec::with_capacity(claims.items.len());
    for entry in &claims.items {
        let key = entry.key();
        let item = match read_item(namespace_dir, entry) {
            Ok(item) => item,
            Err(error) => {
                report.errors.push(format!("{key}: {error}"));
                continue;
            }
        };
        match CatalogKind::from_feed_kind(&item.header.kind) {
            None => report
                .warnings
                .push(format!("{key}: this AICC does not know the kind and skips it")),
            Some(kind) if !consumer.supports(&item.header) => report.errors.push(format!(
                "{key}: schema_version {} is not the {} this AICC reads; it would drop the item without saying so",
                item.header.schema_version,
                supported_schema_version(kind)
            )),
            Some(_) => {
                if let Err(error) = consumer.validate_item(&item) {
                    report.errors.push(format!("{key}: {error}"));
                }
            }
        }
        entries.push(RemoteEntry {
            entry: entry.clone(),
            item: Some(Arc::new(item)),
        });
    }
    if !report.errors.is_empty() {
        return Ok(report);
    }

    let preinstalled: Vec<Arc<FeedItem>> = preinstalled_items()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(Arc::new)
        .collect();
    let remote = [RemoteInput {
        did: CANDIDATE_PUBLISHER.to_string(),
        snapshot_iat: claims.iat,
        trust: CANDIDATE_TRUST,
        entries,
    }];
    let composition = compose(
        &ComposeInput {
            preinstalled: &preinstalled,
            remote: &remote,
            local: &[],
            previous: None,
        },
        &consumer,
    );
    if let Err(error) = catalog_from_merged(&composition.into_merged(1)) {
        report.errors.push(format!(
            "the configuration this AICC would compose from the snapshot and its preinstalled items does not build: {error}"
        ));
    }
    Ok(report)
}

/// The `check-feed` command: 0 when the snapshot is accepted, 1 when it is
/// not, 2 when the command could not run.
pub(crate) fn check_feed_command(args: &[String]) -> i32 {
    let [snapshot_file, namespace_dir] = args else {
        eprintln!("usage: aicc check-feed <snapshot.jwt | snapshot.unsigned.json> <namespace dir>");
        return 2;
    };
    let report = match check_feed(Path::new(snapshot_file), Path::new(namespace_dir)) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    for error in &report.errors {
        eprintln!("error: {error}");
    }
    println!(
        "check-feed: AICC {} accepts the snapshot: {} ({} items, {} errors, {} warnings)",
        env!("CARGO_PKG_VERSION"),
        if report.errors.is_empty() { "yes" } else { "no" },
        report.items,
        report.errors.len(),
        report.warnings.len()
    );
    if report.errors.is_empty() {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use config_feed::publish::{build_folder, sign_folder, update_lock, LAYOUT_FILE};
    use serde_json::{json, Value};
    use std::path::PathBuf;

    const NOW: u64 = 2_000_000_000;

    /// A copy of the metadata source directory, edited by `change` and locked again.
    fn candidate(change: impl FnOnce(&Path)) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("driver_metadata");
        copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("driver_metadata"), &source);
        change(&source);
        update_lock(&source, NOW).unwrap();
        let out = temp.path().join("feed");
        let report = build_folder(&source, "stable", &out).unwrap();
        (temp, report.unsigned_snapshot, out.join(FEED_NAMESPACE))
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    fn edit(path: &Path, change: impl FnOnce(&mut Value)) {
        let mut value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        change(&mut value);
        std::fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    }

    fn only_error(change: impl FnOnce(&Path)) -> String {
        let (_temp, snapshot, namespace_dir) = candidate(change);
        let report = check_feed(&snapshot, &namespace_dir).unwrap();
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        report.errors.into_iter().next().unwrap()
    }

    #[test]
    fn the_current_metadata_is_accepted_unsigned_and_signed() {
        let (temp, snapshot, namespace_dir) = candidate(|_| {});
        let report = check_feed(&snapshot, &namespace_dir).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert!(report.items > 0);
        let args = [snapshot.display().to_string(), namespace_dir.display().to_string()];
        assert_eq!(check_feed_command(&args), 0);

        let (pem, _) = name_lib::generate_ed25519_key_pair();
        let key = jsonwebtoken::EncodingKey::from_ed_pem(pem.as_bytes()).unwrap();
        let signed = sign_folder(
            &temp.path().join("feed"),
            FEED_NAMESPACE,
            "stable",
            feed_compat_version().unwrap(),
            &key,
            "did:web:test.example#feed-1",
            "did:web:test.example",
            30,
            NOW,
        )
        .unwrap();
        let report = check_feed(&signed.snapshot, &namespace_dir).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.items, signed.items);
    }

    #[test]
    fn a_schema_revision_above_the_supported_one_is_an_error() {
        let error = only_error(|dir| {
            edit(&dir.join("models/openai.model.json"), |value| {
                value["schema_revision"] = json!(9_999);
            })
        });
        assert!(error.contains("openai") && error.contains("does not build"), "{error}");
    }

    #[test]
    fn a_field_the_validation_does_not_know_is_an_error() {
        let error = only_error(|dir| {
            edit(&dir.join("providers/openai.provider.json"), |value| {
                value["field_from_the_future"] = json!(true);
            })
        });
        assert!(error.starts_with("provider_rules/openai: "), "{error}");
        assert!(error.contains("field_from_the_future"), "{error}");
    }

    #[test]
    fn a_known_kind_in_another_schema_version_is_an_error() {
        let (_temp, snapshot, namespace_dir) = candidate(|dir| {
            edit(&dir.join("known-providers/openai.known-provider.json"), |value| {
                let version = value["schema_version"].as_u64().unwrap();
                value["schema_version"] = json!(version + 1);
            })
        });
        let report = check_feed(&snapshot, &namespace_dir).unwrap();
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].starts_with("known_provider/openai: schema_version"), "{:?}", report.errors);
        let args = [snapshot.display().to_string(), namespace_dir.display().to_string()];
        assert_eq!(check_feed_command(&args), 1);
    }

    #[test]
    fn a_price_item_naming_a_missing_price_group_is_an_error() {
        let error = only_error(|dir| {
            edit(&dir.join("pricing/openai.pricing.json"), |value| {
                value["pricing_basis"][0]["group"] = json!("no_such_group");
            })
        });
        assert!(error.contains("openai") && error.contains("no_such_group"), "{error}");
    }

    #[test]
    fn an_unknown_kind_is_only_a_warning() {
        let (_temp, snapshot, namespace_dir) = candidate(|dir| {
            edit(&dir.join(LAYOUT_FILE), |layout| {
                layout["kinds"].as_array_mut().unwrap().push(json!({
                    "kind": "kind_from_the_future", "dir": "future", "id_field": "id", "preinstall": false
                }));
            });
            std::fs::create_dir_all(dir.join("future")).unwrap();
            std::fs::write(dir.join("future/thing.json"), r#"{"schema_version":1,"id":"thing"}"#).unwrap();
        });
        let report = check_feed(&snapshot, &namespace_dir).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert!(report.warnings[0].starts_with("kind_from_the_future/thing: "), "{:?}", report.warnings);
        let args = [snapshot.display().to_string(), namespace_dir.display().to_string()];
        assert_eq!(check_feed_command(&args), 0);
    }

    #[test]
    fn a_snapshot_of_another_compat_version_is_an_error() {
        let next = feed_compat_version().unwrap() + 1;
        let error = only_error(|dir| edit(&dir.join(LAYOUT_FILE), |layout| layout["compat_version"] = json!(next)));
        assert!(error.contains(&format!("compat version {next}")), "{error}");
    }

    #[test]
    fn a_missing_or_altered_item_file_is_an_error() {
        let (_temp, snapshot, namespace_dir) = candidate(|_| {});
        let mut files: Vec<PathBuf> = std::fs::read_dir(namespace_dir.join("items"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        std::fs::remove_file(&files[0]).unwrap();
        edit(&files[1], |item| item["content"]["altered"] = json!(true));
        let report = check_feed(&snapshot, &namespace_dir).unwrap();
        assert_eq!(report.errors.len(), 2, "{:?}", report.errors);

        assert_eq!(check_feed_command(&[]), 2);
        let missing = [namespace_dir.join("absent.jwt").display().to_string(), namespace_dir.display().to_string()];
        assert_eq!(check_feed_command(&missing), 2);
    }
}
