use super::detect::*;
use super::engine::*;
use super::*;
use buckyos_api::ext_tools_install::{ExtToolsInstall, ExtToolsOnlineRecord, ExtToolsOrigin, ExtToolsSmokeResult, ToolsRoot, EXT_TOOLS_INSTALL_SCHEMA, EXT_TOOLS_ONLINE_SCHEMA};
use crate::app_loader::AppLoader;
use crate::app_mgr::AppRunItem;
use crate::run_item::{ensure_run_item_state, RunItemControl, RunItemTargetState};
use name_lib::DID;
use named_store::ChunkLocalInfo;
use ndn_lib::{ChunkId, DirObject, FileObject, ObjId};
use std::time::{Duration, Instant};
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// detection, command line, pools (pure)
// ---------------------------------------------------------------------------

fn nvidia(index: u32, name: &str, vram_mb: u64, driver: &str) -> ModelDevice {
    ModelDevice { id: format!("gpu{index}"), vendor: GpuVendor::Nvidia, name: name.to_string(), vram_mb: Some(vram_mb), unified: false, usable_mb: None, driver_version: Some(driver.to_string()) }
}

fn host(platform: &str, devices: Vec<ModelDevice>) -> Hardware {
    Hardware { platform: platform.to_string(), os_version: None, mem_mb: 32768, devices }
}

#[test]
fn nvidia_smi_lines_become_gpus() {
    let out = "0, NVIDIA GeForce RTX 3060, 12288, 580.95.05, 00000000:01:00.0\n1, NVIDIA RTX A4000, 16376, 580.95.05, 00000000:02:00.0\n\nNo devices were found\n";
    let gpus = parse_nvidia_smi(out);
    assert_eq!(gpus.len(), 2);
    assert_eq!(gpus[0], NvidiaGpu { index: 0, name: "NVIDIA GeForce RTX 3060".into(), vram_mb: 12288, driver: "580.95.05".into(), bus: "00000000:01:00.0".into() });
    let devices = merge_devices("linux-x86_64", 65536, &gpus, &[], &[]);
    assert_eq!(devices.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["gpu0", "gpu1"]);
    assert_eq!(devices[1].vram_mb, Some(16376));
}

#[test]
fn drm_cards_give_the_vendor_and_dedicated_memory() {
    let sys = tempfile::tempdir().unwrap();
    let card = |name: &str, files: &[(&str, &str)]| {
        let device = sys.path().join("class/drm").join(name).join("device");
        fs::create_dir_all(&device).unwrap();
        for (file, body) in files {
            fs::write(device.join(file), body).unwrap();
        }
    };
    card("card0", &[("vendor", "0x1002\n"), ("device", "0x73bf\n"), ("mem_info_vram_total", "17163091968\n")]);
    card("card1", &[("vendor", "0x8086\n"), ("device", "0x46a6\n")]);
    fs::create_dir_all(sys.path().join("class/drm/card0-DP-1")).unwrap();
    fs::create_dir_all(sys.path().join("class/drm/renderD128/device")).unwrap();
    let cards = read_drm(sys.path());
    assert_eq!(cards.len(), 2);
    assert_eq!((cards[0].vendor, cards[0].vram_mb), (GpuVendor::Amd, Some(16368)));
    assert_eq!((cards[1].vendor, cards[1].vram_mb), (GpuVendor::Intel, None));

    let devices = merge_devices("linux-x86_64", 32768, &[], &cards, &[]);
    assert_eq!(devices[0].id, "gpu0");
    assert!(!devices[0].unified && devices[0].vram_mb == Some(16368));
    assert!(devices[1].unified && devices[1].vram_mb.is_none(), "an integrated GPU shares system memory");
    assert_eq!(auto_backend_order("linux-x86_64", &devices), vec!["vulkan", "cpu"]);

    let pools = pools_for(32768, &devices, &BTreeMap::from([("gpu0".to_string(), 8000)]));
    assert_eq!(pools, vec![make_pool(POOL_MEM, PoolKind::Mem, 32768, None, None), make_pool("gpu0", PoolKind::Gpu, 16368, Some(8000), Some("gpu0".into()))]);
    assert_eq!((pools[0].capacity_mb, pools[1].capacity_mb), (32768 - 8192, 8000));
}

#[test]
fn an_nvidia_card_is_counted_once_and_an_igpu_has_no_pool() {
    let gpus = parse_nvidia_smi("0, NVIDIA GeForce RTX 3060, 12288, 570.86.10, 00000000:01:00.0");
    let drm = vec![
        DrmCard { vendor: GpuVendor::Nvidia, device_id: "0x2504".into(), vram_mb: None, bus: Some("0000:01:00.0".into()), integrated: false, shared_mb: None },
        DrmCard { vendor: GpuVendor::Intel, device_id: "0x4680".into(), vram_mb: None, bus: Some("0000:00:02.0".into()), integrated: false, shared_mb: None },
    ];
    let devices = merge_devices("linux-x86_64", 65536, &gpus, &drm, &[]);
    assert_eq!(devices.len(), 2);
    assert_eq!((devices[0].vendor, devices[0].driver_version.as_deref()), (GpuVendor::Nvidia, Some("570.86.10")));
    assert!(devices[1].unified);
    assert_eq!(pools_for(65536, &devices, &BTreeMap::new()).iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["mem", "gpu0"]);
    assert_eq!(auto_backend_order("linux-x86_64", &devices), vec!["cuda", "vulkan", "cpu"]);
}

#[test]
fn windows_adapters_come_from_the_registry_lines() {
    let out = "PCI\\VEN_1002&DEV_73BF&SUBSYS_0E3A1002|AMD Radeon RX 6800|17163091968\nPCI\\VEN_8086&DEV_46A6|Intel(R) Iris(R) Xe Graphics|134217728\nROOT\\BasicDisplay|Microsoft Basic Display Adapter|\n";
    let adapters = parse_windows_adapters(out);
    assert_eq!(
        adapters,
        vec![
            WindowsAdapter { pci_id: Some((0x1002, 0x73bf)), ..adapter(GpuVendor::Amd, "AMD Radeon RX 6800", 16368) },
            WindowsAdapter { pci_id: Some((0x8086, 0x46a6)), ..adapter(GpuVendor::Intel, "Intel(R) Iris(R) Xe Graphics", 128) },
        ]
    );
    let devices = merge_devices("windows-x86_64", 32768, &[], &[], &adapters);
    assert!(!devices[0].unified && devices[0].vram_mb == Some(16368));
    assert!(devices[1].unified, "without DXCore an Intel GPU counts as integrated");
}

fn adapter(vendor: GpuVendor, name: &str, vram_mb: u64) -> WindowsAdapter {
    WindowsAdapter { vendor, name: name.into(), vram_mb: Some(vram_mb), pci_id: None, integrated: None, shared_mb: None }
}

fn windows_devices(mem_mb: u64, adapters: &[WindowsAdapter]) -> (Vec<ModelDevice>, Vec<String>) {
    let devices = merge_devices("windows-x86_64", mem_mb, &[], &[], adapters);
    let pools = pools_for(mem_mb, &devices, &BTreeMap::new()).into_iter().map(|p| p.name).collect();
    (devices, pools)
}

#[test]
fn an_integrated_gpu_is_unified_whatever_its_small_carve_out() {
    for vram_mb in [512, 1024, 8192] {
        let radeon = WindowsAdapter { integrated: Some(true), shared_mb: Some(15676), ..adapter(GpuVendor::Amd, "AMD Radeon(TM) 890M Graphics", vram_mb) };
        let (devices, pools) = windows_devices(31352, &[radeon]);
        assert!(devices[0].unified && devices[0].vram_mb.is_none(), "{vram_mb}");
        assert_eq!(devices[0].usable_mb, Some(15676 + vram_mb));
        assert_eq!(pools, ["mem"]);
        assert!(unified_gpu(&devices).is_some());
    }
}

#[test]
fn a_carve_out_larger_than_system_memory_stays_a_pool() {
    let halo = WindowsAdapter { integrated: Some(true), shared_mb: Some(16000), ..adapter(GpuVendor::Amd, "AMD Radeon(TM) 8060S Graphics", 98304) };
    let (devices, pools) = windows_devices(32000, &[halo]);
    assert_eq!((devices[0].unified, devices[0].vram_mb, devices[0].usable_mb), (false, Some(98304), None));
    assert_eq!(pools, ["mem", "gpu0"]);
}

#[test]
fn a_discrete_intel_card_has_a_pool_and_an_igpu_beside_a_card_runs_nothing() {
    let arc = WindowsAdapter { integrated: Some(false), shared_mb: Some(16000), ..adapter(GpuVendor::Intel, "Intel(R) Arc(TM) B580 Graphics", 12288) };
    let igpu = WindowsAdapter { integrated: Some(true), shared_mb: Some(16000), ..adapter(GpuVendor::Amd, "AMD Radeon(TM) Graphics", 512) };
    let (devices, pools) = windows_devices(32000, &[arc, igpu]);
    assert_eq!((devices[0].unified, devices[0].vram_mb), (false, Some(12288)));
    assert!(devices[1].unified);
    assert_eq!(pools, ["mem", "gpu0"]);
    assert_eq!(unified_gpu(&devices), None);
}

#[test]
fn an_apu_is_told_by_its_vddnb_voltage() {
    let sys = tempfile::tempdir().unwrap();
    let card = |name: &str, vram: u64, label: &str| {
        let device = sys.path().join("class/drm").join(name).join("device");
        fs::create_dir_all(device.join("hwmon/hwmon3")).unwrap();
        fs::write(device.join("vendor"), "0x1002\n").unwrap();
        fs::write(device.join("mem_info_vram_total"), (vram << 20).to_string()).unwrap();
        fs::write(device.join("mem_info_gtt_total"), (15676u64 << 20).to_string()).unwrap();
        fs::write(device.join("hwmon/hwmon3/in0_label"), "vddgfx\n").unwrap();
        if !label.is_empty() {
            fs::write(device.join("hwmon/hwmon3/in1_label"), label).unwrap();
        }
    };
    card("card0", 512, "vddnb\n");
    card("card1", 512, "");
    let cards = read_drm(sys.path());
    let devices = merge_devices("linux-x86_64", 31352, &[], &cards, &[]);
    assert_eq!((devices[0].unified, devices[0].vram_mb, devices[0].usable_mb), (true, None, Some(16188)));
    assert_eq!((devices[1].unified, devices[1].vram_mb, devices[1].usable_mb), (false, Some(512), None));
}

#[cfg(windows)]
#[test]
fn dxcore_answers() {
    for adapter in super::dxcore::adapters() {
        assert_ne!((adapter.vendor_id, adapter.device_id), (0, 0));
    }
}

#[tokio::test]
async fn a_model_booked_in_system_memory_runs_on_a_unified_gpu() {
    let radeon = WindowsAdapter { integrated: Some(true), shared_mb: Some(15676), ..adapter(GpuVendor::Amd, "AMD Radeon(TM) 890M Graphics", 1024) };
    let arc = WindowsAdapter { integrated: Some(false), ..adapter(GpuVendor::Intel, "Intel(R) Arc(TM) B580 Graphics", 12288) };
    let alone = host("windows-x86_64", windows_devices(31352, &[radeon.clone()]).0);
    let beside = host("windows-x86_64", windows_devices(31352, &[arc, radeon]).0);
    let none = host("windows-x86_64", Vec::new());
    let deployed: Deployed = serde_json::from_value(serde_json::json!({
        "key": "k", "requested": "auto", "detect_seq": 0, "build": "windows-x86_64-vulkan", "backend": "vulkan",
        "binary": "llama-server", "model": "m.gguf", "devices": {"gpu0": "Vulkan0"}, "unified_gpu": false
    }))
    .unwrap();
    let f = fixture().await;
    let mut config = model_config("m", "cydir:00", 1, ServiceInstanceState::Started);
    let arg = |config: &AppServiceInstanceConfig, deployed: &Deployed, hardware: &Hardware| ModelInstance::new(&f.env, config).device_arg(deployed, hardware);
    assert_eq!(arg(&config, &deployed, &alone), EngineDeviceArg::EngineDefault, "whatever an older node_daemon wrote down");
    assert_eq!(arg(&config, &deployed, &beside), EngineDeviceArg::None);
    assert_eq!(arg(&config, &deployed, &none), EngineDeviceArg::None);
    assert_eq!(arg(&config, &Deployed { backend: BACKEND_CPU.into(), ..deployed.clone() }, &alone), EngineDeviceArg::None);
    config.model.as_mut().unwrap().device = POOL_MEM.to_string();
    assert_eq!(arg(&config, &deployed, &alone), EngineDeviceArg::None);
}

#[test]
fn list_devices_output_none_and_gpus() {
    assert!(parse_llama_devices("load_backend: loaded RPC backend\nAvailable devices:\n  (none)\n").is_empty());
    let out = "ggml_cuda_init: found 1 CUDA devices:\n  Device 0: NVIDIA GeForce RTX 3060, compute capability 8.6\nAvailable devices:\n  CUDA0: NVIDIA GeForce RTX 3060 (12288 MiB, 11807 MiB free)\n  Vulkan0: llvmpipe (LLVM 15.0.7, 256 bits) (32000 MiB, 32000 MiB free)\n";
    assert_eq!(parse_llama_devices(out), vec![EngineDevice { name: "CUDA0".into(), desc: "NVIDIA GeForce RTX 3060".into(), total_mb: Some(12288) }]);
}

#[test]
fn the_llama_server_command_line() {
    let lib = [PathBuf::from("/t/online/cudart-cuda13/bin")];
    let spec = LaunchSpec {
        binary: Path::new("/t/online/llama-cuda13/bin/llama-server"),
        lib_dirs: &lib,
        model: Path::new("/w/model.gguf"),
        mmproj: Some(Path::new("/w/mmproj.gguf")),
        port: 10024,
        api_key_file: Path::new("/k/x.key"),
        api_key: "secret-key",
        home: Path::new("/h/x"),
        alias: "qwen3.5-4b",
        ctx_size: 16384,
        parallel: 2,
        device: EngineDeviceArg::Named("CUDA0".into()),
        mode: ModelMode::Chat,
        root: Path::new("/opt/buckyos"),
    };
    let command = llama::LlamaCpp.command(&spec);
    assert_eq!(command.program, PathBuf::from("/t/online/llama-cuda13/bin/llama-server"));
    assert_eq!(
        command.args,
        "--model /w/model.gguf --mmproj /w/mmproj.gguf --host 127.0.0.1 --port 10024 --api-key-file /k/x.key --alias qwen3.5-4b --ctx-size 16384 --parallel 2 --device CUDA0 --offline --no-ui --load-mode dio"
            .split(' ')
            .collect::<Vec<_>>()
    );
    assert!(command.env.contains(&("CUDA_DEVICE_ORDER".to_string(), "PCI_BUS_ID".to_string())));
    let (var, value) = command.env.iter().find(|(k, _)| k.ends_with("PATH")).unwrap();
    assert!(value.starts_with("/t/online/cudart-cuda13/bin"), "{var}={value}");

    let embed = llama_server_args(&LaunchSpec { mmproj: None, device: EngineDeviceArg::None, mode: ModelMode::Embedding, ..spec });
    assert!(embed.windows(2).any(|w| w == ["--device", "none"]));
    assert_eq!(embed.last().map(String::as_str), Some("--embeddings"));
    assert!(!embed.contains(&"--mmproj".to_string()));
    let rerank = llama_server_args(&LaunchSpec { mmproj: None, device: EngineDeviceArg::EngineDefault, mode: ModelMode::Rerank, ..spec });
    assert!(!rerank.contains(&"--device".to_string()), "a unified GPU: the engine's own choice");
    assert_eq!(rerank.last().map(String::as_str), Some("--rerank"));
    let tts = llama_server_args(&LaunchSpec { mode: ModelMode::Tts, ..spec });
    assert_eq!(tts, command.args, "a TTS model takes the chat command line: talker and speech tokenizer (W0-1)");
    assert_eq!(llama::LlamaCpp.list_devices(spec.binary, &lib).args, ["--list-devices"]);
    assert!(!command.args.iter().chain(command.env.iter().map(|(_, v)| v)).any(|a| a.contains("secret-key")), "llama-server reads the key file");
}

#[test]
fn the_mlx_serve_command_line() {
    let spec = LaunchSpec {
        binary: Path::new("/t/online/mlx-serve/bin/mlx-serve"),
        lib_dirs: &[],
        model: Path::new("/w/qwen3.5-4b-mlx"),
        mmproj: None,
        port: 10024,
        api_key_file: Path::new("/k/x.key"),
        api_key: "secret-key",
        home: Path::new("/h/x"),
        alias: "qwen3.5-4b",
        ctx_size: 16384,
        parallel: 2,
        device: EngineDeviceArg::EngineDefault,
        mode: ModelMode::Chat,
        root: Path::new("/opt/buckyos"),
    };
    let command = mlx::MlxServe.command(&spec);
    assert_eq!(command.program, PathBuf::from("/t/online/mlx-serve/bin/mlx-serve"));
    assert_eq!(
        command.args.join(" "),
        "--model /w/qwen3.5-4b-mlx --host 127.0.0.1 --port 10024 --api-key-env BUCKYOS_ENGINE_KEY --api-key-strict --ctx-size 16384 \
         --max-tokens 16384 --max-concurrent 2 --log-file off --log-level warn --no-plugins --shutdown-persist-secs 0"
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    );
    assert!(!command.args.iter().any(|a| a.contains("secret-key")), "the key is not on the command line");
    let env: BTreeMap<_, _> = command.env.iter().cloned().collect();
    assert_eq!(env.get(mlx::MLX_KEY_ENV).map(String::as_str), Some("secret-key"));
    assert_eq!(env.get("HOME").map(String::as_str), Some("/h/x"));
    assert_eq!(env.get("HF_ENDPOINT").map(String::as_str), Some("http://127.0.0.1:9"));
    assert_eq!(mlx::MlxServe.binary(Path::new("/t/online/mlx-serve")), PathBuf::from("/t/online/mlx-serve/bin/mlx-serve"));
    assert_eq!(mlx::MlxServe.list_devices(spec.binary, &[]).args, ["--version"]);
    let version = "[mem] MLX buffer-pool cap 2048 MB (was 15564 MB)\nmlx-serve 26.11.4 (fast)\nmlx 0.32.5\n";
    assert_eq!(mlx::MlxServe.parse_devices(version), vec![EngineDevice { name: "Metal".into(), desc: "mlx-serve 26.11.4 (fast)".into(), total_mb: None }]);
    assert!(mlx::MlxServe.parse_devices("dyld: Library not loaded: @rpath/libmlx.dylib\n").is_empty(), "a binary that does not run is no device");
}

#[test]
fn builds_follow_the_hardware_and_the_driver() {
    let llama = engine_desc(ENGINE_LLAMA_CPP).unwrap();
    let ids = |hw: &Hardware, requested: &str| {
        candidate_builds(llama, hw, requested).map(|c| c.iter().map(|c| (c.build.id, c.skip.is_some())).collect::<Vec<_>>())
    };
    let rtx = host("linux-x86_64", vec![nvidia(0, "NVIDIA GeForce RTX 3060", 12288, "575.57.08")]);
    assert_eq!(
        ids(&rtx, DEVICE_AUTO).unwrap(),
        vec![("linux-x86_64-cuda13", true), ("linux-x86_64-cuda12", false), ("linux-x86_64-vulkan", false), ("linux-x86_64-cpu", false)]
    );
    let skip = candidate_builds(llama, &rtx, DEVICE_AUTO).unwrap()[0].skip.clone().unwrap();
    assert!(skip.contains("575.57.08") && skip.contains("580.65"), "{skip}");
    let new_driver = host("linux-x86_64", vec![nvidia(0, "NVIDIA GeForce RTX 3060", 12288, "580.95.05")]);
    assert_eq!(ids(&new_driver, DEVICE_AUTO).unwrap()[0], ("linux-x86_64-cuda13", false));
    let mut no_driver = rtx.clone();
    no_driver.devices[0].driver_version = None;
    assert!(ids(&no_driver, DEVICE_AUTO).unwrap()[..2].iter().all(|(_, skipped)| *skipped));
    assert_eq!(ids(&rtx, BACKEND_VULKAN).unwrap(), vec![("linux-x86_64-vulkan", false)], "a picked backend has no fallback");
    assert_eq!(ids(&rtx, BACKEND_ROCM).unwrap(), vec![("linux-x86_64-rocm", false)]);
    assert!(ids(&rtx, BACKEND_METAL).unwrap_err().contains("no metal build for linux-x86_64"));
    assert_eq!(ids(&host("linux-x86_64", vec![]), DEVICE_AUTO).unwrap(), vec![("linux-x86_64-cpu", false)]);
    let mac = host("darwin-arm64", vec![ModelDevice { id: "gpu0".into(), vendor: GpuVendor::Apple, name: "Apple".into(), vram_mb: None, unified: true, usable_mb: None, driver_version: None }]);
    assert_eq!(ids(&mac, DEVICE_AUTO).unwrap(), vec![("darwin-arm64-metal", false)]);
    assert!(pools_for(mac.mem_mb, &mac.devices, &BTreeMap::new()).len() == 1, "unified memory: one pool");

    let mlx = engine_desc(ENGINE_MLX).unwrap();
    let mlx_ids = |hw: &Hardware| candidate_builds(mlx, hw, DEVICE_AUTO).map(|c| c.iter().map(|c| (c.build.id, c.skip.clone())).collect::<Vec<_>>());
    let macos = |version: Option<&str>| Hardware { os_version: version.map(str::to_string), ..mac.clone() };
    assert_eq!(mlx_ids(&macos(Some("27.2.1"))).unwrap(), vec![("darwin-arm64-metal", None)]);
    assert_eq!(mlx_ids(&macos(Some("26.2"))).unwrap()[0].1, None);
    let old = mlx_ids(&macos(Some("15.6"))).unwrap()[0].1.clone().unwrap();
    assert!(old.contains("15.6") && old.contains("26.2"), "{old}");
    assert!(mlx_ids(&macos(None)).unwrap()[0].1.is_some(), "an unknown version is not taken as new enough");
    assert_eq!(ids(&macos(Some("15.6")), DEVICE_AUTO).unwrap(), vec![("darwin-arm64-metal", false)], "llama.cpp Metal has no minimum");
    assert!(mlx_ids(&rtx).unwrap_err().contains("linux-x86_64"));
}

#[test]
fn pools_map_to_engine_devices_by_name() {
    let devices = vec![
        nvidia(0, "NVIDIA GeForce RTX 3060", 12288, "580.95.05"),
        ModelDevice { id: "gpu1".into(), vendor: GpuVendor::Intel, name: "Intel GPU (0x4680)".into(), vram_mb: None, unified: true, usable_mb: None, driver_version: None },
    ];
    let engine = vec![
        EngineDevice { name: "Vulkan0".into(), desc: "Intel(R) UHD Graphics 770 (ADL-S GT1)".into(), total_mb: Some(16000) },
        EngineDevice { name: "Vulkan1".into(), desc: "NVIDIA GeForce RTX 3060".into(), total_mb: Some(12288) },
    ];
    assert_eq!(map_devices(&devices, &engine), BTreeMap::from([("gpu0".to_string(), "Vulkan1".to_string())]));
    assert!(map_devices(&devices, &[]).is_empty());
}

#[test]
fn compute_apps_memory_of_one_process() {
    assert_eq!(parse_compute_apps("1234, 5120\n999, 100\n1234, 20\n", 1234), Some(5140));
    assert_eq!(parse_compute_apps("999, 100\n", 1234), None);
    assert_eq!(parse_compute_apps("No running processes found\n", 1234), None);
}

/// K5: a GPU build's reading keeps its GPU part apart, so `local-models` can book the resident part in system memory.
#[test]
fn a_gpu_reading_keeps_its_gpu_part() {
    assert_eq!(gpu_reading(800, "1234, 11000\n999, 100\n1234, 100\n", 1234), Some(Measured { mb: 11_900, gpu_mb: Some(11_100) }));
    assert_eq!(gpu_reading(800, "999, 100\n", 1234), None);
}

/// K5: the report carries the GPU part of the reading it keeps; a later reading replaces both only when the sum grew
/// past the threshold, and one that changes nothing moves `measured_at` at most every `MEASURED_REFRESH_SECS`.
#[test]
fn the_report_carries_the_gpu_part_of_its_reading() {
    let mut report = ModelNodeReport { state: ModelNodeState::Ready, ..Default::default() };
    take_reading(&mut report, Measured { mb: 3_000, gpu_mb: Some(2_200) }, 100);
    assert_eq!((report.measured_mb, report.measured_gpu_mb, report.measured_at), (Some(3_000), Some(2_200), 100));
    take_reading(&mut report, Measured { mb: 3_100, gpu_mb: Some(2_400) }, 110);
    assert_eq!((report.measured_mb, report.measured_gpu_mb, report.measured_at), (Some(3_000), Some(2_200), 100), "under the threshold");
    take_reading(&mut report, Measured { mb: 3_100, gpu_mb: Some(2_400) }, 100 + MEASURED_REFRESH_SECS);
    assert_eq!((report.measured_mb, report.measured_gpu_mb, report.measured_at), (Some(3_000), Some(2_200), 100 + MEASURED_REFRESH_SECS));
    take_reading(&mut report, Measured { mb: 4_200, gpu_mb: Some(3_300) }, 200);
    assert_eq!((report.measured_mb, report.measured_gpu_mb, report.measured_at), (Some(4_200), Some(3_300), 200));
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!((json["measured_mb"].as_u64(), json["measured_gpu_mb"].as_u64()), (Some(4_200), Some(3_300)));
    take_reading(&mut report, Measured { mb: 5_000, gpu_mb: None }, 300);
    assert_eq!((report.measured_mb, report.measured_gpu_mb), (Some(5_000), None));
    assert!(serde_json::to_value(&report).unwrap().get("measured_gpu_mb").is_none());
}

/// A GPU run whose card memory cannot be read (nvidia-smi absent, or not listing it: here this test process) gives no
/// reading rather than its resident memory alone, which would lower what the model reserves. Off macOS.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_gpu_run_nothing_reads_is_not_measured() {
    let pid = std::process::id() as i32;
    assert!(detect::measure_process_mb(pid, BACKEND_CPU).await.is_some_and(|r| r.mb > 0 && r.gpu_mb.is_none()));
    assert_eq!(detect::measure_process_mb(pid, BACKEND_VULKAN).await, None);
    assert_eq!(detect::measure_process_mb(pid, BACKEND_ROCM).await, None);
}

#[test]
fn the_status_of_a_host_without_a_gpu() {
    let dir = tempfile::tempdir().unwrap();
    let env = ModelEnv::new(dir.path().to_path_buf(), Arc::new(MemZone::default()), None, None);
    let hardware = host("linux-x86_64", vec![]);
    let bare = build_status(&env, &hardware, &ModelRuntimeSettings::default(), 0);
    let cpu = &bare.engines[ENGINE_LLAMA_CPP].backends[0];
    assert_eq!((cpu.probe, cpu.unavailable, cpu.download_bytes), (ProbeState::Unusable, Some(LmUnavailable::NotInPackage), 0), "no ext-model-loader here");
    assert_eq!(bare.engines[ENGINE_LLAMA_CPP].selected, None);

    install_package(&env.tools_root(), EXT_MODEL_LOADER_PACKAGE_ID, "1.0.0", "linux-x86_64", LINUX_ITEMS);
    let status = build_status(&env, &hardware, &ModelRuntimeSettings::default(), 0);
    assert_eq!(status.schema, MODEL_RUNTIME_STATUS_SCHEMA);
    assert_eq!(status.pools, vec![make_pool(POOL_MEM, PoolKind::Mem, 32768, None, None)]);
    assert_eq!(status.engines.keys().collect::<Vec<_>>(), [ENGINE_LLAMA_CPP, ENGINE_MLX], "no test engine unless asked for");
    assert!(status.engines[ENGINE_MLX].reason.as_deref().unwrap().contains("no auto build for linux-x86_64"));
    let llama = &status.engines[ENGINE_LLAMA_CPP];
    assert_eq!((llama.requested.as_str(), llama.selected.as_deref()), (DEVICE_AUTO, Some(BACKEND_CPU)));
    assert_eq!(llama.backends.len(), 1);
    assert_eq!((llama.backends[0].build.as_str(), llama.backends[0].build_state, llama.backends[0].probe), ("linux-x86_64-cpu", BuildState::NotDownloaded, ProbeState::Candidate));
    assert_eq!((llama.backends[0].download_bytes, llama.backends[0].unavailable), (ITEM_SIZE, None));

    let with_test = ModelEnv::new(dir.path().to_path_buf(), Arc::new(MemZone::default()), Some(PathBuf::from("/x/stub")), None);
    let settings = ModelRuntimeSettings { backends: BTreeMap::from([(ENGINE_LLAMA_CPP.to_string(), BACKEND_METAL.to_string())]), ..Default::default() };
    let status = build_status(&with_test, &hardware, &settings, 0);
    assert!(status.engines[ENGINE_LLAMA_CPP].reason.as_deref().unwrap().contains("no metal build"));
    assert_eq!(status.engines[ENGINE_TEST].selected.as_deref(), Some(BACKEND_CPU));
}

/// What this machine's status says (run with --nocapture to see it).
#[tokio::test]
async fn this_machine_is_detected() {
    let hardware = detect_hardware().await;
    assert_eq!(hardware.platform, current_platform());
    assert!(hardware.mem_mb > 0);
    let dir = tempfile::tempdir().unwrap();
    let env = ModelEnv::new(dir.path().to_path_buf(), Arc::new(MemZone::default()), None, None);
    let status = build_status(&env, &hardware, &ModelRuntimeSettings::default(), 0);
    assert_eq!(status.pools[0].name, POOL_MEM);
    println!("{}", serde_json::to_string_pretty(&status).unwrap());
}

#[tokio::test]
async fn every_stop_of_a_round_ends_before_a_start_begins() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let items = vec![("a", true, 300u64), ("b", false, 10), ("c", true, 100), ("d", false, 10)];
    stops_then_starts(items, |(_, stop, _)| *stop, |(name, _, ms)| {
        let log = log.clone();
        async move {
            log.lock().unwrap().push(format!("begin {name}"));
            tokio::time::sleep(Duration::from_millis(ms)).await;
            log.lock().unwrap().push(format!("end {name}"));
        }
    })
    .await;
    let log = log.lock().unwrap().clone();
    let at = |entry: &str| log.iter().position(|e| e == entry).unwrap();
    for stop in ["end a", "end c"] {
        for start in ["begin b", "begin d"] {
            assert!(at(stop) < at(start), "{log:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// the runtime with the test engine
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MemZone {
    values: Mutex<BTreeMap<String, String>>,
    store: Option<NamedDataMgr>,
}

impl MemZone {
    fn value(&self, key: &str) -> Option<String> {
        self.values.lock().unwrap().get(key).cloned()
    }
}

#[async_trait::async_trait]
impl ModelZone for MemZone {
    async fn get(&self, key: &str) -> Option<String> {
        self.value(key)
    }
    async fn set(&self, key: &str, value: &str) -> std::result::Result<(), String> {
        self.values.lock().unwrap().insert(key.to_string(), value.to_string());
        Ok(())
    }
    async fn delete(&self, key: &str) -> std::result::Result<(), String> {
        self.values.lock().unwrap().remove(key);
        Ok(())
    }
    async fn named_store(&self) -> std::result::Result<NamedDataMgr, String> {
        self.store.clone().ok_or_else(|| "no named store".to_string())
    }
}

/// The test engine, built into a target dir of its own so that a running `cargo test` does not wait on itself.
fn stub() -> PathBuf {
    static STUB: OnceLock<PathBuf> = OnceLock::new();
    STUB.get_or_init(|| {
        let exe = std::env::current_exe().unwrap();
        let target = exe.ancestors().nth(3).unwrap().join("model-engine-stub");
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
        let status = std::process::Command::new(cargo)
            .args(["build", "--quiet", "-p", "model_engine_stub"])
            .env("CARGO_TARGET_DIR", &target)
            .current_dir(&workspace)
            .status()
            .expect("build the test engine");
        assert!(status.success(), "building model_engine_stub failed");
        let path = target.join("debug").join(if cfg!(windows) { "model_engine_stub.exe" } else { "model_engine_stub" });
        assert!(path.is_file(), "{}", path.display());
        path
    })
    .clone()
}

async fn store_at(path: &Path) -> NamedDataMgr {
    use named_store::{NamedLocalStore, StoreLayout, StoreTarget};
    let local = NamedLocalStore::get_named_store_by_path(path.to_path_buf()).await.unwrap();
    let store_id = local.store_id().to_string();
    let store = NamedDataMgr::new();
    store.register_store(Arc::new(tokio::sync::Mutex::new(local))).await;
    let target = StoreTarget { store_id, device_did: String::new(), capacity: None, used: None, readonly: false, enabled: true, weight: 1 };
    store.add_layout(StoreLayout::new(1, vec![target], 0, 0)).await;
    store
}

fn chunk_of(bytes: &[u8]) -> ChunkId {
    use sha2::{Digest, Sha256};
    ChunkId::from_mix_hash_result(bytes.len() as u64, &Sha256::digest(bytes), ndn_lib::ChunkType::Mix256)
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    zone: Arc<MemZone>,
    env: Arc<ModelEnv>,
    store: NamedDataMgr,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let store = store_at(&root.join("store")).await;
    let zone = Arc::new(MemZone { values: Mutex::default(), store: Some(store.clone()) });
    let env = ModelEnv::new(root.clone(), zone.clone(), Some(stub()), Some(host(&current_platform(), vec![])));
    Fixture { _dir: dir, root, zone, env, store }
}

impl Fixture {
    /// The files in the named store the way the installer leaves them: Local Links into files of a weights dir, and
    /// the `cydir` (`linked: false` puts the chunks into the store instead).
    async fn weights(&self, name: &str, files: &[(&str, &[u8])], linked: bool) -> String {
        let mut dir = DirObject::new(Some("model".to_string()));
        for (file, bytes) in files {
            let path = self.root.join("weights").join(name).join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            let chunk = chunk_of(bytes);
            if linked {
                let (qcid, metadata) = ndn_lib::calculate_qcid_from_file_with_metadata(&path).await.unwrap();
                let info = ChunkLocalInfo::new(path.to_string_lossy().to_string(), qcid.to_string(), &metadata, None);
                self.store.add_chunk_by_link_to_local_file(&chunk, bytes.len() as u64, &info).await.unwrap();
            } else {
                self.store.put_chunk(&chunk, bytes).await.unwrap();
            }
            let object = FileObject::new(file.to_string(), bytes.len() as u64, chunk.to_string());
            let (file_id, file_body) = ndn_lib::NamedObject::gen_obj_id(&object);
            self.store.put_object(&file_id, &file_body).await.unwrap();
            dir.add_file(file.to_string(), serde_json::to_value(&object).unwrap(), bytes.len() as u64).unwrap();
        }
        let (id, body) = dir.gen_obj_id().unwrap();
        self.store.put_object(&id, &body).await.unwrap();
        id.to_string()
    }

    fn knobs(&self, value: serde_json::Value) {
        write_json(&self.env.state_dir().join("test-engine.json"), &value).unwrap();
    }

    fn item(&self, config: &AppServiceInstanceConfig) -> AppRunItem {
        let id = config.node_execution_spec.app_instance_id.to_string();
        AppRunItem { app_instance_config: config.clone(), app_loader: AppLoader::new_for_service(&id, config.clone()).with_model_env(self.env.clone()) }
    }

    fn instance<'a>(&'a self, config: &'a AppServiceInstanceConfig) -> ModelInstance<'a> {
        ModelInstance::new(&self.env, config)
    }

    fn report(&self, config: &AppServiceInstanceConfig) -> Option<ModelNodeReport> {
        let key = model_runtime_model_key("ood1", &config.node_execution_spec.app_instance_id.app_id().to_string());
        self.zone.value(&key).map(|raw| serde_json::from_str(&raw).unwrap())
    }

    fn record(&self, config: &AppServiceInstanceConfig) -> Option<process::EngineRecord> {
        process::load_record(&self.env.engines_dir(), &config.node_execution_spec.app_instance_id.runtime_key())
    }
}

fn model_config(name: &str, content: &str, port: u16, target: ServiceInstanceState) -> AppServiceInstanceConfig {
    let owner = DID::new("bns", "alice");
    let doc = AppDoc::builder(AppType::Model, name, "1.0.0", "alice", &owner)
        .other_pkg(MODEL_SUB_PKG_KEY, SubPkgDesc::new(format!("model.{name}.alice.bns.did#1.0.0")).package_meta_object_id(ObjId::new_by_raw("pkg".to_string(), vec![7; 32])))
        .build()
        .unwrap();
    let spec = crate::test_app_loader::build_test_app_spec(doc, ServiceSpecConfig::default());
    let mut config = AppServiceInstanceConfig::new("ood1", &spec).unwrap();
    config.target_state = target;
    config.run_mode = AppRunMode::Native;
    config.service_ports_config = HashMap::from([(MODEL_ENGINE_SERVICE_NAME.to_string(), port)]);
    let model = ModelSpecSection {
        content: content.to_string(),
        format: "gguf".to_string(),
        mode: ModelMode::Chat,
        files: vec![ModelFile { role: MODEL_FILE_ROLE_MODEL.to_string(), name: "model.gguf".to_string() }],
        catalog: ModelCatalogRef::default(),
        variant: "q4_0".to_string(),
        engine: ENGINE_TEST.to_string(),
        device: DEVICE_AUTO.to_string(),
        served_name: name.to_string(),
        need_mb: 64,
        need_host_mb: 0,
        ctx_size: 4096,
        parallel: 2,
        api_key: format!("key-of-{name}"),
        requested_at: 0,
    };
    let reservations = vec![PoolReservation { pool: POOL_MEM.to_string(), mb: 64 }];
    config.model = Some(ModelInstanceAlloc { tier: PlacementTier::Cpu, reservations, need_mb: 64, need_host_mb: 0, device: DEVICE_AUTO.to_string(), spec: Some(model) });
    config
}

fn with_target(config: &AppServiceInstanceConfig, target: ServiceInstanceState) -> AppServiceInstanceConfig {
    AppServiceInstanceConfig { target_state: target, ..config.clone() }
}

async fn until<F, Fut>(what: &str, seconds: u64, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

async fn state(item: &AppRunItem) -> ServiceInstanceState {
    item.get_state(None).await.unwrap()
}

async fn chat(port: u16, key: &str) -> Option<(u16, String)> {
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
    let response = client
        .post(format!("http://127.0.0.1:{port}/chat/completions"))
        .bearer_auth(key)
        .json(&serde_json::json!({"model": "x", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .ok()?;
    Some((response.status().as_u16(), response.text().await.ok()?))
}

fn gone(pid: i32) -> bool {
    crate::service_pkg::reap_detached_children();
    crate::service_pkg::read_process_identity(pid).is_none()
}

/// Deployed while stopped, in the background; started, it is `starting` (not ready, not healthy) until the engine's
/// `/health` says so; then ready with its memory measured, serving with its key, and stopped on purpose.
#[tokio::test]
async fn a_model_is_deployed_while_stopped_and_is_not_ready_before_its_engine() {
    let f = fixture().await;
    let cydir = f.weights("m1", &[("model.gguf", b"GGUF weights of m1")], true).await;
    let port = free_port();
    let stopped = model_config("m1", &cydir, port, ServiceInstanceState::Stopped);
    f.knobs(serde_json::json!({"m1": {"startup_ms": 1500, "claimed_mb": 48}}));

    let item = f.item(&stopped);
    let began = Instant::now();
    ensure_run_item_state(&item, RunItemTargetState::Stopped).await.unwrap();
    assert!(began.elapsed() < Duration::from_secs(2), "deploy returns at once");
    until("deployed", 20, || async { f.report(&stopped).is_some_and(|r| r.state == ModelNodeState::Deployed) }).await;
    assert_eq!(state(&item).await, ServiceInstanceState::Stopped);
    let report = f.report(&stopped).unwrap();
    assert_eq!((report.state, report.engine.as_str(), report.backend.as_deref()), (ModelNodeState::Deployed, ENGINE_TEST, Some(BACKEND_CPU)));
    assert!(f.record(&stopped).is_none(), "deployed, not started");
    let local = f.instance(&stopped).load();
    assert_eq!(local.deployed.unwrap().model, f.root.join("weights/m1/model.gguf"));

    let started = with_target(&stopped, ServiceInstanceState::Started);
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    let record = f.record(&started).expect("engine started");
    let observed = f.instance(&started).observe().await.unwrap();
    assert_eq!((observed.state, observed.health), (ServiceInstanceState::Started, DeploymentHealth::Unknown));
    assert_eq!(f.report(&started).unwrap().state, ModelNodeState::Starting, "loading is not ready");

    until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    let report = f.report(&started).unwrap();
    assert_eq!(report.state, ModelNodeState::Ready);
    assert!(report.measured_mb.unwrap() >= 48, "{report:?}");
    assert!(report.last_ready_at >= report.last_start_at && report.last_start_at > 0);
    let (status, body) = chat(port, "key-of-m1").await.unwrap();
    assert_eq!(status, 200);
    assert!(body.contains("test-engine m1: ok"), "{body}");
    assert_eq!(chat(port, "wrong").await.unwrap().0, 401);
    let key_file = f.env.keys_dir().join(format!("{}.key", started.node_execution_spec.app_instance_id.runtime_key()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&key_file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let log = fs::read_to_string(&record.log).unwrap();
    assert!(!log.contains("hi\"") && !log.contains("key-of-m1"), "no request body or key in the log: {log}");

    let item = f.item(&stopped);
    ensure_run_item_state(&item, RunItemTargetState::Stopped).await.unwrap();
    assert!(gone(record.pid));
    assert!(f.record(&stopped).is_none() && !key_file.exists());
    assert_eq!(f.report(&stopped).unwrap().state, ModelNodeState::Stopped);
}

/// A deploy that waits (here on the engine build) holds neither the round nor another instance.
#[tokio::test]
async fn a_slow_deploy_does_not_hold_another_instance() {
    let f = fixture().await;
    let ready = f.weights("ready", &[("model.gguf", b"weights of ready")], true).await;
    let slow = f.weights("slow", &[("model.gguf", b"weights of slow")], true).await;
    let b = model_config("ready", &ready, free_port(), ServiceInstanceState::Stopped);
    ensure_run_item_state(&f.item(&b), RunItemTargetState::Stopped).await.unwrap();
    until("b deployed", 20, || async { f.report(&b).is_some_and(|r| r.state == ModelNodeState::Deployed) }).await;

    let build = f.env.engine_lock(ENGINE_TEST);
    let held = build.lock().await;
    let a = model_config("slow", &slow, free_port(), ServiceInstanceState::Started);
    let began = Instant::now();
    ensure_run_item_state(&f.item(&a), RunItemTargetState::Running).await.unwrap();
    assert_eq!(state(&f.item(&a)).await, ServiceInstanceState::Deploying);
    let b = with_target(&b, ServiceInstanceState::Started);
    ensure_run_item_state(&f.item(&b), RunItemTargetState::Running).await.unwrap();
    assert!(began.elapsed() < Duration::from_secs(3), "neither call waited for the deploy");
    assert!(f.record(&b).is_some_and(|r| r.alive()), "the other instance started meanwhile");
    assert!(f.record(&a).is_none());
    assert_eq!(f.report(&a).unwrap().state, ModelNodeState::Deploying);

    drop(held);
    until("a deployed", 20, || async { state(&f.item(&a)).await == ServiceInstanceState::Stopped }).await;
    ensure_run_item_state(&f.item(&a), RunItemTargetState::Running).await.unwrap();
    assert!(f.record(&a).is_some_and(|r| r.alive()));
    for config in [&a, &b] {
        f.instance(config).stop().await.unwrap();
    }
}

/// No weights in the named store, or chunks that are not files of this node: the deploy fails, says why, and is not
/// tried again right away.
#[tokio::test]
async fn weights_the_named_store_lacks_fail_the_deploy_with_a_reason() {
    let f = fixture().await;
    let (absent, _) = DirObject::new(Some("model".to_string())).gen_obj_id().map(|(id, body)| (id.to_string(), body)).unwrap();
    let mut other = DirObject::new(Some("model".to_string()));
    other.add_file("model.gguf".to_string(), serde_json::to_value(FileObject::new("model.gguf".into(), 3, chunk_of(b"abc").to_string())).unwrap(), 3).unwrap();
    let absent = if absent == other.gen_obj_id().unwrap().0.to_string() { unreachable!() } else { other.gen_obj_id().unwrap().0.to_string() };
    let config = model_config("lost", &absent, free_port(), ServiceInstanceState::Started);
    let item = f.item(&config);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("the deploy to fail", 20, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Failed) }).await;
    let report = f.report(&config).unwrap();
    assert_eq!(report.failure, Some(ModelFailure::Deploy));
    let reason = report.reason.unwrap();
    assert!(reason.contains("not complete in this node's named store"), "{reason}");
    let observed = f.instance(&config).observe().await.unwrap();
    assert_eq!(observed.state, ServiceInstanceState::NotExist);
    assert_eq!(observed.deployment_error.unwrap().code, ERR_DEPLOY);
    let again = ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap_err().to_string();
    assert!(again.contains("not complete"), "backs off with the reason: {again}");
    assert!(f.record(&config).is_none());

    let copied = f.weights("copied", &[("model.gguf", b"chunks in the store, no file")], false).await;
    let config = model_config("copied", &copied, free_port(), ServiceInstanceState::Stopped);
    ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
    until("the deploy to fail", 20, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Failed) }).await;
    let reason = f.report(&config).unwrap().reason.unwrap();
    assert!(reason.contains("is not linked to a file on this node"), "{reason}");
}

/// A Linux build loads the `lib/` ext-model-loader carries (libgomp), after its other items' `bin/`; elsewhere, and for the test
/// engine (no items), nothing is added.
#[test]
fn a_linux_build_loads_the_library_ext_model_loader_carries() {
    let tools = Path::new("/t");
    let cuda = [PathBuf::from("/t/online/llama-cuda13"), PathBuf::from("/t/online/cudart-cuda13")];
    assert_eq!(build_lib_dirs(tools, "linux-x86_64", &cuda), vec![PathBuf::from("/t/online/cudart-cuda13/bin"), PathBuf::from("/t/store/ext-model-loader/lib")]);
    assert_eq!(build_lib_dirs(tools, "linux-aarch64", &cuda[..1]), vec![PathBuf::from("/t/store/ext-model-loader/lib")]);
    assert!(build_lib_dirs(tools, "darwin-arm64", &[PathBuf::from("/t/online/llama-metal")]).is_empty());
    assert!(build_lib_dirs(tools, "linux-x86_64", &[]).is_empty());
}

/// A probe holds for its items' versions and ext-model-loader's: a build that failed for want of a library is probed again once
/// an ext-model-loader that carries it is installed.
#[test]
fn a_probe_holds_for_the_items_and_the_package_version() {
    let item = |i: &str| (i == "llama-cpu").then(|| "b12774".to_string());
    let before = build_versions(&["llama-cpu"], item, Some("1.1.0"));
    assert_eq!(before, vec!["llama-cpu@b12774".to_string(), "ext-model-loader@1.1.0".to_string()]);
    assert_ne!(before, build_versions(&["llama-cpu"], item, Some("1.1.1")));
    assert!(build_versions(&[], item, Some("1.1.1")).is_empty(), "the test engine has no items");
}

/// An uninstalled instance is not deployed again: its entry stays in the node config, stopped and carrying the
/// removal, after the uninstall deleted its weights. (Mac DV: the deleted MLX variant failed a deploy every round.)
#[tokio::test]
async fn an_uninstalled_instance_is_not_deployed() {
    let f = fixture().await;
    let cydir = f.weights("gone", &[("model.gguf", b"weights of gone")], true).await;
    let mut config = model_config("gone", &cydir, free_port(), ServiceInstanceState::Stopped);
    config.removal = Some(buckyos_api::AppRemovalRequest {
        task_id: "uninstall-1".to_string(),
        data_disposition: buckyos_api::AppDataDisposition::Delete,
        requested_at: 0,
    });
    ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(f.report(&config).is_none(), "nothing deployed, nothing reported");
    assert!(f.env.deploys.lock().unwrap().is_empty());

    config.removal = None;
    ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
    until("deployed", 20, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Deployed) }).await;
}

/// Weights still arriving are no failure to back off from: once the named store has them, the next round deploys
/// instead of waiting out the backoff. (Mac DV: a model deleted and installed again waited four minutes, because the
/// deleted instance had kept failing on its removed weights and the new install inherited its backoff.)
#[tokio::test]
async fn weights_that_arrive_end_the_backoff() {
    let f = fixture().await;
    let files: &[(&str, &[u8])] = &[("model.gguf", b"weights of late")];
    // The same cydir, its objects in another store only: not yet in this node's.
    let elsewhere = fixture().await;
    let cydir = elsewhere.weights("late", files, true).await;
    let config = model_config("late", &cydir, free_port(), ServiceInstanceState::Stopped);
    let item = f.item(&config);
    ensure_run_item_state(&item, RunItemTargetState::Stopped).await.unwrap();
    until("the deploy to fail", 20, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Failed) }).await;
    let again = ensure_run_item_state(&item, RunItemTargetState::Stopped).await.unwrap_err().to_string();
    assert!(again.contains("not complete"), "still missing: backs off with the reason: {again}");

    assert_eq!(f.weights("late", files, true).await, cydir);
    ensure_run_item_state(&item, RunItemTargetState::Stopped).await.unwrap();
    until("deployed", 20, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Deployed) }).await;
}

/// Owner 12-04 (TODO §7.1 item 7): a failure whose reason may no longer hold is not waited out. Installing or upgrading
/// ext-model-loader ends a failed deploy's backoff, as a new detection does (local DV: a node without the package
/// failed every deploy, and waited up to ten minutes after the package was installed).
#[tokio::test]
async fn an_ext_model_loader_install_ends_the_deploy_backoff() {
    let f = fixture().await;
    let copied = f.weights("copied", &[("model.gguf", b"chunks in the store, no file")], false).await;
    let config = model_config("copied", &copied, free_port(), ServiceInstanceState::Stopped);
    let item = f.item(&config);
    ensure_run_item_state(&item, RunItemTargetState::Stopped).await.unwrap();
    until("the deploy to fail", 20, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Failed) }).await;
    let again = ensure_run_item_state(&item, RunItemTargetState::Stopped).await.unwrap_err().to_string();
    assert!(again.contains("is not linked"), "backs off with the reason: {again}");

    install_package(&f.env.tools_root(), EXT_MODEL_LOADER_PACKAGE_ID, "1.0.1", &current_platform(), &[]);
    ensure_run_item_state(&item, RunItemTargetState::Stopped).await.expect("deployed again at once, not backing off");
    until("the deploy to fail again", 20, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Failed) }).await;
    let again = ensure_run_item_state(&item, RunItemTargetState::Stopped).await.unwrap_err().to_string();
    assert!(again.contains("is not linked"), "the same package: backs off again: {again}");
}

/// An engine that dies while loading is a start failure: reported with its log, never started again while the target
/// stays started; once stopped, the next start is a fresh one.
#[tokio::test]
async fn a_crash_on_start_is_reported_and_not_restarted() {
    let f = fixture().await;
    let cydir = f.weights("bad", &[("model.gguf", b"weights of bad")], true).await;
    let port = free_port();
    let started = model_config("bad", &cydir, port, ServiceInstanceState::Started);
    f.knobs(serde_json::json!({"bad": {"startup_ms": 200, "crash_on_start": true}}));
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    let pid = f.record(&started).unwrap().pid;
    until("the crash", 20, || async { gone(pid) }).await;

    let observed = f.instance(&started).observe().await.unwrap();
    assert_eq!((observed.state, observed.health), (ServiceInstanceState::Exited, DeploymentHealth::Unhealthy));
    let failure = observed.deployment_error.unwrap();
    assert_eq!(failure.code, ERR_START);
    assert!(failure.message.contains("crashing on start"), "{}", failure.message);
    let report = f.report(&started).unwrap();
    assert_eq!((report.state, report.failures, report.failure), (ModelNodeState::Failed, 1, Some(ModelFailure::Start)));
    assert!(report.reason.unwrap().contains("before it was ready"));
    for _ in 0..3 {
        assert!(ensure_run_item_state(&item, RunItemTargetState::Running).await.is_err());
        assert!(f.record(&started).is_none(), "not started again");
    }
    assert_eq!(f.report(&started).unwrap().failures, 1);
    assert_eq!(item.app_loader.native_failure().unwrap().code, ERR_START);

    let stopped = with_target(&started, ServiceInstanceState::Stopped);
    ensure_run_item_state(&f.item(&stopped), RunItemTargetState::Stopped).await.unwrap();
    assert_eq!(state(&f.item(&stopped)).await, ServiceInstanceState::Stopped);
    f.knobs(serde_json::json!({}));
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    let report = f.report(&started).unwrap();
    assert_eq!((report.failures, report.failure), (0, None));
    f.instance(&started).stop().await.unwrap();
}

/// A crash after ready backs off and starts again, as a native app does: the report says the engine exited (not that
/// it failed to start, which `local-models` would give up on), then shows the new run.
#[tokio::test]
async fn a_crash_while_running_restarts_after_the_backoff() {
    let f = fixture().await;
    let cydir = f.weights("flaky", &[("model.gguf", b"weights of flaky")], true).await;
    let port = free_port();
    let started = model_config("flaky", &cydir, port, ServiceInstanceState::Started);
    f.knobs(serde_json::json!({"flaky": {"crash_in_request": true}}));
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    let first_start = f.report(&started).unwrap().last_start_at;
    let pid = f.record(&started).unwrap().pid;
    assert!(chat(port, "key-of-flaky").await.is_none(), "it died in the request");
    until("the crash", 20, || async { gone(pid) }).await;
    let observed = f.instance(&started).observe().await.unwrap();
    assert_eq!(observed.deployment_error.unwrap().code, ERR_EXITED);
    let report = f.report(&started).unwrap();
    assert_eq!((report.state, report.failure), (ModelNodeState::Failed, Some(ModelFailure::Exited)));
    let backoff = ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap_err().to_string();
    assert!(backoff.contains("starts again in"), "{backoff}");
    assert_eq!(f.report(&started).unwrap().failure, Some(ModelFailure::Exited), "still an exit while it backs off");
    let mut updated = started.clone();
    updated.deployment.spec_generation += 1;
    assert!(f.item(&updated).app_loader.native_failure().is_none(), "another deployment did not crash (#976)");
    assert_eq!(state(&f.item(&updated)).await, ServiceInstanceState::Stopped, "and may start at once");
    f.knobs(serde_json::json!({}));
    until("the restart", 15, || async { ensure_run_item_state(&item, RunItemTargetState::Running).await.is_ok() && f.record(&started).is_some() }).await;
    let report = f.report(&started).unwrap();
    assert!(matches!(report.state, ModelNodeState::Starting | ModelNodeState::Ready) && report.failure.is_none(), "{report:?}");
    assert!(report.last_start_at > first_start, "a new run: {report:?}");
    until("ready again", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    assert_eq!(f.report(&started).unwrap().state, ModelNodeState::Ready);
    f.instance(&started).stop().await.unwrap();
}

/// An instance that left this node (uninstalled, or rebound elsewhere while stopped) loses its engine, its state and
/// its report; uninstalling does the same and leaves the weights.
#[tokio::test]
async fn an_instance_that_left_the_node_is_stopped_and_forgotten() {
    let f = fixture().await;
    let cydir = f.weights("gone", &[("model.gguf", b"weights of gone")], true).await;
    let started = model_config("gone", &cydir, free_port(), ServiceInstanceState::Started);
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    let pid = f.record(&started).unwrap().pid;
    sweep(&f.env, "ood1", &[started.clone()]).await;
    assert!(!gone(pid), "still on the node: untouched");
    sweep(&f.env, "ood1", &[]).await;
    assert!(gone(pid));
    assert!(f.report(&started).is_none() && f.record(&started).is_none());
    assert!(f.instance(&started).load().deployed.is_none());

    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    let pid = f.record(&started).unwrap().pid;
    assert!(f.instance(&started).remove().await.is_empty());
    assert!(gone(pid) && f.report(&started).is_none());
    assert!(f.root.join("weights/gone/model.gguf").is_file(), "the weights belong to the installer");
}

/// An engine record of another node_daemon whose engine still runs (possible on macOS): that engine is stopped and the
/// instance starts once, bound to this node_daemon.
#[cfg(unix)]
#[tokio::test]
async fn an_engine_of_an_earlier_node_daemon_is_replaced_not_doubled() {
    let f = fixture().await;
    let cydir = f.weights("left", &[("model.gguf", b"weights of left")], true).await;
    let port = free_port();
    let started = model_config("left", &cydir, port, ServiceInstanceState::Started);
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;

    use std::os::unix::process::CommandExt;
    let mut old = std::process::Command::new(stub()).args(["--port", &port.to_string(), "--alias", "left"]).stdout(std::process::Stdio::null()).process_group(0).spawn().unwrap();
    let old_pid = old.id() as i32;
    let identity = crate::service_pkg::read_process_identity(old_pid).unwrap();
    let record = process::EngineRecord {
        pid: old_pid,
        start_time: identity.start_time,
        owner_pid: 1,
        owner_start: 0,
        app_id: "left".into(),
        engine: ENGINE_TEST.into(),
        backend: BACKEND_CPU.into(),
        port,
        started_at: 1,
        ready_at: 1,
        log: f.root.join("old.log"),
    };
    process::save_record(&f.env.engines_dir(), &started.node_execution_spec.app_instance_id.runtime_key(), &record).unwrap();
    assert_eq!(state(&item).await, ServiceInstanceState::Stopped, "not this node_daemon's: stopped and forgotten");
    let _ = old.wait();
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    let new = f.record(&started).unwrap();
    assert!(new.owned() && new.pid != old_pid);
    assert_eq!(f.report(&started).unwrap().failures, 0, "not a crash");
    until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    f.instance(&started).stop().await.unwrap();
}

const HELPER_ENV: &str = "MODEL_RUNTIME_TEST_HELPER";

/// Not a test: the node_daemon that gets killed in `an_engine_dies_with_a_killed_node_daemon_and_starts_once_after`.
#[tokio::test]
#[ignore = "run by another test"]
async fn helper_node_daemon_that_gets_killed() {
    let Ok(args) = std::env::var(HELPER_ENV) else {
        return;
    };
    let [root, cydir, port]: [&str; 3] = args.split('|').collect::<Vec<_>>().try_into().unwrap();
    let env = ModelEnv::new(PathBuf::from(root), Arc::new(MemZone::default()), Some(stub()), Some(host(&current_platform(), vec![])));
    let config = model_config("orphan", cydir, port.parse().unwrap(), ServiceInstanceState::Started);
    ModelInstance::new(&env, &config).start().await.unwrap();
    fs::write(Path::new(root).join("helper.started"), "").unwrap();
    tokio::time::sleep(Duration::from_secs(120)).await;
}

/// A killed node_daemon takes its engine with it (the parent-death signal); the next one finds the record of a dead
/// engine, does not count it as a crash, and starts one engine.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_engine_dies_with_a_killed_node_daemon_and_starts_once_after() {
    let f = fixture().await;
    let cydir = f.weights("orphan", &[("model.gguf", b"weights of orphan")], true).await;
    let port = free_port();
    let started = model_config("orphan", &cydir, port, ServiceInstanceState::Started);
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;

    let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "model_runtime::tests::helper_node_daemon_that_gets_killed", "--ignored", "--nocapture", "--test-threads=1"])
        .env(HELPER_ENV, format!("{}|{cydir}|{port}", f.root.display()))
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until("the helper's engine", 60, || async { f.root.join("helper.started").exists() }).await;
    let engine = f.record(&started).unwrap();
    assert_eq!(engine.owner_pid, helper.id() as i32);
    assert!(engine.alive());
    helper.kill().unwrap();
    let _ = helper.wait();
    until("the engine to die with it", 10, || async { !engine.alive() }).await;

    assert_eq!(state(&item).await, ServiceInstanceState::Stopped);
    assert!(f.record(&started).is_none());
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    let port_arg = port.to_string();
    let engines = fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| fs::read(entry.path().join("cmdline")).ok())
        .filter(|cmdline| {
            let args: Vec<String> = cmdline.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
            args.first().is_some_and(|a| a.ends_with("model_engine_stub")) && args.contains(&port_arg)
        })
        .count();
    assert_eq!(engines, 1, "one engine on port {port}");
    assert_eq!(f.report(&started).unwrap().failures, 0);
    f.instance(&started).stop().await.unwrap();
}

/// Where a real engine test runs: system memory, unless `MODEL_RUNTIME_DEVICE` names a GPU the build lists (`CUDA0`,
/// `Vulkan0`), as node_daemon names the one it chose; `MODEL_RUNTIME_LIB_DIRS` (a path list) is what the build's online
/// items add to the library path, the CUDA runtime's dir for a CUDA build. The third value is the build's backend.
fn real_engine_target() -> (Vec<PathBuf>, EngineDeviceArg, &'static str) {
    let lib_dirs = std::env::var_os("MODEL_RUNTIME_LIB_DIRS").map(|dirs| std::env::split_paths(&dirs).collect()).unwrap_or_default();
    match std::env::var("MODEL_RUNTIME_DEVICE") {
        Ok(name) => {
            let backend = if name.starts_with("CUDA") { BACKEND_CUDA } else { BACKEND_VULKAN };
            (lib_dirs, EngineDeviceArg::Named(name), backend)
        }
        Err(_) => (lib_dirs, EngineDeviceArg::None, BACKEND_CPU),
    }
}

/// The real thing: the CPU build of llama-server through the launcher, with the 0.8B GGUF. By hand:
/// `cargo test -p node_daemon real_llama_server -- --ignored --nocapture --test-threads=1`
/// (`MODEL_RUNTIME_LLAMA_SERVER` / `MODEL_RUNTIME_GGUF` override the defaults below; a GPU build with
/// `MODEL_RUNTIME_DEVICE`, see `real_engine_target`).
#[tokio::test]
#[ignore = "needs llama-server b12774 and a GGUF on this machine"]
async fn real_llama_server_runs_through_the_launcher() {
    let binary = std::env::var_os("MODEL_RUNTIME_LLAMA_SERVER").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from("/tmp/claude-1000/-home-lzc-projects/4b183a6c-bbf5-4ae8-885d-11dd11eaa6c2/scratchpad/dl/llama-cpu/llama-b12774/llama-server")
    });
    let gguf_dir = std::env::var_os("MODEL_RUNTIME_GGUF").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/home/lzc/projects/local_models/gguf/qwen3.5-0.8b-q4_0"));
    let model = fs::read_dir(&gguf_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "gguf") && !p.file_name().unwrap().to_string_lossy().starts_with("mmproj"))
        .expect("a GGUF");
    let dir = tempfile::tempdir().unwrap();
    let launcher = llama::LlamaCpp;

    let (lib_dirs, device, backend) = real_engine_target();
    let listed = process::run_to_end(&launcher.list_devices(&binary, &lib_dirs), Duration::from_secs(60)).await.unwrap();
    let devices = launcher.parse_devices(&listed);
    println!("--list-devices: {devices:?}");
    if let EngineDeviceArg::Named(name) = &device {
        assert!(devices.iter().any(|d| &d.name == name), "{name} is not among {devices:?}");
    }

    let key_file = dir.path().join("engine.key");
    fs::write(&key_file, "real-key").unwrap();
    let port = free_port();
    let log = dir.path().join("logs/real.log");
    let command = launcher.command(&LaunchSpec {
        binary: &binary,
        lib_dirs: &lib_dirs,
        model: &model,
        mmproj: None,
        port,
        api_key_file: &key_file,
        api_key: "real-key",
        home: dir.path(),
        alias: "qwen3.5-0.8b",
        ctx_size: 2048,
        parallel: 1,
        device,
        mode: ModelMode::Chat,
        root: dir.path(),
    });
    let identity = process::spawn_bound(&command, &log).unwrap();
    let began = Instant::now();
    let mut saw_loading = false;
    loop {
        match launcher.readiness(port).await {
            Readiness::Ready => break,
            Readiness::Loading => saw_loading = true,
            Readiness::NotListening => {}
        }
        assert!(crate::service_pkg::process_identity_is_current(&identity), "llama-server exited: {}", log_tail(&log));
        assert!(began.elapsed() < Duration::from_secs(180), "not ready in 180s");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("ready in {:?} (saw loading: {saw_loading})", began.elapsed());
    let secret = "zebra-quokka-7731";
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(120)).build().unwrap();
    let body = serde_json::json!({"model": "qwen3.5-0.8b", "max_tokens": 16, "chat_template_kwargs": {"enable_thinking": false},
        "messages": [{"role": "user", "content": format!("Say only the word yes. {secret}")}]});
    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let denied = client.post(&url).json(&body).send().await.unwrap();
    assert_eq!(denied.status().as_u16(), 401);
    let answer: serde_json::Value = client.post(&url).bearer_auth("real-key").json(&body).send().await.unwrap().json().await.unwrap();
    println!("answer: {}", answer["choices"][0]["message"]["content"]);
    assert_eq!(answer["model"], "qwen3.5-0.8b");
    let rss = detect::measure_process_mb(identity.pid, backend).await.unwrap();
    println!("resident: {} MiB (GPU part: {:?})", rss.mb, rss.gpu_mb);
    crate::service_pkg::stop_process_tree_bounded(identity.pid, launcher.stop_grace()).await.unwrap();
    assert!(gone(identity.pid));
    let text = fs::read_to_string(&log).unwrap();
    assert!(!text.contains(secret) && !text.contains("real-key"), "the log holds no request body and no key");
}

/// Qwen3-TTS on the CPU build of llama-server through the launcher: the 0.6B Base clones a reference recording, the
/// key is required, and the log has neither the text, the transcript nor the recording. By hand:
/// `cargo test -p node_daemon real_llama_server_speaks -- --ignored --nocapture --test-threads=1`
/// (`MODEL_RUNTIME_LLAMA_SERVER`, `MODEL_RUNTIME_TTS_GGUF` (the dir of the talker and its `mmproj-`),
/// `MODEL_RUNTIME_TTS_REF` (a WAV) and `MODEL_RUNTIME_TTS_REF_TEXT` override the defaults below; a GPU build with
/// `MODEL_RUNTIME_DEVICE`, see `real_engine_target`).
#[tokio::test]
#[ignore = "needs llama-server b12774, the Qwen3-TTS GGUFs and a reference WAV on this machine"]
async fn real_llama_server_speaks_with_a_reference_voice() {
    let var = |name: &str, default: &str| std::env::var_os(name).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(default));
    let binary = var("MODEL_RUNTIME_LLAMA_SERVER", "/tmp/claude-1000/-home-lzc-projects/4b183a6c-bbf5-4ae8-885d-11dd11eaa6c2/scratchpad/dl/llama-cpu/llama-b12774/llama-server");
    let gguf_dir = var("MODEL_RUNTIME_TTS_GGUF", "/home/lzc/projects/local_models/tts-gguf/run1-0.6b");
    let reference = var("MODEL_RUNTIME_TTS_REF", "/home/lzc/projects/local_models/tts-test/ref_made.wav");
    let transcript = std::env::var("MODEL_RUNTIME_TTS_REF_TEXT").unwrap_or_else(|_| {
        "Good morning. This is a short recording of my own voice, read slowly and clearly, so that the system can learn how I sound.".to_string()
    });
    let ggufs: Vec<PathBuf> = fs::read_dir(&gguf_dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "gguf")).collect();
    let is_mmproj = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().starts_with("mmproj");
    let model = ggufs.iter().find(|p| !is_mmproj(p)).expect("the talker GGUF");
    let mmproj = ggufs.iter().find(|p| is_mmproj(p)).expect("the mmproj GGUF");
    let dir = tempfile::tempdir().unwrap();
    let launcher = llama::LlamaCpp;
    let (lib_dirs, device, backend) = real_engine_target();
    let key_file = dir.path().join("engine.key");
    fs::write(&key_file, "real-key").unwrap();
    let port = free_port();
    let log = dir.path().join("logs/tts.log");
    let command = launcher.command(&LaunchSpec {
        binary: &binary,
        lib_dirs: &lib_dirs,
        model,
        mmproj: Some(mmproj),
        port,
        api_key_file: &key_file,
        api_key: "real-key",
        home: dir.path(),
        alias: "qwen3-tts-12hz-0.6b-base",
        ctx_size: 4096,
        parallel: 1,
        device,
        mode: ModelMode::Tts,
        root: dir.path(),
    });
    let identity = process::spawn_bound(&command, &log).unwrap();
    let began = Instant::now();
    while launcher.readiness(port).await != Readiness::Ready {
        assert!(crate::service_pkg::process_identity_is_current(&identity), "llama-server exited: {}", log_tail(&log));
        assert!(began.elapsed() < Duration::from_secs(180), "not ready in 180s");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("ready in {:?}", began.elapsed());
    let recording = fs::read(&reference).unwrap();
    use base64::Engine as _;
    let recording_b64 = base64::engine::general_purpose::STANDARD.encode(&recording);
    let text = "The quick brown fox, zebra-quokka-7731, jumps over the lazy dog.";
    let body = serde_json::json!({"model": "qwen3-tts-12hz-0.6b-base", "input": text, "lang": "en", "response_format": "wav", "seed": 42,
        "speaker_ref_b64": recording_b64, "speaker_ref_text": transcript});
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(600)).build().unwrap();
    let url = format!("http://127.0.0.1:{port}/v1/audio/speech");
    assert_eq!(client.post(&url).json(&body).send().await.unwrap().status().as_u16(), 401);
    let started = Instant::now();
    let response = client.post(&url).bearer_auth("real-key").json(&body).send().await.unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let wav = response.bytes().await.unwrap();
    let elapsed = started.elapsed();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    let rate = u32::from_le_bytes(wav[24..28].try_into().unwrap());
    let seconds = (wav.len() - 44) as f64 / (rate as f64 * 2.0);
    println!("{seconds:.2}s of {rate} Hz audio in {elapsed:?} (real-time factor {:.2})", elapsed.as_secs_f64() / seconds);
    assert_eq!(rate, 24_000);
    assert!(seconds > 1.5, "{seconds}");
    let footprint = detect::measure_process_mb(identity.pid, backend).await.unwrap();
    println!("resident: {} MiB (GPU part: {:?})", footprint.mb, footprint.gpu_mb);
    crate::service_pkg::stop_process_tree_bounded(identity.pid, launcher.stop_grace()).await.unwrap();
    assert!(gone(identity.pid));
    let logged = fs::read_to_string(&log).unwrap();
    assert!(!logged.contains("zebra-quokka-7731"), "no text in the log");
    assert!(!logged.contains("learn how I sound"), "no transcript in the log");
    assert!(!logged.contains(&recording_b64[..64]) && !logged.contains("real-key"), "no recording and no key in the log");
}

#[tokio::test]
async fn weights_are_found_through_local_links() {
    let f = fixture().await;
    let cydir = f.weights("w", &[("model.gguf", b"weights of w"), ("mmproj.gguf", b"projector of w")], true).await;
    let mut config = model_config("w", &cydir, 1, ServiceInstanceState::Stopped);
    let spec = config.model.as_mut().unwrap().spec.as_mut().unwrap();
    spec.files.push(ModelFile { role: MODEL_FILE_ROLE_MMPROJ.to_string(), name: "mmproj.gguf".to_string() });
    let files = weights::locate(&f.store, spec).await.unwrap();
    assert_eq!(files.model, f.root.join("weights/w/model.gguf"));
    assert_eq!(files.mmproj, Some(f.root.join("weights/w/mmproj.gguf")));
}

/// A directory format is its whole `cydir`: every file at its relative path under one root, subdirectories too.
#[tokio::test]
async fn directory_weights_are_one_root() {
    let f = fixture().await;
    let files: &[(&str, &[u8])] = &[("config.json", b"{}"), ("model.safetensors", b"tensors"), ("tokenizer.json", b"tok")];
    let nested = f.weights("mlx/sub", &[("a.json", b"nested")], true).await;
    let mut dir = DirObject::new(Some("model".to_string()));
    for (file, bytes) in files {
        let path = f.root.join("weights/mlx").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        let chunk = chunk_of(bytes);
        let (qcid, metadata) = ndn_lib::calculate_qcid_from_file_with_metadata(&path).await.unwrap();
        let info = ChunkLocalInfo::new(path.to_string_lossy().to_string(), qcid.to_string(), &metadata, None);
        f.store.add_chunk_by_link_to_local_file(&chunk, bytes.len() as u64, &info).await.unwrap();
        let object = FileObject::new(file.to_string(), bytes.len() as u64, chunk.to_string());
        let (file_id, file_body) = ndn_lib::NamedObject::gen_obj_id(&object);
        f.store.put_object(&file_id, &file_body).await.unwrap();
        dir.add_file(file.to_string(), serde_json::to_value(&object).unwrap(), bytes.len() as u64).unwrap();
    }
    dir.add_directory("sub".to_string(), ObjId::new(&nested).unwrap(), 6).unwrap();
    let (id, body) = dir.gen_obj_id().unwrap();
    f.store.put_object(&id, &body).await.unwrap();

    let mut config = model_config("mlx", &id.to_string(), 1, ServiceInstanceState::Stopped);
    let spec = config.model.as_mut().unwrap().spec.as_mut().unwrap();
    spec.format = MODEL_FORMAT_MLX.to_string();
    spec.files.clear();
    let found = weights::locate(&f.store, spec).await.unwrap();
    assert_eq!((found.model, found.mmproj), (f.root.join("weights/mlx"), None));

    // `sub` is linked somewhere else: not one directory.
    let elsewhere = f.weights("other", &[("a.json", b"elsewhere")], true).await;
    let mut split = DirObject::new(Some("model".to_string()));
    split.add_file("config.json".to_string(), serde_json::to_value(FileObject::new("config.json".into(), 2, chunk_of(b"{}").to_string())).unwrap(), 2).unwrap();
    split.add_directory("sub".to_string(), ObjId::new(&elsewhere).unwrap(), 9).unwrap();
    let (split_id, split_body) = split.gen_obj_id().unwrap();
    f.store.put_object(&split_id, &split_body).await.unwrap();
    spec.content = split_id.to_string();
    let error = weights::locate(&f.store, spec).await.unwrap_err();
    assert!(error.contains("not at that path") || error.contains("more than one directory"), "{error}");
}

/// A new run reports only its own measurement: from its start until it is ready there is none, so `local-models`
/// never pairs the new allocation with the last run's memory (W0-6).
#[tokio::test]
async fn a_restart_reports_no_measurement_of_the_last_run() {
    let f = fixture().await;
    let cydir = f.weights("m", &[("model.gguf", b"weights of m")], true).await;
    let started = model_config("m", &cydir, free_port(), ServiceInstanceState::Started);
    let stopped = with_target(&started, ServiceInstanceState::Stopped);
    f.knobs(serde_json::json!({"m": {"claimed_mb": 40}}));
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    assert!(f.report(&started).unwrap().measured_mb.unwrap() >= 40);
    ensure_run_item_state(&f.item(&stopped), RunItemTargetState::Stopped).await.unwrap();

    f.knobs(serde_json::json!({"m": {"startup_ms": 3000}}));
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    let report = f.report(&started).unwrap();
    assert_eq!((report.state, report.measured_mb), (ModelNodeState::Starting, None), "the last run's 40 MiB is gone");
    until("ready again", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    let measured = f.report(&started).unwrap().measured_mb.unwrap();
    assert!(measured < 40, "this run's own: {measured}");
    f.instance(&started).stop().await.unwrap();
}

/// An engine takes more memory after its first requests (the TTS codec and the vision encoder make their buffers on
/// first use). The run keeps its largest reading, so the next run reserves the memory the model really needs, not
/// what it had while idle.
#[tokio::test]
async fn the_run_keeps_its_largest_memory_reading() {
    let f = fixture().await;
    let cydir = f.weights("m", &[("model.gguf", b"weights of m")], true).await;
    let port = free_port();
    let started = model_config("m", &cydir, port, ServiceInstanceState::Started);
    f.knobs(serde_json::json!({"m": {"claimed_mb": 20, "request_mb": 160}}));
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    let ready = f.report(&started).unwrap();
    let idle = ready.measured_mb.unwrap();
    assert!(idle < 160, "idle: {idle}");
    assert!(ready.measured_at >= ready.last_ready_at && ready.last_ready_at > 0, "a reading says when it was taken: {ready:?}");

    let asked_at = buckyos_get_unix_timestamp();
    assert_eq!(chat(port, "key-of-m").await.unwrap().0, 200);
    until("the larger reading", 10, || async {
        f.instance(&started).observe().await.unwrap();
        f.report(&started).unwrap().measured_mb.unwrap() >= idle + 160
    })
    .await;
    assert!(f.report(&started).unwrap().measured_at >= asked_at, "read after the request");
    // A reading that changes nothing still moves `measured_at`, at most every MEASURED_REFRESH_SECS: `local-models`
    // lowers a reservation only on a reading taken after the model was last used.
    f.instance(&started).update(|m| m.report.measured_at = 1);
    f.instance(&started).observe().await.unwrap();
    assert!(f.report(&started).unwrap().measured_at >= asked_at);
    f.instance(&started).stop().await.unwrap();
}

/// DV (N8): this node's named store reads a weight chunk by its id. Needs a Zone with model weights installed:
/// `LM_DV_CHUNK=mix256:… [BUCKYOS_ROOT=/opt/buckyos] cargo test -p node_daemon zone_named_store -- --ignored --nocapture`
/// (a chunk id from the store's `chunk_items` whose `local_path` is under `data/cache/local-models/weights/`).
#[tokio::test]
#[ignore]
async fn zone_named_store_reads_a_weight_chunk_by_id() {
    use std::collections::HashMap;
    use std::io::{Read, Seek, SeekFrom};
    let chunk = std::env::var("LM_DV_CHUNK").expect("LM_DV_CHUNK=<chunk id>");
    let root = PathBuf::from(std::env::var("BUCKYOS_ROOT").unwrap_or_else(|_| "/opt/buckyos".into()));
    let store = named_store::NamedDataMgr::get_store_mgr(&root.join("storage").join("named_store.json"), &HashMap::new())
        .await
        .expect("open the Zone's named store");
    let chunk_id = ChunkId::new(&chunk).unwrap();
    let data = store.get_chunk_data(&chunk_id).await.expect("read the chunk by id");
    assert_eq!(Some(data.len() as u64), chunk_id.get_length(), "length in the id");
    let again = ndn_lib::ChunkHasher::new(Some(chunk_id.chunk_type.to_string().as_str()))
        .unwrap()
        .calc_mix_chunk_id_from_bytes(&data)
        .unwrap();
    assert_eq!(again.to_string(), chunk_id.to_string(), "the bytes hash back to the id");
    // The same bytes sit in the weight file at the Local Link's range.
    let (state, _) = store.query_chunk_state(&chunk_id).await.unwrap();
    println!("{chunk}: {} bytes read by id, hash checks; state {state:?}", data.len());
    if let named_store::ChunkStoreState::LocalLink(info) = state {
        let mut file = std::fs::File::open(&info.path).unwrap();
        let range = info.range.clone().expect("a range");
        file.seek(SeekFrom::Start(range.start)).unwrap();
        let mut on_disk = vec![0u8; (range.end - range.start) as usize];
        file.read_exact(&mut on_disk).unwrap();
        assert!(on_disk == data, "the file range holds the same bytes");
        println!("  = {} [{}..{})", info.path, range.start, range.end);
    }
}

/// A weights `cydir` this node's named store does not have.
fn absent_cydir() -> String {
    let mut other = DirObject::new(Some("model".to_string()));
    other.add_file("model.gguf".to_string(), serde_json::to_value(FileObject::new("model.gguf".into(), 3, chunk_of(b"abc").to_string())).unwrap(), 3).unwrap();
    other.gen_obj_id().unwrap().0.to_string()
}

/// Asked to start before its deploy is done, an instance says why it cannot: still deploying (no failure), or the
/// deploy failed (a deploy failure, which `local-models` fails its requests on at once, whenever they were made).
#[tokio::test]
async fn a_start_before_the_deploy_is_done_says_why() {
    let f = fixture().await;
    let cydir = f.weights("early", &[("model.gguf", b"weights of early")], true).await;
    let early = model_config("early", &cydir, free_port(), ServiceInstanceState::Started);
    let lock = f.env.engine_lock(ENGINE_TEST);
    let held = lock.lock().await;
    ensure_run_item_state(&f.item(&early), RunItemTargetState::Running).await.unwrap();
    let error = f.instance(&early).start().await.unwrap_err().to_string();
    assert!(error.contains("not deployed"), "{error}");
    let report = f.report(&early).unwrap();
    assert_eq!((report.state, report.failure), (ModelNodeState::Deploying, None), "deploying is no failure");
    drop(held);
    until("deployed", 20, || async { f.report(&early).is_some_and(|r| r.state == ModelNodeState::Deployed) }).await;

    let lost = model_config("lost", &absent_cydir(), free_port(), ServiceInstanceState::Started);
    ensure_run_item_state(&f.item(&lost), RunItemTargetState::Running).await.unwrap();
    until("the deploy to fail", 20, || async { f.report(&lost).is_some_and(|r| r.state == ModelNodeState::Failed) }).await;
    let error = f.instance(&lost).start().await.unwrap_err().to_string();
    assert!(error.contains("not complete"), "the deploy's reason: {error}");
    let report = f.report(&lost).unwrap();
    assert_eq!((report.state, report.failure), (ModelNodeState::Failed, Some(ModelFailure::Deploy)));
    assert!(report.reason.unwrap().contains("not complete"));
    assert!(f.record(&lost).is_none());
}

/// A start failure holds while the target stays started, unless the model was asked for again since: `local-models`
/// may set the spec running again (a new `requested_at`) before this node saw its target stopped, and the node config
/// carries no `requested_at` (K7).
#[tokio::test]
async fn a_new_request_starts_an_instance_whose_start_failed() {
    let f = fixture().await;
    let cydir = f.weights("again", &[("model.gguf", b"weights of again")], true).await;
    let started = model_config("again", &cydir, free_port(), ServiceInstanceState::Started);
    f.knobs(serde_json::json!({"again": {"startup_ms": 200, "crash_on_start": true}}));
    let item = f.item(&started);
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    until("deployed", 20, || async { state(&item).await == ServiceInstanceState::Stopped }).await;
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    let pid = f.record(&started).unwrap().pid;
    until("the crash", 20, || async { gone(pid) }).await;
    assert_eq!(f.instance(&started).observe().await.unwrap().state, ServiceInstanceState::Exited);
    let failed_at = f.report(&started).unwrap().updated_at;
    f.knobs(serde_json::json!({}));

    let identity = &started.node_execution_spec.app_instance_id;
    let spec_key = user_app_spec_key(identity.owner_user_id(), identity.app_id());
    let asked = |at: u64| serde_json::json!({"model": {"requested_at": at}}).to_string();
    f.zone.set(&spec_key, &asked(failed_at - 1)).await.unwrap();
    assert!(ensure_run_item_state(&item, RunItemTargetState::Running).await.is_err());
    assert!(f.record(&started).is_none(), "the request it failed for does not start it again");

    f.zone.set(&spec_key, &asked(failed_at + 1)).await.unwrap();
    ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
    assert!(f.record(&started).is_some(), "a request made since the failure starts it");
    until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
    f.instance(&started).stop().await.unwrap();
}

// ---------------------------------------------------------------------------
// engine builds: ext-model-loader's online items, and a reconciler that answers the node's download requests
// ---------------------------------------------------------------------------

const ITEM_SIZE: u64 = 9000;
const LINUX_ITEMS: &[(&str, &str)] =
    &[("llama-cuda13", "b1"), ("cudart-cuda13", "b1"), ("llama-cuda12", "b1"), ("cudart-cuda12", "b1"), ("llama-rocm", "b1"), ("llama-vulkan", "b1"), ("llama-cpu", "b1")];

/// `package` at `version` active in the tools root, declaring the online items `(id, version)` for `platform`.
fn install_package(tools: &Path, package: &str, version: &str, platform: &str, items: &[(&str, &str)]) {
    let dir = format!("{version}-test");
    let online = items
        .iter()
        .map(|(id, item_version)| ExtToolsOnlineItem {
            id: id.to_string(),
            version: item_version.to_string(),
            desc: String::new(),
            license: String::new(),
            auto: false,
            platforms: BTreeMap::from([(
                platform.to_string(),
                ExtToolsOnlineSource { url: format!("https://example.invalid/{id}.zip"), sha256: "ab".repeat(32), size_bytes: ITEM_SIZE, format: "zip".into(), into: None, rename: vec![], overlay: None },
            )]),
        })
        .collect();
    let manifest = ExtToolsManifest {
        schema: EXT_TOOLS_MANIFEST_SCHEMA.to_string(),
        id: package.to_string(),
        version: version.to_string(),
        requires: vec![],
        conflicts: vec![],
        object_extensions: None,
        provides: vec![],
        platforms: vec![platform.to_string()],
        size_bytes: BTreeMap::new(),
        license: String::new(),
        desc: String::new(),
        online,
    };
    write_json(&tools.join("versions").join(package).join(&dir).join(EXT_TOOLS_MANIFEST_FILE), &manifest).unwrap();
    let install = ExtToolsInstall {
        schema: EXT_TOOLS_INSTALL_SCHEMA.to_string(),
        id: package.to_string(),
        version: version.to_string(),
        payload_digest: format!("sha256:{}", "cd".repeat(32)),
        pikg_digest: None,
        app_doc_object_id: None,
        platform: platform.to_string(),
        origin: ExtToolsOrigin::Seed,
        dir,
        commands: BTreeMap::new(),
        waiting: BTreeMap::new(),
        launchers: vec![],
        smoke: ExtToolsSmokeResult::Skipped,
        activated_at_ms: 0,
        previous: None,
    };
    write_json(&tools.join("installs").join(format!("{package}.json")), &install).unwrap();
}

/// ext-model-loader older than the builds need, without the cuda13 items, or with an item another package declares:
/// those builds cannot be had here, whatever the hardware; nothing to download for them, and not selected (O1, O9).
#[test]
fn builds_the_package_cannot_serve_are_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let env = ModelEnv::new(dir.path().to_path_buf(), Arc::new(MemZone::default()), None, None);
    let tools = env.tools_root();
    let rtx = host("linux-x86_64", vec![nvidia(0, "NVIDIA GeForce RTX 3060", 12288, "580.95.05")]);
    let llama = || build_status(&env, &rtx, &ModelRuntimeSettings::default(), 0).engines[ENGINE_LLAMA_CPP].clone();
    let backend = |status: &EngineNodeStatus, build: &str| status.backends.iter().find(|b| b.build == build).unwrap().clone();

    install_package(&tools, EXT_MODEL_LOADER_PACKAGE_ID, "0.9.0", "linux-x86_64", LINUX_ITEMS);
    let old = llama();
    assert_eq!(old.selected, None);
    for b in &old.backends {
        assert_eq!((b.probe, b.unavailable, b.requires.as_deref(), b.download_bytes), (ProbeState::Unusable, Some(LmUnavailable::EngineOutdated), Some(EXT_MODEL_LOADER_MIN_VERSION), 0), "{b:?}");
        assert!(b.reason.as_deref().unwrap().contains(EXT_MODEL_LOADER_MIN_VERSION), "{b:?}");
    }

    let without_cuda13: Vec<(&str, &str)> = LINUX_ITEMS.iter().copied().filter(|(id, _)| !id.ends_with("cuda13")).collect();
    install_package(&tools, EXT_MODEL_LOADER_PACKAGE_ID, "1.0.0", "linux-x86_64", &without_cuda13);
    let partial = llama();
    let cuda13 = backend(&partial, "linux-x86_64-cuda13");
    assert_eq!((cuda13.probe, cuda13.unavailable, cuda13.download_bytes), (ProbeState::Unusable, Some(LmUnavailable::NotInPackage), 0));
    let cuda12 = backend(&partial, "linux-x86_64-cuda12");
    assert_eq!((cuda12.probe, cuda12.unavailable, cuda12.download_bytes), (ProbeState::Candidate, None, 2 * ITEM_SIZE));
    assert_eq!(partial.selected.as_deref(), Some(BACKEND_CUDA));

    install_package(&tools, "ext-aaa", "1.0.0", "linux-x86_64", &[("llama-cpu", "b9")]);
    let cpu = backend(&llama(), "linux-x86_64-cpu");
    assert_eq!((cpu.probe, cpu.unavailable), (ProbeState::Unusable, Some(LmUnavailable::NotInPackage)));
    assert!(cpu.reason.as_deref().unwrap().contains("ext-aaa"), "{cpu:?}");
}

#[cfg(unix)]
mod builds {
    use super::*;
    use std::collections::VecDeque;
    use std::os::unix::fs::PermissionsExt;

    async fn fixture_on(hardware: Hardware) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let store = store_at(&root.join("store")).await;
        let zone = Arc::new(MemZone { values: Mutex::default(), store: Some(store.clone()) });
        let env = ModelEnv::new(root.clone(), zone.clone(), None, Some(hardware));
        Fixture { _dir: dir, root, zone, env, store }
    }

    fn on_llama(mut config: AppServiceInstanceConfig) -> AppServiceInstanceConfig {
        config.model.as_mut().unwrap().spec.as_mut().unwrap().engine = ENGINE_LLAMA_CPP.to_string();
        config
    }

    fn rtx() -> Hardware {
        host("linux-x86_64", vec![nvidia(0, "NVIDIA GeForce RTX 3060", 12288, "580.95.05")])
    }

    async fn set_settings(f: &Fixture, settings: ModelRuntimeSettings) {
        f.zone.set(&model_runtime_settings_key("ood1"), &serde_json::to_string(&settings).unwrap()).await.unwrap();
        *f.env.settings.lock().unwrap() = Some(settings);
    }

    /// An item's engine as the build would answer its probe on a machine with the build's device (`--list-devices`,
    /// `--version` for mlx-serve); run otherwise, it is the test engine with the command line it was given.
    fn lay_out_item(tools: &Path, root: &Path, item: &str) {
        let (binary, listing) = match item {
            "mlx-serve" => ("mlx-serve", "mlx-serve 26.11.4 (fast)"),
            "llama-metal" => ("llama-server", "Available devices:\n  MTL0: Apple M4 (16384 MiB, 12000 MiB free)"),
            "llama-vulkan" => ("llama-server", "Available devices:\n  Vulkan0: NVIDIA GeForce RTX 3060 (12288 MiB, 11807 MiB free)"),
            item if item.starts_with("llama-cuda") => ("llama-server", "Available devices:\n  CUDA0: NVIDIA GeForce RTX 3060 (12288 MiB, 11807 MiB free)"),
            _ => ("llama-server", "Available devices:\n  (none)"),
        };
        let bin = tools.join("online").join(item).join("bin");
        fs::create_dir_all(&bin).unwrap();
        let script = format!(
            "#!/bin/sh\ncase \"$1\" in\n  --list-devices|--version)\n    cat <<'EOF'\n{listing}\nEOF\n    ;;\n  *) BUCKYOS_ROOT='{}' exec '{}' \"$@\" ;;\nesac\n",
            root.display(),
            stub().display()
        );
        let path = bin.join(binary);
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The record of an item as the ext-tools reconciler writes it, of the version the package declares.
    fn item_record(tools: &Path, root: &Path, item: &str, state: ExtToolsOnlineState, downloaded: u64, request_ms: u64) {
        let entry = ToolsRoot::new(tools).online().remove(item).expect("declared");
        if state == ExtToolsOnlineState::Ready {
            lay_out_item(tools, root, item);
        }
        let record = ExtToolsOnlineRecord {
            schema: EXT_TOOLS_ONLINE_SCHEMA.to_string(),
            id: item.to_string(),
            version: entry.version,
            package: entry.package,
            platform: entry.platform,
            sha256: entry.source.sha256,
            state,
            size_bytes: entry.source.size_bytes,
            downloaded_bytes: downloaded,
            error: (state == ExtToolsOnlineState::Failed).then(|| "the upstream answered 503".to_string()),
            updated_at_ms: now_ms(),
            request_ms,
            next: None,
        };
        write_json(&tools.join("online").join(format!("{item}.json")), &record).unwrap();
    }

    fn ready(f: &Fixture, items: &[&str]) {
        for item in items {
            item_record(&f.env.tools_root(), &f.root, item, ExtToolsOnlineState::Ready, ITEM_SIZE, 0);
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Answer {
        Ready,
        Fail,
        /// Half of it after 3 s, ready 6 s later.
        Slow,
    }

    /// The ext-tools reconciler as the model runtime sees it: each download request of `ood1` gets the next answer
    /// scripted for its item, `Ready` once they run out.
    struct Reconciler(tokio::task::JoinHandle<()>);

    impl Drop for Reconciler {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    fn reconcile(f: &Fixture, script: &[(&str, &[Answer])]) -> Reconciler {
        let (zone, tools, root) = (f.zone.clone(), f.env.tools_root(), f.root.clone());
        let mut script: HashMap<String, VecDeque<Answer>> = script.iter().map(|(item, answers)| (item.to_string(), answers.iter().copied().collect())).collect();
        Reconciler(tokio::spawn(async move {
            let prefix = format!("{}/", ext_tools_online_request_prefix("ood1"));
            let mut answered: HashMap<String, u64> = HashMap::new();
            loop {
                let requests: Vec<(String, ExtToolsOnlineRequest)> = zone
                    .values
                    .lock()
                    .unwrap()
                    .iter()
                    .filter_map(|(key, value)| Some((key.strip_prefix(&prefix)?.to_string(), serde_json::from_str(value).ok()?)))
                    .collect();
                for (item, request) in requests {
                    if answered.get(&item).is_some_and(|ms| *ms >= request.request_ms) {
                        continue;
                    }
                    answered.insert(item.clone(), request.request_ms);
                    let answer = script.get_mut(&item).and_then(VecDeque::pop_front).unwrap_or(Answer::Ready);
                    let (tools, root, ms) = (tools.clone(), root.clone(), request.request_ms);
                    tokio::spawn(async move {
                        let record = |state, downloaded| item_record(&tools, &root, &item, state, downloaded, ms);
                        record(ExtToolsOnlineState::Downloading, 0);
                        match answer {
                            Answer::Ready => {
                                tokio::time::sleep(Duration::from_millis(300)).await;
                                record(ExtToolsOnlineState::Ready, ITEM_SIZE);
                            }
                            Answer::Fail => {
                                tokio::time::sleep(Duration::from_millis(300)).await;
                                record(ExtToolsOnlineState::Failed, 0);
                            }
                            Answer::Slow => {
                                tokio::time::sleep(Duration::from_secs(3)).await;
                                record(ExtToolsOnlineState::Downloading, ITEM_SIZE / 2);
                                tokio::time::sleep(Duration::from_secs(6)).await;
                                record(ExtToolsOnlineState::Ready, ITEM_SIZE);
                            }
                        }
                    });
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }))
    }

    fn requested(f: &Fixture, item: &str) -> bool {
        f.zone.value(&ext_tools_online_request_key("ood1", item)).is_some()
    }

    /// While a deploy downloads its engine build, the report says which build and how far it got, not every poll;
    /// once deployed the progress is gone (U1).
    #[tokio::test]
    async fn a_deploy_reports_how_far_its_engine_download_got() {
        let f = fixture_on(host("linux-x86_64", vec![])).await;
        install_package(&f.env.tools_root(), EXT_MODEL_LOADER_PACKAGE_ID, "1.0.0", "linux-x86_64", LINUX_ITEMS);
        let _reconciler = reconcile(&f, &[("llama-cpu", &[Answer::Slow])]);
        let cydir = f.weights("m", &[("model.gguf", b"weights of m")], true).await;
        let config = on_llama(model_config("m", &cydir, free_port(), ServiceInstanceState::Stopped));
        ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
        let mut seen: Vec<ModelDeployProgress> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            let report = f.report(&config).unwrap();
            if let Some(progress) = report.deploying.clone() {
                assert_eq!(report.state, ModelNodeState::Deploying);
                if seen.last() != Some(&progress) {
                    seen.push(progress);
                }
            }
            if report.state != ModelNodeState::Deploying {
                assert_eq!(report.state, ModelNodeState::Deployed, "{report:?}");
                assert!(report.deploying.is_none());
                break;
            }
            assert!(Instant::now() < deadline, "not deployed: {report:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(seen.len() >= 2 && seen.len() <= 4, "{seen:?}");
        assert!(seen.iter().all(|p| p.build == "linux-x86_64-cpu" && p.size_bytes == ITEM_SIZE), "{seen:?}");
        assert!(seen.windows(2).all(|w| w[0].downloaded_bytes < w[1].downloaded_bytes), "{seen:?}");
    }

    /// A CUDA build whose download fails does not give way to the CPU build: the deploy fails and says why, and the
    /// administrator's retry (`detect_seq` bumped) downloads it again at once and deploys on CUDA (U2).
    #[tokio::test]
    async fn a_failed_engine_download_fails_the_deploy_instead_of_taking_a_lesser_build() {
        let f = fixture_on(rtx()).await;
        install_package(&f.env.tools_root(), EXT_MODEL_LOADER_PACKAGE_ID, "1.0.0", "linux-x86_64", LINUX_ITEMS);
        let never: &[Answer] = &[Answer::Fail; 4];
        let _reconciler = reconcile(&f, &[("llama-cuda13", &[Answer::Fail, Answer::Ready]), ("llama-cuda12", never), ("llama-vulkan", never)]);
        let cydir = f.weights("m", &[("model.gguf", b"weights of m")], true).await;
        let config = on_llama(model_config("m", &cydir, free_port(), ServiceInstanceState::Stopped));
        ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
        until("the deploy to end", 30, || async { f.report(&config).is_some_and(|r| matches!(r.state, ModelNodeState::Failed | ModelNodeState::Deployed)) }).await;
        let report = f.report(&config).unwrap();
        assert_eq!((report.state, report.failure), (ModelNodeState::Failed, Some(ModelFailure::Deploy)), "{report:?}");
        assert!(report.reason.as_deref().unwrap().contains("llama-cuda13"), "{report:?}");
        assert!(f.instance(&config).load().deployed.is_none(), "not deployed on a lesser build");
        assert!(!requested(&f, "llama-cpu") && !requested(&f, "llama-cuda12"), "no other build was fetched");

        set_settings(&f, ModelRuntimeSettings { detect_seq: 1, detect_engine: Some(ENGINE_LLAMA_CPP.to_string()), ..Default::default() }).await;
        ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
        until("deployed", 30, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Deployed) }).await;
        let deployed = f.instance(&config).load().deployed.unwrap();
        assert_eq!((deployed.build.as_str(), deployed.backend.as_str()), ("linux-x86_64-cuda13", BACKEND_CUDA));
        assert_eq!(f.report(&config).unwrap().backend.as_deref(), Some(BACKEND_CUDA));
    }

    fn probe_of(engine: &str, build: &EngineBuild, usable: bool) -> (String, Probe) {
        let versions = build_versions(build.online_items, |_| Some("b1".to_string()), Some("1.0.0"));
        let devices = if usable { BTreeMap::from([("gpu0".to_string(), "CUDA0".to_string())]) } else { BTreeMap::new() };
        let reason = (!usable).then(|| format!("{}: the engine sees no device", build.id));
        (probe_key(engine, build.id), Probe { usable, reason, engine_devices: vec![], devices, detect_seq: 0, versions })
    }

    /// An instance deployed on a lesser build moves, once stopped, to a better one that has since been found to work
    /// here; until then `selected` says what the model really runs with (U2).
    #[tokio::test]
    async fn a_stopped_instance_moves_to_a_better_build_once_that_one_works() {
        let hardware = rtx();
        let f = fixture_on(hardware.clone()).await;
        install_package(&f.env.tools_root(), EXT_MODEL_LOADER_PACKAGE_ID, "1.0.0", "linux-x86_64", LINUX_ITEMS);
        ready(&f, &LINUX_ITEMS.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        let llama = engine_desc(ENGINE_LLAMA_CPP).unwrap();
        let build = |id: &str| llama.builds.iter().find(|b| b.id == id).unwrap();
        let unusable = ["linux-x86_64-cuda13", "linux-x86_64-cuda12", "linux-x86_64-vulkan"].map(|id| probe_of(ENGINE_LLAMA_CPP, build(id), false));
        write_json(&f.env.state_dir().join("probes.json"), &Probes { builds: unusable.iter().cloned().collect(), answered_seq: 0 }).unwrap();

        let cydir = f.weights("m", &[("model.gguf", b"weights of m")], true).await;
        let config = on_llama(model_config("m", &cydir, free_port(), ServiceInstanceState::Stopped));
        ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
        until("deployed", 30, || async { f.report(&config).is_some_and(|r| r.state == ModelNodeState::Deployed) }).await;
        assert_eq!(f.instance(&config).load().deployed.unwrap().backend, BACKEND_CPU);

        let mut probes = f.env.probes();
        let (key, works) = probe_of(ENGINE_LLAMA_CPP, build("linux-x86_64-cuda13"), true);
        probes.builds.insert(key, works);
        write_json(&f.env.state_dir().join("probes.json"), &probes).unwrap();
        let settings = ModelRuntimeSettings::default();
        let selected = |f: &Fixture| build_status(&f.env, &hardware, &settings, 0).engines[ENGINE_LLAMA_CPP].selected.clone();
        assert_eq!(selected(&f).as_deref(), Some(BACKEND_CPU), "what the model is deployed with, not the first build that works");

        ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
        until("deployed on cuda13", 30, || async { f.instance(&config).load().deployed.is_some_and(|d| d.build == "linux-x86_64-cuda13") }).await;
        assert_eq!(selected(&f).as_deref(), Some(BACKEND_CUDA));
    }

    /// A stopped instance whose deploy runs in the background is stopped, not deploying: an uninstall waiting for its
    /// instances to stop does not wait for the download; and the uninstall's removal cancels that deploy (U3).
    #[tokio::test]
    async fn a_deploy_in_the_background_is_not_a_running_instance_and_a_removal_cancels_it() {
        let f = fixture_on(host("linux-x86_64", vec![])).await;
        install_package(&f.env.tools_root(), EXT_MODEL_LOADER_PACKAGE_ID, "1.0.0", "linux-x86_64", LINUX_ITEMS);
        ready(&f, &["llama-cpu"]);
        let cydir = f.weights("m", &[("model.gguf", b"weights of m")], true).await;
        let stopped = on_llama(model_config("m", &cydir, free_port(), ServiceInstanceState::Stopped));
        let lock = f.env.engine_lock(ENGINE_LLAMA_CPP);
        let held = lock.lock().await;
        ensure_run_item_state(&f.item(&stopped), RunItemTargetState::Stopped).await.unwrap();
        assert_eq!(state(&f.item(&stopped)).await, ServiceInstanceState::Stopped);
        assert_eq!(f.report(&stopped).unwrap().state, ModelNodeState::Deploying, "the report still says what the node does");
        assert_eq!(state(&f.item(&with_target(&stopped, ServiceInstanceState::Started))).await, ServiceInstanceState::Deploying);

        let mut removed = stopped.clone();
        removed.removal = Some(buckyos_api::AppRemovalRequest { task_id: "uninstall-1".to_string(), data_disposition: buckyos_api::AppDataDisposition::Delete, requested_at: 0 });
        ensure_run_item_state(&f.item(&removed), RunItemTargetState::Stopped).await.unwrap();
        assert!(f.env.deploys.lock().unwrap().is_empty(), "the deploy is cancelled");
        drop(held);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(f.instance(&stopped).load().deployed.is_none(), "and does not finish");
        assert_ne!(f.report(&stopped).map(|r| r.state), Some(ModelNodeState::Deployed));
    }

    /// `detect_engine`: the administrator's check of one engine downloads builds for that engine only; another engine
    /// is checked again only with the builds already on the node (U6).
    #[tokio::test]
    async fn a_check_downloads_builds_only_for_the_engine_it_is_for() {
        let apple = ModelDevice { id: "gpu0".into(), vendor: GpuVendor::Apple, name: "Apple Silicon GPU".into(), vram_mb: None, unified: true, usable_mb: None, driver_version: None };
        let mac = Hardware { platform: "darwin-arm64".into(), os_version: Some("26.2".into()), mem_mb: 32768, devices: vec![apple] };
        let f = fixture_on(mac.clone()).await;
        install_package(&f.env.tools_root(), EXT_MODEL_LOADER_PACKAGE_ID, "1.0.0", "darwin-arm64", &[("llama-metal", "b1"), ("mlx-serve", "v1")]);
        let _reconciler = reconcile(&f, &[]);
        let check = |seq: u64| ModelRuntimeSettings { detect_seq: seq, detect_engine: Some(ENGINE_LLAMA_CPP.to_string()), ..Default::default() };
        let probe = |settings: &ModelRuntimeSettings, engine: &str| build_status(&f.env, &mac, settings, settings.detect_seq).engines[engine].backends[0].probe;

        set_settings(&f, check(1)).await;
        detect_round(&f.env, "ood1").await;
        until("the check", 30, || async { f.env.probes().answered_seq == 1 }).await;
        assert!(requested(&f, "llama-metal"));
        assert!(!requested(&f, "mlx-serve"), "a check of llama.cpp downloads no mlx-serve");
        assert_eq!((probe(&check(1), ENGINE_LLAMA_CPP), probe(&check(1), ENGINE_MLX)), (ProbeState::Usable, ProbeState::Candidate));

        ready(&f, &["mlx-serve"]);
        set_settings(&f, check(2)).await;
        detect_round(&f.env, "ood1").await;
        until("the check", 30, || async { f.env.probes().answered_seq == 2 }).await;
        assert!(!requested(&f, "mlx-serve"));
        assert_eq!((probe(&check(2), ENGINE_LLAMA_CPP), probe(&check(2), ENGINE_MLX)), (ProbeState::Usable, ProbeState::Usable), "on the node: checked again");
    }

    /// ext-model-loader older than a build needs: the deploy fails and names the version it needs (O1).
    #[tokio::test]
    async fn an_outdated_package_fails_the_deploy_naming_the_version_it_needs() {
        let f = fixture_on(host("linux-x86_64", vec![])).await;
        install_package(&f.env.tools_root(), EXT_MODEL_LOADER_PACKAGE_ID, "0.9.0", "linux-x86_64", LINUX_ITEMS);
        ready(&f, &["llama-cpu"]);
        let cydir = f.weights("m", &[("model.gguf", b"weights of m")], true).await;
        let config = on_llama(model_config("m", &cydir, free_port(), ServiceInstanceState::Stopped));
        ensure_run_item_state(&f.item(&config), RunItemTargetState::Stopped).await.unwrap();
        until("the deploy to end", 30, || async { f.report(&config).is_some_and(|r| matches!(r.state, ModelNodeState::Failed | ModelNodeState::Deployed)) }).await;
        let report = f.report(&config).unwrap();
        assert_eq!((report.state, report.failure), (ModelNodeState::Failed, Some(ModelFailure::Deploy)), "{report:?}");
        let reason = report.reason.unwrap();
        assert!(reason.contains(EXT_MODEL_LOADER_MIN_VERSION) && reason.contains("0.9.0"), "{reason}");
    }

    /// A new version of the build's online items (or of ext-model-loader) is deployed again, but only once the
    /// instance stops: a running engine keeps going on what it was started with (O1).
    #[tokio::test]
    async fn a_new_engine_build_version_is_deployed_once_the_instance_stops() {
        let f = fixture_on(host("linux-x86_64", vec![])).await;
        let tools = f.env.tools_root();
        install_package(&tools, EXT_MODEL_LOADER_PACKAGE_ID, "1.0.0", "linux-x86_64", LINUX_ITEMS);
        ready(&f, &["llama-cpu"]);
        let cydir = f.weights("m", &[("model.gguf", b"weights of m")], true).await;
        let started = on_llama(model_config("m", &cydir, free_port(), ServiceInstanceState::Started));
        let item = f.item(&started);
        ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
        until("deployed", 30, || async { state(&item).await == ServiceInstanceState::Stopped }).await;
        ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
        until("ready", 20, || async { f.instance(&started).observe().await.unwrap().health == DeploymentHealth::Healthy }).await;
        let pid = f.record(&started).unwrap().pid;

        let upgraded: Vec<(&str, &str)> = LINUX_ITEMS.iter().map(|(id, _)| (*id, "b2")).collect();
        install_package(&tools, EXT_MODEL_LOADER_PACKAGE_ID, "1.0.1", "linux-x86_64", &upgraded);
        ready(&f, &["llama-cpu"]);
        ensure_run_item_state(&item, RunItemTargetState::Running).await.unwrap();
        assert_eq!(state(&item).await, ServiceInstanceState::Started);
        assert!(f.record(&started).is_some_and(|r| r.pid == pid && r.alive()), "the running engine keeps going");
        assert!(f.env.deploys.lock().unwrap().is_empty(), "nothing deployed under it");

        let stopped = with_target(&started, ServiceInstanceState::Stopped);
        ensure_run_item_state(&f.item(&stopped), RunItemTargetState::Stopped).await.unwrap();
        assert_eq!(state(&f.item(&stopped)).await, ServiceInstanceState::NotExist, "stopped: to be deployed again");
        ensure_run_item_state(&f.item(&stopped), RunItemTargetState::Stopped).await.unwrap();
        until("deployed again", 30, || async { f.report(&stopped).is_some_and(|r| r.state == ModelNodeState::Deployed) }).await;
        let deployed = f.instance(&stopped).load().deployed.unwrap();
        assert!(deployed.build_versions.contains(&"llama-cpu@b2".to_string()) && deployed.build_versions.contains(&"ext-model-loader@1.0.1".to_string()), "{deployed:?}");
    }
}
