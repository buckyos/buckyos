//! Wall clocks to instants for relative times (待办与日历 TODO R3): `aiworkspace_core::reldate::Zones` over the IANA zone
//! database. A relative time without an offset is the wall clock of the base date's `tz`, and without that of the
//! reader's own zone — what a request names (`tz`), UTC when it names none.

use aiworkspace_core::reldate::Zones;
use aiworkspace_core::value::civil_from_days;
use aiworkspace_core::{WsError, WsResult};
use chrono::{NaiveDate, TimeZone};
use chrono_tz::Tz;

const DAY_MS: i64 = 86_400_000;

/// The instant of a wall clock in `tz` (a time skipped by a clock change moves forward by the change; of two, the first).
pub fn zoned(day: i64, second_of_day: i64, tz: Tz) -> i64 {
    let (y, m, d) = civil_from_days(day);
    let Some(local) = NaiveDate::from_ymd_opt(y as i32, m as u32, d as u32).and_then(|d| d.and_hms_opt(0, 0, 0)) else { return day * DAY_MS + second_of_day * 1000 };
    let local = local + chrono::Duration::seconds(second_of_day);
    match tz.from_local_datetime(&local).earliest() {
        Some(t) => t.timestamp_millis(),
        None => {
            let before = tz.from_local_datetime(&(local - chrono::Duration::days(1))).earliest().map(|t| t.timestamp_millis() + DAY_MS);
            before.unwrap_or(day * DAY_MS + second_of_day * 1000)
        }
    }
}

/// An IANA zone name a request gave (`tz`).
pub fn parse_tz(name: &str) -> WsResult<Tz> {
    name.parse::<Tz>().map_err(|_| WsError::invalid_op(format!("tz {name:?} is not an IANA time zone name")))
}

/// The zones of one reader.
#[derive(Debug, Clone, Copy, Default)]
pub struct TzZones {
    /// The reader's own zone; UTC when unknown.
    pub viewer: Option<Tz>,
}

impl TzZones {
    pub fn of(viewer: Option<&str>) -> TzZones {
        TzZones { viewer: viewer.and_then(|v| v.parse().ok()) }
    }
}

impl Zones for TzZones {
    fn instant_ms(&self, tz: Option<&str>, day: i64, minute: i64) -> i64 {
        // a zone name nobody knows is no zone: the reader's own
        let tz = tz.and_then(|z| z.parse::<Tz>().ok()).or(self.viewer).unwrap_or(Tz::UTC);
        zoned(day, minute * 60, tz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aiworkspace_core::reldate::{day_of, resolve_text, Base, RelCtx};
    use aiworkspace_core::value::FieldType;

    #[test]
    fn base_zone_then_the_readers() {
        let tokyo = Base { day: day_of("2027-03-24"), tz: Some("Asia/Tokyo".into()) };
        let shanghai = TzZones::of(Some("Asia/Shanghai"));
        // 09:15 in Tokyo is 08:15 in Shanghai, whoever reads
        assert_eq!(resolve_text(FieldType::Datetime, "D0T09:15", &RelCtx { base: &tokyo, zones: &shanghai }).unwrap(), "2027-03-24T00:15:00.000Z");
        // without a zone on the base date: the reader's own 09:15
        let floating = Base { day: day_of("2027-03-24"), tz: None };
        assert_eq!(resolve_text(FieldType::Datetime, "D0T09:15", &RelCtx { base: &floating, zones: &shanghai }).unwrap(), "2027-03-24T01:15:00.000Z");
        assert_eq!(resolve_text(FieldType::Datetime, "D0T09:15", &RelCtx { base: &floating, zones: &TzZones::default() }).unwrap(), "2027-03-24T09:15:00.000Z");
        // an offset in the value wins over both
        assert_eq!(resolve_text(FieldType::Datetime, "D1T06:10+08:00", &RelCtx { base: &tokyo, zones: &shanghai }).unwrap(), "2027-03-24T22:10:00.000Z");
        assert!(parse_tz("Mars/Olympus").is_err());
    }
}
