//! `media.plan`: the exact probe and the mechanical judgment of the
//! `media.understand` entry definition (notepads/llm-understand-media-upgrade-todo.md
//! §3.1, §3.2). It reads what the file is (by its bytes, never by its name
//! alone), measures it (image header, PDF pages, stream duration) and decides,
//! with `buckyos_api::media_fit::direct_verdict` and the model profile the
//! caller got from `route.resolve`, which path of the definition runs. No model
//! is called.

use super::image::{gif_dimensions, image_header};
use super::probe::sniff_format;
use super::video::{ffprobe, VideoInfo};
use super::{function, mime_of_format, pdf_info, tools, UNSUPPORTED_MEDIA, PLAN};
use crate::native::{param_str, ExecutionLane, NativeContext, NativeFunction, NativeOutcome, ToolEnvironment};
use async_trait::async_trait;
use buckyos_api::media_fit::{direct_verdict, limit_keys, MediaFacts, MediaKind, ModelMediaProfile};
use buckyos_api::{features, FunctionObject, ThunkExecutionError};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};

pub const PATH_ORIGINAL: &str = "original";
pub const PATH_FIT_IMAGE: &str = "fit_image";
pub const PATH_TRANSCODE: &str = "transcode";
pub const PATH_TRANSCRIBE: &str = "transcribe";
pub const PATH_VIDEO_FOLDER: &str = "video_folder";
pub const PATH_PDF_FOLDER: &str = "pdf_folder";
pub const PATH_OFFICE: &str = "office";
pub const PATH_UNSUPPORTED: &str = "unsupported";

/// Every value of `path`: a branch on it must name each one.
pub const PATHS: [&str; 8] = [
    PATH_ORIGINAL,
    PATH_FIT_IMAGE,
    PATH_TRANSCODE,
    PATH_TRANSCRIBE,
    PATH_VIDEO_FOLDER,
    PATH_PDF_FOLDER,
    PATH_OFFICE,
    PATH_UNSUPPORTED,
];

/// `media.fit_image` targets when the model states no image limit.
pub const DEFAULT_IMAGE_LONG_EDGE: u64 = 2048;
pub const DEFAULT_IMAGE_PIXELS: u64 = 4_194_304;
pub const DEFAULT_IMAGE_BYTES: u64 = 3_670_016;

/// Bytes read to tell what a file is.
const HEAD_BYTES: u64 = 64 * 1024;
/// Largest zip whose entries are read to tell which office format it is.
const ZIP_INSPECT_BYTES: u64 = 64 * 1024 * 1024;

pub fn function_object() -> FunctionObject {
    function(
        PLAN,
        true,
        &["content_id"],
        json!({
            "type": "object",
            "required": ["content_id", "name", "model"],
            "additionalProperties": false,
            "properties": {
                "content_id": {"type": "string"},
                "name": {"type": "string"},
                "model": {"type": "object", "required": ["exact_model"]}
            }
        }),
        "media.plan",
        result_schema(),
    )
}

/// Output schema of `media.plan`; a definition's `plan` step declares the same.
pub fn result_schema() -> Value {
    json!({
        "type": "object",
        "required": ["path", "kind", "mime", "name", "reason", "facts", "fit", "transcode", "office_format"],
        "properties": {
            "path": {"type": "string", "enum": PATHS},
            "kind": {"type": "string"},
            "mime": {"type": "string"},
            "name": {"type": "string"},
            "reason": {"type": "string"},
            "facts": {"type": "object"},
            "fit": {
                "type": "object",
                "required": ["max_long_edge", "max_pixels", "max_bytes"],
                "properties": {
                    "max_long_edge": {"type": "integer"},
                    "max_pixels": {"type": "integer"},
                    "max_bytes": {"type": "integer"}
                }
            },
            "transcode": {
                "type": "object",
                "required": ["format", "mime"],
                "properties": {
                    "format": {"type": "string"},
                    "mime": {"type": "string"}
                }
            },
            "office_format": {"type": "string"}
        }
    })
}

/// What the bytes say a file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    Image { mime: &'static str },
    Pdf,
    /// A container ffprobe opens; audio or video is told by its streams.
    Media { sniffed: &'static str },
    Office { format: &'static str },
    Spreadsheet { mime: &'static str },
    Archive { mime: &'static str },
    Text { mime: &'static str },
    Unknown,
}

/// Container sniffing beyond [`sniff_format`]: audio, video, image and
/// archive signatures.
pub fn sniff(head: &[u8]) -> &'static str {
    let base = sniff_format(head);
    match base {
        "mp4" if head.len() >= 12 => {
            let brand = &head[8..12];
            if [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1"].iter().any(|b| brand == *b) {
                "heic"
            } else if brand == b"avif" || brand == b"avis" {
                "avif"
            } else {
                "mp4"
            }
        }
        "matroska" => {
            let window = &head[..head.len().min(64)];
            if window.windows(4).any(|w| w == b"webm") {
                "webm"
            } else {
                "matroska"
            }
        }
        "unknown" => sniff_more(head),
        other => other,
    }
}

fn sniff_more(head: &[u8]) -> &'static str {
    let at = |offset: usize, magic: &[u8]| head.len() >= offset + magic.len() && &head[offset..offset + magic.len()] == magic;
    if at(0, b"RIFF") && at(8, b"WAVE") {
        "wav"
    } else if at(0, b"RIFF") && at(8, b"AVI ") {
        "avi"
    } else if at(0, b"ID3") {
        "mp3"
    } else if at(0, b"fLaC") {
        "flac"
    } else if at(0, b"OggS") {
        "ogg"
    } else if at(0, &[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11]) {
        "asf"
    } else if at(0, b"FLV") {
        "flv"
    } else if at(0, &[0x00, 0x00, 0x01, 0xBA]) {
        "mpeg"
    } else if head.len() > 376 && head[0] == 0x47 && head[188] == 0x47 && head[376] == 0x47 {
        "mpegts"
    } else if head.len() >= 2 && head[0] == 0xFF && head[1] & 0xF6 == 0xF0 {
        "aac"
    } else if head.len() >= 2 && head[0] == 0xFF && head[1] & 0xE0 == 0xE0 && head[1] & 0x06 != 0 {
        "mp3"
    } else if at(0, b"II*\0") || at(0, b"MM\0*") {
        "tiff"
    } else if at(0, &[0x1F, 0x8B]) {
        "gzip"
    } else if at(0, b"7z\xBC\xAF\x27\x1C") {
        "7z"
    } else if at(0, b"Rar!\x1A\x07") {
        "rar"
    } else if at(0, &[0xFD, b'7', b'z', b'X', b'Z', 0x00]) {
        "xz"
    } else if at(0, b"BZh") {
        "bz2"
    } else if at(0, &[0x28, 0xB5, 0x2F, 0xFD]) {
        "zstd"
    } else if at(257, b"ustar") {
        "tar"
    } else {
        "unknown"
    }
}

/// Extension of a file name, lower case, without the dot.
pub fn extension(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (stem, ext) = base.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// Whether a head of bytes reads as text: valid UTF-8 (a character cut by the
/// end of the head is fine), no NUL.
pub fn looks_like_text(head: &[u8]) -> bool {
    if head.is_empty() || head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(err) => err.error_len().is_none() && head.len() - err.valid_up_to() < 4,
    }
}

fn text_mime(ext: Option<&str>) -> &'static str {
    match ext {
        Some("md" | "markdown") => "text/markdown",
        Some("csv") => "text/csv",
        Some("tsv") => "text/tab-separated-values",
        Some("html" | "htm") => "text/html",
        Some("xml") => "text/xml",
        Some("json") => "application/json",
        _ => "text/plain",
    }
}

/// Office format of a zip by what it holds: `[Content_Types]` parts of OOXML,
/// the `mimetype` entry of ODF.
pub fn zip_office_kind(bytes: &[u8]) -> Option<Identity> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let has = |archive: &zip::ZipArchive<Cursor<&[u8]>>, name: &str| archive.file_names().any(|n| n == name);
    if has(&archive, "word/document.xml") {
        return Some(Identity::Office { format: "docx" });
    }
    if has(&archive, "ppt/presentation.xml") {
        return Some(Identity::Office { format: "pptx" });
    }
    if has(&archive, "xl/workbook.xml") {
        return Some(Identity::Spreadsheet {
            mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        });
    }
    let mut mimetype = String::new();
    archive.by_name("mimetype").ok()?.take(256).read_to_string(&mut mimetype).ok()?;
    match mimetype.trim() {
        "application/vnd.oasis.opendocument.text" => Some(Identity::Office { format: "odt" }),
        "application/vnd.oasis.opendocument.presentation" => Some(Identity::Office { format: "odp" }),
        "application/vnd.oasis.opendocument.spreadsheet" => Some(Identity::Spreadsheet {
            mime: "application/vnd.oasis.opendocument.spreadsheet",
        }),
        _ => None,
    }
}

/// What a file is from its sniffed container and its name. `zip` is what the
/// zip holds when it was read ([`zip_office_kind`]).
pub fn identify(sniffed: &str, ext: Option<&str>, head: &[u8], zip: Option<Identity>) -> Identity {
    match sniffed {
        "png" => Identity::Image { mime: "image/png" },
        "jpeg" => Identity::Image { mime: "image/jpeg" },
        "gif" => Identity::Image { mime: "image/gif" },
        "webp" => Identity::Image { mime: "image/webp" },
        "bmp" => Identity::Image { mime: "image/bmp" },
        "tiff" => Identity::Image { mime: "image/tiff" },
        "heic" => Identity::Image { mime: "image/heic" },
        "avif" => Identity::Image { mime: "image/avif" },
        "pdf" => Identity::Pdf,
        "mp4" | "webm" | "matroska" | "wav" | "avi" | "mp3" | "flac" | "ogg" | "asf" | "flv" | "mpeg" | "mpegts" | "aac" => {
            Identity::Media { sniffed: media_sniffed(sniffed) }
        }
        "rtf" => Identity::Office { format: "rtf" },
        "zip" => match (zip, ext) {
            (Some(found), _) => found,
            (None, Some("docx")) => Identity::Office { format: "docx" },
            (None, Some("pptx")) => Identity::Office { format: "pptx" },
            (None, Some("odt")) => Identity::Office { format: "odt" },
            (None, Some("odp")) => Identity::Office { format: "odp" },
            (None, Some("xlsx")) => Identity::Spreadsheet { mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" },
            (None, Some("ods")) => Identity::Spreadsheet { mime: "application/vnd.oasis.opendocument.spreadsheet" },
            _ => Identity::Archive { mime: "application/zip" },
        },
        "ole" => match ext {
            Some("doc") => Identity::Office { format: "doc" },
            Some("ppt") => Identity::Office { format: "ppt" },
            Some("xls") => Identity::Spreadsheet { mime: "application/vnd.ms-excel" },
            _ => Identity::Unknown,
        },
        "gzip" => Identity::Archive { mime: "application/gzip" },
        "7z" => Identity::Archive { mime: "application/x-7z-compressed" },
        "rar" => Identity::Archive { mime: "application/vnd.rar" },
        "xz" => Identity::Archive { mime: "application/x-xz" },
        "bz2" => Identity::Archive { mime: "application/x-bzip2" },
        "zstd" => Identity::Archive { mime: "application/zstd" },
        "tar" => Identity::Archive { mime: "application/x-tar" },
        _ if looks_like_text(head) => Identity::Text { mime: text_mime(ext) },
        _ => Identity::Unknown,
    }
}

fn media_sniffed(sniffed: &str) -> &'static str {
    match sniffed {
        "mp4" => "mp4",
        "webm" => "webm",
        "matroska" => "matroska",
        "wav" => "wav",
        "avi" => "avi",
        "mp3" => "mp3",
        "flac" => "flac",
        "ogg" => "ogg",
        "asf" => "asf",
        "flv" => "flv",
        "mpeg" => "mpeg",
        "mpegts" => "mpegts",
        _ => "aac",
    }
}

/// `(kind, mime)` of a probed container: video when it has a picture stream
/// that is not cover art, audio when it only has sound.
pub fn media_kind(sniffed: &str, info: &VideoInfo) -> Option<(MediaKind, &'static str)> {
    if info.width.is_some() {
        let mime = match sniffed {
            "webm" => "video/webm",
            "matroska" => "video/x-matroska",
            "ogg" => "video/ogg",
            "flv" => "video/x-flv",
            "asf" => "video/x-ms-asf",
            "avi" => "video/x-msvideo",
            "mpegts" => "video/mp2t",
            "mpeg" => "video/mpeg",
            "mp4" if info.format_name.split(',').any(|n| n == "mov") && !info.format_name.contains("mp4") => "video/quicktime",
            _ => "video/mp4",
        };
        return Some((MediaKind::Video, mime));
    }
    info.audio_codec.as_ref()?;
    let mime = match sniffed {
        "mp3" | "mpeg" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "aac" => "audio/aac",
        "webm" => "audio/webm",
        "matroska" => "audio/x-matroska",
        "mp4" => "audio/mp4",
        "asf" => "audio/x-ms-wma",
        "mpegts" => "audio/mp2t",
        "avi" => "audio/x-msvideo",
        _ => "audio/x-flv",
    };
    Some((MediaKind::Audio, mime))
}

/// Formats `media.transcode_audio` writes, in the order they are tried, and
/// roughly how many bytes a second of each takes.
pub const TRANSCODE_TARGETS: [(&str, &str, &[&str], u64); 4] = [
    ("mp3", "audio/mpeg", &["audio/mpeg", "audio/mp3", "audio/mpeg3", "audio/x-mpeg"], 16_000),
    ("m4a", "audio/mp4", &["audio/mp4", "audio/m4a", "audio/x-m4a", "audio/aac", "audio/x-aac"], 16_000),
    ("wav", "audio/wav", &["audio/wav", "audio/x-wav", "audio/wave", "audio/vnd.wave"], 32_000),
    ("flac", "audio/flac", &["audio/flac", "audio/x-flac"], 64_000),
];

/// The target `media.transcode_audio` writes for a model that listens: the
/// first format the model takes whose estimated size fits what it takes.
pub fn transcode_target(facts: &MediaFacts, model: &ModelMediaProfile) -> Option<(&'static str, &'static str)> {
    if !model.has(features::AUDIO_UNDERSTAND) {
        return None;
    }
    let seconds = facts.duration_bound_seconds();
    TRANSCODE_TARGETS.iter().find_map(|(format, mime, aliases, bytes_per_second)| {
        let taken = aliases.iter().any(|alias| model.takes_mime("audio", alias));
        if !taken {
            return None;
        }
        let target = MediaFacts {
            mime: mime.to_string(),
            bytes: seconds.saturating_mul(*bytes_per_second),
            ..facts.clone()
        };
        direct_verdict(&target, model).ok().map(|_| (*format, *mime))
    })
}

/// `media.fit_image` targets: what the model states, else the defaults.
pub fn fit_targets(model: &ModelMediaProfile) -> (u64, u64, u64) {
    let long_edge = model.limit(limit_keys::IMAGE_MAX_LONG_EDGE).unwrap_or(DEFAULT_IMAGE_LONG_EDGE);
    let pixels = model.limit(limit_keys::IMAGE_MAX_PIXELS).unwrap_or(DEFAULT_IMAGE_PIXELS);
    let bytes = [limit_keys::IMAGE_MAX_INPUT_BYTES, limit_keys::REQUEST_MAX_INPUT_BYTES]
        .iter()
        .filter_map(|key| model.limit(key))
        .min()
        .unwrap_or(DEFAULT_IMAGE_BYTES);
    (long_edge, pixels, bytes)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub path: &'static str,
    pub reason: String,
    pub transcode: Option<(&'static str, &'static str)>,
}

impl Decision {
    fn new(path: &'static str, reason: String) -> Self {
        Self { path, reason, transcode: None }
    }
}

/// §3.1 / §3.2: which path the entry definition takes for `facts` and `model`.
pub fn decide(facts: &MediaFacts, identity: &Identity, model: &ModelMediaProfile) -> Decision {
    let verdict = direct_verdict(facts, model);
    let why = match verdict {
        Ok(reason) => return Decision::new(PATH_ORIGINAL, format!("given as it is: {reason}")),
        Err(why) => why,
    };
    match facts.kind {
        MediaKind::Image if model.has(features::VISION) => {
            Decision::new(PATH_FIT_IMAGE, format!("{why}; fitted to the model's image limits"))
        }
        MediaKind::Image => Decision::new(PATH_UNSUPPORTED, why),
        MediaKind::Audio => match transcode_target(facts, model) {
            Some(target) => Decision {
                path: PATH_TRANSCODE,
                reason: format!("{why}; converted to {}, which the model takes", target.1),
                transcode: Some(target),
            },
            None => Decision::new(PATH_TRANSCRIBE, format!("{why}; transcribed by speech recognition")),
        },
        MediaKind::Video => Decision::new(
            PATH_VIDEO_FOLDER,
            format!("{why}; turned into a folder of the speech as text and frames by time"),
        ),
        MediaKind::Pdf => Decision::new(PATH_PDF_FOLDER, format!("{why}; turned into a folder of page texts and page images")),
        MediaKind::Office => match identity {
            Identity::Office { .. } => Decision::new(PATH_OFFICE, format!("{why}; converted to PDF")),
            _ => Decision::new(PATH_UNSUPPORTED, why),
        },
        MediaKind::Text => Decision::new(PATH_UNSUPPORTED, format!("{why}; a text this long is read with a text tool, not in one request")),
        MediaKind::Archive => Decision::new(
            PATH_UNSUPPORTED,
            format!("{} is an archive: unpack it and ask about the files inside", facts.mime),
        ),
        MediaKind::Other => Decision::new(
            PATH_UNSUPPORTED,
            match identity {
                Identity::Spreadsheet { .. } => format!("{} is a spreadsheet: spreadsheets are not supported yet", facts.mime),
                _ => "the format of this file is not recognized".to_string(),
            },
        ),
    }
}

/// The plan's output for a decision.
pub fn plan_output(
    facts: &MediaFacts,
    identity: &Identity,
    decision: &Decision,
    model: &ModelMediaProfile,
    name: &str,
    extra: Value,
) -> Value {
    let (long_edge, pixels, bytes) = fit_targets(model);
    let (format, mime) = decision.transcode.unwrap_or(("mp3", "audio/mpeg"));
    let mut fact_value = serde_json::to_value(facts).unwrap_or(Value::Null);
    if let (Some(map), Value::Object(more)) = (fact_value.as_object_mut(), extra) {
        map.extend(more);
    }
    json!({
        "path": decision.path,
        "kind": facts.kind.label(),
        "mime": facts.mime,
        "name": if name.trim().is_empty() { "input".to_string() } else { name.to_string() },
        "reason": decision.reason,
        "facts": fact_value,
        "fit": {"max_long_edge": long_edge, "max_pixels": pixels, "max_bytes": bytes},
        "transcode": {"format": format, "mime": mime},
        "office_format": match identity { Identity::Office { format } => *format, _ => "" },
    })
}

pub struct Plan;

impl Plan {
    /// Tools the probe uses when the file needs them: not hard requirements
    /// (an image is planned without poppler), but part of the fingerprint.
    pub const OPTIONAL_TOOLS: &'static [&'static str] = &[tools::FFPROBE, tools::PDFINFO];
}

fn unsupported(message: String) -> ThunkExecutionError {
    ThunkExecutionError::new(UNSUPPORTED_MEDIA, message)
}

#[async_trait]
impl NativeFunction for Plan {
    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Light
    }

    fn fingerprint(&self, env: &ToolEnvironment) -> BTreeMap<String, String> {
        env.fingerprint_for(Self::OPTIONAL_TOOLS)
    }

    async fn invoke(&self, ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        let content_id = param_str(params, "content_id")?;
        // The FileObject may have no name: the trigger then gives "".
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let model: ModelMediaProfile = serde_json::from_value(params.get("model").cloned().unwrap_or(Value::Null))
            .map_err(|err| crate::native::invalid_params(format!("param `model` is not a model profile: {err}")))?;
        let size = ctx
            .io
            .content_size(content_id)
            .await?
            .ok_or_else(|| ThunkExecutionError::new(buckyos_api::error_codes::INPUT_UNAVAILABLE, "content size unknown"))?;
        let head = ctx.io.read_head(content_id, HEAD_BYTES).await?;
        let ext = extension(name);
        let sniffed = sniff(&head);
        let zip = if sniffed == "zip" && size <= ZIP_INSPECT_BYTES {
            let bytes = ctx.io.read_content(content_id, ZIP_INSPECT_BYTES).await?;
            zip_office_kind(&bytes)
        } else {
            None
        };
        let identity = identify(sniffed, ext.as_deref(), &head, zip);
        let mut extra = json!({"format": sniffed});
        let facts = match &identity {
            Identity::Image { mime } => {
                let mut facts = MediaFacts::new(mime, size);
                if size <= ctx.limits.max_input_bytes {
                    let bytes = ctx.io.read_content(content_id, ctx.limits.max_input_bytes).await?;
                    let dims = ctx
                        .run_blocking(move |_| {
                            if let Some(dims) = gif_dimensions(&bytes) {
                                return Ok(Some(dims));
                            }
                            Ok(image_header(&bytes)?.map(|(_, w, h)| (w, h)))
                        })
                        .await?;
                    if let Some((w, h)) = dims {
                        facts.width = Some(u64::from(w));
                        facts.height = Some(u64::from(h));
                    }
                }
                facts
            }
            Identity::Pdf => {
                let mut facts = MediaFacts::new("application/pdf", size);
                if ctx.env.tool(tools::PDFINFO).is_some() && size <= ctx.limits.max_input_bytes {
                    let (path, _) = ctx.materialize_input(content_id, "input.pdf").await?;
                    let info = pdf_info(ctx, &path).await?;
                    facts.pages = Some(u64::from(info.pages));
                    if let Some((w, h)) = info.page_sizes.first() {
                        extra["page_width_pt"] = json!(w.round() as u64);
                        extra["page_height_pt"] = json!(h.round() as u64);
                    }
                }
                facts
            }
            Identity::Media { sniffed } => {
                ctx.require_tools(&[tools::FFPROBE])?;
                let input = ctx.open_tool_input(content_id, "input.media").await?;
                let info = ffprobe(ctx, &input).await?;
                let Some((kind, mime)) = media_kind(sniffed, &info) else {
                    return Err(unsupported(format!("this {sniffed} file has neither an audio nor a video stream")));
                };
                let mut facts = MediaFacts::new(mime, size);
                facts.kind = kind;
                facts.duration_ms = (info.duration_ms > 0).then_some(info.duration_ms);
                facts.width = info.width.map(u64::from);
                facts.height = info.height.map(u64::from);
                extra["has_audio"] = json!(info.audio_codec.is_some());
                extra["has_video"] = json!(info.width.is_some());
                if let Some(codec) = &info.audio_codec {
                    extra["audio_codec"] = json!(codec);
                }
                if let Some(codec) = &info.video_codec {
                    extra["video_codec"] = json!(codec);
                }
                facts
            }
            Identity::Office { format } => MediaFacts::new(mime_of_format(format), size),
            Identity::Spreadsheet { mime } | Identity::Archive { mime } | Identity::Text { mime } => MediaFacts::new(mime, size),
            Identity::Unknown => {
                let mut facts = MediaFacts::new("application/octet-stream", size);
                facts.kind = MediaKind::Other;
                facts
            }
        };
        let decision = decide(&facts, &identity, &model);
        Ok(NativeOutcome::new(plan_output(&facts, &identity, &decision, &model, name, extra)))
    }
}
