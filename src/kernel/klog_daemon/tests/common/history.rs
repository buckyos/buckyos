use crate::reference::{Action, Log, Meta, Model, Reply};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Operation {
    Write(Action),
    ReadMeta,
    ReadLogs,
}

impl Operation {
    pub fn from_wire(wire: &serde_json::Value, principal: &str) -> Option<Self> {
        let params = wire.get("params")?;
        let text = |key| params.get(key)?.as_str().map(str::to_owned);
        let expected = || match params.get("expected_revision") {
            None | Some(serde_json::Value::Null) => Some(None),
            Some(value) => value.as_u64().map(Some),
        };
        match wire.get("method")?.as_str()? {
            "klog.log.append"
                if params["timestamp"] == 7
                    && params["node_id"] == 9
                    && params["level"].is_null()
                    && params["source"].is_null()
                    && params["attrs"].is_null() =>
            {
                Some(Self::Write(Action::Append {
                    scope: principal.into(),
                    request: text("request_id")?,
                    message: text("message")?,
                    proposed: 0,
                    at: 1,
                }))
            }
            "klog.meta.put" => Some(Self::Write(Action::Put {
                key: text("key")?,
                value: text("value")?,
                expected: expected()?,
            })),
            "klog.meta.delete" => Some(Self::Write(Action::Delete {
                key: text("key")?,
                expected: expected()?,
            })),
            "klog.log.query" | "klog.meta.query"
                if params["strong_read"] == true
                    && params["limit"] == 100
                    && params.as_object()?.iter().all(|(k, v)| {
                        ["strong_read", "limit"].contains(&k.as_str()) || v.is_null()
                    }) =>
            {
                Some(if wire["method"] == "klog.log.query" {
                    Self::ReadLogs
                } else {
                    Self::ReadMeta
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Observation {
    Applied(Reply),
    VersionConflict,
    Meta {
        items: BTreeMap<String, Meta>,
        revision: u64,
    },
    Logs(Vec<Log>),
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Call {
    pub start: u64,
    pub end: u64,
    pub principal: String,
    pub endpoint: String,
    pub wire: serde_json::Value,
    #[serde(default)]
    pub evidence: serde_json::Value,
    pub operation: Operation,
    pub observation: Observation,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Valid { order: Vec<usize> },
    Invalid,
    Inconclusive { reason: String },
}

pub fn check(calls: &[Call], budget: usize) -> Verdict {
    for call in calls.iter().filter(|c| !c.wire.is_null()) {
        if Operation::from_wire(&call.wire, &call.principal).is_none_or(|operation| {
            serde_json::to_value(operation).unwrap()
                != serde_json::to_value(&call.operation).unwrap()
        }) {
            return Verdict::Inconclusive {
                reason: "request facts do not match the supported history projection".into(),
            };
        }
    }
    if calls.is_empty() || calls.len() > 20 || budget == 0 || calls.iter().any(|c| c.end < c.start)
        || calls.iter().any(|c| matches!(&c.operation, Operation::Write(Action::Maintain { .. } | Action::Retain { .. })))
        || calls.iter().any(|c| matches!(&c.operation, Operation::Write(Action::Append { at, proposed, scope, .. }) if *at != 1 || *proposed != 0 || scope != &c.principal))
        || calls.iter().map(|c| c.end).max().unwrap_or(0).saturating_sub(calls.iter().map(|c| c.start).min().unwrap_or(0)) >= 240_000_000_000 {
        return Verdict::Inconclusive { reason: "unsupported, malformed or oversized history".into() };
    }
    let mut ids = Vec::new();
    for call in calls {
        match &call.observation {
            Observation::Applied(Reply::Append(id)) => ids.push(*id),
            Observation::Logs(logs) => ids.extend(logs.iter().map(|l| l.id)),
            _ => {}
        }
    }
    ids.sort();
    ids.dedup();
    if ids.len() > 20 || ids.last() == Some(&u64::MAX) {
        return Verdict::Inconclusive {
            reason: "append ID candidates exceed supported bounds".into(),
        };
    }
    let predecessors: Vec<u64> = calls
        .iter()
        .map(|call| {
            calls.iter().enumerate().fold(0, |mask, (i, other)| {
                if other.end < call.start && other.observation != Observation::Unknown {
                    mask | (1 << i)
                } else {
                    mask
                }
            })
        })
        .collect();
    let mut search = Search {
        calls,
        predecessors,
        ids,
        remaining: budget,
        exhausted: false,
    };
    if let Some(order) = search.visit(Model::default(), 0, Vec::new()) {
        return Verdict::Valid { order };
    }
    if search.exhausted {
        Verdict::Inconclusive {
            reason: "search budget exhausted".into(),
        }
    } else {
        Verdict::Invalid
    }
}

struct Search<'a> {
    calls: &'a [Call],
    predecessors: Vec<u64>,
    ids: Vec<u64>,
    remaining: usize,
    exhausted: bool,
}
impl Search<'_> {
    fn visit(&mut self, model: Model, done: u64, order: Vec<usize>) -> Option<Vec<usize>> {
        if done.count_ones() as usize == self.calls.len() {
            return Some(order);
        }
        if self.remaining == 0 {
            self.exhausted = true;
            return None;
        }
        self.remaining -= 1;
        for i in 0..self.calls.len() {
            if done & (1 << i) != 0 || self.predecessors[i] & !done != 0 {
                continue;
            }
            let call = &self.calls[i];
            let mut states = Vec::new();
            match (&call.operation, &call.observation) {
                (_, Observation::Unknown) => states.push(model.clone()),
                (Operation::ReadMeta, Observation::Meta { items, revision })
                    if items == &model.meta && revision == &model.revision =>
                {
                    states.push(model.clone())
                }
                (Operation::ReadLogs, Observation::Logs(items))
                    if items.iter().eq(model.logs.values()) =>
                {
                    states.push(model.clone())
                }
                _ => {}
            }
            if let Operation::Write(action) = &call.operation {
                let proposals = match (&action, &call.observation) {
                    (Action::Append { .. }, Observation::Applied(Reply::Append(id))) => vec![*id],
                    (Action::Append { .. }, Observation::Unknown) => {
                        let mut ids = self.ids.clone();
                        ids.push(model.last + 1);
                        ids.sort();
                        ids.dedup();
                        ids
                    }
                    _ => vec![0],
                };
                for proposed in proposals {
                    let mut next = model.clone();
                    let mut action = action.clone();
                    if let Action::Append { proposed: id, .. } = &mut action {
                        *id = proposed;
                    }
                    let reply = next.apply(&action);
                    if match &call.observation {
                        Observation::Unknown => true,
                        Observation::Applied(expected) => reply == *expected,
                        Observation::VersionConflict => matches!(reply, Reply::Conflict(_)),
                        _ => false,
                    } {
                        states.push(next);
                    }
                }
            }
            for next in states {
                let mut path = order.clone();
                path.push(i);
                if let Some(path) = self.visit(next, done | (1 << i), path) {
                    return Some(path);
                }
                if self.exhausted {
                    return None;
                }
            }
        }
        None
    }
}

pub struct Recorder {
    started: Instant,
    state: Mutex<(std::fs::File, Vec<Call>)>,
}
impl Recorder {
    pub fn new(path: &Path) -> Self {
        eprintln!("business history: {}", path.display());
        Self {
            started: Instant::now(),
            state: Mutex::new((std::fs::File::create(path).unwrap(), Vec::new())),
        }
    }
    fn now(&self) -> u64 {
        self.started.elapsed().as_nanos().try_into().unwrap()
    }
    pub fn begin(
        &self,
        operation: Operation,
        wire: serde_json::Value,
        principal: &str,
        endpoint: &str,
    ) -> usize {
        let mut state = self.state.lock().unwrap();
        let id = state.1.len();
        let call = Call {
            start: self.now(),
            end: 0,
            principal: principal.into(),
            endpoint: endpoint.into(),
            wire,
            evidence: serde_json::Value::Null,
            operation,
            observation: Observation::Unknown,
        };
        writeln!(
            state.0,
            "{}",
            serde_json::json!({"event":"invoke", "id":id, "call":call})
        )
        .unwrap();
        state.0.sync_data().unwrap();
        state.1.push(call);
        id
    }
    pub fn finish(&self, id: usize, observation: Observation, evidence: serde_json::Value) {
        let end = self.now();
        let mut state = self.state.lock().unwrap();
        state.1[id].end = end;
        state.1[id].observation = observation.clone();
        state.1[id].evidence = evidence.clone();
        writeln!(state.0, "{}", serde_json::json!({"event":"complete", "id":id, "end":end, "observation":observation, "evidence":evidence})).unwrap();
        state.0.sync_data().unwrap();
    }
    pub fn verify(&self, path: &Path) {
        let state = self.state.lock().unwrap();
        assert!(
            state.1.iter().all(|c| c.end >= c.start && c.end != 0),
            "unfinished calls"
        );
        std::fs::write(path, serde_json::to_vec_pretty(&state.1).unwrap()).unwrap();
        let verdict = check(&state.1, 100_000);
        std::fs::write(
            path.with_extension("verdict.json"),
            serde_json::to_vec_pretty(&verdict).unwrap(),
        )
        .unwrap();
        assert!(
            matches!(verdict, Verdict::Valid { .. }),
            "{verdict:?}; replay {}",
            path.display()
        );
    }
}
