use super::*;

fn relay(id: &str, region: Option<&str>) -> RelayChoice {
    RelayChoice {
        relay_id: format!("{id}.buckyos.io"),
        relay_sn: format!("{id}.buckyos.io"),
        region: region.map(str::to_string),
    }
}

fn settings(current: Option<&str>, current_region: Option<&str>) -> RelaySettings {
    RelaySettings {
        current: current.map(|id| RelayAssignment {
            relay: relay(id, current_region),
            generation: "7".to_string(),
        }),
        candidates: vec![
            relay("us02", Some("us")),
            relay("jp01", Some("jp")),
            relay("us01", Some("US")),
        ],
    }
}

#[test]
fn a_relay_elsewhere_moves_to_the_first_candidate_of_the_region() {
    assert_eq!(
        plan(&settings(Some("jp01"), Some("jp")), "us"),
        RelayPlan::Switch {
            target_relay_id: "us02.buckyos.io".to_string(),
            expected_generation: "7".to_string(),
        }
    );
}

#[test]
fn a_relay_in_the_region_stays() {
    assert_eq!(
        plan(&settings(Some("us01"), Some("US")), "us"),
        RelayPlan::Keep {
            status: RelayRegionStatus::Unchanged,
            relay_sn: Some("us01.buckyos.io".to_string()),
        }
    );
}

#[test]
fn no_relay_in_the_region_keeps_the_current_one() {
    assert_eq!(
        plan(&settings(Some("jp01"), Some("jp")), "eu-central"),
        RelayPlan::Keep {
            status: RelayRegionStatus::Unavailable,
            relay_sn: Some("jp01.buckyos.io".to_string()),
        }
    );
}

#[test]
fn an_account_without_a_relay_is_left_to_the_sn() {
    assert_eq!(
        plan(&settings(None, None), "us"),
        RelayPlan::Keep {
            status: RelayRegionStatus::Unavailable,
            relay_sn: None,
        }
    );
}

#[test]
fn the_settings_read_as_the_sn_sends_them() {
    let read: RelaySettings = serde_json::from_value(json!({
        "current": {"relay_id": "jp01.buckyos.io", "relay_sn": "jp01.buckyos.io", "region": "jp", "generation": "3"},
        "candidates": [{"relay_id": "us01.buckyos.io", "relay_sn": "us01.buckyos.io", "region": null}]
    }))
    .unwrap();
    assert_eq!(read.current.unwrap().generation, "3");
    assert_eq!(read.candidates[0].region, None);
}

#[test]
fn the_account_api_is_at_the_root_of_the_sn_host() {
    assert_eq!(
        account_api_url("https://sn.buckyos.ai/kapi/sn", "/api/user/relay")
            .unwrap()
            .as_str(),
        "https://sn.buckyos.ai/api/user/relay"
    );
    assert_eq!(
        account_api_url("http://127.0.0.1:3180/kapi/sn?x=1", "/api/user/login")
            .unwrap()
            .as_str(),
        "http://127.0.0.1:3180/api/user/login"
    );
}

#[test]
fn region_ids_are_canonical() {
    for valid in ["us", "jp", "us-west", "eu-central", "ap2"] {
        assert!(is_region_id(valid), "{valid}");
    }
    for invalid in ["", "US", "us_west", "-us", "us-", "us--west", "美国"] {
        assert!(!is_region_id(invalid), "{invalid}");
    }
}
