//! Moves an SN account to a relay of the region chosen at activation.
//!
//! The SN gives an account its relay when the account is made. An account made without a region
//! (the BuckyOS App before 0.7.x, a restored account) got one the SN picked from the address of
//! the request, which is not where the user is. Before this node registers nothing uses that
//! relay yet, so it can still be moved without restarting anything. The SN's account API
//! (`/api/user/relay`, the one its website's profile page uses) does the move; it takes a session
//! of that API, opened with the same password hash the page gave for the Zone.

use log::{info, warn};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RelayRegionStatus {
    /// The relay already is in the region.
    Unchanged,
    Switched,
    /// This SN has no relay in the region, or cannot move accounts: the relay stays.
    Unavailable,
    /// The move was tried and did not happen: the relay stays.
    Failed,
}

/// What became of the region asked for. `relay_sn` is the relay the Zone uses now, when known.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayRegionOutcome {
    pub region: String,
    pub status: RelayRegionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_sn: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct RelayChoice {
    pub relay_id: String,
    pub relay_sn: String,
    #[serde(default)]
    pub region: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct RelayAssignment {
    #[serde(flatten)]
    pub relay: RelayChoice,
    pub generation: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct RelaySettings {
    pub current: Option<RelayAssignment>,
    #[serde(default)]
    pub candidates: Vec<RelayChoice>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RelayPlan {
    Keep {
        status: RelayRegionStatus,
        relay_sn: Option<String>,
    },
    Switch {
        target_relay_id: String,
        expected_generation: String,
    },
}

pub(crate) fn is_region_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

fn same_region(relay: &RelayChoice, region: &str) -> bool {
    relay
        .region
        .as_deref()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(region))
}

/// Candidates come least loaded first, so the first one in the region is taken.
pub(crate) fn plan(settings: &RelaySettings, region: &str) -> RelayPlan {
    let Some(current) = settings.current.as_ref() else {
        return RelayPlan::Keep {
            status: RelayRegionStatus::Unavailable,
            relay_sn: None,
        };
    };
    if same_region(&current.relay, region) {
        return RelayPlan::Keep {
            status: RelayRegionStatus::Unchanged,
            relay_sn: Some(current.relay.relay_sn.clone()),
        };
    }
    match settings.candidates.iter().find(|candidate| {
        candidate.relay_id != current.relay.relay_id && same_region(candidate, region)
    }) {
        Some(target) => RelayPlan::Switch {
            target_relay_id: target.relay_id.clone(),
            expected_generation: current.generation.clone(),
        },
        None => RelayPlan::Keep {
            status: RelayRegionStatus::Unavailable,
            relay_sn: Some(current.relay.relay_sn.clone()),
        },
    }
}

/// The account API is served at the root of the SN host: `https://sn.<host>/api/user/...`.
pub(crate) fn account_api_url(sn_url: &str, path: &str) -> Result<Url, String> {
    let mut url = Url::parse(sn_url.trim()).map_err(|error| format!("invalid SN URL: {error}"))?;
    if url.host_str().is_none() {
        return Err("SN URL has no host".to_string());
    }
    url.set_path(path);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

enum AccountError {
    /// The SN has no account API.
    Missing,
    Failed(String),
}

struct AccountSession<'a> {
    client: reqwest::Client,
    sn_url: &'a str,
    session_token: String,
    refresh_token: Option<String>,
}

impl<'a> AccountSession<'a> {
    async fn open(
        sn_url: &'a str,
        username: &str,
        pwd_hash: &str,
    ) -> Result<AccountSession<'a>, AccountError> {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| AccountError::Failed(error.to_string()))?;
        let response = client
            .post(account_api_url(sn_url, "/api/user/login").map_err(AccountError::Failed)?)
            .json(&json!({ "username": username, "password": pwd_hash }))
            .send()
            .await
            .map_err(|error| AccountError::Failed(format!("login: {error}")))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(AccountError::Missing);
        }
        let envelope: Value = response
            .json()
            .await
            .map_err(|error| AccountError::Failed(format!("login: {error}")))?;
        let session_token = envelope["data"]["session_token"]
            .as_str()
            .filter(|_| envelope["code"] == 0);
        let Some(session_token) = session_token else {
            return Err(AccountError::Failed(format!(
                "login refused: {} {}",
                envelope["code"], envelope["msg"]
            )));
        };
        Ok(AccountSession {
            client,
            sn_url,
            session_token: session_token.to_string(),
            refresh_token: envelope["data"]["refresh_token"]
                .as_str()
                .map(str::to_string),
        })
    }

    async fn call<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, AccountError> {
        let url = account_api_url(self.sn_url, path).map_err(AccountError::Failed)?;
        let request = match body {
            Some(body) => self.client.post(url).json(&body),
            None => self.client.get(url),
        };
        let response = request
            .bearer_auth(&self.session_token)
            .send()
            .await
            .map_err(|error| AccountError::Failed(format!("{path}: {error}")))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND && body_is_route_miss(path) {
            return Err(AccountError::Missing);
        }
        if !status.is_success() {
            let detail = response.text().await.unwrap_or_default();
            return Err(AccountError::Failed(format!(
                "{path}: HTTP {status} {detail}"
            )));
        }
        response
            .json()
            .await
            .map_err(|error| AccountError::Failed(format!("{path}: {error}")))
    }

    async fn close(self) {
        let Some(refresh_token) = self.refresh_token.as_deref() else {
            return;
        };
        let Ok(url) = account_api_url(self.sn_url, "/api/user/logout") else {
            return;
        };
        let _ = self
            .client
            .post(url)
            .bearer_auth(&self.session_token)
            .json(&json!({ "refresh_token": refresh_token }))
            .send()
            .await;
    }
}

/// A 404 from the settings read means the API is not there; from the switch it means the target
/// relay went away, which the switch reports as a failure.
fn body_is_route_miss(path: &str) -> bool {
    path == "/api/user/relay"
}

async fn switch(
    session: &AccountSession<'_>,
    region: &str,
) -> Result<RelayRegionOutcome, AccountError> {
    // A switch made elsewhere in between changes the generation: read again once.
    for _ in 0..2 {
        let settings: RelaySettings = session.call("/api/user/relay", None).await?;
        let (target_relay_id, expected_generation) = match plan(&settings, region) {
            RelayPlan::Keep { status, relay_sn } => {
                return Ok(RelayRegionOutcome {
                    region: region.to_string(),
                    status,
                    relay_sn,
                });
            }
            RelayPlan::Switch {
                target_relay_id,
                expected_generation,
            } => (target_relay_id, expected_generation),
        };
        match session
            .call::<RelayAssignment>(
                "/api/user/relay/switch",
                Some(json!({
                    "target_relay_id": target_relay_id,
                    "expected_generation": expected_generation,
                })),
            )
            .await
        {
            Ok(assignment) => {
                return Ok(RelayRegionOutcome {
                    region: region.to_string(),
                    status: RelayRegionStatus::Switched,
                    relay_sn: Some(assignment.relay.relay_sn),
                })
            }
            Err(AccountError::Failed(error)) if error.contains("HTTP 409") => continue,
            Err(error) => return Err(error),
        }
    }
    Err(AccountError::Failed(
        "relay assignment kept changing".to_string(),
    ))
}

/// Never fails the activation: a relay that cannot be moved is reported and kept.
pub async fn apply_relay_region(
    sn_url: &str,
    username: &str,
    pwd_hash: &str,
    region: &str,
) -> RelayRegionOutcome {
    let failed = |status| RelayRegionOutcome {
        region: region.to_string(),
        status,
        relay_sn: None,
    };
    let session = match AccountSession::open(sn_url, username, pwd_hash).await {
        Ok(session) => session,
        Err(AccountError::Missing) => {
            info!("SN has no account API; the relay of {username} stays");
            return failed(RelayRegionStatus::Unavailable);
        }
        Err(AccountError::Failed(error)) => {
            warn!("relay of {username} not moved to {region}: {error}");
            return failed(RelayRegionStatus::Failed);
        }
    };
    let outcome = match switch(&session, region).await {
        Ok(outcome) => outcome,
        Err(AccountError::Missing) => failed(RelayRegionStatus::Unavailable),
        Err(AccountError::Failed(error)) => {
            warn!("relay of {username} not moved to {region}: {error}");
            failed(RelayRegionStatus::Failed)
        }
    };
    session.close().await;
    info!(
        "relay region {region} for {username}: {:?}, relay {:?}",
        outcome.status, outcome.relay_sn
    );
    outcome
}

#[cfg(test)]
#[path = "sn_relay_tests.rs"]
mod tests;
