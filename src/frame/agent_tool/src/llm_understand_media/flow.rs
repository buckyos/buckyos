//! The kernel (notepads/llm-understand-media-upgrade-todo.md §0):
//!
//! ```text
//! model = route(input is an image ? llm.vision : llm.media)
//! if fits(input, model) and not always_workflow:   one inference
//! product = workflow(input, what the model takes)
//! file:                                             one inference
//! folder that fits the model whole:                 one inference
//! folder:                                           AgentLoop
//! ```
//!
//! Whether an input fits is `buckyos_api::media_fit`, on what a cheap probe
//! knows; the workflow judges again on the exact probe and hands back the
//! original when it fits after all.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use buckyos_api::media_fit::{self, FolderWeight, MediaFacts, MediaKind, ModelMediaProfile};
use buckyos_api::{
    get_buckyos_api_runtime, AiContent, AiMessage, ApiType, MediaEntryStatus, MediaManifest, ModelRequirement,
    ResourceRef, RouteResolveRequest,
};
use llm_context::LlmClient;
use ndn_lib::ObjId;
use serde::Serialize;
use serde_json::{json, Value};

use super::catalog::{self, CatalogFile, CatalogSource, CatalogTarget, FolderTexts};
use super::pipeline::{
    self, choose_text, format_clock, format_ranges, format_time, image_dimensions, normalize_text, object_head, page_file_name,
    progress, read_manifest, read_object_bytes, run_pipeline, window_done_line, PageText, PipelineOutcome,
    PipelineRequest, PipelineTrace, TextSource, WindowWatch, CATALOG_WINDOW_PAGES, MAX_DOCUMENT_PAGES,
    OCR_LANG_AUTO,
};
use super::{
    build_error_result, default_model_alias, named_media_mime, AgentToolResult, Analysis, MediaPayload, ResolvedMedia,
    RunOpts, CLI_EXIT_ERROR, CLI_EXIT_USAGE, PROBE_HEAD_BYTES, TEXT_READ_CONCURRENCY,
};

/// `1` inside a folder reading: calls take files of the folder and never
/// start another reading (§3.4, depth 2).
pub const DEPTH_ENV: &str = "LLM_UNDERSTAND_MEDIA_DEPTH";
/// The folder being read.
pub const FOLDER_ENV: &str = "LLM_UNDERSTAND_MEDIA_FOLDER";
/// A file counting the calls of one folder reading, a byte a call.
pub const CALLS_ENV: &str = "LLM_UNDERSTAND_MEDIA_CALLS";
/// Calls one folder reading may make.
pub const MAX_NESTED_CALLS: u64 = 24;

/// Where this call sits: a call of an Agent, or a call inside a folder reading.
#[derive(Clone, Debug, Default)]
pub struct Depth {
    pub folder: Option<PathBuf>,
    pub calls: Option<PathBuf>,
}

impl Depth {
    pub fn from_env() -> Self {
        let nested = std::env::var(DEPTH_ENV).map(|v| v.trim() == "1").unwrap_or(false);
        if !nested {
            return Self::default();
        }
        let path = |key: &str| std::env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).map(PathBuf::from);
        Self { folder: path(FOLDER_ENV).or_else(|| Some(PathBuf::from("/"))), calls: path(CALLS_ENV) }
    }

    pub fn nested(&self) -> bool {
        self.folder.is_some()
    }

    /// Counts this call against the reading's calls.
    pub fn take_call(&self) -> Result<(), String> {
        let Some(path) = &self.calls else { return Ok(()) };
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("count the call in {}: {e}", path.display()))?;
        let _ = file.write_all(b".");
        let used = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if used > MAX_NESTED_CALLS {
            return Err(format!(
                "this folder reading has used its {MAX_NESTED_CALLS} calls of llm_understand_media; give the report from what you have seen, and say what you did not look at"
            ));
        }
        Ok(())
    }

    /// Inside a reading, only files of the folder.
    pub fn admits(&self, path: &Path) -> Result<(), String> {
        let Some(folder) = &self.folder else { return Ok(()) };
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if canon(path).starts_with(canon(folder)) {
            Ok(())
        } else {
            Err(format!(
                "inside the reading of {} only its own files can be looked at (pages, frames, segments); `{}` is not one",
                folder.display(),
                path.display()
            ))
        }
    }
}

/// The model a call reads with, as `route.resolve` gave it.
#[derive(Clone, Debug)]
pub struct Model {
    pub alias: String,
    pub profile: ModelMediaProfile,
    /// Why the route is unknown, when it is.
    pub unknown: Option<String>,
}

impl Model {
    /// What the run asks for: the resolved model, so that the model the
    /// judgment was made on is the one that reads.
    pub fn target(&self) -> &str {
        if self.profile.exact_model.is_empty() {
            &self.alias
        } else {
            &self.profile.exact_model
        }
    }

    pub fn label(&self) -> String {
        if self.profile.exact_model.is_empty() {
            format!("{} (route unknown)", self.alias)
        } else {
            format!("{} via {}", self.profile.exact_model, self.alias)
        }
    }
}

/// `tool_call`: the model will be given tools (a folder reading).
pub async fn route(alias: &str, tool_call: bool) -> Model {
    let resolved = async {
        let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        let client = runtime.get_aicc_client().await.map_err(|e| e.to_string())?;
        if alias.contains('@') {
            // An exact model: route.resolve takes only logical paths, AICC's model list describes it.
            let listed = client.list_models().await.map_err(|e| e.to_string())?;
            return listed_profile(&listed, alias).ok_or_else(|| format!("AICC lists no model {alias}"));
        }
        let mut request = RouteResolveRequest::new(ApiType::Llm, alias);
        request.requirements = ModelRequirement { tool_call, ..Default::default() };
        let route = client.route_resolve(request).await.map_err(|e| e.to_string())?;
        Ok(ModelMediaProfile::from_route(&route))
    }
    .await;
    match resolved {
        Ok(profile) => Model { alias: alias.to_string(), profile, unknown: None },
        Err(err) => {
            log::warn!("llm_understand_media: route of {alias} unknown: {err}");
            Model { alias: alias.to_string(), profile: ModelMediaProfile::default(), unknown: Some(err) }
        }
    }
}

/// The profile of an exact model from a `models.list` answer: its
/// `capabilities` hold the features (`true`), the limits (numbers) and the
/// MIME types (`<family>.mime_types`) that `route.resolve` gives a route.
fn listed_profile(listed: &Value, exact_model: &str) -> Option<ModelMediaProfile> {
    let entry = listed.get("models")?.as_array()?.iter().find(|m| m.get("exact_model").and_then(Value::as_str) == Some(exact_model))?;
    let mut profile = ModelMediaProfile { exact_model: exact_model.to_string(), ..Default::default() };
    for (key, value) in entry.get("capabilities").and_then(Value::as_object).into_iter().flatten() {
        match value {
            Value::Bool(true) => {
                profile.capabilities.insert(key.clone());
            }
            Value::Number(n) => {
                if let Some(n) = n.as_u64() {
                    profile.limits.insert(key.clone(), n);
                }
            }
            Value::Array(items) => {
                if let Some(family) = key.strip_suffix(".mime_types") {
                    let types = items.iter().filter_map(Value::as_str).map(str::to_string).collect();
                    profile.mime_types.insert(family.to_string(), types);
                }
            }
            _ => {}
        }
    }
    Some(profile)
}

/// `details.media_decision`.
#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    /// `direct` | `file` | `folder` | `folder_loop` | `pages` | `failed`.
    pub kind: &'static str,
    /// Why the input could not go directly, when it could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_direct: Option<String>,
    pub reason: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obj_id: Option<String>,
    pub mime: String,
}

/// What the media becomes before the model sees it.
pub struct Prepared {
    pub content: Vec<AiContent>,
    pub decision: Decision,
    pub trace: Option<PipelineTrace>,
    pub preprocess: Option<Value>,
    pub folder: Option<PathBuf>,
    /// Lines appended to the result for the calling Agent.
    pub notes: Vec<String>,
    /// For the progress line.
    pub reading: String,
}

/// What the workflow hands back (§3.2).
#[derive(Clone, Debug, PartialEq)]
pub enum Product {
    File {
        obj_id: String,
        mime: String,
        name: Option<String>,
        reason: String,
        /// Speech recognition of a recording.
        transcript: bool,
        preprocess: Option<Value>,
    },
    Folder {
        manifest_obj_id: String,
        reason: String,
    },
}

/// The product of a run: the one completed `result*` step.
pub fn product_of(output: &BTreeMap<String, Value>) -> Result<Product, String> {
    let results: Vec<&Value> = output
        .iter()
        .filter(|(node, value)| node.starts_with("result") && !value.is_null())
        .map(|(_, value)| value)
        .collect();
    let [value] = results.as_slice() else {
        return Err(format!(
            "the workflow must end in exactly one `result*` step with an output, it ended in {} (steps with output: {})",
            results.len(),
            output.keys().cloned().collect::<Vec<_>>().join(", ")
        ));
    };
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).filter(|v| !v.is_empty());
    let reason = text("reason").unwrap_or_default();
    match value.get("kind").and_then(Value::as_str) {
        Some("file") => Ok(Product::File {
            obj_id: text("obj_id").ok_or("a file result has no obj_id")?,
            mime: text("mime").ok_or("a file result has no mime")?,
            name: text("name"),
            reason,
            transcript: value.get("transcript").and_then(Value::as_bool).unwrap_or(false),
            preprocess: value.get("preprocess").filter(|v| !v.is_null()).cloned(),
        }),
        Some("folder") => Ok(Product::Folder { manifest_obj_id: text("manifest_obj_id").ok_or("a folder result has no manifest_obj_id")?, reason }),
        other => Err(format!("the workflow result is neither a file nor a folder: kind {other:?}")),
    }
}

/// What a cheap probe knows about the input.
pub fn facts_of(media: &ResolvedMedia) -> MediaFacts {
    let mut facts = MediaFacts::new(&media.mime, media.size);
    if facts.kind == MediaKind::Image {
        if let Some((w, h)) = image_dimensions(&media.head) {
            facts.width = Some(u64::from(w));
            facts.height = Some(u64::from(h));
        }
    }
    facts
}

/// The input as it is, for a model that takes it.
pub async fn direct_content(media: &ResolvedMedia, facts: &MediaFacts) -> Result<Vec<AiContent>, String> {
    if facts.kind == MediaKind::Text {
        let bytes = media.full_bytes().await?;
        return Ok(vec![AiContent::text(format!(
            "Text media input ({}{}):\n{}",
            media.mime,
            media.name.as_deref().map(|n| format!(", \u{ab}{n}\u{bb}")).unwrap_or_default(),
            String::from_utf8_lossy(&bytes)
        ))]);
    }
    let source = media.model_source().await?;
    Ok(vec![match facts.kind {
        MediaKind::Image => AiContent::image(source),
        _ => AiContent::Document { source, title: media.name.clone().or_else(|| Some("media input".to_string())) },
    }])
}

pub fn named_object(id: &str) -> Result<ResourceRef, String> {
    Ok(ResourceRef::NamedObject { obj_id: ObjId::new(id).map_err(|e| format!("invalid artifact id `{id}`: {e}"))? })
}

/// The model input of a file the workflow made.
pub async fn file_content(obj_id: &str, mime: &str, name: Option<&str>, transcript: bool) -> Result<Vec<AiContent>, String> {
    let kind = MediaKind::of_mime(mime);
    if kind == MediaKind::Image {
        return Ok(vec![AiContent::image(named_object(obj_id)?)]);
    }
    if kind == MediaKind::Text {
        let text = String::from_utf8_lossy(&read_object_bytes(obj_id).await?).into_owned();
        let head = if transcript {
            "Speech recognition transcript of the recording. You are not given the recording itself: this text covers intelligible speech only, its words may be misheard, and it says nothing of tone, music or other sounds.".to_string()
        } else {
            format!("Text ({mime}{}):", name.map(|n| format!(", \u{ab}{n}\u{bb}")).unwrap_or_default())
        };
        return Ok(vec![AiContent::text(format!("{head}\n\n{}", text.trim()))]);
    }
    Ok(vec![AiContent::Document { source: named_object(obj_id)?, title: name.map(str::to_string).or_else(|| Some("media input".to_string())) }])
}

/// The note for the calling Agent when a recording was only transcribed (U12).
pub fn transcript_note(model: &Model, not_direct: &str) -> String {
    format!(
        "Note: the model did not hear the recording ({}: {not_direct}); this answer comes from speech recognition text only. \
         If it still does not make sense, ask the user to say it again or to type it; running this again will not hear more.",
        model.label()
    )
}

/// Trigger input of the entry definition (§3.2, U5).
pub fn workflow_input(obj_id: &str, model: &Model, page_range: &[u32], ocr_lang: &str) -> Value {
    json!({
        "obj_id": obj_id,
        "model": model.profile,
        "page_range": page_range,
        "max_pages": CATALOG_WINDOW_PAGES,
        "ocr_lang": ocr_lang,
    })
}

pub struct WorkflowFailure {
    pub message: String,
    pub trace: Option<PipelineTrace>,
    /// The definition refused the input (`unsupported_media`): no model call.
    pub refused: bool,
}

/// One run of the entry definition.
pub async fn drive(
    workflow: &str,
    obj_id: &str,
    input: Value,
    session_id: Option<&str>,
    watch: Option<WindowWatch>,
) -> Result<(Product, PipelineTrace), WorkflowFailure> {
    let (output, trace) = run_workflow(workflow, obj_id, input, session_id, watch).await?;
    match product_of(&output) {
        Ok(product) => Ok((product, trace)),
        Err(message) => Err(WorkflowFailure { message: format!("workflow {workflow} (run {}): {message}", trace.run_id), trace: Some(trace), refused: false }),
    }
}

/// One run of a system definition: what its steps gave, or what to tell the caller.
pub async fn run_workflow(
    workflow: &str,
    obj_id: &str,
    input: Value,
    session_id: Option<&str>,
    watch: Option<WindowWatch>,
) -> Result<(BTreeMap<String, Value>, PipelineTrace), WorkflowFailure> {
    let mut request = PipelineRequest::new(workflow, obj_id, input);
    request.session_id = session_id.map(str::to_string);
    request.watch = watch;
    match run_pipeline(request).await {
        Ok(PipelineOutcome::Completed { output, trace }) => Ok((output, trace)),
        Ok(PipelineOutcome::Failed { error, trace }) => {
            let refused = error.code == pipeline::REFUSED_CODE;
            let deployment = matches!(error.code.as_str(), "tools_missing" | "environment_changed" | "function_not_found" | "interrupted");
            let message = if refused {
                error.message.clone()
            } else {
                format!(
                    "media workflow {} (run {}) failed{}: {}: {}{}",
                    trace.workflow_id,
                    trace.run_id,
                    if deployment { " (deployment / kernel diagnosis)" } else { "" },
                    error.code,
                    error.message,
                    if error.details.is_null() { String::new() } else { format!(" details={}", error.details) }
                )
            };
            Err(WorkflowFailure { message, trace: Some(trace), refused })
        }
        Err(message) => Err(WorkflowFailure { message, trace: None, refused: false }),
    }
}

/// The text each page is read by (text layer or OCR, normalized).
pub async fn read_page_texts(manifest: &MediaManifest) -> BTreeMap<u64, PageText> {
    let ids: Vec<(u64, String, TextSource)> = manifest
        .entries
        .iter()
        .filter_map(|e| {
            let (id, source) = choose_text(e)?;
            Some((u64::from(e.location.page?), id, source))
        })
        .collect();
    let mut texts = BTreeMap::new();
    for batch in ids.chunks(TEXT_READ_CONCURRENCY) {
        let mut reads = tokio::task::JoinSet::new();
        for (page, id, source) in batch.iter().cloned() {
            reads.spawn(async move { (page, source, read_object_bytes(&id).await) });
        }
        while let Some(read) = reads.join_next().await {
            match read {
                Ok((page, source, Ok(bytes))) => {
                    let text = normalize_text(&String::from_utf8_lossy(&bytes));
                    if !text.is_empty() {
                        texts.insert(page, PageText { text, source });
                    }
                }
                Ok((page, _, Err(err))) => log::warn!("llm_understand_media: read page {page} text failed: {err}"),
                Err(err) => log::warn!("llm_understand_media: page text read aborted: {err}"),
            }
        }
    }
    texts
}

/// The speech of each segment of a timeline.
pub async fn read_segment_texts(manifest: &MediaManifest) -> BTreeMap<u32, String> {
    let mut texts = BTreeMap::new();
    for entry in catalog::segment_entries(manifest) {
        let (Some(index), Some(id)) = (entry.location.index, entry.text_obj_id.as_ref()) else { continue };
        match read_object_bytes(id).await {
            Ok(bytes) => {
                texts.insert(index, String::from_utf8_lossy(&bytes).into_owned());
            }
            Err(err) => log::warn!("llm_understand_media: read segment {index} text failed: {err}"),
        }
    }
    texts
}

pub async fn read_texts(manifest: &MediaManifest) -> FolderTexts {
    if catalog::is_timeline(manifest) {
        FolderTexts { pages: BTreeMap::new(), segments: read_segment_texts(manifest).await }
    } else {
        FolderTexts { pages: read_page_texts(manifest).await, segments: BTreeMap::new() }
    }
}

fn window_label(window: &[u32]) -> String {
    format!("pages {}-{}", window.first().copied().unwrap_or(0), window.last().copied().unwrap_or(0))
}

/// The later page windows of a document of `total` pages, after the first
/// `CATALOG_WINDOW_PAGES`.
pub fn later_windows(total: u64) -> Vec<Vec<u32>> {
    let last = total.min(u64::from(MAX_DOCUMENT_PAGES)) as u32;
    let mut windows = Vec::new();
    let mut first = CATALOG_WINDOW_PAGES + 1;
    while first <= last {
        let end = first.saturating_add(CATALOG_WINDOW_PAGES - 1).min(last);
        windows.push((first..=end).collect());
        first = end + 1;
    }
    windows
}

/// A folder product, whole: a document longer than one run's window is
/// converted window by window (a for_each body of the DSL is one step, the
/// window is four), merged into one manifest. A later window that fails
/// leaves its pages `unprocessed`; what was built is still delivered.
pub struct Folder {
    pub manifest: MediaManifest,
    pub manifest_ids: Vec<String>,
    pub incomplete: Option<String>,
}

pub async fn collect_folder(
    workflow: &str,
    obj_id: &str,
    first_manifest: &str,
    model: &Model,
    session_id: Option<&str>,
    trace: &mut PipelineTrace,
) -> Result<Folder, String> {
    let mut manifest = read_manifest(first_manifest).await?;
    let mut manifest_ids = vec![first_manifest.to_string()];
    let mut incomplete = None;
    if catalog::is_timeline(&manifest) {
        return Ok(Folder { manifest, manifest_ids, incomplete });
    }
    let total = manifest.range.total.unwrap_or(0);
    let ocr_lang = manifest.ocr.as_ref().and_then(|o| o.lang.clone()).unwrap_or_else(|| OCR_LANG_AUTO.to_string());
    for window in later_windows(total) {
        let label = window_label(&window);
        let input = workflow_input(obj_id, model, &window, &ocr_lang);
        let watch = Some(WindowWatch { label: label.clone(), first: false, max_pages: MAX_DOCUMENT_PAGES });
        let started = std::time::Instant::now();
        let next = match drive(workflow, obj_id, input, session_id, watch).await {
            Ok((Product::Folder { manifest_obj_id, .. }, window_trace)) => {
                progress(window_done_line(&label, &window_trace, started.elapsed()));
                trace.more_runs.push(window_trace);
                read_manifest(&manifest_obj_id).await.map(|m| (manifest_obj_id, m))
            }
            Ok((Product::File { .. }, window_trace)) => {
                trace.more_runs.push(window_trace);
                Err("the window came back as a file, not a folder".to_string())
            }
            Err(failure) => {
                trace.more_runs.extend(failure.trace);
                Err(failure.message)
            }
        };
        match next {
            Ok((next_id, next)) => {
                manifest.merge_range(next);
                manifest_ids.push(next_id);
            }
            Err(err) => {
                log::warn!("llm_understand_media: page window failed: {err}");
                incomplete = Some(format!("Note: the conversion stops before page {}: {err}", window.first().copied().unwrap_or(0)));
                break;
            }
        }
    }
    Ok(Folder { manifest, manifest_ids, incomplete })
}

/// Unpacks a folder product where tools reach it.
pub async fn unpack(source: CatalogSource, folder: Folder) -> Result<(CatalogFile, FolderTexts, PathBuf), String> {
    let texts = read_texts(&folder.manifest).await;
    let file = CatalogFile { source, manifest_ids: folder.manifest_ids, manifest: folder.manifest };
    let dir = catalog::write(&catalog::catalog_root(), &file, &texts).await?;
    progress(format!("unpacked in {}", dir.display()));
    Ok((file, texts, dir))
}

/// Which part of a folder goes to the model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub pages: std::collections::BTreeSet<u64>,
    pub time: Option<(u64, u64)>,
}

impl Selection {
    pub fn whole(&self) -> bool {
        self.pages.is_empty() && self.time.is_none()
    }
}

fn add_image_weight(weight: &mut FolderWeight, path: &Path) {
    weight.images += 1;
    if let Some((w, h, bytes)) = catalog::image_file_facts(path) {
        weight.image_bytes += bytes;
        weight.max_image_bytes = weight.max_image_bytes.max(bytes);
        weight.max_long_edge = weight.max_long_edge.max(u64::from(w.max(h)));
        weight.max_pixels = weight.max_pixels.max(u64::from(w) * u64::from(h));
    }
}

/// The model input of a folder, or of the part `selection` names, and what it weighs.
pub fn folder_content(dir: &Path, file: &CatalogFile, texts: &FolderTexts, selection: &Selection) -> Result<(Vec<AiContent>, FolderWeight, String), String> {
    let manifest = &file.manifest;
    let name = file.source.name.as_deref().map(|n| format!(" \u{ab}{n}\u{bb}")).unwrap_or_default();
    let mut content = Vec::new();
    let mut weight = FolderWeight::default();
    if file.is_timeline() {
        let video = manifest.family == "video";
        let duration = manifest.range.total.map(format_clock).unwrap_or_else(|| "?".to_string());
        let (from, to) = selection.time.unwrap_or((0, u64::MAX));
        let mut speech = String::new();
        for entry in catalog::segment_entries(manifest) {
            let start = entry.location.time_ms.unwrap_or(0);
            let end = entry.location.end_ms.unwrap_or(start);
            if end <= from || start >= to {
                continue;
            }
            if let Some(text) = entry.location.index.and_then(|i| texts.segments.get(&i)) {
                speech.push_str(text.trim_end());
                speech.push('\n');
            }
        }
        let no_audio = catalog::segment_entries(manifest).iter().all(|e| e.status == MediaEntryStatus::Absent);
        let span = match selection.time {
            Some((a, b)) => format!("the stretch {}-{} of ", format_time(a), format_time(b)),
            None => String::new(),
        };
        let frames: Vec<catalog::FrameFile> = catalog::frame_files(dir, manifest).into_iter().filter(|f| f.time_ms >= from && f.time_ms < to).collect();
        content.push(AiContent::text(format!(
            "{span}{}{name} ({duration} long), converted by the media workflow: {}{}",
            if video { "a video" } else { "a recording" },
            if no_audio {
                "it has no audio track".to_string()
            } else {
                "the speech as recognized by speech recognition, one `[mm:ss-mm:ss] text` line a phrase (you are not given the sound itself: it does not tell tone, music or other sounds, and words may be misheard)".to_string()
            },
            if video { format!(", then {} frames at their times.", frames.len()) } else { ".".to_string() },
        )));
        if !no_audio {
            weight.text_bytes += speech.len() as u64;
            content.push(AiContent::text(if speech.trim().is_empty() {
                "Transcript: (no speech was recognized)".to_string()
            } else {
                format!("Transcript:\n{}", speech.trim_end())
            }));
        }
        for frame in &frames {
            add_image_weight(&mut weight, &dir.join("frames").join(&frame.name));
            content.push(AiContent::text(format!("Frame at {}:", format_time(frame.time_ms))));
            content.push(AiContent::image(named_object(&frame.obj_id)?));
        }
        let reading = match selection.time {
            Some((a, b)) => format!("{}-{} of{name}", format_time(a), format_time(b)),
            None => format!("the whole of{name} ({duration}, {} frames)", frames.len()),
        };
        return Ok((content, weight, reading));
    }
    let total = manifest.range.total.unwrap_or(0);
    let pages: Vec<u64> = manifest
        .entries
        .iter()
        .filter_map(|e| e.location.page.map(u64::from))
        .filter(|p| selection.pages.is_empty() || selection.pages.contains(p))
        .collect();
    if pages.is_empty() {
        return Err(format!(
            "the document has {total} pages; pages {} are not in it",
            format_ranges(&selection.pages.iter().copied().collect::<Vec<_>>())
        ));
    }
    let derived = manifest.derived_content_id.is_some();
    let ocr: Vec<u64> = pages.iter().copied().filter(|p| texts.pages.get(p).is_some_and(|t| t.source == TextSource::Ocr)).collect();
    content.push(AiContent::text(format!(
        "A document{name} converted page by page by the media workflow: {total} pages{}; shown here: pages {}, each with its text, then its image. Page numbers refer to {}.{}",
        if derived { " (converted to PDF first)" } else { "" },
        format_ranges(&pages),
        if derived { "the PDF it was converted to" } else { "the original document" },
        if ocr.is_empty() {
            String::new()
        } else {
            format!(" The text of pages {} was recognized from the page image (OCR) and may contain recognition errors.", format_ranges(&ocr))
        },
    )));
    for page in &pages {
        let entry = manifest.entries.iter().find(|e| e.location.page.map(u64::from) == Some(*page));
        if let Some(text) = texts.pages.get(page) {
            weight.text_bytes += text.text.len() as u64;
            content.push(AiContent::text(format!("Page {page} text:\n{}", text.text)));
        }
        if let Some(id) = entry.and_then(|e| e.image_obj_id.as_ref()) {
            add_image_weight(&mut weight, &dir.join("pages").join(page_file_name(*page, total, "png")));
            content.push(AiContent::text(format!("Page {page} image:")));
            content.push(AiContent::image(named_object(id)?));
        }
    }
    let reading = if selection.pages.is_empty() {
        format!("all {} pages of{name}", pages.len())
    } else {
        format!("pages {} of{name}", format_ranges(&pages))
    };
    Ok((content, weight, reading))
}

/// The note for the calling Agent about where a folder is.
pub fn folder_note(dir: &Path) -> String {
    format!(
        "The material is unpacked in {} (README.md says how; index.tsv lists every part). To ask about it again, pass that folder to llm_understand_media; nothing is converted again.",
        dir.display()
    )
}

/// A folder from an earlier call, or rebuilt when it is gone: the source
/// object goes through the workflow again (its steps come from the cache).
pub async fn open_folder(opts: &RunOpts, target: &CatalogTarget, depth: &Depth) -> Result<(CatalogFile, FolderTexts, PathBuf), WorkflowFailure> {
    let fail = |message: String| WorkflowFailure { message, trace: None, refused: false };
    let dir = target.dir();
    if let Some(file) = catalog::load(dir) {
        let texts = catalog::load_texts(dir, &file);
        return Ok((file, texts, dir.to_path_buf()));
    }
    if depth.nested() {
        return Err(fail(format!("the folder {} is gone", dir.display())));
    }
    progress(format!("the folder {} is gone; rebuilding it from the conversion cache", dir.display()));
    let obj_id = target.obj_id();
    let id = ObjId::new(obj_id).map_err(|e| fail(format!("`{obj_id}` is not an object id: {e}")))?;
    let head = object_head(&id, PROBE_HEAD_BYTES)
        .await
        .map_err(&fail)?
        .ok_or_else(|| fail(format!("the source object {obj_id} of this folder cannot be read any more; call llm_understand_media with the original file")))?;
    let mime = named_media_mime(&head.head, head.name.as_deref(), head.mime.clone(), None).unwrap_or_else(|| "application/octet-stream".to_string());
    let alias = opts.model.clone().unwrap_or_else(|| default_model_alias(&mime).to_string());
    let model = route(&alias, false).await;
    let workflow = pipeline::workflow_id();
    let input = workflow_input(obj_id, &model, &[], OCR_LANG_AUTO);
    let (product, mut trace) = drive(&workflow, obj_id, input, opts.session_id.as_deref(), None).await?;
    let Product::Folder { manifest_obj_id, .. } = product else {
        return Err(WorkflowFailure {
            message: format!("{} now goes to {} as it is, so there is no folder to rebuild; call llm_understand_media on the folder's source `{obj_id}`", head.name.as_deref().unwrap_or(obj_id), model.label()),
            trace: Some(trace),
            refused: false,
        });
    };
    let folder = collect_folder(&workflow, obj_id, &manifest_obj_id, &model, opts.session_id.as_deref(), &mut trace)
        .await
        .map_err(&fail)?;
    let source = CatalogSource { obj_id: obj_id.to_string(), name: head.name.clone(), mime, workflow, given_as: None };
    unpack(source, folder).await.map_err(fail)
}

/// The whole call on one resolved input (§0).
pub async fn understand(
    opts: &RunOpts,
    media: &ResolvedMedia,
    depth: &Depth,
    history: &[AiMessage],
    llm: &Arc<dyn LlmClient>,
) -> (AgentToolResult, i32) {
    let alias = opts.model.clone().unwrap_or_else(|| default_model_alias(&media.mime).to_string());
    let model = route(&alias, false).await;
    if let Some(detail) = opts.detail {
        return super::stills::look(opts, media, detail, &model, history, llm).await;
    }
    let facts = facts_of(media);
    let verdict = if pipeline::always_workflow() {
        Err(format!("every input goes through the workflow ({}=1)", pipeline::ALWAYS_WORKFLOW_ENV))
    } else if let Some(err) = &model.unknown {
        Err(format!("the route of {alias} is unknown ({err})"))
    } else {
        media_fit::direct_verdict(&facts, &model.profile)
    };
    let decision = |kind, not_direct: Option<String>, reason: String, workflow: Option<String>| Decision {
        kind,
        not_direct,
        reason,
        model: model.label(),
        workflow,
        obj_id: media.object_id(),
        mime: media.mime.clone(),
    };
    let failed = |opts: &RunOpts, decision: Decision, message: String, trace: Option<PipelineTrace>, code: i32| {
        let mut result = build_error_result(opts, message);
        super::attach_details(&mut result, &decision, trace.as_ref(), None, None);
        (result, code)
    };

    let not_direct = match verdict {
        Ok(reason) => {
            let content = match direct_content(media, &facts).await {
                // the model has the whole of it: say which part is asked about
                Ok(mut content) => {
                    if let (Some((from, to)), MediaKind::Video | MediaKind::Audio) = (opts.time, facts.kind) {
                        content.insert(0, AiContent::text(format!("The question is about {}-{} of what follows only.", format_time(from), format_time(to))));
                    }
                    content
                }
                Err(err) => return failed(opts, decision("failed", None, reason, None), err, None, CLI_EXIT_ERROR),
            };
            let prepared = Prepared {
                content,
                decision: decision("direct", None, reason, None),
                trace: None,
                preprocess: None,
                folder: None,
                notes: Vec::new(),
                reading: media.name.clone().unwrap_or_else(|| media.mime.clone()),
            };
            return infer(opts, history, llm, &model, &media.mime, &media.label(), prepared).await;
        }
        Err(why) => why,
    };

    // Not directly: the workflow makes a file or a folder of it.
    let workflow = pipeline::workflow_id();
    progress(format!("not given to {} as it is ({not_direct}); converting with {workflow}", model.label()));
    let obj_id = match media.frozen_id().await {
        Ok(id) => id.to_string(),
        Err(err) => return failed(opts, decision("failed", Some(not_direct), "storing the input for the workflow".into(), Some(workflow)), err, None, CLI_EXIT_ERROR),
    };
    let input = workflow_input(&obj_id, &model, &[], OCR_LANG_AUTO);
    let watch = Some(WindowWatch { label: window_label(&[1, CATALOG_WINDOW_PAGES]), first: true, max_pages: MAX_DOCUMENT_PAGES });
    let started = std::time::Instant::now();
    let (product, mut trace) = match drive(&workflow, &obj_id, input, opts.session_id.as_deref(), watch).await {
        Ok(done) => done,
        Err(failure) => {
            // With the route unknown the definition judged an empty profile: say so.
            let message = match (failure.refused, model.unknown.is_some()) {
                (true, true) => format!("{} (the model was not called: {not_direct})", failure.message),
                (true, false) => format!("{} (the model was not called)", failure.message),
                (false, _) => failure.message,
            };
            let mut d = decision("failed", Some(not_direct), "the workflow did not convert it".into(), Some(workflow));
            d.obj_id = Some(obj_id);
            return failed(opts, d, message, failure.trace, CLI_EXIT_ERROR);
        }
    };
    let audio = facts.kind == MediaKind::Audio;
    match product {
        Product::File { obj_id: file_id, mime, name, reason, transcript, preprocess } => {
            progress(window_done_line("the conversion", &trace, started.elapsed()));
            let mut content = match file_content(&file_id, &mime, name.as_deref().or(media.name.as_deref()), transcript).await {
                Ok(content) => content,
                Err(err) => {
                    let d = decision("failed", Some(not_direct), reason, Some(workflow));
                    return failed(opts, d, err, Some(trace), CLI_EXIT_ERROR);
                }
            };
            let mut notes = Vec::new();
            if let Some(note) = downscale_note(preprocess.as_ref()) {
                content.insert(0, AiContent::text(note.0));
                notes.push(note.1);
            }
            if transcript && audio {
                notes.push(transcript_note(&model, &not_direct));
            }
            let mut d = decision("file", Some(not_direct), reason, Some(workflow));
            d.obj_id = Some(obj_id);
            let prepared = Prepared {
                content,
                decision: d,
                trace: Some(trace),
                preprocess,
                folder: None,
                notes,
                reading: if transcript { "the transcript".to_string() } else { name.unwrap_or(mime) },
            };
            infer(opts, history, llm, &model, &media.mime, &media.label(), prepared).await
        }
        Product::Folder { manifest_obj_id, reason } => {
            progress(window_done_line("the conversion", &trace, started.elapsed()));
            let folder = match collect_folder(&workflow, &obj_id, &manifest_obj_id, &model, opts.session_id.as_deref(), &mut trace).await {
                Ok(folder) => folder,
                Err(err) => return failed(opts, decision("failed", Some(not_direct), reason, Some(workflow)), err, Some(trace), CLI_EXIT_ERROR),
            };
            let incomplete = folder.incomplete.clone();
            let given_as = match &media.payload {
                MediaPayload::File(path) if media._download.is_none() => Some(path.display().to_string()),
                _ => None,
            };
            let source = CatalogSource { obj_id: obj_id.clone(), name: media.name.clone(), mime: media.mime.clone(), workflow: workflow.clone(), given_as };
            let (file, texts, dir) = match unpack(source, folder).await {
                Ok(unpacked) => unpacked,
                Err(err) => return failed(opts, decision("failed", Some(not_direct), reason, Some(workflow)), format!("unpacking the folder failed: {err}"), Some(trace), CLI_EXIT_ERROR),
            };
            let mut d = decision("folder", Some(not_direct.clone()), reason, Some(workflow));
            d.obj_id = Some(obj_id);
            let mut notes: Vec<String> = incomplete.into_iter().collect();
            if audio {
                notes.push(transcript_note(&model, &not_direct));
            }
            read_folder(opts, history, llm, &model, depth, &file, &texts, &dir, d, Some(trace), notes).await
        }
    }
}

/// `(model text, caller note)` when the workflow made the image smaller.
pub fn downscale_note(preprocess: Option<&Value>) -> Option<(String, String)> {
    let fit = preprocess?;
    let downscaled = fit.get("actions").and_then(Value::as_array).is_some_and(|a| a.iter().any(|v| v == "downscaled"));
    if !downscaled {
        return None;
    }
    let dims = |key: &str| {
        let v = fit.get(key);
        (
            v.and_then(|v| v.get("width")).and_then(Value::as_u64).unwrap_or(0),
            v.and_then(|v| v.get("height")).and_then(Value::as_u64).unwrap_or(0),
        )
    };
    let ((ow, oh), (sw, sh)) = (dims("original"), dims("sent"));
    Some((
        format!("Image preprocessing note: this image was downscaled from {ow}x{oh} to {sw}x{sh} pixels before analysis, so very small text or fine detail may be lost and any pixel coordinates refer to the downscaled image."),
        format!("Note: analyzed a downscaled copy ({ow}x{oh} -> {sw}x{sh}); for fine detail, crop the region of interest and analyze the crop."),
    ))
}

/// A folder: the part asked for, or the whole of it when it fits the model,
/// or the AgentLoop (§3.4).
#[allow(clippy::too_many_arguments)]
pub async fn read_folder(
    opts: &RunOpts,
    history: &[AiMessage],
    llm: &Arc<dyn LlmClient>,
    model: &Model,
    depth: &Depth,
    file: &CatalogFile,
    texts: &FolderTexts,
    dir: &Path,
    mut decision: Decision,
    trace: Option<PipelineTrace>,
    mut notes: Vec<String>,
) -> (AgentToolResult, i32) {
    let selection = Selection { pages: opts.pages.clone(), time: opts.time };
    if !selection.pages.is_empty() && file.is_timeline() {
        return (build_error_result(opts, format!("{} is a timeline: give --time instead of --pages", dir.display())), CLI_EXIT_USAGE);
    }
    if selection.time.is_some() && !file.is_timeline() {
        return (build_error_result(opts, format!("{} has pages: give --pages instead of --time", dir.display())), CLI_EXIT_USAGE);
    }
    let (content, weight, reading) = match folder_content(dir, file, texts, &selection) {
        Ok(built) => built,
        Err(err) => return (build_error_result(opts, err), CLI_EXIT_USAGE),
    };
    if !depth.nested() {
        notes.push(folder_note(dir));
    }
    let verdict = media_fit::folder_verdict(&weight, &model.profile);
    match verdict {
        Ok(reason) => {
            decision.kind = if selection.whole() { decision.kind } else { "pages" };
            decision.reason = if decision.reason.is_empty() { reason } else { format!("{}; {reason}", decision.reason) };
            let prepared = Prepared { content, decision, trace, preprocess: None, folder: Some(dir.to_path_buf()), notes, reading };
            infer(opts, history, llm, model, &file.source.mime, &file.source.obj_id, prepared).await
        }
        Err(why) if depth.nested() => {
            let message = format!("{reading} is too much for one call inside a folder reading ({why}); look at its parts: single pages or frames, or a shorter stretch");
            (build_error_result(opts, message), CLI_EXIT_USAGE)
        }
        Err(why) if !selection.whole() => {
            let message = format!("{reading} does not fit {} in one call ({why}); ask for fewer pages or a shorter stretch, or for the whole folder without --pages / --time", model.label());
            (build_error_result(opts, message), CLI_EXIT_USAGE)
        }
        Err(why) => {
            decision.kind = "folder_loop";
            decision.reason = if decision.reason.is_empty() { why } else { format!("{}; {why}", decision.reason) };
            super::agent_loop::run(opts, history, llm, model, file, dir, decision, trace, notes).await
        }
    }
}

/// One inference over prepared content.
pub async fn infer(
    opts: &RunOpts,
    history: &[AiMessage],
    llm: &Arc<dyn LlmClient>,
    model: &Model,
    mime: &str,
    media_id: &str,
    prepared: Prepared,
) -> (AgentToolResult, i32) {
    progress(format!("reading {} with {}", prepared.reading, model.label()));
    let work_dir = opts.work_dir.clone().unwrap_or_else(|| super::default_work_dir(&opts.goal));
    let analysis = Analysis { opts, history, llm, model: model.target(), work_dir: &work_dir, mime, media_id };
    log::info!(
        "llm_understand_media: media decision; media_id={media_id} mime={mime} decision={} reason={} model={}",
        prepared.decision.kind,
        prepared.decision.reason,
        model.label()
    );
    let (mut result, code) = analysis.run(prepared.content).await;
    super::attach_details(&mut result, &prepared.decision, prepared.trace.as_ref(), prepared.preprocess.as_ref(), prepared.folder.as_deref());
    super::append_notes(&mut result, &prepared.notes);
    if opts.work_dir.is_none() && result.status == crate::AgentToolStatus::Success {
        let _ = std::fs::remove_dir_all(&work_dir);
    }
    (result, code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::features;

    #[test]
    fn the_product_is_the_one_result_step() {
        let out = |v: Value| BTreeMap::from([("plan".to_string(), json!({"path": "audio"})), ("result_transcript".to_string(), v)]);
        let file = product_of(&out(json!({"kind": "file", "obj_id": "cyfile:a", "mime": "text/plain", "transcript": true, "reason": "r"}))).unwrap();
        assert!(matches!(file, Product::File { transcript: true, .. }));
        let folder = product_of(&out(json!({"kind": "folder", "manifest_obj_id": "mmanifest:x"}))).unwrap();
        assert_eq!(folder, Product::Folder { manifest_obj_id: "mmanifest:x".into(), reason: String::new() });
        assert!(product_of(&out(json!({"kind": "zip"}))).is_err());
        assert!(product_of(&BTreeMap::from([("plan".to_string(), json!({}))])).is_err());
        let two = BTreeMap::from([("result_a".to_string(), json!({"kind": "folder", "manifest_obj_id": "m"})), ("result_b".to_string(), json!({"kind": "folder", "manifest_obj_id": "m"}))]);
        assert!(product_of(&two).is_err());
        let skipped = BTreeMap::from([("result_a".to_string(), Value::Null), ("result_b".to_string(), json!({"kind": "folder", "manifest_obj_id": "m"}))]);
        assert!(product_of(&skipped).is_ok());
    }

    #[test]
    fn the_trigger_carries_the_model_profile() {
        let model = Model {
            alias: "llm.media".into(),
            profile: ModelMediaProfile {
                exact_model: "gemini-flash@sn".into(),
                capabilities: [features::AUDIO_UNDERSTAND.to_string()].into_iter().collect(),
                limits: BTreeMap::from([("audio.max_input_bytes".to_string(), 20_000_000)]),
                mime_types: BTreeMap::new(),
            },
            unknown: None,
        };
        let input = workflow_input("cyfile:a", &model, &[201, 202], "eng");
        assert_eq!(input["model"]["exact_model"], "gemini-flash@sn");
        assert_eq!(input["model"]["capabilities"], json!(["audio_understand"]));
        assert_eq!(input["page_range"], json!([201, 202]));
        assert_eq!(input["max_pages"], 200);
        assert_eq!(model.target(), "gemini-flash@sn");
        let unknown = Model { alias: "llm.media".into(), profile: Default::default(), unknown: Some("down".into()) };
        assert_eq!(unknown.target(), "llm.media");
        assert!(media_fit::direct_verdict(&MediaFacts::new("image/png", 10), &unknown.profile).is_err(), "an unknown route takes nothing directly");
    }

    #[test]
    fn a_long_document_is_converted_in_windows_up_to_the_page_limit() {
        assert!(later_windows(200).is_empty());
        let windows = later_windows(450);
        assert_eq!(windows.len(), 2);
        assert_eq!((windows[0][0], *windows[0].last().unwrap()), (201, 400));
        assert_eq!((windows[1][0], *windows[1].last().unwrap()), (401, 450));
        assert_eq!(later_windows(5000).last().unwrap().last().copied(), Some(MAX_DOCUMENT_PAGES));
    }

    #[test]
    fn a_nested_call_takes_files_of_its_folder_within_its_calls() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("cyfile-ab");
        std::fs::create_dir_all(folder.join("pages")).unwrap();
        std::fs::write(folder.join("pages/0001.png"), b"x").unwrap();
        let depth = Depth { folder: Some(folder.clone()), calls: Some(root.path().join("calls")) };
        assert!(depth.nested());
        assert!(depth.admits(&folder.join("pages/0001.png")).is_ok());
        assert!(depth.admits(&root.path().join("other.png")).is_err());
        for _ in 0..MAX_NESTED_CALLS {
            depth.take_call().unwrap();
        }
        assert!(depth.take_call().unwrap_err().contains("used its"));
        let top = Depth::default();
        assert!(!top.nested() && top.admits(Path::new("/etc/passwd")).is_ok() && top.take_call().is_ok());
    }

    #[test]
    fn a_downscaled_image_is_told_to_the_model_and_the_caller() {
        let pre = json!({"original": {"width": 4096, "height": 1024}, "sent": {"width": 2048, "height": 512}, "actions": ["downscaled"]});
        let (model_note, caller_note) = downscale_note(Some(&pre)).unwrap();
        assert!(model_note.contains("4096x1024 to 2048x512"));
        assert!(caller_note.contains("crop"));
        assert!(downscale_note(Some(&json!({"actions": []}))).is_none());
    }

    fn pages_file(pages: u32, image: bool) -> CatalogFile {
        let mut manifest = MediaManifest::new("pdf", "sha256:x");
        manifest.range.total = Some(u64::from(pages));
        manifest.entries = (1..=pages)
            .map(|p| buckyos_api::MediaEntry {
                kind: buckyos_api::MediaEntryKind::Page,
                location: buckyos_api::MediaWhere { source: buckyos_api::MediaSourceRef::Original, page: Some(p), time_ms: None, end_ms: None, index: None },
                text_obj_id: Some(format!("cyfile:t{p}")),
                image_obj_id: image.then(|| "cyfile:d05ec9f1d9ff3713fda374c2ad1e1a9ff1b168c941772df29769935fbbb49fdd".to_string()),
                audio_obj_id: None,
                ocr_text_obj_id: None,
                text_quality: None,
                status: MediaEntryStatus::Ok,
                error: None,
            })
            .collect();
        CatalogFile {
            source: CatalogSource { obj_id: "cyfile:ab".into(), name: Some("a.pdf".into()), mime: "application/pdf".into(), workflow: "media.understand".into(), given_as: None },
            manifest_ids: vec![],
            manifest,
        }
    }

    #[test]
    fn an_exact_model_is_described_by_the_model_list() {
        let listed = json!({"models": [
            {"exact_model": "other@p", "capabilities": {"vision": true}},
            {"exact_model": "gemma@p", "capabilities": {
                "vision": true, "document": false, "max_context_tokens": 262144,
                "image.mime_types": ["image/png"], "web_search": true
            }}
        ]});
        let profile = listed_profile(&listed, "gemma@p").unwrap();
        assert!(profile.has("vision") && !profile.has("document"));
        assert_eq!(profile.limit("max_context_tokens"), Some(262144));
        assert_eq!(profile.mime_types["image"], vec!["image/png".to_string()]);
        assert!(listed_profile(&listed, "missing@p").is_none());
    }

    #[test]
    fn a_small_folder_is_read_whole_and_a_large_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let texts = |n: u64, chars: usize| FolderTexts {
            pages: (1..=n).map(|p| (p, PageText { text: "x".repeat(chars), source: TextSource::Layer })).collect(),
            segments: BTreeMap::new(),
        };
        let model = ModelMediaProfile {
            exact_model: "m@p".into(),
            capabilities: [features::VISION.to_string()].into_iter().collect(),
            limits: BTreeMap::from([("max_context_tokens".to_string(), 128_000), ("image.max_input_bytes".to_string(), 5_000_000)]),
            mime_types: BTreeMap::new(),
        };
        let small = pages_file(8, true);
        let (content, weight, reading) = folder_content(dir.path(), &small, &texts(8, 2_000), &Selection::default()).unwrap();
        assert_eq!(weight.images, 8);
        assert_eq!(reading, "all 8 pages of \u{ab}a.pdf\u{bb}");
        assert_eq!(content.len(), 1 + 8 * 3);
        assert!(media_fit::folder_verdict(&weight, &model).is_ok());
        let large = pages_file(60, true);
        let (_, weight, _) = folder_content(dir.path(), &large, &texts(60, 6_000), &Selection::default()).unwrap();
        assert!(media_fit::folder_verdict(&weight, &model).is_err(), "60 pages of text and images do not fit");
        let some = Selection { pages: [3, 4].into_iter().collect(), time: None };
        let (content, weight, reading) = folder_content(dir.path(), &large, &texts(60, 6_000), &some).unwrap();
        assert_eq!((weight.images, content.len()), (2, 7));
        assert_eq!(reading, "pages 3-4 of \u{ab}a.pdf\u{bb}");
        let none = Selection { pages: [99].into_iter().collect(), time: None };
        assert!(folder_content(dir.path(), &large, &texts(60, 10), &none).is_err());
    }
}
