use super::*;
use crate::io::MemoryNativeIo;
use crate::native::{CancelToken, ExecutionLimits, NativeIo, NativeOutcome, ToolEnvironment};
use crate::object_store::InMemoryObjectStore;
use buckyos_api::ThunkExecution;
use ::image::{ImageEncoder, RgbaImage};
use ndn_lib::ObjId;
use serde_json::json;
use std::collections::BTreeMap;

struct Env {
    io: Arc<MemoryNativeIo>,
    _tmp: tempfile::TempDir,
    ctx: NativeContext,
}

fn env_with(tool_env: ToolEnvironment) -> Env {
    let io = Arc::new(MemoryNativeIo::new(Arc::new(InMemoryObjectStore::new())));
    let tmp = tempfile::tempdir().unwrap();
    let ctx = NativeContext {
        execution: ThunkExecution {
            execution_id: "run-1/step/1".into(),
            thunk_obj_id: ObjId::new("thunk:00").unwrap(),
            run_id: "run-1".into(),
            node_id: "step".into(),
            attempt: 1,
            execution_epoch: 1,
            source_obj_id: None,
            requested_by: None,
            deadline_at: None,
            registration: None,
            fingerprint: BTreeMap::new(),
            cache_key: None,
        },
        temp_dir: tmp.path().to_path_buf(),
        cancel: CancelToken::new(),
        deadline: None,
        env: Arc::new(tool_env),
        io: io.clone(),
        limits: ExecutionLimits::default(),
        artifact_prefix: "media/test".into(),
        tool_inputs: Default::default(),
    };
    Env { io, _tmp: tmp, ctx }
}

fn env() -> Env {
    env_with(ToolEnvironment::default())
}

fn png(width: u32, height: u32, alpha: bool) -> Vec<u8> {
    let img = RgbaImage::from_fn(width, height, |x, y| {
        let a = if alpha && (x + y) % 2 == 0 { 128 } else { 255 };
        ::image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, a])
    });
    let mut out = Vec::new();
    ::image::codecs::png::PngEncoder::new(&mut out)
        .write_image(img.as_raw(), width, height, ::image::ExtendedColorType::Rgba8)
        .unwrap();
    out
}

fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let img = ::image::RgbImage::from_fn(width, height, |x, y| ::image::Rgb([(x % 256) as u8, (y % 256) as u8, 10]));
    let mut out = Vec::new();
    img.write_with_encoder(::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85))
        .unwrap();
    out
}

async fn invoke(f: &dyn NativeFunction, e: &Env, params: Value) -> Result<NativeOutcome, ThunkExecutionError> {
    f.invoke(&e.ctx, &params).await
}

#[test]
fn registry_publishes_eighteen_functions_and_baseline_lists_their_tools() {
    let mut registry = FunctionRegistry::new();
    register(&mut registry).unwrap();
    let names: Vec<String> = registry.list().iter().map(|f| f.registration.name.clone()).collect();
    assert_eq!(names.len(), 18);
    for name in [CAPABILITIES, PROBE, FIT_IMAGE, EXTRACT_PDF_TEXT, RENDER_PDF_PAGES, OCR_PAGES, EXTRACT_FRAMES, EXTRACT_AUDIO, TO_PDF, BUILD_CATALOG, PAGE_TO_PDF, PAGE_SNAPSHOT, PLAN, SPLIT_AUDIO, TRANSCODE_AUDIO, TRANSCRIPT, RESULT, REFUSE] {
        let f = registry.resolve(name, "1").expect(name);
        f.object.validate().unwrap();
        assert!(f.native.is_some());
        assert_eq!(f.registration.requirements.get("runner/workflow"), Some(&0));
    }
    let render = registry.resolve(RENDER_PDF_PAGES, "1").unwrap();
    assert!(render.registration.requirements.contains_key("cmd/pdftoppm"));
    assert!(render.registration.requirements.contains_key("cmd/pdfinfo"));
    assert!(!registry.resolve(CAPABILITIES, "1").unwrap().object.is_pure);
    assert!(registry.resolve(TO_PDF, "1").unwrap().object.is_pure);
    assert!(registry.resolve(FIT_IMAGE, "1").unwrap().object.is_pure);
    let ocr = registry.resolve(OCR_PAGES, "1").unwrap();
    assert!(ocr.object.is_pure);
    assert!(!ocr.registration.requirements.contains_key("cmd/tesseract"), "without tesseract pages keep their text layer");
    for name in [PAGE_TO_PDF, PAGE_SNAPSHOT] {
        let page = registry.resolve(name, "1").unwrap();
        assert!(page.object.is_pure);
        assert!(page.registration.requirements.contains_key("cmd/page-render"));
        assert_eq!(page.native.as_ref().unwrap().lane(), crate::native::ExecutionLane::Browser);
    }
    assert_eq!(
        registry.resolve(PAGE_TO_PDF, "1").unwrap().object.result_type,
        registry.resolve(TO_PDF, "1").unwrap().object.result_type
    );
    assert_eq!(crate::native::ExecutionLane::Browser.default_slots(), 1);
    assert!(crate::native::ExecutionLane::ALL.contains(&crate::native::ExecutionLane::Browser));

    let baseline = media_tool_baseline();
    let tools: Vec<&str> = baseline.iter().map(|t| t.tool).collect();
    assert_eq!(tools, vec!["ffmpeg", "ffprobe", "page-render", "pdfinfo", "pdftoppm", "pdftotext", "soffice", "tesseract"]);
    assert_eq!(baseline.iter().find(|t| t.tool == "page-render").unwrap().used_by, vec![PAGE_SNAPSHOT, PAGE_TO_PDF]);
    assert_eq!(baseline.iter().find(|t| t.tool == "tesseract").unwrap().used_by, vec![OCR_PAGES]);
    let ffmpeg = baseline.iter().find(|t| t.tool == "ffmpeg").unwrap();
    assert_eq!(ffmpeg.used_by, vec![EXTRACT_AUDIO, EXTRACT_FRAMES, FIT_IMAGE, SPLIT_AUDIO, TRANSCODE_AUDIO]);
    let ffprobe = baseline.iter().find(|t| t.tool == "ffprobe").unwrap();
    assert!(ffprobe.used_by.contains(&PLAN));
    let plan = registry.resolve(PLAN, "1").unwrap();
    assert!(plan.object.is_pure);
    assert!(plan.registration.requirements.keys().all(|k| !k.starts_with("cmd/")), "an image is planned without ffprobe");
    let soffice = baseline.iter().find(|t| t.tool == "soffice").unwrap();
    assert_eq!(soffice.used_by, vec![TO_PDF]);
}

#[tokio::test]
async fn capabilities_reports_environment_and_is_never_cached() {
    let mut tools = BTreeMap::new();
    tools.insert("pdfinfo".to_string(), crate::native::ToolInfo { path: "/usr/bin/pdfinfo".into(), version: "24.02".into() });
    let mut tool_env = ToolEnvironment::with_tools(tools);
    tool_env.missing = vec!["soffice".into()];
    let e = env_with(tool_env);
    let out = invoke(&capabilities::Capabilities, &e, json!({})).await.unwrap();
    assert!(!out.cacheable);
    assert_eq!(out.result["tools"]["pdfinfo"]["version"], "24.02");
    assert_eq!(out.result["missing"][0], "soffice");
    assert_eq!(out.result["revision"], e.ctx.env.revision);
    capabilities::function_object().validate_result(&out.result).unwrap();
}

#[tokio::test]
async fn probe_reads_image_headers_and_sniffs_documents() {
    let e = env();
    let (_, content_id) = e.io.add_file("a.png", &png(30, 20, false)).await;
    let out = invoke(&probe::Probe, &e, json!({"content_id": content_id, "family": "image"})).await.unwrap();
    assert_eq!(out.result["kind"], "image");
    assert_eq!(out.result["mime"], "image/png");
    assert_eq!(out.result["width"], 30);
    assert_eq!(out.result["height"], 20);
    assert_eq!(out.result["format"], "png");
    probe::function_object().validate_result(&out.result).unwrap();

    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&[64, 0, 48, 0, 0, 0, 0]);
    let (_, gif_id) = e.io.add_file("a.gif", &gif).await;
    let out = invoke(&probe::Probe, &e, json!({"content_id": gif_id, "family": "image"})).await.unwrap();
    assert_eq!(out.result["mime"], "image/gif");
    assert_eq!(out.result["width"], 64);

    let (_, doc_id) = e.io.add_file("a.docx", b"PK\x03\x04rest").await;
    let out = invoke(&probe::Probe, &e, json!({"content_id": doc_id, "family": "document"})).await.unwrap();
    assert_eq!(out.result["kind"], "document");
    assert_eq!(out.result["format"], "zip");
    assert_eq!(out.result["size"], 8);

    let err = invoke(&probe::Probe, &e, json!({"content_id": doc_id, "family": "pdf"})).await.unwrap_err();
    assert_eq!(err.code, error_codes::TOOLS_MISSING);
    assert_eq!(err.details["tools_missing"], json!(["pdfinfo"]));
    let err = invoke(&probe::Probe, &e, json!({"content_id": doc_id, "family": "video"})).await.unwrap_err();
    assert_eq!(err.details["tools_missing"], json!(["ffprobe"]));
}

#[tokio::test]
async fn fit_image_passes_through_downscales_and_keeps_alpha() {
    let e = env();
    let limits = json!({"max_long_edge": 64, "max_pixels": 64 * 64, "max_bytes": 1_000_000});
    let (_, small) = e.io.add_file("small.jpg", &jpeg(40, 30)).await;
    let mut p = limits.clone();
    p["content_id"] = json!(small);
    let out = invoke(&image::FitImage, &e, p).await.unwrap();
    assert_eq!(out.result["actions"], json!([]));
    assert_eq!(out.result["mime"], "image/jpeg");
    assert_eq!(out.result["sent"]["width"], 40);
    let id = out.result["model_media_obj_id"].as_str().unwrap().to_string();
    assert_eq!(out.artifact_refs, vec![id.clone()]);
    assert_eq!(e.io.artifact_bytes(&id).unwrap(), jpeg(40, 30));
    image::function_object().validate_result(&out.result).unwrap();

    let (_, big) = e.io.add_file("big.jpg", &jpeg(400, 200)).await;
    let mut p = limits.clone();
    p["content_id"] = json!(big);
    let out = invoke(&image::FitImage, &e, p).await.unwrap();
    assert!(out.result["actions"].as_array().unwrap().contains(&json!("downscaled")));
    assert_eq!(out.result["sent"]["width"], 64);
    assert_eq!(out.result["sent"]["height"], 32);
    assert_eq!(out.result["original"]["width"], 400);

    let (_, alpha) = e.io.add_file("alpha.png", &png(200, 100, true)).await;
    let mut p = limits.clone();
    p["content_id"] = json!(alpha);
    let out = invoke(&image::FitImage, &e, p).await.unwrap();
    assert_eq!(out.result["mime"], "image/png");
    let id = out.result["model_media_obj_id"].as_str().unwrap();
    let sent = ::image::load_from_memory(&e.io.artifact_bytes(id).unwrap()).unwrap();
    assert!(sent.color().has_alpha());
    assert_eq!(sent.width(), 64);

    // Same bytes -> same artifact id (deterministic FileObject).
    let out2 = invoke(&image::FitImage, &e, json!({"content_id": alpha, "max_long_edge": 64, "max_pixels": 4096, "max_bytes": 1_000_000})).await.unwrap();
    assert_eq!(out2.result["model_media_obj_id"], out.result["model_media_obj_id"]);

    // Decode bomb guard.
    let mut e2 = env();
    e2.ctx.limits.max_page_pixels = 1000;
    let (_, big) = e2.io.add_file("big.jpg", &jpeg(400, 200)).await;
    let err = invoke(&image::FitImage, &e2, json!({"content_id": big, "max_long_edge": 64, "max_pixels": 4096, "max_bytes": 1_000_000})).await.unwrap_err();
    assert_eq!(err.code, error_codes::RESOURCE_LIMIT);

    // Non-decodable without ffmpeg.
    let (_, weird) = e.io.add_file("x.bin", b"not an image at all").await;
    let err = invoke(&image::FitImage, &e, json!({"content_id": weird, "max_long_edge": 64, "max_pixels": 4096, "max_bytes": 1_000_000})).await.unwrap_err();
    assert_eq!(err.code, error_codes::TOOLS_MISSING);
    assert_eq!(err.details["tools_missing"], json!(["ffmpeg"]));
}

#[tokio::test]
async fn pdf_and_video_functions_report_every_missing_tool() {
    let e = env();
    let (_, id) = e.io.add_file("f.bin", b"%PDF-1.4").await;
    let err = invoke(&pdf::ExtractPdfText, &e, json!({"content_id": id, "page_range": [], "max_pages": 10})).await.unwrap_err();
    assert_eq!(err.code, error_codes::TOOLS_MISSING);
    assert_eq!(err.details["tools_missing"], json!(["pdfinfo", "pdftotext"]));
    let err = invoke(&pdf::RenderPdfPages, &e, json!({"content_id": id, "dpi": 72, "max_long_edge": 512, "page_range": [], "max_pages": 10})).await.unwrap_err();
    assert_eq!(err.details["tools_missing"], json!(["pdfinfo", "pdftoppm"]));
    let err = invoke(&video::ExtractFrames, &e, json!({"content_id": id, "strategy": "uniform", "max_frames": 4, "frame_max_edge": 320, "max_duration_ms": 60000})).await.unwrap_err();
    assert_eq!(err.details["tools_missing"], json!(["ffprobe", "ffmpeg"]));
    let err = invoke(&video::ExtractAudio, &e, json!({"content_id": id, "max_duration_ms": 60000})).await.unwrap_err();
    assert_eq!(err.details["tools_missing"], json!(["ffprobe", "ffmpeg"]));
    let err = invoke(&document::ToPdf, &e, json!({"content_id": id, "format": "docx"})).await.unwrap_err();
    assert_eq!(err.details["tools_missing"], json!(["soffice"]));
}

#[test]
fn page_helpers_are_deterministic() {
    assert_eq!(requested_pages(&[], 5, 10), vec![1, 2, 3, 4, 5]);
    assert_eq!(requested_pages(&[], 5, 3), vec![1, 2, 3]);
    assert_eq!(requested_pages(&[9, 3, 1, 3, 0], 5, 10), vec![1, 3]);
    let info = parse_pdfinfo("Title: x\nPages:          3\nPage    1 size: 612 x 792 pts (letter)\nPage    2 size: 595 x 842 pts\nPage    3 size: 612 x 792 pts\n");
    assert_eq!(info.pages, 3);
    assert_eq!(info.page_sizes[1], (595.0, 842.0));
    let info = parse_pdfinfo("Pages: 2\nPage size: 612 x 792 pts\n");
    assert_eq!(info.page_sizes, vec![(612.0, 792.0); 2]);
    assert_eq!(pdf::expected_page_dims((612.0, 792.0), 72, 2048), (612, 792));
    assert_eq!(pdf::expected_page_dims((612.0, 792.0), 300, 1024), (791, 1024));
    assert_eq!(video::uniform_timestamps(2000, 4), vec![250, 750, 1250, 1750]);
    assert_eq!(video::uniform_timestamps(0, 4), Vec::<u64>::new());
    let info = video::parse_ffprobe(r#"{"streams":[{"codec_type":"video","codec_name":"h264","width":64,"height":48},{"codec_type":"audio","codec_name":"aac"}],"format":{"format_name":"mov,mp4,m4a,3gp,3g2,mj2","duration":"2.040000"}}"#).unwrap();
    assert_eq!(info.duration_ms, 2040);
    assert_eq!(info.width, Some(64));
    assert_eq!(info.audio_codec.as_deref(), Some("aac"));
    assert_eq!(info.mime(), "video/mp4");
    assert_eq!(probe::sniff_format(b"%PDF-1.7"), "pdf");
    assert_eq!(probe::sniff_format(&[0, 0, 0, 0x18, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm']), "mp4");
}

#[tokio::test]
async fn build_catalog_covers_pages_frames_and_absent_audio() {
    let e = env();
    let text = json!({"total_pages": 4, "pages": [
        {"page": 1, "status": "ok", "text_obj_id": "cyfile:a1", "chars": 10},
        {"page": 2, "status": "no_text", "chars": 0},
        {"page": 3, "status": "failed", "error": {"code": "tool_failed", "message": "x", "retryable": true}}
    ]});
    let images = json!({"total_pages": 4, "pages": [
        {"page": 1, "status": "ok", "image_obj_id": "cyfile:b1", "width": 10, "height": 10},
        {"page": 2, "status": "ok", "image_obj_id": "cyfile:b2", "width": 10, "height": 10},
        {"page": 3, "status": "ok", "image_obj_id": "cyfile:b3", "width": 10, "height": 10}
    ]});
    let out = invoke(&catalog::BuildCatalog, &e, json!({
        "family": "pdf", "source_content_id": "sha256:src", "derived_content_id": null,
        "probe": {"kind": "pdf", "pages": 4}, "text": text, "images": images
    })).await.unwrap();
    assert!(!out.cacheable);
    assert_eq!(out.result["complete"], false);
    let manifest_id = out.result["manifest_obj_id"].as_str().unwrap();
    assert!(out.artifact_refs.contains(&manifest_id.to_string()));
    assert!(out.artifact_refs.contains(&"cyfile:b3".to_string()));
    let stored = e.io.get_object(manifest_id).await.unwrap().unwrap();
    let manifest: buckyos_api::MediaManifest = serde_json::from_value(stored).unwrap();
    assert_eq!(manifest.entries.len(), 4);
    assert_eq!(manifest.entries[0].status, buckyos_api::MediaEntryStatus::Ok);
    assert_eq!(manifest.entries[1].status, buckyos_api::MediaEntryStatus::NoText);
    assert!(manifest.entries[1].text_obj_id.is_none());
    assert_eq!(manifest.entries[2].status, buckyos_api::MediaEntryStatus::Failed);
    assert_eq!(manifest.entries[3].status, buckyos_api::MediaEntryStatus::Unprocessed);
    assert_eq!(manifest.range.total, Some(4));
    assert_eq!(manifest.range.requested, vec![1, 2, 3]);
    assert_eq!(manifest.range.processed, vec![1, 2]);
    assert_eq!(manifest.range.failed, vec![3]);
    assert_eq!(manifest.entries[0].location.source, buckyos_api::MediaSourceRef::Original);
    assert_eq!(out.result["summary"]["failed"], 1);
    catalog::function_object().validate_result(&out.result).unwrap();

    // Complete, cacheable, no-text page keeps its image.
    let out = invoke(&catalog::BuildCatalog, &e, json!({
        "family": "document", "source_content_id": "sha256:src", "derived_content_id": "sha256:pdf",
        "probe": {}, "text": {"total_pages": 1, "pages": [{"page": 1, "status": "no_text", "chars": 0}]},
        "images": {"total_pages": 1, "pages": [{"page": 1, "status": "ok", "image_obj_id": "cyfile:p1"}]}
    })).await.unwrap();
    assert!(out.cacheable);
    assert_eq!(out.result["complete"], true);
    let manifest: buckyos_api::MediaManifest = serde_json::from_value(e.io.get_object(out.result["manifest_obj_id"].as_str().unwrap()).await.unwrap().unwrap()).unwrap();
    assert_eq!(manifest.entries[0].status, buckyos_api::MediaEntryStatus::NoText);
    assert_eq!(manifest.entries[0].image_obj_id.as_deref(), Some("cyfile:p1"));
    assert_eq!(manifest.entries[0].location.source, buckyos_api::MediaSourceRef::Derived);
    assert_eq!(manifest.derived_content_id.as_deref(), Some("sha256:pdf"));

    // Video: frames + absent audio is complete.
    let out = invoke(&catalog::BuildCatalog, &e, json!({
        "family": "video", "source_content_id": "sha256:v", "derived_content_id": null, "probe": {},
        "frames": {"duration_ms": 2000, "frames": [
            {"index": 0, "time_ms": 500, "image_obj_id": "cyfile:f0", "status": "ok"},
            {"index": 1, "time_ms": 1500, "image_obj_id": "cyfile:f1", "status": "ok"}
        ]},
        "audio": {"status": "absent", "duration_ms": 2000}
    })).await.unwrap();
    assert_eq!(out.result["complete"], true);
    assert_eq!(out.result["summary"]["absent"], 1);
    assert_eq!(out.result["summary"]["image_entries"], 2);
    let manifest: buckyos_api::MediaManifest = serde_json::from_value(e.io.get_object(out.result["manifest_obj_id"].as_str().unwrap()).await.unwrap().unwrap()).unwrap();
    assert_eq!(manifest.range.requested, vec![500, 1500]);
    assert_eq!(manifest.entries[2].kind, buckyos_api::MediaEntryKind::Audio);
}

#[tokio::test]
async fn build_catalog_keeps_both_texts_and_their_facts() {
    let e = env();
    let text = json!({"total_pages": 3, "pages": [
        {"page": 1, "status": "ok", "text_obj_id": "cyfile:t1", "chars": 10},
        {"page": 2, "status": "no_text", "chars": 0},
        {"page": 3, "status": "ok", "text_obj_id": "cyfile:t3", "chars": 10}
    ]});
    let images = json!({"total_pages": 3, "pages": [
        {"page": 1, "status": "ok", "image_obj_id": "cyfile:i1"},
        {"page": 2, "status": "ok", "image_obj_id": "cyfile:i2"},
        {"page": 3, "status": "ok", "image_obj_id": "cyfile:i3"}
    ]});
    let ocr = json!({"status": "ok", "lang": "eng", "script": "Latin", "vertical": false, "garbled_layer": true,
        "basis": {"trial": {"eng": [81, 120]}}, "pages": [
        {"page": 1, "status": "ok", "ocr_text_obj_id": "cyfile:o1", "chars": 40, "confidence": 82, "layer_clean": 31, "ocr_clean": 78, "agreement": 24},
        {"page": 2, "status": "ok", "ocr_text_obj_id": "cyfile:o2", "chars": 30, "confidence": 77, "ocr_clean": 80},
        {"page": 3, "status": "empty", "confidence": 12, "layer_clean": 40}
    ]});
    let out = invoke(&catalog::BuildCatalog, &e, json!({
        "family": "pdf", "source_content_id": "sha256:src", "derived_content_id": null,
        "probe": {}, "text": text, "images": images, "ocr": ocr
    })).await.unwrap();
    assert!(out.cacheable);
    assert!(out.artifact_refs.contains(&"cyfile:o1".to_string()));
    assert_eq!(out.result["summary"]["ocr_entries"], 2);
    let manifest: buckyos_api::MediaManifest = serde_json::from_value(e.io.get_object(out.result["manifest_obj_id"].as_str().unwrap()).await.unwrap().unwrap()).unwrap();
    let ocr = manifest.ocr.as_ref().unwrap();
    assert_eq!((ocr.status.as_str(), ocr.lang.as_deref(), ocr.garbled_layer), ("ok", Some("eng"), true));
    let first = &manifest.entries[0];
    assert_eq!(first.text_obj_id.as_deref(), Some("cyfile:t1"));
    assert_eq!(first.ocr_text_obj_id.as_deref(), Some("cyfile:o1"));
    let q = first.text_quality.as_ref().unwrap();
    assert_eq!((q.layer_clean, q.ocr_clean, q.agreement, q.ocr_confidence, q.ocr.as_deref()), (Some(31), Some(78), Some(24), Some(82), None));
    assert_eq!(manifest.entries[1].status, buckyos_api::MediaEntryStatus::Ok, "a scanned page with OCR text has text");
    assert_eq!(manifest.entries[2].text_quality.as_ref().unwrap().ocr.as_deref(), Some("empty"));
    assert!(manifest.complete);
}

#[tokio::test]
async fn ocr_pages_without_tesseract_keeps_the_text_layer() {
    let e = env();
    let (layer_id, _) = e.io.add_file("page-1.txt", b"Proxmox VE uses a REST like API and the concept is to use resources as objects.").await;
    let text = json!({"total_pages": 2, "pages": [
        {"page": 1, "status": "ok", "text_obj_id": layer_id, "chars": 80},
        {"page": 2, "status": "no_text", "chars": 0}
    ]});
    let images = json!({"total_pages": 2, "pages": [
        {"page": 1, "status": "ok", "image_obj_id": "cyfile:i1"},
        {"page": 2, "status": "ok", "image_obj_id": "cyfile:i2"}
    ]});
    let only_clean = json!({"total_pages": 1, "pages": [{"page": 1, "status": "ok", "image_obj_id": "cyfile:i1"}]});
    let out = invoke(&ocr::OcrPages, &e, json!({"text": text, "images": only_clean, "lang": "auto"})).await.unwrap();
    assert_eq!(out.result["status"], "not_needed");
    assert!(out.cacheable);
    assert_eq!(out.result["pages"][0]["status"], "skipped");
    assert!(out.result["pages"][0]["layer_clean"].as_u64().unwrap() >= 80);

    let out = invoke(&ocr::OcrPages, &e, json!({"text": text, "images": images, "lang": "auto"})).await.unwrap();
    assert_eq!(out.result["status"], "tools_missing");
    assert!(!out.cacheable, "installing tesseract later reads the pages");
    assert_eq!(out.result["pages"][1]["status"], "tools_missing");
    ocr::function_object().validate_result(&out.result).unwrap();
    let err = invoke(&ocr::OcrPages, &e, json!({"text": text, "images": images, "lang": "-c"})).await.unwrap_err();
    assert_eq!(err.code, error_codes::INVALID_PARAMS);
    assert!(ocr::OcrPages.fingerprint(&ToolEnvironment::default()).contains_key("env/ocr_langs"));
}

const PDF_PAGE: &str = r#"{"paper": "A4", "landscape": false, "margin_mm": 10, "background": true}"#;
const PNG_PAGE: &str = r#"{"viewport_width": 1280, "viewport_height": 800, "scale": 1}"#;

fn page_params(base: &str, content_id: &str, more: Value) -> Value {
    let mut params: Value = serde_json::from_str(base).unwrap();
    params["content_id"] = json!(content_id);
    for (name, value) in more.as_object().unwrap() {
        params[name] = value.clone();
    }
    params
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[tokio::test]
async fn page_functions_need_page_render_and_follow_the_browser_and_the_fonts() {
    let e = env();
    let (_, id) = e.io.add_file("page.html", b"<p>page</p>").await;
    for err in [
        invoke(&page::PageToPdf, &e, page_params(PDF_PAGE, &id, json!({}))).await.unwrap_err(),
        invoke(&page::PageSnapshot, &e, page_params(PNG_PAGE, &id, json!({}))).await.unwrap_err(),
    ] {
        assert_eq!(err.code, error_codes::TOOLS_MISSING);
        assert_eq!(err.details["tools_missing"], json!(["page-render"]));
    }

    let mut tool_env = ToolEnvironment::default();
    tool_env.tools.insert("page-render".into(), crate::native::ToolInfo { path: "/x/page-render".into(), version: "page-render 1.0.0 chromium 159.0.8154.6 playwright-core 1.65.1".into() });
    tool_env.fonts = Some("set-a".into());
    let first = page::PageToPdf.fingerprint(&tool_env);
    assert_eq!(first, page::PageSnapshot.fingerprint(&tool_env));
    assert_eq!(first["cmd/page-render"], "page-render 1.0.0 chromium 159.0.8154.6 playwright-core 1.65.1");
    tool_env.fonts = Some("set-b".into());
    assert_ne!(first, page::PageToPdf.fingerprint(&tool_env));
    tool_env.fonts = Some("set-a".into());
    tool_env.tools.get_mut("page-render").unwrap().version = "page-render 1.0.0 chromium 160.0.0.0 playwright-core 1.66.0".into();
    assert_ne!(first, page::PageToPdf.fingerprint(&tool_env));
    assert_eq!(tools::parse_page_render_version("\n page-render 1.0.0 chromium 159 playwright-core 1.65.1 \nmore\n").as_deref(), Some("page-render 1.0.0 chromium 159 playwright-core 1.65.1"));
    assert!(tools::parse_page_render_version("\n").is_none());

    assert_eq!(page::paper_arg("A4").unwrap(), "A4");
    assert_eq!(page::paper_arg("215.9x279.4mm").unwrap(), "215.9x279.4mm");
    for bad in ["a4", "A4 ", "--help", "210x297", "0x297mm", "NaNx10mm", "210x297mm --url"] {
        assert_eq!(page::paper_arg(bad).unwrap_err().code, error_codes::INVALID_PARAMS, "{bad}");
    }
}

#[cfg(unix)]
fn stub_page_env() -> Env {
    let mut e = env();
    let path = page::stub_page_render(&e.ctx.temp_dir.join("bin"));
    let mut tools = BTreeMap::new();
    tools.insert("page-render".to_string(), crate::native::ToolInfo { path, version: "stub".into() });
    e.ctx.env = Arc::new(ToolEnvironment::with_tools(tools));
    e
}

#[cfg(unix)]
#[tokio::test]
async fn page_to_pdf_hands_the_page_to_page_render_in_isolation() {
    std::env::set_var("WORKFLOW_SESSION_TOKEN", "secret-of-the-service");
    let e = stub_page_env();
    let html = "<html><body><h1>你好，世界</h1></body></html>";
    let (_, id) = e.io.add_file("page.html", html.as_bytes()).await;
    let header = "<span class=\"pageNumber\"></span>";
    let out = invoke(&page::PageToPdf, &e, page_params(PDF_PAGE, &id, json!({
        "landscape": true, "margin_mm": 12.5, "header_html": header, "footer_html": "", "wait_ready": "window.ready === true", "wait_ms": 0
    }))).await.unwrap();
    assert!(out.cacheable);
    assert_eq!(out.result["pages"], 3);
    let pdf_obj_id = out.result["pdf_obj_id"].as_str().unwrap().to_string();
    assert!(e.io.artifact_bytes(&pdf_obj_id).unwrap().starts_with(b"%PDF"));
    assert!(out.result["pdf_content_id"].as_str().unwrap().contains(':'));
    assert_eq!(out.artifact_refs, vec![pdf_obj_id]);
    assert_eq!(out.metrics, json!({"sandbox": false, "warnings": ["stub"]}));
    page::to_pdf_function_object().validate_result(&out.result).unwrap();
    document::function_object().validate_result(&out.result).unwrap();

    let work = e.ctx.temp_dir.join("page");
    let text = |path: &std::path::Path| std::fs::read_to_string(path).unwrap();
    let path = |rel: &str| work.join(rel).to_string_lossy().into_owned();
    let args: Vec<String> = text(&work.join("args.txt")).lines().map(String::from).collect();
    assert_eq!(args[..8], ["--html".to_string(), path("site"), "--pdf".into(), path("out/page.pdf"), "--paper".into(), "A4".into(), "--margin".into(), "12.5".into()]);
    let value_of = |option: &str| args.iter().position(|a| a == option).map(|at| args[at + 1].clone());
    assert!(args.contains(&"--landscape".to_string()) && args.contains(&"--background".to_string()));
    assert_eq!(value_of("--header-html"), Some(path("header.html")));
    assert_eq!(text(&work.join("header.html")), header);
    assert_eq!(value_of("--footer-html"), None);
    assert_eq!(value_of("--wait-ready").as_deref(), Some("window.ready === true"));
    assert_eq!(value_of("--wait-ms"), None);
    assert!(value_of("--timeout").unwrap().parse::<u64>().unwrap() >= 5);
    assert!(!args.iter().any(|a| a == "--url" || a == "--allow-host"), "a page never gets a network address");
    assert_eq!(text(&work.join("site/index.html")), html);

    let seen = text(&work.join("env.txt"));
    assert!(!seen.contains("WORKFLOW_SESSION_TOKEN") && !seen.contains("secret-of-the-service"), "{seen}");
    assert!(seen.contains(&format!("HOME={}\n", path("home"))), "{seen}");

    for (bad, code) in [
        (json!({"paper": "A4 --url http://x"}), error_codes::INVALID_PARAMS),
        (json!({"margin_mm": 500}), error_codes::INVALID_PARAMS),
        (json!({"wait_ready": "--allow-host"}), error_codes::INVALID_PARAMS),
        (json!({"header_html": "x".repeat(100_000)}), error_codes::INVALID_PARAMS),
    ] {
        let err = invoke(&page::PageToPdf, &e, page_params(PDF_PAGE, &id, bad.clone())).await.unwrap_err();
        assert_eq!(err.code, code, "{bad}");
    }
}

/// The browser is no part of ext-core: the node downloads it on its first
/// use. Until then `page-render` is there (probed, with the fingerprint it
/// will have); a runner that knows no tools root to have it downloaded to
/// fails the page with `tools_missing`; when the browser is there the same
/// service renders.
#[cfg(unix)]
#[tokio::test]
async fn a_page_is_not_rendered_until_the_node_downloaded_the_browser() {
    let e = stub_page_env();
    let no_browser = e.ctx.temp_dir.join("bin").join("no-browser");
    std::fs::write(&no_browser, "").unwrap();
    let (_, id) = e.io.add_file("page.html", b"<p>page</p>").await;
    let fingerprint = page::PageToPdf.fingerprint(&e.ctx.env);
    for err in [
        invoke(&page::PageToPdf, &e, page_params(PDF_PAGE, &id, json!({}))).await.unwrap_err(),
        invoke(&page::PageSnapshot, &e, page_params(PNG_PAGE, &id, json!({}))).await.unwrap_err(),
    ] {
        assert_eq!(err.code, error_codes::TOOLS_MISSING);
        assert!(err.message.contains("no browser") && err.message.contains("downloaded on its first use"), "{}", err.message);
        assert_eq!(err.details["tools_missing"], json!(["chromium"]));
        assert_eq!((&err.details["online_item"], &err.details["tool"]), (&json!("chromium"), &json!("page-render")));
        assert!(err.details["stderr_tail"].as_str().unwrap().contains("not downloaded"), "{}", err.details);
        assert!(!err.retryable);
    }
    assert!(!e.ctx.temp_dir.join("page/args.txt").exists(), "nothing was rendered");

    std::fs::remove_file(&no_browser).unwrap();
    let out = invoke(&page::PageToPdf, &e, page_params(PDF_PAGE, &id, json!({}))).await.unwrap();
    assert_eq!(out.result["pages"], 3);
    assert_eq!(page::PageToPdf.fingerprint(&e.ctx.env), fingerprint, "the download changes no fingerprint");
}

/// A node whose browser record answers the step's request the way its reconciler would.
struct BrowserNode {
    answer: Option<buckyos_api::ExtToolsOnlineState>,
    asked: std::sync::Mutex<Vec<(String, String)>>,
}

#[async_trait::async_trait]
impl buckyos_api::ext_tools_install::OnlineItemNode for BrowserNode {
    async fn online(&self) -> Result<BTreeMap<String, buckyos_api::ext_tools_install::ExtToolsOnlineEntry>, String> {
        use buckyos_api::ext_tools_install::ExtToolsOnlineEntry;
        use buckyos_api::{ExtToolsOnlineSource, ExtToolsOnlineState, ExtToolsOnlineStatus};
        let asked = !self.asked.lock().unwrap().is_empty();
        let (state, request_ms) = match (asked, self.answer.clone()) {
            (false, _) => (ExtToolsOnlineState::Missing, 0),
            (true, Some(state)) => (state, 7),
            (true, None) => (ExtToolsOnlineState::Downloading, 0),
        };
        let error = (state == ExtToolsOnlineState::Failed).then(|| "no network".to_string());
        let entry = ExtToolsOnlineEntry {
            id: "chromium".into(),
            package: "ext-core".into(),
            version: "1".into(),
            auto: false,
            platform: "linux-x86_64".into(),
            source: ExtToolsOnlineSource { url: "https://example.org/c.zip".into(), sha256: "00".into(), size_bytes: 100, format: "zip".into(), into: None, rename: Vec::new(), overlay: None },
            status: ExtToolsOnlineStatus { state, version: "1".into(), size_bytes: 100, downloaded_bytes: 40, error, updated_at_ms: 1 },
            request_ms,
        };
        Ok(BTreeMap::from([("chromium".to_string(), entry)]))
    }

    async fn request(&self, item: &str, package: &str) -> Result<u64, String> {
        self.asked.lock().unwrap().push((item.to_string(), package.to_string()));
        Ok(7)
    }
}

/// `page-render` runs without network and cannot ask for the browser: the
/// step asks once and waits. A failed download fails the step; one still
/// going when the step's time ran out leaves it retryable.
#[tokio::test]
async fn a_step_asks_for_the_browser_once_and_waits_for_it() {
    use buckyos_api::ExtToolsOnlineState;
    use std::time::Duration;
    let node = |answer| BrowserNode { answer, asked: Default::default() };
    let ready = node(Some(ExtToolsOnlineState::Ready));
    page::fetch_browser(&ready, Duration::from_secs(30)).await.unwrap();
    assert_eq!(*ready.asked.lock().unwrap(), vec![("chromium".to_string(), "ext-core".to_string())]);

    let failed = node(Some(ExtToolsOnlineState::Failed));
    let (why, retryable) = page::fetch_browser(&failed, Duration::from_secs(30)).await.unwrap_err();
    assert!(why.contains("no network") && !retryable, "{why}");

    let slow = node(None);
    let (why, retryable) = page::fetch_browser(&slow, Duration::from_millis(300)).await.unwrap_err();
    assert!(why.contains("still being downloaded") && retryable, "{why}");
    assert_eq!(slow.asked.lock().unwrap().len(), 1, "asked once");

    let late = node(Some(ExtToolsOnlineState::Ready));
    let (_, retryable) = page::fetch_browser(&late, Duration::ZERO).await.unwrap_err();
    assert!(retryable && late.asked.lock().unwrap().is_empty(), "no time left: not even asked");
}

#[cfg(unix)]
#[tokio::test]
async fn a_zip_page_is_unpacked_around_its_index_and_stays_in_its_directory() {
    let e = stub_page_env();
    let site = zip_of(&[("index.html", b"<img src=\"img/a.png\">"), ("img/a.png", &png(2, 2, false))]);
    let (_, id) = e.io.add_file("site.zip", &site).await;
    let out = invoke(&page::PageSnapshot, &e, page_params(PNG_PAGE, &id, json!({"scale": 2, "wait_ms": 250}))).await.unwrap();
    assert_eq!((out.result["width"].as_u64(), out.result["height"].as_u64()), (Some(1280), Some(800)));
    let image = e.io.artifact_bytes(out.result["image_obj_id"].as_str().unwrap()).unwrap();
    assert_eq!(probe::sniff_format(&image), "png");
    page::snapshot_function_object().validate_result(&out.result).unwrap();
    let work = e.ctx.temp_dir.join("page");
    assert_eq!(std::fs::read(work.join("site/img/a.png")).unwrap(), png(2, 2, false));
    let args = std::fs::read_to_string(work.join("args.txt")).unwrap();
    assert!(args.contains("--viewport\n1280x800\n--scale\n2\n--wait-ms\n250\n"), "{args}");

    let e = stub_page_env();
    let (_, id) = e.io.add_file("site.zip", &zip_of(&[("page.html", b"<p>x</p>")])).await;
    let err = invoke(&page::PageSnapshot, &e, page_params(PNG_PAGE, &id, json!({}))).await.unwrap_err();
    assert_eq!(err.code, error_codes::INVALID_PARAMS);
    assert!(err.message.contains("index.html"), "{}", err.message);

    let e = stub_page_env();
    let (_, id) = e.io.add_file("site.zip", &zip_of(&[("index.html", b"<p>x</p>"), ("../../escaped.txt", b"out")])).await;
    let err = invoke(&page::PageSnapshot, &e, page_params(PNG_PAGE, &id, json!({}))).await.unwrap_err();
    assert_eq!(err.code, error_codes::INVALID_PARAMS, "{}", err.message);
    assert!(!e.ctx.temp_dir.join("escaped.txt").exists() && !e.ctx.temp_dir.join("page/escaped.txt").exists());

    let mut e = stub_page_env();
    e.ctx.limits.max_input_bytes = 64 * 1024;
    let (_, id) = e.io.add_file("site.zip", &zip_of(&[("index.html", b"<p>x</p>"), ("big.bin", &vec![0u8; 1024 * 1024])])).await;
    let err = invoke(&page::PageSnapshot, &e, page_params(PNG_PAGE, &id, json!({}))).await.unwrap_err();
    assert_eq!(err.code, error_codes::RESOURCE_LIMIT, "{}", err.message);

    let e = stub_page_env();
    let (_, id) = e.io.add_file("page.html", b"<p>x</p>").await;
    let err = invoke(&page::PageSnapshot, &e, page_params(PNG_PAGE, &id, json!({"viewport_width": 3840, "viewport_height": 4096, "scale": 3}))).await.unwrap_err();
    assert_eq!(err.code, error_codes::RESOURCE_LIMIT);
    assert!(!e.ctx.temp_dir.join("page").exists(), "refused before anything is laid out");
}

// ----- tool-backed tests (run with `cargo test -p workflow -- --ignored`) -----

fn minimal_pdf(pages: &[&str]) -> Vec<u8> {
    let mut objects: Vec<String> = Vec::new();
    let n = pages.len();
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + i * 2)).collect();
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".to_string());
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string());
    for text in pages {
        let page_num = objects.len() + 1;
        let content = if text.is_empty() {
            String::new()
        } else {
            format!("BT /F1 24 Tf 72 700 Td ({text}) Tj ET")
        };
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            page_num + 1
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{obj}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

fn real_env() -> Option<Env> {
    let tool_env = tools::probe_default();
    if tool_env.tools.is_empty() {
        eprintln!("skipped: no media tools found (searched {:?})", tool_env.searched);
        return None;
    }
    Some(env_with(tool_env))
}

fn has(e: &Env, names: &[&str]) -> bool {
    let missing = e.ctx.env.missing_from(names);
    if !missing.is_empty() {
        eprintln!("skipped: missing {missing:?}");
        return false;
    }
    true
}

#[tokio::test]
#[ignore]
async fn poppler_extracts_text_renders_pages_and_probes() {
    let Some(e) = real_env() else { return };
    if !has(&e, &[tools::PDFINFO, tools::PDFTOTEXT, tools::PDFTOPPM]) {
        return;
    }
    let pdf = minimal_pdf(&["First page", "", "ANSWER-42"]);
    let (_, id) = e.io.add_file("doc.pdf", &pdf).await;
    let out = invoke(&probe::Probe, &e, json!({"content_id": id, "family": "pdf"})).await.unwrap();
    assert_eq!(out.result["pages"], 3);
    assert_eq!(out.result["width"], 612);

    let out = invoke(&pdf::ExtractPdfText, &e, json!({"content_id": id, "page_range": [], "max_pages": 10})).await.unwrap();
    assert!(out.cacheable);
    let pages = out.result["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[1]["status"], "no_text");
    assert_eq!(pages[2]["status"], "ok");
    let text = e.io.artifact_bytes(pages[2]["text_obj_id"].as_str().unwrap()).unwrap();
    assert!(String::from_utf8(text).unwrap().contains("ANSWER-42"));
    pdf::extract_text_function_object().validate_result(&out.result).unwrap();

    let out = invoke(&pdf::ExtractPdfText, &e, json!({"content_id": id, "page_range": [3, 3, 9], "max_pages": 10})).await.unwrap();
    assert_eq!(out.result["pages"].as_array().unwrap().len(), 1);
    assert_eq!(out.result["pages"][0]["page"], 3);

    let out = invoke(&pdf::RenderPdfPages, &e, json!({"content_id": id, "dpi": 144, "max_long_edge": 400, "page_range": [1, 3], "max_pages": 10})).await.unwrap();
    let pages = out.result["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0]["status"], "ok");
    assert_eq!(pages[0]["height"], 400);
    let png = e.io.artifact_bytes(pages[0]["image_obj_id"].as_str().unwrap()).unwrap();
    let dims = ::image::load_from_memory(&png).unwrap();
    assert_eq!(dims.height(), 400);
    assert_eq!(out.artifact_refs.len(), 2);
    pdf::render_pages_function_object().validate_result(&out.result).unwrap();

    let out = invoke(&pdf::RenderPdfPages, &e, json!({"content_id": id, "dpi": 36, "max_long_edge": 4096, "page_range": [2], "max_pages": 10})).await.unwrap();
    assert_eq!(out.result["pages"][0]["width"], 306);

    let mut small = env_with((*e.ctx.env).clone());
    small.ctx.limits.max_total_pixels = 10;
    let (_, id2) = small.io.add_file("doc.pdf", &pdf).await;
    let err = invoke(&pdf::RenderPdfPages, &small, json!({"content_id": id2, "dpi": 72, "max_long_edge": 500, "page_range": [], "max_pages": 10})).await.unwrap_err();
    assert_eq!(err.code, error_codes::RESOURCE_LIMIT);
}

#[tokio::test]
#[ignore]
async fn tesseract_reads_scanned_pages_and_replaces_a_garbled_layer() {
    let Some(e) = real_env() else { return };
    if !has(&e, &[tools::PDFINFO, tools::PDFTOPPM, tools::TESSERACT]) {
        return;
    }
    let lines = "Gutenberg printed many books with type";
    let pdf = minimal_pdf(&[lines, lines, lines]);
    let (_, id) = e.io.add_file("doc.pdf", &pdf).await;
    let rendered = invoke(&pdf::RenderPdfPages, &e, json!({"content_id": id, "dpi": 200, "max_long_edge": 2048, "page_range": [], "max_pages": 10})).await.unwrap();
    let images = rendered.result.clone();
    // Page 1 keeps a good layer, page 2 has none (scanned), page 3 a garbled one.
    let (good, _) = e.io.add_file("p1.txt", lines.as_bytes()).await;
    let (bad, _) = e.io.add_file("p3.txt", "Gu7enb3rg pr1nted 巳ooks 矗阳 m4ny w1th 『 typ3 叩".as_bytes()).await;
    let text = json!({"total_pages": 3, "pages": [
        {"page": 1, "status": "ok", "text_obj_id": good},
        {"page": 2, "status": "no_text"},
        {"page": 3, "status": "ok", "text_obj_id": bad}
    ]});
    let out = invoke(&ocr::OcrPages, &e, json!({"text": text, "images": images, "lang": "auto"})).await.unwrap();
    ocr::function_object().validate_result(&out.result).unwrap();
    assert_eq!(out.result["status"], "ok", "{}", out.result);
    assert_eq!(out.result["lang"], "eng", "{}", out.result["basis"]);
    assert_eq!(out.result["garbled_layer"], true);
    let pages = out.result["pages"].as_array().unwrap();
    let scanned = e.io.artifact_bytes(pages[1]["ocr_text_obj_id"].as_str().unwrap()).unwrap();
    assert!(String::from_utf8(scanned).unwrap().contains("Gutenberg"));
    assert!(pages[2]["agreement"].as_u64().unwrap() < u64::from(ocr::GARBLED_AGREEMENT));
    assert!(pages[2]["ocr_clean"].as_u64().unwrap() > pages[2]["layer_clean"].as_u64().unwrap());
    assert_eq!(pages[0]["status"], "ok", "a garbled window reads every page");
    assert!(pages[0]["agreement"].as_u64().unwrap() >= 80);
}

async fn make_video(e: &Env, with_audio: bool) -> Option<String> {
    let ffmpeg = e.ctx.env.tool(tools::FFMPEG)?.path.clone();
    let path = e.ctx.temp_dir.join(if with_audio { "a.mp4" } else { "v.mp4" });
    let mut args = vec!["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=duration=2:size=64x64:rate=5"];
    if with_audio {
        args.extend(["-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-c:a", "aac"]);
    }
    args.extend(["-pix_fmt", "yuv420p", "-c:v", "libx264", "-t", "2"]);
    let args: Vec<String> = args.into_iter().map(String::from).chain([path.to_string_lossy().into_owned()]).collect();
    let out = e.ctx.run_tool(&ffmpeg, &args, 64 * 1024).await.unwrap();
    if !out.success {
        eprintln!("skipped: ffmpeg cannot generate the fixture: {}", out.stderr_tail);
        return None;
    }
    let bytes = tokio::fs::read(&path).await.unwrap();
    Some(e.io.add_file("video.mp4", &bytes).await.1)
}

#[tokio::test]
#[ignore]
async fn ffmpeg_extracts_frames_and_audio() {
    let Some(e) = real_env() else { return };
    if !has(&e, &[tools::FFPROBE, tools::FFMPEG]) {
        return;
    }
    let Some(silent) = make_video(&e, false).await else { return };
    let out = invoke(&probe::Probe, &e, json!({"content_id": silent, "family": "video"})).await.unwrap();
    assert_eq!(out.result["has_audio"], false);
    assert_eq!(out.result["width"], 64);
    assert!(out.result["duration_ms"].as_u64().unwrap() >= 1900);

    let out = invoke(&video::ExtractFrames, &e, json!({"content_id": silent, "strategy": "uniform", "max_frames": 4, "frame_max_edge": 32, "max_duration_ms": 60000})).await.unwrap();
    let frames = out.result["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 4);
    assert!(frames.iter().all(|f| f["status"] == "ok"));
    assert_eq!(frames[0]["width"], 32);
    assert_eq!(out.artifact_refs.len(), 4);
    video::extract_frames_function_object().validate_result(&out.result).unwrap();

    let out = invoke(&video::ExtractAudio, &e, json!({"content_id": silent, "max_duration_ms": 60000})).await.unwrap();
    assert_eq!(out.result["status"], "absent");
    assert!(out.artifact_refs.is_empty());

    let err = invoke(&video::ExtractFrames, &e, json!({"content_id": silent, "strategy": "uniform", "max_frames": 4, "frame_max_edge": 32, "max_duration_ms": 1000})).await.unwrap_err();
    assert_eq!(err.code, error_codes::RESOURCE_LIMIT);

    let Some(with_audio) = make_video(&e, true).await else { return };
    let out = invoke(&video::ExtractAudio, &e, json!({"content_id": with_audio, "max_duration_ms": 60000})).await.unwrap();
    assert_eq!(out.result["status"], "ok");
    assert_eq!(out.result["codec"], "aac");
    let mp3 = e.io.artifact_bytes(out.result["audio_obj_id"].as_str().unwrap()).unwrap();
    assert!(mp3.len() > 1000);
    video::extract_audio_function_object().validate_result(&out.result).unwrap();
}

#[tokio::test]
#[ignore]
async fn soffice_converts_documents_to_pdf() {
    let Some(e) = real_env() else { return };
    if !has(&e, &[tools::SOFFICE]) {
        return;
    }
    let (_, id) = e.io.add_file("note.txt", b"Hello from a text document\nANSWER-42\n").await;
    let out = invoke(&document::ToPdf, &e, json!({"content_id": id, "format": "txt"})).await.unwrap();
    assert!(out.cacheable);
    let pdf = e.io.artifact_bytes(out.result["pdf_obj_id"].as_str().unwrap()).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    assert!(out.result["pdf_content_id"].as_str().unwrap().contains(':'));
    if e.ctx.env.tool(tools::PDFINFO).is_some() {
        assert_eq!(out.result["pages"], 1);
    }
    document::function_object().validate_result(&out.result).unwrap();
}

/// What poppler reads back from a PDF: `(pdfinfo, pdftotext)`.
async fn read_pdf(e: &Env, pdf: &[u8]) -> Option<(String, String)> {
    let (pdfinfo, pdftotext) = (e.ctx.env.tool(tools::PDFINFO)?, e.ctx.env.tool(tools::PDFTOTEXT)?);
    let path = e.ctx.temp_dir.join("read.pdf");
    std::fs::write(&path, pdf).unwrap();
    let path = path.to_string_lossy().into_owned();
    let info = e.ctx.run_tool(&pdfinfo.path, &[path.clone()], STDOUT_LIMIT).await.unwrap().ok().unwrap();
    let text = e.ctx.run_tool(&pdftotext.path, &[path, "-".to_string()], STDOUT_LIMIT).await.unwrap().ok().unwrap();
    Some((info.stdout_string(), text.stdout_string()))
}

#[tokio::test]
#[ignore]
async fn page_render_prints_a_chinese_page_to_a4_takes_a_snapshot_and_reaches_no_network() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let Some(mut e) = real_env() else { return };
    if !has(&e, &[tools::PAGE_RENDER]) {
        return;
    }
    // As deep as in the service, where the browser's socket paths would not fit.
    e.ctx.temp_dir = e.ctx.temp_dir.join("opt/buckyos/data/cache/workflow/exec/t-0169ddaa93524c83a1c61bf302a0c1e0_page_to_pdf_1");
    std::fs::create_dir_all(&e.ctx.temp_dir).unwrap();
    assert!(e.ctx.temp_dir.as_os_str().len() > 100, "{}", e.ctx.temp_dir.display());
    // An address the page asks for; nothing may arrive there.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    tokio::spawn(async move {
        while listener.accept().await.is_ok() {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });

    let chapters: String = (1..=4)
        .map(|n| format!("<section><h1>第{n}章 系统渲染</h1><p>这是第{n}页的正文，包含中文字符。ANSWER-{n}</p></section>"))
        .collect();
    let html = format!(
        r#"<!doctype html><html lang="zh"><head><meta charset="utf-8"><title>系统渲染</title>
<style>section {{ break-before: page; }} section:first-of-type {{ break-before: auto; }} body {{ font-size: 16pt; }}</style></head>
<body><img src="http://127.0.0.1:{port}/pixel.png">{chapters}
<script>fetch("http://127.0.0.1:{port}/beacon").catch(() => {{}}).finally(() => {{ window.ready = true; }});</script></body></html>"#
    );
    let (_, id) = e.io.add_file("page.html", html.as_bytes()).await;
    let footer = r#"<div style="font-size: 8pt; width: 100%; text-align: center">PAGE <span class="pageNumber"></span> OF <span class="totalPages"></span></div>"#;
    let out = invoke(&page::PageToPdf, &e, page_params(PDF_PAGE, &id, json!({"margin_mm": 15, "footer_html": footer, "wait_ready": "window.ready === true"}))).await.unwrap();
    assert!(out.cacheable);
    page::to_pdf_function_object().validate_result(&out.result).unwrap();
    assert_eq!(out.result["pages"], 4, "{}", out.result);
    let pdf = e.io.artifact_bytes(out.result["pdf_obj_id"].as_str().unwrap()).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    assert_eq!(hits.load(Ordering::SeqCst), 0, "the page reached the network");
    let blocked = out.metrics["warnings"].as_array().unwrap();
    assert!(blocked.iter().any(|w| w.as_str().unwrap().contains(&format!("127.0.0.1:{port}/pixel.png"))), "{}", out.metrics);
    eprintln!("page-render: sandbox={} warnings={}", out.metrics["sandbox"], out.metrics["warnings"]);
    match read_pdf(&e, &pdf).await {
        Some((info, text)) => {
            let parsed = parse_pdfinfo(&info);
            assert_eq!(parsed.pages, 4, "{info}");
            let (width, height) = parsed.page_sizes[0];
            assert!((width - 595.0).abs() < 2.0 && (height - 842.0).abs() < 2.0, "A4 is 595 x 842 pt, got {width} x {height}");
            for n in 1..=4 {
                assert!(text.contains(&format!("第{n}章 系统渲染")) && text.contains(&format!("ANSWER-{n}")), "{text}");
            }
            assert!(text.contains("正文，包含中文字符"), "{text}");
            assert!(text.contains("PAGE 4 OF 4"), "{text}");
        }
        None => eprintln!("skipped reading the PDF back: no poppler"),
    }

    let out = invoke(&page::PageSnapshot, &e, page_params(PNG_PAGE, &id, json!({"viewport_width": 800, "viewport_height": 600, "scale": 2, "wait_ready": "window.ready === true"}))).await.unwrap();
    page::snapshot_function_object().validate_result(&out.result).unwrap();
    let image = ::image::load_from_memory(&e.io.artifact_bytes(out.result["image_obj_id"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(out.result["width"], 1600);
    assert_eq!((u64::from(image.width()), u64::from(image.height())), (1600, out.result["height"].as_u64().unwrap()));
    assert!(image.height() >= 1200, "the whole page, at least the viewport");
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let site = zip_of(&[
        ("index.html", "<meta charset=\"utf-8\"><link rel=\"stylesheet\" href=\"css/a.css\"><p class=\"mark\">压缩包里的页面 ZIP-PAGE</p><img src=\"img/a.png\">".as_bytes()),
        ("css/a.css", b".mark { color: #c00; }"),
        ("img/a.png", &png(40, 30, false)),
    ]);
    let (_, id) = e.io.add_file("site.zip", &site).await;
    let out = invoke(&page::PageToPdf, &e, page_params(PDF_PAGE, &id, json!({"paper": "100x150mm"}))).await.unwrap();
    assert_eq!(out.result["pages"], 1);
    assert_eq!(out.metrics["warnings"], json!([]), "everything the page asks for is in the zip");
    if let Some((info, text)) = read_pdf(&e, &e.io.artifact_bytes(out.result["pdf_obj_id"].as_str().unwrap()).unwrap()).await {
        let (width, height) = parse_pdfinfo(&info).page_sizes[0];
        assert!((width - 283.5).abs() < 2.0 && (height - 425.2).abs() < 2.0, "100 x 150 mm, got {width} x {height} pt");
        assert!(text.contains("压缩包里的页面 ZIP-PAGE"), "{text}");
    }
}

/// N17: what a tool sees of an `/ndn/` input, against a real HTTP server.
mod ndn_input {
    use super::*;
    use crate::native::{
        ArtifactRef, NativeIo, ToolInput, ToolInputLease, ToolInputRequest, NDN_PROTOCOL_WHITELIST,
    };
    use async_trait::async_trait;
    use buckyos_api::error_codes;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const TOKEN: &str = "bkt_SecretOfTheTest-123";

    /// `/ndn/`-shaped: wants the token in the hint, serves Range, remembers what it was asked.
    struct Origin {
        port: u16,
        ranges: Arc<Mutex<Vec<String>>>,
        hits: Arc<AtomicUsize>,
    }

    async fn serve(bytes: Vec<u8>) -> Origin {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let hits = Arc::new(AtomicUsize::new(0));
        let (seen, counted) = (ranges.clone(), hits.clone());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                let bytes = bytes.clone();
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let first = head.lines().next().unwrap_or("");
                    if !first.contains(TOKEN) {
                        let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    let range = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_string));
                    let len = bytes.len() as u64;
                    let (start, end, status) = match range {
                        Some(r) => {
                            seen.lock().unwrap().push(r.clone());
                            let (a, b) = r.trim().split_once('-').unwrap();
                            let start: u64 = a.parse().unwrap_or(0);
                            let end: u64 = b.parse().unwrap_or(len - 1).min(len - 1);
                            if start >= len {
                                let msg = format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                                let _ = socket.write_all(msg.as_bytes()).await;
                                return;
                            }
                            (start, end, "206 Partial Content")
                        }
                        None => (0, len - 1, "200 OK"),
                    };
                    let header = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        end - start + 1
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    if !first.starts_with("HEAD") {
                        let _ = socket.write_all(&bytes[start as usize..=end as usize]).await;
                    }
                });
            }
        });
        Origin { port, ranges, hits }
    }

    /// The memory IO, except that a tool's input is a URL with a token, as in a Zone.
    struct UrlIo {
        inner: Arc<MemoryNativeIo>,
        location: String,
        released: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl NativeIo for UrlIo {
        async fn content_size(&self, id: &str) -> Result<Option<u64>, ThunkExecutionError> {
            self.inner.content_size(id).await
        }
        async fn read_content(&self, id: &str, max: u64) -> Result<Vec<u8>, ThunkExecutionError> {
            self.inner.read_content(id, max).await
        }
        async fn materialize(&self, _: &str, _: &Path, _: u64) -> Result<u64, ThunkExecutionError> {
            panic!("a tool input is not copied to a temp file");
        }
        async fn open_tool_input(&self, request: &ToolInputRequest<'_>) -> Result<ToolInput, ThunkExecutionError> {
            let size = self.inner.content_size(request.content_id).await?.unwrap_or(0);
            Ok(ToolInput {
                location: self.location.clone(),
                size,
                protocols: NDN_PROTOCOL_WHITELIST,
                secrets: vec![self.location.clone(), TOKEN.to_string()],
                lease: Some(ToolInputLease { key: format!("inputs/{}", request.execution_id), token_id: "t_1".into() }),
            })
        }
        async fn release_tool_input(&self, lease: &ToolInputLease) {
            self.released.lock().unwrap().push(lease.key.clone());
        }
        async fn put_artifact(&self, key: &str, name: &str, content_type: &str, bytes: Vec<u8>) -> Result<ArtifactRef, ThunkExecutionError> {
            self.inner.put_artifact(key, name, content_type, bytes).await
        }
        async fn put_artifact_file(&self, key: &str, name: &str, content_type: &str, path: &Path) -> Result<ArtifactRef, ThunkExecutionError> {
            self.inner.put_artifact_file(key, name, content_type, path).await
        }
        async fn put_object(&self, obj_type: &str, value: &Value) -> Result<String, ThunkExecutionError> {
            self.inner.put_object(obj_type, value).await
        }
        async fn get_object(&self, obj_id: &str) -> Result<Option<Value>, ThunkExecutionError> {
            self.inner.get_object(obj_id).await
        }
        async fn artifact_available(&self, obj_id: &str) -> bool {
            self.inner.artifact_available(obj_id).await
        }
        async fn grant_holdings(&self, user_id: &str, app_id: &str, obj_ids: &[String]) -> Result<(), String> {
            self.inner.grant_holdings(user_id, app_id, obj_ids).await
        }
    }

    fn url_of(port: u16) -> String {
        let hint = ndn_lib::NdnHint { path: None, token: Some(TOKEN.to_string()) }.to_query().unwrap();
        format!("http://127.0.0.1:{port}/ndn/cyfile:input?{hint}")
    }

    fn with_url(e: &mut Env, location: String) -> Arc<UrlIo> {
        let io = Arc::new(UrlIo { inner: e.io.clone(), location, released: Mutex::new(Vec::new()) });
        e.ctx.io = io.clone();
        io
    }

    #[test]
    fn tokens_are_scrubbed_however_they_got_there() {
        let text = format!("[http] {} failed: bkt_abc-_9 then %22{TOKEN}%22 end", url_of(1));
        let out = crate::native::scrub_tokens(&text);
        assert!(!out.contains("abc-_9") && !out.contains(TOKEN), "{out}");
        assert!(out.ends_with("%22bkt_***%22 end"), "{out}");
    }

    #[tokio::test]
    #[ignore]
    async fn ffmpeg_reads_a_token_url_with_range_and_leaves_no_temp_copy() {
        let Some(mut e) = real_env() else { return };
        if !has(&e, &[tools::FFPROBE, tools::FFMPEG]) {
            return;
        }
        // Large enough that a reader has to seek to the index at the end of the file.
        let tail = e.ctx.temp_dir.join("tail.mp4");
        let ffmpeg = e.ctx.env.tool(tools::FFMPEG).unwrap().path.clone();
        let args: Vec<String> = [
            "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=duration=4:size=640x480:rate=25", "-f", "lavfi", "-i", "sine=frequency=440:duration=4",
            "-c:a", "aac", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "1", "-t", "4", tail.to_str().unwrap(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert!(e.ctx.run_tool(&ffmpeg, &args, 1024).await.unwrap().success);
        let bytes = std::fs::read(&tail).unwrap();
        let at = |tag: &[u8]| bytes.windows(4).position(|w| w == tag).unwrap();
        assert!(at(b"moov") > bytes.len() / 2, "the index follows the media");
        assert!(bytes.len() > 1024 * 1024, "{} bytes", bytes.len());
        let (_, id) = e.io.add_file("tail.mp4", &bytes).await;
        std::fs::remove_file(&tail).unwrap();
        let origin = serve(bytes.clone()).await;
        let io = with_url(&mut e, url_of(origin.port));

        let out = invoke(&probe::Probe, &e, json!({"content_id": id, "family": "video"})).await.unwrap();
        assert_eq!(out.result["has_audio"], true);
        assert_eq!(out.result["size"], bytes.len());
        assert_eq!(out.result["width"], 640);
        assert!(!origin.ranges.lock().unwrap().is_empty(), "it read by Range");
        assert!(origin.ranges.lock().unwrap().iter().any(|r| r.split('-').next().unwrap().parse::<usize>().unwrap() > 0), "and seeked");

        let out = invoke(&video::ExtractFrames, &e, json!({"content_id": id, "strategy": "uniform", "max_frames": 2, "frame_max_edge": 32, "max_duration_ms": 60000})).await.unwrap();
        assert_eq!(out.result["frames"].as_array().unwrap().iter().filter(|f| f["status"] == "ok").count(), 2);
        let out = invoke(&video::ExtractAudio, &e, json!({"content_id": id, "max_duration_ms": 60000})).await.unwrap();
        assert_eq!(out.result["status"], "ok");
        assert!(!e.ctx.temp_dir.join("input.video").exists());

        e.ctx.release_tool_inputs().await;
        assert_eq!(io.released.lock().unwrap().len(), 3, "each open is released");
        e.ctx.release_tool_inputs().await;
        assert_eq!(io.released.lock().unwrap().len(), 3, "once");
    }

    #[tokio::test]
    #[ignore]
    async fn a_playlist_cannot_make_the_tool_reach_anything_else() {
        let Some(mut e) = real_env() else { return };
        if !has(&e, &[tools::FFPROBE, tools::FFMPEG]) {
            return;
        }
        let internal = serve(b"not media".to_vec()).await;
        let playlist = format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nhttp://127.0.0.1:{}/ndn/x?secret=internal\n#EXT-X-ENDLIST\n", internal.port);
        let (_, id) = e.io.add_file("list.m3u8", playlist.as_bytes()).await;
        let origin = serve(playlist.into_bytes()).await;
        with_url(&mut e, url_of(origin.port));
        let err = invoke(&probe::Probe, &e, json!({"content_id": id, "family": "video"})).await.unwrap_err();
        assert_eq!(err.code, error_codes::TOOL_FAILED);
        assert_eq!(internal.hits.load(Ordering::SeqCst), 0, "no request left for the address in the file");
        let concat = format!("ffconcat version 1.0\nfile 'http://127.0.0.1:{}/ndn/x'\n", internal.port);
        let (_, id) = e.io.add_file("list.ffconcat", concat.as_bytes()).await;
        let origin = serve(concat.into_bytes()).await;
        with_url(&mut e, url_of(origin.port));
        assert!(invoke(&probe::Probe, &e, json!({"content_id": id, "family": "video"})).await.is_err());
        assert_eq!(internal.hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    #[ignore]
    async fn a_failed_tool_shows_no_token() {
        let Some(mut e) = real_env() else { return };
        if !has(&e, &[tools::FFPROBE]) {
            return;
        }
        let (_, id) = e.io.add_file("garbage.bin", b"this is not media at all, not even close").await;
        let origin = serve(b"this is not media at all, not even close".to_vec()).await;
        with_url(&mut e, url_of(origin.port));
        let err = invoke(&probe::Probe, &e, json!({"content_id": id, "family": "video"})).await.unwrap_err();
        let shown = format!("{} {} {}", err.code, err.message, err.details);
        assert!(!shown.contains(TOKEN) && !shown.contains("hint"), "{shown}");
        // And one that names the URL itself in its error.
        with_url(&mut e, url_of(1));
        let err = invoke(&probe::Probe, &e, json!({"content_id": id, "family": "video"})).await.unwrap_err();
        let shown = format!("{} {} {}", err.code, err.message, err.details);
        assert!(!shown.contains(TOKEN), "{shown}");
        assert!(shown.contains("<input>") || !shown.contains("127.0.0.1"), "{shown}");
    }
}

/// What `media.ocr_pages` decides on a corpus: `MEDIA_OCR_CORPUS=<dir>` holds one
/// directory per document with `pNNN.png` page images and `pNNN.txt` text layers
/// (empty for scanned pages); the result of each goes to `<dir>/<doc>.ocr.json`.
#[tokio::test]
#[ignore]
async fn ocr_pages_on_a_corpus() {
    let Some(corpus) = std::env::var_os("MEDIA_OCR_CORPUS").map(std::path::PathBuf::from) else {
        eprintln!("skipped: MEDIA_OCR_CORPUS is not set");
        return;
    };
    let Some(e) = real_env() else { return };
    if !has(&e, &[tools::TESSERACT]) {
        return;
    }
    let mut docs: Vec<_> = std::fs::read_dir(&corpus).unwrap().flatten().map(|d| d.path()).filter(|p| p.is_dir()).collect();
    docs.sort();
    for doc in docs {
        let mut pngs: Vec<_> = std::fs::read_dir(&doc).unwrap().flatten().map(|d| d.path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
        pngs.sort();
        let (mut texts, mut images) = (Vec::new(), Vec::new());
        for png in &pngs {
            let page: u32 = png.file_stem().unwrap().to_string_lossy().trim_start_matches('p').parse().unwrap();
            let (image_id, _) = e.io.add_file(&format!("page-{page}.png"), &std::fs::read(png).unwrap()).await;
            images.push(json!({"page": page, "status": "ok", "image_obj_id": image_id}));
            let layer = std::fs::read(png.with_extension("txt")).unwrap_or_default();
            if String::from_utf8_lossy(&layer).trim().is_empty() {
                texts.push(json!({"page": page, "status": "no_text"}));
            } else {
                let (text_id, _) = e.io.add_file(&format!("page-{page}.txt"), &layer).await;
                texts.push(json!({"page": page, "status": "ok", "text_obj_id": text_id}));
            }
        }
        let started = std::time::Instant::now();
        let out = invoke(&ocr::OcrPages, &e, json!({"text": {"pages": texts}, "images": {"pages": images}, "lang": "auto"})).await.unwrap();
        let mut result = out.result.clone();
        result["seconds"] = json!(started.elapsed().as_secs_f64());
        std::fs::write(corpus.join(format!("{}.ocr.json", doc.file_name().unwrap().to_string_lossy())), serde_json::to_vec_pretty(&result).unwrap()).unwrap();
        eprintln!("{}: {} lang={} garbled={} {:.1}s", doc.display(), result["status"], result["lang"], result["garbled_layer"], started.elapsed().as_secs_f64());
    }
}

// ---------- media.understand functions ----------

mod understand {
    use super::*;
    use crate::functions::media::audio::{self, Phrase};
    use crate::functions::media::plan::{self, Decision, Identity};
    use crate::functions::media::result;
    use buckyos_api::media_fit::{limit_keys, MediaFacts, MediaKind, ModelMediaProfile};
    use buckyos_api::{features, MediaEntryKind, MediaEntryStatus, MediaManifest};

    fn model(caps: &[&str], limits: &[(&str, u64)]) -> ModelMediaProfile {
        ModelMediaProfile {
            exact_model: "m@p".to_string(),
            capabilities: caps.iter().map(|c| c.to_string()).collect(),
            limits: limits.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            mime_types: BTreeMap::new(),
        }
    }

    fn facts(mime: &str, bytes: u64) -> MediaFacts {
        MediaFacts::new(mime, bytes)
    }

    fn decide(f: &MediaFacts, m: &ModelMediaProfile) -> Decision {
        let identity = match f.kind {
            MediaKind::Office => Identity::Office { format: "docx" },
            _ => Identity::Unknown,
        };
        plan::decide(f, &identity, m)
    }

    #[test]
    fn plan_passes_through_what_fits_and_routes_the_rest() {
        let vision = model(&[features::VISION], &[(limit_keys::IMAGE_MAX_INPUT_BYTES, 5_000_000), (limit_keys::IMAGE_MAX_LONG_EDGE, 2048)]);
        let mut image = facts("image/png", 100_000);
        image.width = Some(1600);
        image.height = Some(900);
        assert_eq!(decide(&image, &vision).path, plan::PATH_ORIGINAL);
        image.width = Some(4000);
        let d = decide(&image, &vision);
        assert_eq!(d.path, plan::PATH_FIT_IMAGE);
        assert!(d.reason.contains("long edge 4000"), "{}", d.reason);
        assert_eq!(decide(&image, &model(&[], &[])).path, plan::PATH_UNSUPPORTED);
        // No stated image limit: never given directly, fitted with the defaults.
        image.width = Some(100);
        assert_eq!(decide(&image, &model(&[features::VISION], &[])).path, plan::PATH_FIT_IMAGE);
        // Bytes stated, no dimension limit (Gemini, grok): any size within the bytes is direct,
        // even with unknown dimensions; over the bytes it is fitted.
        let bytes_only = model(&[features::VISION], &[(limit_keys::IMAGE_MAX_INPUT_BYTES, 200_000)]);
        image.width = Some(9000);
        image.height = Some(9000);
        assert_eq!(decide(&image, &bytes_only).path, plan::PATH_ORIGINAL);
        image.width = None;
        image.height = None;
        assert_eq!(decide(&image, &bytes_only).path, plan::PATH_ORIGINAL);
        image.bytes = 300_000;
        assert_eq!(decide(&image, &bytes_only).path, plan::PATH_FIT_IMAGE);
        assert_eq!(plan::fit_targets(&bytes_only), (2048, 4_194_304, 200_000));
        image.bytes = 100_000;
        image.width = Some(100);
        image.height = Some(900);
        assert_eq!(plan::fit_targets(&model(&[], &[])), (2048, 4_194_304, 3_670_016));
        assert_eq!(plan::fit_targets(&vision).0, 2048);
        assert_eq!(
            plan::fit_targets(&model(&[], &[(limit_keys::IMAGE_MAX_INPUT_BYTES, 5_000_000), (limit_keys::REQUEST_MAX_INPUT_BYTES, 4_000_000)])).2,
            4_000_000
        );

        // Audio: listens and fits / does not listen / too long.
        let listens = model(&[features::AUDIO_UNDERSTAND], &[(limit_keys::AUDIO_MAX_INPUT_BYTES, 20_000_000), (limit_keys::AUDIO_MAX_INPUT_DURATION_SECONDS, 600)]);
        let mut voice = facts("audio/ogg", 50_000);
        voice.duration_ms = Some(12_000);
        assert_eq!(decide(&voice, &listens).path, plan::PATH_ORIGINAL);
        let d = decide(&voice, &model(&[], &[]));
        assert_eq!(d.path, plan::PATH_TRANSCRIBE);
        assert!(d.reason.contains("audio_understand"), "{}", d.reason);
        voice.duration_ms = Some(3_600_000);
        assert_eq!(decide(&voice, &listens).path, plan::PATH_TRANSCRIBE, "transcoding does not shorten a recording");
        // Listens, but not to WebM: rewritten as MP3.
        let mut picky = listens.clone();
        picky.mime_types.insert("audio".to_string(), vec!["audio/mpeg".to_string(), "audio/wav".to_string()]);
        let mut webm = facts("audio/webm", 80_000);
        webm.duration_ms = Some(20_000);
        let d = decide(&webm, &picky);
        assert_eq!(d.path, plan::PATH_TRANSCODE, "{}", d.reason);
        assert_eq!(d.transcode, Some(("mp3", "audio/mpeg")));
        // Only WAV, which would be too large: transcribe.
        picky.mime_types.insert("audio".to_string(), vec!["audio/wav".to_string()]);
        picky.limits.insert(limit_keys::AUDIO_MAX_INPUT_BYTES.to_string(), 100_000);
        assert_eq!(decide(&webm, &picky).path, plan::PATH_TRANSCRIBE);
        // No length in the header: bounded by bytes at the lowest bitrate.
        let mut note = facts("audio/webm", 10_000);
        note.duration_ms = None;
        let mut listens_webm = listens.clone();
        listens_webm.mime_types.insert("audio".to_string(), vec!["audio/webm".to_string()]);
        assert_eq!(decide(&note, &listens_webm).path, plan::PATH_ORIGINAL);

        // Video.
        let watches = model(&[features::VIDEO_UNDERSTAND], &[(limit_keys::VIDEO_MAX_INPUT_BYTES, 20_000_000)]);
        let mut clip = facts("video/mp4", 5_000_000);
        clip.duration_ms = Some(30_000);
        assert_eq!(decide(&clip, &watches).path, plan::PATH_ORIGINAL);
        clip.bytes = 50_000_000;
        assert_eq!(decide(&clip, &watches).path, plan::PATH_VIDEO_FOLDER);
        assert_eq!(decide(&clip, &model(&[], &[])).path, plan::PATH_VIDEO_FOLDER);

        // PDF.
        let reads = model(&[features::DOCUMENT], &[(limit_keys::DOCUMENT_MAX_INPUT_BYTES, 30_000_000), (limit_keys::DOCUMENT_MAX_INPUT_PAGES, 100)]);
        let mut pdf = facts("application/pdf", 2_000_000);
        pdf.pages = Some(60);
        assert_eq!(decide(&pdf, &reads).path, plan::PATH_ORIGINAL);
        pdf.pages = Some(403);
        assert_eq!(decide(&pdf, &reads).path, plan::PATH_PDF_FOLDER);
        pdf.pages = None;
        assert_eq!(decide(&pdf, &reads).path, plan::PATH_PDF_FOLDER, "page count unknown against a stated page limit");
        assert_eq!(decide(&facts("application/pdf", 1000), &model(&[], &[])).path, plan::PATH_PDF_FOLDER);

        // Office, text, archives, the rest.
        let docx = facts("application/vnd.openxmlformats-officedocument.wordprocessingml.document", 30_000);
        assert_eq!(decide(&docx, &reads).path, plan::PATH_OFFICE);
        let context = model(&[], &[(limit_keys::MAX_CONTEXT_TOKENS, 1000)]);
        assert_eq!(decide(&facts("text/plain", 1500), &context).path, plan::PATH_ORIGINAL);
        assert_eq!(decide(&facts("text/plain", 5000), &context).path, plan::PATH_UNSUPPORTED);
        let zip = decide(&facts("application/zip", 5000), &context);
        assert_eq!(zip.path, plan::PATH_UNSUPPORTED);
        assert!(zip.reason.contains("archive"));
        let xlsx = facts("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", 5000);
        let d = plan::decide(&xlsx, &Identity::Spreadsheet { mime: "x" }, &context);
        assert_eq!(d.path, plan::PATH_UNSUPPORTED);
        assert!(d.reason.contains("spreadsheet"));
        let mut unknown = facts("application/octet-stream", 5000);
        unknown.kind = MediaKind::Other;
        assert!(decide(&unknown, &context).reason.contains("not recognized"));
    }

    #[test]
    fn plan_tells_files_by_their_bytes() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.resize(64, 0);
        assert_eq!(plan::sniff(&wav), "wav");
        assert_eq!(plan::sniff(b"ID3\x04\0\0\0\0\0\0"), "mp3");
        assert_eq!(plan::sniff(&[0xFF, 0xFB, 0x90, 0x64]), "mp3");
        assert_eq!(plan::sniff(&[0xFF, 0xF1, 0x50, 0x80]), "aac");
        assert_eq!(plan::sniff(b"OggS\0\x02"), "ogg");
        assert_eq!(plan::sniff(b"fLaC\0\0"), "flac");
        let mut webm = vec![0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81, 0x01, 0x42, 0x82, 0x84];
        webm.extend_from_slice(b"webm\x42\x87");
        assert_eq!(plan::sniff(&webm), "webm");
        assert_eq!(plan::sniff(&[0x1A, 0x45, 0xDF, 0xA3, 0x42, 0x82, 0x88, b'm', b'a', b't', b'r', b'o', b's', b'k', b'a']), "matroska");
        assert_eq!(plan::sniff(b"\0\0\0\x18ftypheic\0\0\0\0"), "heic");
        assert_eq!(plan::sniff(b"\0\0\0\x18ftypisom\0\0\0\0"), "mp4");
        assert_eq!(plan::sniff(&[0x1F, 0x8B, 0x08, 0]), "gzip");
        assert_eq!(plan::sniff(&png(4, 4, false)), "png");

        assert!(plan::looks_like_text("中文 text\n".as_bytes()));
        let cut = "中文".as_bytes();
        assert!(plan::looks_like_text(&cut[..4]), "a character cut by the end of the head");
        assert!(!plan::looks_like_text(b"bin\0ary"));
        assert!(!plan::looks_like_text(&[0xC3, 0x28, b'a']));
        assert_eq!(plan::extension("Report.DOCX").as_deref(), Some("docx"));
        assert_eq!(plan::extension(".bashrc"), None);

        let docx = zip_of(&[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", b"<w:document/>")]);
        assert_eq!(plan::zip_office_kind(&docx), Some(Identity::Office { format: "docx" }));
        let odp = zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.presentation")]);
        assert_eq!(plan::zip_office_kind(&odp), Some(Identity::Office { format: "odp" }));
        let plain = zip_of(&[("notes.txt", b"hi")]);
        assert_eq!(plan::zip_office_kind(&plain), None);
        assert_eq!(plan::identify("zip", Some("zip"), b"PK", None), Identity::Archive { mime: "application/zip" });
        assert_eq!(plan::identify("zip", Some("docx"), b"PK", None), Identity::Office { format: "docx" });
        assert_eq!(plan::identify("ole", Some("ppt"), b"", None), Identity::Office { format: "ppt" });
        assert!(matches!(plan::identify("ole", Some("xls"), b"", None), Identity::Spreadsheet { .. }));
        assert_eq!(plan::identify("unknown", Some("md"), b"# title\n", None), Identity::Text { mime: "text/markdown" });
        assert_eq!(plan::identify("unknown", None, b"\0\x01\x02", None), Identity::Unknown);

        let cover_art = video::VideoInfo { format_name: "mp3".into(), duration_ms: 1000, audio_codec: Some("mp3".into()), ..Default::default() };
        assert_eq!(plan::media_kind("mp3", &cover_art), Some((MediaKind::Audio, "audio/mpeg")));
        let voice = video::VideoInfo { format_name: "matroska,webm".into(), audio_codec: Some("opus".into()), ..Default::default() };
        assert_eq!(plan::media_kind("webm", &voice), Some((MediaKind::Audio, "audio/webm")));
        let clip = video::VideoInfo { format_name: "mov,mp4,m4a,3gp,3g2,mj2".into(), width: Some(64), height: Some(64), video_codec: Some("h264".into()), ..Default::default() };
        assert_eq!(plan::media_kind("mp4", &clip), Some((MediaKind::Video, "video/mp4")));
        assert_eq!(plan::media_kind("mp4", &video::VideoInfo::default()), None);
        let probed = r#"{"format": {"format_name": "mp3", "duration": "3.0"}, "streams": [
            {"codec_type": "audio", "codec_name": "mp3"},
            {"codec_type": "video", "codec_name": "mjpeg", "width": 300, "height": 300, "disposition": {"attached_pic": 1}}]}"#;
        let info = video::parse_ffprobe(probed).unwrap();
        assert_eq!(info.width, None, "cover art is not a video stream");
        assert_eq!(info.duration_ms, 3000);
    }

    fn profile_json(caps: &[&str], limits: Value) -> Value {
        json!({"exact_model": "m@p", "capabilities": caps, "limits": limits})
    }

    #[tokio::test]
    async fn plan_function_measures_and_decides_without_tools() {
        let e = env();
        let (_, id) = e.io.add_file("photo.png", &png(300, 200, false)).await;
        let fits = profile_json(&["vision"], json!({"image.max_input_bytes": 5_000_000, "image.max_long_edge": 2048}));
        let out = invoke(&plan::Plan, &e, json!({"content_id": id, "name": "photo.png", "model": fits})).await.unwrap();
        plan::function_object().validate_result(&out.result).unwrap();
        assert_eq!(out.result["path"], "original");
        assert_eq!(out.result["mime"], "image/png");
        assert_eq!(out.result["facts"]["width"], 300);
        assert_eq!(out.result["facts"]["format"], "png");
        let small = profile_json(&["vision"], json!({"image.max_input_bytes": 5_000_000, "image.max_long_edge": 100}));
        let out = invoke(&plan::Plan, &e, json!({"content_id": id, "name": "", "model": small})).await.unwrap();
        assert_eq!(out.result["path"], "fit_image");
        assert_eq!(out.result["fit"]["max_long_edge"], 100);
        assert_eq!(out.result["name"], "input");

        let docx = zip_of(&[("word/document.xml", b"<w:document/>")]);
        let (_, id) = e.io.add_file("no-extension", &docx).await;
        let out = invoke(&plan::Plan, &e, json!({"content_id": id, "name": "no-extension", "model": fits})).await.unwrap();
        assert_eq!(out.result["path"], "office");
        assert_eq!(out.result["office_format"], "docx");
        assert_eq!(out.result["kind"], "office");

        let (_, id) = e.io.add_file("a.zip", &zip_of(&[("a.txt", b"x")])).await;
        let out = invoke(&plan::Plan, &e, json!({"content_id": id, "name": "a.zip", "model": fits})).await.unwrap();
        assert_eq!(out.result["path"], "unsupported");
        assert_eq!(out.result["kind"], "archive");

        let context = profile_json(&[], json!({"max_context_tokens": 100_000}));
        let (_, id) = e.io.add_file("notes.md", "# 标题\nsome notes\n".as_bytes()).await;
        let out = invoke(&plan::Plan, &e, json!({"content_id": id, "name": "notes.md", "model": context})).await.unwrap();
        assert_eq!(out.result["path"], "original");
        assert_eq!(out.result["mime"], "text/markdown");

        // A media container needs ffprobe.
        let (_, id) = e.io.add_file("a.wav", b"RIFF\0\0\0\0WAVEfmt \0\0\0\0").await;
        let err = invoke(&plan::Plan, &e, json!({"content_id": id, "name": "a.wav", "model": context})).await.unwrap_err();
        assert_eq!(err.code, error_codes::TOOLS_MISSING);
        let err = invoke(&plan::Plan, &e, json!({"content_id": id, "name": "a.wav", "model": "nope"})).await.unwrap_err();
        assert_eq!(err.code, error_codes::INVALID_PARAMS);
    }

    #[test]
    fn transcript_lines_are_timed_on_the_recording() {
        assert_eq!(audio::timestamp(0), "00:00");
        assert_eq!(audio::timestamp(61_999), "01:01");
        assert_eq!(audio::timestamp(3_599_000), "59:59");
        assert_eq!(audio::timestamp(3_723_000), "1:02:03");
        let timed = json!({"text": "ignored", "segments": [
            {"id": "0", "start_seconds": 0.5, "end_seconds": 2.0, "text": " hello\n world "},
            {"id": "1", "start_seconds": 2.0, "end_seconds": 99.0, "text": "past the end"},
            {"id": "2", "start_seconds": 3.0, "end_seconds": 4.0, "text": "  "}
        ]});
        let phrases = audio::segment_phrases(&timed, 60_000, 90_000);
        assert_eq!(phrases, vec![
            Phrase { start_ms: 60_500, end_ms: 62_000, text: "hello world".into() },
            Phrase { start_ms: 62_000, end_ms: 90_000, text: "past the end".into() },
        ]);
        assert_eq!(audio::segment_line(&phrases[0]), "[01:00] hello world");
        let plain = audio::segment_phrases(&json!({"text": "whole segment"}), 3_600_000, 3_660_000);
        assert_eq!(audio::transcript_line(plain[0].start_ms, plain[0].end_ms, &plain[0].text), "[1:00:00-1:01:00] whole segment");
        assert!(audio::segment_phrases(&json!({"text": ""}), 0, 1000).is_empty());

        let split = json!({"segments": [
            {"index": 1, "start_ms": 0, "end_ms": 60000, "audio_obj_id": "cyfile:s1"},
            {"index": 2, "start_ms": 60000, "end_ms": 75000, "audio_obj_id": "cyfile:s2"}
        ]});
        let texts = audio::segment_texts(&split, &[json!({"text": "first"}), json!({"status": "succeeded"})]).unwrap();
        assert_eq!(audio::transcript_text(&texts), "[00:00-01:00] first\n[01:00-01:15] (no speech recognized)\n");
        assert!(audio::segment_texts(&split, &[json!({})]).is_err(), "one result a segment");
        assert_eq!(audio::parse_segment_list("seg-0000.mp3,0.000000,60.000000\nseg-0001.mp3,60.000000,75.512000\n"), vec![
            ("seg-0000.mp3".to_string(), 0, 60_000),
            ("seg-0001.mp3".to_string(), 60_000, 75_512),
        ]);
    }

    fn split_of(n: u64) -> Value {
        let segments: Vec<Value> = (0..n)
            .map(|i| json!({"index": i + 1, "start_ms": i * 60_000, "end_ms": (i + 1) * 60_000, "audio_obj_id": format!("cyfile:s{i}")}))
            .collect();
        json!({"status": "ok", "duration_ms": n * 60_000, "segments": segments, "asr_items": []})
    }

    #[tokio::test]
    async fn transcript_is_a_file_when_it_fits_and_a_folder_when_not() {
        let e = env();
        let asr: Vec<Value> = (0..3).map(|i| json!({"status": "succeeded", "text": format!("sentence number {i} of the talk")})).collect();
        let big = profile_json(&[], json!({"max_context_tokens": 100_000}));
        let out = invoke(&audio::Transcript, &e, json!({"family": "audio", "split": split_of(3), "asr": asr, "model": big, "reason": "audio: no ears"})).await.unwrap();
        audio::transcript_function_object().validate_result(&out.result).unwrap();
        assert_eq!(out.result["path"], "file");
        assert_eq!(out.result["status"], "ok");
        assert!(out.result["reason"].as_str().unwrap().starts_with("audio: no ears; the transcript"));
        let text = String::from_utf8(e.io.artifact_bytes(out.result["transcript_obj_id"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(text.lines().next(), Some("[00:00-01:00] sentence number 0 of the talk"));
        assert_eq!(text.lines().count(), 3);
        let segment = &out.result["segments"][2];
        assert_eq!(segment["status"], "ok");
        let seg_text = String::from_utf8(e.io.artifact_bytes(segment["text_obj_id"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(seg_text, "[02:00] sentence number 2 of the talk\n");
        assert!(out.artifact_refs.contains(&"cyfile:s2".to_string()));

        let tiny = profile_json(&[], json!({"max_context_tokens": 20}));
        let out = invoke(&audio::Transcript, &e, json!({"family": "audio", "split": split_of(3), "asr": asr, "model": tiny, "reason": "r"})).await.unwrap();
        assert_eq!(out.result["path"], "folder");
        assert!(out.result["reason"].as_str().unwrap().contains("context"));
        let out = invoke(&audio::Transcript, &e, json!({"family": "video", "split": split_of(3), "asr": asr, "model": tiny, "reason": "r"})).await.unwrap();
        assert_eq!(out.result["path"], "video");

        // Nothing heard anywhere is still a transcript: it says so.
        let silent: Vec<Value> = (0..2).map(|_| json!({"status": "succeeded"})).collect();
        let out = invoke(&audio::Transcript, &e, json!({"family": "audio", "split": split_of(2), "asr": silent, "model": big, "reason": "r"})).await.unwrap();
        assert_eq!(out.result["status"], "no_text");
        assert_eq!(out.result["segments"][0]["status"], "no_text");
        assert!(out.result["segments"][0].get("text_obj_id").is_none());

        let absent = json!({"status": "absent", "duration_ms": 30000, "segments": [], "asr_items": []});
        let err = invoke(&audio::Transcript, &e, json!({"family": "audio", "split": absent, "asr": [], "model": big, "reason": "r"})).await.unwrap_err();
        assert_eq!(err.code, UNSUPPORTED_MEDIA);
        let out = invoke(&audio::Transcript, &e, json!({"family": "video", "split": absent, "asr": [], "model": big, "reason": "r"})).await.unwrap();
        assert_eq!(out.result["status"], "absent");
        let text = String::from_utf8(e.io.artifact_bytes(out.result["transcript_obj_id"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(text, "[00:00-00:30] (no audio track)\n");
    }

    async fn manifest_of(e: &Env, out: &NativeOutcome) -> MediaManifest {
        let id = out.result["manifest_obj_id"].as_str().unwrap();
        serde_json::from_value(e.io.get_object(id).await.unwrap().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn catalog_lays_out_recordings_and_videos_by_segment() {
        let e = env();
        let transcript = json!({"status": "ok", "duration_ms": 75000, "segments": [
            {"index": 1, "start_ms": 0, "end_ms": 60000, "status": "ok", "text_obj_id": "cyfile:t1", "audio_obj_id": "cyfile:s1"},
            {"index": 2, "start_ms": 60000, "end_ms": 75000, "status": "no_text", "audio_obj_id": "cyfile:s2"}
        ]});
        let out = invoke(&catalog::BuildCatalog, &e, json!({
            "family": "audio", "source_content_id": "mix:a", "derived_content_id": null, "probe": {"duration_ms": 75000}, "transcript": transcript
        })).await.unwrap();
        assert_eq!(out.result["complete"], true);
        let manifest = manifest_of(&e, &out).await;
        assert_eq!(manifest.family, "audio");
        assert_eq!(manifest.range.total, Some(75000));
        assert_eq!(manifest.entries.len(), 2);
        assert!(manifest.entries.iter().all(|e| e.kind == MediaEntryKind::Segment));
        assert_eq!(manifest.entries[0].location.index, Some(1));
        assert_eq!(manifest.entries[0].location.end_ms, Some(60000));
        assert_eq!(manifest.entries[1].status, MediaEntryStatus::NoText);
        assert_eq!(manifest.entries[1].audio_obj_id.as_deref(), Some("cyfile:s2"));
        assert!(out.artifact_refs.contains(&"cyfile:t1".to_string()));

        let frames = json!({"duration_ms": 75000, "frames": [
            {"index": 0, "time_ms": 7500, "segment": 1, "image_obj_id": "cyfile:f0", "status": "ok"},
            {"index": 1, "time_ms": 67500, "segment": 2, "image_obj_id": "cyfile:f1", "status": "ok"}
        ]});
        let out = invoke(&catalog::BuildCatalog, &e, json!({
            "family": "video", "source_content_id": "mix:v", "derived_content_id": null, "probe": {}, "frames": frames, "transcript": transcript
        })).await.unwrap();
        let manifest = manifest_of(&e, &out).await;
        assert_eq!(manifest.entries.iter().filter(|e| e.kind == MediaEntryKind::Frame).count(), 2);
        assert_eq!(manifest.entries.iter().filter(|e| e.kind == MediaEntryKind::Segment).count(), 2);
        assert_eq!(manifest.range.requested, vec![7500, 67500]);
        assert!(manifest.complete);

        let silent = json!({"status": "absent", "duration_ms": 30000, "segments": []});
        let out = invoke(&catalog::BuildCatalog, &e, json!({
            "family": "video", "source_content_id": "mix:v", "derived_content_id": null, "probe": {}, "frames": {"duration_ms": 30000, "frames": []}, "transcript": silent
        })).await.unwrap();
        let manifest = manifest_of(&e, &out).await;
        assert_eq!(manifest.entries.len(), 1);
        assert_eq!(manifest.entries[0].status, MediaEntryStatus::Absent);
        assert_eq!(manifest.entries[0].location.end_ms, Some(30000));
    }

    #[test]
    fn segmented_frames_sample_every_segment() {
        assert_eq!(video::segmented_timestamps(120_000, 60_000, 2), vec![(1, 15_000), (1, 45_000), (2, 75_000), (2, 105_000)]);
        // A short last segment is sampled within its own length.
        assert_eq!(video::segmented_timestamps(70_000, 60_000, 1), vec![(1, 30_000), (2, 65_000)]);
        // An hour at the defaults is one step of 240 frames.
        assert_eq!(video::segmented_timestamps(3_600_000, 60_000, 4).len(), 240);
        assert!(video::segmented_timestamps(0, 60_000, 4).is_empty());
        assert!(ExecutionLimits::default().max_frames >= 960, "four hours at the defaults");
    }

    #[tokio::test]
    async fn result_shapes_files_and_folders_and_refuse_fails_with_the_reason() {
        let e = env();
        let out = invoke(&result::UnderstandResult, &e, json!({"output": {
            "kind": "file", "obj_id": "cyfile:x", "mime": "image/jpeg", "name": "photo.heic", "reason": ["a", "", "b"],
            "preprocess": {"actions": ["converted"]}
        }})).await.unwrap();
        result::result_function_object().validate_result(&out.result).unwrap();
        assert_eq!(out.result, json!({"kind": "file", "obj_id": "cyfile:x", "mime": "image/jpeg", "name": "photo.jpg",
            "reason": "a; b", "transcript": false, "preprocess": {"actions": ["converted"]}}));
        let out = invoke(&result::UnderstandResult, &e, json!({"output": {"kind": "folder", "manifest_obj_id": "mmanifest:m", "reason": "r", "obj_id": "x"}})).await.unwrap();
        assert_eq!(out.result, json!({"kind": "folder", "manifest_obj_id": "mmanifest:m", "reason": "r"}));
        for bad in [json!({"kind": "file", "reason": "r"}), json!({"kind": "folder", "reason": "r"}), json!({"kind": "file", "obj_id": "x", "mime": "m"})] {
            assert!(invoke(&result::UnderstandResult, &e, json!({"output": bad})).await.is_err());
        }
        assert_eq!(result::name_for_mime("talk.m4a", "text/plain"), "talk.txt");
        assert_eq!(result::name_for_mime("a.JPEG", "image/jpeg"), "a.JPEG");
        assert_eq!(result::name_for_mime("report.docx", "application/pdf"), "report.pdf");
        assert_eq!(result::name_for_mime("clip", "video/x-matroska"), "clip");
        let err = invoke(&result::Refuse, &e, json!({"reason": "archives are not read"})).await.unwrap_err();
        assert_eq!(err.code, UNSUPPORTED_MEDIA);
        assert_eq!(err.message, "archives are not read");
        assert!(!result::refuse_function_object().is_pure);
    }

    async fn make_audio(e: &Env, seconds: u32, file: &str, codec: &[&str]) -> Option<String> {
        let ffmpeg = e.ctx.env.tool(tools::FFMPEG)?.path.clone();
        let path = e.ctx.temp_dir.join(file);
        let mut args = vec!["-v".to_string(), "error".to_string(), "-y".to_string(), "-f".to_string(), "lavfi".to_string(), "-i".to_string(),
            format!("sine=frequency=440:duration={seconds}")];
        args.extend(codec.iter().map(|s| s.to_string()));
        args.push(path.to_string_lossy().into_owned());
        let out = e.ctx.run_tool(&ffmpeg, &args, 64 * 1024).await.unwrap();
        if !out.success {
            eprintln!("skipped: ffmpeg cannot generate the fixture: {}", out.stderr_tail);
            return None;
        }
        let bytes = tokio::fs::read(&path).await.unwrap();
        Some(e.io.add_file(file, &bytes).await.1)
    }

    #[tokio::test]
    #[ignore]
    async fn ffmpeg_splits_transcodes_plans_and_samples_by_segment() {
        let Some(e) = real_env() else { return };
        if !has(&e, &[tools::FFPROBE, tools::FFMPEG]) {
            return;
        }
        let Some(webm) = make_audio(&e, 12, "voice.webm", &["-c:a", "libopus", "-f", "webm"]).await
            .or(make_audio(&e, 12, "voice.ogg", &["-c:a", "libvorbis", "-f", "ogg"]).await) else { return };
        let no_ears = json!({"exact_model": "m@p", "limits": {"max_context_tokens": 10000}});
        let planned = invoke(&plan::Plan, &e, json!({"content_id": webm, "name": "voice.webm", "model": no_ears})).await.unwrap();
        assert_eq!(planned.result["kind"], "audio", "{}", planned.result);
        assert_eq!(planned.result["path"], "transcribe");
        assert!(planned.result["facts"]["duration_ms"].as_u64().unwrap() >= 11_000);
        let picky = json!({"exact_model": "m@p", "capabilities": ["audio_understand"], "limits": {"audio.max_input_bytes": 5_000_000},
                           "mime_types": {"audio": ["audio/wav"]}});
        let planned = invoke(&plan::Plan, &e, json!({"content_id": webm, "name": "voice.webm", "model": picky})).await.unwrap();
        assert_eq!(planned.result["path"], "transcode", "{}", planned.result);
        assert_eq!(planned.result["transcode"]["format"], "wav");

        let split = invoke(&audio::SplitAudio, &e, json!({"content_id": webm, "segment_ms": 5000, "max_duration_ms": 60000})).await.unwrap();
        audio::split_audio_function_object().validate_result(&split.result).unwrap();
        let segments = split.result["segments"].as_array().unwrap();
        assert_eq!(segments.len(), 3, "{}", split.result);
        assert_eq!(segments[0]["start_ms"], 0);
        assert!((segments[1]["start_ms"].as_u64().unwrap() as i64 - 5000).abs() < 100);
        assert!(segments[2]["end_ms"].as_u64().unwrap() >= 11_900);
        let first = e.io.artifact_bytes(segments[0]["audio_obj_id"].as_str().unwrap()).unwrap();
        assert!(first.len() > 1000);
        assert_eq!(split.result["asr_items"][1]["audio"]["obj_id"], segments[1]["audio_obj_id"]);
        // Deterministic: a second split gives the same objects.
        let again = invoke(&audio::SplitAudio, &e, json!({"content_id": webm, "segment_ms": 5000, "max_duration_ms": 60000})).await.unwrap();
        assert_eq!(again.result["segments"], split.result["segments"]);
        let err = invoke(&audio::SplitAudio, &e, json!({"content_id": webm, "segment_ms": 5000, "max_duration_ms": 5000})).await.unwrap_err();
        assert_eq!(err.code, error_codes::RESOURCE_LIMIT);

        let wav = invoke(&audio::TranscodeAudio, &e, json!({"content_id": webm, "format": "wav", "max_duration_ms": 60000})).await.unwrap();
        audio::transcode_audio_function_object().validate_result(&wav.result).unwrap();
        assert_eq!(wav.result["mime"], "audio/wav");
        let bytes = e.io.artifact_bytes(wav.result["audio_obj_id"].as_str().unwrap()).unwrap();
        assert!(bytes.starts_with(b"RIFF"));
        for format in ["mp3", "m4a", "flac"] {
            let out = invoke(&audio::TranscodeAudio, &e, json!({"content_id": webm, "format": format, "max_duration_ms": 60000})).await.unwrap();
            assert!(out.result["bytes"].as_u64().unwrap() > 1000, "{format}");
        }

        let Some(clip) = make_video(&e, true).await else { return };
        let watches = json!({"exact_model": "m@p", "capabilities": ["video_understand"], "limits": {"video.max_input_bytes": 1000}});
        let planned = invoke(&plan::Plan, &e, json!({"content_id": clip, "name": "clip.mp4", "model": watches})).await.unwrap();
        assert_eq!(planned.result["kind"], "video");
        assert_eq!(planned.result["path"], "video_folder");
        assert_eq!(planned.result["facts"]["has_audio"], true);
        let frames = invoke(&video::ExtractFrames, &e, json!({"content_id": clip, "strategy": "segmented", "max_frames": 1024,
            "frame_max_edge": 32, "max_duration_ms": 60000, "segment_ms": 1000, "frames_per_segment": 2})).await.unwrap();
        video::extract_frames_function_object().validate_result(&frames.result).unwrap();
        let list = frames.result["frames"].as_array().unwrap();
        assert_eq!(list.len(), 4);
        assert_eq!(list[2]["segment"], 2);
        assert!(list.iter().all(|f| f["status"] == "ok"));
        let err = invoke(&video::ExtractFrames, &e, json!({"content_id": clip, "strategy": "segmented", "max_frames": 3,
            "frame_max_edge": 32, "max_duration_ms": 60000, "segment_ms": 1000, "frames_per_segment": 2})).await.unwrap_err();
        assert_eq!(err.code, error_codes::RESOURCE_LIMIT);
        let split = invoke(&audio::SplitAudio, &e, json!({"content_id": clip, "segment_ms": 60000, "max_duration_ms": 60000})).await.unwrap();
        assert_eq!(split.result["segments"].as_array().unwrap().len(), 1);
    }
}
