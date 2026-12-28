//! Relative dates and times across languages (待办与日历 TODO R1, R3; §5: the kernel and the websdk each implement the
//! algorithm, checked against the same data). This test computes `fixtures/vectors/reldate.json` with the kernel's
//! implementation over the service's zone database and compares it with the stored file; the websdk checks its
//! `aiws_reldate.ts` against a copy. Regenerate with `AIWS_REGEN=1 cargo test -p aiworkspace-store --test
//! reldate_vectors`, then copy the file to the websdk (`tests/fixtures/aiws-reldate-vectors.json`).

use aiworkspace_core::reldate::{compare, resolve_text, shift, sort_key, Base, RelCtx, RelDate, RelTime};
use aiworkspace_core::value::FieldType;
use aiworkspace_store::zones::TzZones;
use serde_json::{json, Value};

const PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/vectors/reldate.json");

fn ty(name: &str) -> FieldType {
    if name == "datetime" { FieldType::Datetime } else { FieldType::Date }
}

/// The readers: `(base date, base tz, the reader's zone)`.
fn readers() -> Vec<(Option<&'static str>, Option<&'static str>, Option<&'static str>)> {
    vec![
        (Some("2028-02-27"), None, None),
        (Some("2027-03-24"), Some("Asia/Tokyo"), Some("Asia/Shanghai")),
        (Some("2027-03-24"), None, Some("Asia/Shanghai")),
        (Some("2027-03-24"), None, Some("America/Los_Angeles")),
        (None, Some("Asia/Tokyo"), Some("Asia/Shanghai")),
        (None, None, None),
        // clocks go forward on 2027-03-14 in New York (02:00 → 03:00) and back on 2027-11-07 (02:00 → 01:00)
        (Some("2027-03-14"), Some("America/New_York"), Some("Asia/Shanghai")),
        (Some("2027-11-07"), None, Some("America/New_York")),
        // a zone nobody knows is the reader's own
        (Some("2027-03-24"), Some("Mars/Olympus"), Some("Asia/Kolkata")),
    ]
}

fn build() -> Value {
    let literals = json!({
        "date": {
            "valid": ["D0", "D1", "D-3", "D999", "D-999"],
            "invalid": ["D", "D+2", "D01", "D-0", "D1000", "D-1000", "d1", "D 1", "D1.5", "D-", "-3", "D0T09:15", "2027-03-24", ""]
        },
        "datetime": {
            "valid": [["D0T09:15", "D0T09:15"], ["D1T06:10+08:00", "D1T06:10+08:00"], ["D-2T23:59Z", "D-2T23:59Z"], ["D0T09:15+00:00", "D0T09:15Z"], ["D0T09:15-00:00", "D0T09:15Z"],
                      ["D3T00:00-03:30", "D3T00:00-03:30"], ["D999T23:59+14:00", "D999T23:59+14:00"]],
            "invalid": ["D0T9:15", "D0 09:15", "D0T24:00", "D0T09:60", "D0T09:15:00", "D0T09:15+8", "D0T09:15z", "D0t09:15", "D0T09:15+24:00", "D0", "D+1T09:15", "D01T09:15", "2027-03-24T09:15:00Z", ""]
        }
    });
    // what a person may type (R1, R4): the interface and the CLI turn it into the canonical form; the kernel takes
    // the canonical form only. `null`: not a relative value.
    let loose = json!([
        ["date", "-3", "D-3"], ["date", "-3d", "D-3"], ["date", "-3 day", "D-3"], ["date", "-3 days", "D-3"], ["date", "d-3", "D-3"], ["date", "D-3", "D-3"],
        ["date", "D+2", "D2"], ["date", "+2", "D2"], ["date", "2", "D2"], ["date", "0", "D0"], ["date", " D0 ", "D0"], ["date", "d 5", "D5"], ["date", "D-0", "D0"],
        ["date", "D007", "D7"], ["date", "3天", "D3"], ["date", "-3 天", "D-3"], ["date", "1000", null], ["date", "D1.5", null], ["date", "abc", null],
        ["date", "2027-03-24", null], ["date", "", null], ["date", "D0 9:15", null],
        ["datetime", "D0 9:15", "D0T09:15"], ["datetime", "d0 09:15", "D0T09:15"], ["datetime", "D0T09:15", "D0T09:15"], ["datetime", "D1T6:10+08:00", "D1T06:10+08:00"],
        ["datetime", "D1 06:10 +08:00", "D1T06:10+08:00"], ["datetime", "-1 23:59", "D-1T23:59"], ["datetime", "D0T09:15Z", "D0T09:15Z"], ["datetime", "D0 9:15z", "D0T09:15Z"],
        ["datetime", "D0 9", "D0T09:00"], ["datetime", "+2 7:05", "D2T07:05"], ["datetime", "D0 09:15+00:00", "D0T09:15Z"], ["datetime", "D0 9:15 +8", "D0T09:15+08:00"],
        ["datetime", "D0 9:15 -3:30", "D0T09:15-03:30"], ["datetime", "D0", null], ["datetime", "D0 25:00", null], ["datetime", "D0 9:60", null],
        ["datetime", "9:15", null], ["datetime", "2027-03-24T09:15:00Z", null], ["datetime", "", null]
    ]);
    let values = [
        ("date", "D0"), ("date", "D2"), ("date", "D3"), ("date", "D-3"), ("date", "D-58"), ("date", "D999"), ("date", "2027-01-01"),
        ("datetime", "D0T09:15"), ("datetime", "D0T00:00"), ("datetime", "D0T23:59"), ("datetime", "D1T06:10+08:00"), ("datetime", "D0T22:30+09:00"), ("datetime", "D-1T23:59Z"),
        ("datetime", "D0T01:30"), ("datetime", "D0T02:30"), ("datetime", "D0T03:30"), ("datetime", "2027-03-24T09:15:00.000Z"),
    ];
    let pairs = [
        ("date", "D-3", "D-2"), ("date", "D0", "D0"), ("date", "D2", "D-2"), ("date", "D-3", "2027-03-21"), ("date", "2027-03-22", "D-3"), ("date", "2027-03-21", "2027-03-22"),
        ("date", "D-3", "2028-02-24"),
        ("datetime", "D0T09:15", "D0T10:00"), ("datetime", "D0T22:30+09:00", "D1T06:10+08:00"), ("datetime", "D0T09:15+09:00", "D0T08:15+08:00"), ("datetime", "D0T09:15", "D0T09:15Z"),
        ("datetime", "D0T09:15", "D0T08:15+08:00"), ("datetime", "D1T00:10", "D0T23:50"), ("datetime", "D0T09:15", "2027-03-24T00:15:00.000Z"), ("datetime", "2027-03-24T01:15:00.000Z", "D0T09:15"),
        ("datetime", "2027-03-24T00:00:00.000Z", "2027-03-24T00:00:01.000Z"),
    ];
    let lists = [
        ("date", vec!["2027-03-22", "D-3", "D0", "2027-03-10", "D-10", "D-3", "2027-03-21"]),
        ("datetime", vec!["D0T09:15", "2027-03-24T00:30:00.000Z", "D0T22:30+09:00", "2027-03-23T23:00:00.000Z", "D1T06:10+08:00", "D-1T23:59", "D0T00:00Z"]),
    ];
    let mut resolve = Vec::new();
    let mut order = Vec::new();
    let mut sort = Vec::new();
    for (date, tz, viewer) in readers() {
        let base = Base { day: date.and_then(aiworkspace_core::reldate::day_of), tz: tz.map(str::to_string) };
        let zones = TzZones::of(viewer);
        let rel = RelCtx { base: &base, zones: &zones };
        let reader = json!({ "base": { "date": date, "tz": tz }, "viewer_tz": viewer });
        let cases: Vec<Value> = values.iter().map(|(t, v)| json!([t, v, resolve_text(ty(t), v, &rel)])).collect();
        resolve.push(json!({ "reader": reader, "cases": cases }));
        let cases: Vec<Value> = pairs.iter().map(|(t, a, b)| json!([t, a, b, compare(ty(t), a, b, &rel).map(|o| o as i8)])).collect();
        order.push(json!({ "reader": reader, "cases": cases }));
        for (t, list) in &lists {
            let mut sorted = list.clone();
            sorted.sort_by_key(|v| sort_key(ty(t), v, &rel));
            sort.push(json!({ "reader": reader, "type": t, "values": list, "sorted": sorted }));
        }
    }
    let shifts: Vec<Value> = [
        ("D-3", 1, 0), ("D-3", -1, 0), ("D999", 1, 0), ("D-999", -1, 0), ("D0", 0, 30), ("D0T23:30+09:00", 0, 45), ("D0T00:10", 0, -15), ("D0T09:15Z", 2, 0), ("D0T09:15", -1, 90),
        ("D999T23:59", 0, 1), ("2027-03-24", 1, 0),
    ]
    .iter()
    .map(|(v, days, minutes)| json!([v, days, minutes, shift(v, *days, *minutes)]))
    .collect();
    json!({
        "description": "Relative dates and times (待办与日历 TODO R1, R3). literals: what the kernel stores (datetime: [input, canonical]). loose: [type, typed text, canonical | null] for the input parsers. resolve: [type, value, computed | null] for a reader (the base date as the reader has it, its tz, the reader's own zone; null zone: UTC) — dates as YYYY-MM-DD, times as canonical RFC 3339. order: [type, a, b, -1 | 0 | 1 | null] (null: no order; a condition between the two does not hold). sort: stable ascending order by the sort key (relative values that cannot be computed first). shift: [value, days, minutes, moved | null]. Written by the kernel (store/tests/reldate_vectors.rs); the websdk checks aiws_reldate.ts against a copy.",
        "literals": literals, "loose": loose, "resolve": resolve, "order": order, "sort": sort, "shift": shifts
    })
}

#[test]
fn reldate_vectors() {
    let built = build();
    if std::env::var("AIWS_REGEN").is_ok() {
        std::fs::write(PATH, serde_json::to_string_pretty(&built).unwrap() + "\n").unwrap();
    }
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(PATH).expect("fixtures/vectors/reldate.json (AIWS_REGEN=1 writes it)")).unwrap();
    assert_eq!(stored, built, "the vectors changed; rerun with AIWS_REGEN=1 and update the websdk copy");

    // the literals are what the parsers say
    for v in built["literals"]["date"]["valid"].as_array().unwrap() {
        assert_eq!(RelDate::parse(v.as_str().unwrap()).unwrap().to_string(), v.as_str().unwrap());
    }
    for v in built["literals"]["date"]["invalid"].as_array().unwrap() {
        assert!(RelDate::parse(v.as_str().unwrap()).is_none(), "{v}");
    }
    for v in built["literals"]["datetime"]["valid"].as_array().unwrap() {
        assert_eq!(RelTime::parse(v[0].as_str().unwrap()).unwrap().to_string(), v[1].as_str().unwrap());
    }
    for v in built["literals"]["datetime"]["invalid"].as_array().unwrap() {
        assert!(RelTime::parse(v.as_str().unwrap()).is_none(), "{v}");
    }
    // what the loose forms turn into is something the kernel takes
    for l in built["loose"].as_array().unwrap() {
        if let Some(c) = l[2].as_str() {
            let ok = if l[0] == "date" { RelDate::parse(c).is_some_and(|d| d.to_string() == c) } else { RelTime::parse(c).is_some_and(|t| t.to_string() == c) };
            assert!(ok, "{l}");
        }
    }
    // a few of the answers, by hand
    let resolved = |reader: usize, value: &str| -> Value {
        built["resolve"][reader]["cases"].as_array().unwrap().iter().find(|c| c[1] == value).unwrap()[2].clone()
    };
    assert_eq!(resolved(0, "D2"), "2028-02-29", "a leap year");
    assert_eq!(resolved(0, "D-58"), "2027-12-31");
    assert_eq!(resolved(1, "D0T09:15"), "2027-03-24T00:15:00.000Z", "09:15 in Tokyo, whoever reads");
    assert_eq!(resolved(2, "D0T09:15"), "2027-03-24T01:15:00.000Z", "floating: 09:15 in Shanghai");
    assert_eq!(resolved(3, "D0T09:15"), "2027-03-24T16:15:00.000Z", "floating: 09:15 in Los Angeles (PDT)");
    assert_eq!(resolved(4, "D0T09:15"), Value::Null);
    assert_eq!(resolved(1, "D1T06:10+08:00"), "2027-03-24T22:10:00.000Z");
    // 02:30 does not exist on the day the clocks go forward: it is 03:30 after the change; 01:30 on the day they go
    // back is the first of the two
    assert_eq!(resolved(6, "D0T01:30"), "2027-03-14T06:30:00.000Z");
    assert_eq!(resolved(6, "D0T02:30"), "2027-03-14T07:30:00.000Z");
    assert_eq!(resolved(6, "D0T03:30"), "2027-03-14T07:30:00.000Z");
    assert_eq!(resolved(7, "D0T01:30"), "2027-11-07T05:30:00.000Z");
    assert_eq!(resolved(8, "D0T09:15"), "2027-03-24T03:45:00.000Z", "an unknown zone name: the reader's own (Kolkata)");
    let ordered = |reader: usize, a: &str, b: &str| -> Value {
        built["order"][reader]["cases"].as_array().unwrap().iter().find(|c| c[1] == a && c[2] == b).unwrap()[3].clone()
    };
    assert_eq!(ordered(1, "D-3", "2027-03-21"), 0);
    assert_eq!(ordered(4, "D-3", "2027-03-21"), Value::Null, "no base date: a relative and a concrete value have no order");
    assert_eq!(ordered(4, "D0T22:30+09:00", "D1T06:10+08:00"), -1);
    assert_eq!(ordered(4, "D0T09:15+09:00", "D0T08:15+08:00"), 0, "both carry an offset: compared after it");
    assert_eq!(ordered(4, "D0T09:15", "D0T08:15+08:00"), 1, "one floats: day, then clock");
}
