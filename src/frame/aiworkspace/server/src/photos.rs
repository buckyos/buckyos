use crate::{blocking, directory, s, strings, AppState};
use aiworkspace_core::{filter, value::FieldDef, Code, WsError, WsResult};
use aiworkspace_store::{directory::DirView, Caller};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub struct Context {
    pub places: Vec<Value>,
    pub items: Vec<Value>,
    footprints: Vec<Value>,
    timezone: chrono_tz::Tz,
    base: Option<NaiveDate>,
    fallback: Value,
}

fn record(v: &Value) -> Option<&str> {
    v["selector"]["record_id"].as_str().or_else(|| v.as_str())
}

fn distance(a: &Value, b: &Value) -> Option<f64> {
    let lat = a["lat"].as_f64()?.to_radians();
    let other = b["lat"].as_f64()?.to_radians();
    let dl = (a["lon"].as_f64()? - b["lon"].as_f64()?).to_radians();
    let h = ((lat - other) / 2.).sin().powi(2) + lat.cos() * other.cos() * (dl / 2.).sin().powi(2);
    Some(12742. * h.sqrt().min(1.).asin())
}

impl Context {
    pub async fn load(state: &Arc<AppState>, c: &Caller, p: &Value, view: &DirView) -> WsResult<Self> {
        let (st, caller, ws) = (state.clone(), c.clone(), s(p, "workspace_id")?.to_string());
        let [places, items, footprints] =
            ["places", "items", "footprints"].map(|k| p[k].as_str().or(view.meta[k].as_str()).map(str::to_string));
        let base = p.get("base_date").unwrap_or(&view.meta["base_date"]).clone();
        let (places, items, footprints, base) = blocking(move || {
            st.with_ws(&ws, |w| {
                let rows = |id: Option<String>| {
                    id.map(|id| w.table_rows(&caller, &id, 10000))
                        .transpose()
                        .map(Option::unwrap_or_default)
                };
                let base = if let (Some(table), Some(r), Some(f)) =
                    (base["entity_id"].as_str(), base["record_id"].as_str(), base["field_id"].as_str())
                {
                    w.table_rows(&caller, table, 10000)?
                        .into_iter()
                        .find(|row| row["record_id"] == r)
                        .map(|row| row["values"][f].clone())
                        .unwrap_or_default()
                } else {
                    base
                };
                Ok((rows(places)?, rows(items)?, rows(footprints)?, base))
            })
        })
        .await?;
        Ok(Self {
            places,
            items,
            footprints,
            timezone: view.timezone.parse().unwrap_or(chrono_tz::UTC),
            base: base.as_str().and_then(|d| d.parse().ok()),
            fallback: view.meta["place"].clone(),
        })
    }

    pub fn enrich(&self, m: &mut Value) {
        let link = m["link"].clone();
        if let Some(t) = m["captured_at"].as_str() {
            let explicit = DateTime::parse_from_rfc3339(t).ok();
            let local = explicit.or_else(|| {
                let naive = t.parse::<NaiveDateTime>().ok()?;
                self.timezone.from_local_datetime(&naive).earliest().map(|d| d.fixed_offset())
            });
            if let Some(local) = local {
                let corrected = local + chrono::Duration::seconds(link["shift_s"].as_i64().unwrap_or(0));
                m["captured_local"] = json!(corrected.to_rfc3339());
                m["timezone_inferred"] = json!(explicit.is_none());
                m["captured_date"] = json!(corrected.date_naive().to_string());
            }
        }
        if m["captured_date"].is_null() && link["date"].is_string() {
            m["captured_date"] = link["date"].clone();
        }
        if let (Some(base), Some(date)) = (self.base, m["captured_date"].as_str().and_then(|d| d.parse::<NaiveDate>().ok())) {
            m["day"] = json!((date - base).num_days());
        }
        if !link["geo"].is_null() {
            m["geo"] = link["geo"].clone();
        }
        let footprint = self.footprints.iter().map(|r| &r["values"]).find(|v| {
            v["added_by"].is_string() && v["added_by"] == m["added_by"] && v["object_id"].is_string() && v["object_id"] == m["object_id"]
        });
        let gps = self
            .places
            .iter()
            .filter_map(|r| {
                let v = &r["values"];
                let km = distance(&m["geo"], v)?;
                let radius = v["radius_km"].as_f64().or(v["ext"]["radius_km"].as_f64()).unwrap_or(2.);
                (km <= radius).then_some((km, r["record_id"].as_str()?))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1);
        let place = record(&link["place"])
            .or_else(|| record(&footprint?["place"]))
            .or(gps)
            .or_else(|| record(&self.fallback));
        if let Some(id) = place {
            m["place"] = json!(id);
            if let Some(row) = self.places.iter().find(|r| r["record_id"] == id) {
                m["place_title"] = row["values"]["title"].clone();
                if m["day"].is_null() && row["values"]["day"].is_number() {
                    m["day"] = row["values"]["day"].clone();
                }
            }
        }
        let item = record(&link["item"]).or_else(|| record(&footprint?["item"])).or_else(|| {
            let place = place?;
            let date = m["captured_date"].as_str()?;
            let mut matches = self.items.iter().filter(|r| {
                let v = &r["values"];
                let target = record(&v["place"]).or_else(|| record(&v["ext"]["place"]));
                let when = v["date"]
                    .as_str()
                    .or(v["start_date"].as_str())
                    .or_else(|| v["start"].as_str()?.get(..10));
                target == Some(place) && when == Some(date)
            });
            let first = matches.next()?;
            matches.next().is_none().then(|| first["record_id"].as_str()).flatten()
        });
        if let Some(id) = item {
            m["item"] = json!(id);
        }
        m["media"] = json!(m["media_type"].as_str().and_then(|t| t.split_once('/')).map(|x| x.0));
    }
}

fn resolve(v: &mut Value, params: &Value, viewer: &str) -> WsResult<()> {
    if v["$viewer"] == true {
        *v = json!(viewer);
    } else if let Some(key) = v["$param"].as_str() {
        *v = params
            .get(key)
            .ok_or_else(|| WsError::invalid_op(format!("missing parameter {key}")))?
            .clone();
    } else if let Some(a) = v.as_array_mut() {
        for x in a {
            resolve(x, params, viewer)?;
        }
    } else if let Some(o) = v.as_object_mut() {
        for x in o.values_mut() {
            resolve(x, params, viewer)?;
        }
    }
    Ok(())
}

fn fields() -> WsResult<BTreeMap<String, FieldDef>> {
    let mut fields = BTreeMap::new();
    for key in [
        "name",
        "captured_date",
        "captured_local",
        "day",
        "added_at",
        "added_by",
        "camera",
        "rating.mine",
        "rating.avg",
        "rating.count",
        "rating.total",
        "place",
        "item",
        "media",
    ] {
        let ty = match key {
            "captured_date" => "date",
            "added_at" | "captured_local" => "datetime",
            "day" => "number",
            s if s.starts_with("rating.") => "number",
            _ => "text",
        };
        let mut def = FieldDef::from_value(&json!({"field_id": key.replace('.',"_"),"name":key,"type":ty,"nullable":true}))?;
        def.field_id = key.into();
        fields.insert(key.into(), def);
    }
    Ok(fields)
}

fn values(m: &Value) -> Map<String, Value> {
    let mut row = m.as_object().unwrap().clone();
    for k in ["mine", "avg", "count", "total"] {
        row.insert(format!("rating.{k}"), m["rating"][k].clone());
    }
    if let Some(model) = m["camera"]["model"].as_str().or(m["camera"]["make"].as_str()) {
        row.insert("camera".into(), json!(model));
    } else {
        row.remove("camera");
    }
    row
}

pub async fn query(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let ids = strings(p, "entity_ids")?;
    if ids.is_empty() || ids.len() > 100 {
        return Err(WsError::invalid_op("expected 1..100 directories"));
    }
    let fields = fields()?;
    let mut condition = p["filter"].clone();
    resolve(&mut condition, &p["params"], &caller.principal)?;
    let condition = (!condition.is_null()).then(|| filter::compile(&condition, &fields)).transpose()?;
    let field = |key: &str| {
        fields
            .get(key)
            .cloned()
            .ok_or_else(|| WsError::invalid_op(format!("unknown directory field {key}")))
    };
    let mut sorts = Vec::new();
    let sort = &p["sort"];
    if !sort.is_null() {
        for sk in sort.as_array().map(Vec::as_slice).unwrap_or(std::slice::from_ref(sort)) {
            let key = sk
                .as_str()
                .or(sk["field_id"].as_str())
                .or(sk["field"].as_str())
                .ok_or_else(|| WsError::invalid_op("sort needs a field"))?;
            sorts.push(filter::SortKey {
                def: field(key)?,
                desc: sk["desc"] == true || sk["direction"] == "desc" || sk["order"] == "desc",
            });
        }
    }
    sorts.push(filter::SortKey {
        def: field("captured_local")?,
        desc: false,
    });
    let group = p["group_by"].as_str();
    if let Some(key) = group {
        field(key)?;
    }
    let bound = |k: &str| {
        p.get(k)
            .map(|v| {
                v.as_u64()
                    .filter(|n| *n <= 10000)
                    .ok_or_else(|| WsError::invalid_op(format!("invalid {k}")))
            })
            .transpose()
    };
    let top = bound("top_per_group")?.unwrap_or(10000);
    let limit = bound("limit")?.unwrap_or(10000) as usize;
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id.clone()) {
            continue;
        }
        let mut args = p.clone();
        args["entity_id"] = json!(id);
        let listed = match directory::list(state, &args, caller).await {
            Err(e) if matches!(e.code, Code::NotFound | Code::PermissionDenied) => continue,
            other => other?,
        };
        for (name, m) in listed["members"].as_object().into_iter().flatten() {
            if m["kind"] != "file" {
                continue;
            }
            let mut m = m.clone();
            m["name"] = json!(name);
            m["entity_id"] = json!(id);
            let row = values(&m);
            if condition.as_ref().is_none_or(|f| filter::eval(f, &row)) {
                rows.push((row, format!("{id}/{name}"), m));
            }
        }
    }
    rows.sort_by(|a, b| filter::compare_rows(&sorts, (&a.0, &a.1), (&b.0, &b.1)));
    let mut counts = HashMap::<String, u64>::new();
    let mut objects = HashSet::new();
    let items: Vec<_> = rows
        .into_iter()
        .filter_map(|(row, _, m)| {
            let key = group.and_then(|k| row.get(k)).unwrap_or(&Value::Null).to_string();
            if p.get("top_per_group").is_some() && !objects.insert((key.clone(), m["object_id"].clone())) {
                return None;
            }
            let n = counts.entry(key).or_default();
            *n += 1;
            (*n <= top).then_some(m)
        })
        .take(limit)
        .collect();
    Ok(json!({"ok":true,"items":items}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_radius_and_unique_local_itinerary_respect_manual_links() {
        let mut context = Context {
            places: vec![
                json!({"record_id":"a","values":{"lat":0.0,"lon":0.0,"radius_km":4.0,"title":"Museum"}}),
                json!({"record_id":"b","values":{"lat":1.0,"lon":0.0}}),
            ],
            items: vec![json!({"record_id":"event","values":{"place":"a","date":"2026-12-24"}})],
            footprints: vec![],
            base: Some("2026-12-23".parse().unwrap()),
            timezone: chrono_tz::Asia::Tokyo,
            fallback: Value::Null,
        };
        let mut file = json!({"geo":{"lat":0.03,"lon":0.0}});
        context.enrich(&mut file);
        assert_eq!(file["place"], "a");
        assert!(file["item"].is_null());
        file["captured_at"] = json!("2026-12-24T23:15:00-04:00");
        context.enrich(&mut file);
        assert_eq!(file["day"], 1);
        assert_eq!(file["item"], "event");
        assert_eq!(file["timezone_inferred"], false);
        let mut other = json!({"geo":{"lat":1.03,"lon":0.0}});
        context.enrich(&mut other);
        assert!(other["place"].is_null());
        other["geo"]["lat"] = json!(1.01);
        context.enrich(&mut other);
        assert_eq!(other["place"], "b");
        context
            .items
            .push(json!({"record_id":"second","values":{"place":"a","date":"2026-12-24"}}));
        let mut photo = json!({"geo":{"lat":1.0,"lon":0.0},"link":{"date":"2026-12-24","place":{"selector":{"record_id":"a"}}}});
        context.enrich(&mut photo);
        assert_eq!(photo["place"], "a");
        assert!(photo["item"].is_null());
        photo["link"]["item"] = json!({"selector":{"record_id":"second"}});
        context.enrich(&mut photo);
        assert_eq!(photo["item"], "second");
    }
}
