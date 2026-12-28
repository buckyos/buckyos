//! Garden read API (spider-garden TODO §3.4, contract K10): `/home/<user>/garden/<AppInstanceId>/…`
//! is how a garden App reads the owner's Spider library (the `spider` bucket, Personal Site
//! Protocol §2). Gate, in order: the garden is an installed App of `<user>` granted in
//! `spider.json.gardens` (else 404); the visitor (Bearer session or anonymous) may use the App
//! (else 403, a bad session 401); the article's or feed's source is granted, `needs: login` ones
//! to others than the owner only with `login: true` (else 404); an `Origin` is one of the App's
//! hosts or the request's own host (else 403).

use crate::error::{bad, HsError, HsResult};
use crate::http::{error_response, AppState};
use crate::objects::bucket_err;
use crate::{now_ms, Station};
use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use buckyos_api::bucket_client::{Binding, PutRequest};
use buckyos_api::{
    AppAvailabilityResolver, AppInstanceId, ShortcutTarget, SystemConfigError, ZoneGatewaySettings, HOMESTATION_BUCKET_SPIDER,
    ZONE_GATEWAY_SETTINGS_KEY,
};
use kRPC::RPCErrors;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;

/// Reading records expire from the bucket after 90 days.
pub const READ_TTL_MS: i64 = 90 * 86_400_000;
const MAX_READ_BYTES: usize = 16 * 1024;
const MAX_READ_RECORDS: usize = 50;
const SPIDER_KEY: &str = "_data/spider.json";
const IMG_PREFIX: &str = "_data/img/";
const JSON: &str = "application/json; charset=utf-8";

/// What HomeStation asks the system about a garden App.
#[async_trait]
pub trait GardenApps: Send + Sync {
    /// The App is installed (its AppInstanceId names the owner).
    async fn installed(&self, app: &AppInstanceId) -> HsResult<bool>;
    /// The App's availability lets this zone user in (`None`: anonymous). A signed-in visitor
    /// is never refused what an anonymous one gets.
    async fn allows(&self, app: &AppInstanceId, user: Option<&str>) -> HsResult<bool>;
    /// Hostnames the gateway serves the App on in `zone`.
    async fn hosts(&self, app: &AppInstanceId, zone: &str) -> HsResult<Vec<String>>;
}

fn unavailable(e: impl std::fmt::Display) -> HsError {
    HsError::Unavailable(format!("app availability: {e}"))
}

/// The zone's App installations, availability policies and gateway shortcuts (system config).
pub struct RuntimeGardenApps;

async fn resolver() -> HsResult<(Arc<buckyos_api::SystemConfigClient>, AppAvailabilityResolver)> {
    let client = buckyos_api::get_buckyos_api_runtime().map_err(unavailable)?.get_system_config_client().await.map_err(unavailable)?;
    Ok((client.clone(), AppAvailabilityResolver::new(client)))
}

#[async_trait]
impl GardenApps for RuntimeGardenApps {
    async fn installed(&self, app: &AppInstanceId) -> HsResult<bool> {
        match resolver().await?.1.resolve_installation(app).await {
            Ok(_) => Ok(true),
            Err(RPCErrors::KeyNotExist(_)) => Ok(false),
            Err(e) => Err(unavailable(e)),
        }
    }

    async fn allows(&self, app: &AppInstanceId, user: Option<&str>) -> HsResult<bool> {
        let (_, resolver) = resolver().await?;
        if let Some(user) = user {
            match resolver.check_user(user, app).await {
                Ok(decision) if decision.allowed => return Ok(true),
                Ok(_) | Err(RPCErrors::KeyNotExist(_) | RPCErrors::NoPermission(_)) => {}
                Err(e) => return Err(unavailable(e)),
            }
        }
        match resolver.check_guest(app).await {
            Ok(decision) => Ok(decision.allowed),
            Err(RPCErrors::KeyNotExist(_)) => Ok(false),
            Err(e) => Err(unavailable(e)),
        }
    }

    /// `<label>.<zone>` and `<label>-<zone>` for the App's `www` sub-hostnames and the gateway
    /// shortcuts pointing at it (`_` is the zone host), as `boot_gateway.yaml` maps hosts to Apps.
    async fn hosts(&self, app: &AppInstanceId, zone: &str) -> HsResult<Vec<String>> {
        let (client, resolver) = resolver().await?;
        let spec = resolver.resolve_installation(app).await.map_err(unavailable)?.spec;
        let mut labels: Vec<String> = spec.spec_config.expose_config.get("www").map(|c| c.sub_hostname().to_vec()).unwrap_or_default();
        match client.get(ZONE_GATEWAY_SETTINGS_KEY).await {
            Ok(value) => {
                let settings = ZoneGatewaySettings::parse(&value.value).map_err(unavailable)?;
                labels.extend(settings.shortcuts.into_iter().filter(|(_, t)| matches!(t, ShortcutTarget::App { app_instance_id } if app_instance_id == app)).map(|(l, _)| l));
            }
            Err(SystemConfigError::KeyNotFound(_)) => {}
            Err(e) => return Err(unavailable(e)),
        }
        Ok(labels.iter().flat_map(|l| if l == "_" { vec![zone.to_string()] } else { vec![format!("{l}.{zone}"), format!("{l}-{zone}")] }).collect())
    }
}

/// A garden App as the standalone config describes it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StaticGardenApp {
    /// Zone users the App lets in besides its owner.
    #[serde(default)]
    pub users: Vec<String>,
    /// Anonymous visitors too (the `guest` group).
    #[serde(default)]
    pub guest: bool,
    #[serde(default)]
    pub hosts: Vec<String>,
}

/// Standalone mode: installed garden Apps by AppInstanceId.
#[derive(Default)]
pub struct StaticGardenApps(pub HashMap<String, StaticGardenApp>);

#[async_trait]
impl GardenApps for StaticGardenApps {
    async fn installed(&self, app: &AppInstanceId) -> HsResult<bool> {
        Ok(self.0.contains_key(&app.to_string()))
    }

    async fn allows(&self, app: &AppInstanceId, user: Option<&str>) -> HsResult<bool> {
        Ok(self.0.get(&app.to_string()).is_some_and(|a| a.guest || user.is_some_and(|u| u == app.owner_user_id() || a.users.iter().any(|x| x == u))))
    }

    async fn hosts(&self, app: &AppInstanceId, _zone: &str) -> HsResult<Vec<String>> {
        Ok(self.0.get(&app.to_string()).map(|a| a.hosts.clone()).unwrap_or_default())
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Spider {
    language: String,
    sources: Vec<SpiderSource>,
    upgrades: Vec<Upgrade>,
    reading: Option<Reading>,
    gardens: HashMap<String, Grant>,
    updated_at: i64,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct SpiderSource {
    id: String,
    title: String,
    home_url: String,
    lang: String,
    kind: String,
    needs: String,
    state: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Upgrade {
    source: Option<String>,
    state: String,
}

#[derive(Debug, Deserialize)]
struct Reading {
    #[serde(default = "enabled")]
    enabled: bool,
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Grant {
    title: String,
    sources: Vec<String>,
    login: bool,
}

impl Spider {
    fn reading_enabled(&self) -> bool {
        self.reading.as_ref().is_none_or(|r| r.enabled)
    }

    fn grant(&self, app: &AppInstanceId) -> Option<Grant> {
        self.gardens.iter().find(|(k, _)| AppInstanceId::from_str(k).is_ok_and(|id| id == *app)).map(|(_, g)| g.clone())
    }
}

/// PSP §3.1's display state: paused, an open upgrade request, preparing / failed as the library
/// says, else the feed's own state (`preparing` without a feed).
fn display_state(source: &SpiderSource, spider: &Spider, feed: Option<&Value>) -> String {
    if source.state == "paused" {
        return "paused".into();
    }
    if spider.upgrades.iter().any(|u| u.state == "open" && u.source.as_deref() == Some(source.id.as_str())) {
        return "needs_upgrade".into();
    }
    if source.state == "preparing" || source.state == "failed" {
        return source.state.clone();
    }
    feed.and_then(|f| f["status"]["state"].as_str()).unwrap_or("preparing").to_string()
}

fn valid_source_id(id: &str) -> bool {
    (1..=48).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !id.starts_with('-') && !id.ends_with('-')
}

fn valid_article(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_img_name(name: &str) -> bool {
    let Some((hash, ext)) = name.split_once('.') else { return false };
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && (1..=5).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// A library image key as the garden sees it: `_data/img/<sha256>.<ext>` → `img/<sha256>.<ext>`;
/// anything else is not given.
fn img_ref(value: &mut Value) {
    if value.is_null() {
        return;
    }
    *value = match value.as_str().and_then(|k| k.strip_prefix(IMG_PREFIX)).filter(|n| valid_img_name(n)) {
        Some(name) => json!(format!("img/{name}")),
        None => Value::Null,
    };
}

fn image_mime(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        _ => "application/octet-stream",
    }
}

/// PSP §3.6: 1–50 records of exactly `article`, `source`, `opened_at`, `dwell_ms`, `max_scroll`.
fn check_read_batch(body: &[u8]) -> Result<(), &'static str> {
    if body.len() > MAX_READ_BYTES {
        return Err("at most 16 KiB");
    }
    let batch: Value = serde_json::from_slice(body).map_err(|_| "not JSON")?;
    let records = batch.as_array().ok_or("not an array")?;
    if records.is_empty() || records.len() > MAX_READ_RECORDS {
        return Err("1–50 records");
    }
    for record in records {
        let fields = record.as_object().ok_or("a record is an object")?;
        if fields.len() != 5 {
            return Err("a record has article, source, opened_at, dwell_ms and max_scroll only");
        }
        fields.get("article").and_then(Value::as_str).filter(|a| valid_article(a)).ok_or("article")?;
        fields.get("source").and_then(Value::as_str).filter(|s| valid_source_id(s)).ok_or("source")?;
        fields.get("opened_at").filter(|v| v.is_u64()).ok_or("opened_at")?;
        fields.get("dwell_ms").filter(|v| v.is_u64()).ok_or("dwell_ms")?;
        fields.get("max_scroll").filter(|v| v.is_u64()).and_then(Value::as_u64).filter(|v| *v <= 100).ok_or("max_scroll")?;
    }
    Ok(())
}

/// UTC `yyyymmdd` of a millisecond time.
fn utc_day(ms: i64) -> String {
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}")
}

/// A ULID: 48 bits of milliseconds and 80 random bits, 26 Crockford base32 characters.
fn ulid(ms: i64) -> String {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let value = ((ms as u128 & ((1 << 48) - 1)) << 80) | (rand::random::<u128>() & ((1 << 80) - 1));
    (0..26).rev().map(|i| ALPHABET[((value >> (i * 5)) & 31) as usize] as char).collect()
}

fn not_found() -> HsError {
    HsError::NotFound("homestation.garden.notFound".into())
}

fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|v| v.split(',').any(|t| t.trim() == etag || t.trim() == "*"))
}

fn with_cache(mut response: Response, etag: &str, cache_control: &'static str) -> Response {
    let h = response.headers_mut();
    if let Ok(v) = HeaderValue::from_str(etag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
    response
}

/// JSON with an ETag of its bytes, revalidated every time (`no-cache`).
fn json_ok(headers: &HeaderMap, value: &Value) -> Response {
    let body = serde_json::to_vec(value).unwrap_or_default();
    let etag = format!("\"{}\"", &hex::encode(Sha256::digest(&body))[..32]);
    if matches_etag(headers, &etag) {
        return with_cache(StatusCode::NOT_MODIFIED.into_response(), &etag, "no-cache");
    }
    with_cache(([(header::CONTENT_TYPE, JSON)], body).into_response(), &etag, "no-cache")
}

fn request_hosts(headers: &HeaderMap) -> Vec<String> {
    [header::HOST.as_str(), "x-forwarded-host"]
        .iter()
        .filter_map(|h| headers.get(*h).and_then(|v| v.to_str().ok()))
        .filter_map(|h| url::Url::parse(&format!("http://{}", h.trim())).ok())
        .filter_map(|u| u.host_str().map(str::to_ascii_lowercase))
        .collect()
}

fn origin_host(origin: &str) -> Option<String> {
    let url = url::Url::parse(origin).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    url.host_str().map(str::to_ascii_lowercase)
}

/// The visitor: the owner, another zone user, or someone without a zone account (anonymous,
/// another zone's External session, an Agent), who is judged as a guest of the App.
enum Visitor {
    Owner,
    Other(Option<String>),
}

async fn visitor(state: &AppState, station: &Station, headers: &HeaderMap) -> HsResult<Visitor> {
    let Some(value) = headers.get(header::AUTHORIZATION) else { return Ok(Visitor::Other(None)) };
    let token = value
        .to_str()
        .ok()
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| HsError::Unauthorized("unsupported authorization scheme".into()))?;
    let caller = state.host.auth.authenticate(token).await?;
    if caller.did == station.owner() {
        return Ok(Visitor::Owner);
    }
    Ok(Visitor::Other(state.host.users.by_did(&caller.did).await.filter(|u| !u.is_agent()).map(|u| u.user)))
}

struct Garden {
    station: Arc<Station>,
    app: AppInstanceId,
    spider: Spider,
    grant: Grant,
    owner: bool,
}

impl Garden {
    /// A source this visitor may read through this garden.
    fn readable(&self, id: &str) -> Option<&SpiderSource> {
        if !self.grant.sources.iter().any(|s| s == id) {
            return None;
        }
        let source = self.spider.sources.iter().find(|s| s.id == id)?;
        (self.owner || source.needs != "login" || self.grant.login).then_some(source)
    }

    async fn sources_json(&self) -> HsResult<Value> {
        let mut sources = Vec::new();
        let mut updated_at = self.spider.updated_at;
        for id in &self.grant.sources {
            let Some(source) = self.readable(id).filter(|s| valid_source_id(&s.id)) else { continue };
            let feed = read_json(&self.station, &format!("_data/feed/{id}.json")).await?;
            if let Some(feed) = &feed {
                updated_at = updated_at.max(feed["updated_at"].as_i64().unwrap_or(0));
            }
            sources.push(json!({
                "id": source.id,
                "title": source.title,
                "home_url": source.home_url,
                "lang": source.lang,
                "kind": source.kind,
                "state": display_state(source, &self.spider, feed.as_ref()),
                "checked_at": feed.as_ref().map(|f| f["status"]["checked_at"].clone()).unwrap_or(Value::Null),
            }));
        }
        let title = if self.grant.title.is_empty() { self.app.app_id().to_string() } else { self.grant.title.clone() };
        Ok(json!({
            "schema": "buckyos.garden.sources/1",
            "title": title,
            "language": self.spider.language,
            "reading": self.owner && self.spider.reading_enabled(),
            "sources": sources,
            "updated_at": updated_at,
        }))
    }

    async fn feed_json(&self, id: &str) -> HsResult<Value> {
        self.readable(id).ok_or_else(not_found)?;
        let mut feed = read_json(&self.station, &format!("_data/feed/{id}.json")).await?.ok_or_else(not_found)?;
        for item in feed.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(image) = item.get_mut("image") {
                img_ref(image);
            }
        }
        Ok(feed)
    }

    async fn article_json(&self, id: &str) -> HsResult<Value> {
        let mut article = read_json(&self.station, &format!("_data/a/{id}.json")).await?.ok_or_else(not_found)?;
        self.readable(article["source"].as_str().unwrap_or_default()).ok_or_else(not_found)?;
        for block in article.get_mut("blocks").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(src) = block.get_mut("src") {
                img_ref(src);
            }
        }
        if let Some(thumb) = article.get_mut("thumb") {
            img_ref(thumb);
        }
        for image in article.get_mut("images").and_then(Value::as_object_mut).into_iter().flat_map(|m| m.values_mut()) {
            if let Some(key) = image.get_mut("key") {
                img_ref(key);
            }
        }
        Ok(article)
    }

    /// HomeStation's events (scan `in_event` relations) with the members that are articles of
    /// readable sources; an event left without one is not listed.
    async fn events_json(&self) -> HsResult<Value> {
        let events = self.station.events(0, crate::scan::MAX_EVENTS as usize).await?;
        let members: Vec<String> = events.iter().flat_map(|e| e.members.iter().map(|m| m.obj_id.clone())).collect();
        let articles: HashMap<String, (String, String, String, i64)> = self
            .station
            .db
            .call(move |c| {
                let mut out = HashMap::new();
                for id in members {
                    let Some(path) = crate::spider::spider_path(c, &id)? else { continue };
                    let (Some(source), Some(article)) = (path["source"].as_str(), path["article"].as_str()) else { continue };
                    let feed = crate::objects::get_feed(c, &id)?;
                    let title = feed.as_ref().and_then(|f| f.content.as_ref()).and_then(|c| c.title.clone()).unwrap_or_default();
                    let at = feed.map(|f| f.iat as i64 * 1000).unwrap_or(0);
                    out.insert(id, (source.to_string(), article.to_string(), title, at));
                }
                Ok(out)
            })
            .await?;
        let mut out = Vec::new();
        let mut updated_at = 0;
        for event in events {
            let listed: Vec<Value> = event
                .members
                .iter()
                .filter_map(|m| {
                    let (source, article, title, at) = articles.get(&m.obj_id)?;
                    self.readable(source)?;
                    Some(json!({ "id": article, "adds": m.adds, "title": title, "source": source, "at": at }))
                })
                .collect();
            if listed.is_empty() {
                continue;
            }
            updated_at = updated_at.max(event.updated_at);
            out.push(json!({ "id": event.id, "title": event.title, "summary": event.summary, "articles": listed, "updated_at": event.updated_at }));
        }
        Ok(json!({ "schema": "buckyos.garden.events/1", "events": out, "updated_at": updated_at }))
    }

    /// An image of the library: given when any source of this garden is readable to the
    /// visitor (the name is a content hash, a known risk).
    async fn image(&self, name: &str, headers: &HeaderMap) -> HsResult<Response> {
        if !valid_img_name(name) || !self.grant.sources.iter().any(|s| self.readable(s).is_some()) {
            return Err(not_found());
        }
        let binding = binding(&self.station, &format!("{IMG_PREFIX}{name}")).await?.ok_or_else(not_found)?;
        let obj_id = binding.obj_id.clone().ok_or_else(not_found)?;
        let etag = format!("\"{obj_id}\"");
        const IMMUTABLE: &str = "private, max-age=31536000, immutable";
        if matches_etag(headers, &etag) {
            return Ok(with_cache(StatusCode::NOT_MODIFIED.into_response(), &etag, IMMUTABLE));
        }
        let (reader, len) = self.station.store.open_file(&obj_id).await?.ok_or_else(not_found)?;
        let mime = binding.content_type.filter(|m| m.starts_with("image/")).unwrap_or_else(|| image_mime(name.rsplit('.').next().unwrap_or_default()).to_string());
        let mut response = Response::new(Body::new(named_store::chunk_reader_to_body(reader, len)));
        let h = response.headers_mut();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
        h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        Ok(with_cache(response, &etag, IMMUTABLE))
    }

    async fn get(&self, rest: &str, headers: &HeaderMap) -> HsResult<Response> {
        let value = match rest.split_once('/') {
            None if rest == "sources.json" => self.sources_json().await?,
            None if rest == "events.json" => self.events_json().await?,
            Some(("feed", file)) => self.feed_json(file.strip_suffix(".json").filter(|id| valid_source_id(id)).ok_or_else(not_found)?).await?,
            Some(("a", file)) => self.article_json(file.strip_suffix(".json").filter(|id| valid_article(id)).ok_or_else(not_found)?).await?,
            Some(("img", name)) => return self.image(name, headers).await,
            _ => return Err(not_found()),
        };
        Ok(json_ok(headers, &value))
    }

    /// `POST _read` (PSP §3.6): the owner's batch, written as is under `_read/<yyyymmdd>/<ulid>.json`
    /// for 90 days; nothing is written while reading records are off.
    async fn record_reads(&self, body: &[u8]) -> HsResult<Response> {
        check_read_batch(body).map_err(|e| bad(format!("homestation.garden.readBatch: {e}")))?;
        if self.spider.reading_enabled() {
            let now = now_ms();
            let req = PutRequest {
                key: format!("_read/{}/{}.json", utc_day(now), ulid(now)),
                content_type: Some("application/json".into()),
                expires_at: Some(now + READ_TTL_MS),
                ..Default::default()
            };
            let bucket = self.station.bucket(HOMESTATION_BUCKET_SPIDER)?;
            self.station.store.buckets().await?.put_bytes(self.station.store.named(), &bucket, req, body).await.map_err(bucket_err)?;
        }
        Ok(StatusCode::NO_CONTENT.into_response())
    }
}

async fn binding(station: &Station, key: &str) -> HsResult<Option<Binding>> {
    let bucket = station.bucket(HOMESTATION_BUCKET_SPIDER)?;
    match station.store.buckets().await?.get(&bucket, key, None).await {
        Ok(binding) if !binding.is_delete_marker => Ok(Some(binding)),
        Ok(_) => Ok(None),
        Err(e) if buckyos_api::is_no_such_key(&e) => Ok(None),
        Err(e) => Err(bucket_err(e)),
    }
}

/// A JSON file of the library; a missing key, content or unreadable JSON is `None`.
async fn read_json(station: &Station, key: &str) -> HsResult<Option<Value>> {
    let Some(obj_id) = binding(station, key).await?.and_then(|b| b.obj_id) else { return Ok(None) };
    Ok(station.store.read_file(&obj_id).await?.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

fn preflight() -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    let h = response.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, OPTIONS"));
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("Authorization, Content-Type"));
    h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    response
}

#[allow(clippy::too_many_arguments)]
async fn handle(state: &AppState, method: &Method, user: &str, app: &str, rest: &str, headers: &HeaderMap, body: &[u8], cors: &mut Option<HeaderValue>) -> HsResult<Response> {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::to_string);
    let origin_host = origin.as_deref().and_then(origin_host);
    let same_host = origin_host.as_ref().is_some_and(|h| request_hosts(headers).contains(h));
    if same_host {
        *cors = origin.as_deref().and_then(|o| HeaderValue::from_str(o).ok());
    }
    let station = state.host.station(user).await?.ok_or_else(not_found)?;
    let app = AppInstanceId::from_str(app).ok().filter(|a| a.owner_user_id() == user).ok_or_else(not_found)?;
    let apps = state.host.garden_apps().ok_or_else(|| HsError::Unavailable("no garden Apps here".into()))?;
    let spider: Spider = read_json(&station, SPIDER_KEY).await?.and_then(|v| serde_json::from_value(v).ok()).ok_or_else(not_found)?;
    let grant = spider.grant(&app).ok_or_else(not_found)?;
    if !apps.installed(&app).await? {
        return Err(not_found());
    }
    let origin_ok = match (&origin, &origin_host) {
        (None, _) => true,
        _ if same_host => true,
        (Some(origin), Some(host)) => {
            let ok = apps.hosts(&app, &station.cfg.zone).await?.iter().any(|h| h.eq_ignore_ascii_case(host));
            if ok {
                *cors = HeaderValue::from_str(origin).ok();
            }
            ok
        }
        _ => false,
    };
    let bad_origin = || HsError::Forbidden("homestation.garden.origin".into());
    if *method == Method::OPTIONS {
        return if origin_ok { Ok(preflight()) } else { Err(bad_origin()) };
    }
    let visitor = visitor(state, &station, headers).await?;
    let owner = matches!(visitor, Visitor::Owner);
    if let Visitor::Other(user) = &visitor {
        if !apps.allows(&app, user.as_deref()).await? {
            return Err(HsError::Forbidden("homestation.garden.notAllowed".into()));
        }
    }
    let garden = Garden { station, app, spider, grant, owner };
    match method {
        &Method::POST if rest == "_read" => {
            if !owner {
                return Err(HsError::Forbidden("homestation.garden.ownerOnly".into()));
            }
            if !origin_ok {
                return Err(bad_origin());
            }
            garden.record_reads(body).await
        }
        &Method::GET | &Method::HEAD => {
            let response = garden.get(rest, headers).await?;
            if !origin_ok {
                return Err(bad_origin());
            }
            Ok(response)
        }
        _ => Ok(StatusCode::METHOD_NOT_ALLOWED.into_response()),
    }
}

/// `/home/<user>/garden/<AppInstanceId>/<rest>`.
pub async fn serve(State(state): State<AppState>, method: Method, Path((user, app, rest)): Path<(String, String, String)>, headers: HeaderMap, body: Bytes) -> Response {
    let mut cors = None;
    let mut response = handle(&state, &method, &user, &app, &rest, &headers, &body, &mut cors).await.unwrap_or_else(error_response);
    let h = response.headers_mut();
    h.insert(header::VARY, HeaderValue::from_static("Origin, Authorization"));
    if let Some(origin) = cors {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        h.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_ulids() {
        assert_eq!(utc_day(0), "19700101");
        assert_eq!(utc_day(1_764_003_000_000), "20251124");
        assert_eq!(utc_day(951_782_400_000), "20000229");
        let id = ulid(1_764_003_000_000);
        assert_eq!(id.len(), 26);
        assert!(id.bytes().all(|b| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&b)));
        assert_eq!(&id[..10], &ulid(1_764_003_000_000)[..10]);
        assert!(id[..10] < ulid(1_764_003_000_001)[..10], "the time part sorts");
    }

    #[test]
    fn read_batches_are_checked_whole() {
        let one = r#"[{"article":"7eec8758d56a244a","source":"news-yahoo-co-jp","opened_at":1764003000000,"dwell_ms":42000,"max_scroll":100}]"#;
        assert!(check_read_batch(one.as_bytes()).is_ok());
        let fixture = include_str!("../../../../test/opendan/fixtures/site/read_batch.json");
        assert!(check_read_batch(fixture.as_bytes()).is_ok());
        for broken in [
            "[]",
            "{}",
            "not json",
            r#"[{"article":"7EEC8758D56A244A","source":"s","opened_at":1,"dwell_ms":1,"max_scroll":1}]"#,
            r#"[{"article":"7eec8758d56a244a","source":"-s","opened_at":1,"dwell_ms":1,"max_scroll":1}]"#,
            r#"[{"article":"7eec8758d56a244a","source":"s","opened_at":-1,"dwell_ms":1,"max_scroll":1}]"#,
            r#"[{"article":"7eec8758d56a244a","source":"s","opened_at":1,"dwell_ms":1.5,"max_scroll":1}]"#,
            r#"[{"article":"7eec8758d56a244a","source":"s","opened_at":1,"dwell_ms":1,"max_scroll":101}]"#,
            r#"[{"article":"7eec8758d56a244a","source":"s","opened_at":1,"dwell_ms":1}]"#,
            r#"[{"article":"7eec8758d56a244a","source":"s","opened_at":1,"dwell_ms":1,"max_scroll":1,"url":"x"}]"#,
        ] {
            assert!(check_read_batch(broken.as_bytes()).is_err(), "{broken}");
        }
        let many = format!("[{}]", vec![r#"{"article":"7eec8758d56a244a","source":"s","opened_at":1,"dwell_ms":1,"max_scroll":1}"#; 51].join(","));
        assert!(check_read_batch(many.as_bytes()).is_err());
        assert!(check_read_batch(&vec![b' '; MAX_READ_BYTES + 1]).is_err());
    }

    #[test]
    fn only_library_images_are_given() {
        let hash = "a1".repeat(32);
        let mut v = json!(format!("_data/img/{hash}.jpg"));
        img_ref(&mut v);
        assert_eq!(v, json!(format!("img/{hash}.jpg")));
        for other in ["_data/a/0123456789abcdef.json", "_data/img/../spider.json", "https://example.com/a.jpg", "_data/img/abc.jpg"] {
            let mut v = json!(other);
            img_ref(&mut v);
            assert_eq!(v, Value::Null, "{other}");
        }
        let mut v = Value::Null;
        img_ref(&mut v);
        assert_eq!(v, Value::Null);
    }
}
