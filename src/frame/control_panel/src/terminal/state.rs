use super::{local::Local, Device, Result};
use crate::agent_mgr::AgentKv;
use buckyos_api::terminal_layout::{
    valid_id, valid_title, Kind, Layout, Status, Tab, MAX_OPERATIONS, MAX_TABS,
};
use buckyos_kit::KVAction;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

const LEASE: Duration = Duration::from_secs(5);
const MAX_LIVE: usize = 8;

pub(super) struct Store<'a> {
    pub kv: &'a dyn AgentKv,
    pub key: &'a str,
}

impl Store<'_> {
    async fn load(&self) -> Result<(Layout, Option<u64>)> {
        match self.kv.get(self.key).await.map_err(|_| "storage")? {
            None => Ok((Layout::default(), None)),
            Some((raw, version)) => Ok((
                Layout::parse(self.key, &raw).map_err(|_| "storage")?,
                Some(version),
            )),
        }
    }

    async fn save(&self, old: &Layout, new: &mut Layout) -> Result<()> {
        if old == new {
            return Ok(());
        }
        let (current, version) = self.load().await?;
        if current != *old {
            return Err("conflict");
        }
        new.revision = old.revision.checked_add(1).ok_or("storage")?;
        if !new.valid() {
            return Err("invalid");
        }
        let raw = serde_json::to_string(new).map_err(|_| "storage")?;
        let action = match version {
            Some(_) => KVAction::Update(raw),
            None => KVAction::Create(raw),
        };
        self.kv
            .exec_tx(
                HashMap::from([(self.key.into(), action)]),
                version.map(|v| (self.key.into(), v)),
            )
            .await
            .map_err(|_| "storage")
    }
}

struct Lease {
    client: String,
    token: String,
    until: Instant,
}

#[derive(Default)]
pub(super) struct Room {
    loaded: bool,
    pub layout: Layout,
    local: HashMap<String, Arc<Local>>,
    leases: HashMap<String, Lease>,
    pub sending: HashSet<String>,
    pub settled: HashMap<String, String>,
}

impl Room {
    pub async fn load(&mut self, store: &Store<'_>, refresh: bool) -> Result<()> {
        if refresh || !self.loaded {
            self.loaded = false;
            self.layout = store.load().await?.0;
            self.loaded = true;
        }
        Ok(())
    }

    pub async fn commit(&mut self, store: &Store<'_>, mut layout: Layout) -> Result<()> {
        self.loaded = false;
        store.save(&self.layout, &mut layout).await?;
        self.layout = layout;
        self.loaded = true;
        Ok(())
    }

    pub async fn open(&mut self, store: &Store<'_>, device: impl FnOnce() -> Device) -> Result<()> {
        let ended = self
            .layout
            .tabs
            .iter()
            .filter(|tab| {
                tab.status == Status::PendingClose
                    && self
                        .local
                        .get(&tab.id)
                        .is_some_and(|session| session.exited())
            })
            .map(|tab| tab.id.clone())
            .collect::<Vec<_>>();
        for id in ended {
            self.remove(store, &id).await?;
        }
        if self.layout.tabs.is_empty() {
            let id = Uuid::new_v4().to_string();
            self.add(store, &id, device(), false).await?;
        }
        Ok(())
    }

    pub fn view(&self) -> Value {
        let tabs = self
            .layout
            .tabs
            .iter()
            .map(|tab| {
                json!({
                    "id": tab.id, "kind": tab.kind, "name": tab.name, "title": tab.title,
                    "device_id": tab.device_id, "pending_close": tab.status == Status::PendingClose && self.local.contains_key(&tab.id),
                })
            })
            .collect::<Vec<_>>();
        json!({"revision":self.layout.revision, "tabs":tabs, "selected":self.layout.selected})
    }

    pub fn tab(&self, id: &str) -> Result<&Tab> {
        self.layout
            .tabs
            .iter()
            .find(|t| t.id == id)
            .ok_or("removed")
    }

    pub fn local(&self, id: &str) -> Option<Arc<Local>> {
        self.local.get(id).cloned()
    }

    pub fn full(&self) -> bool {
        self.local.values().filter(|s| !s.exited()).count() >= MAX_LIVE
    }

    pub fn lease(&mut self, id: &str, client: &str, takeover: bool) -> Option<String> {
        let now = Instant::now();
        if takeover || !self.leases.get(id).is_some_and(|l| l.until > now) {
            self.leases.insert(
                id.to_owned(),
                Lease {
                    client: client.into(),
                    token: Uuid::new_v4().to_string(),
                    until: now + LEASE,
                },
            );
        }
        let lease = self.leases.get_mut(id).filter(|l| l.client == client)?;
        lease.until = now + LEASE;
        Some(lease.token.clone())
    }

    pub fn detach(&mut self, client: &str) {
        self.leases.retain(|_, l| l.client != client);
    }

    pub fn control(&mut self, id: &str, client: &str, token: &Value) -> Result<()> {
        let now = Instant::now();
        let lease = self
            .leases
            .get_mut(id)
            .filter(|l| {
                l.until > now && l.client == client && token.as_str() == Some(l.token.as_str())
            })
            .ok_or("read_only")?;
        lease.until = now + LEASE;
        Ok(())
    }

    pub async fn add(
        &mut self,
        store: &Store<'_>,
        id: &str,
        device: Device,
        retry: bool,
    ) -> Result<()> {
        if !valid_id(id) || self.layout.closed.iter().any(|closed| closed == id) {
            return Err("invalid");
        }
        let mut layout = self.layout.clone();
        let local = device.device_id == "ood1";
        let position = match layout.tabs.iter().position(|t| t.id == id) {
            Some(i) if layout.tabs[i].device_id != device.device_id => return Err("conflict"),
            Some(i) if retry && local && matches!(layout.tabs[i].status, Status::Failed(_)) => i,
            Some(_) => return Ok(()),
            None if retry => return Err("removed"),
            None if layout.tabs.len() >= MAX_TABS => return Err("limit"),
            None => {
                layout.tabs.push(Tab {
                    id: id.into(),
                    kind: if local { Kind::Local } else { Kind::Remote },
                    device_id: device.device_id,
                    name: device.name,
                    title: String::new(),
                    binding: String::new(),
                    status: Status::Live,
                    operations: vec![],
                });
                layout.selected = Some(id.into());
                layout.tabs.len() - 1
            }
        };
        let tab = &mut layout.tabs[position];
        if !local && device.reason.is_some() {
            return Err("unavailable");
        }
        if !tab.binding.is_empty() && !device.binding.is_empty() && tab.binding != device.binding {
            return Err("revoked");
        }
        if !device.binding.is_empty() {
            tab.binding = device.binding;
        }
        if local && self.full() {
            return Err("limit");
        }
        tab.status = device.reason.map_or(Status::Live, Status::Failed);
        let spawn = local && matches!(tab.status, Status::Live);
        self.commit(store, layout).await?;
        if spawn {
            match tokio::task::spawn_blocking(|| Local::spawn(100, 30))
                .await
                .unwrap_or(Err("unavailable"))
            {
                Ok(local) => {
                    self.local.insert(id.into(), Arc::new(local));
                }
                Err(reason) => {
                    self.status(store, id, Status::Failed(reason.into()))
                        .await?
                }
            }
        }
        Ok(())
    }

    pub async fn edit(
        &mut self,
        store: &Store<'_>,
        method: &str,
        id: &str,
        params: &Value,
    ) -> Result<()> {
        let mut next = self.layout.clone();
        match method {
            "terminal.select" => next.selected = Some(self.tab(id)?.id.clone()),
            "terminal.rename" => {
                let title = params["title"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| valid_title(s))
                    .ok_or("invalid")?;
                next.tabs
                    .iter_mut()
                    .find(|t| t.id == id)
                    .ok_or("removed")?
                    .title = title.into();
            }
            "terminal.reorder" => {
                let ids = params["ids"]
                    .as_array()
                    .filter(|v| v.len() == next.tabs.len())
                    .ok_or("conflict")?;
                next.tabs = ids
                    .iter()
                    .map(|id| self.tab(id.as_str().ok_or("invalid")?).cloned())
                    .collect::<Result<_>>()?;
            }
            _ => return Err("invalid"),
        }
        self.commit(store, next).await
    }

    pub async fn status(&mut self, store: &Store<'_>, id: &str, status: Status) -> Result<()> {
        let mut next = self.layout.clone();
        next.tabs
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or("removed")?
            .status = status;
        self.commit(store, next).await?;
        self.leases.remove(id);
        Ok(())
    }

    pub async fn block(&mut self, store: &Store<'_>, id: &str, reason: &str) -> Result<()> {
        self.local.remove(id);
        self.status(store, id, Status::Blocked(reason.into())).await
    }

    pub async fn remove(&mut self, store: &Store<'_>, id: &str) -> Result<()> {
        let mut next = self.layout.clone();
        let Some(i) = next.tabs.iter().position(|t| t.id == id) else {
            return Ok(());
        };
        next.tabs.remove(i);
        if next.selected.as_deref() == Some(id) {
            next.selected = next
                .tabs
                .get(i)
                .or_else(|| next.tabs.last())
                .map(|t| t.id.clone());
        }
        next.closed.push(id.into());
        if next.closed.len() > MAX_TABS {
            next.closed.remove(0);
        }
        self.commit(store, next).await?;
        self.local.remove(id);
        self.leases.remove(id);
        self.sending.remove(id);
        self.settled.remove(id);
        Ok(())
    }

    pub async fn close(
        &mut self,
        store: &Store<'_>,
        id: &str,
        client: &str,
        lease: &Value,
    ) -> Result<()> {
        if let Some(session) = self.local(id).filter(|session| !session.exited()) {
            if self.tab(id)?.status != Status::PendingClose {
                self.control(id, client, lease)?;
                self.status(store, id, Status::PendingClose).await?;
            }
            session.terminate()?;
            if !session.exited() {
                return Ok(());
            }
        }
        self.remove(store, id).await
    }

    pub async fn reserve(&mut self, store: &Store<'_>, id: &str, operation: &str) -> Result<bool> {
        let tab = self.tab(id)?;
        if !valid_id(operation) || tab.kind != Kind::Remote || tab.status != Status::Live {
            return Err("invalid");
        }
        if tab.operations.iter().any(|op| op == operation) {
            return Ok(false);
        }
        if self.sending.contains(id) || tab.operations.last() != self.settled.get(id) {
            return Err("busy");
        }
        let mut next = self.layout.clone();
        let ops = &mut next
            .tabs
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or("removed")?
            .operations;
        ops.push(operation.into());
        if ops.len() > MAX_OPERATIONS {
            ops.remove(0);
        }
        self.commit(store, next).await?;
        self.sending.insert(id.into());
        Ok(true)
    }
}

#[cfg(all(unix, test))]
#[tokio::test]
async fn limit_and_controlled_close_preserve_the_other_live_sessions() {
    use crate::agent_mgr::tests::MemoryKv;
    use buckyos_api::terminal_layout::PREFIX;
    let key = format!("{PREFIX}{}", "a".repeat(64));
    let kv = MemoryKv::default();
    let store = Store { kv: &kv, key: &key };
    let mut room = Room::default();
    let mut layout = Layout::default();
    for _ in 0..MAX_LIVE {
        let id = Uuid::new_v4().to_string();
        layout.tabs.push(Tab {
            id: id.clone(),
            kind: Kind::Local,
            name: "OOD1".into(),
            device_id: "ood1".into(),
            binding: "test".into(),
            title: String::new(),
            status: Status::Live,
            operations: vec![],
        });
        room.local
            .insert(id, Arc::new(super::local::tests::local()));
    }
    let id = layout.tabs[0].id.clone();
    layout.selected = Some(id.clone());
    room.commit(&store, layout).await.unwrap();
    let extra = Device {
        kind: "local".into(),
        name: "OOD1".into(),
        device_id: "ood1".into(),
        binding: "test".into(),
        os: "unix".into(),
        reason: None,
    };
    let new_id = Uuid::new_v4().to_string();
    assert_eq!(room.add(&store, &new_id, extra, false).await, Err("limit"));
    assert_eq!(room.layout.tabs.len(), MAX_LIVE);
    let old = json!(room.lease(&id, "old", false).unwrap());
    let new = json!(room.lease(&id, "new", true).unwrap());
    assert_eq!(room.close(&store, &id, "old", &old).await, Err("read_only"));
    assert!(room.full());
    let session = room.local(&id).unwrap();
    room.close(&store, &id, "new", &new).await.unwrap();
    if let Ok(tab) = room.tab(&id) {
        assert!(tab.status == Status::PendingClose);
        assert!(room.control(&id, "new", &new).is_err());
        tokio::time::timeout(Duration::from_secs(3), async {
            while !session.exited() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        room.open(&store, || panic!("must not open another shell"))
            .await
            .unwrap();
    }
    assert!(session.exited());
    assert_eq!(room.layout.tabs.len(), MAX_LIVE - 1);
    assert!(room.local.values().all(|local| !local.exited()));
}
