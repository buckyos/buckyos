use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use buckyos_api::{canonical_zone_of, same_zone, zone_hostname, NameServiceResolver};
use log::*;
use name_lib::{EncodedDocument, UserProfile, DID};
use serde_json::Value;

pub(crate) const PROXIED_HEADER: &str = "BuckyOS-Resolve-Proxied";
const FRESH: Duration = Duration::from_secs(600);
const STALE_LIMIT: Duration = Duration::from_secs(24 * 3600);
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HomeAnswer {
    Profile(Value),
    Missing,
}

impl HomeAnswer {
    fn profile(&self) -> Option<Value> {
        match self {
            Self::Profile(value) => Some(value.clone()),
            Self::Missing => None,
        }
    }
}

#[derive(Default)]
struct Entry {
    last: Option<(HomeAnswer, Instant)>,
    retry_at: Option<Instant>,
}

impl Entry {
    fn settled(&self, now: Instant) -> Option<Option<Value>> {
        if let Some((answer, at)) = &self.last {
            if now.duration_since(*at) < FRESH {
                return Some(answer.profile());
            }
        }
        if self.retry_at.is_some_and(|at| now < at) {
            return Some(self.stale(now));
        }
        None
    }

    fn stale(&self, now: Instant) -> Option<Value> {
        self.last
            .as_ref()
            .filter(|(_, at)| now.duration_since(*at) < STALE_LIMIT)
            .and_then(|(answer, _)| answer.profile())
    }
}

#[derive(Default)]
pub(crate) struct ForeignProfiles {
    entries: Mutex<HashMap<String, Entry>>,
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl ForeignProfiles {
    fn settled(&self, key: &str, now: Instant) -> Option<Option<Value>> {
        self.entries.lock().unwrap().get(key)?.settled(now)
    }

    pub(crate) async fn get<F, Fut>(
        &self,
        did: &DID,
        clock: impl Fn() -> Instant,
        fetch: F,
    ) -> Option<Value>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<HomeAnswer, String>>,
    {
        let key = did.to_string();
        if let Some(answer) = self.settled(&key, clock()) {
            return answer;
        }
        let gate = self
            .gates
            .lock()
            .unwrap()
            .entry(key.clone())
            .or_default()
            .clone();
        let _turn = gate.lock().await;
        if let Some(answer) = self.settled(&key, clock()) {
            return answer;
        }
        let result = fetch().await;
        let now = clock();
        let mut entries = self.entries.lock().unwrap();
        let entry = entries.entry(key).or_default();
        match result {
            Ok(answer) => {
                entry.retry_at = None;
                let profile = answer.profile();
                entry.last = Some((answer, now));
                profile
            }
            Err(reason) => {
                info!("profile of {} not fetched from its home Zone: {}", did.to_string(), reason);
                entry.retry_at = Some(now + RETRY_AFTER_FAILURE);
                entry.stale(now)
            }
        }
    }
}

lazy_static::lazy_static! {
    pub(crate) static ref FOREIGN_PROFILES: ForeignProfiles = ForeignProfiles::default();
    static ref HTTP: reqwest::Client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(FETCH_TIMEOUT)
        .build()
        .expect("foreign profile http client");
}

pub(crate) async fn home_zone_host(did: &DID, own_zone: &DID) -> Result<String, String> {
    let resolver = NameServiceResolver;
    let zone = canonical_zone_of(&resolver, did, None)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{} names no Zone", did.to_string()))?;
    if same_zone(&zone, own_zone) {
        return Err(format!("{} belongs to this Zone", did.to_string()));
    }
    zone_hostname(&resolver, &zone).await.map_err(|e| e.to_string())
}

pub(crate) async fn fetch_home_profile(origin: &str, did: &DID) -> Result<HomeAnswer, String> {
    let url = format!(
        "{}/1.0/identifiers/{}?type=user",
        origin.trim_end_matches('/'),
        did.to_string()
    );
    let response = HTTP
        .get(&url)
        .header(PROXIED_HEADER, "1")
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    let status = response.status().as_u16();
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("HTTP {status}: {}", e.without_url()))?;
    home_answer(did, status, &body)
}

pub(crate) fn home_answer(did: &DID, status: u16, body: &Value) -> Result<HomeAnswer, String> {
    let document_status = body
        .pointer("/didDocumentMetadata/buckyos/documentStatus")
        .and_then(Value::as_str);
    match (status, document_status) {
        (200, Some("active")) => {}
        (404, Some("missing")) => return Ok(HomeAnswer::Missing),
        _ => {
            return Err(format!(
                "HTTP {status} {}",
                document_status.unwrap_or("without documentStatus")
            ))
        }
    }
    let document = match body.get("didDocument") {
        Some(Value::String(jwt)) => EncodedDocument::Jwt(jwt.clone()),
        Some(doc @ Value::Object(_)) => EncodedDocument::JsonLd(doc.clone()),
        _ => return Err("the answer carries no document".to_string()),
    };
    let mut profile = UserProfile::decode(&document, None).map_err(|e| e.to_string())?;
    if profile.did != *did {
        return Err(format!("the answer is the profile of {}", profile.did.to_string()));
    }
    profile.extra.clear();
    serde_json::to_value(&profile)
        .map(HomeAnswer::Profile)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "foreign_profile_tests.rs"]
mod tests;
