//! Relative dates and times (待办与日历 TODO R1–R5): a date or datetime field of a table with a *base date* may hold
//! `D<n>` / `D<n>T<HH:MM>[Z|±HH:MM]` instead of a concrete value — `D-3` is three days before the base date, `D0T09:15`
//! a quarter past nine on it. What is stored is always the relative form: moving the base date changes no record. Every
//! reader (the service's SQL, the evaluator a replica keeps, the websdk, the CLI) computes the same thing from the same
//! two inputs, the value and the base date as that reader may read it; `fixtures/vectors/reldate.json` is shared with the
//! websdk's implementation (`aiws_reldate.ts`).
//!
//! The base date is a property of the table (`payload.base_date`): written on it (`{ date }`), or a reference to one
//! place of the Workspace (`{ ref }`: a `table_cell` of another table's record, an `entity_prop` of a Block's or a
//! container's `config`). A reader that cannot read that place, or finds no concrete date there, has an *unknown* base
//! date: relative values then show as written (`D-3`) and are never guessed.

use crate::access::Access;
use crate::error::{WsError, WsResult};
use crate::id::is_valid_id;
use crate::model::{EntityRow, ReadCtx, TYPE_TABLE};
use crate::value::{civil_from_days, days_from_civil, format_utc_ms, normalize_reference, parse_date, parse_datetime_ms, FieldType};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;

/// The largest `|n|` of `D<n>`.
pub const REL_MAX: i64 = 999;
pub const NO_BASE_DATE: &str = "a relative value (D<n>) needs a table with a base date (payload.base_date)";
/// The payload key of a table's base date.
pub const BASE_DATE_KEY: &str = "base_date";

/// `D<n>`: `n` in −999…999, no plus sign, no leading zeros (`D0`, `D1`, `D-3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelDate {
    pub n: i64,
}

fn parse_n(s: &str) -> Option<i64> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|c| c.is_ascii_digit()) || (digits.len() > 1 && digits.starts_with('0')) || s == "-0" {
        return None;
    }
    s.parse().ok()
}

impl RelDate {
    pub fn parse(s: &str) -> Option<RelDate> {
        parse_n(s.strip_prefix('D')?).map(|n| RelDate { n })
    }
}

impl std::fmt::Display for RelDate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "D{}", self.n)
    }
}

/// `D<n>T<HH:MM>` with an optional offset (`Z`, `±HH:MM`): the wall clock of day `n`. Without an offset the zone is the
/// base date's `tz`, and without that the reader's own (a floating time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelTime {
    pub n: i64,
    /// Minutes after midnight.
    pub minute: i64,
    /// Minutes east of UTC.
    pub offset: Option<i64>,
}

fn two(s: &str) -> Option<i64> {
    (s.len() == 2 && s.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

fn clock(s: &str) -> Option<i64> {
    let (h, m) = s.split_once(':')?;
    let (h, m) = (two(h)?, two(m)?);
    (h <= 23 && m <= 59).then_some(h * 60 + m)
}

impl RelTime {
    /// Parses the canonical form and `+00:00` / `-00:00` (written back as `Z`).
    pub fn parse(s: &str) -> Option<RelTime> {
        let (day, rest) = s.strip_prefix('D')?.split_once('T')?;
        let n = parse_n(day)?;
        if rest.len() < 5 || !rest.is_char_boundary(5) {
            return None;
        }
        let (time, zone) = rest.split_at(5);
        let minute = clock(time)?;
        let offset = match zone {
            "" => None,
            "Z" => Some(0),
            z => {
                let sign = match z.as_bytes()[0] {
                    b'+' => 1,
                    b'-' => -1,
                    _ => return None,
                };
                Some(sign * clock(&z[1..])?)
            }
        };
        Some(RelTime { n, minute, offset })
    }
}

impl std::fmt::Display for RelTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "D{}T{:02}:{:02}", self.n, self.minute / 60, self.minute % 60)?;
        match self.offset {
            None => Ok(()),
            Some(0) => write!(f, "Z"),
            Some(o) => write!(f, "{}{:02}:{:02}", if o < 0 { '-' } else { '+' }, o.abs() / 60, o.abs() % 60),
        }
    }
}

/// Is `s` a relative value (of either kind)?
pub fn is_relative(s: &str) -> bool {
    RelDate::parse(s).is_some() || RelTime::parse(s).is_some()
}

/// Does a stored value of a date / datetime field hold a relative form?
pub fn value_is_relative(v: &Value) -> bool {
    v.as_str().is_some_and(is_relative)
}

fn is_tz_name(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'/' | b'-'))
}

/// Validator class: primitive. The shape of `payload.base_date`, normalized: `{ date?: "YYYY-MM-DD" | null, name?, tz? }`
/// or `{ ref, name?, tz? }`, where `ref` names one place of this Workspace — `{ entity_id, selector: { kind:
/// "table_cell", record_id, field_id } }` or `{ entity_id, selector: { kind: "entity_prop", key: "config", name } }`. Like
/// the calendar's `ext.place`, the target is not looked up: a reference that leads nowhere is an unknown base date.
pub fn normalize_base_decl(v: &Value) -> WsResult<Value> {
    let bad = |m: &str| WsError::invalid_schema(format!("base_date: {m}"));
    let o = v.as_object().ok_or_else(|| bad("must be an object: { date } or { ref }, with name? and tz?"))?;
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "date" | "ref" | "name" | "tz")) {
        return Err(bad(&format!("unknown key {k}")));
    }
    let mut out = Map::new();
    match (o.get("ref"), o.get("date")) {
        (Some(_), Some(_)) => return Err(bad("takes either date (written on the table) or ref (a place of the Workspace), not both")),
        (Some(r), None) => {
            let r = normalize_reference(r).map_err(|e| bad(&e.detail))?;
            if r.get("workspace_id").is_some() || r["version"]["mode"] != json!("live_head") {
                return Err(bad("ref must follow a place of this Workspace"));
            }
            let sel = r.get("selector").and_then(Value::as_object).ok_or_else(|| bad("ref needs a table_cell or entity_prop selector"))?;
            let id = |k: &str| sel.get(k).and_then(Value::as_str).is_some_and(is_valid_id);
            let ok = match sel.get("kind").and_then(Value::as_str) {
                Some("table_cell") => sel.len() == 3 && id("record_id") && id("field_id"),
                Some("entity_prop") => {
                    sel.len() == 3 && sel.get("key").and_then(Value::as_str) == Some("config") && sel.get("name").and_then(Value::as_str).is_some_and(|n| !n.is_empty() && n.len() <= 128)
                }
                _ => false,
            };
            if !ok {
                return Err(bad("ref.selector must be { kind: \"table_cell\", record_id, field_id } or { kind: \"entity_prop\", key: \"config\", name }"));
            }
            out.insert("ref".into(), r);
        }
        (None, None | Some(Value::Null)) => {}
        (None, Some(d)) => {
            let s = d.as_str().filter(|s| parse_date(s).is_some()).ok_or_else(|| bad("date must be YYYY-MM-DD or null"))?;
            out.insert("date".into(), json!(s));
        }
    }
    if let Some(n) = o.get("name").filter(|n| !n.is_null()) {
        let s = n.as_str().filter(|s| !s.trim().is_empty() && s.chars().count() <= 64).ok_or_else(|| bad("name must be 1–64 characters"))?;
        out.insert("name".into(), json!(s));
    }
    if let Some(t) = o.get("tz").filter(|t| !t.is_null()) {
        let s = t.as_str().filter(|s| is_tz_name(s)).ok_or_else(|| bad("tz must be an IANA time zone name ([A-Za-z0-9_+/-], ≤ 64 characters)"))?;
        out.insert("tz".into(), json!(s));
    }
    Ok(Value::Object(out))
}

/// The base date of a table as one reader has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Base {
    /// Days since 1970-01-01 of the base date; `None`: unknown (not set, not a date, not readable).
    pub day: Option<i64>,
    /// The zone relative times without an offset are in (`base_date.tz`); `None`: the reader's own.
    pub tz: Option<String>,
}

impl Base {
    pub fn known(date: &str) -> Base {
        Base { day: day_of(date), tz: None }
    }

    /// `YYYY-MM-DD` of the base date.
    pub fn date(&self) -> Option<String> {
        self.day.map(date_of)
    }

    /// `{ date: "YYYY-MM-DD" | null, tz? }`: the form requests and results carry it in.
    pub fn to_json(&self) -> Value {
        let mut v = json!({ "date": self.date() });
        if let Some(tz) = &self.tz {
            v["tz"] = json!(tz);
        }
        v
    }

    /// From `{ date?, tz? }` (a bad date is an unknown one).
    pub fn from_json(v: &Value) -> Base {
        Base { day: v.get("date").and_then(Value::as_str).and_then(day_of), tz: v.get("tz").and_then(Value::as_str).filter(|t| is_tz_name(t)).map(str::to_string) }
    }
}

/// Days since the epoch of a concrete date.
pub fn day_of(date: &str) -> Option<i64> {
    parse_date(date).map(|(y, m, d)| days_from_civil(y, m, d))
}

/// `YYYY-MM-DD` of a day number (years outside 0001–9999 do not occur: the base date is one and `|n|` ≤ 999 — the
/// edges give a five-digit or zero year, which no reader takes for a date).
pub fn date_of(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Has the table a base date declaration (whatever it resolves to)?
pub fn has_base(table: &EntityRow) -> bool {
    table.type_id == TYPE_TABLE && table.payload.get(BASE_DATE_KEY).is_some_and(Value::is_object)
}

/// The base date of `table` as `access` may read it (`None`: every reference is followed — the service's own reads);
/// `None` when the table declares none.
pub fn resolve_base(ctx: &dyn ReadCtx, access: Option<&Access>, table: &EntityRow) -> WsResult<Option<Base>> {
    let Some(decl) = table.payload.get(BASE_DATE_KEY).filter(|d| d.is_object() && table.type_id == TYPE_TABLE) else { return Ok(None) };
    let tz = decl.get("tz").and_then(Value::as_str).map(str::to_string);
    let day = match decl.get("ref") {
        None => decl.get("date").and_then(Value::as_str).and_then(day_of),
        Some(r) => referenced_date(ctx, access, r)?.as_deref().and_then(day_of),
    };
    Ok(Some(Base { day, tz }))
}

/// The concrete date at the place a `base_date.ref` names, if the reader may read it and one is there.
fn referenced_date(ctx: &dyn ReadCtx, access: Option<&Access>, r: &Value) -> WsResult<Option<String>> {
    let Some(id) = r.get("entity_id").and_then(Value::as_str) else { return Ok(None) };
    let Some(e) = ctx.entity(id)?.filter(|e| e.alive()) else { return Ok(None) };
    if let Some(a) = access {
        if !a.can_read(ctx, &e)? {
            return Ok(None);
        }
    }
    let sel = &r["selector"];
    let found = match sel["kind"].as_str() {
        Some("table_cell") if e.type_id == TYPE_TABLE => {
            let (Some(rid), Some(fid)) = (sel["record_id"].as_str(), sel["field_id"].as_str()) else { return Ok(None) };
            if !ctx.field(id, fid)?.is_some_and(|f| f.alive()) {
                return Ok(None);
            }
            ctx.record(id, rid)?.filter(|rec| rec.alive()).and_then(|rec| rec.values.get(fid).and_then(Value::as_str).map(str::to_string))
        }
        Some("entity_prop") => e.payload.get("config").and_then(|c| c.get(sel["name"].as_str().unwrap_or(""))).and_then(Value::as_str).map(str::to_string),
        _ => None,
    };
    Ok(found.filter(|s| parse_date(s).is_some()))
}

/// The name a `base_date` is spoken of by: its `name`, else the referenced field's (when `access` may read its table).
pub fn base_name(ctx: &dyn ReadCtx, access: Option<&Access>, table: &EntityRow) -> WsResult<Option<String>> {
    let Some(decl) = table.payload.get(BASE_DATE_KEY) else { return Ok(None) };
    if let Some(n) = decl.get("name").and_then(Value::as_str) {
        return Ok(Some(n.to_string()));
    }
    let sel = &decl["ref"]["selector"];
    if let (Some(id), Some("table_cell"), Some(fid)) = (decl["ref"]["entity_id"].as_str(), sel["kind"].as_str(), sel["field_id"].as_str()) {
        let Some(target) = ctx.entity(id)?.filter(|e| e.alive()) else { return Ok(None) };
        if access.is_some_and(|a| !a.can_read(ctx, &target).unwrap_or(false)) {
            return Ok(None);
        }
        return Ok(ctx.field(id, fid)?.filter(|f| f.alive()).map(|f| f.def.name));
    }
    Ok(None)
}

/// Wall clocks to instants. The core carries no zone database: the service gives one (chrono-tz), the browser its own
/// (`Intl`), and a reader with neither computes in UTC.
pub trait Zones {
    /// The instant (ms since the epoch) at which the clocks of `tz` (an IANA name; `None`: the reader's own zone) show
    /// `minute` minutes after midnight on day `day`.
    fn instant_ms(&self, tz: Option<&str>, day: i64, minute: i64) -> i64;
}

/// Every zone is UTC.
pub struct UtcZones;

impl Zones for UtcZones {
    fn instant_ms(&self, _tz: Option<&str>, day: i64, minute: i64) -> i64 {
        day * 86_400_000 + minute * 60_000
    }
}

/// The reader's zone is a fixed offset (minutes east of UTC); named zones are taken as that offset too.
pub struct OffsetZones(pub i64);

impl Zones for OffsetZones {
    fn instant_ms(&self, _tz: Option<&str>, day: i64, minute: i64) -> i64 {
        day * 86_400_000 + (minute - self.0) * 60_000
    }
}

/// What a reader needs to compute relative values of one table.
#[derive(Clone, Copy)]
pub struct RelCtx<'a> {
    pub base: &'a Base,
    pub zones: &'a dyn Zones,
}

/// Day numbers of the years 0001…9999: what a date text can say.
const DAY_MIN: i64 = -719_162;
const DAY_MAX: i64 = 2_932_896;

/// A date value as a reader has it: the concrete date, or `None` when it is relative and the base date unknown (or the
/// day falls outside the years 0001…9999).
pub fn resolve_date(s: &str, base: &Base) -> Option<String> {
    match RelDate::parse(s) {
        Some(r) => base.day.map(|d| d + r.n).filter(|d| (DAY_MIN..=DAY_MAX).contains(d)).map(date_of),
        None => parse_date(s).map(|_| s.to_string()),
    }
}

/// A datetime value as a reader has it: the instant, or `None` when it is relative and the base date unknown.
pub fn resolve_time_ms(s: &str, rel: &RelCtx) -> Option<i64> {
    match RelTime::parse(s) {
        // a day off the edge of the calendar is no instant either (a zone may move it by one more)
        Some(t) => rel.base.day.map(|d| d + t.n).filter(|d| (DAY_MIN + 2..=DAY_MAX - 2).contains(d)).map(|day| match t.offset {
            Some(o) => day * 86_400_000 + (t.minute - o) * 60_000,
            None => rel.zones.instant_ms(rel.base.tz.as_deref(), day, t.minute),
        }),
        None => parse_datetime_ms(s),
    }
}

/// The stored value of a date / datetime field as SQL and Agents read it: `YYYY-MM-DD`, or the canonical RFC 3339
/// instant; `None` when it cannot be computed.
pub fn resolve_text(ty: FieldType, s: &str, rel: &RelCtx) -> Option<String> {
    match ty {
        FieldType::Datetime => resolve_time_ms(s, rel).map(format_utc_ms),
        _ => resolve_date(s, rel.base),
    }
}

/// What two relative times compare by while the base date is unknown: the day, then the clock — after their offsets
/// when both carry one.
fn rel_time_order(a: &RelTime, b: &RelTime) -> Ordering {
    match (a.offset, b.offset) {
        (Some(x), Some(y)) => (a.n * 1440 + a.minute - x).cmp(&(b.n * 1440 + b.minute - y)),
        _ => (a.n, a.minute).cmp(&(b.n, b.minute)),
    }
}

/// Compare two values of a date or datetime field (R3). With a known base date both are computed first. Without one,
/// relative values compare among themselves and concrete ones among themselves; a relative against a concrete value has
/// no order (`None`: such a condition does not hold).
pub fn compare(ty: FieldType, a: &str, b: &str, rel: &RelCtx) -> Option<Ordering> {
    if ty == FieldType::Datetime {
        return match (RelTime::parse(a), RelTime::parse(b)) {
            (None, None) => Some(parse_datetime_ms(a)?.cmp(&parse_datetime_ms(b)?)),
            _ if rel.base.day.is_some() => Some(resolve_time_ms(a, rel)?.cmp(&resolve_time_ms(b, rel)?)),
            (Some(x), Some(y)) => Some(rel_time_order(&x, &y)),
            _ => None,
        };
    }
    match (RelDate::parse(a), RelDate::parse(b)) {
        (None, None) => Some(a.cmp(b)),
        _ if rel.base.day.is_some() => Some(resolve_date(a, rel.base)?.cmp(&resolve_date(b, rel.base)?)),
        (Some(x), Some(y)) => Some(x.n.cmp(&y.n)),
        _ => None,
    }
}

/// A total order for sorting (R3): by the computed date or instant with a known base date; without one, relative
/// values first (by day, then clock), then the concrete ones. `(class, key)`.
pub fn sort_key(ty: FieldType, s: &str, rel: &RelCtx) -> (u8, i64) {
    if ty == FieldType::Datetime {
        return match (resolve_time_ms(s, rel), RelTime::parse(s)) {
            (Some(ms), _) => (1, ms),
            (None, Some(t)) => (0, rel_key_time(&t)),
            (None, None) => (1, i64::MAX),
        };
    }
    match (resolve_date(s, rel.base).as_deref().and_then(day_of), RelDate::parse(s)) {
        (Some(day), _) => (1, day),
        (None, Some(r)) => (0, r.n),
        (None, None) => (1, i64::MAX),
    }
}

fn rel_key_time(t: &RelTime) -> i64 {
    t.n * 1440 + t.minute - t.offset.unwrap_or(0)
}

/// The sort key of a relative literal while the base date is unknown (SQL `aiws_rel_key`): the day for `D<n>`, minutes
/// for `D<n>T…`; `None` for anything else.
pub fn rel_key(s: &str) -> Option<i64> {
    RelDate::parse(s).map(|r| r.n).or_else(|| RelTime::parse(s).map(|t| rel_key_time(&t)))
}

/// Compare two relative literals of the same kind while the base date is unknown (SQL `aiws_rel_cmp`).
pub fn rel_cmp(a: &str, b: &str) -> Option<Ordering> {
    match (RelDate::parse(a), RelDate::parse(b)) {
        (Some(x), Some(y)) => return Some(x.n.cmp(&y.n)),
        (None, None) => {}
        _ => return None,
    }
    Some(rel_time_order(&RelTime::parse(a)?, &RelTime::parse(b)?))
}

/// Are two values of a date / datetime field the same moment to this reader (`eq`, `in`)? Mixed kinds with an unknown
/// base date are not.
pub fn equal(ty: FieldType, a: &str, b: &str, rel: &RelCtx) -> bool {
    compare(ty, a, b, rel) == Some(Ordering::Equal)
}

/// The group key of a date value: the computed date, or the value as written while it cannot be computed.
pub fn group_key(ty: FieldType, s: &str, rel: &RelCtx) -> String {
    resolve_text(ty, s, rel).unwrap_or_else(|| s.to_string())
}

/// A relative value moved by whole days and minutes (a drag in the calendar keeps it relative): `None` when the result
/// leaves −999…999.
pub fn shift(s: &str, days: i64, minutes: i64) -> Option<String> {
    if let Some(r) = RelDate::parse(s) {
        let n = r.n + days;
        return (n.abs() <= REL_MAX).then(|| RelDate { n }.to_string());
    }
    let t = RelTime::parse(s)?;
    let total = (t.n + days) * 1440 + t.minute + minutes;
    let (n, minute) = (total.div_euclid(1440), total.rem_euclid(1440));
    (n.abs() <= REL_MAX).then(|| RelTime { n, minute, offset: t.offset }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals() {
        for ok in ["D0", "D1", "D-3", "D999", "D-999"] {
            assert_eq!(RelDate::parse(ok).unwrap().to_string(), ok);
        }
        for bad in ["D", "D+2", "D01", "D-0", "D1000", "d1", "D 1", "D1.5", "D-", "2027-03-24"] {
            assert!(RelDate::parse(bad).is_none(), "{bad}");
        }
        for ok in ["D0T09:15", "D1T06:10+08:00", "D-2T23:59Z", "D0T22:30+09:00", "D3T00:00-03:30"] {
            assert_eq!(RelTime::parse(ok).unwrap().to_string(), ok);
        }
        assert_eq!(RelTime::parse("D0T09:15+00:00").unwrap().to_string(), "D0T09:15Z");
        assert_eq!(RelTime::parse("D0T09:15-00:00").unwrap().to_string(), "D0T09:15Z");
        // i18n-exempt: full-width digits are input that must be refused
        for bad in ["D0T9:15", "D0 09:15", "D0T24:00", "D0T09:60", "D0T09:15:00", "D0T09:15+8", "D0T09:15z", "D0t09:15", "D0T09:15+24:00", "D0T０９:15"] {
            assert!(RelTime::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn dates() {
        let base = Base::known("2028-02-27");
        assert_eq!(resolve_date("D2", &base).unwrap(), "2028-02-29", "a leap year");
        assert_eq!(resolve_date("D3", &base).unwrap(), "2028-03-01");
        assert_eq!(resolve_date("D-58", &base).unwrap(), "2027-12-31", "across a year");
        assert_eq!(resolve_date("2027-01-01", &base).unwrap(), "2027-01-01");
        assert!(resolve_date("D2", &Base::default()).is_none());
        assert_eq!(shift("D-3", 1, 0).unwrap(), "D-2");
        assert_eq!(shift("D0T23:30+09:00", 0, 45).unwrap(), "D1T00:15+09:00");
        assert_eq!(shift("D0T00:10", 0, -15).unwrap(), "D-1T23:55");
        assert!(shift("D999", 1, 0).is_none());
    }

    #[test]
    fn times_and_order() {
        let base = Base { day: day_of("2027-03-24"), tz: None };
        let tokyo = OffsetZones(540);
        let rel = RelCtx { base: &base, zones: &tokyo };
        assert_eq!(resolve_text(FieldType::Datetime, "D0T09:15", &rel).unwrap(), "2027-03-24T00:15:00.000Z");
        // each end by its own offset: a night flight lands on D1 whatever the reader's zone
        assert_eq!(resolve_text(FieldType::Datetime, "D0T22:30+09:00", &rel).unwrap(), "2027-03-24T13:30:00.000Z");
        assert_eq!(resolve_text(FieldType::Datetime, "D1T06:10+08:00", &rel).unwrap(), "2027-03-24T22:10:00.000Z");
        assert_eq!(compare(FieldType::Date, "D-3", "2027-03-21", &rel), Some(Ordering::Equal));
        assert_eq!(compare(FieldType::Date, "D-3", "2027-03-22", &rel), Some(Ordering::Less));
        let unknown = Base::default();
        let rel = RelCtx { base: &unknown, zones: &UtcZones };
        assert_eq!(compare(FieldType::Date, "D-3", "D2", &rel), Some(Ordering::Less));
        assert_eq!(compare(FieldType::Date, "D-3", "2027-03-22", &rel), None, "a relative against a concrete value has no order");
        assert_eq!(compare(FieldType::Date, "2027-03-21", "2027-03-22", &rel), Some(Ordering::Less));
        assert_eq!(compare(FieldType::Datetime, "D0T22:30+09:00", "D1T06:10+08:00", &rel), Some(Ordering::Less));
        assert_eq!(compare(FieldType::Datetime, "D0T23:30+09:00", "D1T00:10+12:00", &rel), Some(Ordering::Greater), "both offsets: converted first");
        assert_eq!(compare(FieldType::Datetime, "D0T23:30", "D1T00:10+12:00", &rel), Some(Ordering::Less), "one offset: day, then clock");
        assert!(sort_key(FieldType::Date, "D5", &rel) < sort_key(FieldType::Date, "1999-01-01", &rel), "relative values sort first");
        assert_eq!(rel_cmp("D-3", "D0T09:15"), None);
        assert_eq!(rel_key("D0T09:15"), Some(555));
    }

    #[test]
    fn declaration() {
        let d = normalize_base_decl(&json!({ "date": "2027-03-24", "name": "出发日", "tz": "Asia/Tokyo" })).unwrap(); // i18n-exempt: a name is input
        assert_eq!(d, json!({ "date": "2027-03-24", "name": "出发日", "tz": "Asia/Tokyo" })); // i18n-exempt: a name is input
        assert_eq!(normalize_base_decl(&json!({ "date": null })).unwrap(), json!({}));
        let r = normalize_base_decl(&json!({ "ref": { "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "r1", "field_id": "start" } } })).unwrap();
        assert_eq!(r["ref"]["version"]["mode"], "live_head");
        normalize_base_decl(&json!({ "ref": { "entity_id": "blk", "selector": { "kind": "entity_prop", "key": "config", "name": "start" } } })).unwrap();
        for bad in [
            json!("2027-03-24"),
            json!({ "date": "D0" }),
            json!({ "date": "2027-02-30" }),
            json!({ "date": "2027-03-24", "ref": { "entity_id": "trip" } }),
            json!({ "ref": { "entity_id": "trip" } }),
            json!({ "ref": { "entity_id": "trip", "selector": { "kind": "table_record", "record_id": "r1" } } }),
            json!({ "ref": { "workspace_id": "ws_2611abcd", "entity_id": "trip", "selector": { "kind": "table_cell", "record_id": "r1", "field_id": "start" } } }),
            json!({ "tz": "Asia/Tokyo; DROP" }),
            json!({ "day": 1 }),
        ] {
            assert!(normalize_base_decl(&bad).is_err(), "{bad}");
        }
    }
}
