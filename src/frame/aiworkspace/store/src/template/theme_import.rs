use super::{invalid, merge_theme, remap_note_art, root_theme, theme_assets, TemplateFiles};
use crate::workspace::{random_id, Caller, CommitOpts, Workspace};
use aiworkspace_core::access::Cap;
use aiworkspace_core::canonical::{chunk_id, obj_id_to_filename, verify_named_object};
use aiworkspace_core::materialize::{load_ops, ObjectSource};
use aiworkspace_core::model::{ReadCtx, DATA_ID, PROTOCOL_VERSION, ROOT_ID, SCOPE_SHARED, TYPE_ASSET, TYPE_CONTAINER};
use aiworkspace_core::naming::{self, Base};
use aiworkspace_core::order_key::order_key_between;
use aiworkspace_core::plan::{clone_id, remap_ids};
use aiworkspace_core::{Code, WsError, WsResult};
use base64::Engine;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

impl TemplateFiles {
    fn part(&self, dir: &str, id: &str) -> WsResult<&[u8]> {
        let name = obj_id_to_filename(id).ok_or_else(|| invalid(format!("invalid {dir} id {id}")))?;
        self.files.get(&format!("{dir}/{name}")).map(Vec::as_slice).ok_or_else(|| invalid(format!("missing {dir}/{name}")))
    }

    fn object(&self, id: &str) -> WsResult<(&str, Value)> {
        let text = std::str::from_utf8(self.part("objects", id)?).map_err(|_| invalid(format!("invalid UTF-8 for {id}")))?;
        Ok((text, verify_named_object(id, text)?))
    }
}

impl ObjectSource for TemplateFiles {
    fn get_object(&self, id: &str) -> WsResult<String> {
        Ok(self.object(id)?.0.to_string())
    }

    fn get_file(&self, id: &str) -> WsResult<Vec<u8>> {
        let (_, file) = self.object(id)?;
        let chunk = file["content"].as_str().ok_or_else(|| invalid(format!("missing content for {id}")))?;
        let data = self.part("chunks", chunk)?;
        if chunk_id(data) != chunk || file["size"].as_u64().unwrap_or(0) != data.len() as u64 {
            return Err(invalid(format!("file hash or size mismatch for {id}")));
        }
        Ok(data.to_vec())
    }
}

fn additions(source: &Map<String, Value>, current: &Value) -> Value {
    let mut incoming = json!({});
    for key in ["art", "palettes", "tokens", "styles"] {
        let Some(groups) = source.get(key).and_then(Value::as_object) else { continue };
        for (name, group) in groups {
            if key == "art" {
                for (slot, image) in group.as_object().into_iter().flatten() {
                    if current[key][name].get(slot).is_none() && !image.is_null() {
                        incoming[key][name][slot] = image.clone();
                    }
                }
            } else if current[key].get(name).is_none() {
                incoming[key][name] = group.clone();
            }
        }
    }
    incoming
}

impl Workspace {
    pub fn template_theme(&mut self, caller: &Caller, tf: &TemplateFiles, expected: u64, variant: Option<&str>, dry_run: bool) -> WsResult<Value> {
        let access = self.require_ws(caller, Cap::Manage)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        access.require(&ctx, ROOT_ID, Cap::Read)?;
        access.require(&ctx, ROOT_ID, Cap::Update)?;
        access.require(&ctx, DATA_ID, Cap::Structure)?;
        let root = ctx.entity(ROOT_ID)?.ok_or_else(|| WsError::not_found("root"))?;
        let rev = root.key_rev("p:config.theme");
        if rev != expected {
            return Err(WsError::new(Code::RevisionConflict, "workspace theme changed since preview").with_data(json!({"theme_rev":rev})));
        }
        let current = aiworkspace_core::theme::theme(&root).cloned().unwrap_or_else(|| json!({}));
        let local = current.as_object().ok_or_else(|| WsError::invalid_schema("expected an object at config.theme"))?;
        let plan = load_ops(tf, &tf.content_root()?, &|_| None)?;
        let source = root_theme(&plan.ops).ok_or_else(|| WsError::invalid_op("template does not contain a workspace theme"))?;
        if source.get("art").and_then(Value::as_object).is_none_or(|variants| variants.is_empty()) {
            return Err(WsError::invalid_op("template has no packaged theme images"));
        }
        let mut theme = additions(source, &current);
        let needed: BTreeSet<String> = theme_assets(&theme).map(str::to_string).collect();
        let seed = format!("theme:{}:{rev}", tf.item["digest"]);
        let folder = clone_id(&seed, "/");
        let mut ops = Vec::new();
        if !needed.is_empty() {
            if ctx.entity(&folder)?.is_some() {
                return Err(WsError::new(Code::RevisionConflict, "template folder ID already in use"));
            }
            let name = naming::free_name(&naming::siblings(&ctx, DATA_ID)?, &Base::Title("Theme art".into()), SCOPE_SHARED, &folder, None);
            let order = order_key_between(ctx.children(DATA_ID)?.last().map(|e| e.order_key.as_str()), None)?;
            ops.push(json!({ "op":"entity.create", "entity_id":folder, "type_id":TYPE_CONTAINER, "parent_id":DATA_ID,
                "name":name, "order_key":order, "payload":{"kind":"folder","title":name} }));
        }
        let mut ids = BTreeMap::new();
        let mut previews = json!({});
        let mut preview_size = 0;
        let mut files = BTreeMap::new();
        for old in &needed {
            let id = clone_id(&seed, old);
            if ctx.entity(&id)?.is_some() {
                return Err(WsError::new(Code::RevisionConflict, "template image ID already in use"));
            }
            let asset = plan.ops.iter().find(|op| op["op"] == "entity.create" && op["type_id"] == TYPE_ASSET && op["entity_id"].as_str() == Some(old))
                .ok_or_else(|| invalid(format!("template image {old} not found")))?;
            let object = asset["payload"]["object_id"].as_str().filter(|s| s.starts_with("cyfile:")).ok_or_else(|| invalid("missing image file"))?;
            let data = tf.get_file(object)?;
            let (media, dim) = crate::wish::results::sniff_file(&data);
            let (width, height) = dim.ok_or_else(|| invalid(format!("invalid image {old}")))?;
            if data.len() > 512 * 1024 || !matches!(media.as_str(), "image/webp" | "image/png" | "image/jpeg") {
                return Err(invalid(format!("expected a PNG, JPEG or WebP up to 512 KiB for {old}")));
            }
            if dry_run {
                for (v, slots) in theme["art"].as_object().into_iter().flatten() {
                    if slots["hero"]["entity_id"].as_str() != Some(old) { continue; }
                    let uri = format!("data:{media};base64,{}", base64::engine::general_purpose::STANDARD.encode(&data));
                    if preview_size + uri.len() <= 1024 * 1024 {
                        preview_size += uri.len();
                        previews[v] = json!(uri);
                    }
                }
            }
            ops.push(json!({ "op":"entity.create", "entity_id":id, "type_id":TYPE_ASSET, "parent_id":folder,
                "name":old, "order_key":format!("a{:05}a", ids.len()), "payload":{"object_id":object, "image":{"width":width,"height":height}} }));
            files.insert(object.to_string(), data);
            ids.insert(old.clone(), id);
        }
        remap_note_art(&mut theme, &ids);
        remap_ids(&mut theme, &ids);
        merge_theme(theme.as_object_mut().unwrap(), local);
        if let Some(variant) = variant {
            if variant != "plain" && theme["art"].get(variant).is_none() && theme["palettes"].get(variant).is_none() {
                return Err(WsError::invalid_op("unknown theme variant"));
            }
            theme["variant"] = json!(variant);
        } else if theme.get("variant").is_none() {
            theme["variant"] = json!("plain");
        }
        let mut out = json!({ "ok":true,"workspace_id":self.workspace_id,"digest":tf.item["digest"],"head_seq":self.head_seq,
            "created":false,"ids":ids,"theme":theme,"theme_rev":rev,"count":ids.len() });
        if dry_run {
            out["previews"] = previews;
            return Ok(out);
        }
        if theme == current {
            return Ok(out);
        }
        self.check_quota(files.values().map(|b| b.len() as u64).sum(), false)?;
        for (obj, bytes) in &files {
            self.objects.put_chunk(bytes)?;
            self.objects.put_verified(obj, &tf.get_object(obj)?)?;
        }
        self.stage_loaded(caller, &files.into_keys().collect::<Vec<_>>())?;
        ops.push(json!({ "op":"entity.set_props","entity_id":ROOT_ID,"key":"config","props":{"theme":theme},"expect":{"theme":rev} }));
        let req = json!({"protocol_version":PROTOCOL_VERSION, "workspace_id":self.workspace_id, "epoch":self.epoch,
            "idempotency_key":random_id("theme/"), "origin":"import","message":"add template theme","operations":ops});
        let r = self.commit(&req, caller, &CommitOpts { internal: true, ..Default::default() });
        if r["status"] != "accepted" {
            let code = r["code"].as_str().and_then(Code::parse).unwrap_or(Code::InvalidOperation);
            return Err(WsError::new(code, r["errors"][0]["detail"].as_str().unwrap_or("cannot add theme")).with_data(json!({"commit":r})));
        }
        out["created"] = json!(true);
        out["head_seq"] = json!(self.head_seq);
        out["theme_rev"] = r["seq"].clone();
        out["commit_id"] = r["commit_id"].clone();
        Ok(out)
    }
}
