use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Append {
        scope: String,
        request: String,
        message: String,
        proposed: u64,
        at: u64,
    },
    Put {
        key: String,
        value: String,
        expected: Option<u64>,
    },
    Delete {
        key: String,
        expected: Option<u64>,
    },
    Retain {
        through: u64,
        expected: u64,
    },
    Maintain {
        at: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub value: String,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Log {
    pub id: u64,
    pub request: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Append(u64),
    IdempotencyConflict,
    Put(u64),
    Conflict(Option<u64>),
    Delete(Option<Meta>),
    Retained,
    RetentionConflict,
    Maintained,
}

#[derive(Clone, Debug)]
struct Dedup {
    id: u64,
    message: String,
    at: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub logs: BTreeMap<u64, Log>,
    pub meta: BTreeMap<String, Meta>,
    pub revision: u64,
    pub clock: u64,
    pub last: u64,
    pub target: u64,
    pub retained: u64,
    pub dedup_removed: u64,
    pub logs_removed: u64,
    dedup: BTreeMap<(String, String), Dedup>,
}

impl Model {
    pub fn apply(&mut self, action: &Action) -> Reply {
        match action {
            Action::Append {
                scope,
                request,
                message,
                proposed,
                at,
            } => {
                self.clock = self.clock.max(*at);
                let key = (scope.clone(), request.trim().to_owned());
                if let Some(record) = self
                    .dedup
                    .get(&key)
                    .filter(|v| self.clock - v.at <= 300_000)
                {
                    return if record.message == *message {
                        Reply::Append(record.id)
                    } else {
                        Reply::IdempotencyConflict
                    };
                }
                let id = (*proposed).max(self.last + 1);
                self.last = id;
                self.logs.insert(
                    id,
                    Log {
                        id,
                        request: request.clone(),
                        message: message.clone(),
                    },
                );
                self.dedup.insert(
                    key,
                    Dedup {
                        id,
                        message: message.clone(),
                        at: self.clock,
                    },
                );
                Reply::Append(id)
            }
            Action::Put {
                key,
                value,
                expected,
            } => {
                let current = self.meta.get(key).map(|v| v.revision);
                if expected.is_some_and(|v| v != current.unwrap_or(0)) {
                    return Reply::Conflict(current);
                }
                self.revision += 1;
                self.meta.insert(
                    key.clone(),
                    Meta {
                        value: value.clone(),
                        revision: self.revision,
                    },
                );
                Reply::Put(self.revision)
            }
            Action::Delete { key, expected } => {
                let current = self.meta.get(key).map(|v| v.revision);
                if expected.is_some_and(|v| v != current.unwrap_or(0)) {
                    return Reply::Conflict(current);
                }
                let old = self.meta.remove(key);
                if old.is_some() {
                    self.revision += 1;
                }
                Reply::Delete(old)
            }
            Action::Retain { through, expected } => {
                if *expected != self.target || *through < self.target || *through > self.last {
                    return Reply::RetentionConflict;
                }
                self.target = *through;
                Reply::Retained
            }
            Action::Maintain { at } => {
                self.clock = self.clock.max(*at);
                let mut expired: Vec<_> = self
                    .dedup
                    .iter()
                    .filter(|(_, v)| self.clock - v.at > 300_000)
                    .map(|(k, v)| (v.at, serde_json::to_string(k).unwrap(), k.clone()))
                    .collect();
                expired.sort();
                for (_, _, key) in expired.into_iter().take(128) {
                    self.dedup.remove(&key);
                    self.dedup_removed += 1;
                }
                let ids: Vec<_> = self
                    .logs
                    .range(..=self.target)
                    .take(128)
                    .map(|(id, _)| *id)
                    .collect();
                if self.retained < self.target {
                    self.retained = if ids.len() == 128 {
                        *ids.last().unwrap()
                    } else {
                        self.target
                    };
                    for id in ids {
                        self.logs.remove(&id);
                        self.logs_removed += 1;
                    }
                }
                Reply::Maintained
            }
        }
    }
}
