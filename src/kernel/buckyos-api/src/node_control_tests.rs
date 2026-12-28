use super::*;

#[test]
fn container_states_are_keyed_by_id_and_every_name() {
    let states = parse_container_states(
        "aaa111 buckyos-app-one running\nbbb222 buckyos-app-two,alias removing\n\nccc333\nddd444 bare\n",
    );
    assert_eq!(states["aaa111"], "running");
    assert_eq!(states["buckyos-app-one"], "running");
    assert_eq!(states["bbb222"], "removing");
    assert_eq!(states["alias"], "removing");
    assert_eq!(states.get("ccc333"), None);
    assert_eq!(states["ddd444"], "unknown");
}

#[test]
fn refused_removals_are_settled_by_what_is_left() {
    let refused = |targets: &[&str]| {
        targets
            .iter()
            .map(|target| {
                (
                    target.to_string(),
                    format!("removal of container {target} is already in progress"),
                )
            })
            .collect::<Vec<_>>()
    };
    let states = parse_container_states(
        "bbb222 buckyos-app-two removing\nccc333 buckyos-app-three dead\n",
    );
    let mut report = NodeStopReport::default();
    record_refused_removals(
        refused(&["aaa111", "buckyos-app-two", "ccc333"]),
        Some(&states),
        &mut report,
    );
    assert_eq!(report.stopped_containers, ["aaa111"]);
    assert_eq!(report.actions[0], "docker was already removing aaa111");
    assert!(
        report.actions[1].ends_with("still being removed after 30s"),
        "{}",
        report.actions[1]
    );
    assert!(
        report.actions[2].ends_with("(container is dead)"),
        "{}",
        report.actions[2]
    );

    let mut report = NodeStopReport::default();
    record_refused_removals(refused(&["aaa111"]), None, &mut report);
    assert!(report.stopped_containers.is_empty());
    assert_eq!(
        report.actions,
        ["docker rm -f aaa111 failed: removal of container aaa111 is already in progress"]
    );
}

#[test]
fn run_plist_path_is_per_root_on_macos() {
    let root = Path::new("/opt/buckyos");
    let path = run_plist_path(root);
    if cfg!(target_os = "windows") {
        assert!(path.ends_with("run.plist"));
    } else if cfg!(target_os = "macos") {
        assert_eq!(
            path,
            PathBuf::from("/opt/buckyos/local/node_daemon/run.plist")
        );
    } else {
        assert_eq!(path, PathBuf::from("/tmp/buckyos/run.plist"));
    }
}

fn binding(home: &str) -> DesktopRuntimeBinding {
    DesktopRuntimeBinding {
        user: "alice".into(),
        uid: 501,
        home: PathBuf::from(home),
    }
}

#[test]
fn launch_agent_plist_escapes_paths_and_round_trips_the_root() {
    let root = Path::new("/Volumes/My Disk/Bucky & <OS>");
    let text = render_macos_launch_agent(root, &binding("/Users/a'b"));
    assert!(text.contains("<string>com.buckyos.runtime</string>"));
    assert!(text.contains("<string>Aqua</string>"));
    assert!(text.contains("<string>--enable_active</string>"));
    assert!(text.contains("<string>--desktop_daemon</string>"));
    assert!(text.contains("/Volumes/My Disk/Bucky &amp; &lt;OS&gt;"));
    assert!(!text.contains("Bucky & <OS>"));
    assert!(text.contains("<string>/Users/a&apos;b</string>"));
    assert_eq!(
        plist_env_value(&text, "BUCKYOS_ROOT").as_deref(),
        Some("/Volumes/My Disk/Bucky & <OS>")
    );
    assert_eq!(
        plist_env_value(&text, "HOME").as_deref(),
        Some("/Users/a'b")
    );
    if cfg!(target_os = "macos") {
        assert!(text.contains(
            "/Volumes/My Disk/Bucky &amp; &lt;OS&gt;/bin/node-daemon/BuckyOS Runtime.app/Contents/MacOS/node_daemon"
        ));
    }
    assert!(text.contains("logs/node_daemon/launchd.err.log"));
}

#[cfg(target_os = "macos")]
#[test]
fn rendered_launch_agent_is_a_valid_plist() {
    let dir = std::env::temp_dir().join(format!("nc-plist-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plist = dir.join("agent.plist");
    std::fs::write(
        &plist,
        render_macos_launch_agent(Path::new("/opt/bucky os"), &binding("/Users/alice")),
    )
    .unwrap();
    let status = Command::new("plutil")
        .arg("-lint")
        .arg(&plist)
        .status()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(status.success());
}

#[test]
fn ps_rows_keep_spaces_in_the_last_column() {
    let raw =
        "  101   501 /opt/b/bin/node-daemon/BuckyOS Runtime.app/Contents/MacOS/node_daemon\n\
                   bad line\n\
                   7 0 /sbin/launchd\n";
    let rows = parse_ps_rows(raw, 1);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, 101);
    assert_eq!(rows[0].1, vec!["501".to_string()]);
    assert_eq!(
        rows[0].2,
        "/opt/b/bin/node-daemon/BuckyOS Runtime.app/Contents/MacOS/node_daemon"
    );
    assert_eq!(parse_ps_rows("42 /bin/sh -c x\n", 0)[0].2, "/bin/sh -c x");
}

#[test]
fn launchctl_output_parsing() {
    let print = "gui/501/com.buckyos.runtime = {\n\tactive count = 1\n\tstate = running\n\tpid = 4242\n}";
    assert_eq!(parse_launchctl_pid(print), Some(4242));
    assert_eq!(parse_launchctl_pid("state = not running"), None);
    let disabled =
        "disabled services = {\n\t\"com.buckyos.runtime\" => disabled\n\t\"x\" => enabled\n}";
    assert!(parse_launchctl_disabled(disabled, "com.buckyos.runtime"));
    assert!(!parse_launchctl_disabled(disabled, "x"));
    assert!(parse_launchctl_disabled(
        "\"com.buckyos.runtime\" => true",
        "com.buckyos.runtime"
    ));
    assert!(!parse_launchctl_disabled("", "com.buckyos.runtime"));
}

#[test]
fn instance_scope_matches_only_this_users_root() {
    let scope = InstanceScope {
        uid: 501,
        roots: vec!["/opt/buckyos/".into()],
    };
    let process = |pid, uid, command: &str| ProcessInfo {
        pid,
        command: command.into(),
        args: command.into(),
        uid: Some(uid),
        executable: None,
    };
    assert!(scope.contains(&process(10, 501, "/opt/buckyos/bin/scheduler/scheduler")));
    assert!(!scope.contains(&process(11, 502, "/opt/buckyos/bin/scheduler/scheduler")));
    assert!(!scope.contains(&process(12, 501, "/opt/buckyos2/bin/scheduler/scheduler")));
    assert!(!scope.contains(&process(13, 501, "/usr/local/bin/scheduler")));
    assert!(!scope.contains(&process(
        std::process::id(),
        501,
        "/opt/buckyos/bin/node-daemon/BuckyOS Runtime.app/Contents/MacOS/node_daemon"
    )));
}

fn windows_process(pid: u32, executable: Option<&str>) -> ProcessInfo {
    let name = executable
        .and_then(|path| path.rsplit('\\').next())
        .unwrap_or("System")
        .to_string();
    ProcessInfo {
        pid,
        command: name.clone(),
        args: executable.unwrap_or(&name).to_string(),
        uid: None,
        executable: executable.map(str::to_string),
    }
}

#[test]
fn windows_processes_under_the_root_leave_out_the_app_and_this_process() {
    let processes = vec![
        windows_process(10, Some(r"C:\BuckyOS\libexec\buckyos-tool\runtime\deno.exe")),
        windows_process(11, Some(r"c:\buckyos\tools\versions\ext-core\program\soffice.bin")),
        windows_process(12, Some(r"C:\BuckyOS\BuckyOSApp\buckyosapp.exe")),
        windows_process(13, Some(r"C:\BuckyOS2\bin\node-daemon\node_daemon.exe")),
        windows_process(14, Some(r"C:\Windows\System32\wscript.exe")),
        windows_process(15, None),
        windows_process(std::process::id(), Some(r"C:\BuckyOS\bin\node-updater\node_updater.exe")),
    ];
    for root in [r"C:\BuckyOS", r"C:\BuckyOS\", "C:/BuckyOS", r"\\?\C:\BuckyOS"] {
        let pids: Vec<u32> = windows_processes_under(Path::new(root), &processes)
            .into_iter()
            .map(|p| p.pid)
            .collect();
        assert_eq!(pids, vec![10, 11], "root {root}");
    }
    assert!(windows_processes_under(Path::new(r"C:\"), &processes).is_empty());
    assert!(windows_processes_under(Path::new("C:"), &processes).is_empty());
    assert!(is_desktop_client(r"C:\BuckyOS\BuckyOSApp\BuckyOSApp.exe"));
    assert!(!is_desktop_client(r"C:\BuckyOS\bin\node-daemon\node_daemon.exe"));
}

#[test]
fn a_windows_stop_takes_in_native_apps_under_the_root() {
    let root = std::env::temp_dir().join(format!("nc-win-stop-{}", std::process::id()));
    let mut host = detect_host_control_state_at(root);
    host.platform = NodePlatform::Windows;
    host.launch_agent = None;
    host.buckyos_root = PathBuf::from(r"C:\BuckyOS");
    let processes = vec![
        windows_process(20, Some(r"C:\BuckyOS\bin\node-daemon\node_daemon.exe")),
        windows_process(21, Some(r"C:\BuckyOS\libexec\buckyos-tool\runtime\deno.exe")),
        windows_process(22, Some(r"C:\BuckyOS\BuckyOSApp\buckyosapp.exe")),
        windows_process(23, Some(r"C:\Other\deno.exe")),
    ];
    let pids: Vec<u32> = runtime_processes(&host, &processes, &[])
        .into_iter()
        .map(|p| p.pid)
        .collect();
    assert_eq!(pids, vec![20, 21]);
    host.platform = NodePlatform::Linux;
    let pids: Vec<u32> = runtime_processes(&host, &processes, &[])
        .into_iter()
        .map(|p| p.pid)
        .collect();
    assert_eq!(pids, vec![20]);
}

#[test]
fn desktop_binding_round_trips_and_drives_detection() {
    let root = std::env::temp_dir().join(format!("nc-binding-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("etc")).unwrap();
    assert!(read_desktop_binding(&root).is_none());
    let bound = DesktopRuntimeBinding {
        user: "someone-else".into(),
        uid: current_euid().wrapping_add(1),
        home: root.join("home"),
    };
    std::fs::write(
        desktop_binding_path(&root),
        serde_json::to_vec(&bound).unwrap(),
    )
    .unwrap();
    assert_eq!(read_desktop_binding(&root), Some(bound.clone()));
    let host = detect_host_control_state_at(root.clone());
    if cfg!(target_os = "macos") {
        let agent = host.launch_agent.clone().expect("bound agent");
        assert_eq!(host.model, NodeHostControlModel::ServiceManager);
        assert_eq!(agent.domain, format!("gui/{}", bound.uid));
        assert!(!agent.autostart);
        assert_eq!(
            agent.plist_path,
            root.join("local/node_daemon/com.buckyos.runtime.plist")
        );
        if current_euid() != 0 {
            assert_eq!(agent.loaded, None);
            assert!(ensure_agent_controllable(&agent).is_err());
            assert!(node_start(NodeStartRequest {
                buckyos_root: Some(root.clone()),
                stop_conflicting: false,
                ..NodeStartRequest::default()
            })
            .is_err());
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn normalize_handles_underscore_and_exe() {
    assert_eq!(normalize_name("Node_Daemon.exe"), "node-daemon");
    assert_eq!(normalize_name("control-panel"), "control-panel");
}

#[test]
fn run_plist_parses_app_service_container_names() {
    let raw = r#"{
            "version": 1,
            "updated_at": 1,
            "items": {
                "scheduler": {"item_name":"scheduler","item_kind":"kernel_service","target_state":"Running","observed_state":null,"run_state":"started","last_error":null,"updated_at":1},
                "devtest#buckyos_jarvis": {"item_name":"devtest#buckyos_jarvis","item_kind":"app_service","target_state":"Running","observed_state":null,"run_state":"started","last_error":null,"updated_at":1}
            }
        }"#;
    let parsed: RunPlistRaw = serde_json::from_str(raw).expect("parse");
    let snapshot = RunPlistSnapshot {
        path: PathBuf::from("/tmp/test"),
        items: parsed
            .items
            .into_values()
            .map(|i| RunPlistEntry {
                name: i.item_name,
                kind: i.item_kind,
                run_state: i.run_state,
            })
            .collect(),
    };
    assert_eq!(snapshot.kernel_service_aliases(), vec!["scheduler"]);
    assert_eq!(
        snapshot.app_service_container_names(),
        vec!["devtest-buckyos_jarvis"]
    );
}

#[test]
fn extract_pid_from_log_name_works() {
    assert_eq!(
        extract_pid_from_log_name("scheduler_12345.log").as_deref(),
        Some("12345")
    );
    assert_eq!(
        extract_pid_from_log_name("node-daemon-998.log").as_deref(),
        Some("998")
    );
    assert!(extract_pid_from_log_name("scheduler.log").is_none());
}

#[test]
fn pick_start_model_refuse_when_unknown() {
    let err = pick_start_model(
        &NodeHostControlPolicy::RefuseIfUnknown,
        NodeHostControlModel::Unknown,
    );
    assert!(err.is_err());
}
