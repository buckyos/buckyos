//! Spider (§5.6, §7.5): RSS/Atom and web pages become private captures — local candidate
//! objects without an entry, never in the stream. Selected link cards get an HTML snapshot
//! wrapped by a new local object (§18.1 step 4). Session credentials never enter objects.

use crate::error::{bad, HsError, HsResult};
use crate::ingress::add_candidate;
use crate::objects::{get_object, index_feed, put_object, StoredObject};
use crate::protocol::*;
use crate::{new_id, now_ms, now_s, Station};
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::OnceLock;

const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
/// Largest preview picture taken from a page (`og:image`, F4).
const MAX_COVER_BYTES: usize = 5 * 1024 * 1024;
const MAX_ITEMS_PER_CRAWL: usize = 20;
const MAX_CAPTURE_BYTES: usize = 64 * 1024;

/// Where a Spider capture came from (`capture.put`'s `spider`).
#[derive(Debug, Clone, serde::Deserialize)]
pub struct SpiderRef {
    pub source: String,
    #[serde(default)]
    pub source_title: String,
    pub needs: String,
    pub article: String,
    pub url: String,
}

/// The noun object a capture wraps (`capture.put`'s `wrapped`).
#[derive(Debug, Clone, serde::Deserialize)]
pub struct WrappedRecord {
    pub obj_type: String,
    pub object: Value,
}

impl SpiderRef {
    fn check(&self) -> HsResult<()> {
        if self.source.trim().is_empty() || self.source.len() > 128 || self.source_title.chars().count() > 200 {
            return Err(bad("homestation.capture.source"));
        }
        if !["http", "browser", "login"].contains(&self.needs.as_str()) {
            return Err(bad("homestation.capture.needs: http, browser or login"));
        }
        if self.article.len() != 16 || !self.article.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad("homestation.capture.article: 16 hex digits"));
        }
        if !is_http_url(&self.url) {
            return Err(bad("homestation.capture.url"));
        }
        Ok(())
    }
}

/// The Spider path of a capture (`{transport: 'spider', source, source_title, needs, article, url}`), if it came by `capture.put`.
pub fn spider_path(conn: &crate::db::Conn, obj_id: &str) -> HsResult<Option<Value>> {
    let paths: Option<String> = conn.query_row("SELECT source_paths FROM candidates WHERE obj_id=?1 AND owner=?2", params![obj_id, conn.owner], |r| r.get(0)).optional()?;
    Ok(paths
        .and_then(|p| serde_json::from_str::<Vec<Value>>(&p).ok())
        .and_then(|paths| paths.into_iter().find(|p| p.get("transport").and_then(Value::as_str) == Some("spider"))))
}

/// Display name of where an Inbox object came from: the Spider's `source_title`, else the
/// HomeStation source it came through (by id, by sender DID, or the label it was pulled under).
pub fn source_name(conn: &crate::db::Conn, obj_id: &str) -> HsResult<Option<String>> {
    let paths: Option<String> = conn.query_row("SELECT source_paths FROM candidates WHERE obj_id=?1 AND owner=?2", params![obj_id, conn.owner], |r| r.get(0)).optional()?;
    let paths: Vec<Value> = paths.and_then(|p| serde_json::from_str(&p).ok()).unwrap_or_default();
    let text = |path: &Value, key: &str| path.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    if let Some(title) = paths.iter().filter(|p| p.get("transport").and_then(Value::as_str) == Some("spider")).find_map(|p| text(p, "source_title")) {
        return Ok(Some(title));
    }
    for path in &paths {
        let by_id = text(path, "subscription_id").map(|id| ("id", id));
        let by_did = text(path, "sender").map(|did| ("did", did));
        for (column, value) in by_id.into_iter().chain(by_did) {
            let name: Option<String> = conn
                .query_row(&format!("SELECT name FROM sources WHERE {column}=?1 AND owner=?2"), params![value, conn.owner], |r| r.get(0))
                .optional()?;
            if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
                return Ok(Some(name));
            }
        }
        if let Some(label) = text(path, "label") {
            return Ok(Some(label));
        }
    }
    Ok(None)
}

/// `new` corrects `old`: `old` leaves the Inbox as replaced, `new` takes its place in every
/// list (marked `corrected_from`) and its relations and verdicts. False when `old` is unknown.
fn correct(tx: &crate::db::Conn, old: &str, new: &str, now: i64) -> HsResult<bool> {
    let row: Option<(String, Option<i64>)> = tx
        .query_row("SELECT selection, related_at FROM candidates WHERE obj_id=?1 AND owner=?2", params![old, tx.owner], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let listed = tx.query_row("SELECT 1 FROM reading WHERE obj_id=?1 AND owner=?2 LIMIT 1", params![old, tx.owner], |_| Ok(())).optional()?.is_some();
    let Some((selection, related_at)) = row.or_else(|| listed.then(|| (String::new(), None))) else { return Ok(false) };
    tx.execute(
        "UPDATE candidates SET selection='dropped', reason='replaced', replaced_by=?2, updated_at=?3 WHERE obj_id=?1 AND owner=?4",
        params![old, new, now, tx.owner],
    )?;
    if selection == "admitted" {
        tx.execute("UPDATE candidates SET selection='admitted', updated_at=?2 WHERE obj_id=?1 AND owner=?3", params![new, now, tx.owner])?;
        tx.execute(
            "INSERT OR IGNORE INTO admission_history(owner, obj_id, first_admitted_at) SELECT owner, ?2, first_admitted_at FROM admission_history WHERE owner=?3 AND obj_id=?1",
            params![old, new, tx.owner],
        )?;
    }
    tx.execute("UPDATE candidates SET related_at=?2 WHERE obj_id=?1 AND owner=?3", params![new, related_at, tx.owner])?;
    tx.execute(
        "INSERT OR IGNORE INTO reading(owner, list, obj_id, admitted_at, order_key, reason, resources, topics, rule_id, why, corrected_from)
         SELECT owner, list, ?2, admitted_at, order_key, reason, resources, topics, rule_id, why, ?1 FROM reading WHERE owner=?3 AND obj_id=?1",
        params![old, new, tx.owner],
    )?;
    tx.execute("DELETE FROM reading WHERE owner=?1 AND obj_id=?2", params![tx.owner, old])?;
    crate::scan::move_object(tx, old, new)?;
    Ok(true)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FeedItem {
    pub title: String,
    pub link: String,
    pub summary: String,
    pub author: Option<String>,
}

fn re(pattern: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}

pub fn decode_entities(s: &str) -> String {
    static NUM: OnceLock<Regex> = OnceLock::new();
    let s = s
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");
    let s = re(r"&#(x?[0-9a-fA-F]+);", &NUM)
        .replace_all(&s, |caps: &regex::Captures| {
            let v = &caps[1];
            let code = if let Some(hex) = v.strip_prefix('x') { u32::from_str_radix(hex, 16).ok() } else { v.parse().ok() };
            code.and_then(char::from_u32).map(|c| c.to_string()).unwrap_or_default()
        })
        .to_string();
    s.replace("&amp;", "&")
}

fn strip_cdata(s: &str) -> &str {
    let t = s.trim();
    t.strip_prefix("<![CDATA[").and_then(|x| x.strip_suffix("]]>")).unwrap_or(t)
}

pub fn html_to_text(html: &str) -> String {
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    static WS: OnceLock<Regex> = OnceLock::new();
    let s = re(r"(?is)<(script|style|noscript)[^>]*>.*?</(script|style|noscript)>", &SCRIPT).replace_all(html, " ");
    let s = re(r"(?s)<[^>]*>", &TAG).replace_all(&s, " ");
    let s = decode_entities(&s);
    re(r"\s+", &WS).replace_all(&s, " ").trim().to_string()
}

fn tag_text(block: &str, names: &[&str]) -> Option<String> {
    for name in names {
        let pattern = format!(r"(?is)<{0}(?:\s[^>]*)?>(.*?)</{0}>", regex::escape(name));
        if let Ok(r) = Regex::new(&pattern) {
            if let Some(c) = r.captures(block) {
                let v = html_to_text(&decode_entities(strip_cdata(&c[1])));
                if !v.is_empty() {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn truncate(s: &str, n: usize) -> String {
    let mut out: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        out.push('…');
    }
    out
}

/// RSS 2.0 `<item>` and Atom `<entry>`; resolves relative links against `base`.
pub fn parse_feed(xml: &str, base: &str) -> Vec<FeedItem> {
    static ITEM: OnceLock<Regex> = OnceLock::new();
    static ATOM_LINK: OnceLock<Regex> = OnceLock::new();
    let items = re(r"(?is)<(item|entry)(?:\s[^>]*)?>(.*?)</(item|entry)>", &ITEM);
    let atom_link = re(r#"(?is)<link\b([^>]*)/?>"#, &ATOM_LINK);
    let base_url = url::Url::parse(base).ok();
    let mut out = Vec::new();
    for caps in items.captures_iter(xml) {
        let block = &caps[2];
        let title = tag_text(block, &["title"]).unwrap_or_default();
        let mut link = tag_text(block, &["link"]).unwrap_or_default();
        if link.is_empty() {
            for l in atom_link.captures_iter(block) {
                let attrs = &l[1];
                let rel_ok = !attrs.contains("rel=") || attrs.contains("rel=\"alternate\"") || attrs.contains("rel='alternate'");
                if let Some(href) = attr(attrs, "href") {
                    if rel_ok {
                        link = href;
                        break;
                    }
                }
            }
        }
        if let (Some(base), false) = (&base_url, link.is_empty()) {
            if let Ok(abs) = base.join(&link) {
                link = abs.to_string();
            }
        }
        if title.is_empty() || !is_http_url(&link) {
            continue;
        }
        let summary = tag_text(block, &["description", "summary", "content", "content:encoded"]).unwrap_or_default();
        let author = tag_text(block, &["dc:creator", "author"]).map(|a| truncate(&a, 80));
        out.push(FeedItem { title: truncate(&title, 120), link, summary: truncate(&summary, 280), author });
    }
    out
}

fn attr(attrs: &str, name: &str) -> Option<String> {
    let pattern = format!(r#"(?is)\b{}\s*=\s*["']([^"']*)["']"#, regex::escape(name));
    Regex::new(&pattern).ok()?.captures(attrs).map(|c| decode_entities(&c[1]))
}

pub fn is_feed_document(body: &str) -> bool {
    let head: String = body.chars().take(2048).collect::<String>().to_lowercase();
    head.contains("<rss") || head.contains("<feed") || head.contains("<rdf:rdf")
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PagePreview {
    pub title: String,
    pub summary: String,
    pub feed_url: Option<String>,
    pub site_name: Option<String>,
    /// The page's `og:image` (or `twitter:image`), absolute.
    pub image_url: Option<String>,
    /// That picture stored as a `cyfile` in `scratch`.
    pub cover: Option<String>,
}

pub fn preview_of_html(html: &str, base: &str) -> PagePreview {
    static META: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    let mut preview = PagePreview::default();
    for m in re(r"(?is)<meta\b([^>]*)>", &META).captures_iter(html) {
        let attrs = &m[1];
        let key = attr(attrs, "property").or_else(|| attr(attrs, "name")).unwrap_or_default().to_lowercase();
        let Some(content) = attr(attrs, "content") else { continue };
        match key.as_str() {
            "og:title" | "twitter:title" if preview.title.is_empty() => preview.title = truncate(&content, 120),
            "og:description" | "description" | "twitter:description" if preview.summary.is_empty() => preview.summary = truncate(&content, 280),
            "og:site_name" => preview.site_name = Some(content),
            "og:image" | "og:image:url" | "og:image:secure_url" | "twitter:image" | "twitter:image:src" if preview.image_url.is_none() => {
                preview.image_url = url::Url::parse(base).ok().and_then(|b| b.join(content.trim()).ok()).map(|u| u.to_string()).filter(|u| is_http_url(u));
            }
            _ => {}
        }
    }
    if preview.title.is_empty() {
        preview.title = tag_text(html, &["title"]).map(|t| truncate(&t, 120)).unwrap_or_default();
    }
    for l in re(r"(?is)<link\b([^>]*)>", &LINK).captures_iter(html) {
        let attrs = &l[1];
        let t = attr(attrs, "type").unwrap_or_default().to_lowercase();
        if attr(attrs, "rel").is_some_and(|r| r.to_lowercase().contains("alternate")) && (t.contains("rss") || t.contains("atom")) {
            if let Some(href) = attr(attrs, "href") {
                preview.feed_url = url::Url::parse(base).ok().and_then(|b| b.join(&href).ok()).map(|u| u.to_string());
                break;
            }
        }
    }
    preview
}

impl Station {
    pub async fn fetch_text(&self, url: &str) -> HsResult<(String, String)> {
        if !is_http_url(url) {
            return Err(bad("only http(s) URLs can be fetched"));
        }
        let response = self.http.get(url).send().await.map_err(|e| HsError::Unavailable(format!("fetch {url}: {e}")))?;
        if !response.status().is_success() {
            return Err(HsError::Unavailable(format!("fetch {url}: HTTP {}", response.status())));
        }
        let content_type = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        if response.content_length().unwrap_or(0) as usize > MAX_PAGE_BYTES {
            return Err(HsError::Unavailable("page too large".into()));
        }
        let bytes = response.bytes().await.map_err(|e| HsError::Unavailable(e.to_string()))?;
        if bytes.len() > MAX_PAGE_BYTES {
            return Err(HsError::Unavailable("page too large".into()));
        }
        Ok((String::from_utf8_lossy(&bytes).to_string(), content_type))
    }

    pub async fn link_preview(&self, url: &str) -> HsResult<PagePreview> {
        let (body, _) = self.fetch_text(url).await?;
        let mut preview = preview_of_html(&body, url);
        if preview.title.is_empty() {
            preview.title = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| url.to_string());
        }
        if let Some(image) = preview.image_url.clone() {
            match self.fetch_cover(&image).await {
                Ok(cover) => preview.cover = Some(cover),
                Err(e) => log::info!("preview picture {image} of {url} not taken: {e}"),
            }
        }
        Ok(preview)
    }

    /// The page's preview picture as a `cyfile` (URLs are not content references, §5.5):
    /// images only, at most 5 MiB, kept in `scratch` until a post binds it.
    async fn fetch_cover(&self, url: &str) -> HsResult<String> {
        let response = self
            .http
            .get(url)
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| HsError::Unavailable(format!("fetch {url}: {e}")))?;
        if !response.status().is_success() {
            return Err(HsError::Unavailable(format!("fetch {url}: HTTP {}", response.status())));
        }
        let mime = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().split(';').next().unwrap_or_default().trim().to_lowercase();
        if !mime.starts_with("image/") {
            return Err(HsError::Unavailable(format!("not an image: {mime}")));
        }
        if response.content_length().unwrap_or(0) as usize > MAX_COVER_BYTES {
            return Err(HsError::Unavailable("picture too large".into()));
        }
        let mut data = Vec::new();
        let mut response = response;
        while let Some(chunk) = response.chunk().await.map_err(|e| HsError::Unavailable(e.to_string()))? {
            data.extend_from_slice(&chunk);
            if data.len() > MAX_COVER_BYTES {
                return Err(HsError::Unavailable("picture too large".into()));
            }
        }
        if data.is_empty() {
            return Err(HsError::Unavailable("empty picture".into()));
        }
        let ext = mime.strip_prefix("image/").unwrap_or("img").split('+').next().unwrap_or("img").replace("jpeg", "jpg");
        let name = format!("cover.{ext}");
        let (id, _) = self.store_file(&format!("covers/{}/{name}", new_id("c")), &name, &mime, data, Value::Null).await?;
        Ok(id)
    }

    /// Crawl an RSS or website source into private captures.
    pub async fn crawl_source(&self, source_id: &str) -> HsResult<usize> {
        let id = source_id.to_string();
        let (kind, url, name) = self
            .db
            .call(move |c| {
                Ok(c.query_row("SELECT kind, url, name FROM sources WHERE id=?1 AND owner=?2", params![id, c.owner], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?))
                })?)
            })
            .await?;
        let url = url.ok_or_else(|| bad("source has no URL"))?;
        let (body, _) = self.fetch_text(&url).await?;
        let items = if is_feed_document(&body) {
            parse_feed(&body, &url)
        } else {
            let preview = preview_of_html(&body, &url);
            vec![FeedItem { title: if preview.title.is_empty() { url.clone() } else { preview.title }, link: url.clone(), summary: preview.summary, author: preview.site_name }]
        };
        let source_kind = if kind == "rss" { "rss" } else { "web" };
        let mut added = 0;
        for item in items.into_iter().take(MAX_ITEMS_PER_CRAWL) {
            if self.capture_link(&item, source_kind, source_id, &name, kind == "website").await? {
                added += 1;
            }
        }
        let id = source_id.to_string();
        let now = now_ms();
        self.db
            .call(move |c| {
                c.execute("UPDATE sources SET last_success_at=?2, last_fetch_at=?2, last_error=NULL WHERE id=?1 AND owner=?3", params![id, now, c.owner])?;
                Ok(())
            })
            .await?;
        if added > 0 {
            self.bump(&["sources", "candidates"]);
        }
        Ok(added)
    }

    /// A link card capture (E06's precursor): local only, no entry. Websites are re-captured
    /// when their card changes; feed items once per URL.
    pub async fn capture_link(&self, item: &FeedItem, source_kind: &str, source_id: &str, label: &str, allow_update: bool) -> HsResult<bool> {
        let link = item.link.clone();
        let link2 = link.clone();
        let existing: Option<(String, String)> = self
            .db
            .call(move |c| {
                Ok(c.query_row(
                    "SELECT obj_id, body FROM objects WHERE local_only=1 AND obj_type=?1 AND json_extract(body, '$.source.original_url')=?2 AND owner=?3
                     ORDER BY received_at DESC LIMIT 1",
                    params![OBJ_TYPE_FEED, link2, c.owner],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
            })
            .await?;
        if let Some((_, body)) = &existing {
            let same = serde_json::from_str::<FeedObject>(body)
                .ok()
                .and_then(|f| f.content)
                .is_some_and(|c| c.title.as_deref() == Some(item.title.as_str()) && c.summary.as_deref().unwrap_or("") == item.summary);
            if !allow_update || same {
                return Ok(false);
            }
        }
        let obj = FeedObject {
            act: None,
            meta: Default::default(),
            kind: FeedKind::Post,
            comment_type: None,
            publisher: self.cfg.owner.clone(),
            iat: now_s(),
            nonce: Some(new_id("n")),
            entry: None,
            content: Some(FeedContent {
                title: Some(item.title.clone()),
                summary: (!item.summary.is_empty()).then(|| item.summary.clone()),
                ..FeedContent::new(FeedContentType::Link, None)
            }),
            wraps: None,
            references: vec![],
            tags: vec![],
            source: Some(FeedSource { kind: source_kind.into(), original_url: link, original_author: item.author.clone(), name: None, section: None, captured_at_ms: now_ms() as u64 }),
            link: Some(item.link.clone()),
            publication_category: None,
            base_on: None,
            mentions: None,
        };
        validate_feed_object(&obj).map_err(bad)?;
        self.store_capture(obj, json!({ "transport": "pull", "subscription_id": source_id, "label": label }), existing.map(|e| e.0)).await?;
        Ok(true)
    }

    async fn store_capture(&self, obj: FeedObject, path: Value, replaces: Option<String>) -> HsResult<String> {
        let body = obj.to_value();
        let (obj_id, _) = obj_id_of(OBJ_TYPE_FEED, &body).map_err(bad)?;
        let stored = StoredObject {
            obj_id: obj_id.clone(),
            obj_type: OBJ_TYPE_FEED.into(),
            body,
            jwt: None,
            signer: None,
            publisher: Some(self.cfg.owner.clone()),
            verified: true,
            local_only: true,
        };
        let owner = self.cfg.owner.clone();
        let now = now_ms();
        let id = obj_id.clone();
        self.db
            .call(move |c| {
                let tx = c.transaction()?;
                put_object(&tx, &stored, Some("spider"), now)?;
                index_feed(&tx, &id, &obj, false)?;
                add_candidate(&tx, &id, &owner, &path, true, now)?;
                if let Some(old) = replaces {
                    tx.execute(
                        "UPDATE candidates SET selection='dropped', reason='replaced', replaced_by=?2 WHERE obj_id=?1 AND selection!='admitted' AND owner=?3",
                        params![old, id, tx.owner],
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await?;
        self.wake.select.notify_one();
        Ok(obj_id)
    }

    /// `capture.put` (K4): a FeedObject shell the owner's Spider made. It goes into the Inbox
    /// only; the reading rules decide where it ends up. With `base_on` it corrects an earlier
    /// version: that one is dropped as replaced, takes its place in every list, and hands over
    /// its relations, event memberships and scan verdicts. A capture of a record wraps a noun
    /// object (`cyprod`, `cyevent`, …) that comes along as `wrapped` unless it is already here.
    pub async fn capture_put(&self, object: Value, spider: SpiderRef, wrapped: Option<WrappedRecord>) -> HsResult<Value> {
        let obj: FeedObject = serde_json::from_value(object).map_err(|e| bad(format!("homestation.capture.object: {e}")))?;
        validate_feed_object(&obj).map_err(bad)?;
        if obj.publisher != self.cfg.owner {
            return Err(bad("homestation.capture.publisher: the publisher is the owner"));
        }
        if obj.entry.is_some() {
            return Err(bad("homestation.capture.entry: a capture has no entry"));
        }
        spider.check()?;
        let record = self.wrapped_record(&obj, wrapped).await?;
        let body = obj.to_value();
        if serde_json::to_vec(&body)?.len() > MAX_CAPTURE_BYTES {
            return Err(bad("homestation.capture.tooLarge: at most 64 KiB"));
        }
        let (obj_id, _) = obj_id_of(OBJ_TYPE_FEED, &body).map_err(bad)?;
        let id = obj_id.clone();
        if self.db.call(move |c| Ok(get_object(c, &id)?.is_some())).await? {
            return Ok(json!({ "obj_id": obj_id, "state": "exists", "replaced": null }));
        }
        let excerpt = match (&obj.wraps, obj.content.as_ref().and_then(|c| c.text.as_ref())) {
            (Some(wraps), None) => match self.article_parts(wraps).await {
                Ok(Some((index, _))) => self.text_of(&index).await.ok().flatten().map(|t| t.chars().take(4000).collect::<String>()),
                _ => None,
            },
            _ => None,
        };
        let stored = StoredObject {
            obj_id: obj_id.clone(),
            obj_type: OBJ_TYPE_FEED.into(),
            body,
            jwt: None,
            signer: None,
            publisher: Some(self.cfg.owner.clone()),
            verified: true,
            local_only: true,
        };
        let path = json!({ "transport": "spider", "source": spider.source, "source_title": spider.source_title, "needs": spider.needs, "article": spider.article, "url": spider.url });
        let previous = obj.base_on.as_deref().map(normalize_obj_id);
        let owner = self.cfg.owner.clone();
        let now = now_ms();
        let id = obj_id.clone();
        let replaced = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                if let Some(record) = &record {
                    put_object(&tx, record, Some("spider"), now)?;
                }
                put_object(&tx, &stored, Some("spider"), now)?;
                index_feed(&tx, &id, &obj, false)?;
                if let Some(excerpt) = excerpt.filter(|e| !e.trim().is_empty()) {
                    tx.execute("UPDATE feed_index SET text = text || char(10) || ?1 WHERE obj_id=?2 AND owner=?3", params![excerpt, id, tx.owner])?;
                }
                add_candidate(&tx, &id, &owner, &path, true, now)?;
                let replaced = match previous {
                    Some(old) => correct(&tx, &old, &id, now)?.then_some(old),
                    None => None,
                };
                tx.commit()?;
                Ok(replaced)
            })
            .await?;
        self.wake.select.notify_one();
        self.bump(&["candidates", "reading"]);
        let state = if replaced.is_some() { "replaced" } else { "new" };
        Ok(json!({ "obj_id": obj_id, "state": state, "replaced": replaced }))
    }

    /// The noun object a capture wraps, checked against `wraps`; `None` when it wraps none or
    /// the record is already stored.
    async fn wrapped_record(&self, obj: &FeedObject, wrapped: Option<WrappedRecord>) -> HsResult<Option<StoredObject>> {
        let wraps = obj.wraps.as_deref().map(normalize_obj_id);
        let is_record = wraps.as_deref().and_then(obj_type_of).is_some_and(|t| crate::objects::is_record_type(&t));
        let Some(wrapped) = wrapped else {
            if let Some(wraps) = wraps.filter(|_| is_record) {
                if crate::objects::load_local(&self.db, &self.store, &wraps).await?.is_none() {
                    return Err(bad("homestation.capture.wrapped: the record it wraps comes along"));
                }
            }
            return Ok(None);
        };
        if !is_record {
            return Err(bad("homestation.capture.wrapped: only a record wrapped by the capture"));
        }
        if !crate::objects::is_record_type(&wrapped.obj_type) {
            return Err(bad("homestation.capture.wrapped: obj_type is cyprod, cyorder, cyevent, cymail or cyfoot"));
        }
        let (record_id, _) = crate::objects::check_record(&wrapped.obj_type, wrapped.object.clone()).map_err(|e| bad(format!("homestation.capture.wrapped: {e}")))?;
        if Some(&record_id) != wraps.as_ref() {
            return Err(bad("homestation.capture.wrapped: not the object it wraps"));
        }
        Ok(Some(StoredObject {
            obj_id: record_id,
            obj_type: wrapped.obj_type,
            body: wrapped.object,
            jwt: None,
            signer: None,
            publisher: Some(self.cfg.owner.clone()),
            verified: true,
            local_only: true,
        }))
    }

    /// `capture.held` (K5): which of these the owner still holds: a Feed Object in a reading list,
    /// saved, read later or liked, and everything such an object shows (#933: a picture card made
    /// from an article shows the article's picture). The Spider's cleanup keeps those.
    pub async fn capture_held(&self, obj_ids: Vec<String>) -> HsResult<Vec<String>> {
        if obj_ids.len() > 500 {
            return Err(bad("homestation.capture.tooMany: at most 500"));
        }
        self.db
            .call(move |c| {
                let mut kept = HashSet::new();
                let mut stmt = c.prepare(
                    "SELECT obj_id FROM reading WHERE owner=?1
                     UNION SELECT obj_id FROM personal WHERE owner=?1 AND (bookmark_on=1 OR read_later=1 OR like_entry IS NOT NULL)",
                )?;
                for id in stmt.query_map([c.owner], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()? {
                    if let Some(feed) = crate::objects::get_feed(c, &id)? {
                        kept.extend(crate::publish::shown_parts(c, &feed)?);
                    }
                    kept.insert(id);
                }
                let mut held = Vec::new();
                for id in obj_ids {
                    let id = normalize_obj_id(&id);
                    if kept.contains(&id) && !held.contains(&id) {
                        held.push(id);
                    }
                }
                Ok(held)
            })
            .await
    }

    /// Selected link-card captures get a snapshot: the page stored as a FileObject, wrapped by
    /// a new local object that replaces the card (§18.1). Returns the object to admit. The
    /// snapshot is a processing product (`scratch`, 7 days) until sharing the capture
    /// publishes it into `published`.
    pub async fn maybe_snapshot(&self, obj_id: &str) -> HsResult<String> {
        let id = obj_id.to_string();
        let stored = self.db.call(move |c| get_object(c, &id)).await?;
        let Some(stored) = stored else { return Ok(obj_id.to_string()) };
        if !stored.local_only || !self.cfg.spider_enabled {
            return Ok(obj_id.to_string());
        }
        let feed: FeedObject = serde_json::from_value(stored.body.clone())?;
        let (Some(link), None, Some(source)) = (&feed.link, &feed.wraps, &feed.source) else { return Ok(obj_id.to_string()) };
        let Ok((html, content_type)) = self.fetch_text(link).await else { return Ok(obj_id.to_string()) };
        if !content_type.contains("html") && !html.trim_start().starts_with('<') {
            return Ok(obj_id.to_string());
        }
        let snapshot = self.store_text_file(&format!("snapshots/{}.html", normalize_obj_id(obj_id)), "snapshot.html", "text/html", html.as_bytes()).await?;
        let mut wrapped = feed.clone();
        wrapped.nonce = Some(new_id("n"));
        wrapped.iat = now_s();
        wrapped.wraps = Some(snapshot);
        if let Some(content) = wrapped.content.as_mut() {
            content.content_type = FeedContentType::Article;
        }
        wrapped.source = Some(FeedSource { captured_at_ms: now_ms() as u64, ..source.clone() });
        let id = obj_id.to_string();
        let paths: String = self
            .db
            .call(move |c| Ok(c.query_row("SELECT source_paths FROM candidates WHERE obj_id=?1 AND owner=?2", params![id, c.owner], |r| r.get(0))?))
            .await?;
        let path = serde_json::from_str::<Vec<Value>>(&paths).ok().and_then(|p| p.into_iter().next()).unwrap_or(json!({ "transport": "pull" }));
        let new_id_ = self.store_capture(wrapped, path, Some(obj_id.to_string())).await?;
        let id = new_id_.clone();
        self.db.call(move |c| Ok(c.execute("UPDATE candidates SET selection='preparing' WHERE obj_id=?1 AND owner=?2", params![id, c.owner])?)).await?;
        Ok(new_id_)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss_and_atom() {
        let rss = r#"<?xml version="1.0"?><rss><channel><title>T</title>
            <item><title><![CDATA[Hello &amp; welcome]]></title><link>https://example.org/a</link>
            <description>&lt;p&gt;First &amp;amp; best&lt;/p&gt;</description><dc:creator>Ann</dc:creator></item>
            <item><title>No link</title></item></channel></rss>"#;
        let items = parse_feed(rss, "https://example.org/feed.xml");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Hello & welcome");
        assert_eq!(items[0].link, "https://example.org/a");
        assert_eq!(items[0].summary, "First & best");
        assert_eq!(items[0].author.as_deref(), Some("Ann"));
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><title>A</title>
            <link rel="alternate" href="/posts/1"/><summary>S</summary></entry></feed>"#;
        let items = parse_feed(atom, "https://blog.example/atom.xml");
        assert_eq!(items[0].link, "https://blog.example/posts/1");
        assert!(is_feed_document(atom));
    }

    #[test]
    fn previews_html() {
        let html = r#"<html><head><title>Fallback</title><meta property="og:title" content="Garden guide">
            <meta name="description" content="How to start"><link rel="alternate" type="application/rss+xml" href="/rss"></head>
            <body><script>var x = "<b>";</script><p>Body &amp; more</p></body></html>"#;
        let p = preview_of_html(html, "https://example.org/garden");
        assert_eq!(p.title, "Garden guide");
        assert_eq!(p.summary, "How to start");
        assert_eq!(p.feed_url.as_deref(), Some("https://example.org/rss"));
        let p = preview_of_html(r#"<meta property="og:image" content="/img/cover.png"><meta name="twitter:image" content="https://cdn.example/t.png">"#, "https://example.org/a/b");
        assert_eq!(p.image_url.as_deref(), Some("https://example.org/img/cover.png"));
        assert_eq!(preview_of_html(r#"<meta property="og:image" content="data:image/png;base64,AA">"#, "https://example.org/").image_url, None);
        assert_eq!(html_to_text(html), "Fallback Body & more");
    }
}
