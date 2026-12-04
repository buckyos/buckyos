//! The sites the owner signed in to in the agent's browser ([Agent Browser
//! Protocol] §7.4): which sites the agent may use the owner's sign-in on.
//! The owner signs in, never the agent; the module notices it by a fixed
//! rule, the moment a browser offers to save a password: a form with a
//! password in it was sent (`screen_page.js` tells), and the tab then shows
//! no password field for a while. Such a site is `pending` until the agent
//! looked at it and reported whom it is signed in as
//! (`browser.sign_in_report`). Nothing of a password field but whether it
//! has anything in it is looked at. Kept in
//! `<AgentRoot>/state/browser/sign_ins.json`.
//!
//! [Agent Browser Protocol]: ../../../../../design/opendan/protocol/Agent%20Browser%20Protocol.md

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::groups::{is_internal, DEFAULT_GROUP};
use super::{now_ms, BrowserError, BrowserModule};

const SCRIPT: &str = include_str!("sign_in_page.js");
/// How often a tab a sign-in form was sent in is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// How long the tab shows no password field, and is not loading, before the
/// sign-in counts: a page that hides its form while the request is out
/// shows it again with the error by then.
pub const SETTLED_MS: u64 = 3000;
/// How long after the form was sent the tab may take to get there.
pub const WITHIN_MS: u64 = 30_000;
/// A page that shows a dialog does not answer.
const ANSWER_WAIT: Duration = Duration::from_secs(2);
const MAX_ACCOUNT: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    Pending,
    SignedIn,
    SignedOut,
}

/// How the sign-in came to be known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// A form with a password was sent, and the tab showed no password field after.
    Form,
    /// The agent asked the user to take over, and no form was seen.
    Handover,
    /// The agent found it signed in, the module had not noticed.
    Check,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignIn {
    pub host: String,
    pub state: SignInState,
    /// Whom the site is signed in as, as the agent read it.
    pub account: Option<String>,
    pub signed_in_at_ms: u64,
    pub checked_at_ms: Option<u64>,
    pub via: Via,
    /// The page the tab showed when the sign-in was noticed (after the form,
    /// or when the user handed the browser back): where a check looks, since
    /// a site's home page often shows no account.
    pub url: Option<String>,
}

/// The host a sign-in is kept under: lower case, without a trailing dot and
/// a port. An http(s) address gives its host. `None`: not a host name.
pub fn host_of(text: &str) -> Option<String> {
    let text = text.trim();
    let url = match text.contains("://") {
        true => url::Url::parse(text).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?,
        false => url::Url::parse(&format!("https://{text}")).ok().filter(|url| url.path() == "/" && url.query().is_none() && url.port().is_none())?,
    };
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Whether a cookie of `domain` is one of `host`'s: what the browser sends
/// to it (its own, a parent domain's) and its subdomains'.
pub fn cookie_of(domain: &str, host: &str) -> bool {
    let domain = domain.trim_start_matches('.').trim_end_matches('.').to_ascii_lowercase();
    if domain == host {
        return true;
    }
    if host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().is_ok() {
        return false;
    }
    host.ends_with(&format!(".{domain}")) || domain.ends_with(&format!(".{host}"))
}

/// What a look at the tab a sign-in form was sent in found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// Password fields it shows.
    Fields(u64),
    /// It loads, did not answer, or the browser is not there: nothing to go by.
    Unsettled,
    /// The tab was closed (a sign-in window closes itself once it is done).
    Closed,
}

/// A tab a sign-in form was sent in, being looked at.
#[derive(Debug, Clone)]
pub struct Watch {
    /// The site of the document the password was in.
    pub host: String,
    /// The execution context of that document's page script.
    pub context: i64,
    pub sent_at_ms: u64,
    clear_since_ms: Option<u64>,
}

impl Watch {
    pub fn new(host: String, context: i64, sent_at_ms: u64) -> Self {
        Self { host, context, sent_at_ms, clear_since_ms: None }
    }

    /// One more look. `Some(true)`: signed in; `Some(false)`: not (a
    /// password field stayed or came back); `None`: look again.
    pub fn step(&mut self, seen: Seen, now_ms: u64) -> Option<bool> {
        match seen {
            Seen::Closed => return Some(true),
            Seen::Fields(0) => {
                let since = *self.clear_since_ms.get_or_insert(now_ms);
                if now_ms.saturating_sub(since) >= SETTLED_MS {
                    return Some(true);
                }
            }
            Seen::Fields(_) | Seen::Unsettled => self.clear_since_ms = None,
        }
        (now_ms.saturating_sub(self.sent_at_ms) >= WITHIN_MS).then_some(false)
    }
}

pub(super) struct SignIns {
    file: PathBuf,
    list: Vec<SignIn>,
    /// Tabs being watched, with the number of their latest form.
    pub(super) watching: HashMap<String, (u64, Watch)>,
    seq: u64,
    /// Sign-ins the form rule recorded so far.
    by_form: u64,
    /// The agent asked the user to take over: the site of the current tab
    /// then, and `by_form` then.
    asked: Option<(Option<String>, u64)>,
}

#[derive(Serialize, Deserialize)]
struct SavedFile {
    sign_ins: Vec<SignIn>,
}

impl SignIns {
    pub(super) fn open(dir: &Path) -> Self {
        let file = dir.join("sign_ins.json");
        let list = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<SavedFile>(&bytes).ok())
            .map(|saved| saved.sign_ins.into_iter().filter(|s| host_of(&s.host).as_deref() == Some(s.host.as_str())).collect())
            .unwrap_or_default();
        Self { file, list, watching: HashMap::new(), seq: 0, by_form: 0, asked: None }
    }

    /// The newest sign-in first.
    pub(super) fn list(&self) -> Vec<SignIn> {
        let mut list = self.list.clone();
        list.sort_by(|a, b| b.signed_in_at_ms.cmp(&a.signed_in_at_ms).then_with(|| a.host.cmp(&b.host)));
        list
    }

    fn at(&self, host: &str) -> Option<usize> {
        self.list.iter().position(|s| s.host == host)
    }

    /// The owner signed in to `host` (again), the tab showing `url`: it is pending.
    pub(super) fn record(&mut self, host: &str, url: Option<String>, via: Via, now_ms: u64) {
        let url = url.filter(|url| url.starts_with("https://") || url.starts_with("http://"));
        let signed = SignIn { host: host.to_string(), state: SignInState::Pending, account: None, signed_in_at_ms: now_ms, checked_at_ms: None, via, url };
        match self.at(host) {
            Some(at) => self.list[at] = signed,
            None => self.list.push(signed),
        }
        if via == Via::Form {
            self.by_form += 1;
        }
        self.write();
    }

    /// What the agent found: signed in (as `account`), or not. A report for
    /// `example.com` is one for a sign-in at `www.example.com`, and the other
    /// way round: the agent often leaves the `www.` out, or puts it in.
    pub(super) fn report(&mut self, host: &str, signed_in: bool, account: Option<String>, now_ms: u64) -> Option<SignIn> {
        let bare = |h: &str| h.strip_prefix("www.").unwrap_or(h).to_string();
        let at = self.at(host).or_else(|| self.list.iter().position(|s| bare(&s.host) == bare(host)));
        let changed = match (signed_in, at) {
            (true, at) => {
                let at = at.unwrap_or_else(|| {
                    self.list.push(SignIn { host: host.to_string(), state: SignInState::Pending, account: None, signed_in_at_ms: now_ms, checked_at_ms: None, via: Via::Check, url: None });
                    self.list.len() - 1
                });
                let signed = &mut self.list[at];
                signed.state = SignInState::SignedIn;
                signed.account = account;
                signed.checked_at_ms = Some(now_ms);
                Some(signed.clone())
            }
            (false, Some(at)) if self.list[at].state == SignInState::Pending => {
                self.list.remove(at);
                None
            }
            (false, Some(at)) => {
                let signed = &mut self.list[at];
                signed.state = SignInState::SignedOut;
                signed.checked_at_ms = Some(now_ms);
                Some(signed.clone())
            }
            (false, None) => return None,
        };
        self.write();
        changed
    }

    pub(super) fn remove(&mut self, host: &str) {
        if let Some(at) = self.at(host) {
            self.list.remove(at);
            self.write();
        }
    }

    pub(super) fn clear(&mut self) {
        self.list.clear();
        self.watching.clear();
        self.asked = None;
        if let Err(e) = std::fs::remove_file(&self.file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) {
            log::warn!("browser: {} not removed: {e}", self.file.display());
        }
    }

    fn write(&self) {
        let write = || {
            std::fs::create_dir_all(self.file.parent().expect("sign_ins.json has a directory"))?;
            let mut tmp = self.file.as_os_str().to_owned();
            tmp.push(".tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(&SavedFile { sign_ins: self.list() }).expect("sign-ins serialize"))?;
            std::fs::rename(&tmp, &self.file)
        };
        if let Err(e) = write() {
            log::warn!("browser: {} not written: {e}", self.file.display());
        }
    }
}

impl BrowserModule {
    pub(super) fn sign_ins(&self) -> MutexGuard<'_, SignIns> {
        self.sign_ins.lock().expect("browser sign-ins")
    }

    /// The page script of a tab saw a form with a password in it sent, in a
    /// document of `host` whose script runs in `context`: the tab is looked
    /// at until it tells whether the user signed in.
    pub(super) fn sign_in_sent(&self, tab_id: &str, group_id: &str, context: i64, host: &str) {
        if is_internal(group_id) {
            return;
        }
        let Some(host) = host_of(host) else { return };
        let seq = {
            let mut s = self.sign_ins();
            s.seq += 1;
            let seq = s.seq;
            s.watching.insert(tab_id.to_string(), (seq, Watch::new(host.clone(), context, now_ms())));
            seq
        };
        log::info!("browser: a form with a password was sent in tab {tab_id} ({host}); watching whether it signs in");
        tokio::spawn(self.me().watch_sign_in(tab_id.to_string(), seq));
    }

    async fn watch_sign_in(self: std::sync::Arc<Self>, tab_id: String, seq: u64) {
        loop {
            tokio::time::sleep(LOOK_EVERY).await;
            let Some(context) = self.sign_ins().watching.get(&tab_id).filter(|(at, _)| *at == seq).map(|(_, w)| w.context) else { return };
            let seen = self.look(&tab_id, context).await;
            let page = self.tab(&tab_id).map(|tab| tab.url);
            let mut s = self.sign_ins();
            let Some((at, watch)) = s.watching.get_mut(&tab_id) else { return };
            if *at != seq {
                return;
            }
            let Some(signed_in) = watch.step(seen, now_ms()) else { continue };
            let host = watch.host.clone();
            s.watching.remove(&tab_id);
            match signed_in {
                true => {
                    log::info!("browser: signed in to {host} (tab {tab_id}); pending until the agent checks it");
                    s.record(&host, page, Via::Form, now_ms());
                }
                false => log::info!("browser: tab {tab_id} still shows a password field: no sign-in to {host}"),
            }
            return;
        }
    }

    /// How many password fields the tab shows: those of its documents, and
    /// those the user typed in that a page shows as text now (a "show
    /// password" button).
    async fn look(&self, tab_id: &str, context: i64) -> Seen {
        if !self.running() {
            return Seen::Unsettled;
        }
        let Some(tab) = self.tab(tab_id) else { return Seen::Closed };
        if self.group(&tab.group_id).tabs.iter().find(|t| t.tab_id == tab_id).is_none_or(|t| t.loading) {
            return Seen::Unsettled;
        }
        let Ok((cdp, session)) = self.tab_session(tab_id).await else { return Seen::Unsettled };
        let shown = cdp.send_within(Some(&session), "Runtime.evaluate", json!({ "expression": SCRIPT, "returnByValue": true }), ANSWER_WAIT).await;
        let Some(shown) = shown.ok().and_then(|answer| answer["result"]["value"].as_u64()) else { return Seen::Unsettled };
        let typed = json!({ "expression": "globalThis.__opendanPasswords?.() ?? 0", "contextId": context, "returnByValue": true });
        // The document the password was typed in is gone: so are its fields.
        let typed = cdp.send_within(Some(&session), "Runtime.evaluate", typed, ANSWER_WAIT).await.ok().and_then(|answer| answer["result"]["value"].as_u64()).unwrap_or(0);
        Seen::Fields(shown + typed)
    }

    /// The agent asks the user to take over: the site of the current tab is
    /// noted, unless the user holds the browser for an earlier request.
    pub(super) fn sign_in_asked(&self) {
        let host = self.active_tab(DEFAULT_GROUP).and_then(|tab| host_of(&tab.url));
        let mut s = self.sign_ins();
        if s.asked.is_none() {
            s.asked = Some((host, s.by_form));
        }
    }

    /// The user handed the browser back: when no form sign-in was noticed
    /// since the agent asked (the user signed in with a code, a passkey, a
    /// QR code), the site of the tab the agent asked on is pending. Forms
    /// still being watched are waited for.
    pub(super) fn sign_in_handed_back(&self) {
        let Some((host, by_form)) = self.sign_ins().asked.take() else { return };
        let Some(host) = host else { return };
        let me = self.me();
        tokio::spawn(async move {
            let until = now_ms() + WITHIN_MS + SETTLED_MS;
            while !me.sign_ins().watching.is_empty() && now_ms() < until {
                tokio::time::sleep(LOOK_EVERY).await;
            }
            let page = me.active_tab(DEFAULT_GROUP).map(|tab| tab.url);
            let mut s = me.sign_ins();
            if s.by_form == by_form {
                log::info!("browser: the user handed the browser back with no form sent: {host} is pending");
                s.record(&host, page, Via::Handover, now_ms());
            }
        });
    }

    /// `browser.sign_ins`.
    pub fn signed_in(&self) -> Value {
        json!({ "sign_ins": self.sign_ins().list() })
    }

    /// `browser.sign_in_report`.
    pub fn sign_in_report(&self, host: &str, signed_in: bool, account: Option<String>) -> Result<Value, BrowserError> {
        let host = host_of(host).ok_or_else(|| BrowserError::invalid(format!("`{host}` is not the host name of a site")))?;
        let account = account.map(|a| a.trim().chars().take(MAX_ACCOUNT).collect::<String>()).filter(|a| !a.is_empty());
        let reported = self.sign_ins().report(&host, signed_in, account, now_ms());
        Ok(json!(reported))
    }

    /// `browser.sign_out_site`: what the browser keeps of `host` is deleted,
    /// as its "clear site data" does — the cookies it sends there and those
    /// of its subdomains, the storage of its origins — and so is its
    /// sign-in. The browser is started for it when it does not run.
    pub async fn sign_out_site(&self, host: &str) -> Result<Value, BrowserError> {
        let host = host_of(host).ok_or_else(|| BrowserError::invalid(format!("`{host}` is not the host name of a site")))?;
        let cdp = self.ensure_for(true).await?;
        // Cookies are deleted, and storage cleared, by way of a page.
        let attached = {
            let s = self.shared();
            s.groups.tab_ids().into_iter().filter_map(|id| s.groups.tab(&id)).find_map(|tab| tab.session)
        };
        let (session, own) = match attached {
            Some(session) => (session, None),
            None => {
                let tab = self.open_in(&cdp, "_site", "about:blank").await?;
                match self.tab_session(&tab).await {
                    Ok((_, session)) => (session, Some(tab)),
                    Err(e) => {
                        let _ = self.close_tab(&tab).await;
                        return Err(e);
                    }
                }
            }
        };
        let cleared = async {
            let cookies = cdp.send(None, "Storage.getCookies", json!({})).await?;
            let mut deleted = 0;
            for cookie in cookies["cookies"].as_array().into_iter().flatten() {
                let domain = cookie["domain"].as_str().unwrap_or_default();
                if !cookie_of(domain, &host) {
                    continue;
                }
                let mut params = json!({ "name": cookie["name"], "domain": domain, "path": cookie["path"] });
                if !cookie["partitionKey"].is_null() {
                    params["partitionKey"] = cookie["partitionKey"].clone();
                }
                cdp.send(Some(&session), "Network.deleteCookies", params).await?;
                deleted += 1;
            }
            let mut origins = vec![format!("https://{host}"), format!("http://{host}")];
            for tab in self.group(DEFAULT_GROUP).tabs {
                if let Ok(url) = url::Url::parse(&tab.url) {
                    let origin = url.origin().ascii_serialization();
                    if url.host_str().and_then(host_of).as_deref() == Some(host.as_str()) && !origins.contains(&origin) {
                        origins.push(origin);
                    }
                }
            }
            for origin in &origins {
                cdp.send(Some(&session), "Storage.clearDataForOrigin", json!({ "origin": origin, "storageTypes": "all" })).await?;
            }
            Ok::<u64, super::CdpError>(deleted)
        }
        .await;
        if let Some(tab) = own {
            let _ = self.close_tab(&tab).await;
        }
        let deleted = cleared?;
        self.sign_ins().remove(&host);
        log::info!("browser: what the browser keeps of {host} is deleted ({deleted} cookies)");
        Ok(json!({ "cookies": deleted }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_794_600_000_000;

    #[test]
    fn a_site_is_kept_by_its_host_name() {
        for (given, host) in [
            ("accounts.example.com", Some("accounts.example.com")),
            ("Accounts.Example.COM.", Some("accounts.example.com")),
            ("https://accounts.example.com/signin?next=/", Some("accounts.example.com")),
            ("http://127.0.0.1:8080/login", Some("127.0.0.1")),
            ("  www.example.com ", Some("www.example.com")),
            ("例子.example", Some("xn--fsqu00a.example")),
            ("example.com/login", None),
            ("example.com:8443", None),
            ("ftp://example.com/", None),
            ("", None),
            ("not a host", None),
        ] {
            assert_eq!(host_of(given).as_deref(), host, "{given:?}");
        }
    }

    #[test]
    fn the_cookies_of_a_site_are_those_sent_to_it_and_those_of_its_subdomains() {
        let host = "accounts.example.com";
        for (domain, mine) in [
            ("accounts.example.com", true),
            (".accounts.example.com", true),
            (".example.com", true),
            ("example.com", true),
            (".x.accounts.example.com", true),
            ("y.accounts.example.com", true),
            ("www.example.com", false),
            ("other.test", false),
            ("ccounts.example.com", false),
            ("myaccounts.example.com", false),
        ] {
            assert_eq!(cookie_of(domain, host), mine, "{domain}");
        }
        assert!(cookie_of("127.0.0.1", "127.0.0.1") && !cookie_of("0.0.1", "127.0.0.1"));
    }

    /// The rule: after the form was sent, the tab shows no password field, and
    /// does not load, for `SETTLED_MS`; within `WITHIN_MS`.
    #[test]
    fn a_sign_in_counts_once_the_tab_shows_no_password_field_for_a_while() {
        let watch = || Watch::new("a.example".into(), 1, T0);
        let run = |looks: &[(u64, Seen)]| {
            let mut w = watch();
            looks.iter().find_map(|(at, seen)| w.step(*seen, T0 + at).map(|signed| (*at, signed)))
        };
        // The page went to another one without a password field.
        assert_eq!(run(&[(500, Seen::Fields(1)), (1000, Seen::Unsettled), (1500, Seen::Fields(0)), (4000, Seen::Fields(0)), (4500, Seen::Fields(0))]), Some((4500, true)));
        // The form went away while the request was out, and came back with the error.
        assert_eq!(run(&[(500, Seen::Fields(0)), (2500, Seen::Fields(1)), (3000, Seen::Fields(0)), (5500, Seen::Fields(1))]), None);
        let mut back = watch();
        for at in (500..WITHIN_MS).step_by(500) {
            assert_eq!(back.step(if at % 2000 == 0 { Seen::Fields(1) } else { Seen::Fields(0) }, T0 + at), None, "{at}");
        }
        assert_eq!(back.step(Seen::Fields(0), T0 + WITHIN_MS), Some(false));
        // A page that keeps loading, or does not answer, tells nothing.
        let mut busy = watch();
        assert_eq!(busy.step(Seen::Fields(0), T0 + 500), None);
        assert_eq!(busy.step(Seen::Unsettled, T0 + 3500), None, "the time without a field starts again");
        assert_eq!(busy.step(Seen::Fields(0), T0 + 4000), None);
        assert_eq!(busy.step(Seen::Fields(0), T0 + 7000), Some(true));
        // A sign-in window that closes itself.
        assert_eq!(run(&[(500, Seen::Fields(1)), (1000, Seen::Closed)]), Some((1000, true)));
        // The field never went away.
        let mut wrong = watch();
        assert_eq!(wrong.step(Seen::Fields(1), T0 + WITHIN_MS - 1), None);
        assert_eq!(wrong.step(Seen::Fields(1), T0 + WITHIN_MS), Some(false));
    }

    #[test]
    fn sign_ins_are_pending_until_checked_and_kept_in_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("state").join("browser");
        let mut s = SignIns::open(&dir);
        assert!(s.list().is_empty() && !dir.exists());

        s.record("a.example", Some("https://a.example/home".into()), Via::Form, T0);
        s.record("b.example", Some("about:blank".into()), Via::Handover, T0 + 10);
        assert_eq!(s.by_form, 1);
        let listed = s.list();
        assert_eq!(listed.iter().map(|x| (x.host.as_str(), x.state, x.via)).collect::<Vec<_>>(), vec![("b.example", SignInState::Pending, Via::Handover), ("a.example", SignInState::Pending, Via::Form)]);

        // Checked: signed in as someone.
        let checked = s.report("a.example", true, Some("alice@example.com".into()), T0 + 20).unwrap();
        assert_eq!(checked, SignIn { host: "a.example".into(), state: SignInState::SignedIn, account: Some("alice@example.com".into()), signed_in_at_ms: T0, checked_at_ms: Some(T0 + 20), via: Via::Form, url: Some("https://a.example/home".into()) });
        assert_eq!(s.list().iter().find(|x| x.host == "b.example").unwrap().url, None, "only a page of the web");
        // Not signed in: a pending one goes, a signed-in one is signed out.
        assert_eq!(s.report("b.example", false, None, T0 + 30), None);
        let out = s.report("a.example", false, None, T0 + 40).unwrap();
        assert_eq!((out.state, out.account.as_deref(), out.checked_at_ms), (SignInState::SignedOut, Some("alice@example.com"), Some(T0 + 40)));
        assert_eq!(s.report("nowhere.example", false, None, T0 + 50), None);
        // Found signed in where nothing was noticed.
        let found = s.report("c.example", true, None, T0 + 60).unwrap();
        assert_eq!((found.state, found.via, found.signed_in_at_ms, found.account), (SignInState::SignedIn, Via::Check, T0 + 60, None));
        // The same site, with or without `www.`.
        s.record("www.d.example", None, Via::Form, T0 + 62);
        let www = s.report("d.example", true, Some("dee".into()), T0 + 64).unwrap();
        assert_eq!((www.host.as_str(), www.state, www.via), ("www.d.example", SignInState::SignedIn, Via::Form));
        assert_eq!(s.report("www.c.example", false, None, T0 + 66).map(|x| (x.host, x.state)), Some(("c.example".into(), SignInState::SignedOut)));
        assert!(s.list().iter().all(|x| x.host != "d.example" && x.host != "www.c.example"));
        // Signed in again: pending again, what was known of the last one is gone.
        s.record("a.example", None, Via::Form, T0 + 70);
        let again = s.list().into_iter().find(|x| x.host == "a.example").unwrap();
        assert_eq!((again.state, again.account, again.checked_at_ms, again.signed_in_at_ms), (SignInState::Pending, None, None, T0 + 70));

        // The next service reads them; a line that is no host is not taken.
        let file: Value = serde_json::from_slice(&std::fs::read(dir.join("sign_ins.json")).unwrap()).unwrap();
        assert_eq!(file["sign_ins"].as_array().unwrap().len(), 3);
        assert_eq!(SignIns::open(&dir).list(), s.list());
        let mut odd = file.clone();
        odd["sign_ins"][0]["host"] = json!("https://a.example/x");
        std::fs::write(dir.join("sign_ins.json"), odd.to_string()).unwrap();
        assert_eq!(SignIns::open(&dir).list().len(), 2);

        s.remove("c.example");
        assert_eq!(s.list().len(), 2);
        s.clear();
        assert!(s.list().is_empty() && !dir.join("sign_ins.json").exists());
        s.clear();
    }
}
