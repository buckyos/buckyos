use super::*;

fn pools(gpu: &[(&str, u64)], mem: u64) -> Vec<PoolCap> {
    let mut out: Vec<PoolCap> =
        gpu.iter().map(|(n, c)| PoolCap { name: n.to_string(), kind: PoolKind::Gpu, capacity_mb: *c }).collect();
    out.push(PoolCap { name: POOL_MEM.to_string(), kind: PoolKind::Mem, capacity_mb: mem });
    out
}

fn app(id: &str, pool: &str, mb: u64, running: bool, wants: bool, at: u64) -> LedgerApp {
    LedgerApp {
        app_id: id.to_string(),
        reservations: vec![PoolReservation { pool: pool.to_string(), mb }],
        running,
        wants_running: wants,
        requested_at: at,
    }
}

#[test]
fn a_running_model_is_not_suspended_for_a_newcomer() {
    let p = pools(&[("gpu0", 10_000)], 4_000);
    let apps = vec![app("a", "gpu0", 8_000, true, true, 1), app("b", "gpu0", 8_000, false, true, 2)];
    assert!(plan_activations(&p, &apps).is_empty());
}

#[test]
fn releasing_a_frees_the_pool_for_b() {
    let p = pools(&[("gpu0", 10_000)], 4_000);
    let apps = vec![app("a", "gpu0", 8_000, true, false, 1), app("b", "gpu0", 8_000, false, true, 2)];
    assert_eq!(plan_activations(&p, &apps), vec!["b".to_string()]);
}

#[test]
fn waiting_requests_are_first_come_first_served() {
    let p = pools(&[("gpu0", 10_000)], 4_000);
    let apps = vec![
        app("a", "gpu0", 6_000, true, true, 1),
        app("b", "gpu0", 6_000, false, true, 2),
        app("c", "gpu0", 3_000, false, true, 3),
    ];
    assert!(plan_activations(&p, &apps).is_empty(), "c fits but must not pass b");
    let apps = vec![app("b", "gpu0", 6_000, false, true, 2), app("c", "gpu0", 3_000, false, true, 3)];
    assert_eq!(plan_activations(&p, &apps), vec!["b".to_string(), "c".to_string()]);
}

#[test]
fn unrelated_pools_do_not_block_each_other() {
    let p = pools(&[("gpu0", 10_000), ("gpu1", 10_000)], 4_000);
    let apps = vec![
        app("a", "gpu0", 8_000, true, true, 1),
        app("b", "gpu0", 8_000, false, true, 2),
        app("c", "gpu1", 8_000, false, true, 3),
    ];
    assert_eq!(plan_activations(&p, &apps), vec!["c".to_string()]);
}

#[test]
fn auto_prefers_full_gpu_then_partial_then_cpu() {
    let p = pools(&[("gpu0", 10_000)], 20_000);
    assert_eq!(place_on_node(&p, 9_000, 0, DEVICE_AUTO).unwrap().tier, PlacementTier::Gpu);
    let partial = place_on_node(&p, 15_000, 0, DEVICE_AUTO).unwrap();
    assert_eq!(partial.tier, PlacementTier::Partial);
    assert_eq!(
        partial.reservations,
        vec![
            PoolReservation { pool: "gpu0".into(), mb: 10_000 },
            PoolReservation { pool: POOL_MEM.into(), mb: 5_000 }
        ]
    );
    assert!(place_on_node(&p, 40_000, 0, DEVICE_AUTO).is_none());
    assert_eq!(place_on_node(&p, 9_000, 0, POOL_MEM).unwrap().tier, PlacementTier::Cpu);
    assert_eq!(fit_class(&p, 15_000, DEVICE_AUTO), FitClass::Partial);
    assert_eq!(fit_class(&p, 40_000, DEVICE_AUTO), FitClass::NoFit);
}

#[test]
fn unified_memory_nodes_only_book_system_memory() {
    let p = pools(&[], 24_000);
    let placed = place_on_node(&p, 9_000, 0, DEVICE_AUTO).unwrap();
    assert_eq!(placed.tier, PlacementTier::Cpu);
    assert_eq!(placed.reservations, vec![PoolReservation { pool: POOL_MEM.into(), mb: 9_000 }]);
    assert_eq!(fit_class(&p, 9_000, DEVICE_AUTO), FitClass::Cpu);
}

#[test]
fn a_unified_gpu_runs_what_is_booked_in_system_memory() {
    let gpu = |vendor, vram_mb: Option<u64>, usable_mb: Option<u64>| ModelDevice {
        id: "gpu0".into(),
        vendor,
        name: "gpu".into(),
        vram_mb,
        unified: vram_mb.is_none(),
        usable_mb,
        driver_version: None,
    };
    let status = |devices: Vec<ModelDevice>, backends: &[&str]| {
        let mut status = node_status(
            "windows-x86_64",
            None,
            vec![make_pool(POOL_MEM, PoolKind::Mem, 31352, None, None)],
            &[(ENGINE_LLAMA_CPP, backends.iter().map(|b| backend(b, true, 0)).collect())],
        );
        status.devices = devices;
        status
    };
    let radeon = gpu(GpuVendor::Amd, None, Some(16700));
    let vulkan = status(vec![radeon.clone()], &[BACKEND_VULKAN, BACKEND_CPU]);
    assert_eq!(node_fit(&vulkan, Some(ENGINE_LLAMA_CPP), 7101), FitClass::Unified);
    assert_eq!(node_fit(&vulkan, None, 7101), FitClass::Unified);
    assert_eq!(node_fit(&vulkan, Some(ENGINE_MLX), 7101), FitClass::Cpu);
    assert_eq!(node_fit(&vulkan, None, 20_000), FitClass::Partial, "more than the GPU may use");
    assert_eq!(node_fit(&vulkan, None, 30_000), FitClass::NoFit);
    assert_eq!(node_fit(&status(vec![radeon.clone()], &[BACKEND_CPU]), None, 7101), FitClass::Cpu);
    assert_eq!(node_fit(&status(Vec::new(), &[BACKEND_CPU]), None, 7101), FitClass::Cpu);
    let beside_a_card = status(vec![radeon, gpu(GpuVendor::Amd, Some(512), None)], &[BACKEND_VULKAN, BACKEND_CPU]);
    assert_eq!(node_fit(&beside_a_card, None, 7101), FitClass::Cpu);
    assert_eq!(node_fit(&status(vec![gpu(GpuVendor::Apple, None, None)], &[BACKEND_METAL]), None, 20_000), FitClass::Unified);
}

#[test]
fn an_allocation_is_redone_when_need_or_capacity_changes() {
    let p = pools(&[("gpu0", 10_000)], 20_000);
    let placed = place_on_node(&p, 9_000, 0, DEVICE_AUTO).unwrap();
    let alloc = ModelInstanceAlloc::from_placement(&placed, 9_000, 0, DEVICE_AUTO);
    assert!(alloc_still_valid(&p, &alloc, 9_000, 0, DEVICE_AUTO));
    assert!(!alloc_still_valid(&p, &alloc, 11_000, 0, DEVICE_AUTO));
    assert!(!alloc_still_valid(&pools(&[("gpu0", 8_000)], 20_000), &alloc, 9_000, 0, DEVICE_AUTO));
    assert!(!alloc_still_valid(&p, &alloc, 9_000, 0, POOL_MEM));
}

/// K5: a GPU model's reading is its resident memory plus what it holds on the card. The part that stays in system
/// memory is booked there, so a model read a little over the card (800 + 11100 on 11776) stays `gpu`.
#[test]
fn a_gpu_model_books_its_host_part_in_memory() {
    let p = pools(&[("gpu0", 11_776)], 16_000);
    let placed = place_on_node(&p, 11_900, 800, DEVICE_AUTO).unwrap();
    assert_eq!(placed.tier, PlacementTier::Gpu);
    assert_eq!(
        placed.reservations,
        vec![PoolReservation { pool: "gpu0".into(), mb: 11_100 }, PoolReservation { pool: POOL_MEM.into(), mb: 800 }]
    );
    assert_eq!(place_on_node(&p, 11_900, 0, DEVICE_AUTO).unwrap().tier, PlacementTier::Partial);
    assert_eq!(place_on_node(&p, 11_900, 800, "gpu0").unwrap().reservations, placed.reservations);
    assert_eq!(place_on_node(&p, 11_900, 800, POOL_MEM).unwrap().reservations, vec![PoolReservation { pool: POOL_MEM.into(), mb: 11_900 }]);
    assert!(place_on_node(&pools(&[("gpu0", 11_776)], 500), 11_900, 800, DEVICE_AUTO).is_none(), "the host part fits no memory");
    let partial = place_on_node(&p, 14_000, 800, DEVICE_AUTO).unwrap();
    assert_eq!(
        (partial.tier, partial.reservations),
        (PlacementTier::Partial, vec![PoolReservation { pool: "gpu0".into(), mb: 11_776 }, PoolReservation { pool: POOL_MEM.into(), mb: 2_224 }])
    );
    let small_first = pools(&[("gpu0", 24_000), ("gpu1", 11_776)], 16_000);
    assert_eq!(place_on_node(&small_first, 11_900, 800, DEVICE_AUTO).unwrap().reservations[0].pool, "gpu1");
    let choice = choose_node(&[NodePools { node_id: "n".into(), enabled: true, pools: p.clone() }], 11_900, 800, DEVICE_AUTO).unwrap();
    assert_eq!(choice.placement, placed);

    let alloc = ModelInstanceAlloc::from_placement(&placed, 11_900, 800, DEVICE_AUTO);
    assert!(alloc_still_valid(&p, &alloc, 11_900, 800, DEVICE_AUTO));
    assert!(!alloc_still_valid(&p, &alloc, 11_900, 600, DEVICE_AUTO), "a new host part rebinds");
    // Running: each part grows on its own pool.
    assert_eq!(alloc.held_reservations(11_900, 800), placed.reservations);
    assert_eq!(
        alloc.held_reservations(12_500, 1_000),
        vec![PoolReservation { pool: "gpu0".into(), mb: 11_500 }, PoolReservation { pool: POOL_MEM.into(), mb: 1_000 }]
    );
    let bound_whole = ModelInstanceAlloc::from_placement(&place_on_node(&p, 9_000, 0, DEVICE_AUTO).unwrap(), 9_000, 0, DEVICE_AUTO);
    assert_eq!(
        bound_whole.held_reservations(9_600, 700),
        vec![PoolReservation { pool: "gpu0".into(), mb: 9_000 }, PoolReservation { pool: POOL_MEM.into(), mb: 700 }]
    );
    assert_eq!(bound_whole.held_reservations(9_600, 0), vec![PoolReservation { pool: "gpu0".into(), mb: 9_600 }]);
}

#[test]
fn earliest_available_follows_idle_release_times() {
    let p = pools(&[("gpu0", 10_000)], 4_000);
    let wanted = vec![PoolReservation { pool: "gpu0".into(), mb: 8_000 }];
    let resident = Occupant { app_id: "a".into(), reservations: wanted.clone(), release_at: None };
    assert_eq!(earliest_available(&p, &wanted, &[resident], 100), Availability::Never);
    let idle = Occupant { app_id: "a".into(), reservations: wanted.clone(), release_at: Some(400) };
    assert_eq!(earliest_available(&p, &wanted, &[idle], 100), Availability::At(400));
    assert_eq!(earliest_available(&p, &wanted, &[], 100), Availability::Now);
    let too_big = vec![PoolReservation { pool: "gpu0".into(), mb: 12_000 }];
    assert_eq!(earliest_available(&p, &too_big, &[], 100), Availability::Never);
    let two = vec![
        Occupant { app_id: "a".into(), reservations: vec![PoolReservation { pool: "gpu0".into(), mb: 5_000 }], release_at: Some(300) },
        Occupant { app_id: "b".into(), reservations: vec![PoolReservation { pool: "gpu0".into(), mb: 5_000 }], release_at: Some(200) },
    ];
    let small = vec![PoolReservation { pool: "gpu0".into(), mb: 4_000 }];
    assert_eq!(earliest_available(&p, &small, &two, 100), Availability::At(200));
}

#[test]
fn choose_node_prefers_a_full_gpu_fit_and_skips_disabled_nodes() {
    let gpu_node = NodePools { node_id: "b".into(), enabled: true, pools: pools(&[("gpu0", 12_000)], 8_000) };
    let cpu_node = NodePools { node_id: "a".into(), enabled: true, pools: pools(&[], 64_000) };
    let choice = choose_node(&[cpu_node.clone(), gpu_node.clone()], 9_000, 0, DEVICE_AUTO).unwrap();
    assert_eq!(choice.node_id, "b");
    let only_cpu_fits = choose_node(&[cpu_node.clone(), gpu_node.clone()], 30_000, 0, DEVICE_AUTO).unwrap();
    assert_eq!(only_cpu_fits.node_id, "a");
    let mut disabled = gpu_node;
    disabled.enabled = false;
    assert_eq!(choose_node(&[cpu_node, disabled], 9_000, 0, DEVICE_AUTO).unwrap().node_id, "a");
}

#[test]
fn need_estimates() {
    assert_eq!(estimate_need_mb(Some(&ModelMemEstimate { base: 3200, per_1k_ctx: 40 }), 0, 16384), 3200 + 656);
    assert_eq!(estimate_need_mb(None, 10 * 1024 * 1024 * 1024, 16384), 10240 + 2048 + 1024);
}

#[test]
fn engine_ports_stay_inside_the_app_block() {
    assert_eq!(model_engine_port(1), 10024);
    assert_ne!(model_engine_port(5) as u32, 10000 + 5 * 16);
}

#[test]
fn the_engine_table_reads_gguf() {
    assert_eq!(engines_for("gguf", ModelMode::Chat, false).len(), 1);
    assert_eq!(engines_for("gguf", ModelMode::Chat, true).len(), 2);
    let llama = engine_desc(ENGINE_LLAMA_CPP).unwrap();
    assert!(llama.protocol_for_path("/chat/completions").is_some());
    assert_eq!(llama.engine_path("/embeddings"), "/v1/embeddings");
    assert!(llama.builds_for("linux-x86_64").any(|b| b.backend == BACKEND_CPU));
    assert_eq!(auto_backend_order("darwin-arm64", &[]), vec![BACKEND_METAL, BACKEND_CPU]);
}

#[test]
fn engines_are_chosen_by_format_and_mode() {
    let ids = |format, mode| engines_for(format, mode, false).iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(ids("gguf", ModelMode::Tts), vec![ENGINE_LLAMA_CPP]);
    assert!(ids("gguf", ModelMode::Tts).iter().all(|id| *id != ENGINE_TEST));
    assert_eq!(engines_for("gguf", ModelMode::Tts, true).len(), 1, "the test engine has no tts protocol");
    assert_eq!(ids("mlx", ModelMode::Chat), vec![ENGINE_MLX]);
    assert!(ids("mlx", ModelMode::Embedding).is_empty());
    let tts = engine_desc(ENGINE_LLAMA_CPP).unwrap().protocol_for_path("/audio/speech").unwrap();
    assert_eq!((tts.mode, tts.client), (ModelMode::Tts, "llama-server-tts"));
    assert!(engine_desc(ENGINE_MLX).unwrap().protocol_for_path("/load-model").is_none());
}

fn info(format: &str, files: &[(&str, &str)]) -> ModelPackageInfo {
    ModelPackageInfo {
        schema: MODEL_PACKAGE_SCHEMA.into(),
        catalog: ModelCatalogRef { driver: "qwen".into(), id: "qwen3.5-4b".into() },
        variant: "4bit".into(),
        format: format.into(),
        mode: ModelMode::Chat,
        files: files.iter().map(|(role, name)| ModelFile { role: role.to_string(), name: name.to_string() }).collect(),
        mem_mb: None,
        defaults: ModelRunDefaults::default(),
        license: ModelLicense { name: "Apache-2.0".into(), url: String::new() },
        upstream: Vec::new(),
        origin: String::new(),
    }
}

#[test]
fn a_directory_format_needs_no_model_file_and_may_nest() {
    assert!(info("mlx", &[]).validate().is_ok());
    assert!(info("mlx", &[("file", "sub/config.json")]).validate().is_ok());
    assert!(info("mlx", &[("file", "../x")]).validate().is_err());
    assert!(info("gguf", &[]).validate().is_err());
    assert!(info("gguf", &[("model", "a/b.gguf")]).validate().is_err());
}

#[test]
fn unsupported_features_follow_the_engine_and_the_files() {
    let llama = engine_desc(ENGINE_LLAMA_CPP).unwrap();
    let with = [ModelFile { role: "model".into(), name: "m.gguf".into() }, ModelFile { role: "mmproj".into(), name: "p.gguf".into() }];
    assert_eq!(model_unsupported_features(llama, "gguf", ModelMode::Chat, &with), vec!["web_search"]);
    assert_eq!(model_unsupported_features(llama, "gguf", ModelMode::Chat, &with[..1]), vec!["vision", "web_search"]);
    assert_eq!(model_unsupported_features(engine_desc(ENGINE_MLX).unwrap(), "mlx", ModelMode::Chat, &[]), vec!["web_search"]);
    assert!(os_version_at_least("27.2.1", "26.2") && os_version_at_least("26.2", "26.2.0"));
    assert!(!os_version_at_least("15.7", "26.2") && !os_version_at_least("26.1.9", "26.2"));
}

fn backend(id: &str, ready: bool, download: u64) -> BackendStatus {
    BackendStatus {
        backend: id.into(),
        build: id.into(),
        build_state: if ready { BuildState::Ready } else { BuildState::NotDownloaded },
        probe: ProbeState::Candidate,
        reason: None,
        engine_devices: Vec::new(),
        download_bytes: download,
        unavailable: None,
        requires: None,
    }
}

fn node_status(platform: &str, os: Option<&str>, pools: Vec<ModelPool>, engines: &[(&str, Vec<BackendStatus>)]) -> ModelRuntimeStatus {
    ModelRuntimeStatus {
        schema: MODEL_RUNTIME_STATUS_SCHEMA.into(),
        platform: platform.into(),
        os_version: os.map(str::to_string),
        devices: Vec::new(),
        pools,
        engines: engines
            .iter()
            .map(|(id, backends)| (id.to_string(), EngineNodeStatus { requested: DEVICE_AUTO.into(), selected: None, reason: None, backends: backends.clone() }))
            .collect(),
        detect_seq: 0,
        enabled: true,
    }
}

fn variant(app: &str, format: &str, mode: ModelMode, size_gb: u64, need_mb: u64) -> DeployVariant {
    DeployVariant {
        app_did: format!("did:bns:{app}"),
        app_id: app.into(),
        variant: app.into(),
        format: format.into(),
        mode,
        size_bytes: size_gb << 30,
        need_mb,
    }
}

fn mac(os: &str, mlx_ready: bool) -> (String, Option<ModelRuntimeStatus>) {
    let status = node_status(
        "darwin-arm64",
        Some(os),
        vec![make_pool(POOL_MEM, PoolKind::Mem, 16384, None, None)],
        &[(ENGINE_LLAMA_CPP, vec![backend(BACKEND_METAL, true, 0)]), (ENGINE_MLX, vec![backend(BACKEND_METAL, mlx_ready, 98_362_127)])],
    );
    let gpu = ModelDevice { id: "gpu0".into(), vendor: GpuVendor::Apple, name: "Apple Silicon GPU".into(), vram_mb: None, unified: true, usable_mb: None, driver_version: None };
    ("mac".to_string(), Some(ModelRuntimeStatus { devices: vec![gpu], ..status }))
}

fn recommended(options: &[LmDeployOption]) -> &LmDeployOption {
    let picked: Vec<&LmDeployOption> = options.iter().filter(|o| o.recommended).collect();
    assert_eq!(picked.len(), 1, "{options:#?}");
    picked[0]
}

#[test]
fn on_apple_silicon_mlx_is_recommended_for_being_faster() {
    let variants = [variant("q4", "gguf", ModelMode::Chat, 3, 4500), variant("mlx4", "mlx", ModelMode::Chat, 3, 4800)];
    let options = deploy_options(&variants, &[mac("27.2.1", false)], false);
    assert_eq!(options.len(), 2);
    assert!(options.iter().all(|o| o.available && o.fit == FitClass::Unified));
    let best = recommended(&options);
    assert_eq!((best.engine.as_str(), best.reason), (ENGINE_MLX, Some(LmRecommendReason::FasterHere)));
    assert_eq!(best.engine_download_bytes, 98_362_127, "mlx-serve is not downloaded yet");
    let gguf = options.iter().find(|o| o.engine == ENGINE_LLAMA_CPP).unwrap();
    assert_eq!(gguf.engine_download_bytes, 0);
    let options = deploy_options(&variants, &[mac("27.2.1", true)], false);
    assert_eq!(options.iter().find(|o| o.engine == ENGINE_MLX).unwrap().engine_download_bytes, 0);
}

#[test]
fn without_a_platform_preference_the_engine_with_fewer_gaps_wins() {
    let mut a = LmDeployOption {
        engine: ENGINE_MLX.into(), engine_name: String::new(), app_did: "a".into(), app_id: "a".into(), variant: "a".into(), format: "mlx".into(),
        node_id: "n".into(), backend: None, fit: FitClass::Cpu, need_mb: 1, size_bytes: 1, engine_download_bytes: 0,
        unsupported_features: vec!["vision".into()], available: true, unavailable: None, requires: None, detail: None, recommended: false, reason: None,
    };
    let mut b = a.clone();
    b.engine = ENGINE_LLAMA_CPP.into();
    b.unsupported_features.clear();
    let mut options = vec![a.clone(), b.clone()];
    recommend(&mut options, &BTreeMap::from([("n", "linux-x86_64")]));
    assert_eq!((recommended(&options).engine.as_str(), recommended(&options).reason), (ENGINE_LLAMA_CPP, Some(LmRecommendReason::MoreFeatures)));
    a.unsupported_features.clear();
    b.unsupported_features.clear();
    let mut options = vec![a, b];
    recommend(&mut options, &BTreeMap::from([("n", "linux-x86_64")]));
    assert_eq!((recommended(&options).engine.as_str(), recommended(&options).reason), (ENGINE_LLAMA_CPP, Some(LmRecommendReason::Default)));
}

#[test]
fn on_nvidia_llama_cpp_cuda_is_recommended_and_mlx_needs_apple_silicon() {
    let status = node_status(
        "linux-x86_64",
        None,
        vec![make_pool(POOL_MEM, PoolKind::Mem, 65536, None, None), make_pool("gpu0", PoolKind::Gpu, 12288, None, Some("gpu0".into()))],
        &[(ENGINE_LLAMA_CPP, vec![backend(BACKEND_CUDA, false, 600_000_000), backend(BACKEND_CPU, true, 0)])],
    );
    let variants = [variant("q4", "gguf", ModelMode::Chat, 3, 4500), variant("mlx4", "mlx", ModelMode::Chat, 3, 4800)];
    let options = deploy_options(&variants, &[("n".into(), Some(status))], false);
    let best = recommended(&options);
    assert_eq!((best.engine.as_str(), best.backend.as_deref(), best.fit), (ENGINE_LLAMA_CPP, Some(BACKEND_CUDA), FitClass::Gpu));
    assert_eq!(best.reason, Some(LmRecommendReason::OnlyChoice));
    assert_eq!(best.engine_download_bytes, 600_000_000);
    let mlx = options.iter().find(|o| o.engine == ENGINE_MLX).unwrap();
    assert_eq!((mlx.available, mlx.unavailable, mlx.requires.as_deref()), (false, Some(LmUnavailable::Platform), Some("darwin-arm64")));
}

#[test]
fn an_old_macos_has_no_mlx() {
    let variants = [variant("q4", "gguf", ModelMode::Chat, 3, 4500), variant("mlx4", "mlx", ModelMode::Chat, 3, 4800)];
    let options = deploy_options(&variants, &[mac("15.7.1", false)], false);
    let mlx = options.iter().find(|o| o.engine == ENGINE_MLX).unwrap();
    assert_eq!((mlx.available, mlx.unavailable, mlx.requires.as_deref()), (false, Some(LmUnavailable::OsVersion), Some("26.2")));
    assert_eq!(recommended(&options).engine, ENGINE_LLAMA_CPP);
}

#[test]
fn the_biggest_variant_that_fits_and_tts_only_on_llama_cpp() {
    let variants = [variant("small", "gguf", ModelMode::Chat, 1, 2000), variant("big", "gguf", ModelMode::Chat, 5, 7000), variant("huge", "gguf", ModelMode::Chat, 30, 40000)];
    let options = deploy_options(&variants, &[mac("27.2.1", true)], false);
    assert_eq!(recommended(&options).app_id, "big");
    let tts = [variant("tts", "gguf", ModelMode::Tts, 2, 4400)];
    let options = deploy_options(&tts, &[mac("27.2.1", true)], true);
    assert_eq!(options.iter().map(|o| o.engine.as_str()).collect::<Vec<_>>(), vec![ENGINE_LLAMA_CPP]);
    assert_eq!(default_engine_for(&options, "did:bns:tts", "gguf", ModelMode::Tts).as_deref(), Some(ENGINE_LLAMA_CPP));
    assert_eq!(default_engine_for(&[], "did:bns:x", "mlx", ModelMode::Chat).as_deref(), Some(ENGINE_MLX));
    let undetected = deploy_options(&tts, &[("n".into(), None)], false);
    assert_eq!((undetected[0].available, undetected[0].unavailable), (false, Some(LmUnavailable::NotDetected)));
    assert!(undetected.iter().all(|o| !o.recommended));
}

#[test]
fn an_outdated_engine_package_is_not_recommended_and_says_what_it_needs() {
    let outdated = BackendStatus {
        probe: ProbeState::Unusable,
        unavailable: Some(LmUnavailable::EngineOutdated),
        requires: Some("1.2.0".into()),
        reason: Some("ext-model-loader 1.0.0 is older than the 1.2.0 darwin-arm64-metal needs".into()),
        ..backend(BACKEND_METAL, true, 0)
    };
    let status = node_status(
        "darwin-arm64",
        Some("27.2.1"),
        vec![make_pool(POOL_MEM, PoolKind::Mem, 16384, None, None)],
        &[(ENGINE_LLAMA_CPP, vec![backend(BACKEND_METAL, true, 0)]), (ENGINE_MLX, vec![outdated])],
    );
    let variants = [variant("q4", "gguf", ModelMode::Chat, 3, 4500), variant("mlx4", "mlx", ModelMode::Chat, 3, 4800)];
    let options = deploy_options(&variants, &[("mac".into(), Some(status.clone()))], false);
    let mlx = options.iter().find(|o| o.engine == ENGINE_MLX).unwrap();
    assert_eq!((mlx.available, mlx.unavailable, mlx.requires.as_deref()), (false, Some(LmUnavailable::EngineOutdated), Some("1.2.0")));
    assert_eq!(recommended(&options).engine, ENGINE_LLAMA_CPP, "MLX is faster here, but cannot run");

    let mut missing = status;
    let mlx_status = missing.engines.get_mut(ENGINE_MLX).unwrap();
    mlx_status.backends[0].unavailable = Some(LmUnavailable::NotInPackage);
    mlx_status.backends[0].requires = None;
    mlx_status.selected = Some(BACKEND_METAL.into());
    let options = deploy_options(&variants, &[("mac".into(), Some(missing))], false);
    let mlx = options.iter().find(|o| o.engine == ENGINE_MLX).unwrap();
    assert_eq!((mlx.available, mlx.unavailable), (false, Some(LmUnavailable::NotInPackage)), "a selected backend the package lacks is not used");
}

#[test]
fn a_node_takes_models_when_enabled_and_ready() {
    let on = ModelRuntimeSettings::default();
    let off = ModelRuntimeSettings { enabled: false, ..ModelRuntimeSettings::default() };
    assert!(model_node_usable(None, None));
    assert!(model_node_usable(Some(&on), Some("Ready")));
    assert!(!model_node_usable(Some(&off), Some("Ready")));
    assert!(!model_node_usable(Some(&on), Some("Unavailable")));
}

#[test]
fn served_names_and_app_names() {
    assert_eq!(served_name_for("qwen3.5-4b", "q4_k_m", &[]), "qwen3.5-4b");
    assert_eq!(served_name_for("qwen3.5-4b", "Q8_0", &["qwen3.5-4b"]), "qwen3.5-4b-q8_0");
    assert_eq!(served_name_for("qwen3.5-4b", "q8_0", &["qwen3.5-4b", "qwen3.5-4b-q8_0"]), "qwen3.5-4b-q8_0-2");
    assert_eq!(model_app_name("qwen3.5-4b", "q4_k_m"), "qwen3-5-4b-q4-k-m");
    let did = name_lib::DID::new("bns", &format!("{}.buckyos", model_app_name("qwen3.5-4b", "q4_k_m")));
    assert_eq!(crate::AppId::from_app_did(&did).unwrap().as_str(), "qwen3-5-4b-q4-k-m.buckyos.bns.did");
}
