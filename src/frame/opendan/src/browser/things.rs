//! The products and events the owner looked at in the agent's browser
//! ([Agent Browser Protocol] §7.3): on a page counted as a visit (the
//! same conditions and the same switch), the schema.org `Product` / `Event`
//! nodes of its JSON-LD, read when the tab arrives at the page. Kept in
//! `<AgentRoot>/state/browser/things.jsonl`, one line a page, by its address
//! without query and fragment; the Spider library makes records of them
//! (`site things`). A page without JSON-LD leaves nothing.
//!
//! [Agent Browser Protocol]: ../../../../../design/opendan/protocol/Agent%20Browser%20Protocol.md

use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::groups::DEFAULT_GROUP;
use super::visits::{address, recorded};
use super::{now_ms, BrowserModule};

const KEPT_MS: u64 = 90 * 24 * 3600 * 1000;
const MAX_KEPT: usize = 2000;
const MAX_LISTED: usize = 500;
/// The nodes of one page, as JSON.
pub(super) const MAX_NODES_BYTES: usize = 64 * 1024;
/// A page whose script draws its JSON-LD late is asked again on the next ticks, this many times in all.
const ASKS: u8 = 3;
const ANSWER_WAIT: Duration = Duration::from_secs(5);
const MAX_TEXT: usize = 300;
const PAGE_SCRIPT: &str = include_str!("things_page.js");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thing {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// The page's `og:site_name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_name: Option<String>,
    pub at_ms: u64,
    pub nodes: Vec<Value>,
}

/// The page the nodes are of: its address as kept, and what the page script said of it.
#[derive(Debug, Default)]
pub(super) struct Seen {
    pub url: String,
    pub title: String,
    pub lang: Option<String>,
    pub site_name: Option<String>,
}

pub(super) struct Things {
    file: PathBuf,
    things: Vec<Thing>,
    /// The page last asked, and how many times.
    asked: Option<(String, u8)>,
    /// A page is being asked: the tick does not wait for it, nor asks another meanwhile.
    asking: bool,
}

/// The nodes that fit in [`MAX_NODES_BYTES`], in the page's order.
pub(super) fn fitting(nodes: Vec<Value>) -> Vec<Value> {
    let mut size = 2;
    nodes
        .into_iter()
        .take_while(|node| {
            size += node.to_string().len() + 1;
            size <= MAX_NODES_BYTES
        })
        .collect()
}

impl Things {
    pub(super) fn open(dir: &Path) -> Self {
        let file = dir.join("things.jsonl");
        let things = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Thing>(line).ok())
            .filter(|thing| address(&thing.url).as_deref() == Some(thing.url.as_str()))
            .collect();
        Self { file, things, asked: None, asking: false }
    }

    /// Whether the page at `url` is to be asked now: a page arrived at, or one asked fewer than [`ASKS`] times
    /// that gave nothing yet.
    pub(super) fn ask(&mut self, url: &str) -> bool {
        match &mut self.asked {
            Some((at, times)) if at == url => {
                *times += 1;
                *times <= ASKS
            }
            _ => {
                self.asked = Some((url.to_string(), 1));
                true
            }
        }
    }

    /// What the page at `url` had, at `now_ms`; a page with none leaves nothing. The newest line of a page
    /// replaces the one before.
    pub(super) fn note(&mut self, now_ms: u64, page: Seen, nodes: Vec<Value>) -> std::io::Result<()> {
        let nodes = fitting(nodes);
        if nodes.is_empty() {
            return Ok(());
        }
        self.asked = Some((page.url.clone(), ASKS));
        self.things.retain(|thing| thing.url != page.url && now_ms.saturating_sub(thing.at_ms) <= KEPT_MS);
        let short = |text: Option<&str>| text.map(str::trim).filter(|text| !text.is_empty()).map(|text| text.chars().take(MAX_TEXT).collect::<String>());
        self.things.push(Thing {
            title: short(Some(&page.title)).unwrap_or_default(),
            lang: short(page.lang.as_deref()),
            site_name: short(page.site_name.as_deref()),
            url: page.url,
            at_ms: now_ms,
            nodes,
        });
        let excess = self.things.len().saturating_sub(MAX_KEPT);
        self.things.drain(..excess);
        self.write()
    }

    pub(super) fn list(&self, since_ms: Option<u64>) -> Vec<Thing> {
        let mut list: Vec<Thing> = self.things.iter().filter(|thing| since_ms.is_none_or(|since| thing.at_ms > since)).cloned().collect();
        list.sort_by_key(|thing| thing.at_ms);
        let excess = list.len().saturating_sub(MAX_LISTED);
        list.drain(..excess);
        list
    }

    pub(super) fn clear(&mut self) -> std::io::Result<()> {
        self.things.clear();
        self.asked = None;
        match std::fs::remove_file(&self.file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn write(&self) -> std::io::Result<()> {
        let mut text = String::new();
        for thing in &self.things {
            text.push_str(&serde_json::to_string(thing).map_err(std::io::Error::other)?);
            text.push('\n');
        }
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.file.with_extension("jsonl.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.file)
    }
}

impl BrowserModule {
    pub(super) fn things(&self) -> MutexGuard<'_, Things> {
        self.things.lock().expect("browser things")
    }

    /// The products and events of the page the owner looks at, when the visits are recorded and the tab has
    /// arrived at it; asked beside the tick, one page at a time.
    pub(super) fn note_things(&self) {
        if !self.visits().enabled() || std::mem::replace(&mut self.things().asking, true) {
            return;
        }
        let me = self.me();
        tokio::spawn(async move {
            me.ask_things().await;
            me.things().asking = false;
        });
    }

    async fn ask_things(&self) {
        let now = now_ms();
        let looked_at = {
            let s = self.shared();
            let group = s.groups.group(DEFAULT_GROUP, now);
            let watched = s.viewers.iter().any(|(_, viewed)| *viewed == group.group_id);
            recorded(watched, &group)
        };
        let Some(tab) = looked_at.then(|| self.active_tab(DEFAULT_GROUP)).flatten() else { return };
        let Some(at) = address(&tab.url) else { return };
        if !self.things().ask(&at) {
            return;
        }
        let (Some(cdp), Some(session)) = (self.cdp(), tab.session.as_deref()) else { return };
        let asked = json!({ "expression": PAGE_SCRIPT, "returnByValue": true });
        let Ok(answer) = cdp.send_within(Some(session), "Runtime.evaluate", asked, ANSWER_WAIT).await else { return };
        let page = &answer["result"]["value"];
        // The tab went on to another page while it was asked: what it says belongs to that one.
        if page["url"].as_str().and_then(address).as_deref() != Some(at.as_str()) {
            return;
        }
        let nodes = page["nodes"].as_array().cloned().unwrap_or_default();
        let text = |name: &str| page[name].as_str().map(String::from);
        let seen = Seen { url: at, title: text("title").unwrap_or_default(), lang: text("lang"), site_name: text("site_name") };
        if let Err(e) = self.things().note(now, seen, nodes) {
            log::warn!("browser: things.jsonl not written: {e}");
        }
    }

    /// `browser.things`.
    pub fn things_seen(&self, since_ms: Option<u64>) -> Value {
        json!({ "enabled": self.visits().enabled(), "things": self.things().list(since_ms) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_790_000_000_000;

    fn seen(url: &str) -> Seen {
        Seen { url: url.into(), ..Seen::default() }
    }

    fn product(name: &str) -> Value {
        json!({ "@type": "Product", "name": name, "offers": { "@type": "Offer", "price": "10", "priceCurrency": "USD" } })
    }

    #[test]
    fn a_page_is_kept_once_by_its_address_and_only_with_products_or_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut things = Things::open(dir.path());
        things.note(T0, seen("https://shop.example/p/1"), vec![]).unwrap();
        assert!(things.list(None).is_empty(), "a page without nodes leaves nothing");
        let one = Seen { title: " One ".into(), lang: Some("en".into()), site_name: Some(String::new()), ..seen("https://shop.example/p/1") };
        things.note(T0 + 1, one, vec![product("a")]).unwrap();
        assert_eq!(things.list(None)[0].clone(), Thing { url: "https://shop.example/p/1".into(), title: "One".into(), lang: Some("en".into()), site_name: None, at_ms: T0 + 1, nodes: vec![product("a")] });
        things.note(T0 + 2, seen("https://shop.example/p/2"), vec![product("b")]).unwrap();
        things.note(T0 + 3, seen("https://shop.example/p/1"), vec![product("a2")]).unwrap();
        let listed = things.list(None);
        assert_eq!(listed.iter().map(|t| (t.url.as_str(), t.at_ms)).collect::<Vec<_>>(), [("https://shop.example/p/2", T0 + 2), ("https://shop.example/p/1", T0 + 3)]);
        assert_eq!(things.list(Some(T0 + 2)).len(), 1);
        // What was written is what is read back.
        assert_eq!(Things::open(dir.path()).list(None), listed);
        things.clear().unwrap();
        assert!(Things::open(dir.path()).list(None).is_empty());
    }

    #[test]
    fn a_page_is_asked_when_arrived_at_and_a_few_times_more_until_it_answers() {
        let dir = tempfile::tempdir().unwrap();
        let mut things = Things::open(dir.path());
        assert_eq!((0..5).map(|_| things.ask("https://a.example/")).collect::<Vec<_>>(), [true, true, true, false, false]);
        assert!(things.ask("https://b.example/"), "another page");
        things.note(T0, seen("https://b.example/"), vec![product("b")]).unwrap();
        assert!(!things.ask("https://b.example/"), "a page that answered is not asked again while the tab stays");
        assert!(things.ask("https://a.example/"), "arrived at again");
    }

    #[test]
    fn the_nodes_of_a_page_are_kept_up_to_64_kib_and_ninety_days() {
        let big = json!({ "@type": "Product", "name": "x".repeat(30 * 1024) });
        assert_eq!(fitting(vec![big.clone(), big.clone(), big.clone()]).len(), 2);
        let dir = tempfile::tempdir().unwrap();
        let mut things = Things::open(dir.path());
        things.note(T0, seen("https://old.example/"), vec![product("old")]).unwrap();
        things.note(T0 + KEPT_MS + 1, seen("https://new.example/"), vec![product("new")]).unwrap();
        assert_eq!(things.list(None).iter().map(|t| t.url.as_str()).collect::<Vec<_>>(), ["https://new.example/"]);
    }
}
