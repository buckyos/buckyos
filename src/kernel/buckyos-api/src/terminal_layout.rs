use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

pub const PREFIX: &str = "services/control_panel/terminal_layouts/";
pub const MAX_TABS: usize = 32;
pub const MAX_OPERATIONS: usize = 8;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Local,
    Remote,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Live,
    Failed(String),
    PendingClose,
    Blocked(String),
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tab {
    pub id: String,
    pub kind: Kind,
    pub device_id: String,
    pub name: String,
    pub title: String,
    pub binding: String,
    pub status: Status,
    pub operations: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub schema_version: u32,
    pub revision: u64,
    pub tabs: Vec<Tab>,
    pub selected: Option<String>,
    pub closed: Vec<String>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            schema_version: 1,
            revision: 0,
            tabs: vec![],
            selected: None,
            closed: vec![],
        }
    }
}

pub fn valid_title(text: &str) -> bool {
    text.chars().count() <= 64 && !text.chars().any(char::is_control)
}

pub fn valid_id(text: &str) -> bool {
    Uuid::parse_str(text).is_ok_and(|id| id.to_string() == text && !id.is_nil())
}

impl Layout {
    pub fn parse(key: &str, raw: &str) -> Result<Self, &'static str> {
        let layout: Self = serde_json::from_str(raw).map_err(|_| "invalid terminal layout")?;
        if !key
            .strip_prefix(PREFIX)
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            || !layout.valid()
        {
            return Err("invalid terminal scope, version or layout");
        }
        Ok(layout)
    }

    pub fn valid(&self) -> bool {
        let mut ids = HashSet::new();
        self.schema_version == 1
            && self.tabs.len() <= MAX_TABS
            && self.closed.len() <= MAX_TABS
            && self.tabs.iter().all(|t| {
                valid_id(&t.id)
                    && ids.insert(&t.id)
                    && valid_title(&t.title)
                    && !t.name.is_empty()
                    && !t.device_id.is_empty()
                    && match t.kind {
                        Kind::Local => {
                            t.operations.is_empty()
                                && t.device_id == "ood1"
                                && (!t.binding.is_empty() || matches!(t.status, Status::Failed(_)))
                        }
                        Kind::Remote => {
                            t.device_id != "ood1"
                                && !t.binding.is_empty()
                                && matches!(t.status, Status::Live | Status::Blocked(_))
                                && t.operations.len() <= MAX_OPERATIONS
                                && t.operations.iter().all(|id| valid_id(id))
                                && t.operations.iter().collect::<HashSet<_>>().len()
                                    == t.operations.len()
                        }
                    }
            })
            && self
                .selected
                .as_ref()
                .map_or(self.tabs.is_empty(), |s| ids.contains(s))
            && self.closed.iter().all(|id| valid_id(id) && ids.insert(id))
    }
}
