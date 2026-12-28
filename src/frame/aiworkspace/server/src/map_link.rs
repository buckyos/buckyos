//! `map.resolve_link`: the point a shared Google Maps link names. A short link says it only in the address it redirects
//! to (`!3d<lat>!4d<lon>`): neither the page, which shows the surroundings of whoever asks, nor `@lat,lon`, the middle
//! of a view, is read.

use crate::source::{get_hop, redirect_of, MAX_REDIRECTS};
use crate::AppState;
use aiworkspace_core::{WsError, WsResult};
use aiworkspace_store::workspace::{Caller, CallerClass};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_URL_BYTES: usize = 4096;

/// A label of `google.<region>`: `com`, `de`, `co.jp`, `com.br`.
fn is_region(s: &str) -> bool {
    let two = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_lowercase());
    s == "com" || two(s) || s.split_once('.').is_some_and(|(a, b)| matches!(a, "co" | "com") && two(b))
}

/// The hosts of the websdk's `isGoogleMapsUrl` (`share_recognize.ts`).
fn is_google_maps(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str().filter(|_| matches!(url.scheme(), "http" | "https") && url.port().is_none()) else { return false };
    let in_maps = url.path() == "/maps" || url.path().starts_with("/maps/");
    host == "maps.app.goo.gl"
        || (host == "goo.gl" && in_maps)
        || host.strip_prefix("maps.google.").is_some_and(is_region)
        || (in_maps && host.strip_prefix("www.").unwrap_or(host).strip_prefix("google.").is_some_and(is_region))
}

fn point(url: &reqwest::Url) -> Option<(f64, f64)> {
    let text = url.as_str().replace("%21", "!");
    let (_, rest) = text.rsplit_once("!3d")?;
    let (lat, rest) = rest.split_once("!4d")?;
    let end = rest.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-'))).unwrap_or(rest.len());
    let number = |s: &str, max: f64| s.parse::<f64>().ok().filter(|n| n.abs() <= max);
    Some((number(lat, 90.0)?, number(&rest[..end], 180.0)?))
}

/// The point named by `url` or by an address it redirects to; `next` answers where one address leads.
async fn resolve<F: Future<Output = WsResult<Option<reqwest::Url>>>>(mut url: reqwest::Url, next: impl Fn(reqwest::Url) -> F) -> Option<(f64, f64)> {
    for _ in 0..=MAX_REDIRECTS {
        if !is_google_maps(&url)
            || matches!(url.path().strip_prefix("/maps/").and_then(|path| path.split('/').next()), Some("embed" | "dir"))
            || url.query_pairs().any(|(key, _)| key == "pb")
        {
            return None;
        }
        if let Some(found) = point(&url) {
            return Some(found);
        }
        url = next(url).await.ok()??;
    }
    None
}

/// `map.resolve_link { url }` → `{ geo: { lat, lon } | null }`: null when the link does not say, or not in time.
pub async fn handle(state: &Arc<AppState>, params: &Value, caller: &Caller) -> WsResult<Value> {
    if !matches!(caller.class, CallerClass::Account { .. } | CallerClass::External { .. }) {
        return Err(WsError::denied("a signed-in person only"));
    }
    let url = params["url"].as_str().filter(|u| u.len() <= MAX_URL_BYTES).and_then(|u| reqwest::Url::parse(u).ok()).filter(is_google_maps).ok_or_else(|| WsError::invalid_op("url: a link of Google Maps"))?;
    let found = tokio::time::timeout(TIMEOUT, resolve(url, |url| async move {
        let resp = get_hop(state, &url, "text/html").await?;
        redirect_of(&url, &resp)
    })).await.ok().flatten();
    Ok(json!({ "ok": true, "geo": found.map(|(lat, lon)| json!({ "lat": lat, "lon": lon })) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn url(s: &str) -> reqwest::Url {
        reqwest::Url::parse(s).unwrap()
    }

    #[test]
    fn only_google_maps() {
        for ok in ["https://maps.app.goo.gl/x", "https://goo.gl/maps/x", "https://www.google.com/maps/place/x", "https://google.de/maps", "https://www.google.com.br/maps/search/x", "https://maps.google.co.uk/?q=x"] {
            assert!(is_google_maps(&url(ok)), "{ok}");
        }
        for no in ["https://goo.gl/x", "https://www.google.com/search?q=maps", "https://www.google.com/mapsx", "https://maps.google.evil.example/", "https://www.google.com.evil.example/maps", "https://maps.app.goo.gl.evil.example/x", "https://maps.app.goo.gl:8443/x", "ftp://maps.google.com/", "http://127.0.0.1/maps/x", "https://consent.google.com/m?continue=https://www.google.com/maps/x"] {
            assert!(!is_google_maps(&url(no)), "{no}");
        }
    }

    #[test]
    fn the_point_is_the_place_not_the_view() {
        assert_eq!(point(&url("https://www.google.com/maps/place/Machu+Picchu/@-13.16,-72.54,15z/data=!4m6!3m5!1s0x0!8m2!3d-13.1631412!4d-72.5449629!16zL20")), Some((-13.1631412, -72.5449629)));
        assert_eq!(point(&url("https://www.google.com/maps/place/X/data=%213d1.5%214d2")), Some((1.5, 2.0)));
        for no in ["https://www.google.com/maps/place/X/@35.6,139.7,17z", "https://www.google.com/maps/place/X/data=!3d95!4d1", "https://www.google.com/maps/place/X/data=!3dx!4d1", "https://www.google.com/maps/place/X/data=!3d1"] {
            assert_eq!(point(&url(no)), None, "{no}");
        }
    }

    #[tokio::test]
    async fn it_follows_google_maps_only() {
        let hops = HashMap::from([
            ("https://maps.app.goo.gl/place", "https://www.google.com/maps/place/X/@1,2,3z/data=!3d35.5!4d139.5"),
            ("https://maps.app.goo.gl/away", "https://evil.example/maps/place/X/data=!3d1!4d1"),
            ("https://maps.app.goo.gl/consent", "https://consent.google.com/m?continue=https://www.google.com/maps/place/X/data=!3d1!4d1"),
            ("https://maps.app.goo.gl/embed", "https://www.google.com/maps/embed?pb=!3d1!4d2"),
            ("https://maps.app.goo.gl/params", "https://maps.google.com/maps?pb=%213d1%214d2"),
            ("https://maps.app.goo.gl/route", "https://www.google.com/maps/dir/A/B/data=!3d1!4d2"),
            ("https://maps.app.goo.gl/loop", "https://maps.app.goo.gl/loop"),
        ]);
        let next = |u: reqwest::Url| { let to = hops.get(u.as_str()).map(|t| url(t)); async move { Ok(to) } };
        assert_eq!(resolve(url("https://maps.app.goo.gl/place"), next).await, Some((35.5, 139.5)));
        for no in ["away", "consent", "embed", "params", "route", "loop", "page"] {
            assert_eq!(resolve(url(&format!("https://maps.app.goo.gl/{no}")), next).await, None, "{no}");
        }
        assert_eq!(resolve(url("https://maps.app.goo.gl/x"), |_| async { Err(WsError::io("offline")) }).await, None);
    }
}
