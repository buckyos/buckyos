//! The garden read API (spider-garden TODO §3.4, contract K10): gardens read the owner's Spider
//! library through HomeStation, by the garden grant, the App's availability and the source's
//! `needs`; CORS by the App's hosts; reading records only from the owner.

mod common;

use buckyos_api::bucket_client::{ListRequest, PutRequest};
use buckyos_api::HOMESTATION_BUCKET_SPIDER;
use common::*;
use serde_json::{json, Value};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../doc/opendan/protocol/fixtures/site");
const YAHOO_ARTICLE: &str = "7eec8758d56a244a";
const NIKKEI_ARTICLE: &str = "1111111111111111";

fn fixture(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap()).unwrap()
}

fn app(name: &str) -> String {
    format!("garden-{name}.alice.bns.did@alice")
}

fn img(hex: &str, ext: &str) -> String {
    format!("{}.{ext}", hex.repeat(32))
}

/// Gardens of Alice: `news` (Yahoo, HN, Nikkei; Kai invited), `open` (Yahoo, Nikkei; guests), `paid`
/// (Nikkei with `login`; guests), `quiet` (Nikkei only, no `login`; guests), `gone` (granted, not installed).
async fn garden_net() -> Net {
    let apps = json!({
        app("news"): { "users": ["kai"], "hosts": ["garden-news.alice.test", "garden-news-alice.test"] },
        app("open"): { "guest": true },
        app("paid"): { "guest": true },
        app("quiet"): { "guest": true },
        app("ungranted"): { "guest": true },
    });
    let net = Net::new_zones(&["alice"], &[], &[], &[("alice", "kai"), ("alice", "lin")], &[("alice", json!({ "garden_apps": apps }))]).await;
    let alice = net.n("alice");
    put(alice, "_data/spider.json", &spider_json(true), "application/json").await;
    put(alice, "_data/feed/news-yahoo-co-jp.json", &serde_json::to_vec(&fixture("feed.json")).unwrap(), "application/json").await;
    let mut nikkei_feed = fixture("feed.json");
    nikkei_feed["source"] = json!("www-nikkei-com");
    nikkei_feed["items"] = json!([{ "id": NIKKEI_ARTICLE, "title": "paid", "image": null }]);
    put(alice, "_data/feed/www-nikkei-com.json", &serde_json::to_vec(&nikkei_feed).unwrap(), "application/json").await;
    put(alice, &format!("_data/a/{YAHOO_ARTICLE}.json"), &serde_json::to_vec(&fixture("article.json")).unwrap(), "application/json").await;
    let mut nikkei = fixture("article.json");
    nikkei["id"] = json!(NIKKEI_ARTICLE);
    nikkei["source"] = json!("www-nikkei-com");
    put(alice, &format!("_data/a/{NIKKEI_ARTICLE}.json"), &serde_json::to_vec(&nikkei).unwrap(), "application/json").await;
    put(alice, &format!("_data/img/{}", img("b2", "jpg")), b"\xff\xd8\xff\xe0 thumbnail", "image/jpeg").await;
    net
}

fn spider_json(reading: bool) -> Vec<u8> {
    let mut spider = fixture("spider.json");
    spider["owner_did"] = json!(did_of("alice"));
    spider["sources"][2]["state"] = json!("active");
    spider["reading"] = json!({ "enabled": reading });
    spider["gardens"] = json!({
        app("news"): { "title": "Japan and tech", "sources": ["news-yahoo-co-jp", "news-ycombinator-com", "www-nikkei-com"], "login": false },
        app("open"): { "title": "", "sources": ["news-yahoo-co-jp", "www-nikkei-com"], "login": false },
        app("paid"): { "title": "Paid", "sources": ["www-nikkei-com"], "login": true },
        app("quiet"): { "title": "Quiet", "sources": ["www-nikkei-com"], "login": false },
        app("gone"): { "title": "Gone", "sources": ["news-yahoo-co-jp"], "login": false },
    });
    serde_json::to_vec(&spider).unwrap()
}

async fn put(node: &Node, key: &str, bytes: &[u8], content_type: &str) {
    let bucket = node.station.bucket(HOMESTATION_BUCKET_SPIDER).unwrap();
    let req = PutRequest { key: key.to_string(), content_type: Some(content_type.to_string()), ..Default::default() };
    node.station.store.buckets().await.unwrap().put_bytes(node.station.store.named(), &bucket, req, bytes).await.unwrap();
}

struct Reply {
    status: u16,
    headers: reqwest::header::HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

async fn call(net: &Net, method: reqwest::Method, path: &str, token: Option<&str>, headers: &[(&str, &str)], body: Option<Vec<u8>>) -> Reply {
    let mut req = net.http.request(method, format!("{}/home/alice/garden/{path}", net.n("alice").base));
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    if let Some(body) = body {
        req = req.body(body);
    }
    let response = req.send().await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    Reply { status, headers, body: response.bytes().await.unwrap().to_vec() }
}

async fn get(net: &Net, path: &str, token: Option<&str>) -> Reply {
    call(net, reqwest::Method::GET, path, token, &[], None).await
}

fn ids(sources: &Value) -> Vec<&str> {
    sources["sources"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect()
}

/// Owner, invited user, uninvited user and anonymous visitors of an owner-only garden and of
/// gardens open to guests; a bad session; a garden that is not installed or not granted.
#[tokio::test(flavor = "multi_thread")]
async fn visitors_are_judged_by_the_app_and_the_grant() {
    let net = garden_net().await;
    let news = app("news");

    let owner = get(&net, &format!("{news}/sources.json"), Some("tok-alice")).await;
    assert_eq!(owner.status, 200, "{:?}", owner.json());
    let sources = owner.json();
    assert_eq!(sources["schema"], "buckyos.garden.sources/1");
    assert_eq!((sources["title"].as_str(), sources["language"].as_str(), sources["reading"].as_bool()), (Some("Japan and tech"), Some("zh-CN"), Some(true)));
    assert_eq!(ids(&sources), vec!["news-yahoo-co-jp", "news-ycombinator-com", "www-nikkei-com"]);
    let state = |id: &str| sources["sources"].as_array().unwrap().iter().find(|s| s["id"] == id).unwrap().clone();
    assert_eq!((state("news-yahoo-co-jp")["state"].as_str(), state("news-yahoo-co-jp")["checked_at"].as_i64()), (Some("ok"), Some(1764001800000)));
    assert_eq!(state("news-ycombinator-com")["state"], "needs_upgrade", "an open upgrade request");
    assert_eq!(state("www-nikkei-com")["state"], "ok");
    assert!(state("news-yahoo-co-jp").get("maintainer").is_none() && sources.get("gardens").is_none());
    assert_eq!(sources["updated_at"], 1764001800000_i64);
    assert_eq!(owner.header("cache-control"), Some("no-cache"));
    let etag = owner.header("etag").unwrap().to_string();
    let again = call(&net, reqwest::Method::GET, &format!("{news}/sources.json"), Some("tok-alice"), &[("if-none-match", &etag)], None).await;
    assert_eq!((again.status, again.header("etag")), (304, Some(etag.as_str())));

    // Kai is invited: the login source stays the owner's.
    let kai = get(&net, &format!("{news}/sources.json"), Some("tok-kai")).await.json();
    assert_eq!(ids(&kai), vec!["news-yahoo-co-jp", "news-ycombinator-com"]);
    assert_eq!(kai["reading"], false);
    assert_eq!(get(&net, &format!("{news}/a/{NIKKEI_ARTICLE}.json"), Some("tok-kai")).await.status, 404);
    assert_eq!(get(&net, &format!("{news}/feed/www-nikkei-com.json"), Some("tok-kai")).await.status, 404);
    assert_eq!(get(&net, &format!("{news}/a/{NIKKEI_ARTICLE}.json"), Some("tok-alice")).await.status, 200);
    assert_eq!(get(&net, &format!("{news}/feed/www-nikkei-com.json"), Some("tok-alice")).await.status, 200);
    let article = get(&net, &format!("{news}/a/{YAHOO_ARTICLE}.json"), Some("tok-kai")).await;
    assert_eq!(article.status, 200);
    // `%40` works as well as `@`.
    assert_eq!(get(&net, &format!("{}/sources.json", news.replace('@', "%40")), Some("tok-kai")).await.status, 200);

    // Lin is not invited; anonymous visitors are not let in; a bad session is refused.
    assert_eq!(get(&net, &format!("{news}/sources.json"), Some("tok-lin")).await.status, 403);
    assert_eq!(get(&net, &format!("{news}/sources.json"), None).await.status, 403);
    assert_eq!(get(&net, &format!("{news}/a/{YAHOO_ARTICLE}.json"), None).await.status, 403);
    assert_eq!(get(&net, &format!("{news}/sources.json"), Some("not-a-token")).await.status, 401);

    // A garden open to guests: anonymous visitors and Lin read its sources that need no login.
    let open = app("open");
    for token in [None, Some("tok-lin")] {
        let sources = get(&net, &format!("{open}/sources.json"), token).await;
        assert_eq!(sources.status, 200);
        assert_eq!(ids(&sources.json()), vec!["news-yahoo-co-jp"]);
        assert_eq!(sources.json()["title"], open.split('@').next().unwrap(), "an empty grant title is the app id");
        assert_eq!(get(&net, &format!("{open}/a/{YAHOO_ARTICLE}.json"), token).await.status, 200);
        assert_eq!(get(&net, &format!("{open}/a/{NIKKEI_ARTICLE}.json"), token).await.status, 404, "a login source");
    }
    // `login: true` gives the login source to others too.
    let paid = app("paid");
    assert_eq!(get(&net, &format!("{paid}/a/{NIKKEI_ARTICLE}.json"), None).await.status, 200);
    assert_eq!(ids(&get(&net, &format!("{paid}/sources.json"), None).await.json()), vec!["www-nikkei-com"]);
    // Sources not granted to the garden.
    assert_eq!(get(&net, &format!("{paid}/a/{YAHOO_ARTICLE}.json"), Some("tok-alice")).await.status, 404);
    assert_eq!(get(&net, &format!("{paid}/feed/news-yahoo-co-jp.json"), Some("tok-alice")).await.status, 404);
    assert_eq!(get(&net, &format!("{open}/feed/news-ycombinator-com.json"), Some("tok-alice")).await.status, 404);

    // Not installed, not granted, another user's App, not an AppInstanceId, a missing article.
    for path in [
        format!("{}/sources.json", app("gone")),
        format!("{}/sources.json", app("ungranted")),
        "garden-news.bob.bns.did@bob/sources.json".to_string(),
        "garden-news/sources.json".to_string(),
        format!("{news}/a/0000000000000000.json"),
        format!("{news}/a/../spider.json"),
        format!("{news}/unknown.json"),
    ] {
        assert_eq!(get(&net, &path, Some("tok-alice")).await.status, 404, "{path}");
    }
}

/// Image keys become relative `img/<sha256>.<ext>`; an image is given when any source of the
/// garden is readable to the visitor, with an immutable cache.
#[tokio::test(flavor = "multi_thread")]
async fn images_are_rewritten_and_served() {
    let net = garden_net().await;
    let news = app("news");
    let (a1, b2, c3) = (img("a1", "jpg"), img("b2", "jpg"), img("c3", "png"));
    let feed = get(&net, &format!("{news}/feed/news-yahoo-co-jp.json"), Some("tok-kai")).await.json();
    assert_eq!(feed["items"][0]["image"], format!("img/{b2}"));
    assert_eq!(feed["items"][1]["image"], Value::Null);
    let article = get(&net, &format!("{news}/a/{YAHOO_ARTICLE}.json"), Some("tok-kai")).await.json();
    let srcs: Vec<Value> = article["blocks"].as_array().unwrap().iter().filter(|b| b["type"] == "img").map(|b| b["src"].clone()).collect();
    assert_eq!(srcs, vec![json!(format!("img/{a1}")), json!(format!("img/{c3}")), Value::Null]);
    assert_eq!(article["thumb"], format!("img/{b2}"));
    let keys: Vec<&str> = article["images"].as_object().unwrap().values().map(|i| i["key"].as_str().unwrap()).collect();
    assert_eq!(keys, vec![format!("img/{a1}"), format!("img/{c3}")]);
    assert_eq!(article["title"]["t"], "半导体出口新规下月生效，日本设备厂商受影响", "the rest is as the library has it");

    let image = get(&net, &format!("{news}/img/{b2}"), Some("tok-kai")).await;
    assert_eq!(image.status, 200);
    assert_eq!(image.body, b"\xff\xd8\xff\xe0 thumbnail");
    assert_eq!(image.header("content-type"), Some("image/jpeg"));
    assert_eq!(image.header("cache-control"), Some("private, max-age=31536000, immutable"));
    let etag = image.header("etag").unwrap().to_string();
    let again = call(&net, reqwest::Method::GET, &format!("{news}/img/{b2}"), Some("tok-kai"), &[("if-none-match", &etag)], None).await;
    assert_eq!(again.status, 304);
    assert_eq!(get(&net, &format!("{news}/img/{a1}"), Some("tok-kai")).await.status, 404, "not stored");
    assert_eq!(get(&net, &format!("{news}/img/x.jpg"), Some("tok-kai")).await.status, 404);
    // `quiet` grants only a login source: anonymous visitors can read none of it.
    let quiet = app("quiet");
    assert_eq!(ids(&get(&net, &format!("{quiet}/sources.json"), None).await.json()), Vec::<&str>::new());
    assert_eq!(get(&net, &format!("{quiet}/img/{b2}"), None).await.status, 404);
    assert_eq!(get(&net, &format!("{quiet}/img/{b2}"), Some("tok-alice")).await.status, 200);
}

/// CORS: the App's hosts and the request's own host; a foreign Origin is refused; no Origin, no
/// CORS headers; preflight.
#[tokio::test(flavor = "multi_thread")]
async fn origins_are_the_apps_hosts() {
    let net = garden_net().await;
    let path = format!("{}/sources.json", app("news"));
    let good = call(&net, reqwest::Method::GET, &path, Some("tok-alice"), &[("origin", "https://garden-news.alice.test")], None).await;
    assert_eq!(good.status, 200);
    assert_eq!(good.header("access-control-allow-origin"), Some("https://garden-news.alice.test"));
    assert_eq!(good.header("access-control-allow-credentials"), Some("true"));
    assert!(good.header("vary").unwrap().contains("Origin"));
    let dash = call(&net, reqwest::Method::GET, &path, Some("tok-alice"), &[("origin", "https://garden-news-alice.test:3443")], None).await;
    assert_eq!(dash.header("access-control-allow-origin"), Some("https://garden-news-alice.test:3443"));
    let same = format!("http://127.0.0.1:{}", net.n("alice").port);
    let own = call(&net, reqwest::Method::GET, &path, Some("tok-alice"), &[("origin", &same)], None).await;
    assert_eq!((own.status, own.header("access-control-allow-origin")), (200, Some(same.as_str())), "the page's own host");
    let bad = call(&net, reqwest::Method::GET, &path, Some("tok-alice"), &[("origin", "https://evil.alice.test")], None).await;
    assert_eq!(bad.status, 403);
    assert!(bad.header("access-control-allow-origin").is_none());
    let none = get(&net, &path, Some("tok-alice")).await;
    assert_eq!(none.status, 200);
    assert!(none.header("access-control-allow-origin").is_none());
    // Errors carry CORS headers for a good Origin, so the page can tell them apart.
    let denied = call(&net, reqwest::Method::GET, &path, Some("tok-lin"), &[("origin", "https://garden-news.alice.test")], None).await;
    assert_eq!((denied.status, denied.header("access-control-allow-origin")), (403, Some("https://garden-news.alice.test")));

    let preflight = |origin: &'static str| {
        let net = &net;
        let path = path.clone();
        async move {
            call(net, reqwest::Method::OPTIONS, &path, None, &[("origin", origin), ("access-control-request-method", "GET"), ("access-control-request-headers", "authorization")], None).await
        }
    };
    let ok = preflight("https://garden-news.alice.test").await;
    assert_eq!(ok.status, 204);
    assert_eq!(ok.header("access-control-allow-origin"), Some("https://garden-news.alice.test"));
    assert!(ok.header("access-control-allow-headers").unwrap().contains("Authorization"));
    assert!(ok.header("access-control-allow-methods").unwrap().contains("POST"));
    assert_eq!(ok.header("access-control-max-age"), Some("600"));
    assert_eq!(preflight("https://evil.alice.test").await.status, 403);
    let nothing = call(&net, reqwest::Method::OPTIONS, &path, None, &[], None).await;
    assert_eq!(nothing.status, 204);
    assert!(nothing.header("access-control-allow-origin").is_none());
}

/// `POST _read`: the owner's batch, checked whole, written under `_read/<yyyymmdd>/<ulid>.json`
/// for 90 days; not written while reading records are off.
#[tokio::test(flavor = "multi_thread")]
async fn reading_records_are_the_owners() {
    let net = garden_net().await;
    let alice = net.n("alice");
    let path = format!("{}/_read", app("news"));
    let batch = serde_json::to_vec(&fixture("read_batch.json")).unwrap();
    let post = |token: Option<&'static str>, body: Vec<u8>, origin: Option<&'static str>| {
        let net = &net;
        let path = path.clone();
        async move {
            let headers: Vec<(&str, &str)> = origin.map(|o| vec![("origin", o)]).unwrap_or_default();
            call(net, reqwest::Method::POST, &path, token, &headers, Some(body)).await
        }
    };
    let records = || async {
        let bucket = alice.station.bucket(HOMESTATION_BUCKET_SPIDER).unwrap();
        let req = ListRequest { prefix: "_read/".into(), ..Default::default() };
        alice.station.store.buckets().await.unwrap().list_objects(&bucket, &req).await.unwrap().items
    };

    assert_eq!(post(Some("tok-alice"), batch.clone(), Some("https://garden-news.alice.test")).await.status, 204);
    let written = records().await;
    assert_eq!(written.len(), 1);
    let key = &written[0].key;
    let parts: Vec<&str> = key.split('/').collect();
    assert_eq!(parts.len(), 3, "{key}");
    assert!(parts[1].len() == 8 && parts[1].bytes().all(|b| b.is_ascii_digit()), "{key}");
    let ulid = parts[2].strip_suffix(".json").unwrap();
    assert!(ulid.len() == 26 && ulid.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase()), "{key}");
    let expires = written[0].expires_at.unwrap() - homestation::now_ms();
    assert!((89 * 86_400_000..=90 * 86_400_000).contains(&expires), "{expires}");
    let stored = alice.station.store.read_file(written[0].obj_id.as_deref().unwrap()).await.unwrap().unwrap();
    assert_eq!(stored, batch, "written as posted");

    assert_eq!(post(Some("tok-kai"), batch.clone(), None).await.status, 403, "only the owner reports");
    assert_eq!(post(None, batch.clone(), None).await.status, 403);
    assert_eq!(post(Some("tok-alice"), b"[]".to_vec(), None).await.status, 400);
    assert_eq!(post(Some("tok-alice"), br#"[{"article":"7eec8758d56a244a"}]"#.to_vec(), None).await.status, 400);
    assert_eq!(post(Some("tok-alice"), vec![b' '; 16 * 1024 + 1], None).await.status, 400);
    assert_eq!(post(Some("tok-alice"), batch.clone(), Some("https://evil.alice.test")).await.status, 403);
    assert_eq!(records().await.len(), 1);

    put(alice, "_data/spider.json", &spider_json(false), "application/json").await;
    assert_eq!(post(Some("tok-alice"), batch.clone(), None).await.status, 204, "off: answered, not written");
    assert_eq!(records().await.len(), 1);
    assert_eq!(get(&net, &format!("{}/sources.json", app("news")), Some("tok-alice")).await.json()["reading"], false);
}

fn shell(publisher: &str, title: &str, nonce: &str) -> Value {
    let url = format!("https://news.example/{nonce}");
    json!({
        "kind": "post", "publisher": publisher, "iat": homestation::now_s(), "nonce": nonce,
        "content": { "type": "article", "title": title },
        "link": url,
        "source": { "kind": "web", "original_url": url, "captured_at_ms": homestation::now_ms() },
    })
}

/// `events.json`: HomeStation's events with the members that are articles of readable sources.
#[tokio::test(flavor = "multi_thread")]
async fn events_come_from_homestation() {
    let net = garden_net().await;
    let owner = did_of("alice");
    let capture = |title: &'static str, nonce: &'static str, source: &'static str, article: &'static str| {
        let net = &net;
        let owner = owner.clone();
        async move {
            let spider = json!({ "source": source, "source_title": source, "needs": if source == "www-nikkei-com" { "login" } else { "http" }, "article": article, "url": format!("https://news.example/{nonce}") });
            net.rpc("alice", "capture.put", json!({ "object": shell(&owner, title, nonce), "spider": spider })).await["obj_id"].as_str().unwrap().to_string()
        }
    };
    let yahoo = capture("Export rules", "y1", "news-yahoo-co-jp", YAHOO_ARTICLE).await;
    let nikkei = capture("Export rules, the paid view", "n1", "www-nikkei-com", NIKKEI_ARTICLE).await;
    let events = json!([
        { "id": "e-export", "title": "Export rules", "summary": "New rules next month", "members": [ { "obj_id": yahoo, "adds": "the rules" }, { "obj_id": nikkei, "adds": "what makers say" } ] },
        { "id": "e-paid", "title": "Only paid", "summary": "", "members": [ { "obj_id": nikkei } ] },
    ]);
    net.rpc("alice", "events.put", json!({ "events": events })).await;

    let news = app("news");
    let kai = get(&net, &format!("{news}/events.json"), Some("tok-kai")).await.json();
    assert_eq!(kai["schema"], "buckyos.garden.events/1");
    let listed = kai["events"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "an event without a readable article is not listed: {kai}");
    assert_eq!((listed[0]["id"].as_str(), listed[0]["title"].as_str()), (Some("e-export"), Some("Export rules")));
    assert_eq!(listed[0]["articles"], json!([{ "id": YAHOO_ARTICLE, "adds": "the rules", "title": "Export rules", "source": "news-yahoo-co-jp", "at": listed[0]["articles"][0]["at"] }]));
    assert!(listed[0]["articles"][0]["at"].as_i64().unwrap() > 0);
    let owner_view = get(&net, &format!("{news}/events.json"), Some("tok-alice")).await.json();
    assert_eq!(owner_view["events"].as_array().unwrap().len(), 2);
    let export = owner_view["events"].as_array().unwrap().iter().find(|e| e["id"] == "e-export").unwrap();
    assert_eq!(export["articles"].as_array().unwrap().len(), 2);
    assert!(owner_view["updated_at"].as_i64().unwrap() > 0);
}
