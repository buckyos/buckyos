use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ndn_lib::ObjId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::consumer::FeedConsumer;
use crate::item::{FeedItem, ItemKey};
use crate::snapshot::SnapshotEntry;

/// Reported for preinstalled items; they are compared by `iat`, never by trust.
pub const PREINSTALLED_TRUST: i32 = 0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemOrigin {
    Preinstalled,
    Publisher { did: String, snapshot_iat: u64 },
    Local { layer_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ShadowReason {
    /// Another publisher with higher trust provides the item.
    LowerTrust,
    /// Same trust (or remote vs preinstalled) and a newer `iat` won.
    Older,
    /// Preinstalled item with the same `iat` as the remote pick; remote wins ties.
    TieRemoteWins,
    /// Another candidate carries the identical object.
    SameContent,
    /// Same trust and `iat`, different content; see `MergedSet::conflicts`.
    ConflictLost,
    /// The publisher's trust in this namespace is below 0.
    NotTrusted,
    /// The consumer does not support this `schema_version`.
    UnsupportedSchema,
    Invalid {
        message: String,
    },
    /// The cached snapshot lists an object that is not on disk.
    MissingObject,
    /// A local layer overrides the item.
    LocalOverride,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowedCandidate {
    pub origin: ItemOrigin,
    pub trust: i32,
    pub iat: u64,
    pub obj_id: ObjId,
    pub schema_version: u32,
    pub reason: ShadowReason,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectedItem {
    pub item: Arc<FeedItem>,
    pub origin: ItemOrigin,
    pub trust: i32,
    pub shadowed: Vec<ShadowedCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictCandidate {
    pub did: String,
    pub obj_id: ObjId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeConflict {
    pub key: ItemKey,
    pub trust: i32,
    pub iat: u64,
    pub candidates: Vec<ConflictCandidate>,
    pub chosen: String,
    /// True when the previous selection was kept; false when the
    /// lexicographically first DID was taken.
    pub kept_previous: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergedSet {
    pub generation: u64,
    pub digest: String,
    pub items: BTreeMap<ItemKey, SelectedItem>,
    pub conflicts: Vec<MergeConflict>,
    /// Keys whose candidates were all dropped (e.g. only an unsupported
    /// schema is published and nothing is preinstalled).
    pub unselected: BTreeMap<ItemKey, Vec<ShadowedCandidate>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSummary {
    pub kind: String,
    pub id: String,
    pub obj_id: ObjId,
    pub iat: u64,
    pub schema_version: u32,
    pub origin: ItemOrigin,
    pub trust: i32,
    pub shadowed: Vec<ShadowedCandidate>,
}

impl MergedSet {
    pub fn get(&self, kind: &str, id: &str) -> Option<&SelectedItem> {
        self.items.get(&ItemKey::new(kind, id))
    }

    pub fn items_of_kind<'a>(
        &'a self,
        kind: &'a str,
    ) -> impl Iterator<Item = &'a SelectedItem> + 'a {
        self.items
            .iter()
            .filter(move |(key, _)| key.kind == kind)
            .map(|(_, selected)| selected)
    }

    pub fn summaries(&self) -> Vec<ItemSummary> {
        self.items
            .values()
            .map(|s| ItemSummary {
                kind: s.item.header.kind.clone(),
                id: s.item.header.id.clone(),
                obj_id: s.item.obj_id.clone(),
                iat: s.item.header.iat,
                schema_version: s.item.header.schema_version,
                origin: s.origin.clone(),
                trust: s.trust,
                shadowed: s.shadowed.clone(),
            })
            .collect()
    }

    pub fn selection(&self) -> BTreeMap<ItemKey, ObjId> {
        self.items
            .iter()
            .map(|(k, s)| (k.clone(), s.item.obj_id.clone()))
            .collect()
    }
}

/// sha256 over the sorted `(kind, id, obj_id)` triples.
pub fn selection_digest<'a>(entries: impl IntoIterator<Item = (&'a ItemKey, &'a ObjId)>) -> String {
    let mut sorted: Vec<(&ItemKey, &ObjId)> = entries.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut hasher = Sha256::new();
    for (key, obj_id) in sorted {
        hasher.update(key.kind.as_bytes());
        hasher.update([0u8]);
        hasher.update(key.id.as_bytes());
        hasher.update([0u8]);
        hasher.update(obj_id.to_string().as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

pub fn items_digest(items: &[Arc<FeedItem>]) -> String {
    let keyed: Vec<(ItemKey, ObjId)> = items.iter().map(|i| (i.key(), i.obj_id.clone())).collect();
    selection_digest(keyed.iter().map(|(k, o)| (k, o)))
}

#[derive(Debug, Clone)]
pub struct RemoteEntry {
    pub entry: SnapshotEntry,
    /// `None` when the object is not available locally.
    pub item: Option<Arc<FeedItem>>,
}

/// One publisher's latest accepted snapshot.
#[derive(Debug, Clone)]
pub struct RemoteInput {
    pub did: String,
    pub snapshot_iat: u64,
    pub trust: i32,
    pub entries: Vec<RemoteEntry>,
}

#[derive(Debug, Clone)]
pub struct LocalInput {
    pub layer_id: String,
    pub trust_level: i32,
    pub items: Vec<Arc<FeedItem>>,
}

pub struct ComposeInput<'a> {
    pub preinstalled: &'a [Arc<FeedItem>],
    pub remote: &'a [RemoteInput],
    pub local: &'a [LocalInput],
    /// Previous selection, used only to break same-trust same-`iat` conflicts.
    pub previous: Option<&'a BTreeMap<ItemKey, ObjId>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Composition {
    pub items: BTreeMap<ItemKey, SelectedItem>,
    pub unselected: BTreeMap<ItemKey, Vec<ShadowedCandidate>>,
    pub conflicts: Vec<MergeConflict>,
    pub digest: String,
}

impl Composition {
    pub fn into_merged(self, generation: u64) -> MergedSet {
        MergedSet {
            generation,
            digest: self.digest,
            items: self.items,
            conflicts: self.conflicts,
            unselected: self.unselected,
        }
    }
}

struct Candidate {
    origin: ItemOrigin,
    trust: i32,
    item: Arc<FeedItem>,
    did: String,
}

impl Candidate {
    fn shadow(&self, reason: ShadowReason) -> ShadowedCandidate {
        ShadowedCandidate {
            origin: self.origin.clone(),
            trust: self.trust,
            iat: self.item.header.iat,
            obj_id: self.item.obj_id.clone(),
            schema_version: self.item.header.schema_version,
            reason,
        }
    }
}

/// The merge rules of TODO §3.3. Pure: same input, same output.
pub fn compose(input: &ComposeInput<'_>, consumer: &dyn FeedConsumer) -> Composition {
    let mut keys: BTreeSet<ItemKey> = BTreeSet::new();
    let mut preinstalled: BTreeMap<ItemKey, &Arc<FeedItem>> = BTreeMap::new();
    for item in input.preinstalled {
        keys.insert(item.key());
        preinstalled.entry(item.key()).or_insert(item);
    }
    let mut remote_sorted: Vec<&RemoteInput> = input.remote.iter().collect();
    remote_sorted.sort_by_key(|r| r.did.as_str());
    let mut remote_by_key: BTreeMap<ItemKey, Vec<(&RemoteInput, &RemoteEntry)>> = BTreeMap::new();
    for remote in &remote_sorted {
        for entry in &remote.entries {
            keys.insert(entry.entry.key());
            remote_by_key
                .entry(entry.entry.key())
                .or_default()
                .push((remote, entry));
        }
    }
    type LocalCandidates<'a> = Vec<(usize, &'a LocalInput, &'a Arc<FeedItem>)>;
    let mut local_by_key: BTreeMap<ItemKey, LocalCandidates> = BTreeMap::new();
    for (index, layer) in input.local.iter().enumerate() {
        for item in &layer.items {
            keys.insert(item.key());
            local_by_key
                .entry(item.key())
                .or_default()
                .push((index, layer, item));
        }
    }

    let mut items = BTreeMap::new();
    let mut unselected = BTreeMap::new();
    let mut conflicts = Vec::new();

    for key in keys {
        let mut shadowed = Vec::new();
        let mut eligible = Vec::new();
        for (remote, entry) in remote_by_key.get(&key).map(Vec::as_slice).unwrap_or(&[]) {
            let origin = ItemOrigin::Publisher {
                did: remote.did.clone(),
                snapshot_iat: remote.snapshot_iat,
            };
            let entry_shadow = |reason| ShadowedCandidate {
                origin: origin.clone(),
                trust: remote.trust,
                iat: entry.entry.iat,
                obj_id: entry.entry.obj_id.clone(),
                schema_version: entry.entry.schema_version,
                reason,
            };
            if remote.trust < 0 {
                shadowed.push(entry_shadow(ShadowReason::NotTrusted));
                continue;
            }
            let Some(item) = &entry.item else {
                shadowed.push(entry_shadow(ShadowReason::MissingObject));
                continue;
            };
            if !consumer.supports(&item.header) {
                shadowed.push(entry_shadow(ShadowReason::UnsupportedSchema));
                continue;
            }
            if let Err(message) = consumer.validate_item(item) {
                shadowed.push(entry_shadow(ShadowReason::Invalid { message }));
                continue;
            }
            eligible.push(Candidate {
                origin: origin.clone(),
                trust: remote.trust,
                item: item.clone(),
                did: remote.did.clone(),
            });
        }

        let remote_pick = pick_remote(
            &key,
            eligible,
            input.previous,
            &mut shadowed,
            &mut conflicts,
        );

        let base = match (remote_pick, preinstalled.get(&key)) {
            (Some(remote), Some(pre)) => {
                let pre = Candidate {
                    origin: ItemOrigin::Preinstalled,
                    trust: PREINSTALLED_TRUST,
                    item: (*pre).clone(),
                    did: String::new(),
                };
                if pre.item.header.iat > remote.item.header.iat {
                    shadowed.push(remote.shadow(ShadowReason::Older));
                    Some(pre)
                } else {
                    let reason = if pre.item.obj_id == remote.item.obj_id {
                        ShadowReason::SameContent
                    } else if pre.item.header.iat < remote.item.header.iat {
                        ShadowReason::Older
                    } else {
                        ShadowReason::TieRemoteWins
                    };
                    shadowed.push(pre.shadow(reason));
                    Some(remote)
                }
            }
            (Some(remote), None) => Some(remote),
            (None, Some(pre)) => Some(Candidate {
                origin: ItemOrigin::Preinstalled,
                trust: PREINSTALLED_TRUST,
                item: (*pre).clone(),
                did: String::new(),
            }),
            (None, None) => None,
        };

        let mut locals: Vec<Candidate> = Vec::new();
        if let Some(list) = local_by_key.get(&key) {
            let mut list: Vec<_> = list.iter().collect();
            list.sort_by(|a, b| b.1.trust_level.cmp(&a.1.trust_level).then(a.0.cmp(&b.0)));
            locals = list
                .into_iter()
                .map(|(_, layer, item)| Candidate {
                    origin: ItemOrigin::Local {
                        layer_id: layer.layer_id.clone(),
                    },
                    trust: layer.trust_level,
                    item: (*item).clone(),
                    did: String::new(),
                })
                .collect();
        }

        let selected = if locals.is_empty() {
            base
        } else {
            let top = locals.remove(0);
            if let Some(base) = base {
                shadowed.push(base.shadow(ShadowReason::LocalOverride));
            }
            for other in locals {
                shadowed.push(other.shadow(ShadowReason::LocalOverride));
            }
            Some(top)
        };

        match selected {
            Some(selected) => {
                items.insert(
                    key,
                    SelectedItem {
                        item: selected.item,
                        origin: selected.origin,
                        trust: selected.trust,
                        shadowed,
                    },
                );
            }
            None => {
                if !shadowed.is_empty() {
                    unselected.insert(key, shadowed);
                }
            }
        }
    }

    let digest = selection_digest(
        items
            .iter()
            .map(|(k, s): (&ItemKey, &SelectedItem)| (k, &s.item.obj_id)),
    );
    Composition {
        items,
        unselected,
        conflicts,
        digest,
    }
}

fn pick_remote(
    key: &ItemKey,
    eligible: Vec<Candidate>,
    previous: Option<&BTreeMap<ItemKey, ObjId>>,
    shadowed: &mut Vec<ShadowedCandidate>,
    conflicts: &mut Vec<MergeConflict>,
) -> Option<Candidate> {
    let best = eligible
        .iter()
        .map(|c| (c.trust, c.item.header.iat))
        .max()?;
    let (mut tied, rest): (Vec<Candidate>, Vec<Candidate>) = eligible
        .into_iter()
        .partition(|c| (c.trust, c.item.header.iat) == best);
    tied.sort_by(|a, b| a.did.cmp(&b.did));
    let distinct: BTreeSet<String> = tied.iter().map(|c| c.item.obj_id.to_string()).collect();
    let chosen_index = if distinct.len() > 1 {
        let kept = previous
            .and_then(|m| m.get(key))
            .and_then(|prev| tied.iter().position(|c| &c.item.obj_id == prev));
        let index = kept.unwrap_or(0);
        conflicts.push(MergeConflict {
            key: key.clone(),
            trust: best.0,
            iat: best.1,
            candidates: tied
                .iter()
                .map(|c| ConflictCandidate {
                    did: c.did.clone(),
                    obj_id: c.item.obj_id.clone(),
                })
                .collect(),
            chosen: tied[index].did.clone(),
            kept_previous: kept.is_some(),
        });
        index
    } else {
        0
    };
    let chosen = tied.remove(chosen_index);
    for other in tied {
        let reason = if other.item.obj_id == chosen.item.obj_id {
            ShadowReason::SameContent
        } else {
            ShadowReason::ConflictLost
        };
        shadowed.push(other.shadow(reason));
    }
    for other in rest {
        let reason = if other.trust < best.0 {
            ShadowReason::LowerTrust
        } else {
            ShadowReason::Older
        };
        shadowed.push(other.shadow(reason));
    }
    Some(chosen)
}
