use crate::access::Cap;
use crate::id::is_valid_id;
use crate::model::{EntityRow, ReadCtx, ROOT_ID, SCOPE_SHARED, TYPE_ASSET, TYPE_CONTAINER};
use crate::plan::Planner;
use crate::{WsError, WsResult};
use serde_json::Value;

pub const SELECTOR: &str = r#"{"key":"config","kind":"entity_prop","name":"theme"}"#;

pub fn theme(e: &EntityRow) -> Option<&Value> {
    if e.type_id != TYPE_CONTAINER || !matches!(e.payload.get("kind")?.as_str(), Some("root" | "surface")) {
        return None;
    }
    e.payload.get("config")?.get("theme")
}

pub fn art_ids(theme: &Value) -> impl Iterator<Item = &str> {
    theme["art"].as_object().into_iter().flatten().flat_map(|(_, slots)| slots.as_object().into_iter().flatten())
        .filter_map(|(_, image)| image["entity_id"].as_str())
}

pub fn retain_art(theme: &mut Value, keep: impl Fn(&str) -> bool) {
    for slots in theme.get_mut("art").and_then(Value::as_object_mut).into_iter().flatten().filter_map(|(_, v)| v.as_object_mut()) {
        for image in slots.values_mut() {
            if image["entity_id"].as_str().is_some_and(|id| !keep(id)) {
                *image = Value::Null;
            }
        }
    }
}

fn check_picture(e: &EntityRow, path: &str) -> WsResult<()> {
    if e.scope != SCOPE_SHARED || !matches!(e.payload.get("media_type").and_then(Value::as_str), Some("image/png" | "image/jpeg" | "image/webp" | "image/gif")) {
        return Err(WsError::invalid_schema(format!("{path} must reference a shared PNG, JPEG, WebP or GIF picture")));
    }
    if e.payload.get("size").and_then(Value::as_u64).is_none_or(|n| n > 512 * 1024) {
        return Err(WsError::limit(format!("{path} exceeds 512 KiB")));
    }
    Ok(())
}

pub(crate) fn check_themes(p: &Planner) -> WsResult<()> {
    if p.env.replay {
        return Ok(());
    }
    for (id, e) in &p.ov.entities {
        if !e.alive() {
            continue;
        }
        if e.type_id == TYPE_ASSET && e.created_seq != p.seq() {
            for r in p.ov.refs_to(id)?.iter().filter(|r| r.src_selector == SELECTOR) {
                check_picture(e, "config.theme.art")?;
                if r.src_entity_id == ROOT_ID && !p.env.import && p.ov.base.entity(id)?.is_some_and(|b| b.payload != e.payload) {
                    p.require(ROOT_ID, Cap::Manage)?;
                }
            }
        }
        let Some(art) = theme(e).and_then(|t| t.get("art")) else { continue };
        let before = p.ov.base.entity(id)?;
        let old = before.as_ref().filter(|e| e.alive()).and_then(theme).and_then(|t| t.get("art"));
        if Some(art) == old {
            continue;
        }
        let variants = art.as_object().ok_or_else(|| WsError::invalid_schema("config.theme.art must be an object"))?;
        for (name, value) in variants {
            let slots = value.as_object().filter(|_| is_valid_id(name)).ok_or_else(|| WsError::invalid_schema(format!("invalid config.theme.art.{name}")))?;
            for (slot, image) in slots {
                let path = format!("config.theme.art.{name}.{slot}");
                if !is_valid_id(slot) || !(image.is_null() || (image.as_object().is_some_and(|ref_map| ref_map.len() == 1)
                    && image["entity_id"].as_str().is_some_and(is_valid_id))) {
                    return Err(WsError::invalid_schema(format!("{path} must be a local {{entity_id}} or null")));
                }
                if image.is_null() || old.is_some_and(|v| v[name][slot] == *image) {
                    continue;
                }
                if let Some(asset) = p.check_ref_target(image, Some(&[TYPE_ASSET])).map_err(|err| err.at(&path))? {
                    check_picture(&asset, &path)?;
                }
            }
        }
    }
    Ok(())
}
