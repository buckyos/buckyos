use crate::AppInstanceId;
use log::debug;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShortcutTarget {
    App { app_instance_id: AppInstanceId },
    System { service_id: String },
}

pub const ZONE_GATEWAY_SETTINGS_KEY: &str = "services/gateway/settings";
pub const ZONE_GATEWAY_SETTINGS_SCHEMA: &str = "buckyos.gateway.settings.v1";

/// `services/gateway/settings`: the Zone's short host names. Written at boot; a Zone without it is not one this build set up.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneGatewaySettings {
    pub schema: String,
    pub shortcuts: HashMap<String, ShortcutTarget>,
}

impl Default for ZoneGatewaySettings {
    fn default() -> Self {
        Self {
            schema: ZONE_GATEWAY_SETTINGS_SCHEMA.to_string(),
            shortcuts: HashMap::new(),
        }
    }
}

impl ZoneGatewaySettings {
    pub fn parse(raw: &str) -> Result<Self, String> {
        crate::completed_install::decode_marked_json(ZONE_GATEWAY_SETTINGS_KEY, raw, ZONE_GATEWAY_SETTINGS_SCHEMA)
    }

    pub fn get_shortcut(&self, app_instance_id: &AppInstanceId) -> Vec<String> {
        debug!("get_shortcut: {}", app_instance_id);
        let mut shortcut_hosts = Vec::new();
        for (shortcut_id, shortcut_target) in self.shortcuts.iter() {
            if matches!(shortcut_target, ShortcutTarget::App { app_instance_id: target } if target == app_instance_id)
            {
                debug!("get_shortcut: {} -> {}", app_instance_id, shortcut_id);
                shortcut_hosts.push(shortcut_id.clone());
            }
        }
        shortcut_hosts
    }
}
