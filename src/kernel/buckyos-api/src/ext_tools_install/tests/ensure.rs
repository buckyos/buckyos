//! A use of an online item: asks once, waits, and takes the answer to its own request.

use super::*;
use std::sync::{Arc, Mutex};

fn entry(state: ExtToolsOnlineState, request_ms: u64, error: Option<&str>) -> ExtToolsOnlineEntry {
    ExtToolsOnlineEntry {
        id: "chromium".into(),
        package: "ext-core".into(),
        version: "1".into(),
        auto: true,
        platform: "linux-x86_64".into(),
        source: ExtToolsOnlineSource { url: "https://example.org/c.zip".into(), sha256: "00".into(), size_bytes: 100, format: "zip".into(), into: None, rename: Vec::new(), overlay: None },
        status: ExtToolsOnlineStatus { state, version: "1".into(), size_bytes: 100, downloaded_bytes: 40, error: error.map(str::to_string), updated_at_ms: 1 },
        request_ms,
    }
}

fn step(entry: &ExtToolsOnlineEntry, asked_ms: Option<u64>, now_ms: u64) -> OnlineItemStep {
    online_item_step("chromium", &entry.status, entry.request_ms, asked_ms, now_ms)
}

#[test]
fn a_use_asks_once_and_takes_the_answer_to_its_own_request() {
    use ExtToolsOnlineState::*;
    assert_eq!(step(&entry(Ready, 0, None), None, 10), OnlineItemStep::Ready);
    assert_eq!(step(&entry(Downloading, 0, None), None, 10), OnlineItemStep::Waiting { downloaded_bytes: 40, size_bytes: 100 });
    assert_eq!(step(&entry(Missing, 0, None), None, 10), OnlineItemStep::Ask);
    assert_eq!(step(&entry(Failed, 5, Some("no network")), None, 10), OnlineItemStep::Ask, "an earlier failure is asked for again");
    assert_eq!(step(&entry(Failed, 5, Some("no network")), Some(20), 30), OnlineItemStep::Waiting { downloaded_bytes: 0, size_bytes: 100 }, "not answered yet");
    assert_eq!(
        step(&entry(Failed, 20, Some("no network")), Some(20), 30),
        OnlineItemStep::Failed("downloading chromium failed: no network".into())
    );
    assert!(matches!(step(&entry(Missing, 25, None), Some(20), 30), OnlineItemStep::Failed(e) if e.contains("still missing")));
    let late = 20 + EXT_TOOLS_ONLINE_UNANSWERED.as_millis() as u64 + 1;
    assert!(matches!(step(&entry(Failed, 5, None), Some(20), late), OnlineItemStep::Failed(e) if e.contains("did not answer")));
}

/// A node whose record moves one step at each look, the way a reconciler answers a request.
struct Node {
    looks: Mutex<Vec<ExtToolsOnlineEntry>>,
    requests: Mutex<Vec<String>>,
    asked_ms: u64,
}

#[async_trait::async_trait]
impl OnlineItemNode for Node {
    async fn online(&self) -> ExtToolsResult<BTreeMap<String, ExtToolsOnlineEntry>> {
        let mut looks = self.looks.lock().unwrap();
        let now = if looks.len() > 1 { looks.remove(0) } else { looks[0].clone() };
        Ok(BTreeMap::from([(now.id.clone(), now)]))
    }

    async fn request(&self, item: &str, package: &str) -> ExtToolsResult<u64> {
        self.requests.lock().unwrap().push(format!("{package}/{item}"));
        Ok(self.asked_ms)
    }
}

#[tokio::test]
async fn ensure_asks_for_a_missing_item_once_and_waits_for_it() {
    use ExtToolsOnlineState::*;
    let t = now_ms();
    let node = Node { looks: Mutex::new(vec![entry(Failed, 3, Some("old")), entry(Failed, 3, Some("old")), entry(Downloading, t, None), entry(Ready, t, None)]), requests: Mutex::new(Vec::new()), asked_ms: t };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let heard = seen.clone();
    let progress = move |done: u64, size: u64| -> futures_util::future::BoxFuture<'static, ()> {
        heard.lock().unwrap().push((done, size));
        Box::pin(async {})
    };
    ensure_online_items(&node, &["chromium"], Some(&progress)).await.unwrap();
    assert_eq!(*node.requests.lock().unwrap(), vec!["ext-core/chromium".to_string()], "one request for the whole use");
    assert_eq!(*seen.lock().unwrap(), vec![(0, 100), (0, 100), (40, 100)]);

    let failing = Node { looks: Mutex::new(vec![entry(Missing, 0, None), entry(Failed, t, Some("checksum differs"))]), requests: Mutex::new(Vec::new()), asked_ms: t };
    assert_eq!(ensure_online_items(&failing, &["chromium"], None).await.unwrap_err(), "downloading chromium failed: checksum differs");
    assert_eq!(failing.requests.lock().unwrap().len(), 1, "a failure answers the use: it does not ask again");

    let unknown = Node { looks: Mutex::new(vec![entry(Ready, 0, None)]), requests: Mutex::new(Vec::new()), asked_ms: t };
    assert!(ensure_online_items(&unknown, &["fonts-noto"], None).await.unwrap_err().contains("declares the online item `fonts-noto`"));
}
