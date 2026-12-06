//! Whether a media input can go to a model as it is (notepads/
//! llm-understand-media-upgrade-todo.md §3.1). A mechanical judgment on the
//! facts a cheap probe gives and on what the model's metadata says it takes,
//! as `route.resolve` reports it: no model is called. `llm_understand_media`
//! judges before it starts a conversion; the system `media.understand`
//! workflow judges again on the exact probe and passes the original through
//! when it fits.
//!
//! A kind of input whose byte limit the model does not state is held to the
//! whole request's (`request.max_input_bytes`: `route.resolve` reports it
//! under AICC's own ceiling, which is above any limit a model states); with
//! neither stated the input cannot go directly.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{features, RouteResolveResponse};

/// Keys of [`RouteResolveResponse::input_limits`]: numeric capabilities of the
/// model metadata.
pub mod limit_keys {
    pub const MAX_CONTEXT_TOKENS: &str = "max_context_tokens";
    pub const MAX_IMAGES: &str = "max_images";
    /// All media parts of one request together.
    pub const REQUEST_MAX_INPUT_BYTES: &str = "request.max_input_bytes";
    pub const IMAGE_MAX_INPUT_BYTES: &str = "image.max_input_bytes";
    pub const IMAGE_MAX_LONG_EDGE: &str = "image.max_long_edge";
    pub const IMAGE_MAX_PIXELS: &str = "image.max_pixels";
    pub const AUDIO_MAX_INPUT_BYTES: &str = "audio.max_input_bytes";
    pub const AUDIO_MAX_INPUT_DURATION_SECONDS: &str = "audio.max_input_duration_seconds";
    pub const VIDEO_MAX_INPUT_BYTES: &str = "video.max_input_bytes";
    pub const VIDEO_MAX_INPUT_DURATION_SECONDS: &str = "video.max_input_duration_seconds";
    pub const DOCUMENT_MAX_INPUT_BYTES: &str = "document.max_input_bytes";
    pub const DOCUMENT_MAX_INPUT_PAGES: &str = "document.max_input_pages";

    /// Every key `route.resolve` reports.
    pub const ALL: &[&str] = &[
        MAX_CONTEXT_TOKENS,
        MAX_IMAGES,
        REQUEST_MAX_INPUT_BYTES,
        IMAGE_MAX_INPUT_BYTES,
        IMAGE_MAX_LONG_EDGE,
        IMAGE_MAX_PIXELS,
        AUDIO_MAX_INPUT_BYTES,
        AUDIO_MAX_INPUT_DURATION_SECONDS,
        VIDEO_MAX_INPUT_BYTES,
        VIDEO_MAX_INPUT_DURATION_SECONDS,
        DOCUMENT_MAX_INPUT_BYTES,
        DOCUMENT_MAX_INPUT_PAGES,
    ];
}

/// Capability key of the MIME types a model takes for one kind of input
/// (`image.mime_types`, an array of strings), reported in
/// [`RouteResolveResponse::input_mime_types`] under the kind.
pub fn mime_types_key(kind: &str) -> String {
    format!("{kind}.mime_types")
}

/// Kinds whose MIME types the metadata may list.
pub const MIME_TYPE_KINDS: &[&str] = &["image", "audio", "video", "document"];

/// Lowest bitrate a recording is assumed to have when its length is not in
/// its header (bits per second): a WebM voice note from a browser carries no
/// duration. Opus does not go lower.
pub const MIN_AUDIO_BITRATE: u64 = 6_000;
/// Tokens an image is counted as when a folder is weighed against the context.
pub const IMAGE_TOKENS: u64 = 1_600;
/// Bytes of text counted as one token when text is weighed against the
/// context: UTF-8 Chinese runs about one token a character of three bytes.
pub const TEXT_BYTES_PER_TOKEN: u64 = 3;
/// Share of the context a whole input may take; the rest is the prompt, the
/// reasoning and the report.
pub const CONTEXT_SHARE_PERCENT: u64 = 60;

/// What the model is: from `route.resolve`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelMediaProfile {
    pub exact_model: String,
    #[serde(default)]
    pub capabilities: BTreeSet<String>,
    #[serde(default)]
    pub limits: BTreeMap<String, u64>,
    #[serde(default)]
    pub mime_types: BTreeMap<String, Vec<String>>,
}

impl ModelMediaProfile {
    pub fn from_route(route: &RouteResolveResponse) -> Self {
        Self {
            exact_model: route.selected_exact_model.clone(),
            capabilities: route.enabled_capabilities.iter().cloned().collect(),
            limits: route.input_limits.clone(),
            mime_types: route.input_mime_types.clone(),
        }
    }

    pub fn has(&self, feature: &str) -> bool {
        self.capabilities.contains(feature)
    }

    pub fn limit(&self, key: &str) -> Option<u64> {
        self.limits.get(key).copied().filter(|v| *v > 0)
    }

    /// Whether the model takes `mime` for `kind`: any MIME when the metadata
    /// lists none.
    pub fn takes_mime(&self, kind: &str, mime: &str) -> bool {
        match self.mime_types.get(kind) {
            Some(list) if !list.is_empty() => list.iter().any(|m| m.eq_ignore_ascii_case(mime)),
            _ => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Image,
    Audio,
    Video,
    Pdf,
    Text,
    Office,
    Archive,
    Other,
}

impl MediaKind {
    pub fn of_mime(mime: &str) -> Self {
        let mime = mime.to_ascii_lowercase();
        if mime.starts_with("image/") {
            MediaKind::Image
        } else if mime.starts_with("audio/") {
            MediaKind::Audio
        } else if mime.starts_with("video/") {
            MediaKind::Video
        } else if mime == "application/pdf" {
            MediaKind::Pdf
        } else if mime.starts_with("text/") && mime != "text/rtf" || mime == "application/json" {
            MediaKind::Text
        } else if is_office_mime(&mime) {
            MediaKind::Office
        } else if is_archive_mime(&mime) {
            MediaKind::Archive
        } else {
            MediaKind::Other
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MediaKind::Image => "image",
            MediaKind::Audio => "audio",
            MediaKind::Video => "video",
            MediaKind::Pdf => "pdf",
            MediaKind::Text => "text",
            MediaKind::Office => "office",
            MediaKind::Archive => "archive",
            MediaKind::Other => "other",
        }
    }
}

pub fn is_office_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            | "application/vnd.oasis.opendocument.text"
            | "application/vnd.oasis.opendocument.presentation"
            | "application/msword"
            | "application/vnd.ms-powerpoint"
            | "application/rtf"
            | "text/rtf"
    )
}

pub fn is_archive_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/zip"
            | "application/x-7z-compressed"
            | "application/x-rar-compressed"
            | "application/vnd.rar"
            | "application/gzip"
            | "application/x-gzip"
            | "application/x-tar"
            | "application/x-compressed-tar"
            | "application/zstd"
            | "application/x-bzip2"
            | "application/x-xz"
    )
}

/// What a cheap probe knows about one input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaFacts {
    pub kind: MediaKind,
    pub mime: String,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

impl MediaFacts {
    pub fn new(mime: &str, bytes: u64) -> Self {
        Self {
            kind: MediaKind::of_mime(mime),
            mime: mime.to_ascii_lowercase(),
            bytes,
            width: None,
            height: None,
            pages: None,
            duration_ms: None,
        }
    }

    /// The length in seconds, or the longest it can be at
    /// [`MIN_AUDIO_BITRATE`] when the header does not say.
    pub fn duration_bound_seconds(&self) -> u64 {
        match self.duration_ms {
            Some(ms) => ms.div_ceil(1000),
            None => (self.bytes * 8).div_ceil(MIN_AUDIO_BITRATE),
        }
    }
}

/// Why an input can (`Ok`) or cannot (`Err`) go to the model directly.
pub type Verdict = Result<String, String>;

fn within(model: &ModelMediaProfile, key: &str, value: u64, what: &str) -> Result<(), String> {
    match model.limit(key) {
        None => Err(format!("the model states no {key}")),
        Some(limit) if value > limit => Err(format!("{what} {value} is above the model's {key} {limit}")),
        Some(_) => Ok(()),
    }
}

/// A kind's byte limit (`<kind>.max_input_bytes`), or the whole request's when
/// the model states none for the kind: what AICC holds the call to.
fn within_bytes(model: &ModelMediaProfile, key: &str, value: u64, what: &str) -> Result<(), String> {
    let key = if model.limit(key).is_some() { key } else { limit_keys::REQUEST_MAX_INPUT_BYTES };
    within(model, key, value, what)
}

/// A limit the model may state: above it when stated, fine when not.
fn within_if_stated(model: &ModelMediaProfile, key: &str, value: u64, what: &str) -> Result<(), String> {
    match model.limit(key) {
        Some(limit) if value > limit => Err(format!("{what} {value} is above the model's {key} {limit}")),
        _ => Ok(()),
    }
}

/// §3.1: whether `facts` can go to `model` as it is.
pub fn direct_verdict(facts: &MediaFacts, model: &ModelMediaProfile) -> Verdict {
    use limit_keys::*;
    let kind = facts.kind.label();
    let need = |feature: &str| {
        if model.has(feature) {
            Ok(())
        } else {
            Err(format!("the model has no `{feature}`"))
        }
    };
    let format = |kind: &str| {
        if model.takes_mime(kind, &facts.mime) {
            Ok(())
        } else {
            Err(format!("the model does not take {} for {kind}", facts.mime))
        }
    };
    let check = || -> Result<(), String> {
        match facts.kind {
            MediaKind::Image => {
                need(features::VISION)?;
                format("image")?;
                within_bytes(model, IMAGE_MAX_INPUT_BYTES, facts.bytes, "bytes")?;
                within_if_stated(model, REQUEST_MAX_INPUT_BYTES, facts.bytes, "bytes")?;
                // A model that states no size limit takes any size within its bytes.
                if model.limit(IMAGE_MAX_LONG_EDGE).is_none() && model.limit(IMAGE_MAX_PIXELS).is_none() {
                    return Ok(());
                }
                let (Some(w), Some(h)) = (facts.width, facts.height) else {
                    return Err("the image size is not known".to_string());
                };
                within_if_stated(model, IMAGE_MAX_LONG_EDGE, w.max(h), "long edge")?;
                within_if_stated(model, IMAGE_MAX_PIXELS, w * h, "pixels")?;
                Ok(())
            }
            MediaKind::Audio => {
                need(features::AUDIO_UNDERSTAND)?;
                format("audio")?;
                within_bytes(model, AUDIO_MAX_INPUT_BYTES, facts.bytes, "bytes")?;
                within_if_stated(model, REQUEST_MAX_INPUT_BYTES, facts.bytes, "bytes")?;
                within_if_stated(model, AUDIO_MAX_INPUT_DURATION_SECONDS, facts.duration_bound_seconds(), "seconds")?;
                Ok(())
            }
            MediaKind::Video => {
                need(features::VIDEO_UNDERSTAND)?;
                format("video")?;
                within_bytes(model, VIDEO_MAX_INPUT_BYTES, facts.bytes, "bytes")?;
                within_if_stated(model, REQUEST_MAX_INPUT_BYTES, facts.bytes, "bytes")?;
                within_if_stated(model, VIDEO_MAX_INPUT_DURATION_SECONDS, facts.duration_bound_seconds(), "seconds")?;
                Ok(())
            }
            MediaKind::Pdf => {
                need(features::DOCUMENT)?;
                format("document")?;
                within_bytes(model, DOCUMENT_MAX_INPUT_BYTES, facts.bytes, "bytes")?;
                within_if_stated(model, REQUEST_MAX_INPUT_BYTES, facts.bytes, "bytes")?;
                if model.limit(DOCUMENT_MAX_INPUT_PAGES).is_some() {
                    let Some(pages) = facts.pages else {
                        return Err("the page count is not known".to_string());
                    };
                    within(model, DOCUMENT_MAX_INPUT_PAGES, pages, "pages")?;
                }
                Ok(())
            }
            MediaKind::Text => {
                let tokens = facts.bytes.div_ceil(TEXT_BYTES_PER_TOKEN);
                let Some(context) = model.limit(MAX_CONTEXT_TOKENS) else {
                    return Err(format!("the model states no {MAX_CONTEXT_TOKENS}"));
                };
                let room = context * CONTEXT_SHARE_PERCENT / 100;
                if tokens > room {
                    return Err(format!("about {tokens} tokens of text do not fit the model's context of {context}"));
                }
                Ok(())
            }
            MediaKind::Office | MediaKind::Archive | MediaKind::Other => {
                Err(format!("{} is not given to a model directly", facts.mime))
            }
        }
    };
    check()
        .map(|_| format!("{kind} within what {} takes", model.exact_model))
        .map_err(|reason| format!("{kind}: {reason}"))
}

/// The content of a folder, weighed as one request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderWeight {
    pub text_bytes: u64,
    pub images: u64,
    pub image_bytes: u64,
    /// The largest image, by long edge and by pixels.
    pub max_long_edge: u64,
    pub max_pixels: u64,
    pub max_image_bytes: u64,
}

/// P2: whether a whole folder goes to `model` in one request.
/// Files AICC takes in one call when the model states no `max_images`
/// (`aicc::resource::ResourceLimits::max_resources`).
pub const AICC_DEFAULT_MAX_RESOURCES: u64 = 16;

pub fn folder_verdict(weight: &FolderWeight, model: &ModelMediaProfile) -> Verdict {
    use limit_keys::*;
    let check = || -> Result<(), String> {
        let Some(context) = model.limit(MAX_CONTEXT_TOKENS) else {
            return Err(format!("the model states no {MAX_CONTEXT_TOKENS}"));
        };
        let tokens = weight.text_bytes.div_ceil(TEXT_BYTES_PER_TOKEN) + weight.images * IMAGE_TOKENS;
        let room = context * CONTEXT_SHARE_PERCENT / 100;
        if tokens > room {
            return Err(format!("about {tokens} tokens do not fit the model's context of {context}"));
        }
        if weight.images > 0 {
            if !model.has(features::VISION) {
                return Err(format!("the model has no `{}`", features::VISION));
            }
            // AICC takes at most this many files in a call unless the model states more.
            let most = model.limit(MAX_IMAGES).unwrap_or(AICC_DEFAULT_MAX_RESOURCES);
            if weight.images > most {
                return Err(format!("{} images are more than the {most} one call takes", weight.images));
            }
            within_bytes(model, IMAGE_MAX_INPUT_BYTES, weight.max_image_bytes, "image bytes")?;
            within_if_stated(model, IMAGE_MAX_LONG_EDGE, weight.max_long_edge, "long edge")?;
            within_if_stated(model, IMAGE_MAX_PIXELS, weight.max_pixels, "pixels")?;
            within_if_stated(model, REQUEST_MAX_INPUT_BYTES, weight.image_bytes, "image bytes")?;
        }
        Ok(())
    };
    check()
        .map(|_| format!("the whole folder fits {}", model.exact_model))
        .map_err(|reason| format!("folder: {reason}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(caps: &[&str], limits: &[(&str, u64)]) -> ModelMediaProfile {
        ModelMediaProfile {
            exact_model: "m@p".to_string(),
            capabilities: caps.iter().map(|c| c.to_string()).collect(),
            limits: limits.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            mime_types: BTreeMap::new(),
        }
    }

    #[test]
    fn audio_needs_the_capability_and_a_stated_limit() {
        let mut facts = MediaFacts::new("audio/webm", 40_000);
        let listens = model(&[features::AUDIO_UNDERSTAND], &[(limit_keys::AUDIO_MAX_INPUT_BYTES, 1_000_000)]);
        assert!(direct_verdict(&facts, &listens).is_ok());
        assert!(direct_verdict(&facts, &model(&[], &[(limit_keys::AUDIO_MAX_INPUT_BYTES, 1_000_000)])).is_err());
        assert!(direct_verdict(&facts, &model(&[features::AUDIO_UNDERSTAND], &[])).is_err());
        facts.bytes = 2_000_000;
        assert!(direct_verdict(&facts, &listens).unwrap_err().contains("above"));
        // No duration in the header: bounded by the lowest bitrate.
        let short = model(
            &[features::AUDIO_UNDERSTAND],
            &[(limit_keys::AUDIO_MAX_INPUT_BYTES, 10_000_000), (limit_keys::AUDIO_MAX_INPUT_DURATION_SECONDS, 60)],
        );
        facts.bytes = 40_000;
        assert!(direct_verdict(&facts, &short).is_ok());
        facts.bytes = 400_000;
        assert!(direct_verdict(&facts, &short).is_err());
        facts.duration_ms = Some(30_000);
        assert!(direct_verdict(&facts, &short).is_ok());
    }

    #[test]
    fn pdf_pages_must_be_known_when_the_model_counts_them() {
        let m = model(
            &[features::DOCUMENT],
            &[(limit_keys::DOCUMENT_MAX_INPUT_BYTES, 32_000_000), (limit_keys::DOCUMENT_MAX_INPUT_PAGES, 100)],
        );
        let mut facts = MediaFacts::new("application/pdf", 1_000_000);
        assert!(direct_verdict(&facts, &m).unwrap_err().contains("page count"));
        facts.pages = Some(60);
        assert!(direct_verdict(&facts, &m).is_ok());
        facts.pages = Some(403);
        assert!(direct_verdict(&facts, &m).is_err());
        assert!(direct_verdict(&MediaFacts::new("application/zip", 10), &m).is_err());
    }

    #[test]
    fn images_within_a_stated_size_need_a_known_size() {
        let m = model(
            &[features::VISION],
            &[(limit_keys::IMAGE_MAX_INPUT_BYTES, 5_000_000), (limit_keys::IMAGE_MAX_LONG_EDGE, 2048)],
        );
        let mut facts = MediaFacts::new("image/png", 100_000);
        assert!(direct_verdict(&facts, &m).is_err());
        facts.width = Some(1024);
        facts.height = Some(768);
        assert!(direct_verdict(&facts, &m).is_ok());
        facts.width = Some(4096);
        assert!(direct_verdict(&facts, &m).is_err());
        let mut typed = m.clone();
        typed.mime_types.insert("image".into(), vec!["image/png".into()]);
        facts.width = Some(1024);
        assert!(direct_verdict(&facts, &typed).is_ok());
        facts.mime = "image/tiff".into();
        assert!(direct_verdict(&facts, &typed).is_err());
        // Gemini, grok: only bytes are stated; any size goes.
        let bytes_only = model(&[features::VISION], &[(limit_keys::IMAGE_MAX_INPUT_BYTES, 20_000_000)]);
        let photo = MediaFacts { width: Some(8000), height: Some(6000), ..MediaFacts::new("image/jpeg", 9_000_000) };
        assert!(direct_verdict(&photo, &bytes_only).is_ok());
        assert!(direct_verdict(&MediaFacts::new("image/jpeg", 30_000_000), &bytes_only).is_err());
        assert!(direct_verdict(&photo, &model(&[features::VISION], &[])).is_err(), "no byte limit stated");
        // gemma: no image limit, held to the whole request AICC lets through.
        let request_only = model(&[features::VISION], &[(limit_keys::REQUEST_MAX_INPUT_BYTES, 20_000_000)]);
        assert!(direct_verdict(&photo, &request_only).is_ok());
        let big = MediaFacts::new("image/jpeg", 30_000_000);
        assert!(direct_verdict(&big, &request_only).unwrap_err().contains(limit_keys::REQUEST_MAX_INPUT_BYTES));
    }

    #[test]
    fn a_folder_fits_by_tokens_and_image_limits() {
        let m = model(
            &[features::VISION],
            &[(limit_keys::MAX_CONTEXT_TOKENS, 200_000), (limit_keys::IMAGE_MAX_INPUT_BYTES, 5_000_000), (limit_keys::MAX_IMAGES, 20)],
        );
        let small = FolderWeight { text_bytes: 30_000, images: 8, image_bytes: 4_000_000, max_long_edge: 2048, max_pixels: 2048 * 1600, max_image_bytes: 600_000 };
        assert!(folder_verdict(&small, &m).is_ok());
        let many = FolderWeight { images: 60, ..small.clone() };
        assert!(folder_verdict(&many, &m).is_err());
        let mut unstated = m.clone();
        unstated.limits.remove(limit_keys::MAX_IMAGES);
        assert!(folder_verdict(&FolderWeight { images: 16, ..small.clone() }, &unstated).is_ok());
        assert!(folder_verdict(&FolderWeight { images: 17, ..small.clone() }, &unstated).is_err(), "AICC takes 16 files a call");
        let long = FolderWeight { text_bytes: 3_000_000, ..small.clone() };
        assert!(folder_verdict(&long, &m).is_err());
        // No image limit stated: the whole request's.
        let mut request_only = m.clone();
        request_only.limits.remove(limit_keys::IMAGE_MAX_INPUT_BYTES);
        assert!(folder_verdict(&small, &request_only).is_err(), "no byte limit stated");
        request_only.limits.insert(limit_keys::REQUEST_MAX_INPUT_BYTES.to_string(), 20_000_000);
        assert!(folder_verdict(&small, &request_only).is_ok());
    }
}
