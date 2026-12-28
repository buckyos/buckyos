//! Media representation pipeline on the workflow service
//! (design/llm_context/LLM Understand Media.md §4.5,
//! notepads/llm-understand-media-upgrade-todo.md §3.2).
//!
//! The tool never converts media itself: what cannot go to the model as it is
//! goes through one run of the entry definition (`media.understand`, or the
//! one `LLM_UNDERSTAND_MEDIA_WORKFLOW` names), which hands back a file or a
//! folder. This module freezes inputs into the Named Store, drives the run
//! (ensure / resume / bounded recovery) and reads the manifest and artifacts
//! back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncReadExt};

use buckyos_api::{
    get_buckyos_api_runtime, MediaEntry, MediaManifest,
    RunStatus, ThunkExecutionError, WorkflowCreateRunReq, WorkflowRpcError, WorkflowRunGraph,
    WorkflowRunOutput, WorkflowServiceClient,
};
use ndn_lib::{ChunkHasher, ChunkId, ChunkList, FileObject, NamedObject, NdnError, ObjId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The system entry definition.
pub const SYSTEM_WORKFLOW: &str = "media.understand";
/// The definition an enterprise runs instead (U7); injected by the OpenDAN
/// runtime from the Agent's settings.
pub const WORKFLOW_ENV: &str = "LLM_UNDERSTAND_MEDIA_WORKFLOW";
/// `1`: every input goes through the definition, even one the model takes
/// as it is (P3).
pub const ALWAYS_WORKFLOW_ENV: &str = "LLM_UNDERSTAND_MEDIA_ALWAYS_WORKFLOW";

pub fn workflow_id() -> String {
    std::env::var(WORKFLOW_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| SYSTEM_WORKFLOW.to_string())
}

pub fn always_workflow() -> bool {
    std::env::var(ALWAYS_WORKFLOW_ENV)
        .map(|v| matches!(v.trim(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

const CREATE_WAIT_MS: u64 = 2_000;
const POLL_MIN_MS: u64 = 400;
const POLL_MAX_MS: u64 = 3_000;
/// Longer than the longest `guards.max_duration` of the system definitions.
const TOTAL_DEADLINE_SECS: u64 = 3_600;
const MAX_RECOVERIES: u32 = 3;
/// Most pages of a document one run converts (`max_pages` of the trigger).
pub const CATALOG_WINDOW_PAGES: u32 = 200;
/// Most pages of a document that are converted at all.
pub const MAX_DOCUMENT_PAGES: u32 = 2000;
/// Most bytes workflow takes as one input (`ExecutionLimits::max_input_bytes`).
/// The code a definition fails with when it does not take the input.
pub const REFUSED_CODE: &str = "unsupported_media";
pub const MAX_INPUT_BYTES: u64 = 512 * 1024 * 1024;
/// `ocr_lang` of a window that chooses its OCR language itself.
pub const OCR_LANG_AUTO: &str = "auto";
const HEARTBEAT_SECS: u64 = 60;

static PROGRESS: AtomicBool = AtomicBool::new(false);

/// Progress lines go to stderr when the tool runs as a command: stdout ends
/// with the JSON result.
pub fn enable_progress() {
    PROGRESS.store(true, Ordering::SeqCst);
}

pub fn progress(line: impl AsRef<str>) {
    if PROGRESS.load(Ordering::SeqCst) {
        eprintln!("llm_understand_media: {}", line.as_ref());
    }
}

/// `2m23s` / `45s`.
pub fn format_elapsed(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    if secs >= 60 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// Steps that take a moment: the work of a conversion is in the others.
fn is_light_step(step: &str) -> bool {
    step == "capabilities" || step.starts_with("plan") || step.starts_with("result") || step.starts_with("route")
}

fn step_doing(step: &str) -> &'static str {
    let step = step.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
    match step {
        "to_pdf" => "converting to PDF",
        "extract_pdf_text" => "extracting the text",
        "render_pdf_pages" => "rendering page images",
        "ocr_pages" => "recognizing text in page images (OCR)",
        "build_catalog" => "building the catalog",
        "extract_frames" => "sampling frames",
        "extract_audio" => "extracting the audio track",
        "fit_image" => "fitting the image",
        "split_audio" => "cutting the recording into segments",
        "asr" | "transcribe" => "transcribing the speech",
        "transcript" => "putting the transcript together",
        _ => "working",
    }
}

/// Width / height from the header of a PNG, JPEG, GIF or WebP file; `None`
/// for anything else, which then goes through the pipeline.
pub fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) && bytes.len() >= 24 {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        if bytes.len() < 10 {
            return None;
        }
        let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        return (w > 0 && h > 0).then_some((w, h));
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return webp_dimensions(bytes);
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        return jpeg_dimensions(bytes);
    }
    None
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let chunk = bytes.get(12..16)?;
    let payload = bytes.get(20..)?;
    match chunk {
        b"VP8X" => {
            let w = 1 + u32::from_le_bytes([payload[4], payload[5], payload[6], 0]);
            let h = 1 + u32::from_le_bytes([payload[7], payload[8], payload[9], 0]);
            Some((w, h))
        }
        b"VP8L" => {
            let b = payload.get(1..5)?;
            let bits = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8 " => {
            let b = payload.get(6..10)?;
            Some((
                u32::from(u16::from_le_bytes([b[0], b[1]]) & 0x3fff),
                u32::from(u16::from_le_bytes([b[2], b[3]]) & 0x3fff),
            ))
        }
        _ => None,
    }
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xff {
            i += 1;
            continue;
        }
        let marker = bytes[i + 1];
        if marker == 0xff {
            i += 1;
            continue;
        }
        if marker == 0xd8 || (0xd0..=0xd7).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
        let is_sof = matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf);
        if is_sof {
            let h = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
            let w = u32::from(u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]));
            return (w > 0 && h > 0).then_some((w, h));
        }
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        i += 2 + len;
    }
    None
}

// ----- input freezing ------------------------------------------------------

/// Stores content in the Named Store as a FileObject (same chunking as
/// `BucketClient::put_reader`, so identical bytes get identical content ids)
/// and returns its id. Time fields stay 0: the same file freezes to the same
/// id, so a repeated request finds its run again.
pub async fn freeze_reader<R: AsyncRead + Unpin>(
    name: &str,
    mime: &str,
    size: u64,
    mut reader: R,
) -> Result<ObjId, String> {
    let runtime = get_buckyos_api_runtime().map_err(|e| format!("no buckyos runtime: {e}"))?;
    let store = runtime
        .get_named_store()
        .await
        .map_err(|e| format!("named store: {e}"))?;
    let chunk_size = ndn_lib::CHUNK_DEFAULT_SIZE as usize;
    let mut buffer = vec![0u8; chunk_size.min(size.max(1) as usize)];
    let mut chunks = Vec::new();
    let mut total = 0u64;
    loop {
        let mut filled = 0usize;
        while filled < buffer.len() {
            let read = reader
                .read(&mut buffer[filled..])
                .await
                .map_err(|e| format!("read media: {e}"))?;
            if read == 0 {
                break;
            }
            filled += read;
        }
        if filled == 0 && !chunks.is_empty() {
            break;
        }
        let piece = &buffer[..filled];
        let hasher = ChunkHasher::new(None).map_err(|e| format!("chunk hasher: {e}"))?;
        let method = hasher.hash_method;
        let hash = hasher.calc_from_bytes(piece);
        let chunk_id = ChunkId::from_mix_hash_result_by_hash_method(piece.len() as u64, &hash, method)
            .map_err(|e| format!("chunk id: {e}"))?;
        // Also when the store has it: only what this session uploaded may be referenced.
        store
            .put_chunk(&chunk_id, piece)
            .await
            .map_err(|e| format!("store chunk: {e}"))?;
        chunks.push(chunk_id);
        total += filled as u64;
        if filled < buffer.len() {
            break;
        }
    }
    let content = if chunks.len() == 1 {
        chunks[0].to_string()
    } else {
        let list = ChunkList::from_chunk_list(chunks).map_err(|e| format!("chunk list: {e}"))?;
        let (list_id, list_str) = list.gen_obj_id();
        store
            .put_object(&list_id, &list_str)
            .await
            .map_err(|e| format!("store chunk list: {e}"))?;
        list_id.to_string()
    };
    let mut file = FileObject::default();
    file.content_obj.name = name.to_string();
    file.content_obj.create_time = 0;
    file.content_obj.last_update_time = 0;
    file.size = total;
    let content_id = ObjId::new(&content).map_err(|e| format!("content id: {e}"))?;
    let source = buckyos_api::RuntimeContentByteSource::new(&store, content_id, total);
    file.apply_media_meta(&ndn_lib::probe_media_meta(&source, name, Some(mime)).await);
    file.content = content;
    let (obj_id, obj_str) = file.gen_obj_id();
    store
        .put_object(&obj_id, &obj_str)
        .await
        .map_err(|e| format!("store file object: {e}"))?;
    Ok(obj_id)
}

/// FileObject facts without reading its content: size, name, declared mime.
pub struct ObjectHead {
    pub size: u64,
    pub name: Option<String>,
    pub mime: Option<String>,
    pub head: Vec<u8>,
}

/// Reads the FileObject and at most `head_bytes` of its content; `None` when
/// the store refuses this identity.
pub async fn object_head(obj_id: &ObjId, head_bytes: usize) -> Result<Option<ObjectHead>, String> {
    let runtime = get_buckyos_api_runtime().map_err(|e| format!("no buckyos runtime: {e}"))?;
    let store = runtime
        .get_named_store()
        .await
        .map_err(|e| format!("named store: {e}"))?;
    let body = match store.get_object(obj_id).await {
        Ok(body) => body,
        Err(NdnError::PermissionDenied(_)) => return Ok(None),
        Err(e) => return Err(format!("read {obj_id}: {e}")),
    };
    let file: FileObject = serde_json::from_str(&body)
        .map_err(|e| format!("{obj_id} is not a file object: {e}"))?;
    let (mut reader, total) = match store.open_reader(obj_id, None).await {
        Ok(opened) => opened,
        Err(NdnError::PermissionDenied(_)) => return Ok(None),
        Err(e) => return Err(format!("open {obj_id}: {e}")),
    };
    let mut head = Vec::with_capacity(head_bytes.min(total as usize));
    (&mut reader)
        .take(head_bytes as u64)
        .read_to_end(&mut head)
        .await
        .map_err(|e| format!("read {obj_id}: {e}"))?;
    let name = (!file.content_obj.name.is_empty()).then(|| file.content_obj.name.clone());
    let mime = file
        .meta
        .get("mime")
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(Some(ObjectHead {
        size: if file.size > 0 { file.size } else { total },
        name,
        mime,
        head,
    }))
}

pub async fn read_object_bytes(obj_id: &str) -> Result<Vec<u8>, String> {
    let id = ObjId::new(obj_id).map_err(|e| format!("invalid artifact id `{obj_id}`: {e}"))?;
    Ok(crate::read_tool::read_named_object(&id).await?.bytes)
}

pub async fn read_manifest(obj_id: &str) -> Result<MediaManifest, String> {
    let id = ObjId::new(obj_id).map_err(|e| format!("invalid manifest id `{obj_id}`: {e}"))?;
    let runtime = get_buckyos_api_runtime().map_err(|e| format!("no buckyos runtime: {e}"))?;
    let store = runtime
        .get_named_store()
        .await
        .map_err(|e| format!("named store: {e}"))?;
    let body = store
        .get_object(&id)
        .await
        .map_err(|e| format!("read manifest {obj_id}: {e}"))?;
    ndn_lib::load_named_obj::<MediaManifest>(&body).map_err(|e| format!("parse manifest {obj_id}: {e}"))
}

// ----- run ledger ----------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LedgerEntry {
    run_id: String,
    workflow_id: String,
    revision: String,
    obj_id: String,
    input: Value,
    first_requested_at: u64,
    recoveries: u32,
}

/// Where the run being waited for is remembered, keyed by the request identity
/// (`family + obj_id + effective params`), so a later call with the same media
/// (the shell stopped the last one, the agent asked again) follows the same run.
pub struct RunLedger {
    dir: PathBuf,
}

impl RunLedger {
    pub fn for_session(session_id: Option<&str>) -> Self {
        let session_dir = session_id
            .filter(|id| !id.trim().is_empty())
            .and_then(|id| {
                std::env::var(crate::runtime_context::OPENDAN_AGENT_ROOT_ENV)
                    .ok()
                    .filter(|root| !root.trim().is_empty())
                    .map(|root| PathBuf::from(root).join("sessions").join(id))
            })
            .filter(|dir| dir.is_dir());
        let dir = session_dir
            .map(|dir| dir.join(".llm_understand_media").join("runs"))
            .unwrap_or_else(|| std::env::temp_dir().join("llm_understand_media-runs"));
        Self { dir }
    }

    pub fn request_key(workflow_id: &str, obj_id: &str, input: &Value) -> String {
        let (id, _) = ndn_lib::build_named_object_by_json(
            "mediareq",
            &json!({"workflow_id": workflow_id, "obj_id": obj_id, "input": input}),
        );
        hex::encode(&id.obj_hash)
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    fn load(&self, key: &str) -> Option<LedgerEntry> {
        let text = std::fs::read_to_string(self.path(key)).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn save(&self, key: &str, entry: &LedgerEntry) {
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        if let Ok(text) = serde_json::to_string(entry) {
            let _ = std::fs::write(self.path(key), text);
        }
    }

    fn remove(&self, key: &str) {
        let _ = std::fs::remove_file(self.path(key));
    }
}

// ----- run driving ---------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct StepTrace {
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ThunkExecutionError>,
}

/// `details.pipeline_trace`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PipelineTrace {
    pub workflow_id: String,
    pub run_id: String,
    pub revision: String,
    pub status: String,
    #[serde(default)]
    pub reused: bool,
    #[serde(default)]
    pub recoveries: u32,
    #[serde(default)]
    pub steps: BTreeMap<String, StepTrace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_error: Option<ThunkExecutionError>,
    /// Runs of the later page windows of a long document.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_runs: Vec<PipelineTrace>,
}

pub enum PipelineOutcome {
    Completed {
        output: BTreeMap<String, Value>,
        trace: PipelineTrace,
    },
    Failed {
        error: ThunkExecutionError,
        trace: PipelineTrace,
    },
}

pub struct PipelineRequest {
    pub workflow_id: String,
    pub obj_id: String,
    pub input: Value,
    pub session_id: Option<String>,
    /// Progress of a document window: what it is called, and whether it is the
    /// first window (whose probe tells the page count).
    pub watch: Option<WindowWatch>,
}

impl PipelineRequest {
    pub fn new(workflow_id: &str, obj_id: &str, input: Value) -> Self {
        Self {
            workflow_id: workflow_id.to_string(),
            obj_id: obj_id.to_string(),
            input,
            session_id: None,
            watch: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct WindowWatch {
    pub label: String,
    pub first: bool,
    /// Pages a document can bring into its catalog.
    pub max_pages: u32,
}

/// What a waiting call says while a run works: the size of the conversion
/// once its probe knows, then a line a minute naming the step at work.
struct Watcher {
    watch: Option<WindowWatch>,
    started: Instant,
    last_look: Option<Instant>,
    last_line: Instant,
}

static ANNOUNCED: AtomicBool = AtomicBool::new(false);

impl Watcher {
    fn new(watch: Option<WindowWatch>) -> Self {
        Self { watch, started: Instant::now(), last_look: None, last_line: Instant::now() }
    }

    async fn look(&mut self, client: &WorkflowServiceClient, run_id: &str) {
        if !PROGRESS.load(Ordering::SeqCst) {
            return;
        }
        if self.last_look.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.last_look = Some(Instant::now());
        let Ok(graph) = client.get_run_graph(run_id).await else {
            return;
        };
        let state_of = |node: &str| {
            graph
                .node_states
                .get(node)
                .and_then(|s| serde_json::to_value(s).ok())
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        };
        let running: Option<String> = graph
            .node_states
            .keys()
            .find(|node| !is_light_step(node) && state_of(node) == "running")
            .cloned();
        if let (Some(watch), Some(_)) = (&self.watch, running.as_ref()) {
            let pages = graph
                .node_outputs
                .iter()
                .filter(|(node, _)| node.starts_with("plan"))
                .find_map(|(_, out)| out.pointer("/facts/pages").or_else(|| out.get("pages")).and_then(Value::as_u64));
            if let (true, Some(pages)) = (watch.first, pages) {
                if !ANNOUNCED.swap(true, Ordering::SeqCst) {
                    let pages = pages.min(u64::from(watch.max_pages));
                    let runs = pages.div_ceil(u64::from(CATALOG_WINDOW_PAGES)).max(1);
                    progress(format!(
                        "converting {pages} pages in {runs} run{} (first time for this file; later calls reuse the result)",
                        if runs == 1 { "" } else { "s" }
                    ));
                    self.last_line = Instant::now();
                }
            }
        }
        if let Some(step) = running {
            if self.last_line.elapsed() >= Duration::from_secs(HEARTBEAT_SECS) {
                let label = self.watch.as_ref().map(|w| format!("{}: ", w.label)).unwrap_or_default();
                progress(format!("{label}{} ({})", step_doing(&step), format_elapsed(self.started.elapsed())));
                self.last_line = Instant::now();
            }
        }
    }
}

/// `pages 1-200 ready (2m23s)`, or `from cache` when no step had to run.
pub fn window_done_line(label: &str, trace: &PipelineTrace, elapsed: Duration) -> String {
    let executed = trace
        .steps
        .iter()
        .any(|(node, step)| !is_light_step(node) && step.state == "completed" && step.source.as_deref() != Some("cache"));
    if executed {
        format!("{label} ready ({})", format_elapsed(elapsed))
    } else {
        format!("{label} from cache")
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn status_label(status: RunStatus) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| format!("{status:?}").to_ascii_lowercase())
}

fn is_terminal(status: RunStatus) -> bool {
    matches!(
        status,
        RunStatus::Completed | RunStatus::Failed | RunStatus::Aborted | RunStatus::BudgetExhausted
    )
}

fn kernel_error(context: &str, err: &kRPC::RPCErrors) -> String {
    format!("workflow service (kernel) error during {context}: {err}")
}

async fn trace_of(
    client: &WorkflowServiceClient,
    run_id: &str,
    workflow_id: &str,
    revision: &str,
    status: RunStatus,
    reused: bool,
    recoveries: u32,
) -> PipelineTrace {
    let mut trace = PipelineTrace {
        workflow_id: workflow_id.to_string(),
        run_id: run_id.to_string(),
        revision: revision.to_string(),
        status: status_label(status),
        reused,
        recoveries,
        ..Default::default()
    };
    if let Ok(graph) = client.get_run_graph(run_id).await {
        fill_trace(&mut trace, &graph);
    }
    trace
}

fn fill_trace(trace: &mut PipelineTrace, graph: &WorkflowRunGraph) {
    trace.status = status_label(graph.status);
    if trace.revision.is_empty() {
        trace.revision = graph.revision.clone();
    }
    for (node, state) in &graph.node_states {
        trace.steps.insert(
            node.clone(),
            StepTrace {
                state: serde_json::to_value(state)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default(),
                source: graph.node_sources.get(node).cloned(),
                attempts: graph.node_attempts.get(node).copied().unwrap_or(0),
                error: graph.node_errors.get(node).cloned(),
            },
        );
    }
    trace.run_error = graph
        .metrics
        .get("run_error")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
}

/// A refusal (`unsupported_media`) may come from any step of the
/// definition; it wins over the run's own error.
fn failure_of(output: &WorkflowRunOutput) -> ThunkExecutionError {
    let refused = output.node_errors.values().find(|e| e.code == REFUSED_CODE);
    refused.or_else(|| output.first_error()).cloned().unwrap_or_else(|| {
        ThunkExecutionError::new(
            "run_failed",
            format!("run {} ended as {}", output.run_id, status_label(output.status)),
        )
    })
}

async fn ensure_run(
    client: &WorkflowServiceClient,
    request: &PipelineRequest,
    first_requested_at: u64,
    recoveries: u32,
) -> Result<(LedgerEntry, bool), String> {
    let created = client
        .create_run(
            WorkflowCreateRunReq::new(request.workflow_id.as_str(), request.input.clone())
                .ensure(CREATE_WAIT_MS),
        )
        .await
        .map_err(|e| kernel_error("create_run", &e))?;
    let reused = created.reused;
    Ok((
        LedgerEntry {
            run_id: created.run_id,
            workflow_id: request.workflow_id.to_string(),
            revision: created.revision,
            obj_id: request.obj_id.clone(),
            input: request.input.clone(),
            first_requested_at,
            recoveries,
        },
        reused,
    ))
}

/// `None`: the service no longer knows the run.
async fn wait_terminal(
    client: &WorkflowServiceClient,
    run_id: &str,
    deadline: Instant,
    watcher: &mut Watcher,
) -> Result<Option<Result<WorkflowRunOutput, RunStatus>>, String> {
    let mut poll = Duration::from_millis(POLL_MIN_MS);
    loop {
        watcher.look(client, run_id).await;
        match client.get_run_output(run_id).await {
            Ok(output) if output.terminal || is_terminal(output.status) => {
                return Ok(Some(Ok(output)));
            }
            Ok(output) => {
                if Instant::now() >= deadline {
                    return Ok(Some(Err(output.status)));
                }
            }
            Err(err) => {
                let lost = WorkflowRpcError::from_rpc_error(&err)
                    .map(|e| e.is_not_found())
                    .unwrap_or(false);
                if lost {
                    return Ok(None);
                }
                return Err(kernel_error("get_run_output", &err));
            }
        }
        tokio::time::sleep(poll).await;
        poll = (poll * 2).min(Duration::from_millis(POLL_MAX_MS));
    }
}

/// Waits for one conversion request to end. The run is ensured once; a later
/// call with the same request follows the recorded run. A lost run
/// (`run_not_found`) or an explicitly retryable failure is re-ensured at most
/// `MAX_RECOVERIES` times inside `TOTAL_DEADLINE_SECS`.
pub async fn run_pipeline(request: PipelineRequest) -> Result<PipelineOutcome, String> {
    let runtime = get_buckyos_api_runtime().map_err(|e| format!("no buckyos runtime: {e}"))?;
    let client = runtime
        .get_workflow_service_client()
        .await
        .map_err(|e| format!("workflow service (kernel) client unavailable: {e}"))?;
    let ledger = RunLedger::for_session(request.session_id.as_deref());
    let key = RunLedger::request_key(&request.workflow_id, &request.obj_id, &request.input);
    let deadline = Instant::now() + Duration::from_secs(TOTAL_DEADLINE_SECS);
    let mut entry = ledger
        .load(&key)
        .filter(|e| now_secs().saturating_sub(e.first_requested_at) <= TOTAL_DEADLINE_SECS);
    let mut reused = entry.is_some();
    let mut watcher = Watcher::new(request.watch.clone());
    loop {
        let current = match entry.take() {
            Some(existing) => existing,
            None => {
                let (created, was_reused) = ensure_run(&client, &request, now_secs(), 0).await?;
                reused = was_reused;
                ledger.save(&key, &created);
                created
            }
        };
        let trace_for = |status: &str| PipelineTrace {
            workflow_id: request.workflow_id.to_string(),
            run_id: current.run_id.clone(),
            revision: current.revision.clone(),
            status: status.to_string(),
            reused,
            recoveries: current.recoveries,
            ..Default::default()
        };
        let waited = wait_terminal(&client, &current.run_id, deadline, &mut watcher).await?;
        let output = match waited {
            Some(Ok(output)) => output,
            Some(Err(status)) => {
                return Ok(PipelineOutcome::Failed {
                    error: ThunkExecutionError::new(
                        "deadline_exceeded",
                        format!(
                            "media pipeline run {} did not finish within {TOTAL_DEADLINE_SECS} seconds",
                            current.run_id
                        ),
                    ),
                    trace: trace_for(&status_label(status)),
                });
            }
            None if current.recoveries >= MAX_RECOVERIES => {
                ledger.remove(&key);
                return Ok(PipelineOutcome::Failed {
                    error: ThunkExecutionError::new(
                        "run_lost",
                        format!(
                            "media pipeline run {} was lost {} times; giving up",
                            current.run_id, current.recoveries
                        ),
                    ),
                    trace: trace_for("not_found"),
                });
            }
            None => {
                let (created, was_reused) = ensure_run(
                    &client,
                    &request,
                    current.first_requested_at,
                    current.recoveries + 1,
                )
                .await?;
                reused = was_reused;
                ledger.save(&key, &created);
                entry = Some(created);
                continue;
            }
        };
        let revision = if current.revision.is_empty() {
            output.revision.clone()
        } else {
            current.revision.clone()
        };
        let trace = trace_of(
            &client,
            &current.run_id,
            &request.workflow_id,
            &revision,
            output.status,
            reused,
            current.recoveries,
        )
        .await;
        if output.status == RunStatus::Completed {
            ledger.remove(&key);
            return Ok(PipelineOutcome::Completed {
                output: output.output,
                trace,
            });
        }
        let error = failure_of(&output);
        if error.retryable && current.recoveries < MAX_RECOVERIES {
            let (created, was_reused) = ensure_run(
                &client,
                &request,
                current.first_requested_at,
                current.recoveries + 1,
            )
            .await?;
            reused = was_reused;
            ledger.save(&key, &created);
            entry = Some(created);
            continue;
        }
        ledger.remove(&key);
        return Ok(PipelineOutcome::Failed { error, trace });
    }
}

// ----- folder text -----------------------------------------------------

/// `0101.png`: page numbers padded to the width of the page count (at least 4).
pub fn page_file_name(page: u64, total: u64, ext: &str) -> String {
    let width = total.to_string().len().max(4);
    format!("{page:0width$}.{ext}")
}

/// `[1, 2, 3, 7]` -> `1-3, 7`.
pub fn format_ranges(places: &[u64]) -> String {
    let mut sorted = places.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut parts: Vec<String> = Vec::new();
    let mut iter = sorted.into_iter().peekable();
    while let Some(start) = iter.next() {
        let mut end = start;
        while iter.peek() == Some(&(end + 1)) {
            end = iter.next().unwrap_or(end);
        }
        parts.push(if start == end { start.to_string() } else { format!("{start}-{end}") });
    }
    parts.join(", ")
}

/// Which text of a page the catalog uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextSource {
    Layer,
    Ocr,
}

impl TextSource {
    pub fn label(self) -> &'static str {
        match self {
            TextSource::Layer => "layer",
            TextSource::Ocr => "ocr",
        }
    }
}

/// The text a page is read by, whitespace normalized.
#[derive(Clone, Debug, PartialEq)]
pub struct PageText {
    pub text: String,
    pub source: TextSource,
}

/// Version of the rule that picks and normalizes page text: a catalog written
/// under another rule rewrites its texts.
pub const TEXT_RULE_VERSION: u32 = 2;
/// Below this agreement with its OCR (percent), a text layer is not what the
/// page shows: native layers agree 77% or more, dk10000.pdf's garbled one at
/// most 65%.
const OCR_OVER_LAYER_AGREEMENT: u8 = 70;
/// OCR this sure of itself replaces a disagreeing layer even when it has
/// fewer clean words (a page of numbers).
const OCR_CONFIDENT: u8 = 60;

/// The text of a page to read: the text layer, unless it disagrees with what
/// OCR reads on the page image and the OCR is cleaner or confident (doc §4.6.5).
pub fn choose_text(entry: &MediaEntry) -> Option<(String, TextSource)> {
    let quality = entry.text_quality.as_ref();
    match (&entry.text_obj_id, &entry.ocr_text_obj_id) {
        (Some(layer), Some(ocr)) => {
            let use_ocr = quality.is_some_and(|q| {
                q.agreement.is_some_and(|a| a < OCR_OVER_LAYER_AGREEMENT)
                    && (q.ocr_clean.unwrap_or(0) >= q.layer_clean.unwrap_or(0)
                        || q.ocr_confidence.unwrap_or(0) >= OCR_CONFIDENT)
            });
            Some(if use_ocr { (ocr.clone(), TextSource::Ocr) } else { (layer.clone(), TextSource::Layer) })
        }
        (Some(layer), None) => Some((layer.clone(), TextSource::Layer)),
        (None, Some(ocr)) => Some((ocr.clone(), TextSource::Ocr)),
        (None, None) => None,
    }
}

/// Layout whitespace out: lines trimmed, runs of blank lines kept as one, and
/// runs of whitespace inside a line as two spaces (a hint of columns).
pub fn normalize_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() / 2);
    let mut blank = false;
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            blank = !out.is_empty();
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
            if blank {
                out.push('\n');
            }
        }
        blank = false;
        let mut spaces = 0usize;
        for c in line.chars() {
            if c.is_whitespace() {
                spaces += 1;
                continue;
            }
            match spaces {
                0 => {}
                1 => out.push(' '),
                _ => out.push_str("  "),
            }
            spaces = 0;
            out.push(c);
        }
    }
    out
}

fn leading_number(text: &str) -> Option<(u64, &str)> {
    let digits = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    if digits == 0 {
        return None;
    }
    Some((text[..digits].parse().ok()?, &text[digits..]))
}

/// `14, 50 和 70`, `3-5`, `3 to 5`: the numbers and ranges right after a page
/// marker, and what follows them.
fn page_list(text: &str) -> (Vec<(u64, u64)>, &str) {
    let mut items = Vec::new();
    let mut rest = text.trim_start();
    loop {
        let Some((first, after)) = leading_number(rest) else {
            break;
        };
        let trimmed = after.trim_start();
        let range = ["-", "–", "~", "到", "至", "to ", "through "]
            .iter()
            .find_map(|sep| trimmed.strip_prefix(sep))
            .and_then(|r| leading_number(r.trim_start()));
        let (last, after) = range.unwrap_or((first, after));
        items.push((first, last.max(first).min(first.saturating_add(u64::from(CATALOG_WINDOW_PAGES)))));
        rest = after;
        let trimmed = rest.trim_start();
        let next = [",", "，", "、", "和", "与", "及", "/", "&", "and ", "or "]
            .iter()
            .find_map(|sep| trimmed.strip_prefix(sep))
            .map(str::trim_start)
            .filter(|r| r.starts_with(|c: char| c.is_ascii_digit()));
        match next {
            Some(more) => rest = more,
            None => break,
        }
    }
    (items, rest)
}

/// `03:12`, `1:03:12`: a time on a timeline.
pub fn format_clock(ms: u64) -> String {
    let secs = ms / 1000;
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs % 3600 / 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

/// `03:12`, or `03:12.450` when it is not on the second.
pub fn format_time(ms: u64) -> String {
    match ms % 1000 {
        0 => format_clock(ms),
        rest => format!("{}.{rest:03}", format_clock(ms)),
    }
}

fn parse_clock(raw: &str) -> Option<u64> {
    let (raw, rest) = raw.trim().split_once('.').unwrap_or((raw.trim(), "0"));
    if rest.is_empty() || rest.len() > 3 || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let millis = format!("{rest:0<3}").parse::<u64>().ok()?;
    let parts: Vec<&str> = raw.trim().split(':').collect();
    if parts.is_empty() || parts.len() > 3 || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let mut secs = 0u64;
    for part in &parts {
        secs = secs.checked_mul(60)?.checked_add(part.parse::<u64>().ok()?)?;
    }
    Some(secs * 1000 + millis)
}

/// `--time 04:00-06:30` (also `1:02:00-1:05:00`, or seconds `240-390`): a
/// stretch of a video or a recording, in ms; seconds may have a fraction (`00:07.5-00:09.2`).
pub fn parse_time_range(raw: &str) -> Result<(u64, u64), String> {
    let bad = || format!("--time `{raw}` is not a stretch such as 04:00-06:30");
    let (start, end) = raw.split_once('-').ok_or_else(bad)?;
    let (start, end) = (parse_clock(start).ok_or_else(bad)?, parse_clock(end).ok_or_else(bad)?);
    if end <= start {
        return Err(format!("--time `{raw}` ends before it starts"));
    }
    Ok((start, end))
}

/// `--pages 1,5,10-20`.
pub fn parse_pages_arg(raw: &str) -> Result<BTreeSet<u64>, String> {
    let (items, rest) = page_list(raw);
    if items.is_empty() || !rest.trim().is_empty() {
        return Err(format!("--pages `{raw}` is not a list of pages such as 1,5,10-20"));
    }
    let mut pages = BTreeSet::new();
    for (first, last) in items {
        if first == 0 {
            return Err("pages are numbered from 1".to_string());
        }
        pages.extend(first..=last);
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::{MediaEntryKind, MediaEntryStatus};
    use buckyos_api::{MediaEntryError, MediaSourceRef, MediaTextQuality, MediaWhere};

    fn entry(page: u32, status: MediaEntryStatus, text: bool, image: bool) -> MediaEntry {
        MediaEntry {
            kind: MediaEntryKind::Page,
            location: MediaWhere { source: MediaSourceRef::Original, page: Some(page), time_ms: None, end_ms: None, index: None },
            text_obj_id: text.then(|| format!("cyfile:t{page}")),
            image_obj_id: image.then(|| format!("cyfile:i{page}")),
            audio_obj_id: None,
            ocr_text_obj_id: None,
            text_quality: None,
            status,
            error: (status == MediaEntryStatus::Failed).then(|| MediaEntryError { code: "tool_failed".into(), message: "render".into(), retryable: true }),
        }
    }

    #[test]
    fn header_dimensions() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        assert_eq!(image_dimensions(&png), Some((640, 480)));
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[0x10, 0x00, 0x08, 0x00]);
        assert_eq!(image_dimensions(&gif), Some((16, 8)));
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00];
        jpeg.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08, 0x01, 0x2c, 0x01, 0x90, 0x03]);
        assert_eq!(image_dimensions(&jpeg), Some((400, 300)));
        assert_eq!(image_dimensions(b"%PDF-1.4"), None);
    }

    #[test]
    fn pages_arg() {
        let set = |v: &[u64]| v.iter().copied().collect::<BTreeSet<u64>>();
        assert_eq!(parse_pages_arg("1,5,10-12").unwrap(), set(&[1, 5, 10, 11, 12]));
        assert_eq!(parse_pages_arg(" 7 ").unwrap(), set(&[7]));
        assert!(parse_pages_arg("1,x").is_err() && parse_pages_arg("0").is_err() && parse_pages_arg("").is_err());
        assert_eq!(parse_time_range("04:00-06:30"), Ok((240_000, 390_000)));
        assert_eq!(parse_time_range("1:02:00-1:05:00"), Ok((3_720_000, 3_900_000)));
        assert_eq!(parse_time_range("240-390"), Ok((240_000, 390_000)));
        assert_eq!(parse_time_range("00:08.1-8.65"), Ok((8_100, 8_650)));
        assert!(parse_time_range("8.-9").is_err() && parse_time_range("8.1.2-9").is_err());
        assert!(parse_time_range("06:00-04:00").is_err() && parse_time_range("4m-6m").is_err());
        assert_eq!(format_clock(192_500), "03:12");
        assert_eq!(format_clock(3_792_000), "1:03:12");
        assert_eq!((format_time(8_100), format_time(8_000)), ("00:08.100".to_string(), "00:08".to_string()));
    }

    #[test]
    fn page_text_is_normalized_and_the_layer_gives_way_to_better_ocr() {
        let raw = "   44.2      HEAD   \n\n\n\n        brain          sinus\t\t \n  \n   palate";
        assert_eq!(normalize_text(raw), "44.2  HEAD\n\nbrain  sinus\n\npalate");
        assert_eq!(normalize_text("a b\nc"), "a b\nc");
        let mut e = entry(1, MediaEntryStatus::Ok, true, true);
        assert_eq!(choose_text(&e), Some(("cyfile:t1".to_string(), TextSource::Layer)));
        e.ocr_text_obj_id = Some("cyfile:o1".into());
        e.text_quality = Some(MediaTextQuality { layer_clean: Some(48), ocr_clean: Some(80), agreement: Some(42), ocr_confidence: Some(69), ocr: None });
        assert_eq!(choose_text(&e).unwrap().1, TextSource::Ocr);
        e.text_quality = Some(MediaTextQuality { layer_clean: Some(55), ocr_clean: Some(57), agreement: Some(97), ocr_confidence: Some(90), ocr: None });
        assert_eq!(choose_text(&e).unwrap().1, TextSource::Layer, "a layer OCR agrees with stays");
        // dk10000.pdf p.356, cardinal numbers: OCR has digits, the layer garbage.
        e.text_quality = Some(MediaTextQuality { layer_clean: Some(51), ocr_clean: Some(39), agreement: Some(21), ocr_confidence: Some(85), ocr: None });
        assert_eq!(choose_text(&e).unwrap().1, TextSource::Ocr);
        // p.392, an index page: most words right, still garbled.
        e.text_quality = Some(MediaTextQuality { layer_clean: Some(59), ocr_clean: Some(67), agreement: Some(61), ocr_confidence: Some(91), ocr: None });
        assert_eq!(choose_text(&e).unwrap().1, TextSource::Ocr);
        e.text_quality = Some(MediaTextQuality { layer_clean: Some(60), ocr_clean: Some(40), agreement: Some(50), ocr_confidence: Some(30), ocr: None });
        assert_eq!(choose_text(&e).unwrap().1, TextSource::Layer, "unsure OCR with fewer clean words loses");
        e.text_obj_id = None;
        assert_eq!(choose_text(&e).unwrap().1, TextSource::Ocr);
        e.ocr_text_obj_id = None;
        assert_eq!(choose_text(&e), None);
    }

    #[test]
    fn a_window_is_from_cache_when_no_conversion_step_ran() {
        assert_eq!(format_elapsed(Duration::from_secs(143)), "2m23s");
        assert_eq!(format_elapsed(Duration::from_secs(45)), "45s");
        let mut trace = PipelineTrace::default();
        trace.steps.insert("render_pdf_pages".into(), StepTrace { state: "completed".into(), source: Some("cache".into()), attempts: 1, error: None });
        trace.steps.insert("plan".into(), StepTrace { state: "completed".into(), source: Some("executed".into()), attempts: 1, error: None });
        assert_eq!(window_done_line("pages 1-200", &trace, Duration::from_secs(3)), "pages 1-200 from cache");
        trace.steps.insert("ocr_pages".into(), StepTrace { state: "completed".into(), source: Some("executed".into()), attempts: 1, error: None });
        assert_eq!(window_done_line("pages 1-200", &trace, Duration::from_secs(143)), "pages 1-200 ready (2m23s)");
        assert_eq!(step_doing("asr_0"), "transcribing the speech");
    }

    #[test]
    fn request_key_is_stable() {
        let a = RunLedger::request_key("media.pdf", "cyfile:a", &json!({"dpi": 144, "limits": {"max_pages": 50}}));
        let b = RunLedger::request_key("media.pdf", "cyfile:a", &json!({"limits": {"max_pages": 50}, "dpi": 144}));
        assert_eq!(a, b);
        assert_ne!(a, RunLedger::request_key("media.pdf", "cyfile:b", &json!({"dpi": 144})));
    }
}
