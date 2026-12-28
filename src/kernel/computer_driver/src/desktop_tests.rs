use super::*;

#[test]
fn retina_coordinates_and_negative_display_origin() {
    let desktop = Desktop {
        x: -1440.0,
        y: 120.0,
        width: 2880,
        height: 1800,
        logical_width: 1440.0,
        logical_height: 900.0,
        ..Desktop::default()
    };
    assert_eq!(point(&desktop, 0, 0).unwrap(), (-1439.75, 120.25));
    assert_eq!(point(&desktop, 2879, 1799).unwrap(), (-0.25, 1019.75));
    assert!(point(&desktop, 2880, 0).is_err());
    assert!(point(&desktop, 0, 1800).is_err());
}

#[test]
fn modifiers_preserve_control_and_command() {
    assert_ne!(flags(&["Control".into()]), flags(&["Meta".into()]));
    assert_eq!(
        flags(&["Control".into(), "Meta".into()]),
        (1 << 18) | (1 << 20)
    );
    assert_eq!(
        key_code("Enter"),
        Some(if cfg!(windows) { 0x0d } else { 36 })
    );
    assert_eq!(key_code("Meta"), None);
    assert_eq!(key_code("a"), None);
}

#[test]
fn desktop_switch_layout_and_lock_invalidate_surface() {
    let desktop = Desktop {
        ready: 1,
        display: 1,
        uid: 501,
        session: 2,
        layout: 7,
        ..Desktop::default()
    };
    assert!(same_surface(&desktop, &desktop));
    assert!(!same_surface(
        &desktop,
        &Desktop {
            session: 3,
            ..desktop
        }
    ));
    assert!(!same_surface(
        &desktop,
        &Desktop {
            layout: 8,
            ..desktop
        }
    ));
    assert!(!same_surface(
        &desktop,
        &Desktop {
            ready: 0,
            ..desktop
        }
    ));
}

#[test]
fn capture_survives_input_and_focus_but_not_surface_change() {
    let before = Desktop {
        ready: 1,
        capture: 1,
        display: 1,
        session: 2,
        layout: 7,
        width: 1920,
        height: 1080,
        focus_pid: 100,
        focus: 200,
        events: 10,
        hardware_events: 10,
        ..Desktop::default()
    };
    let busy = Desktop {
        focus_pid: 101,
        focus: 201,
        events: 15,
        hardware_events: 15,
        ..before
    };
    assert!(capture_consistent(&before, &busy).is_ok());
    assert!(capture_consistent(&before, &Desktop { layout: 8, ..busy }).is_err());
    assert!(capture_consistent(&before, &Desktop { capture: 0, ..busy }).is_err());
}

#[test]
fn human_input_does_not_invalidate_an_observation() {
    let seen = Desktop {
        ready: 1,
        display: 1,
        session: 2,
        layout: 7,
        focus_pid: 100,
        focus: 200,
        events: 10,
        hardware_events: 10,
        ..Desktop::default()
    };
    let record = ObservationRecord {
        actor: Actor {
            agent_did: "did:example:alice".into(),
            app_instance_id: "app@alice".into(),
        },
        profile: "desktop".into(),
        store: "store-1".into(),
        server_epoch: "epoch-1".into(),
        binding: "desktop:display:1".into(),
        desktop: seen,
        epoch: 1,
        revision: 1,
        created: Instant::now(),
        created_boot_ms: crate::boot_ms(),
        semantic: None,
    };
    let used = Desktop {
        events: 90,
        hardware_events: 80,
        physical_input_down: 1,
        ..seen
    };
    assert_eq!(observation_current(&record, &used, 1, 1), Ok(()));
    assert_eq!(
        observation_current(&record, &Desktop { focus: 201, ..used }, 1, 1),
        Err("focus_changed")
    );
    assert_eq!(
        observation_current(&record, &Desktop { layout: 8, ..used }, 1, 1),
        Err("stale_observation")
    );
    assert_eq!(observation_current(&record, &used, 2, 1), Err("stale_observation"));
    assert_eq!(observation_current(&record, &used, 1, 2), Err("stale_observation"));
}

#[test]
fn semantic_modes_and_commands_follow_the_backend() {
    let caps = native_capabilities(&Desktop::default(), false, false);
    assert!(caps.accessibility.supported);
    assert!(!caps.accessibility.ready);
    assert!(!caps.capture.ready);
    assert!(!caps.input.ready);
    assert!(!caps.commands.contains(&"invoke".to_string()));
    assert!(validate_mode(ComputerObservationMode::Semantic, false).is_err());
    assert!(validate_mode(ComputerObservationMode::Hybrid, false).is_err());
    assert!(validate_mode(ComputerObservationMode::Auto, false).is_ok());
    assert!(validate_mode(ComputerObservationMode::Hybrid, true).is_ok());
    let ready = Desktop {
        ready: 1,
        capture: 1,
        input: 1,
        ..Desktop::default()
    };
    let caps = native_capabilities(&ready, false, true);
    assert!(caps.accessibility.ready);
    assert!(caps
        .observation_modes
        .contains(&ComputerObservationMode::Semantic));
    assert!(caps.commands.contains(&"set_value".to_string()));
    for command in ["toggle", "select", "expand", "collapse"] {
        assert!(caps.commands.contains(&command.to_string()));
    }
    assert_eq!(
        native_capabilities(&ready, true, true)
            .accessibility
            .reason
            .as_deref(),
        Some("paused")
    );
    assert_eq!(
        native_capabilities(&ready, false, false)
            .accessibility
            .reason
            .as_deref(),
        Some(accessibility_reason())
    );
}

fn coverage(returned: u32, reason: Option<&str>) -> ComputerSemanticCoverage {
    ComputerSemanticCoverage {
        visited: returned,
        returned,
        truncated: false,
        reason: reason.map(str::to_owned),
    }
}

#[test]
fn auto_prefers_a_rich_tree_and_explains_fallbacks() {
    use ComputerObservationMode::*;
    assert_eq!(sparse_reason(&coverage(40, None), 12), None);
    assert_eq!(sparse_reason(&coverage(40, Some("timeout")), 12), None);
    assert_eq!(sparse_reason(&coverage(6, None), 12), Some("tree_sparse"));
    assert_eq!(sparse_reason(&coverage(40, None), 2), Some("tree_sparse"));
    assert_eq!(
        sparse_reason(&coverage(0, Some("window_inaccessible")), 0),
        Some("window_inaccessible")
    );
    assert_eq!(
        select_mode(Auto, Ok(())),
        Ok((Semantic, "semantic_available"))
    );
    for reason in [
        "tree_sparse",
        "window_inaccessible",
        "accessibility_unavailable",
        "backend_timeout",
    ] {
        assert_eq!(select_mode(Auto, Err(reason)), Ok((Visual, reason)));
    }
    assert_eq!(select_mode(Visual, Ok(())), Ok((Visual, "explicit_request")));
    assert_eq!(
        select_mode(Semantic, Err("tree_sparse")),
        Ok((Semantic, "explicit_request"))
    );
    assert_eq!(select_mode(Hybrid, Ok(())), Ok((Hybrid, "explicit_request")));
    assert_eq!(
        select_mode(Semantic, Err("backend_timeout")),
        Err("backend_timeout")
    );
    assert_eq!(select_mode(Hybrid, Err("stale_window")), Err("stale_window"));
}

fn element_record(semantic: Option<Arc<SemanticRecord>>) -> ObservationRecord {
    ObservationRecord {
        actor: Actor {
            agent_did: "did:example:alice".into(),
            app_instance_id: "app@alice".into(),
        },
        profile: "desktop".into(),
        store: "store-1".into(),
        server_epoch: "epoch-1".into(),
        binding: "desktop:display:1".into(),
        desktop: Desktop::default(),
        epoch: 1,
        revision: 1,
        created: Instant::now(),
        created_boot_ms: crate::boot_ms(),
        semantic,
    }
}

fn element_request(command: &str, reference: &str) -> ComputerRequest {
    let mut value = json!({"command": command, "binding_id": "desktop:display:1",
        "target": {"kind": "element", "observation_id": "obs", "ref": reference}});
    match command {
        "set_value" => value["value"] = json!("x"),
        "type" => value["text"] = json!("x"),
        _ => {}
    }
    serde_json::from_value(value).unwrap()
}

#[test]
fn element_refs_resolve_only_within_their_observation_and_declared_actions() {
    let semantic = Arc::new(SemanticRecord {
        handle: SnapshotHandle(0),
        root: (10, 20),
        elements: HashMap::from([(
            "e2".to_string(),
            ElementRecord {
                index: 7,
                actions: vec![ComputerElementAction::Focus, ComputerElementAction::Invoke],
            },
        )]),
        windows: HashMap::from([("w1".to_string(), (10, 20))]),
    });
    let record = element_record(Some(semantic));
    let (found, element) = element_target(&record, &element_request("invoke", "e2"))
        .unwrap()
        .unwrap();
    assert_eq!((element.index, found.root), (7, (10, 20)));
    assert!(element_target(&record, &element_request("click", "e2"))
        .unwrap()
        .is_some());
    assert!(element_target(&record, &element_request("type", "e2"))
        .unwrap()
        .is_some());
    for command in ["set_value", "toggle", "select", "expand", "collapse"] {
        assert_eq!(
            element_target(&record, &element_request(command, "e2")).err(),
            Some("element_action_unsupported"),
            "{command}"
        );
    }
    assert_eq!(
        element_target(&record, &element_request("invoke", "e3")).err(),
        Some("stale_element")
    );
    assert_eq!(
        element_target(&element_record(None), &element_request("invoke", "e2")).err(),
        Some("stale_element")
    );
    assert!(focus_input(&element_request("type", "e2")));
    assert!(!focus_input(&element_request("click", "e2")));
    assert!(!focus_input(&element_request("invoke", "e2")));
    assert!(!focus_input(&element_request("toggle", "e2")));
}

#[test]
fn state_commands_judge_the_read_back_state() {
    use ComputerElementAction::*;
    let reply = |before: u32, after: u32, gone: bool| json!({"before": before, "st": after, "gone": gone});
    assert!(!state_mismatch(Toggle, &reply(0, ST_CHECKED, false)));
    assert!(!state_mismatch(Toggle, &reply(ST_CHECKED, ST_MIXED, false)));
    assert!(state_mismatch(Toggle, &reply(ST_CHECKED, ST_CHECKED | ST_SELECTED, false)));
    assert!(!state_mismatch(Select, &reply(0, ST_SELECTED, false)));
    assert!(state_mismatch(Select, &reply(0, 0, false)));
    assert!(!state_mismatch(Expand, &reply(ST_COLLAPSED, ST_EXPANDED, false)));
    assert!(!state_mismatch(Expand, &reply(ST_COLLAPSED, ST_PARTIAL, false)));
    assert!(state_mismatch(Expand, &reply(ST_COLLAPSED, ST_COLLAPSED, false)));
    assert!(!state_mismatch(Collapse, &reply(ST_EXPANDED, ST_COLLAPSED, false)));
    assert!(state_mismatch(Collapse, &reply(ST_EXPANDED, ST_EXPANDED, false)));
    assert!(!state_mismatch(Collapse, &reply(ST_EXPANDED, ST_EXPANDED, true)));
    assert!(!state_mismatch(Invoke, &json!({"gone": false, "st": 0})));
}

#[test]
fn native_bounds_map_into_screenshot_space() {
    let desktop = Desktop {
        x: -1920.0,
        y: 0.0,
        width: 2880,
        height: 1800,
        logical_width: 1440.0,
        logical_height: 900.0,
        ..Desktop::default()
    };
    assert_eq!(
        screen_bounds(&desktop, [-1920, 0, 100, 50]),
        ComputerBounds {
            x: 0,
            y: 0,
            width: 200,
            height: 100
        }
    );
    assert_eq!(screen_bounds(&desktop, [-1930, -5, 10, 10]).x, -20);
    assert!(on_display(&desktop, -1920.0, 0.0));
    assert!(!on_display(&desktop, -480.0, 10.0));
    assert!(!on_display(&desktop, f64::NAN, 10.0));
}

#[test]
fn unfinished_input_survives_lock_owner_exit() {
    let unfinished = resource_bytes(4, true, 36);
    assert_eq!(parse_resource(&unfinished).unwrap(), (4, true, 36));
    let released = resource_bytes(4, false, u16::MAX);
    assert_eq!(parse_resource(&released).unwrap(), (4, false, u16::MAX));
    let mut corrupt = unfinished;
    corrupt[0] = 2;
    assert!(parse_resource(&corrupt).is_err());
    corrupt = unfinished;
    corrupt[9] = 2;
    assert!(parse_resource(&corrupt).is_err());
    assert!(parse_resource(&resource_bytes(4, true, 500)).is_err());
}

#[test]
fn pause_resume_and_reconnect_fence_existing_execution() {
    let driver = new_driver();
    let first = driver.epoch.load(Ordering::Acquire);
    driver.set_generation(12);
    assert!(driver.epoch.load(Ordering::Acquire) > first);
    assert_eq!(driver.generation.load(Ordering::Acquire), 12);
    let _busy = driver.serial.try_lock().unwrap();
    driver.set_paused(true);
    let paused_epoch = driver.epoch.load(Ordering::Acquire);
    driver.set_paused(false);
    assert!(driver.is_paused());
    assert!(driver.epoch.load(Ordering::Acquire) > paused_epoch);
}

#[test]
fn observations_are_bound_to_actor_store_and_connection_and_expire_after_sleep() {
    let actor = Actor {
        agent_did: "did:example:alice".into(),
        app_instance_id: "app@alice".into(),
    };
    let mut record = ObservationRecord {
        actor: actor.clone(),
        profile: "desktop".into(),
        store: "store-1".into(),
        server_epoch: "epoch-1".into(),
        binding: "desktop:display:1".into(),
        desktop: Desktop::default(),
        epoch: 1,
        revision: 1,
        created: Instant::now(),
        created_boot_ms: crate::boot_ms(),
        semantic: None,
    };
    assert!(record.belongs_to(&actor, "desktop", "store-1", "epoch-1", "desktop:display:1"));
    let other = Actor {
        agent_did: "did:example:bob".into(),
        ..actor.clone()
    };
    assert!(!record.belongs_to(&other, "desktop", "store-1", "epoch-1", "desktop:display:1"));
    assert!(!record.belongs_to(&actor, "desktop", "store-2", "epoch-1", "desktop:display:1"));
    assert!(!record.belongs_to(&actor, "desktop", "store-1", "epoch-2", "desktop:display:1"));
    assert!(!record.expired());
    record.created = Instant::now() - OBSERVATION_TTL;
    assert!(record.expired());
    record.created = Instant::now();
    let boot = crate::boot_ms();
    if boot > OBSERVATION_TTL.as_millis() as u64 {
        record.created_boot_ms = boot - OBSERVATION_TTL.as_millis() as u64;
        assert!(record.expired());
    }
}

#[cfg(windows)]
#[test]
fn windows_final_focus_guard_rejects_window_moved_to_another_display() {
    let observed = Desktop {
        ready: 1,
        display: 1,
        session: 1,
        layout: 7,
        focus_pid: 100,
        focus: 200,
        focus_on_display: 1,
        ..Desktop::default()
    };
    let moved = Desktop {
        focus_on_display: 0,
        ..observed
    };
    assert!(same_surface(&observed, &moved));
    assert!(native_focus_matches(&observed, &observed, true));
    assert!(!native_focus_matches(&observed, &moved, true));
    assert!(native_focus_matches(&observed, &moved, false));
    assert!(!native_focus_matches(
        &observed,
        &Desktop {
            focus: 201,
            ..observed
        },
        false
    ));
}

#[cfg(windows)]
#[test]
fn windows_physical_coordinates_preserve_dpi_and_display_origin() {
    let desktop = Desktop {
        x: -1920.0,
        y: -1080.0,
        width: 1920,
        height: 1080,
        logical_width: 1920.0,
        logical_height: 1080.0,
        ..Desktop::default()
    };
    assert_eq!(point(&desktop, 0, 0).unwrap(), (-1919.5, -1079.5));
    assert_eq!(point(&desktop, 1919, 1079).unwrap(), (-0.5, -0.5));
    assert!(point(&desktop, 1920, 100).is_err());
}

#[cfg(windows)]
#[test]
fn windows_cleanup_and_capabilities_match_native_input() {
    assert_eq!(
        parse_resource(&resource_bytes(3, true, 259)).unwrap(),
        (3, true, 259)
    );
    assert!(parse_resource(&resource_bytes(3, true, 260)).is_err());
    assert_eq!(key_code("Delete"), Some(0x2e));
    assert_eq!(key_code("F12"), Some(0x7b));
    let request: ComputerRequest = serde_json::from_value(json!({
        "command": "scroll", "binding_id": "profile:display:1",
        "target": {"kind":"point", "observation_id":"obs", "x":0, "y":0, "space":"screenshot"},
        "delta_x":0, "delta_y":1, "unit":"pixel"
    }))
    .unwrap();
    assert_eq!(cleanup_for(&request), Err("scroll_unit_unsupported"));
    let desktop = Desktop {
        ready: 1,
        capture: 1,
        input: 0,
        ..Desktop::default()
    };
    let caps = native_capabilities(&desktop, false, false);
    assert!(caps.capture.ready);
    assert_eq!(
        caps.input.reason.as_deref(),
        Some("foreground_identity_or_integrity_unavailable")
    );
    assert!(caps.accessibility.supported);
    assert_eq!(
        caps.accessibility.reason.as_deref(),
        Some("ui_automation_unavailable")
    );
    assert!(native_capabilities(&desktop, false, true).accessibility.ready);
    assert!(!native_capabilities(&desktop, true, true).capture.ready);
}

/// `BUCKY_SEMANTIC_TITLE=<title substring>` picks a window from the
/// window list instead of the foreground window.
#[test]
#[ignore = "requires an unlocked interactive desktop with UI Automation / Accessibility; reads the control tree without input"]
fn semantic_smoke() {
    let desktop = probe();
    assert_eq!(desktop.ready, 1, "desktop is unavailable: {desktop:?}");
    assert!(native_semantic::ready(), "the accessibility backend is unavailable");
    let first = native_semantic::snapshot(0, 0, 3000).expect("foreground snapshot");
    let scope = std::env::var("BUCKY_SEMANTIC_TITLE").ok().map(|title| {
        first
            .windows
            .iter()
            .find(|w| w.title.contains(&title))
            .map(|w| (w.id, w.pid))
            .expect("no listed window has that title")
    });
    for attempt in 0..2 {
        let started = Instant::now();
        let raw = match scope {
            Some((root, pid)) => native_semantic::snapshot(root, pid, 3000).expect("window snapshot"),
            None => native_semantic::snapshot(0, 0, 3000).expect("foreground snapshot"),
        };
        let elapsed = started.elapsed();
        let tree = build_tree(raw, &desktop, 0);
        let payload = serde_json::to_vec(&tree.payload).unwrap().len();
        if attempt == 1 {
            for window in &tree.payload.windows {
                println!("{} {:?} {} foreground={} accessible={}", window.window_ref, window.title, window.process, window.foreground, window.accessible);
            }
            println!("{}", tree.payload.text);
        }
        println!(
            "attempt {attempt}: web_pending={} coverage={:?} actionable={} sparse={:?} outline_bytes={} payload_bytes={payload} elapsed={elapsed:?}",
            tree.web_pending,
            tree.payload.coverage,
            tree.actionable,
            sparse_reason(&tree.payload.coverage, tree.actionable),
            tree.payload.text.len(),
        );
        assert!(tree.payload.within_limit());
        assert!(elapsed < Duration::from_millis(5_600));
        if tree.web_pending {
            std::thread::sleep(Duration::from_millis(CHROMIUM_RESAMPLE_MS));
        }
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires an unlocked Windows interactive desktop; captures without input"]
fn windows_desktop_capture_smoke() {
    let desktop = probe();
    assert_eq!(desktop.ready, 1, "desktop is unavailable: {desktop:?}");
    assert_eq!(desktop.capture, 1, "capture is unavailable: {desktop:?}");
    assert_eq!(
        desktop.session,
        crate::windows::current_session_id().unwrap()
    );
    assert_eq!(desktop.width as f64, desktop.logical_width);
    assert_eq!(desktop.height as f64, desktop.logical_height);
    let mut bytes = std::ptr::null_mut();
    let mut length = 0;
    let status = unsafe {
        bucky_desktop_capture(
            desktop.display,
            desktop.width,
            desktop.height,
            10000,
            &mut bytes,
            &mut length,
        )
    };
    assert_eq!(status, 0, "native screenshot failed");
    assert!(!bytes.is_null() && length >= 24 && length <= COMPUTER_MAX_IMAGE_BYTES);
    let png = unsafe { std::slice::from_raw_parts(bytes, length).to_vec() };
    unsafe { free_capture(bytes) };
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(
        u32::from_be_bytes(png[16..20].try_into().unwrap()),
        desktop.width
    );
    assert_eq!(
        u32::from_be_bytes(png[20..24].try_into().unwrap()),
        desktop.height
    );
    let resource = DesktopLock::try_acquire().unwrap().expect("desktop busy");
    assert!(DesktopLock::try_acquire().unwrap().is_none());
    assert!(
        !resource.dirty,
        "desktop has unfinished input requiring local resume"
    );
    drop(resource);
    assert!(DesktopLock::try_acquire().unwrap().is_some());
}
