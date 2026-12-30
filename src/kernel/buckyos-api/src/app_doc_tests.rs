use super::*;
use serde_json::json;

fn pinned_package(pkg_id: &str) -> SubPkgDesc {
    SubPkgDesc::new(pkg_id)
        .package_meta_object_id(ObjId::new_by_raw("pkg".to_string(), vec![1; 32]))
}

#[test]
fn required_endpoint_does_not_imply_exposure() {
    let endpoint = ServiceEndpointInfo {
        protocol: ServiceProtocol::Tcp,
        inner_port: 445,
        required: true,
        description: HashMap::new(),
        expose: None,
    };

    let value = serde_json::to_value(&endpoint).unwrap();
    assert!(value.get("description").is_none());
    let decoded: ServiceEndpointInfo = serde_json::from_value(value).unwrap();
    assert!(decoded.required);
    assert!(decoded.expose.is_none());
}

#[test]
fn appdoc_v1_golden_fixture_and_signature_are_stable() {
    let source = include_str!("../testdata/appdoc-v1.json");
    let expected_jcs = include_str!("../testdata/appdoc-v1.jcs").trim_end();
    let expected_id = include_str!("../testdata/appdoc-v1.object-id").trim();
    let jwt = include_str!("../testdata/appdoc-v1.jwt").trim();
    let signing_key = include_str!("../testdata/appdoc-v1.signing-key.pem");
    let verifying_key = include_str!("../testdata/appdoc-v1.verifying-key").trim();

    let app_doc: AppDoc = serde_json::from_str(source).unwrap();
    let (object_id, canonical) = app_doc.gen_obj_id();
    assert_eq!(canonical, expected_jcs);
    assert_eq!(object_id.to_string(), expected_id);

    let (claims, signature) = crate::pikg::verify_app_doc_jwt(jwt).unwrap();
    assert_eq!(signature.signer_did, app_doc.controller.to_string());
    assert_eq!(signature.public_key, verifying_key);
    let signed: AppDoc = serde_json::from_value(claims).unwrap();
    assert_eq!(signed.gen_obj_id().0, object_id);

    let value: serde_json::Value = serde_json::from_str(source).unwrap();
    let resigned =
        crate::pikg::sign_app_doc_jwt(&value, &signature.signer_did, signing_key).unwrap();
    assert_eq!(resigned, jwt);

    let mut parts: Vec<String> = jwt.split('.').map(str::to_string).collect();
    let first = if parts[2].starts_with('A') { "B" } else { "A" };
    parts[2].replace_range(..1, first);
    assert!(crate::pikg::verify_app_doc_jwt(&parts.join(".")).is_err());
}

#[test]
fn rootfs_appdoc_fixture_follows_v1_schema() {
    let source =
        include_str!("../../../rootfs/local/did_docs/filebrowser.buckyos.bns.did.doc.json");
    let app_doc: AppDoc = serde_json::from_str(source).unwrap();
    app_doc.validate().unwrap();
}

#[test]
fn appdoc_v1_accepts_base_content_metadata_and_rejects_package_meta_fields() {
    let source = include_str!("../testdata/appdoc-v1.json");
    let value: serde_json::Value = serde_json::from_str(source).unwrap();

    let mut missing = value.clone();
    missing.as_object_mut().unwrap().remove("controller");
    assert!(serde_json::from_value::<AppDoc>(missing).is_err());

    let mut unknown = value.clone();
    unknown["unexpected"] = json!(true);
    assert!(serde_json::from_value::<AppDoc>(unknown).is_err());

    let mut content = value.clone();
    content["name"] = json!("portable-app-release");
    content["copyright"] = json!("Copyright 2026 Example");
    content["tags"] = json!(["productivity", "web"]);
    content["categories"] = json!(["web"]);
    content["base_on"] = json!(ObjId::new_by_raw("appdoc".to_string(), vec![7; 32]));
    content["directory"] = json!({"catalog": {}});
    content["references"] = json!({"homepage": {}});
    let content_doc: AppDoc = serde_json::from_value(content.clone()).unwrap();
    content_doc.validate().unwrap();
    assert_eq!(content_doc.name, "portable-app-release");
    assert_eq!(content_doc.tags, vec!["productivity", "web"]);
    assert_eq!(serde_json::to_value(&content_doc).unwrap(), content);
    let plain_doc: AppDoc = serde_json::from_value(value.clone()).unwrap();
    assert_ne!(content_doc.gen_obj_id().0, plain_doc.gen_obj_id().0);

    let mut package_meta = value.clone();
    package_meta["deps"] = json!({});
    package_meta["size"] = json!(0);
    package_meta["content"] = json!("");
    assert!(serde_json::from_value::<AppDoc>(package_meta).is_err());

    let app_doc: AppDoc = serde_json::from_value(value).unwrap();
    let (object_id, _) = app_doc.gen_obj_id();
    assert!(app_doc
        .validate_resolved_identity(
            &DID::from_str("did:web:other.example").unwrap(),
            &object_id,
        )
        .is_err());
    assert!(app_doc
        .validate_resolved_identity(
            app_doc.app_did(),
            &ObjId::new_by_raw("appdoc".to_string(), vec![9; 32]),
        )
        .is_err());
}

#[test]
fn app_doc_window_declaration_round_trips_and_is_checked() {
    let owner = DID::from_str("did:web:example.com").unwrap();
    let builder = || {
        AppDoc::builder(
            AppType::Web,
            "demo-window",
            "0.1.0",
            "did:web:example.com",
            &owner,
        )
        .show_name("Demo Window")
        .web_pkg(pinned_package(
            "all.web.demo-window.example.com.bns.did#0.1.0",
        ))
    };
    let plain = builder().build().unwrap();
    assert!(plain.window.is_none());
    let plain_json = serde_json::to_value(&plain).unwrap();
    assert!(plain_json.get("window").is_none());

    let declared = json!({
        "instance": "multi", "default_mode": "maximized",
        "width": 960, "height": 640, "min_width": 420, "min_height": 280,
        "resizable": false, "allow_minimize": true, "allow_maximize": false,
        "mobile_header": "standard",
        "mobile_browser_open": "desktop",
    });
    let mut body = plain_json.clone();
    body["window"] = declared.clone();
    let doc: AppDoc = serde_json::from_value(body.clone()).unwrap();
    doc.validate().unwrap();
    assert_eq!(doc.window.as_ref().unwrap().instance, Some(AppWindowInstance::Multi));
    assert_eq!(doc.window.as_ref().unwrap().mobile_browser_open, Some(AppMobileBrowserOpen::Desktop));
    assert_eq!(serde_json::to_value(&doc).unwrap(), body);
    assert_ne!(doc.gen_obj_id().0, plain.gen_obj_id().0);
    body["window"]["mobile_browser_open"] = json!("tab");
    let tab: AppDoc = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(tab.window.as_ref().unwrap().mobile_browser_open, Some(AppMobileBrowserOpen::Tab));
    assert_eq!(serde_json::to_value(&tab).unwrap(), body);
    assert_ne!(tab.gen_obj_id().0, doc.gen_obj_id().0);

    // what is absent stays absent: the ObjectId is the one of the published body
    let mut partial = plain_json.clone();
    partial["window"] = json!({ "width": 960 });
    let doc: AppDoc = serde_json::from_value(partial.clone()).unwrap();
    assert_eq!(serde_json::to_value(&doc).unwrap(), partial);

    for bad in [
        json!({ "instance": "many" }),
        json!({ "default_mode": "fullscreen" }),
        json!({ "mobile_header": "none" }),
        json!({ "mobile_header": "compact" }),
        json!({ "mobile_browser_open": "windowed" }),
        json!({ "width": "960" }),
        json!({ "opacity": 1 }),
    ] {
        let mut body = plain_json.clone();
        body["window"] = bad.clone();
        assert!(serde_json::from_value::<AppDoc>(body).is_err(), "{bad}");
    }
    for bad in [
        AppWindowDeclaration {
            browser_open_modes: Some(vec![AppBrowserOpen::Tab]),
            desktop_browser_open: Some(AppBrowserOpen::Desktop),
            ..Default::default()
        },
        AppWindowDeclaration { width: Some(0), ..Default::default() },
        AppWindowDeclaration { height: Some(APP_WINDOW_MAX_SIZE + 1), ..Default::default() },
        AppWindowDeclaration { width: Some(400), min_width: Some(500), ..Default::default() },
        AppWindowDeclaration { height: Some(200), min_height: Some(300), ..Default::default() },
    ] {
        assert!(builder().window(bad.clone()).build().is_err(), "{bad:?}");
    }
    let built = builder()
        .window(AppWindowDeclaration { width: Some(400), min_width: Some(400), ..Default::default() })
        .build()
        .unwrap();
    assert_eq!(built.window.unwrap().min_width, Some(400));
}

#[test]
fn browser_open_declarations_preserve_the_published_body_and_object_id() {
    let mut body: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/appdoc-v1.json")).unwrap();
    for window in [
        json!({ "mobile_browser_open": "desktop" }),
        json!({ "desktop_browser_open": "tab" }),
        json!({ "browser_open_modes": ["desktop"] }),
        json!({ "browser_open_modes": ["tab"] }),
        json!({ "browser_open_modes": ["desktop", "tab"], "mobile_browser_open": "tab" }),
        json!({
            "browser_open_modes": ["tab", "desktop"],
            "desktop_browser_open": "desktop",
            "mobile_browser_open": "tab"
        }),
    ] {
        body["window"] = window;
        let doc: AppDoc = serde_json::from_value(body.clone()).unwrap();
        doc.validate().unwrap();
        assert_eq!(serde_json::to_value(&doc).unwrap(), body);
        assert_eq!(
            doc.gen_obj_id().0,
            ndn_lib::build_named_object_by_json(OBJ_TYPE_APP_DOC, &body).0
        );
    }
}

#[test]
fn app_doc_rejects_invalid_browser_open_declarations() {
    let mut body: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/appdoc-v1.json")).unwrap();
    for window in [
        json!({ "browser_open_modes": null }),
        json!({ "browser_open_modes": "tab" }),
        json!({ "browser_open_modes": [] }),
        json!({ "browser_open_modes": ["tab", "tab"] }),
        json!({ "browser_open_modes": ["desktop", "tab", "desktop"] }),
        json!({ "browser_open_modes": ["iframe"] }),
        json!({ "browser_open_modes": [{"desktop": null}] }),
        json!({ "desktop_browser_open": "windowed" }),
        json!({ "desktop_browser_open": null }),
        json!({ "mobile_browser_open": null }),
        json!({ "browser_open_modes": ["tab"], "desktop_browser_open": "desktop" }),
        json!({ "browser_open_modes": ["desktop"], "mobile_browser_open": "tab" }),
    ] {
        body["window"] = window;
        assert!(
            serde_json::from_value::<AppDoc>(body.clone()).is_err(),
            "{}",
            body["window"]
        );
    }
}

#[test]
fn test_app_doc_builder_web_enforces_static_and_preserves_permissions() {
    let owner = DID::from_str("did:web:example.com").unwrap();
    let doc = AppDoc::builder(
        AppType::Web,
        "demo-web",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .show_name("Demo Web")
    .description("en", "Demo Web Description")
    .description("zh", "演示网页应用描述")
    .web_pkg(pinned_package("all.web.demo-web.example.com.bns.did#0.1.0"))
    .add_permission(PermissionItem {
        scope_path: "fs.data".to_string(),
        required: true,
        actions: vec!["read".to_string()],
        exp: None,
    })
    .build()
    .unwrap();

    println!(
        "built web app_doc:\n{}",
        serde_json::to_string_pretty(&doc).unwrap()
    );

    assert_eq!(doc.selector_type, SelectorType::Static);
    assert_eq!(doc.permissions.len(), 1);
    assert_eq!(doc.name, "demo-web");
    assert_eq!(doc.categories, vec!["web"]);

    let sys_testdoc = r#"
{
  "did": "did:bns:buckyos_systest.buckyos.ai",
    "doc_type": "app",
    "name": "buckyos_systest",
    "version": "0.5.1",
    "meta": {
      "detail": "BuckyOS System Test App"
    },
    "create_time": 1743008063,
    "last_update_time": 1743008063,
    "exp": 1837616063,
    "tag": "latest",
    "author": "did:web:buckyos.ai",
    "owner": "did:web:buckyos.ai",
    "show_name": "BuckyOS System Test",
    "selector_type": "static",
    "service_config_tips": {
    },
    "pkg_list": {
      "web": {
        "pkg_id": "nightly-linux-amd64.buckyos_systest#0.5.1"
      }
    }
  }     
"#;
    assert!(serde_json::from_str::<AppDoc>(sys_testdoc).is_err());
}

#[test]
fn test_app_doc_builder_service_minimal_ok_and_rejects_docker_web() {
    let owner = DID::from_str("did:web:example.com").unwrap();

    // A service must carry executable content, but no docker or web package.
    let doc = AppDoc::builder(
        AppType::Service,
        "demo-service",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .show_name("Demo Service")
    .sdk_version("0.5.1")
    .script_pkg(pinned_package(
        "all.script.demo-service.example.com.bns.did#0.1.0",
    ))
    .build()
    .unwrap();
    println!(
        "built service app_doc:\n{}",
        serde_json::to_string_pretty(&doc).unwrap()
    );
    assert_eq!(doc.get_app_type(), AppType::Service);
    assert_eq!(doc.sdk_version.as_deref(), Some("0.5.1"));

    // Service must reject docker image.
    let err = AppDoc::builder(
        AppType::Service,
        "demo-service-bad",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .amd64_docker_image(SubPkgDesc::new("demo_service_bad-img#0.1.0"))
    .build()
    .err()
    .unwrap();
    assert!(
        format!("{:?}", err).contains("must not include docker images"),
        "unexpected error: {:?}",
        err
    );

    // Service must reject web package.
    let err = AppDoc::builder(
        AppType::Service,
        "demo-service-bad2",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .web_pkg(SubPkgDesc::new("demo_service_bad2-web#0.1.0"))
    .build()
    .err()
    .unwrap();
    assert!(
        format!("{:?}", err).contains("must not include `pkg_list.web`"),
        "unexpected error: {:?}",
        err
    );
}

#[test]
fn test_app_doc_builder_appservice_requires_runtime_and_sets_default_permissions() {
    let owner = DID::from_str("did:web:example.com").unwrap();

    // AppService must require a runnable package.
    let err = AppDoc::builder(
        AppType::AppService,
        "demo-dapp-bad",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .build()
    .err()
    .unwrap();
    assert!(
        format!("{:?}", err).contains("must include a runtime package"),
        "unexpected error: {:?}",
        err
    );

    // AppService should build with docker and auto-fill default permissions when not provided.
    let doc = AppDoc::builder(
        AppType::AppService,
        "demo-dapp",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .amd64_docker_image(
        pinned_package("nightly-linux-amd64.image.demo-dapp.example.com.bns.did#0.1.0")
            .docker_image_name("buckyos/demo_dapp:0.1.0"),
    )
    .build()
    .unwrap();

    println!(
        "built appservice app_doc:\n{}",
        serde_json::to_string_pretty(&doc).unwrap()
    );
    assert_eq!(doc.get_app_type(), AppType::AppService);

    let scopes: Vec<&str> = doc
        .permissions
        .iter()
        .map(|p| p.scope_path.as_str())
        .collect();
    assert!(
        scopes.contains(&"fs.data"),
        "permissions: {:?}",
        doc.permissions
    );
    assert!(
        scopes.contains(&"fs.cache"),
        "permissions: {:?}",
        doc.permissions
    );
    assert!(
        scopes.contains(&"fs.library"),
        "permissions: {:?}",
        doc.permissions
    );

    let script_doc = AppDoc::builder(
        AppType::AppService,
        "demo-script-dapp",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .script_pkg(pinned_package(
        "all.script.demo-script-dapp.example.com.bns.did#0.1.0",
    ))
    .build()
    .unwrap();
    assert!(script_doc.pkg_list.script.is_some());
    assert!(script_doc
        .pkg_list
        .iter()
        .iter()
        .any(|(key, _)| key == "script"));
    assert_eq!(script_doc.get_app_type(), AppType::AppService);
}

#[test]
fn test_app_doc_builder_web_requires_web_pkg() {
    let owner = DID::from_str("did:web:example.com").unwrap();
    let err = AppDoc::builder(
        AppType::Web,
        "demo-web-bad",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .build()
    .err()
    .unwrap();
    assert!(
        format!("{:?}", err).contains("Web app must include `pkg_list.web`"),
        "unexpected error: {:?}",
        err
    );
}

#[test]
fn test_subpkg_list_get_and_iter_cover_all_known_keys() {
    let mut pkg_list = SubPkgList {
        amd64_docker_image: Some(SubPkgDesc::new("demo-img-amd64#0.1.0")),
        aarch64_docker_image: Some(SubPkgDesc::new("demo-img-aarch64#0.1.0")),
        amd64_linux_app: Some(SubPkgDesc::new("demo-linux-amd64#0.1.0")),
        aarch64_linux_app: Some(SubPkgDesc::new("demo-linux-aarch64#0.1.0")),
        amd64_win_app: Some(SubPkgDesc::new("demo-win-amd64#0.1.0")),
        aarch64_win_app: Some(SubPkgDesc::new("demo-win-aarch64#0.1.0")),
        aarch64_apple_app: Some(SubPkgDesc::new("demo-mac-aarch64#0.1.0")),
        amd64_apple_app: Some(SubPkgDesc::new("demo-mac-amd64#0.1.0")),
        web: Some(SubPkgDesc::new("demo-web#0.1.0")),
        agent: Some(SubPkgDesc::new("demo-agent#0.1.0")),
        agent_skills: Some(SubPkgDesc::new("demo-agent-skills#0.1.0")),
        ..Default::default()
    };
    pkg_list
        .others
        .insert("custom".to_string(), SubPkgDesc::new("demo-custom#0.1.0"));

    assert_eq!(
        pkg_list
            .get("amd64_linux_app")
            .map(|pkg| pkg.pkg_id.as_str()),
        Some("demo-linux-amd64#0.1.0")
    );
    assert_eq!(
        pkg_list
            .get("aarch64_win_app")
            .map(|pkg| pkg.pkg_id.as_str()),
        Some("demo-win-aarch64#0.1.0")
    );
    assert_eq!(
        pkg_list
            .get("amd64_apple_app")
            .map(|pkg| pkg.pkg_id.as_str()),
        Some("demo-mac-amd64#0.1.0")
    );
    assert_eq!(
        pkg_list.get("agent").map(|pkg| pkg.pkg_id.as_str()),
        Some("demo-agent#0.1.0")
    );
    assert_eq!(
        pkg_list.get("agent_skills").map(|pkg| pkg.pkg_id.as_str()),
        Some("demo-agent-skills#0.1.0")
    );

    let keys: Vec<String> = pkg_list.iter().into_iter().map(|(key, _)| key).collect();
    assert!(keys.iter().any(|key| key == "amd64_linux_app"));
    assert!(keys.iter().any(|key| key == "aarch64_win_app"));
    assert!(keys.iter().any(|key| key == "amd64_apple_app"));
    assert!(keys.iter().any(|key| key == "agent"));
    assert!(keys.iter().any(|key| key == "agent_skills"));
    assert!(keys.iter().any(|key| key == "custom"));
}

#[test]
fn ext_tools_packages_carry_one_payload_per_platform_and_nothing_else() {
    let owner = DID::from_str("did:bns:tester").unwrap();
    let linux = crate::ext_tools_platform("linux-x86_64").unwrap();
    let mac = crate::ext_tools_platform("darwin-arm64").unwrap();
    let desc = |key: &str| {
        SubPkgDesc::new(format!("{key}.ext-core.tester.bns.did#1.0.0"))
            .package_meta_object_id(ObjId::new_by_raw("pkg".to_string(), vec![7; 32]))
    };
    let builder = || AppDoc::builder(AppType::ExtTools, "ext-core", "1.0.0", "tester", &owner);
    let doc = builder()
        .ext_tools_pkg(linux, desc(linux.key))
        .ext_tools_pkg(mac, desc(mac.key))
        .build()
        .unwrap();
    assert_eq!(doc.get_app_type(), AppType::ExtTools);
    assert_eq!(AppType::try_from("ext_tools"), Ok(AppType::ExtTools));
    assert_eq!(AppType::ExtTools.to_string(), "ext_tools");
    let value = serde_json::to_value(&doc).unwrap();
    assert_eq!(value["app_type"], "ext_tools");
    let back: AppDoc = serde_json::from_value(value).unwrap();
    assert_eq!(
        SubPkgList::effective_selector(mac.key, back.pkg_list.get(mac.key).unwrap()).unwrap(),
        PackageSelector::for_platform("macos", "aarch64")
    );

    assert!(builder().build().is_err(), "no payload");
    assert!(builder().ext_tools_pkg(linux, desc(linux.key)).web_pkg(desc("web")).build().is_err());
    assert!(builder().ext_tools_pkg(linux, desc(linux.key)).other_pkg("custom", desc("custom")).build().is_err());
    assert!(builder().other_pkg("ext_tools_windows_aarch64", desc("x")).build().is_err(), "not a platform");
    assert!(
        AppDoc::builder(AppType::Web, "demo", "1.0.0", "tester", &owner)
            .web_pkg(desc("web"))
            .ext_tools_pkg(linux, desc(linux.key))
            .build()
            .is_err()
    );
}

#[test]
fn test_app_doc_identity_is_required_and_validated() {
    // 缺 did 必须拒绝；旧 id 字段不再兼容。
    let missing_did = json!({
        "id": "did:bns:demo.tester",
        "doc_type": "app",
        "name": "demo",
        "version": "0.1.0",
        "owner": "did:bns:tester",
        "create_time": 1743008063u64,
        "last_update_time": 1743008063u64,
        "show_name": "Demo",
        "selector_type": "single",
        "pkg_list": {}
    });
    assert!(serde_json::from_value::<AppDoc>(missing_did).is_err());

    // 缺 doc_type 必须拒绝。
    let missing_doc_type = json!({
        "did": "did:bns:demo.tester",
        "name": "demo",
        "version": "0.1.0",
        "owner": "did:bns:tester",
        "create_time": 1743008063u64,
        "last_update_time": 1743008063u64,
        "show_name": "Demo",
        "selector_type": "single",
        "pkg_list": {}
    });
    assert!(serde_json::from_value::<AppDoc>(missing_doc_type).is_err());

    // doc_type 不是 app 必须拒绝。
    let wrong_doc_type = json!({
        "did": "did:bns:demo.tester",
        "doc_type": "zone",
        "name": "demo",
        "version": "0.1.0",
        "owner": "did:bns:tester",
        "create_time": 1743008063u64,
        "last_update_time": 1743008063u64,
        "show_name": "Demo",
        "selector_type": "single",
        "pkg_list": {}
    });
    assert!(serde_json::from_value::<AppDoc>(wrong_doc_type).is_err());
}

#[test]
fn test_app_doc_builder_derives_frozen_bns_app_did() {
    let owner = DID::from_str("did:bns:tester").unwrap();
    let doc = AppDoc::builder(AppType::Web, "demo-web", "0.1.0", "tester", &owner)
        .web_pkg(pinned_package("all.web.demo-web.tester.bns.did#0.1.0"))
        .build()
        .unwrap();
    assert_eq!(doc.app_did(), &DID::new("bns", "demo-web.tester"));
    assert_eq!(doc.doc_type.to_string(), "app");

    // 显式 app_did 覆盖派生规则。
    let explicit = DID::from_str("did:bns:custom-app-name").unwrap();
    let doc = AppDoc::builder(AppType::Web, "demo-web", "0.1.0", "tester", &owner)
        .app_did(explicit.clone())
        .web_pkg(pinned_package("all.web.custom-app-name.bns.did#0.1.0"))
        .build()
        .unwrap();
    assert_eq!(doc.app_did(), &explicit);
}

#[test]
fn test_app_doc_obj_id_uses_appdoc_type_and_version_fields_stay_separate() {
    let owner = DID::from_str("did:bns:tester").unwrap();
    let doc = AppDoc::builder(AppType::Web, "demo-web", "0.1.0", "tester", &owner)
        .web_pkg(pinned_package("all.web.demo-web.tester.bns.did#0.1.0"))
        .build()
        .unwrap();

    let (obj_id, canonical) = doc.gen_obj_id();
    assert_eq!(obj_id.obj_type, OBJ_TYPE_APP_DOC);
    // canonical body 内只有语义版本字段 version；document_version 是 resolver
    // metadata 的字段，绝不能出现在 App Document body 里。
    let value: serde_json::Value = serde_json::from_str(&canonical).unwrap();
    assert_eq!(value.get("version").and_then(|v| v.as_str()), Some("0.1.0"));
    assert!(value.get("document_version").is_none());
    assert_eq!(value.get("doc_type").and_then(|v| v.as_str()), Some("app"));
    assert_eq!(
        value.get("did").and_then(|v| v.as_str()),
        Some("did:bns:demo-web.tester")
    );
    assert!(value.get("id").is_none());
}

#[test]
fn test_effective_selector_derivation_and_explicit_override() {
    // 已知 key 派生。
    let desc = SubPkgDesc::new("demo-img#0.1.0");
    let selector =
        SubPkgList::effective_selector("aarch64_docker_image", &desc).expect("derived");
    assert!(selector.matches_platform("linux", "arm64"));
    assert!(!selector.matches_platform("linux", "amd64"));

    // 平台无关 key 匹配一切。
    let web_selector = SubPkgList::effective_selector("web", &desc).expect("web derived");
    assert!(web_selector.matches_platform("windows", "x86_64"));

    // 未知 key 无显式 selector 不参与选择。
    assert!(SubPkgList::effective_selector("my_model", &desc).is_none());

    // 显式 selector 覆盖派生表。
    let mut desc = SubPkgDesc::new("demo-img#0.1.0");
    desc.selector = Some(PackageSelector::for_platform("windows", "amd64"));
    let selector = SubPkgList::effective_selector("aarch64_docker_image", &desc).unwrap();
    assert!(selector.matches_platform("windows", "x86_64"));
    assert!(!selector.matches_platform("linux", "aarch64"));

    // required 缺省为 true。
    assert!(desc.is_required());
    desc.required = Some(false);
    assert!(!desc.is_required());
}

#[test]
fn test_app_doc_builder_agent_requires_agent_pkg() {
    let owner = DID::from_str("did:web:example.com").unwrap();
    let err = AppDoc::builder(
        AppType::Agent,
        "demo-agent-bad",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .build()
    .err()
    .unwrap();
    assert!(
        format!("{:?}", err).contains("Agent app must include `pkg_list.agent`"),
        "unexpected error: {:?}",
        err
    );
}

#[test]
fn test_app_doc_builder_agent_builds_with_agent_packages() {
    let owner = DID::from_str("did:web:example.com").unwrap();
    let doc = AppDoc::builder(
        AppType::Agent,
        "demo-agent",
        "0.1.0",
        "did:web:example.com",
        &owner,
    )
    .agent_pkg(pinned_package(
        "all.agent.demo-agent.example.com.bns.did#0.1.0",
    ))
    .agent_skills_pkg(pinned_package(
        "all.skills.demo-agent.example.com.bns.did#0.1.0",
    ))
    .build()
    .unwrap();

    assert_eq!(doc.get_app_type(), AppType::Agent);
    assert_eq!(
        doc.pkg_list.agent.as_ref().map(|pkg| pkg.pkg_id.as_str()),
        Some("all.agent.demo-agent.example.com.bns.did#0.1.0")
    );
    assert_eq!(
        doc.pkg_list
            .agent_skills
            .as_ref()
            .map(|pkg| pkg.pkg_id.as_str()),
        Some("all.skills.demo-agent.example.com.bns.did#0.1.0")
    );
}

#[test]
fn app_doc_rdb_declaration_keeps_its_published_body() {
    let owner = DID::from_str("did:web:example.com").unwrap();
    let plain = AppDoc::builder(AppType::Web, "demo-rdb", "0.1.0", "did:web:example.com", &owner)
        .web_pkg(pinned_package("all.web.demo-rdb.example.com.bns.did#0.1.0"))
        .build()
        .unwrap();
    for declared in [
        json!({ "backend": "sqlite" }),
        json!({
            "backend": "sqlite", "version": 1, "partitions": ["user_data"],
            "schema": { "sqlite": "CREATE TABLE claims (game_id TEXT NOT NULL)" },
        }),
        json!({ "backend": "sqlite", "version": 2, "partitions": ["cache"], "schema": {}, "connection": "" }),
    ] {
        let mut body = serde_json::to_value(&plain).unwrap();
        body["service_config_tips"]["rdb_instances"] = json!({ "games": declared });
        let doc: AppDoc = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(serde_json::to_value(&doc).unwrap(), body);
        assert_eq!(
            doc.gen_obj_id().0,
            ndn_lib::build_named_object_by_json(OBJ_TYPE_APP_DOC, &body).0
        );
    }
}
