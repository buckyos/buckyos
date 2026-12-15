use crate::{blocking, directory, s, strings, AppState};
use aiworkspace_core::{filter, id::is_valid_id, reldate, standard, value::FieldDef, Code, WsError, WsResult};
use aiworkspace_store::{directory::DirView, Caller};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

type FieldMap = BTreeMap<String, String>;

fn photo_fields(args: &Value, key: &str, roles: &[&str]) -> WsResult<FieldMap> {
    let Some(v) = args.get(key) else { return Ok(FieldMap::new()) };
    let mapping = v.as_object().ok_or_else(|| WsError::invalid_op(format!("{key} must map roles to field IDs")))?;
    mapping.iter().map(|(role, name)| {
        let id = name.as_str().filter(|id| is_valid_id(id) && roles.contains(&role.as_str()))
            .ok_or_else(|| WsError::invalid_op(format!("invalid {key}.{role}")))?;
        Ok((role.clone(), id.to_string()))
    }).collect()
}

fn project(fields: &FieldMap, source: &Value) -> Value {
    Value::Object(fields.iter().filter_map(|(role, id)| source.get(id).map(|v| (role.clone(), v.clone()))).collect())
}

fn photo_row(schema: Option<&str>, values: Value, fields: &FieldMap, places: bool) -> Value {
    if fields.is_empty() {
        if places && schema == Some(standard::PLACE_SCHEMA) {
            return values;
        }
        if !places && schema == Some(standard::CALENDAR_SCHEMA) {
            let date = values["start_date"].as_str().or_else(|| values["start"].as_str()?.split('T').next());
            return json!({"title":values["title"],"place":values["ext"]["place"],"date":date});
        }
    }
    project(fields, &values)
}

type Footprints = HashMap<(String, String), [HashSet<String>; 2]>;

fn index_footprint(index: &mut Footprints, v: &Value, standard: bool) {
    let Some(by) = v["added_by"].as_str() else { return };
    let mut add = |file: &str| {
        let candidates = index.entry((by.into(), file.into())).or_default();
        for (set, k) in candidates.iter_mut().zip(["place", "item"]) {
            if let Some(id) = record(&v[k]) { set.insert(id.to_string()); }
        }
    };
    if standard {
        if !matches!(v["attribution"].as_str(), Some("self" | "signed")) { return; }
        for file in v["attachments"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            add(file);
        }
    } else if let Some(file) = v["object_id"].as_str() {
        add(file);
    }
}

#[cfg(test)]
fn index_footprints(rows: Vec<Value>, standard: bool) -> Footprints {
    let mut index = Footprints::new();
    for row in rows { index_footprint(&mut index, &row["values"], standard); }
    index
}

pub struct Context {
    pub places: Vec<Value>,
    pub items: Vec<Value>,
    footprints: Footprints,
    timezone: chrono_tz::Tz,
    localize: bool,
    base: Option<NaiveDate>,
    fallback: Value,
}

fn record(v: &Value) -> Option<&str> {
    v["selector"]["record_id"].as_str().or(v["record_id"].as_str()).or_else(|| v.as_str())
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
        let place_fields = photo_fields(p, "place_fields", &["lat", "lon", "title", "day", "order", "radius_km"])?;
        let item_fields = photo_fields(p, "item_fields", &["place", "date", "time", "duration", "timezone", "title"])?;
        let footprint_fields = photo_fields(p, "footprint_fields", &["added_by", "object_id", "place", "item"])?;
        let base = p.get("base_date").unwrap_or(&view.meta["base_date"]).clone();
        let (places, items, footprints, base) = blocking(move || {
            st.with_ws(&ws, |w| {
                let rows = |id: Option<String>, fields: &FieldMap, is_place: bool| -> WsResult<_> {
                    let mut result = Vec::new();
                    if let Some(id) = id {
                        w.scan_table_values(&caller, &id, |schema, rid, values| {
                            let values = photo_row(schema, values, fields, is_place);
                            result.push(json!({"record_id":rid,"values":values}));
                            true
                        })?;
                    }
                    Ok(result)
                };
                let base = if let (Some(table), Some(r), Some(f)) =
                    (base["entity_id"].as_str(), base["record_id"].as_str(), base["field_id"].as_str())
                {
                    let mut found = Value::Null;
                    w.scan_table_values(&caller, table, |_, rid, values| {
                        if rid != r { return true; }
                        found = values[f].clone();
                        false
                    })?;
                    found
                } else { base };
                let mut visible = Footprints::new();
                if let Some(id) = footprints {
                    let result = w.scan_table_values(&caller, &id, |schema, _, values| {
                        if schema == Some(standard::FOOTPRINT_SCHEMA) {
                            index_footprint(&mut visible, &values, true);
                        } else if !footprint_fields.is_empty() {
                            index_footprint(&mut visible, &project(&footprint_fields, &values), false);
                        }
                        true
                    });
                    if let Err(e) = result {
                        if !matches!(e.code, Code::PermissionDenied | Code::NotFound) { return Err(e); }
                        visible.clear();
                    }
                }
                Ok((rows(places, &place_fields, true)?, rows(items, &item_fields, false)?, visible, base))
            })
        })
        .await?;
        Ok(Self {
            places,
            items,
            footprints,
            timezone: match p["timezone"].as_str() {
                Some(zone) => zone.parse().map_err(|_| WsError::invalid_op("unknown photo timezone"))?,
                None => view.timezone.parse().unwrap_or(chrono_tz::UTC),
            },
            localize: p["timezone"].is_string(),
            base: base.as_str().and_then(|d| d.parse().ok()),
            fallback: view.meta["place"].clone(),
        })
    }

    fn visit(&self, place: &str, photo: &Value) -> Option<&str> {
        let date = photo["captured_date"].as_str()?;
        let base = self.base.map(|d| reldate::Base::known(&d.to_string())).unwrap_or_default();
        let capture = photo["captured_local"].as_str().and_then(|v| DateTime::parse_from_rfc3339(v).ok());
        let mut matches = self.items.iter().filter_map(|r| {
            let v = &r["values"];
            if record(&v["place"]) != Some(place) { return None; }
            let raw = v["date"].as_str()?;
            let day = reldate::resolve_date(raw, &base)?;
            let mut timed = false;
            if let (Some(t), Some(clock)) = (capture, v["time"].as_str()) {
                let local = NaiveDateTime::parse_from_str(&format!("{day}T{clock}"), "%Y-%m-%dT%H:%M").ok()?;
                let tz = v["timezone"].as_str().and_then(|zone| zone.parse().ok()).unwrap_or(self.timezone);
                let start = tz.from_local_datetime(&local).earliest()?;
                let duration = v["duration"].as_i64().filter(|n| *n > 0);
                let elapsed = t.signed_duration_since(start).num_seconds();
                timed = elapsed >= 0 && elapsed / 60 < duration.unwrap_or(1);
                if !timed && duration.is_some() { return None; }
            }
            if day != date && !timed { return None; }
            Some((r["record_id"].as_str()?, timed))
        });
        let (first, timed) = matches.next()?;
        let Some((second, second_timed)) = matches.next() else { return Some(first) };
        let mut at = [timed.then_some(first), second_timed.then_some(second)].into_iter().flatten()
            .chain(matches.filter_map(|(id, timed)| timed.then_some(id)));
        let only = at.next()?;
        at.next().is_none().then_some(only)
    }

    pub fn enrich(&self, m: &mut Value) {
        let link = m["link"].clone();
        if let Some(file) = m.as_object_mut() {
            for key in ["item", "place", "place_title", "captured_date", "captured_local", "day"] {
                file.remove(key);
            }
        }
        if let Some(t) = m["captured_at"].as_str() {
            let explicit = DateTime::parse_from_rfc3339(t).ok();
            let local = explicit.or_else(|| {
                let naive = t.parse::<NaiveDateTime>().ok()?;
                self.timezone.from_local_datetime(&naive).earliest().map(|d| d.fixed_offset())
            });
            if let Some(local) = local {
                let corrected = chrono::Duration::try_seconds(link["shift_s"].as_i64().unwrap_or(0))
                    .and_then(|shift| local.checked_add_signed(shift)).unwrap_or(local);
                let corrected = if self.localize { corrected.with_timezone(&self.timezone).fixed_offset() } else { corrected };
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
        let candidates = m["added_by"].as_str().zip(m["object_id"].as_str()).and_then(|(by,file)| self.footprints.get(&(by.into(),file.into())));
        let links = |i:usize| candidates.map(|c| &c[i]).filter(|s| !s.is_empty());
        let unique = |i| links(i).filter(|s| s.len()==1)?.iter().next().map(String::as_str);
        let mut nearby = self
            .places
            .iter()
            .filter_map(|r| {
                let v = &r["values"];
                let km = distance(&m["geo"], v)?;
                let radius = v["radius_km"].as_f64().or(v["ext"]["radius_km"].as_f64()).unwrap_or(2.);
                (km <= radius).then_some(r["record_id"].as_str()?)
            });
        let gps = nearby.next();
        let ambiguous = nearby.next().is_some();
        let item_place = |id: &str| {
            let row = self.items.iter().find(|r| r["record_id"] == id)?;
            record(&row["values"]["place"])
        };
        let place = record(&link["place"]).or_else(|| record(&link["item"]).and_then(item_place))
            .or_else(|| if links(0).is_some() { unique(0) } else if ambiguous { None } else { gps.or_else(|| record(&self.fallback)) });
        if let Some(id) = place {
            m["place"] = json!(id);
            if let Some(row) = self.places.iter().find(|r| r["record_id"] == id) {
                m["place_title"] = row["values"]["title"].clone();
                if m["day"].is_null() && row["values"]["day"].is_number() {
                    m["day"] = row["values"]["day"].clone();
                }
            }
        }
        let item = record(&link["item"]).or_else(|| {
            if links(1).is_some() {
                let id = unique(1)?;
                if record(&link["place"]).is_none_or(|p| item_place(id) == Some(p)) { return Some(id); }
            }
            self.visit(place?, m)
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
    let top = bound("top_per_group")?.unwrap_or(u64::MAX);
    let limit = bound("limit")?.unwrap_or(10000) as usize;
    let mut truncated = false;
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
        truncated |= listed["truncated"] == true;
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
    let mut items: Vec<_> = rows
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
        .take(limit + 1)
        .collect();
    truncated |= items.len() > limit;
    items.truncate(limit);
    Ok(json!({"ok":true,"items":items,"truncated":truncated}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footprint_candidates_are_per_uploader_and_per_link() {
        let rows = vec![
            json!({"values":{"added_by":"a","attribution":"self","attachments":["x","y"],"stamp":"z","place":"p","item":"i"}}),
            json!({"values":{"added_by":"a","attribution":"signed","attachments":["y"],"place":"q","item":"i"}}),
            json!({"values":{"added_by":"a","attribution":"unverified","attachments":["x"],"place":"q"}}),
        ];
        let c = Context { places:vec![],items:vec![],footprints:index_footprints(rows,true),base:None,timezone:chrono_tz::UTC,localize:false,fallback:json!("fallback") };
        let mut y = json!({"added_by":"a","object_id":"y"});
        c.enrich(&mut y);
        assert!(y["place"].is_null());
        assert_eq!(y["item"],"i");
        y["link"] = json!({"place":"manual"});
        c.enrich(&mut y);
        assert_eq!(y["place"],"manual");
        for (by,file,expected) in [("a","x","p"),("b","x","fallback"),("a","z","fallback")] {
            let mut m = json!({"added_by":by,"object_id":file});
            c.enrich(&mut m);
            assert_eq!(m["place"],expected);
        }
        assert_eq!(index_footprints(vec![json!({"values":{"added_by":"a","object_id":"x","item":"i"}})],false).len(),1);
    }

    #[test]
    fn unmapped_columns_do_not_create_photo_links() {
        let props = json!({"venue":"v","slot":"2026-12-24","topic":"Design","place":"wrong","date":"2026-12-24","title":"unused"});
        let args = json!({"item_fields":{"place":"venue","date":"slot","title":"topic"}});
        let roles = ["place", "date", "title"];
        let mapping = photo_fields(&args,"item_fields",&roles).unwrap();
        assert_eq!(photo_row(None, props.clone(), &FieldMap::new(), false), json!({}));
        assert_eq!(photo_row(None, props, &mapping, false), json!({"place":"v","date":"2026-12-24","title":"Design"}));
        assert!(photo_fields(&json!({"item_fields":{"time":"slot"}}),"item_fields",&roles).is_err());
        assert!(photo_fields(&json!({"item_fields":{"date":"a.b"}}),"item_fields",&roles).is_err());
        let standard = photo_row(Some(standard::CALENDAR_SCHEMA), json!({"title":"Tea","start":"2026-12-24T12:00:00Z","ext":{"place":{"record_id":"v"}}}), &FieldMap::new(), false);
        assert_eq!(record(&standard["place"]),Some("v"));
        assert_eq!(standard["date"],"2026-12-24");
    }

    #[test]
    fn relative_visits_follow_local_capture_and_manual_corrections() {
        let mut context = Context {
            places: vec![],
            items: vec![
                json!({"record_id":"i2","values":{"date":"D1","period":"morning","place":{"selector":{"record_id":"p1"}}}}),
                json!({"record_id":"i7","values":{"date":"D1","time":"15:00","duration":90,"place":"p1"}}),
            ],
            footprints: Footprints::new(),
            base: Some("2027-03-24".parse().unwrap()),
            timezone: chrono_tz::Asia::Tokyo,
            localize: true,
            fallback: Value::Null,
        };
        let mut file = json!({"link":{"place":"p1","date":"2027-03-25"}});
        context.enrich(&mut file);
        assert!(file["item"].is_null());
        file["captured_at"] = json!("2027-03-25T06:30:00Z");
        context.enrich(&mut file);
        assert_eq!(file["item"], "i7");
        file["captured_at"] = json!("2027-03-24T23:30:00Z");
        context.enrich(&mut file);
        assert_eq!(file["item"], "i2");
        assert_eq!(file["day"], 1);
        file["link"]["item"] = json!("i7");
        context.base = Some("2027-03-26".parse().unwrap());
        context.enrich(&mut file);
        assert_eq!(file["item"], "i7");
        assert_eq!(file["captured_date"], "2027-03-25");
        assert_eq!(file["captured_at"], "2027-03-24T23:30:00Z");
        file["link"]["item"] = Value::Null;
        context.base = None;
        context.enrich(&mut file);
        assert!(file["day"].is_null() && file["item"].is_null());
    }

    #[test]
    fn place_radius_and_unique_local_itinerary_respect_manual_links() {
        let mut context = Context {
            places: vec![
                json!({"record_id":"a","values":{"lat":0.0,"lon":0.0,"radius_km":4.0,"title":"Museum"}}),
                json!({"record_id":"b","values":{"lat":1.0,"lon":0.0}}),
            ],
            items: vec![json!({"record_id":"event","values":{"place":"a","date":"2026-12-24"}})],
            footprints: Footprints::new(),
            base: Some("2026-12-23".parse().unwrap()),
            timezone: chrono_tz::Asia::Tokyo,
            localize: false,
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
        context.places.push(json!({"record_id":"next","values":{"lat":0.0,"lon":0.001}}));
        let mut overlap = json!({"geo":{"lat":0.0,"lon":0.0001}});
        context.enrich(&mut overlap);
        assert!(overlap["place"].is_null());
        overlap["link"] = json!({"place":"next"});
        context.enrich(&mut overlap);
        assert_eq!(overlap["place"], "next");
    }
}
